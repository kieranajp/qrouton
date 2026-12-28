use super::{
    Slides, Tab,
    draw::COPY,
    layout::{EMOJI, Extent, Source},
    presentation::Presentation,
};
use crate::{
    diagrams::{Diagrams, Drawn, Picture},
    gallery::media::{self as gallery, INVALID, MISSING, UNSUPPORTED},
    session::Rpc,
    strings::slides as words,
    svg::Drawing,
};
use gpui::{App, Context, EntityId, RenderImage};
use image::{ImageBuffer, Rgba, imageops};
use qrouton_rpc::v1::{self, RenderedDiagram, asset_ref::Asset};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    ops::Range,
    os::unix::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
    rc::Rc,
    sync::Arc,
};
use tokio::task::AbortHandle;
use tonic::Status;

const SVG: &str = "image/svg+xml";
/// The width of a picture kept for a tile. It stays sharp at twice the interface size.
const TILE: f32 = 344.;

/// Decodes a path the deck wrote. It must start from the deck's folder.
fn relative(src: &str) -> Result<Vec<u8>, &'static str> {
    let src = src.trim();
    let scheme = src.split_once(':').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    });
    if src.starts_with("//") || src.starts_with("http:") || src.starts_with("https:") {
        return Err(words::REMOTE);
    }
    if scheme {
        return Err(words::OUTSIDE);
    }
    let end = src.find(['?', '#']).unwrap_or(src.len());
    let raw = &src.as_bytes()[..end];
    let mut path = Vec::with_capacity(end);
    let mut at = 0;
    while at < end {
        let escaped = (raw[at] == b'%').then(|| hex(raw.get(at + 1..at + 3)?));
        if let Some(byte) = escaped.flatten() {
            path.push(byte);
            at += 3;
        } else {
            path.push(raw[at]);
            at += 1;
        }
    }
    if path.is_empty() {
        return Err(MISSING);
    }
    if path[0] == b'/' || path.contains(&0) {
        return Err(words::OUTSIDE);
    }
    Ok(path)
}

fn hex(pair: &[u8]) -> Option<u8> {
    let digit = |byte: u8| char::from(byte).to_digit(16);
    Some((digit(pair[0])? * 16 + digit(pair[1])?) as u8)
}

/// The daemon names no type for a deck's files, so the extension does.
fn media_type(path: &[u8]) -> Option<&'static str> {
    let path = Path::new(OsStr::from_bytes(path));
    if path.extension()?.eq_ignore_ascii_case("svg") {
        return Some(SVG);
    }
    gallery::media_type(path)
}

fn image_type(path: &[u8]) -> Result<&'static str, &'static str> {
    media_type(path)
        .filter(|mime| mime.starts_with("image/"))
        .ok_or(UNSUPPORTED)
}

