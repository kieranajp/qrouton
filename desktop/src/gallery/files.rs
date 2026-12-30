use super::*;
use crate::{capabilities, machine::Here};
use qrouton_rpc::v1::session_service_client::SessionServiceClient;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};
use tonic::Status;

pub(super) struct Operation {
    job: AbortHandle,
    live: Arc<AtomicBool>,
    copy_file: Arc<OnceLock<PathBuf>>,
    /// The file it acts on, and whether it loads the full picture first.
    #[cfg(test)]
    pub on: (String, bool),
}

impl Drop for Operation {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
        self.job.abort();
    }
}

pub(crate) fn unavailable() -> Status {
    Status::failed_precondition("File unavailable.")
}

pub(crate) fn checked_path(
    root: &Path,
    item: &v1::DocumentAsset,
    version: &[u8],
    info: &v1::AssetServiceStatResponse,
) -> Result<PathBuf, Status> {
    if info.version != version {
        return Err(unavailable());
    }
    let mime = info.media_type.as_str();
    let path = Path::new(&item.path);
    if !root.is_absolute()
        || !path.is_absolute()
        || root.join(&item.source) != path
        || !Path::new(&item.source)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err(unavailable());
    }
    let root = root.canonicalize().map_err(|_| unavailable())?;
    let target = path.canonicalize().map_err(|_| unavailable())?;
    let within = target.starts_with(&root)
        || root
            .join("thoughts")
            .canonicalize()
            .is_ok_and(|home| target.starts_with(home));
    if !within
        || !target.is_file()
        || media::media_type(&target) != Some(mime)
        || mime.split_once('/').map(|v| v.0) != Some(item.kind.as_str())
    {
        return Err(unavailable());
    }
    Ok(target)
}

/// The file an action was pressed for, as it is on screen.
pub(super) struct Target {
    pub item: v1::DocumentAsset,
    pub asset: v1::AssetRef,
    pub version: Vec<u8>,
    pub image: Option<Arc<gpui::RenderImage>>,
    pub small: bool,
}

/// The full picture behind a small copy, unless the file has changed since that was drawn.
fn same_picture(loaded: media::Loaded, version: &[u8]) -> Result<Arc<gpui::RenderImage>, Status> {
    let picture = loaded.content.ok().flatten();
    picture
        .filter(|_| loaded.version == version)
        .ok_or_else(unavailable)
}

impl Gallery {
    pub(crate) fn copying_file(&self, path: &[u8]) -> bool {
        self.operation
            .as_ref()
            .and_then(|op| op.copy_file.get())
            .is_some_and(|p| p.as_os_str().as_encoded_bytes() == path)
    }

    pub(super) fn file_enabled(&self, item: &v1::DocumentAsset, index: i32, op: Op) -> bool {
        let Some(loaded) = self.shown(index) else {
            return false;
        };
        if self.operation.is_some()
            || self.pending.is_some()
            || loaded.version.is_empty()
            || item.path.is_empty()
        {
            return false;
        }
        let clipboard = capabilities::clipboard_available();
        match (op, self.here()) {
            (Op::Path(_), _) => clipboard,
            (Op::Copy(_), Some(_)) => loaded.content.is_ok() && clipboard,
            (Op::Play(_), Some(here)) => item.kind == "video" && capabilities::can_open(here),
            (Op::Reveal(_), Some(here)) => capabilities::can_open(here),
            _ => false,
        }
    }

    pub(crate) fn here(&self) -> Option<Here> {
        self.rpc.as_ref()?.machine.here()
    }

    /// What is on screen for a file. The grid draws small copies, and the file can have been
    /// replaced between the loading of one and of the full picture.
    fn shown(&self, index: i32) -> Option<&media::Loaded> {
        let whole = self.images.get(&(index, false));
        let small = self.images.get(&(index, true));
        if self.all && !self.inputs.full {
            small.filter(|l| l.content.is_ok()).or(whole).or(small)
        } else {
            whole.or(small)
        }
    }

    pub(super) fn target(&self, index: i32) -> Option<Target> {
        let doc = self.shown.doc.as_ref()?;
        let shown = self.shown(index)?;
        let whole = self.images.get(&(index, false));
        let whole = whole.filter(|l| l.version == shown.version && l.content.is_ok());
        let loaded = whole.unwrap_or(shown);
        Some(Target {
            item: doc.assets.get(index as usize - 1)?.clone(),
            asset: media::reference(media::token(doc)?, index),
            version: loaded.version.clone(),
            image: loaded.content.as_ref().ok().cloned().flatten(),
            small: whole.is_none(),
        })
    }

