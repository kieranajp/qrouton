use super::{MONO, SEMIBOLD, TEXT};
use regex::Regex;
use resvg::usvg::{
    self, Paint,
    fontdb::{Database, FaceInfo, Family, ID, Query, Stretch, Style, Weight},
    roxmltree::{Document, Node},
};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    ops::Range,
    sync::{LazyLock, Mutex, OnceLock},
};
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

/// Stand-ins for the runs, from a private plane that no bundled font covers.
const MARK: u32 = 0x10_0000;

/// Families to try first, for characters that many fonts share.
const PREFERRED: [&str; 4] = [
    "PingFang SC",
    "Noto Sans CJK SC",
    "Noto Sans SC",
    "Source Han Sans SC",
];

/// Whether a cluster is drawn as an emoji when nothing says otherwise.
static EMOJI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\p{Emoji_Presentation}|^\p{Regional_Indicator}|^\p{Emoji}\p{Emoji_Modifier}|^\p{Emoji}\x{fe0f}|\x{20e3}|^\p{Extended_Pictographic}\x{200d}",
    )
    .unwrap()
});
static SYSTEM: LazyLock<Faces> = LazyLock::new(|| {
    let mut fonts = Database::new();
    fonts.load_system_fonts();
    Faces::new(fonts)
});

/// The fonts that stand in for characters the bundled ones lack.
pub(super) struct Faces {
    fonts: Database,
    /// Every usable face, best first. Emoji fonts are kept apart.
    ranked: [Vec<ID>; 4],
    /// The faces with any character in each block of 256.
    blocks: OnceLock<HashMap<u32, HashSet<ID>>>,
    chosen: Mutex<HashMap<(String, bool), Option<ID>>>,
}

impl Faces {
    /// Reading every installed font is slow, so keep this off the main thread.
    pub fn system() -> &'static Self {
        &SYSTEM
    }

    pub fn new(fonts: Database) -> Self {
        let rank = |emoji: bool, bold: bool| {
            let mut faces: Vec<_> = fonts.faces().filter(|face| usable(face)).collect();
            faces.sort_by_cached_key(|face| score(&fonts, face, emoji, bold));
            faces.into_iter().map(|face| face.id).collect()
        };
        Self {
            ranked: [
                rank(false, false),
                rank(false, true),
                rank(true, false),
                rank(true, true),
            ],
            fonts,
            blocks: OnceLock::new(),
            chosen: Default::default(),
        }
    }

    fn choose(&self, cluster: &str, bold: bool) -> Option<ID> {
        let key = (cluster.to_owned(), bold);
        if let Some(&found) = self.chosen.lock().unwrap().get(&key) {
            return found;
        }
        let ranked = &self.ranked[2 * usize::from(is_emoji(cluster)) + usize::from(bold)];
        let blocks = self.blocks.get_or_init(|| blocks(&self.fonts));
        let first = cluster.chars().find(|&c| !invisible(c))?;
        let has = blocks.get(&(first as u32 >> 8))?;
        let tags = joining(first.script());
        let draws = |shaped: bool| {
            ranked.iter().copied().find(|&id| {
                has.contains(&id)
                    && covers(&self.fonts, id, cluster)
                    && (!shaped || shapes(&self.fonts, id, tags))
                    && self
                        .fonts
                        .face(id)
                        .is_some_and(|face| advance(cluster, face).is_some())
            })
        };
        // A font can have a joining script's letters and not know how to join them.
        let found = (!tags.is_empty())
            .then(|| draws(true))
            .flatten()
            .or_else(|| draws(false));
        self.chosen.lock().unwrap().insert(key, found);
        found
    }
}

