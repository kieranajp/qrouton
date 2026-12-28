mod fallback;

use fallback::Faces;
pub(crate) use fallback::is_emoji;
use gpui::RenderImage;
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{
        self,
        fontdb::{Database, FaceInfo, Family, Query, Style, Weight},
    },
};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
};

/// The largest bitmap the interface holds, on one edge and in all.
pub(crate) const EDGE: u32 = 8192;
pub(crate) const PIXELS: u64 = 24_000_000;

const TEXT: &str = "Inter";
const MONO: &str = "JetBrains Mono";
const SEMIBOLD: Weight = Weight::SEMIBOLD;

/// The bundled faces draw every letter they have, on every system.
static FONTS: LazyLock<Arc<Database>> = LazyLock::new(|| {
    let mut fonts = Database::new();
    for face in [
        include_bytes!("../assets/fonts/Inter-Regular.ttf").as_slice(),
        include_bytes!("../assets/fonts/Inter-Italic.ttf"),
        include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
        include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
        include_bytes!("../assets/fonts/JetBrainsMono-SemiBold.ttf"),
    ] {
        fonts.load_font_data(face.to_vec());
    }
    Arc::new(fonts)
});

/// A parsed SVG, drawn at whatever width it is shown.
pub struct Drawing {
    tree: usvg::Tree,
    /// Whether it asks for another file, which is never read.
    pub names_a_file: bool,
    /// The part that is shown.
    view: usvg::Rect,
}

impl Drawing {
    /// A character the bundled fonts lack loads the system's, which is slow.
    pub fn parse(svg: &str) -> Result<Self, usvg::Error> {
        Self::parse_with(svg, Faces::system)
    }

    fn parse_with(svg: &str, faces: impl Fn() -> &'static Faces) -> Result<Self, usvg::Error> {
        let options = usvg::roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        };
        let doc = usvg::roxmltree::Document::parse_with_options(svg, options)
            .map_err(usvg::Error::ParsingFailed)?;
        let named = Arc::new(AtomicBool::new(false));
        let options = |faces: &[FaceInfo]| options_with(faces, named.clone());
        let gapped = |svg: &str| usvg::Tree::from_str(svg, &options(&[])).ok();
        let tree = match fallback::rewrite(svg, &doc, &FONTS, faces, gapped) {
            Some((svg, faces)) => usvg::Tree::from_str(&svg, &options(&faces))?,
            None => usvg::Tree::from_xmltree(&doc, &options(&[]))?,
        };
        let size = tree.size();
        let view = usvg::Rect::from_xywh(0., 0., size.width(), size.height());
        Ok(Self {
            view: view.ok_or(usvg::Error::InvalidSize)?,
            tree,
            names_a_file: named.load(Ordering::Relaxed),
        })
    }

    /// Drops the empty margin around the drawing.
    pub fn trimmed(mut self) -> Self {
        fn extend(group: &usvg::Group, all: usvg::Rect, inside: &mut Option<usvg::Rect>) {
            for node in group.children() {
                if let usvg::Node::Group(group) = node {
                    extend(group, all, inside);
                    continue;
                }
                let bounds = node.abs_stroke_bounding_box();
                // A ground as big as the drawing says nothing about its margin.
                if bounds.width() < all.width() * 0.999 || bounds.height() < all.height() * 0.999 {
                    *inside = Some(match *inside {
                        Some(other) => join(other, bounds),
                        None => bounds,
                    });
                }
            }
        }
        fn join(a: usvg::Rect, b: usvg::Rect) -> usvg::Rect {
            usvg::Rect::from_ltrb(
                a.left().min(b.left()),
                a.top().min(b.top()),
                a.right().max(b.right()),
                a.bottom().max(b.bottom()),
            )
            .unwrap_or(a)
        }
        let mut inside = None;
        extend(self.tree.root(), self.view, &mut inside);
        if let Some(view) = inside.and_then(|inside| {
            usvg::Rect::from_ltrb(
                inside.left().max(0.),
                inside.top().max(0.),
                inside.right().min(self.view.right()),
                inside.bottom().min(self.view.bottom()),
            )
        }) {
            self.view = view;
        }
        self
    }

    /// The size the SVG asks for, in logical pixels.
    pub fn size(&self) -> (f32, f32) {
        (self.view.width(), self.view.height())
    }

    /// The bitmap's size for a width in device pixels, within the limits.
    pub fn pixels(&self, width: f32) -> (u32, u32) {
        let (w, h) = self.size();
        let scale = (width.max(1.) / w)
            .min(EDGE as f32 / w)
            .min(EDGE as f32 / h)
            .min((PIXELS as f32 / (w * h)).sqrt());
        let edge = |length: f32| (length * scale).floor().max(1.) as u32;
        (edge(w), edge(h))
    }

    pub fn image(&self, width: f32) -> Option<Arc<RenderImage>> {
        let (w, h) = self.pixels(width);
        let mut pixmap = Pixmap::new(w, h)?;
        let (across, down) = self.size();
        resvg::render(
            &self.tree,
            Transform::from_translate(-self.view.x(), -self.view.y())
                .post_scale(w as f32 / across, h as f32 / down),
            &mut pixmap.as_mut(),
        );
        let mut buffer = image::RgbaImage::from_raw(w, h, pixmap.take())?;
        for pixel in buffer.chunks_exact_mut(4) {
            gpui::swap_rgba_pa_to_bgra(pixel);
        }
        Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
    }

    /// The size of its smallest text, in the drawing's own pixels.
    pub fn smallest_text(&self) -> Option<f32> {
        fn collect(group: &usvg::Group, least: &mut Option<f32>) {
            for node in group.children() {
                match node {
                    usvg::Node::Group(group) => collect(group, least),
                    usvg::Node::Text(text) => {
                        let at = text.abs_transform();
                        let scale = (at.sx * at.sx + at.ky * at.ky).sqrt();
                        let sizes = text.chunks().iter().flat_map(|chunk| chunk.spans());
                        for size in sizes.map(|span| span.font_size().get() * scale) {
                            // Smaller ones only hold another font's place.
                            if size > 1. {
                                *least = Some(least.map_or(size, |least| least.min(size)));
                            }
                        }
                    }
                    _ => (),
                }
            }
        }
        let mut least = None;
        collect(self.tree.root(), &mut least);
        least
    }

    /// The families its text resolved to.
    pub fn families(&self) -> BTreeSet<String> {
        fn collect(group: &usvg::Group, fonts: &Database, found: &mut BTreeSet<String>) {
            for node in group.children() {
                match node {
                    usvg::Node::Group(group) => collect(group, fonts, found),
                    usvg::Node::Text(text) => found.extend(
                        text.layouted()
                            .iter()
                            .flat_map(|span| &span.positioned_glyphs)
                            .filter_map(|glyph| fonts.face(glyph.font))
                            .filter_map(|face| Some(face.families.first()?.0.clone())),
                    ),
                    _ => (),
                }
            }
        }
        let mut found = BTreeSet::new();
        collect(self.tree.root(), self.tree.fontdb(), &mut found);
        found
    }
}

