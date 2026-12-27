use qrouton_rpc::v1::RenderedDiagram;
use std::{collections::HashMap, sync::Arc};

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
    pub image: Option<Arc<gpui::RenderImage>>,
    pub failure: Option<String>,
    pub source: bool,
    pub zoom: i32,
    pub scroll: gpui::ScrollHandle,
    pub full_scroll: gpui::ScrollHandle,
    pub drag: std::rc::Rc<std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>>,
}