fn blocks(fonts: &Database) -> HashMap<u32, HashSet<ID>> {
    let mut made: HashMap<u32, HashSet<ID>> = HashMap::new();
    for face in fonts.faces().filter(|face| usable(face)) {
        fonts.with_face_data(face.id, |data, index| {
            let parsed = ttf_parser::Face::parse(data, index).ok()?;
            let mut last = u32::MAX;
            for table in parsed.tables().cmap?.subtables {
                if table.is_unicode() {
                    table.codepoints(|c| {
                        if c >> 8 != last {
                            last = c >> 8;
                            made.entry(last).or_default().insert(face.id);
                        }
                    });
                }
            }
            Some(())
        });
    }
    made
}

/// The font tags of scripts whose letters change shape or place beside each
/// other. Newer fonts list only the second one.
fn joining(script: Script) -> &'static [&'static [u8; 4]] {
    match script {
        Script::Arabic => &[b"arab"],
        Script::Syriac => &[b"syrc"],
        Script::Nko => &[b"nko "],
        Script::Mongolian => &[b"mong"],
        Script::Devanagari => &[b"deva", b"dev2"],
        Script::Bengali => &[b"beng", b"bng2"],
        Script::Gurmukhi => &[b"guru", b"gur2"],
        Script::Gujarati => &[b"gujr", b"gjr2"],
        Script::Oriya => &[b"orya", b"ory2"],
        Script::Tamil => &[b"taml", b"tml2"],
        Script::Telugu => &[b"telu", b"tel2"],
        Script::Kannada => &[b"knda", b"knd2"],
        Script::Malayalam => &[b"mlym", b"mlm2"],
        Script::Sinhala => &[b"sinh"],
        Script::Khmer => &[b"khmr"],
        Script::Myanmar => &[b"mymr", b"mym2"],
        Script::Tibetan => &[b"tibt"],
        _ => &[],
    }
}

fn shapes(fonts: &Database, id: ID, tags: &[&[u8; 4]]) -> bool {
    fonts
        .with_face_data(id, |data, index| {
            let face = ttf_parser::Face::parse(data, index).ok()?;
            let tables = face.tables();
            let listed = tables.gsub.is_some_and(|gsub| {
                gsub.scripts
                    .into_iter()
                    .any(|record| tags.contains(&&record.tag.to_bytes()))
            });
            // Apple's own fonts keep their shaping in this table.
            Some(listed || tables.morx.is_some())
        })
        .flatten()
        .unwrap_or(false)
}

fn coloured(fonts: &Database, id: ID) -> bool {
    fonts
        .with_face_data(id, |data, index| {
            let face = ttf_parser::Face::parse(data, index).ok()?;
            let tables = face.tables();
            Some(
                tables.colr.is_some()
                    || tables.cbdt.is_some()
                    || tables.sbix.is_some()
                    || tables.svg.is_some(),
            )
        })
        .flatten()
        .unwrap_or(false)
}

/// Fonts that claim every character and draw a placeholder for it.
fn usable(face: &FaceInfo) -> bool {
    !face.families.iter().any(|(name, _)| {
        let name = name.to_lowercase();
        ["lastresort", "last resort", "adobe blank", "bmp fallback"]
            .iter()
            .any(|dud| name.contains(dud))
    })
}

fn score(fonts: &Database, face: &FaceInfo, emoji: bool, bold: bool) -> impl Ord + use<> {
    let name = face
        .families
        .first()
        .map_or("", |(name, _)| name)
        .to_owned();
    let wanted = if bold { SEMIBOLD.0 } else { Weight::NORMAL.0 };
    let named = name.to_lowercase().contains("emoji");
    (
        named != emoji,
        emoji && named && !coloured(fonts, face.id),
        !PREFERRED.contains(&name.as_str()),
        face.style != Style::Normal,
        face.stretch != Stretch::Normal,
        face.weight.0.abs_diff(wanted),
        name.starts_with('.'),
        face.monospaced,
        !name.starts_with("Noto Sans"),
        !name.contains("Sans"),
        name.len(),
        name,
    )
}

pub(crate) fn is_emoji(cluster: &str) -> bool {
    !cluster.contains('\u{fe0e}') && EMOJI.is_match(cluster)
}

/// Characters that shape their neighbours and draw nothing.
fn invisible(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{e0000}'..='\u{e0fff}')
}

