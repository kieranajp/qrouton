use crate::svg::Drawing;
use gpui::{App, EntityId, RenderImage};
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

/// Something that can make a bitmap of itself at a width in device pixels.
pub(crate) trait Drawn: Send + Sync {
    /// Its own size, in logical pixels.
    fn size(&self) -> (f32, f32);
    /// The bitmap's size for a width.
    fn pixels(&self, width: f32) -> (u32, u32);
    fn image(&self, width: f32) -> Option<Arc<RenderImage>>;
}

impl Drawn for Drawing {
    fn size(&self) -> (f32, f32) {
        self.size()
    }
    fn pixels(&self, width: f32) -> (u32, u32) {
        self.pixels(width)
    }
    fn image(&self, width: f32) -> Option<Arc<RenderImage>> {
        self.image(width)
    }
}

/// Where a picture is shown. One picture can be in several places at once.
pub(crate) type Place = (usize, usize);
type Pixels = (u32, u32);

/// A drawing with a bitmap for each size it is shown at. GPUI blurs a
/// stretched bitmap and breaks up the text in a shrunken one.
pub(crate) struct Picture {
    pub drawing: Arc<dyn Drawn>,
    /// The size each place shows, and the width that asked for it.
    places: RefCell<HashMap<Place, (Pixels, f32)>>,
    /// Finished bitmaps. A size that could not be drawn is empty.
    images: RefCell<HashMap<Pixels, Option<Arc<RenderImage>>>>,
    /// Whether one is being made. The next starts when it ends.
    busy: Cell<bool>,
    pane: EntityId,
}

impl Picture {
    pub fn new(drawing: impl Drawn + 'static, pane: EntityId) -> Self {
        Self {
            drawing: Arc::new(drawing),
            places: Default::default(),
            images: Default::default(),
            busy: Default::default(),
            pane,
        }
    }

    /// The place's bitmap, or the largest other one until it is ready.
    pub fn image(&self, place: Place) -> Option<Arc<RenderImage>> {
        let images = self.images.borrow();
        let own = self.places.borrow().get(&place).map(|(size, _)| *size);
        own.and_then(|size| images.get(&size)?.clone()).or_else(|| {
            let ready = images.iter().filter(|(_, image)| image.is_some());
            ready.max_by_key(|(size, _)| **size)?.1.clone()
        })
    }

    /// Frees every bitmap. A drawing that is shown again makes another.
    pub fn release(&self, cx: &mut App) {
        self.keep(|_| false, cx);
    }

    /// Forgets the other places, and frees the bitmaps that only they showed.
    pub fn keep(&self, keep: impl Fn(Place) -> bool, cx: &mut App) {
        self.places.borrow_mut().retain(|place, _| keep(*place));
        self.sweep(cx);
    }

    /// The width of a place that has no bitmap of its own yet.
    fn missing(&self) -> Option<f32> {
        let images = self.images.borrow();
        let places = self.places.borrow();
        let mut waiting = places
            .values()
            .filter(|(size, _)| !images.contains_key(size));
        waiting.next().map(|(_, width)| *width)
    }

    fn sweep(&self, cx: &mut App) {
        let waiting = self.missing().is_some();
        let places = self.places.borrow();
        let mut images = self.images.borrow_mut();
        let shown = |size: &Pixels| places.values().any(|(other, _)| other == size);
        // One old bitmap stands in until every place has its own.
        let ready = images.iter().filter(|(_, image)| image.is_some());
        let largest = ready.map(|(size, _)| *size).max().filter(|_| waiting);
        images.retain(|size, image| {
            if shown(size) || largest == Some(*size) {
                return true;
            }
            if let Some(image) = image.take() {
                cx.drop_image(image, None);
            }
            false
        });
    }

    /// Makes the bitmap that `place` needs at `width` device pixels.
    pub fn fit(self: &Rc<Self>, place: Place, width: f32, cx: &mut App) {
        let size = self.drawing.pixels(width);
        self.places.borrow_mut().insert(place, (size, width));
        self.make(cx);
    }

    /// Makes one missing bitmap at a time, so that widths passed through quickly are skipped.
    fn make(self: &Rc<Self>, cx: &mut App) {
        let Some(width) = self.missing().filter(|_| !self.busy.get()) else {
            return;
        };
        self.busy.set(true);
        let (picture, drawing) = (self.clone(), self.drawing.clone());
        cx.spawn(async move |cx| {
            let image = cx
                .background_executor()
                .spawn(async move { (drawing.pixels(width), drawing.image(width)) })
                .await;
            cx.update(|cx| {
                picture.busy.set(false);
                picture.images.borrow_mut().insert(image.0, image.1);
                picture.sweep(cx);
                picture.make(cx);
                cx.notify(picture.pane);
            });
        })
        .detach();
    }
}

// Two places that shared one bitmap would replace each other's on every draw.
#[gpui::test]
fn a_picture_shown_at_two_sizes_settles_and_frees_what_it_no_longer_shows(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::AppContext;
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"/>"#;
    let pane = cx.new(|_| ());
    let picture = Rc::new(Picture::new(Drawing::parse(svg).unwrap(), pane.entity_id()));
    let draws = Rc::new(Cell::new(0));
    let count = draws.clone();
    let _watch = cx.update(|cx| cx.observe(&pane, move |_, _| count.set(count.get() + 1)));
    let show = |cx: &mut gpui::TestAppContext, widths: [f32; 2]| {
        for (i, width) in widths.into_iter().enumerate() {
            cx.update(|cx| picture.fit((0, i), width, cx));
        }
        cx.run_until_parked();
        [0, 1].map(|i| picture.image((0, i)).unwrap().size(0).width.0)
    };
    for _ in 0..5 {
        assert_eq!(show(cx, [80., 40.]), [80, 40]);
    }
    assert_eq!(draws.get(), 2);
    assert_eq!(show(cx, [60., 40.]), [60, 40]);
    assert_eq!(picture.images.borrow().len(), 2);
    cx.update(|cx| picture.keep(|place| place == (0, 1), cx));
    assert_eq!(picture.images.borrow().len(), 1);
}

// Dragging a divider asks for hundreds of widths, and drawing each would keep a core busy.
#[gpui::test]
fn widths_passed_through_quickly_are_never_drawn(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Counted(Arc<AtomicUsize>);
    impl Drawn for Counted {
        fn size(&self) -> (f32, f32) {
            (100., 50.)
        }
        fn pixels(&self, width: f32) -> (u32, u32) {
            (width as u32, width as u32 / 2)
        }
        fn image(&self, width: f32) -> Option<Arc<RenderImage>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            let (w, h) = self.pixels(width);
            let frame = image::Frame::new(image::RgbaImage::new(w, h));
            Some(Arc::new(RenderImage::new([frame])))
        }
    }
    let made = Arc::new(AtomicUsize::new(0));
    let pane = cx.new(|_| ());
    let picture = Rc::new(Picture::new(Counted(made.clone()), pane.entity_id()));
    cx.update(|cx| (100..300).for_each(|width| picture.fit((0, 0), width as f32, cx)));
    cx.run_until_parked();
    assert_eq!(picture.image((0, 0)).unwrap().size(0).width.0, 299);
    assert_eq!(made.load(Ordering::Relaxed), 2);
    assert_eq!(picture.images.borrow().len(), 1);
}