/// A picture's path and type, or why it is never asked for.
fn locate(src: &str) -> Result<(Vec<u8>, &'static str), &'static str> {
    let path = relative(src)?;
    let mime = image_type(&path)?;
    Ok((path, mime))
}

fn reference(token: &str, path: &[u8]) -> v1::AssetRef {
    v1::AssetRef {
        token: token.into(),
        asset: Some(Asset::DeckPath(path.to_vec())),
    }
}

/// A decoded picture, and its size before any shrinking.
struct Raster {
    image: Arc<RenderImage>,
    size: (f32, f32),
}

impl Raster {
    fn own(&self) -> (u32, u32) {
        let size = self.image.size(0);
        (size.width.0 as u32, size.height.0 as u32)
    }
}

impl Drawn for Raster {
    fn size(&self) -> (f32, f32) {
        self.size
    }
    fn pixels(&self, width: f32) -> (u32, u32) {
        let (w, h) = self.own();
        let width = (width.round() as u32).max(1);
        if width >= w || self.image.frame_count() > 1 {
            return (w, h);
        }
        let height = (h as f32 * width as f32 / w as f32).round() as u32;
        (width, height.max(1))
    }
    fn image(&self, width: f32) -> Option<Arc<RenderImage>> {
        let (w, h) = self.own();
        let (width, height) = self.pixels(width);
        if (width, height) == (w, h) {
            return Some(self.image.clone());
        }
        let full = ImageBuffer::<Rgba<u8>, _>::from_raw(w, h, self.image.as_bytes(0)?)?;
        let small = imageops::resize(&full, width, height, imageops::FilterType::Triangle);
        Some(Arc::new(RenderImage::new([image::Frame::new(small)])))
    }
}

enum Art {
    Drawing(Drawing),
    Raster(Raster),
}

impl Art {
    fn read(bytes: &[u8], mime: &str) -> Result<Self, &'static str> {
        if mime != SVG {
            let image = gallery::decode(bytes, mime, false)?;
            let size = image.size(0);
            return Ok(Self::Raster(Raster {
                size: (size.width.0 as f32, size.height.0 as f32),
                image,
            }));
        }
        let text = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
        let drawing = Drawing::parse(text).map_err(|_| INVALID)?;
        if drawing.names_a_file {
            return Err(words::OUTSIDE_SVG);
        }
        Ok(Self::Drawing(drawing))
    }
    /// Keeps only what a tile shows.
    fn shrunk(self) -> Self {
        match self {
            Self::Raster(raster) => match raster.image(TILE) {
                Some(image) => Self::Raster(Raster { image, ..raster }),
                None => Self::Raster(raster),
            },
            drawing => drawing,
        }
    }
    fn extent(&self) -> Extent {
        let ((width, height), text) = match self {
            Self::Drawing(drawing) => (drawing.size(), drawing.smallest_text()),
            Self::Raster(raster) => (raster.size, None),
        };
        Extent::Ready {
            width,
            height,
            text,
        }
    }
    fn picture(self, owner: EntityId) -> Rc<Picture> {
        Rc::new(match self {
            Self::Drawing(drawing) => Picture::new(drawing, owner),
            Self::Raster(raster) => Picture::new(raster, owner),
        })
    }
}

fn emoji(cluster: &str) -> Option<Drawing> {
    let side = 100. * EMOJI;
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}"><text x="{}" y="100" font-size="100" text-anchor="middle">{cluster}</text></svg>"#,
        side / 2.
    );
    Drawing::parse(&svg).ok()
}

struct Loaded {
    version: Vec<u8>,
    /// The picture, or none if the known version is still current.
    art: Option<Result<Art, &'static str>>,
}

async fn load(
    rpc: Rpc,
    asset: v1::AssetRef,
    mime: &'static str,
    known: Option<Vec<u8>>,
    full: bool,
) -> Result<Loaded, Status> {
    let info = gallery::stat(&rpc, asset.clone()).await?;
    let version = info.version.clone();
    if known.is_some_and(|known| known == version) {
        return Ok(Loaded { version, art: None });
    }
    let permit = gallery::decoder().await;
    let art = match gallery::fetch(&rpc, asset, &info).await? {
        Err(reason) => Err(reason),
        Ok(bytes) => tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let art = Art::read(&bytes, mime)?;
            Ok(if full { art } else { art.shrunk() })
        })
        .await
        .map_err(|_| Status::data_loss(INVALID))?,
    };
    Ok(Loaded {
        version,
        art: Some(art),
    })
}

pub(super) struct Job(pub AbortHandle);

impl Drop for Job {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Default)]
struct File {
    /// Kept without its picture, so that a layout does not move.
    extent: Option<Extent>,
    version: Vec<u8>,
    picture: Option<Rc<Picture>>,
    full: bool,
    /// Whether the version was read since the slide appeared.
    checked: bool,
    /// Whether that check failed and the picture was kept.
    kept: bool,
    job: Option<Job>,
    serial: u64,
}

struct Diagram {
    reply: Arc<RenderedDiagram>,
    extent: Extent,
    picture: Option<Rc<Picture>>,
}

/// The pictures of one deck.
#[derive(Default)]
pub(super) struct Media {
    token: String,
    files: HashMap<String, File>,
    diagrams: HashMap<String, Diagram>,
    /// Whether the daemon could not be asked for the diagrams.
    undrawn: bool,
    emoji: HashMap<(String, u32), Option<Rc<Picture>>>,
}

