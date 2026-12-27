use super::*;
use crate::capabilities;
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
}

impl Drop for Operation {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
        self.job.abort();
    }
}

fn unavailable() -> Status {
    Status::failed_precondition("File unavailable.")
}

fn checked_path(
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

impl Gallery {
    pub(crate) fn copying_file(&self, path: &[u8]) -> bool {
        self.operation
            .as_ref()
            .and_then(|op| op.copy_file.get())
            .is_some_and(|p| p.as_os_str().as_encoded_bytes() == path)
    }

    pub(super) fn file_enabled(&self, item: &v1::DocumentAsset, op: Op) -> bool {
        let Some(loaded) = self.current() else {
            return false;
        };
        if self.operation.is_some()
            || self.pending.is_some()
            || loaded.version.is_empty()
            || item.path.is_empty()
        {
            return false;
        }
        match op {
            Op::Copy => loaded.content.is_ok() && capabilities::clipboard_available(),
            Op::Path => capabilities::clipboard_available(),
            Op::Play => item.kind == "video" && capabilities::can_open(),
            Op::Reveal => capabilities::can_open(),
            _ => false,
        }
    }
}

impl Workbench {
    pub(super) fn gallery_file(&mut self, op: Op, cx: &mut Context<Self>) {
        let Some(rpc) = self.view.rpc.as_ref() else {
            return;
        };
        let doc = self.view.gallery_doc().unwrap();
        let g = &mut self.gallery;
        let item = doc.assets[g.index as usize - 1].clone();
        let asset = media::reference(media::token(doc).unwrap(), g.index);
        let loaded = g.current().unwrap();
        let version = loaded.version.clone();
        let image = loaded.content.as_ref().ok().cloned().flatten();
        let root = PathBuf::from(&self.view.chrome.root);
        let slug = self.view.chrome.slug.clone();
        let live = Arc::new(AtomicBool::new(true));
        let active = live.clone();
        let copy_file = Arc::new(OnceLock::new());
        let approved = copy_file.clone();
        let display_path = item.path.clone();
        let stamp = g.generation;
        g.error = None;
        let job = rpc.dispatch(
            cx,
            move |rpc| async move {
                let info = media::stat(&rpc, asset).await?;
                let path = tokio::task::spawn_blocking(move || {
                    checked_path(&root, &item, &version, &info)
                })
                .await
                .map_err(|_| unavailable())??;
                if !rpc.active() || !active.load(Ordering::Acquire) {
                    return Err(unavailable());
                }
                let mut api = SessionServiceClient::new(rpc.channel.clone());
                match op {
                    Op::Reveal => {
                        let mut req = rpc.identity.request(v1::SessionServiceRevealPathRequest {
                            slug,
                            path: display_path,
                        });
                        req.set_timeout(Duration::from_secs(8));
                        api.reveal_path(req).await?;
                    }
                    Op::Play => capabilities::open_video(path).await?,
                    Op::Copy if image.is_none() => {
                        let _ = approved.set(path);
                        let mut req = rpc.identity.request(v1::SessionServiceCopyAssetRequest {
                            slug,
                            path: display_path,
                        });
                        req.set_timeout(Duration::from_secs(8));
                        api.copy_asset(req).await?;
                    }
                    Op::Copy | Op::Path => {
                        tokio::task::spawn_blocking(move || {
                            if !active.load(Ordering::Acquire) || !rpc.active() {
                                return Err(unavailable());
                            }
                            if op == Op::Path {
                                capabilities::copy_path(display_path.into())
                            } else {
                                capabilities::copy_image(image.unwrap())
                            }
                        })
                        .await
                        .map_err(|_| unavailable())??;
                    }
                    _ => unreachable!(),
                }
                Ok(())
            },
            move |this, result, cx| {
                let g = &mut this.gallery;
                if g.generation != stamp {
                    return;
                }
                g.operation = None;
                if result.is_err() {
                    g.error = Some("Couldn’t use this file. Reopen the gallery and try again.")
                } else if matches!(op, Op::Copy | Op::Path) {
                    g.copied = Some((
                        op,
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(1400))
                                .await;
                            let _ = this.update(cx, |this, cx| {
                                this.gallery.copied = None;
                                cx.notify()
                            });
                        }),
                    ));
                }
            },
        );
        g.operation = Some(Operation {
            job,
            live,
            copy_file,
        });
    }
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
