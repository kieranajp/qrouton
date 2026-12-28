use super::layout::{HEIGHT, Item, Rect, SlideLayout, WIDTH};
use crate::diagrams::Picture;
use gpui::{
    AnyElement, App, Bounds, Pixels, TextAlign, Window, canvas, div, fill, img, point, prelude::*,
    px, rgb, size,
};
use std::rc::Rc;

/// Finds the picture for a source, if it is ready.
pub(super) type Pictures<'a> = &'a dyn Fn(&super::Source) -> Option<Rc<Picture>>;

impl Rect {
    fn on(&self, slide: Bounds<Pixels>, k: f32) -> Bounds<Pixels> {
        Bounds::new(
            slide.origin + point(px(self.x * k), px(self.y * k)),
            size(px(self.w * k), px(self.h * k)),
        )
    }
    /// An empty element over this part of a slide `width` wide.
    pub(super) fn over(&self, width: Pixels) -> gpui::Div {
        let k = width / px(WIDTH);
        div()
            .absolute()
            .left(px(self.x * k))
            .top(px(self.y * k))
            .w(px(self.w * k))
            .h(px(self.h * k))
    }
}

impl SlideLayout {
    /// Draws the slide at any width. Lines keep the breaks they were measured with.
    pub(super) fn draw(self: &Rc<Self>, width: Pixels, pictures: Pictures) -> AnyElement {
        let layout = self.clone();
        let k = width / px(WIDTH);
        let mut slide = div()
            .relative()
            .flex_none()
            .w(width)
            .h(width * (HEIGHT / WIDTH))
            .overflow_hidden()
            .bg(rgb(self.ground))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| layout.paint(bounds, window, cx),
                )
                .absolute()
                .size_full(),
            );
        for (i, item) in self.items.iter().enumerate() {
            let Item::Picture { at, source, radius } = item else {
                continue;
            };
            let Some(picture) = pictures(source) else {
                continue;
            };
            let place = (self.index, i);
            slide = slide.child(
                at.over(width)
                    .children(
                        picture
                            .image(place)
                            .map(|image| img(image).size_full().rounded(px(radius * k))),
                    )
                    .child(
                        canvas(
                            move |bounds, window, cx| {
                                let width = f32::from(bounds.size.width);
                                picture.fit(place, width * window.scale_factor(), cx);
                            },
                            |_, _, _, _| (),
                        )
                        .absolute()
                        .size_full(),
                    ),
            );
        }
        slide.into_any_element()
    }

    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let k = bounds.size.width / px(WIDTH);
        for item in &self.items {
            match item {
                Item::Fill { at, colour, radius } => {
                    window.paint_quad(fill(at.on(bounds, k), *colour).corner_radii(px(radius * k)))
                }
                Item::Text(line) => {
                    let mut runs = line.runs.clone();
                    for run in &mut runs {
                        if let Some(line) = &mut run.underline {
                            line.thickness *= k;
                        }
                        if let Some(line) = &mut run.strikethrough {
                            line.thickness *= k;
                        }
                    }
                    let shaped = window.text_system().shape_line(
                        line.text.clone(),
                        px(line.size * k),
                        &runs,
                        None,
                    );
                    // Another font's height must not move the words off the baseline.
                    let at = point(px(line.x * k), px(line.baseline * k) - shaped.ascent);
                    let height = shaped.ascent + shaped.descent;
                    let _ = shaped.paint(
                        bounds.origin + at,
                        height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
                Item::Picture { .. } => (),
            }
        }
    }
}