fn reorders(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn has(face: &FaceInfo, cluster: &str) -> bool {
    let mut fonts = Database::new();
    let id = fonts.push_face_info(face.clone());
    covers(&fonts, id, cluster)
}

fn covers(fonts: &Database, id: ID, cluster: &str) -> bool {
    fonts
        .with_face_data(id, |data, index| {
            ttf_parser::Face::parse(data, index).is_ok_and(|face| {
                cluster
                    .chars()
                    .all(|c| invisible(c) || face.glyph_index(c).is_some())
            })
        })
        .unwrap_or(false)
}

/// A run's width in ems, or none if the face has nothing to draw for it.
fn advance(text: &str, face: &FaceInfo) -> Option<f32> {
    const SIZE: f32 = 100.;
    let mut fonts = Database::new();
    let id = fonts.push_face_info(face.clone());
    let options = usvg::Options {
        fontdb: fonts.into(),
        font_resolver: usvg::FontResolver {
            select_font: Box::new(move |_, _| Some(id)),
            select_fallback: Box::new(|_, _, _| None),
        },
        ..Default::default()
    };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><text xml:space="preserve" font-size="{SIZE}">{}</text></svg>"#,
        escaped(text)
    );
    let tree = usvg::Tree::from_str(&svg, &options).ok()?;
    let Some(usvg::Node::Text(drawn)) = tree.root().children().first() else {
        return None;
    };
    let whole = drawn
        .layouted()
        .iter()
        .flat_map(|span| &span.positioned_glyphs)
        .all(|glyph| glyph.id.0 != 0 || glyph.text.chars().all(invisible));
    (whole && drawn.flattened().has_children()).then(|| drawn.bounding_box().width() / SIZE)
}

/// Text in one font that the bundled ones cannot draw.
struct Run {
    mark: char,
    text: String,
    /// Its face, among those the drawing uses.
    face: usize,
    /// Where its `<text>` element ends in the source.
    end: usize,
    /// What the element itself sets and a sibling would not inherit.
    attributes: String,
    fill: Option<String>,
}

/// The rewritten SVG with the faces it names, or none if it needs no other font.
///
/// usvg reshapes a whole label in the fallback font, so an emoji would take the
/// digits beside it along. Here each run becomes a text of its own, over a gap
/// that keeps the rest of the label in place.
pub(super) fn rewrite(
    svg: &str,
    doc: &Document,
    bundled: &Database,
    faces: impl Fn() -> &'static Faces,
    parse: impl Fn(&str) -> Option<usvg::Tree>,
) -> Option<(String, Vec<FaceInfo>)> {
    let mut edits = Vec::new();
    let mut runs = Vec::new();
    let mut used = Vec::new();
    let mut known = HashMap::new();
    let taken: HashSet<char> = doc
        .descendants()
        .filter_map(|node| node.text())
        .flat_map(str::chars)
        .filter(|&c| is_mark(c))
        .collect();
    let mut marks = (MARK..MARK + 0xfffe)
        .filter_map(char::from_u32)
        .filter(|c| !taken.contains(c));
    for node in doc.descendants().filter(|node| node.is_text()) {
        let Some(owner) = node.ancestors().filter(|n| n.has_tag_name("text")).last() else {
            continue;
        };
        if svg[owner.range()].contains("<![CDATA[") {
            continue;
        }
        if let Some(edit) = split(
            node, owner, bundled, &faces, &mut marks, &mut runs, &mut used, &mut known,
        ) {
            edits.push(edit);
        }
    }
    if runs.is_empty() {
        return None;
    }

    let gapped = apply(svg, edits.clone());
    let mut placed = HashMap::new();
    find(parse(&gapped)?.root(), &mut placed);
    for run in &runs {
        // A hidden label has no place, and needs no text.
        if let Some(place) = placed.get(&run.mark) {
            edits.push((run.end..run.end, place.text(run)));
        }
    }
    Some((apply(svg, edits), used))
}