    pub(super) fn file(
        &mut self,
        index: i32,
        op: Op,
        root: &str,
        slug: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(rpc) = &self.rpc else {
            return;
        };
        let here = rpc.machine.here();
        let path_only = matches!(op, Op::Path(_));
        if here.is_none() && !path_only {
            return;
        }
        let Some(target) = self.target(index) else {
            return;
        };
        let Target {
            item,
            asset,
            version,
            mut image,
            small,
        } = target;
        let whole = (small && image.is_some() && matches!(op, Op::Copy(_)))
            .then(|| (asset.clone(), item.clone(), version.clone()));
        let root = PathBuf::from(root);
        let slug = slug.to_owned();
        let live = Arc::new(AtomicBool::new(true));
        let active = live.clone();
        let copy_file = Arc::new(OnceLock::new());
        let approved = copy_file.clone();
        let display_path = item.path.clone();
        let stamp = self.generation;
        #[cfg(test)]
        let on = (item.path.clone(), whole.is_some());
        self.error = None;
        let job = rpc.dispatch(
            cx,
            move |rpc| async move {
                let info = media::stat(&rpc, asset).await?;
                let found = match here {
                    Some(here) => {
                        let check = move || checked_path(&root, &item, &version, &info);
                        let path = tokio::task::spawn_blocking(check).await;
                        Some((here, path.map_err(|_| unavailable())??))
                    }
                    None if info.version == version => None,
                    None => return Err(unavailable()),
                };
                if let Some((asset, item, version)) = whole {
                    let loaded = media::load(rpc.clone(), asset, item, false).await?;
                    image = Some(same_picture(loaded, &version)?);
                }
                if !rpc.active() || !active.load(Ordering::Acquire) {
                    return Err(unavailable());
                }
                let mut api = SessionServiceClient::new(rpc.channel.clone());
                match (op, found) {
                    (Op::Reveal(_), Some(_)) => {
                        let mut req = rpc.identity.request(v1::SessionServiceRevealPathRequest {
                            slug,
                            path: display_path,
                        });
                        req.set_timeout(Duration::from_secs(8));
                        api.reveal_path(req).await?;
                    }
                    (Op::Play(_), Some((here, path))) => {
                        capabilities::open_video(here, path).await?
                    }
                    (Op::Copy(_), Some((_, path))) if image.is_none() => {
                        let _ = approved.set(path);
                        let mut req = rpc.identity.request(v1::SessionServiceCopyAssetRequest {
                            slug,
                            path: display_path,
                        });
                        req.set_timeout(Duration::from_secs(8));
                        api.copy_asset(req).await?;
                    }
                    (Op::Path(_), _) | (Op::Copy(_), Some(_)) => {
                        tokio::task::spawn_blocking(move || {
                            if !active.load(Ordering::Acquire) || !rpc.active() {
                                return Err(unavailable());
                            }
                            if path_only {
                                capabilities::copy_path(display_path.into())
                            } else {
                                capabilities::copy_image(image.unwrap())
                            }
                        })
                        .await
                        .map_err(|_| unavailable())??;
                    }
                    _ => return Err(unavailable()),
                }
                Ok(())
            },
            move |this, result, cx| {
                if this.generation != stamp {
                    return;
                }
                this.operation = None;
                if result.is_err() {
                    this.error = Some("Couldn’t use this file. Reopen the gallery and try again.")
                } else if matches!(op, Op::Copy(_) | Op::Path(_)) {
                    this.copied = Some((
                        op,
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(1400))
                                .await;
                            let _ = this.update(cx, |this, cx| {
                                this.copied = None;
                                cx.notify()
                            });
                        }),
                    ));
                }
            },
        );
        self.operation = Some(Operation {
            job,
            live,
            copy_file,
            #[cfg(test)]
            on,
        });
    }
}

// Catches a copy of a file that was replaced after its thumbnail was drawn.
#[test]
fn a_gallery_thumbnail_copies_only_the_picture_it_was_made_from() {
    let load = |version: &[u8], content| media::Loaded {
        version: version.into(),
        content,
    };
    let frame = image::Frame::new(image::RgbaImage::new(8, 4));
    let picture = Arc::new(gpui::RenderImage::new([frame]));
    let same = same_picture(load(b"a", Ok(Some(picture.clone()))), b"a").unwrap();
    assert!(Arc::ptr_eq(&same, &picture));
    assert!(same_picture(load(b"b", Ok(Some(picture))), b"a").is_err());
    assert!(same_picture(load(b"a", Err(media::LARGE)), b"a").is_err());
}

#[test]
fn gallery_file_actions_admit_the_thoughts_home_and_refuse_escape_replacement_and_missing_files() {
    use std::{fs, os::unix::fs::symlink};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("session");
    let vault = temp.path().join("vault");
    fs::create_dir(&root).unwrap();
    fs::create_dir_all(vault.join("assets")).unwrap();
    symlink(&vault, root.join("thoughts")).unwrap();
    let source = "thoughts/assets/a b.mp4";
    let path = root.join(source);
    let mut item = v1::DocumentAsset {
        source: source.into(),
        path: path.to_str().unwrap().into(),
        kind: "video".into(),
        ..Default::default()
    };
    let info = v1::AssetServiceStatResponse {
        media_type: "video/mp4".into(),
        version: b"b".into(),
        ..Default::default()
    };
    assert!(checked_path(&root, &item, b"b", &info).is_err());
    fs::write(&path, "clip").unwrap();
    assert_eq!(
        checked_path(&root, &item, b"b", &info).unwrap(),
        vault.canonicalize().unwrap().join("assets/a b.mp4")
    );
    assert!(checked_path(&root, &item, b"a", &info).is_err());
    assert!(
        checked_path(
            &root,
            &item,
            b"b",
            &v1::AssetServiceStatResponse {
                media_type: "image/png".into(),
                ..info.clone()
            }
        )
        .is_err()
    );
    item.kind = "image".into();
    assert!(checked_path(&root, &item, b"b", &info).is_err());
    item.kind = "video".into();
    fs::remove_file(&path).unwrap();
    let outside = temp.path().join("another.mp4");
    fs::write(&outside, "clip").unwrap();
    symlink(&outside, &path).unwrap();
    assert!(checked_path(&root, &item, b"b", &info).is_err());
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(checked_path(&root, &item, b"b", &info).is_err());
    item.path = outside.to_string_lossy().into();
    assert!(checked_path(&root, &item, b"b", &info).is_err());
}
