use crate::{
    session::Rpc,
    svg::{EDGE, PIXELS},
};
use gpui::RenderImage;
use image::{
    AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, RgbaImage,
};
use qrouton_rpc::v1::{self, asset_ref::Asset, asset_service_client::AssetServiceClient};
use std::{io::Cursor, path::Path, sync::Arc, time::Duration};
use tokio::sync::{Semaphore, SemaphorePermit};
use tonic::Status;

const CHUNK: usize = 1 << 20;
const ENCODED: usize = 32 * CHUNK;
const FRAMES: usize = 120;
const ALLOC: usize = 192 * CHUNK;
pub(crate) const LARGE: &str = "This image is too large to display.";
pub(crate) const INVALID: &str = "Couldn’t decode this image.";
pub(crate) const MISSING: &str = "This file is unavailable.";
pub(crate) const UNSUPPORTED: &str = "Unsupported media type.";
static DECODERS: Semaphore = Semaphore::const_new(2);
static THUMBNAILS: Semaphore = Semaphore::const_new(1);

pub(crate) fn token(doc: &v1::Document) -> Option<&str> {
    if doc.format != "assets"
        || doc.revision == 0
        || !(1..=doc.assets.len() as i32).contains(&doc.current_index)
    {
        return None;
    }
    let (key, _) = doc
        .assets
        .first()?
        .url
        .strip_prefix("/gallery/")?
        .split_once('/')?;
    if key.is_empty()
        || matches!(key, "." | "..")
        || !key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.~".contains(&c))
    {
        return None;
    }
    doc.assets
        .iter()
        .enumerate()
        .all(|(i, a)| {
            !a.source.is_empty()
                && a.url
                    .strip_prefix("/gallery/")
                    .and_then(|s| s.strip_prefix(key))
                    .and_then(|s| s.strip_prefix('/'))
                    .is_some_and(|s| {
                        !s.starts_with('0')
                            && s.bytes().all(|c| c.is_ascii_digit())
                            && s.parse::<usize>() == Ok(i + 1)
                    })
        })
        .then_some(key)
}

pub(crate) fn media_type(path: &Path) -> Option<&'static str> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "avif" => "image/avif",
            "mp4" | "m4v" => "video/mp4",
            "mov" => "video/quicktime",
            _ => return None,
        },
    )
}

pub(super) fn reference(token: &str, index: i32) -> v1::AssetRef {
    v1::AssetRef {
        token: token.into(),
        asset: Some(Asset::GalleryIndex(index)),
    }
}

pub(crate) async fn stat(
    rpc: &Rpc,
    asset: v1::AssetRef,
) -> Result<v1::AssetServiceStatResponse, Status> {
    let mut req = rpc
        .identity
        .request(v1::AssetServiceStatRequest { asset: Some(asset) });
    req.set_timeout(Duration::from_secs(4));
    let stat = AssetServiceClient::new(rpc.channel.clone())
        .stat(req)
        .await?
        .into_inner();
    if stat.version.is_empty() || stat.size <= 0 {
        return Err(Status::data_loss(MISSING));
    }
    Ok(stat)
}

async fn read_all<F, Fut>(
    asset: v1::AssetRef,
    stat: &v1::AssetServiceStatResponse,
    mut read: F,
) -> Result<Vec<u8>, Status>
where
    F: FnMut(v1::AssetServiceReadRequest) -> Fut,
    Fut: Future<Output = Result<Vec<u8>, Status>>,
{
    let size = usize::try_from(stat.size)
        .ok()
        .filter(|n| (1..=ENCODED).contains(n))
        .ok_or_else(|| Status::resource_exhausted(LARGE))?;
    let mut bytes = Vec::with_capacity(size);
    while bytes.len() < size {
        let length = CHUNK.min(size - bytes.len());
        let data = read(v1::AssetServiceReadRequest {
            asset: Some(asset.clone()),
            version: stat.version.clone(),
            offset: bytes.len() as i64,
            length: length as i32,
        })
        .await?;
        if data.is_empty() || data.len() > length {
            return Err(Status::data_loss(MISSING));
        }
        bytes.extend_from_slice(&data);
    }
    Ok(bytes)
}

pub(super) struct Loaded {
    pub version: Vec<u8>,
    pub content: Result<Option<Arc<RenderImage>>, &'static str>,
}

/// Holds one decoder until the pixels are made.
pub(crate) async fn decoder() -> SemaphorePermit<'static> {
    DECODERS.acquire().await.unwrap()
}