impl Media {
    pub fn extent(&self, source: &Source) -> Extent {
        match source {
            Source::File(src) => match locate(src) {
                Err(reason) => Extent::Failed(reason.into()),
                Ok(_) => self
                    .files
                    .get(src)
                    .and_then(|file| file.extent.clone())
                    .unwrap_or(Extent::Waiting),
            },
            Source::Diagram(source) => match self.diagrams.get(source) {
                Some(diagram) => diagram.extent.clone(),
                None if self.undrawn => Extent::Failed(words::NO_REQUEST.into()),
                None => Extent::Waiting,
            },
            Source::Emoji(..) => Extent::Waiting,
        }
    }

    pub fn picture(&self, source: &Source) -> Option<Rc<Picture>> {
        match source {
            Source::File(src) => self.files.get(src)?.picture.clone(),
            Source::Diagram(source) => self.diagrams.get(source)?.picture.clone(),
            Source::Emoji(cluster, size) => self.emoji.get(&(cluster.clone(), *size))?.clone(),
        }
    }

    /// Takes a new token, and asks for every file's version again.
    pub fn renew(&mut self, token: &str) {
        self.token = token.into();
        self.recheck(|_| true);
    }

    /// Asks again for what a lost connection failed or will never answer.
    pub fn abandon(&mut self) {
        for file in self.files.values_mut() {
            file.job = None;
            file.serial = 0;
            file.checked = false;
        }
    }

    pub fn recheck(&mut self, which: impl Fn(&str) -> bool) {
        for (src, file) in &mut self.files {
            if which(src) {
                file.checked = false;
            }
        }
    }

    /// Frees the pictures that `keep` does not name, and the bitmaps of slides not in `slides`.
    pub fn prune(&mut self, keep: &HashSet<Source>, slides: Range<usize>, cx: &mut App) {
        for picture in keep.iter().filter_map(|source| self.picture(source)) {
            picture.keep(|(slide, _)| slide >= COPY || slides.contains(&slide), cx);
        }
        let mut freed = Vec::new();
        for (src, file) in &mut self.files {
            if !keep.contains(&Source::File(src.clone())) {
                if file.job.take().is_some() {
                    // The cancelled job still replies.
                    file.serial = 0;
                }
                freed.extend(file.picture.take());
            }
        }
        for (source, diagram) in &self.diagrams {
            if !keep.contains(&Source::Diagram(source.clone()))
                && let Some(picture) = &diagram.picture
            {
                picture.release(cx);
            }
        }
        self.emoji.retain(|(cluster, size), picture| {
            let kept = keep.contains(&Source::Emoji(cluster.clone(), *size));
            if !kept {
                freed.extend(picture.take());
            }
            kept
        });
        for picture in freed {
            picture.release(cx);
        }
    }

    pub fn clear(&mut self, cx: &mut App) {
        self.prune(&HashSet::new(), 0..0, cx);
        self.diagrams.clear();
    }
}

/// The tab with this ID, which a talk can be holding.
fn find_tab<'a>(
    talk: &'a mut Option<Presentation>,
    tabs: &'a mut HashMap<String, Tab>,
    id: &str,
) -> Option<&'a mut Tab> {
    match talk {
        Some(talk) if talk.id == id => Some(&mut talk.tab),
        _ => tabs.get_mut(id),
    }
}

impl Slides {
    /// Loads what a source needs, unless it is here or on its way.
    pub(super) fn want(&mut self, id: &str, source: &Source, full: bool, cx: &mut Context<Self>) {
        match source {
            Source::File(src) => self.want_file(id, src, full, cx),
            Source::Emoji(cluster, size) => self.want_emoji(id, cluster, *size, cx),
            Source::Diagram(_) => (),
        }
    }