/// Parsing options with the bundled fonts, and the faces a rewritten SVG names.
fn options_with(faces: &[FaceInfo], named: Arc<AtomicBool>) -> usvg::Options<'static> {
    let mut fonts = FONTS.clone();
    let mut runs = HashMap::new();
    if !faces.is_empty() {
        let fonts = Arc::make_mut(&mut fonts);
        for (i, face) in faces.iter().enumerate() {
            runs.insert(fallback::family(i), fonts.push_face_info(face.clone()));
        }
    }
    let missing = usvg::FontResolver::default_fallback_selector();
    usvg::Options {
        font_family: TEXT.into(),
        // A browser's default, where usvg's own is 12.
        font_size: 16.,
        fontdb: fonts,
        font_resolver: usvg::FontResolver {
            select_font: Box::new(move |font, fonts| {
                let run = font.families().iter().find_map(|family| match family {
                    usvg::FontFamily::Named(name) => runs.get(name).copied(),
                    _ => None,
                });
                run.or_else(|| face(font, fonts))
            }),
            select_fallback: Box::new(move |c, used, fonts| {
                (!fallback::is_mark(c))
                    .then(|| missing(c, used, fonts))
                    .flatten()
            }),
        },
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            // A drawing never reads another file.
            resolve_string: Box::new(move |_, _| {
                named.store(true, Ordering::Relaxed);
                None
            }),
        },
        ..Default::default()
    }
}

/// d2 embeds its fonts under names such as `d2-123-font-mono-bold`, which only a
/// browser can load. The name says which bundled face it holds.
fn face(font: &usvg::Font, fonts: &Arc<Database>) -> Option<usvg::fontdb::ID> {
    let names = || {
        font.families().iter().filter_map(|family| match family {
            usvg::FontFamily::Named(name) => Some(name.to_lowercase()),
            usvg::FontFamily::Monospace => Some("mono".into()),
            _ => None,
        })
    };
    let says = |word: &str| names().any(|name| name.contains(word));
    let bold = font.weight() >= 600 || says("bold");
    let italic = font.style() != usvg::FontStyle::Normal || says("italic");
    fonts.query(&Query {
        families: &[Family::Name(if says("mono") { MONO } else { TEXT })],
        weight: if bold { SEMIBOLD } else { Weight::NORMAL },
        style: if italic { Style::Italic } else { Style::Normal },
        ..Default::default()
    })
}