/// Reads a whole file within the size limit, or says why not.
pub(crate) async fn fetch(
    rpc: &Rpc,
    asset: v1::AssetRef,
    info: &v1::AssetServiceStatResponse,
) -> Result<Result<Vec<u8>, &'static str>, Status> {
    if info.size > ENCODED as i64 {
        return Ok(Err(LARGE));
    }
    let bytes = tokio::time::timeout(
        Duration::from_secs(20),
        read_all(asset, info, |request| {
            let mut req = rpc.identity.request(request);
            req.set_timeout(Duration::from_secs(4));
            let mut api = AssetServiceClient::new(rpc.channel.clone());
            async move { Ok(api.read(req).await?.into_inner().data) }
        }),
    )
    .await
    .map_err(|_| Status::deadline_exceeded(MISSING))??;
    Ok(Ok(bytes))
}

pub(super) async fn load(
    rpc: Rpc,
    asset: v1::AssetRef,
    item: v1::DocumentAsset,
    thumb: bool,
    replaces: bool,
) -> Result<Loaded, Status> {
    let thumbnail = if thumb {
        Some(THUMBNAILS.acquire().await.unwrap())
    } else {
        None
    };
    let permit = decoder().await;
    let info = stat(&rpc, asset.clone()).await?;
    if media_type(Path::new(&item.source)) != Some(info.media_type.as_str())
        || info.media_type.split_once('/').map(|v| v.0) != Some(item.kind.as_str())
    {
        return Err(Status::invalid_argument(UNSUPPORTED));
    }
    let content = if item.kind == "video" {
        Ok(None)
    } else {
        match fetch(&rpc, asset, &info).await? {
            Err(reason) => Err(reason),
            Ok(bytes) => tokio::task::spawn_blocking(move || {
                let _permits = (permit, thumbnail);
                if replaces && info.media_type == "image/jpeg" && !ends(&bytes) {
                    return Err(INVALID);
                }
                decode(&bytes, &info.media_type, thumb).map(Some)
            })
            .await
            .map_err(|_| Status::data_loss(INVALID))?,
        }
    };
    Ok(Loaded {
        version: info.version,
        content,
    })
}

/// Whether a JPEG's last scan is closed. The decoder fills in one that is cut short.
fn ends(jpeg: &[u8]) -> bool {
    let last = |marker| jpeg.windows(2).rposition(|pair| pair == [0xff, marker]);
    last(0xd9) > last(0xda)
}

fn dimensions((w, h): (u32, u32)) -> Result<u64, &'static str> {
    let pixels = u64::from(w) * u64::from(h);
    if w.max(h) > EDGE || pixels == 0 || pixels > PIXELS {
        Err(LARGE)
    } else {
        Ok(pixels)
    }
}

fn render(frame: Frame, thumb: bool) -> Frame {
    let delay = frame.delay();
    let mut rgba = frame.into_buffer();
    if thumb && (rgba.width() > 344 || rgba.height() > 236) {
        rgba = DynamicImage::ImageRgba8(rgba)
            .thumbnail(344, 236)
            .into_rgba8();
    }
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2)
    }
    Frame::from_parts(rgba, 0, 0, delay)
}