/// The family that names a face to the resolver.
pub(super) fn family(face: usize) -> String {
    format!("qrouton-face-{face}")
}

pub(super) fn is_mark(c: char) -> bool {
    c as u32 >= MARK
}

fn apply(svg: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    edits.sort_by_key(|(range, _)| range.start);
    let mut made = String::with_capacity(svg.len() + 128 * edits.len());
    let mut at = 0;
    for (range, text) in edits {
        made.push_str(&svg[at..range.start]);
        made.push_str(&text);
        at = range.end;
    }
    made.push_str(&svg[at..]);
    made
}

/// Splits one text node into runs, and returns what takes its place.
fn split(
    node: Node,
    owner: Node,
    bundled: &Database,
    faces: &impl Fn() -> &'static Faces,
    marks: &mut impl Iterator<Item = char>,
    runs: &mut Vec<Run>,
    used: &mut Vec<FaceInfo>,
    known: &mut HashMap<(String, bool, bool), Option<usize>>,
) -> Option<(Range<usize>, String)> {
    let text = node.text()?;
    if text.is_ascii() {
        return None;
    }
    let says = |word: &str| {
        // Ancestors outside the label have names of their own.
        let label = node.ancestors().take_while(|n| *n != owner);
        label.chain([owner]).any(|n| {
            ["class", "style", "font-family", "font-weight"]
                .iter()
                .filter_map(|name| n.attribute(*name))
                .any(|value| value.contains(word))
        })
    };
    let mono = says("mono");
    let heavy = node
        .ancestors()
        .find_map(|n| n.attribute("font-weight")?.parse::<u16>().ok());
    let bold = says("bold") || heavy.is_some_and(|weight| weight >= SEMIBOLD.0);
    let own = bundled.query(&Query {
        families: &[Family::Name(if mono { MONO } else { TEXT })],
        ..Default::default()
    })?;
    let drawn = |cluster: &str| !is_emoji(cluster) && covers(bundled, own, cluster);
    let mut choose = |cluster: &str, used: &mut Vec<FaceInfo>| -> Option<usize> {
        *known
            .entry((cluster.to_owned(), bold, mono))
            .or_insert_with(|| {
                if drawn(cluster) {
                    return None;
                }
                let ours = (!is_emoji(cluster))
                    .then(|| {
                        bundled
                            .faces()
                            .find(|face| covers(bundled, face.id, cluster))
                    })
                    .flatten();
                let face = ours.or_else(|| {
                    let faces = faces();
                    faces.fonts.face(faces.choose(cluster, bold)?)
                })?;
                let at = used.iter().position(|other| same(other, face));
                Some(at.unwrap_or_else(|| {
                    used.push(face.clone());
                    used.len() - 1
                }))
            })
    };
    let first = runs.len();
    let mut made = String::new();
    let mut shown = Vec::new();
    for (range, rtl) in visual(text) {
        let mut pieces: Vec<(String, Option<usize>)> = Vec::new();
        for cluster in text[range].graphemes(true) {
            let mut face = choose(cluster, used);
            // A mark that many scripts share belongs to the word it is in.
            if let (Some(_), Some((_, Some(last)))) = (face, pieces.last())
                && !is_emoji(cluster)
                && cluster.chars().all(|c| c.script() == Script::Common)
                && has(&used[*last], cluster)
            {
                face = Some(*last);
            }
            match pieces.last_mut() {
                Some((piece, last)) if *last == face && !(rtl && face.is_none()) => {
                    piece.push_str(cluster)
                }
                // This piece goes back into left-to-right text, already in place.
                _ if rtl && face.is_none() => pieces.push((mirrored(cluster), face)),
                _ => pieces.push((cluster.to_owned(), face)),
            }
        }
        if rtl {
            pieces.reverse();
        }
        shown.extend(pieces);
    }
    for (piece, face) in shown {
        let run = face.and_then(|face| Some((advance(&piece, &used[face])?, face)));
        let Some(((width, face), mark)) = run.and_then(|run| Some((run, marks.next()?))) else {
            // The pieces are in place already, so nothing may reorder them again.
            made.push_str(&escaped(&piece.replace(reorders, "")));
            continue;
        };
        // The mark is too small to see. Its spacing makes the gap, which
        // usvg leaves off the last character, so another follows it.
        let _ = write!(
            made,
            r#"<tspan font-size="1%" letter-spacing="{}em">{mark}</tspan><tspan font-size="1%" letter-spacing="0">&#160;</tspan>"#,
            width * 100.
        );
        runs.push(Run {
            mark,
            text: piece,
            face,
            end: owner.range().end,
            attributes: ["transform", "opacity", "visibility"]
                .iter()
                .filter_map(|name| {
                    let value = owner.attribute(*name)?;
                    Some(format!(r#" {name}="{}""#, escaped(value)))
                })
                .collect(),
            fill: node
                .ancestors()
                .find_map(|n| n.attribute("fill"))
                .map(str::to_owned),
        });
    }
    (runs.len() > first).then(|| (node.range(), made))
}

fn same(a: &FaceInfo, b: &FaceInfo) -> bool {
    (&a.post_script_name, a.index, a.weight) == (&b.post_script_name, b.index, b.weight)
}

fn mirrored(cluster: &str) -> String {
    const PAIRS: [(char, char); 7] = [
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('<', '>'),
        ('«', '»'),
        ('‹', '›'),
        ('≤', '≥'),
    ];
    let swap = |c| {
        PAIRS.iter().find_map(|&(open, close)| match c {
            _ if c == open => Some(close),
            _ if c == close => Some(open),
            _ => None,
        })
    };
    cluster.chars().map(|c| swap(c).unwrap_or(c)).collect()
}

/// The text's stretches in the order they are drawn, and which run right to left.
fn visual(text: &str) -> Vec<(Range<usize>, bool)> {
    let bidi = unicode_bidi::BidiInfo::new(text, Some(unicode_bidi::Level::ltr()));
    let mut made = Vec::new();
    for paragraph in &bidi.paragraphs {
        let (levels, ranges) = bidi.visual_runs(paragraph, paragraph.range.clone());
        made.extend(ranges.into_iter().map(|range| {
            let rtl = levels[range.start].is_rtl();
            (range, rtl)
        }));
    }
    made
}

struct Place {
    x: f32,
    y: f32,
    size: f32,
    /// None for a gradient or a pattern.
    fill: Option<String>,
    opacity: f32,
}

impl Place {
    fn text(&self, run: &Run) -> String {
        // usvg renames the gradients it reads, so name the source's own.
        let fill = match (&self.fill, &run.fill) {
            (Some(colour), _) => colour.clone(),
            (None, Some(source)) => escaped(source),
            (None, None) => "none".into(),
        };
        format!(
            r#"<text xml:space="preserve" x="{}" y="{}" fill="{fill}"{} style="font-family:{};font-size:{}px;font-weight:normal;font-style:normal;text-anchor:start;letter-spacing:0;fill-opacity:{}">{}</text>"#,
            self.x,
            self.y,
            run.attributes,
            family(run.face),
            self.size,
            self.opacity,
            escaped(&run.text)
        )
    }
}

fn find(group: &usvg::Group, placed: &mut HashMap<char, Place>) {
    for node in group.children() {
        match node {
            usvg::Node::Group(group) => find(group, placed),
            usvg::Node::Text(text) => {
                for span in text.layouted() {
                    for glyph in &span.positioned_glyphs {
                        let Some(mark) = glyph.text.chars().find(|&c| is_mark(c)) else {
                            continue;
                        };
                        let at = glyph.transform();
                        let (fill, opacity) = match &span.fill {
                            Some(fill) => (paint(fill.paint()), fill.opacity().get()),
                            None => (Some("none".into()), 1.),
                        };
                        placed.insert(
                            mark,
                            Place {
                                x: at.tx,
                                y: at.ty,
                                size: glyph.font_size() * 100.,
                                fill,
                                opacity,
                            },
                        );
                    }
                }
            }
            _ => (),
        }
    }
}

fn paint(paint: &Paint) -> Option<String> {
    match paint {
        Paint::Color(c) => Some(format!("#{:02x}{:02x}{:02x}", c.red, c.green, c.blue)),
        _ => None,
    }
}

fn escaped(text: &str) -> String {
    let mut made = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => made.push_str("&amp;"),
            '<' => made.push_str("&lt;"),
            '>' => made.push_str("&gt;"),
            '"' => made.push_str("&quot;"),
            '\u{a0}' => made.push_str("&#160;"),
            c => made.push(c),
        }
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svg::Drawing;

    const EMOJI_FONT: &str = "Test Emoji";
    const OTHER_FONT: &str = "Test Sans";

    fn faces(files: &[&[u8]]) -> &'static Faces {
        let mut fonts = Database::new();
        for file in files {
            fonts.load_font_data(file.to_vec());
        }
        Box::leak(Box::new(Faces::new(fonts)))
    }
    fn stand_ins() -> &'static Faces {
        faces(&[
            include_bytes!("../../tests/fixtures/fallback/TestEmoji.ttf"),
            include_bytes!("../../tests/fixtures/fallback/TestSans.ttf"),
        ])
    }
    fn label(text: &str) -> String {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="40"><style>.b{{font-family:"d2-1-font-bold"}}</style><text class="b" x="200" y="20" style="text-anchor:middle;font-size:16px" fill="#00ff00">{text}</text></svg>"##
        )
    }
    /// Each glyph's family, text and place, without the gaps.
    fn glyphs(drawing: &Drawing) -> Vec<(String, String, f32)> {
        fn walk(group: &usvg::Group, fonts: &Database, made: &mut Vec<(String, String, f32)>) {
            for node in group.children() {
                match node {
                    usvg::Node::Group(group) => walk(group, fonts, made),
                    usvg::Node::Text(text) => {
                        for span in text.layouted() {
                            for glyph in &span.positioned_glyphs {
                                if glyph.font_size() > 1. {
                                    let face = fonts.face(glyph.font).unwrap();
                                    made.push((
                                        face.families[0].0.clone(),
                                        glyph.text.clone(),
                                        glyph.transform().tx,
                                    ));
                                }
                            }
                        }
                    }
                    _ => (),
                }
            }
        }
        let mut made = Vec::new();
        walk(drawing.tree.root(), drawing.tree.fontdb(), &mut made);
        made.sort_by(|a, b| a.2.total_cmp(&b.2));
        made
    }
    fn from(family: &str, drawn: &[(String, String, f32)]) -> String {
        let of = drawn.iter().filter(|glyph| glyph.0 == family);
        of.map(|glyph| glyph.1.as_str()).collect()
    }

    // Emoji and Chinese fonts have digits and Latin too, and usvg would use them.
    #[test]
    fn only_missing_characters_leave_the_bundled_font() {
        for (text, family, theirs, ours) in [
            ("Ship 🚀 12", EMOJI_FONT, "🚀", "Ship  12"),
            ("🚀 3", EMOJI_FONT, "🚀", " 3"),
            ("3 ✅", EMOJI_FONT, "✅", "3 "),
            ("服务器 Server 12", OTHER_FONT, "服务器", " Server 12"),
            ("★ ❤ → é", OTHER_FONT, "", "★ ❤ → é"),
        ] {
            let drawn = glyphs(&Drawing::parse_with(&label(text), stand_ins).unwrap());
            assert_eq!(from(family, &drawn), theirs, "{text}");
            assert_eq!(from(TEXT, &drawn), ours, "{text}");
        }

        // Inter has the star. The code beside it stays in its own font.
        let code = label("ab ★").replace("font-bold", "font-mono");
        let code = code.replace(r#"class="b""#, r#"class="b text-mono""#);
        let drawn = glyphs(&Drawing::parse_with(&code, stand_ins).unwrap());
        assert_eq!(from(MONO, &drawn), "ab ");
        assert_eq!(from(TEXT, &drawn), "★");
    }

    // usvg gives up on a label whose fallback font makes fewer glyphs of it.
    #[test]
    fn joined_emoji_stay_whole_among_words() {
        for emoji in ["👨‍👩‍👧", "👍🏽", "🇪🇸", "1️⃣", "❤️"] {
            for (text, ours) in [
                (emoji.to_owned(), ""),
                (format!("A {emoji} 1"), "A  1"),
                (format!("{emoji}{emoji}"), ""),
            ] {
                let drawn = glyphs(&Drawing::parse_with(&label(&text), stand_ins).unwrap());
                let theirs: Vec<_> = drawn.iter().filter(|glyph| glyph.0 == EMOJI_FONT).collect();
                assert_eq!(theirs.len(), text.matches(emoji).count(), "{text}");
                assert!(theirs.iter().all(|glyph| glyph.1 == emoji), "{text}");
                assert_eq!(from(TEXT, &drawn), ours, "{text}");
            }
        }
    }

    // A gap of the wrong width pushes the words off centre or under the emoji.
    #[test]
    fn a_label_stays_centred_around_its_emoji() {
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.3, "{a} is not {b}");
        let drawn = glyphs(&Drawing::parse_with(&label("🚀🚀"), stand_ins).unwrap());
        near(drawn[0].2, 180.);
        near(drawn[1].2, 200.);
        let drawn = glyphs(&Drawing::parse_with(&label("A🚀A"), stand_ins).unwrap());
        near(drawn[1].2, 190.);
        near(drawn[2].2, 210.);
        let left = drawn[0].2;
        let plain = glyphs(&Drawing::parse_with(&label("AA"), stand_ins).unwrap());
        near(left, plain[0].2 - 10.);
    }

    // Splitting a label by font must not leave right-to-left words in reading order.
    #[test]
    fn right_to_left_text_keeps_its_visual_order() {
        let order = |text: &str| -> String {
            let drawn = glyphs(&Drawing::parse_with(&label(text), stand_ins).unwrap());
            drawn.iter().map(|glyph| glyph.1.as_str()).collect()
        };
        assert_eq!(order("A שלום A"), "A םולש A");
        assert_eq!(order("שלום 12 של"), "לש 12 םולש");
        assert_eq!(order("שלום 🚀 של"), "לש 🚀 םולש");
        assert_eq!(order("שלום, (של)!"), "(לש) ,םולש!");
        assert_eq!(order("\u{2067}שלום (ש)\u{2069} (A)"), "(ש) םולש (A)");
    }

    // A machine without the font must still show the rest of the label.
    #[test]
    fn a_character_no_font_has_leaves_the_rest_of_the_label() {
        for text in ["Ship 🚀 12", "👨‍👩‍👧", "A 服 שלום 🇪🇸 1️⃣ B"] {
            let drawing = Drawing::parse_with(&label(text), || faces(&[])).unwrap();
            let drawn = glyphs(&drawing);
            assert!(drawn.iter().all(|glyph| glyph.0 == TEXT), "{text}");
            assert!(drawing.image(400.).is_some());
        }
        let drawing = Drawing::parse_with(&label("Ship 🚀 12"), || faces(&[])).unwrap();
        assert_eq!(from(TEXT, &glyphs(&drawing)), "Ship 🚀 12");
    }

    // Reading every installed font takes long enough to see.
    #[test]
    fn ordinary_text_never_asks_for_the_systems_fonts() {
        let asked = || -> &'static Faces { panic!("the system's fonts were loaded") };
        for text in ["Order é Ж λ → ★ — “ok”", "a&#160;b &amp; c", ""] {
            Drawing::parse_with(&label(text), asked).unwrap();
        }
    }

    // The colour comes from the label's own fill, which the run does not inherit.
    #[test]
    fn an_emoji_is_drawn_in_its_own_colours_and_text_in_its_labels() {
        let count = |text: &str, colour: [u8; 4]| {
            let drawing = Drawing::parse_with(&label(text), stand_ins).unwrap();
            let image = drawing.image(400.).unwrap();
            let pixels = image.as_bytes(0).unwrap().chunks_exact(4);
            pixels.filter(|pixel| *pixel == colour).count()
        };
        let (red, green) = ([0, 0, 255, 255], [0, 255, 0, 255]);
        assert!(count("🚀", red) > 100);
        assert_eq!(count("🚀", green), 0);
        assert!(count("服", green) > 50);

        let gradient = label("A 服").replace(r##"fill="#00ff00""##, r#"fill="url('#shade')""#);
        let gradient = gradient.replace(
            "<style>",
            r##"<defs><linearGradient id="shade"><stop stop-color="#00ff00"/><stop offset="1" stop-color="#00ff28"/></linearGradient></defs><style>"##,
        );
        let shown = |svg: &str| {
            let image = Drawing::parse_with(svg, stand_ins)
                .unwrap()
                .image(400.)
                .unwrap();
            let pixels = image.as_bytes(0).unwrap().chunks_exact(4);
            pixels
                .filter(|p| p[0] < 0x30 && p[1] > 0xf0 && p[3] == 0xff)
                .count()
        };
        assert!(shown(&gradient) > shown(&label("A")) + 50);
        let faded = label("服").replace("<text ", r#"<text opacity="0" "#);
        assert_eq!(shown(&faded), 0);
    }

    // Both fonts have the characters. One lacks colour, the other cannot join letters.
    #[test]
    fn a_font_that_draws_a_character_properly_beats_a_shorter_name() {
        let plain = include_bytes!("../../tests/fixtures/fallback/Sans.ttf");
        let emoji = include_bytes!("../../tests/fixtures/fallback/TestEmoji.ttf");
        let sans = include_bytes!("../../tests/fixtures/fallback/TestSans.ttf");
        let mut fonts = Database::new();
        fonts.load_font_data(plain.to_vec());
        let mut monochrome = fonts.faces().next().unwrap().clone();
        monochrome.families[0].0 = "Emoji".into();
        fonts.push_face_info(monochrome);
        fonts.load_font_data(emoji.to_vec());
        fonts.load_font_data(sans.to_vec());
        let ranked = Faces::new(fonts);
        let chosen = |text| {
            let id = ranked.choose(text, false).unwrap();
            ranked.fonts.face(id).unwrap().families[0].0.clone()
        };
        assert_eq!(chosen("🚀"), EMOJI_FONT);
        assert_eq!(chosen("س"), OTHER_FONT);
        assert_eq!(chosen("த"), OTHER_FONT);

        // The stretch mark belongs to no script, and splits a word if it moves.
        let both = || faces(&[plain, sans]);
        let drawn = glyphs(&Drawing::parse_with(&label("سـل"), both).unwrap());
        assert!(drawn.iter().all(|glyph| glyph.0 == OTHER_FONT), "{drawn:?}");
    }

    // Pasted Apple symbols sit in the range the marks come from.
    #[test]
    fn a_private_character_is_not_taken_for_a_mark() {
        let drawn = glyphs(&Drawing::parse_with(&label("🚀 \u{100000} 服"), stand_ins).unwrap());
        let order: Vec<_> = drawn.iter().map(|glyph| glyph.1.as_str()).collect();
        assert_eq!(order, ["🚀", " ", "\u{100000}", " ", "服"]);
    }

    // Apple's covers every character, and would beat a real font for some.
    #[test]
    fn a_font_of_placeholders_is_never_chosen() {
        let mut fonts = Database::new();
        fonts.load_font_data(include_bytes!("../../tests/fixtures/fallback/TestSans.ttf").to_vec());
        let mut face = fonts.faces().next().unwrap().clone();
        face.families[0].0 = ".LastResort".into();
        let mut fonts = Database::new();
        fonts.push_face_info(face);
        assert_eq!(Faces::new(fonts).choose("服", false), None);
    }
}
