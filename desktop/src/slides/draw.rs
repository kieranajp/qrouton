use super::layout::{Item, OBJECT_DEPTH, PICTURE_CRUST, Rect, SlideLayout, WIDTH};
use crate::{diagrams::Picture, ui::Object};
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
        self.scaled(width / px(WIDTH))
    }
    fn scaled(&self, k: f32) -> gpui::Div {
        div()
            .absolute()
            .left(px(self.x * k))
            .top(px(self.y * k))
            .w(px(self.w * k))
            .h(px(self.h * k))
    }
}

/// Added to a slide's number for its copy in the notes window. The words there come after.
pub(super) const COPY: usize = 1 << 32;

impl SlideLayout {
    /// Makes the bitmaps that `copy` needs at a width.
    pub(super) fn prepare(
        &self,
        copy: usize,
        width: Pixels,
        pictures: Pictures,
        window: &Window,
        cx: &mut App,
    ) {
        let k = width / px(self.size.0) * window.scale_factor();
        for (i, item) in self.items.iter().enumerate() {
            if let Item::Picture { at, source, .. } = item
                && let Some(picture) = pictures(source)
            {
                picture.fit((copy, i), at.w * k, cx);
            }
        }
    }

    /// Draws the slide at any width. Lines keep the breaks they were measured with.
    pub(super) fn draw(self: &Rc<Self>, width: Pixels, pictures: Pictures) -> AnyElement {
        self.draw_as(self.index, width, pictures)
    }

    /// Draws it as `copy`, so that one slide can be shown at two sizes.
    pub(super) fn draw_as(
        self: &Rc<Self>,
        copy: usize,
        width: Pixels,
        pictures: Pictures,
    ) -> AnyElement {
        let layout = self.clone();
        let k = width / px(self.size.0);
        let mut slide = div()
            .relative()
            .flex_none()
            .w(width)
            .h(px(self.size.1 * k))
            .overflow_hidden()
            .when_some(self.ground, |d, ground| d.bg(rgb(ground)))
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
            let place = (copy, i);
            slide = slide.child(
                at.scaled(k)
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
        let k = bounds.size.width / px(self.size.0);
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
                Item::Object { at, object } => {
                    let place = at.on(bounds, k);
                    let below = Bounds::new(
                        place.origin + point(px(0.), px(OBJECT_DEPTH * k)),
                        place.size,
                    );
                    let dark = Object {
                        ink: (PICTURE_CRUST, PICTURE_CRUST),
                        ..*object
                    };
                    dark.paint(below, window);
                    object.paint(place, window);
                }
                Item::Picture { .. } => (),
            }
        }
    }
}