pub(crate) fn decode(
    data: &[u8],
    mime: &str,
    thumb: bool,
) -> Result<Arc<RenderImage>, &'static str> {
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(ALLOC as u64);
    limits.max_image_width = Some(EDGE);
    limits.max_image_height = Some(EDGE);
    let cursor = Cursor::new(data);
    let mut frames = Vec::new();
    if mime == "image/avif" {
        use av1oxide::avif::{AvifDecodeConfig, decode_with, parse_info_with};
        let cfg = AvifDecodeConfig {
            n_threads: 1,
            max_pixels: PIXELS,
            allocation_limit: Some(ALLOC),
            ..Default::default()
        };
        let info = parse_info_with(data, &cfg).map_err(|_| INVALID)?;
        dimensions((info.width, info.height))?;
        let rgba = decode_with(data, &cfg)
            .and_then(|avif| avif.to_rgba8())
            .map_err(|_| INVALID)?;
        let image = RgbaImage::from_raw(rgba.width, rgba.height, rgba.pixels).ok_or(INVALID)?;
        frames.push(render(Frame::new(image), thumb));
    } else if mime == "image/gif" {
        let mut gif = image::codecs::gif::GifDecoder::new(cursor).map_err(|_| INVALID)?;
        let area = dimensions(gif.dimensions())?;
        gif.set_limits(limits).map_err(|_| LARGE)?;
        let limit = FRAMES.min((PIXELS / area) as usize);
        for frame in gif.into_frames().take(if thumb { 1 } else { limit }) {
            frames.push(render(frame.map_err(|_| INVALID)?, thumb));
        }
    } else {
        let format = match mime {
            "image/png" => ImageFormat::Png,
            "image/jpeg" => ImageFormat::Jpeg,
            "image/webp" => ImageFormat::WebP,
            _ => return Err(UNSUPPORTED),
        };
        let mut reader = ImageReader::with_format(cursor, format);
        reader.limits(limits);
        let decoder = reader.into_decoder().map_err(|_| INVALID)?;
        dimensions(decoder.dimensions())?;
        if decoder.total_bytes() > ALLOC as u64 {
            return Err(LARGE);
        }
        let rgba = DynamicImage::from_decoder(decoder)
            .map_err(|_| INVALID)?
            .into_rgba8();
        frames.push(render(Frame::new(rgba), thumb));
    }
    if frames.is_empty() {
        return Err(INVALID);
    }
    Ok(Arc::new(RenderImage::new(frames)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gallery_preserves_duplicate_paths_but_rejects_unscoped_or_misnumbered_urls() {
        let mut doc = v1::Document {
            format: "assets".into(),
            revision: 1,
            current_index: 1,
            assets: (1..=2)
                .map(|i| v1::DocumentAsset {
                    source: "same.png".into(),
                    url: format!("/gallery/abc/{i}"),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        assert_eq!(token(&doc), Some("abc"));
        for url in [
            "/gallery//2",
            "/gallery/a/2",
            "https://x/gallery/abc/2",
            "/gallery/abc/02",
            "/gallery/abc/+2",
            "/gallery/abc/1",
            "/gallery/abc/2?x",
            "/gallery/abc/2/",
            "/gallery/abc/2#",
        ] {
            doc.assets[1].url = url.into();
            assert!(token(&doc).is_none());
        }
        doc.assets.pop();
        for index in [-1, 0, 2] {
            doc.current_index = index;
            assert!(token(&doc).is_none())
        }
    }

    #[tokio::test]
    async fn gallery_ranges_follow_short_reads_and_discard_truncated_changed_and_excess_bytes() {
        let mut stat = v1::AssetServiceStatResponse {
            version: vec![8, 5],
            size: CHUNK as i64 + 7,
            ..Default::default()
        };
        let mut offsets = vec![];
        let data = read_all(reference("key", 1), &stat, |req| {
            assert_eq!(req.version, stat.version);
            offsets.push((req.offset, req.length));
            std::future::ready(Ok(vec![3; usize::min(req.length as usize, CHUNK / 2)]))
        })
        .await
        .unwrap();
        assert_eq!(data.len(), CHUNK + 7);
        assert_eq!(
            offsets,
            [
                (0, CHUNK as i32),
                ((CHUNK / 2) as i64, (CHUNK / 2 + 7) as i32),
                (CHUNK as i64, 7)
            ]
        );
        for problem in [Ok(vec![]), Ok(vec![0; 8]), Err(Status::aborted("changed"))] {
            let result = read_all(reference("key", 1), &stat, |req| {
                std::future::ready(if req.offset == 0 {
                    Ok(vec![9; CHUNK])
                } else {
                    problem.clone()
                })
            })
            .await;
            assert!(result.is_err())
        }
        for size in [-1, 0, ENCODED as i64 + 1] {
            stat.size = size;
            assert!(
                read_all(reference("key", 1), &stat, |_| async {
                    panic!("invalid size requested")
                })
                .await
                .is_err()
            );
        }
    }

    #[test]
    fn gallery_decodes_real_rasters_and_limits_the_frame_and_pixel_budget() {
        for (format, mime) in [
            (ImageFormat::Png, "image/png"),
            (ImageFormat::Jpeg, "image/jpeg"),
            (ImageFormat::Gif, "image/gif"),
            (ImageFormat::WebP, "image/webp"),
            (ImageFormat::Avif, "image/avif"),
        ] {
            let image = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                8,
                4,
                image::Rgb([227, 49, 10]),
            ));
            let mut out = Cursor::new(Vec::new());
            if format == ImageFormat::Avif {
                out.get_mut()
                    .extend_from_slice(include_bytes!("../../tests/fixtures/red.avif"));
            } else {
                image.write_to(&mut out, format).unwrap();
            }
            let picture = decode(out.get_ref(), mime, false).unwrap();
            assert_eq!(usize::from(picture.size(0).width), 8);
            let bytes = picture.as_bytes(0).unwrap();
            assert!(bytes[2] > 200 && bytes[0] < 32 && bytes[3] == 255, "{mime}");
            assert!(decode(b"bad", mime, false).is_err());
        }
        assert_eq!(dimensions((EDGE, 1)), Ok(EDGE as u64));
        assert!(dimensions((EDGE + 1, 1)).is_err());
        assert_eq!(dimensions((6000, 4000)), Ok(PIXELS));
        assert!(dimensions((6000, 4001)).is_err());
        let mut gif = Vec::new();
        image::codecs::gif::GifEncoder::new(&mut gif)
            .encode_frames((0..FRAMES + 1).map(|_| Frame::new(RgbaImage::new(2, 2))))
            .unwrap();
        assert_eq!(
            decode(&gif, "image/gif", false).unwrap().frame_count(),
            FRAMES
        );
        assert_eq!(decode(&gif, "image/gif", true).unwrap().frame_count(), 1);
        let preview = render(Frame::new(RgbaImage::new(688, 472)), true);
        assert_eq!(preview.buffer().dimensions(), (344, 236));
    }
}