    fn want_file(&mut self, id: &str, src: &str, full: bool, cx: &mut Context<Self>) {
        let Some(tab) = find_tab(&mut self.talk, &mut self.tabs, id) else {
            return;
        };
        let Ok((path, mime)) = locate(src) else {
            return;
        };
        let file = tab.media.files.entry(src.to_owned()).or_default();
        let held = file.picture.is_some() && (file.full || !full);
        let failed = matches!(file.extent, Some(Extent::Failed(_)));
        if file.job.is_some()
            || file.checked && (held || failed || file.kept && file.picture.is_some())
        {
            return;
        }
        let Some(rpc) = &self.rpc else {
            return;
        };
        let known = held.then(|| file.version.clone());
        let asset = reference(&tab.media.token, &path);
        self.serial += 1;
        let serial = self.serial;
        let (tab, name) = (id.to_owned(), src.to_owned());
        let job = rpc.dispatch(
            cx,
            move |rpc| load(rpc, asset, mime, known, full),
            move |this, result, cx| {
                let owner = cx.entity_id();
                let Some(tab) = find_tab(&mut this.talk, &mut this.tabs, &tab) else {
                    return;
                };
                let audience = tab.audience;
                let Some(file) =
                    (tab.media.files.get_mut(&name)).filter(|file| file.serial == serial)
                else {
                    return;
                };
                file.job = None;
                file.checked = true;
                file.kept = false;
                let held = audience && file.picture.is_some();
                let art = match result {
                    // An audience keeps the picture it has.
                    Err(_) if held => {
                        file.kept = true;
                        return;
                    }
                    Ok(loaded) => {
                        file.version = loaded.version;
                        let Some(art) = loaded.art else {
                            return;
                        };
                        art
                    }
                    Err(_) => Err(MISSING),
                };
                let old = match art {
                    Ok(art) => {
                        file.extent = Some(art.extent());
                        file.full = full;
                        file.picture.replace(art.picture(owner))
                    }
                    Err(reason) => {
                        file.extent = Some(Extent::Failed(reason.into()));
                        file.picture.take()
                    }
                };
                if let Some(old) = old {
                    old.release(cx);
                }
            },
        );
        file.job = Some(Job(job));
        file.serial = serial;
    }