// Another face would have different widths from the ones d2 sized the boxes for.
#[test]
fn text_uses_only_bundled_families() {
    let drawing = Drawing::parse(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200">
        <style>.a{font-family:"d2-1-font-bold"}.b{font-family:"d2-1-font-mono-italic"}</style>
        <text class="a" y="20">Name</text><text class="b" y="40">code</text>
        <text font-family="Arial" y="60">system</text><text y="80">none</text></svg>"#,
    )
    .unwrap();
    assert_eq!(drawing.families(), [TEXT, MONO].map(str::to_owned).into());
    assert_eq!(FONTS.len(), 5);

    let resolved = |family: &str| {
        let drawing = Drawing::parse(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><text y="9" font-family="{family}">m</text></svg>"#
        ))
        .unwrap();
        let usvg::Node::Text(text) = &drawing.tree.root().children()[0] else {
            panic!("no text");
        };
        let font = text.layouted()[0].positioned_glyphs[0].font;
        let face = drawing.tree.fontdb().face(font).unwrap();
        (face.weight, face.style)
    };
    for (family, weight, style) in [
        ("d2-1-font-regular", Weight::NORMAL, Style::Normal),
        ("d2-1-font-bold", Weight::SEMIBOLD, Style::Normal),
        ("d2-1-font-semibold", Weight::SEMIBOLD, Style::Normal),
        ("d2-1-font-italic", Weight::NORMAL, Style::Italic),
        ("d2-1-font-mono-bold", Weight::SEMIBOLD, Style::Normal),
    ] {
        assert_eq!(resolved(family), (weight, style), "{family}");
    }
}

// d2 leaves the size off code and counts on a browser's 16 px. usvg assumes 12.
#[test]
fn unstyled_code_measures_at_16_px() {
    let drawing = Drawing::parse(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="40"><text font-family="d2-1-font-mono" y="20">MMMMMMMMMM</text></svg>"#,
    )
    .unwrap();
    let usvg::Node::Text(text) = &drawing.tree.root().children()[0] else {
        panic!("no text");
    };
    assert_eq!(text.chunks()[0].spans()[0].font_size().get(), 16.);
    // JetBrains Mono advances 0.6 em a letter.
    let width = text.bounding_box().width();
    assert!((width - 96.).abs() < 2., "{width}");
}

// A texture past these limits panics or exhausts memory.
#[test]
fn an_oversized_drawing_stays_within_the_limits() {
    for (w, h) in [(20_000, 100), (100, 20_000), (9_000, 9_000), (400, 300)] {
        let drawing = Drawing::parse(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"/>"#
        ))
        .unwrap();
        for width in [w as f32, 60_000.] {
            let (across, down) = drawing.pixels(width);
            assert!(across <= EDGE && down <= EDGE, "{across}x{down}");
            assert!(u64::from(across) * u64::from(down) <= PIXELS);
            let (wanted, made) = (w as f32 / h as f32, across as f32 / down as f32);
            assert!((made / wanted - 1.).abs() < 0.03, "{wanted} became {made}");
        }
    }
    let small =
        Drawing::parse(r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30"/>"#)
            .unwrap();
    assert_eq!(small.image(80.).unwrap().size(0).width.0, 80);
}

// A session's SVG must not pull another file into the window.
#[test]
fn a_drawing_never_reads_another_file() {
    let file = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([255; 4]))
        .save(file.path())
        .unwrap();
    let drawing = Drawing::parse(&format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><image href="{}" width="9" height="9"/></svg>"#,
        file.path().display()
    ))
    .unwrap();
    assert!(drawing.tree.root().children().is_empty());
    assert!(drawing.names_a_file);
}

#[test]
fn trimming_drops_the_margin_and_keeps_the_drawing() {
    let drawing = Drawing::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60"><rect width="100" height="60" fill="transparent"/><rect x="20" y="10" width="40" height="30" fill="#ff0000"/></svg>"##,
    )
    .unwrap()
    .trimmed();
    assert_eq!(drawing.size(), (40., 30.));
    let image = drawing.image(40.).unwrap();
    assert!(
        image
            .as_bytes(0)
            .unwrap()
            .chunks_exact(4)
            .all(|pixel| pixel == [0, 0, 0xff, 0xff])
    );
}
