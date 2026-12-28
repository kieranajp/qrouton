use crate::{document::DocumentPane, svg::Drawing};
use gpui::{App, RenderImage, WeakEntity};
use qrouton_rpc::v1::RenderedDiagram;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::Arc,
};

#[derive(Clone, Default)]
pub struct Diagrams {
    pub request: u32,
    pub drawings: HashMap<i32, Arc<RenderedDiagram>>,
    pub failed: bool,
}

impl Diagrams {
    pub fn accept(&mut self, diagram: RenderedDiagram) -> bool {
        if diagram.request != self.request
            || diagram.line <= 0
            || (diagram.error.is_empty() && diagram.svg.is_empty())
        {
            return false;
        }
        self.drawings.insert(diagram.line, Arc::new(diagram));
        true
    }
}

#[derive(Default)]
pub(crate) struct Display {
    pub frames: HashMap<usize, Frame>,
    pub full: Option<usize>,
}
#[derive(Default)]
pub(crate) struct Frame {
    pub picture: Option<Rc<Picture>>,
    pub failure: Option<String>,
    pub source: bool,
    pub zoom: i32,
    pub scroll: gpui::ScrollHandle,
    pub full_scroll: gpui::ScrollHandle,
    pub drag: Rc<Cell<Option<gpui::Point<gpui::Pixels>>>>,
}

/// A parsed drawing with a bitmap of the size it is shown at. GPUI blurs a
/// stretched bitmap and breaks up the text in a shrunken one.
pub(crate) struct Picture {
    pub drawing: Arc<Drawing>,
    image: RefCell<Option<Arc<RenderImage>>>,
    busy: Cell<bool>,
    pane: WeakEntity<DocumentPane>,
}

impl Picture {
    pub fn new(drawing: Drawing, pane: WeakEntity<DocumentPane>) -> Self {
        Self {
            drawing: Arc::new(drawing),
            image: Default::default(),
            busy: Default::default(),
            pane,
        }
    }

    pub fn image(&self) -> Option<Arc<RenderImage>> {
        self.image.borrow().clone()
    }

    fn fits(&self, width: f32) -> bool {
        let (w, h) = self.drawing.pixels(width);
        self.image().is_some_and(|image| {
            let size = image.size(0);
            (size.width.0, size.height.0) == (w as i32, h as i32)
        })
    }

    /// Redraws for `width` device pixels. A width that changes meanwhile is
    /// picked up by the paint that shows this one.
    pub fn fit(self: &Rc<Self>, width: f32, cx: &mut App) {
        if self.fits(width) || self.busy.replace(true) {
            return;
        }
        let (picture, drawing) = (self.clone(), self.drawing.clone());
        cx.spawn(async move |cx| {
            let image = cx
                .background_executor()
                .spawn(async move { drawing.image(width) })
                .await;
            picture.busy.set(false);
            let Some(image) = image else { return };
            cx.update(|cx| {
                if let Some(old) = picture.image.replace(Some(image)) {
                    cx.drop_image(old, None);
                }
                let _ = picture.pane.update(cx, |_, cx| cx.notify());
            });
        })
        .detach();
    }
}