    fn want_emoji(&mut self, id: &str, cluster: &str, size: u32, cx: &mut Context<Self>) {
        let Some(tab) = find_tab(&mut self.talk, &mut self.tabs, id) else {
            return;
        };
        let key = (cluster.to_owned(), size);
        if tab.media.emoji.contains_key(&key) {
            return;
        }
        tab.media.emoji.insert(key.clone(), None);
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let cluster = key.0.clone();
            let drawing = cx
                .background_executor()
                .spawn(async move { emoji(&cluster) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let owner = cx.entity_id();
                if let Some(slot) = find_tab(&mut this.talk, &mut this.tabs, &id)
                    .and_then(|tab| tab.media.emoji.get_mut(&key))
                    && let Some(drawing) = drawing
                {
                    *slot = Some(Rc::new(Picture::new(drawing, owner)));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Takes the daemon's drawings for a deck's fences.
    pub(super) fn drawn(&mut self, id: &str, replies: Option<&Diagrams>, cx: &mut Context<Self>) {
        let Some(tab) = find_tab(&mut self.talk, &mut self.tabs, id) else {
            return;
        };
        let undrawn = replies.is_some_and(|r| r.failed);
        if tab.media.undrawn != undrawn {
            tab.media.undrawn = undrawn;
            cx.notify();
        }
        let deck = tab.deck.clone();
        let fences = deck.diagrams();
        tab.media.diagrams.retain(|source, diagram| {
            let kept = fences.iter().any(|(_, other)| other == source);
            if !kept && let Some(picture) = &diagram.picture {
                picture.release(cx);
            }
            kept
        });
        let Some(replies) = replies else {
            return;
        };
        for (line, source) in fences {
            let Some(reply) = replies.drawings.get(&(line as i32)) else {
                continue;
            };
            if let Some(held) = tab.media.diagrams.get_mut(source)
                && held.reply.svg == reply.svg
                && held.reply.error == reply.error
            {
                continue;
            }
            cx.notify();
            if !reply.error.is_empty() {
                let old = tab.media.diagrams.insert(
                    source.to_owned(),
                    Diagram {
                        reply: reply.clone(),
                        extent: Extent::Failed(reply.error.clone()),
                        picture: None,
                    },
                );
                if let Some(picture) = old.and_then(|old| old.picture) {
                    picture.release(cx);
                }
                continue;
            }
            let held = tab.media.diagrams.remove(source);
            tab.media.diagrams.insert(
                source.to_owned(),
                Diagram {
                    reply: reply.clone(),
                    extent: held
                        .as_ref()
                        .map_or(Extent::Waiting, |held| held.extent.clone()),
                    picture: held.and_then(|held| held.picture),
                },
            );
            let (id, source, reply) = (id.to_owned(), source.to_owned(), reply.clone());
            cx.spawn(async move |this, cx| {
                let svg = reply.clone();
                let drawing = cx
                    .background_executor()
                    .spawn(async move { Drawing::parse(&svg.svg).ok().map(Drawing::trimmed) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let owner = cx.entity_id();
                    let Some(held) = find_tab(&mut this.talk, &mut this.tabs, &id)
                        .and_then(|tab| tab.media.diagrams.get_mut(&source))
                        .filter(|held| Arc::ptr_eq(&held.reply, &reply))
                    else {
                        return;
                    };
                    let art = drawing.map(Art::Drawing);
                    held.extent = art.as_ref().map_or_else(
                        || Extent::Failed(crate::strings::DIAGRAM_FAILED.into()),
                        Art::extent,
                    );
                    let old =
                        std::mem::replace(&mut held.picture, art.map(|art| art.picture(owner)));
                    if let Some(old) = old {
                        old.release(cx);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

/// Where a video is, from the session's folder. Leaving it is refused.
pub(super) fn beside(deck: &str, src: &str) -> Option<PathBuf> {
    let path = relative(src).ok()?;
    let mut found = Path::new(deck).parent()?.to_owned();
    for part in Path::new(OsStr::from_bytes(&path)).components() {
        match part {
            Component::Normal(name) => found.push(name),
            Component::CurDir => (),
            Component::ParentDir if found.pop() => (),
            _ => return None,
        }
    }
    Some(found)
}

/// Opens a deck's video in the person's own player.
pub(super) async fn play(
    here: crate::machine::Here,
    rpc: Rpc,
    token: String,
    src: String,
    deck: String,
    root: PathBuf,
) -> Result<(), Status> {
    use crate::{capabilities, gallery::files};
    let path = relative(&src).map_err(|_| files::unavailable())?;
    let mut info = gallery::stat(&rpc, reference(&token, &path)).await?;
    info.media_type = media_type(&path).unwrap_or_default().into();
    let source = beside(&deck, &src).ok_or_else(files::unavailable)?;
    let text = |path: &Path| path.to_str().map(str::to_owned);
    let item = v1::DocumentAsset {
        path: text(&root.join(&source)).ok_or_else(files::unavailable)?,
        source: text(&source).ok_or_else(files::unavailable)?,
        kind: "video".into(),
        ..Default::default()
    };
    let version = info.version.clone();
    let path =
        tokio::task::spawn_blocking(move || files::checked_path(&root, &item, &version, &info))
            .await
            .map_err(|_| files::unavailable())??;
    if !rpc.active() {
        return Err(files::unavailable());
    }
    capabilities::open_video(here, path).await
}

/// Reads one of a deck's files the way a slide does.
pub struct Probe;

impl Probe {
    /// The picture's size, or why it is not shown.
    pub async fn read(rpc: Rpc, token: String, src: &str) -> Result<(f32, f32), String> {
        let (path, mime) = locate(src)?;
        let loaded = load(rpc, reference(&token, &path), mime, None, true).await;
        match loaded.map_err(|_| MISSING)?.art {
            Some(art) => match art?.extent() {
                Extent::Ready { width, height, .. } => Ok((width, height)),
                _ => Err(MISSING.into()),
            },
            None => Err(MISSING.into()),
        }
    }
}

/// Pictures read from memory, for drawing slides without a daemon.
impl Media {
    pub fn offline(
        files: &HashMap<String, Vec<u8>>,
        diagrams: &HashMap<String, Result<String, String>>,
        owner: EntityId,
    ) -> Self {
        let mut media = Self::default();
        for (src, bytes) in files {
            let art = locate(src).and_then(|(_, mime)| {
                if bytes.is_empty() {
                    return Err(MISSING);
                }
                Art::read(bytes, mime)
            });
            let file = media.files.entry(src.clone()).or_default();
            file.full = true;
            file.checked = true;
            match art {
                Ok(art) => {
                    file.extent = Some(art.extent());
                    file.picture = Some(art.picture(owner));
                }
                Err(reason) => file.extent = Some(Extent::Failed(reason.into())),
            }
        }
        for (source, svg) in diagrams {
            let drawing = svg
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|svg| Drawing::parse(svg).map_err(|error| error.to_string()))
                .map(|drawing| Art::Drawing(drawing.trimmed()));
            media.diagrams.insert(
                source.clone(),
                Diagram {
                    reply: Default::default(),
                    extent: match &drawing {
                        Ok(art) => art.extent(),
                        Err(reason) => Extent::Failed(reason.clone()),
                    },
                    picture: drawing.ok().map(|art| art.picture(owner)),
                },
            );
        }
        media
    }

    pub fn draw_emoji(&mut self, cluster: &str, size: u32, owner: EntityId) {
        self.emoji
            .entry((cluster.into(), size))
            .or_insert_with(|| Some(Rc::new(Picture::new(emoji(cluster)?, owner))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Refused here, so that no request ever names a path outside the deck's own rules.
    #[test]
    fn paths_are_decoded_and_must_start_from_the_deck() {
        let ok = |path: &str| Ok(path.as_bytes().to_vec());
        for (src, want) in [
            ("a b.png", ok("a b.png")),
            ("./a%20b.png", ok("./a b.png")),
            ("../shots/100%.png", ok("../shots/100%.png")),
            ("caf%C3%A9.png?v=2#top", ok("café.png")),
            ("%2Fetc%2Fpasswd.png", Err(words::OUTSIDE)),
            ("/etc/a.png", Err(words::OUTSIDE)),
            ("file:///etc/a.png", Err(words::OUTSIDE)),
            ("data:image/png;base64,AA", Err(words::OUTSIDE)),
            ("C:/a.png", Err(words::OUTSIDE)),
            ("a%00.png", Err(words::OUTSIDE)),
            ("https://example.com/a.png", Err(words::REMOTE)),
            ("//example.com/a.png", Err(words::REMOTE)),
            ("", Err(MISSING)),
        ] {
            assert_eq!(relative(src), want, "{src}");
        }
        assert_eq!(media_type(b"a.SVG"), Some(SVG));
        assert_eq!(media_type(b"a.png"), Some("image/png"));
        assert_eq!(media_type(b"a.html"), None);
        let deck = "thoughts/decks/a.md";
        assert_eq!(beside(deck, "../b.mp4"), Some("thoughts/b.mp4".into()));
        assert_eq!(beside(deck, "../../../b.mp4"), None);
    }

    // The SVG library would open the other file from this machine's disk.
    #[test]
    fn an_svg_that_names_another_file_is_refused() {
        let svg = |inside: &str| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">{inside}</svg>"#
            )
        };
        let image = svg(r#"<image href="other.png" width="9" height="9"/>"#);
        assert_eq!(
            Art::read(image.as_bytes(), SVG).err(),
            Some(words::OUTSIDE_SVG)
        );
        assert!(Art::read(svg("<rect width='9' height='9'/>").as_bytes(), SVG).is_ok());
    }

    // A tile that measured its shrunken copy would lay out differently from the pane.
    #[test]
    fn a_shrunken_picture_keeps_its_own_size() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(1000, 500)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let art = Art::read(png.get_ref(), "image/png").unwrap();
        let full = art.extent();
        let small = art.shrunk();
        assert_eq!(small.extent(), full);
        let Art::Raster(raster) = small else { panic!() };
        assert_eq!(raster.own(), (344, 172));
        assert_eq!(raster.pixels(100.), (100, 50));
        assert_eq!(raster.image(100.).unwrap().size(0).width.0, 100);
    }
}
