use super::*;
use tokio::task::JoinSet;

/// Each slot with the version its file has now.
type Found = Vec<((i32, bool), Vec<u8>)>;

const CHECK: Duration = Duration::from_secs(1);

/// The most checks between two tries at a file that cannot be read.
const LONGEST: u32 = 64;

/// A version of a file other than the one drawn.
pub(super) struct Change {
    version: Vec<u8>,
    tries: u32,
    /// How many checks to let pass before the next try.
    wait: u32,
}

impl Gallery {
    /// Asks for the version of each file on screen, without drawing anything unless one changed.
    pub(super) fn watch(cx: &mut Context<Self>) -> gpui::Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CHECK).await;
                let Ok(check) = this.update(cx, |this, _| this.check()) else {
                    return;
                };
                let Some(mut check) = check else {
                    continue;
                };
                let Some(Ok(found)) = check.join_next().await else {
                    continue;
                };
                if this.update(cx, |this, cx| this.compare(found, cx)).is_err() {
                    return;
                }
            }
        })
    }

    /// The answer stops with the task that waits for it.
    fn check(&self) -> Option<JoinSet<Found>> {
        let token = media::token(self.shown.doc.as_ref()?)?;
        let rpc = self.rpc.clone().filter(Rpc::active)?;
        let tiles = self.all && !self.inputs.full;
        let files: Vec<_> = self
            .images
            .keys()
            .filter(|(_, thumb)| !thumb || tiles)
            .map(|&slot| (slot, media::reference(token, slot.0)))
            .collect();
        let runtime = rpc.runtime.clone();
        let mut check = JoinSet::new();
        let versions = async move {
            let mut found = Vec::new();
            for (slot, asset) in files {
                if let Ok(info) = media::stat(&rpc, asset).await {
                    found.push((slot, info.version));
                }
            }
            found
        };
        check.spawn_on(versions, &runtime);
        Some(check)
    }

    /// Loads a changed file once two checks agree on its version, so one still being written waits.
    fn compare(&mut self, found: Found, cx: &mut Context<Self>) {
        for (slot, version) in found {
            let Some(drawn) = self.images.get(&slot) else {
                continue;
            };
            if self.jobs.contains_key(&slot) {
                continue;
            }
            if drawn.version == version {
                self.changes.remove(&slot);
                continue;
            }
            match self.changes.get_mut(&slot) {
                Some(change) if change.version == version => {
                    if change.wait > 0 {
                        change.wait -= 1;
                        continue;
                    }
                    change.tries += 1;
                    change.wait = LONGEST.min(1 << change.tries.min(6));
                    self.load(slot, cx);
                }
                _ => {
                    let (tries, wait) = (0, 0);
                    self.changes.insert(
                        slot,
                        Change {
                            version,
                            tries,
                            wait,
                        },
                    );
                }
            }
        }
    }

    /// Whether a slot has a picture or a video that a broken file must not replace.
    pub(super) fn holds(&self, slot: (i32, bool)) -> bool {
        self.images.get(&slot).is_some_and(|l| l.content.is_ok())
    }

    /// Takes what a load answered, or keeps the picture on screen when the new file is broken.
    pub(super) fn receive(
        &mut self,
        slot: (i32, bool),
        loaded: Option<media::Loaded>,
        cx: &mut Context<Self>,
    ) {
        let held = self.holds(slot);
        let loaded = match loaded {
            Some(loaded) if held && loaded.content.as_ref().err() == Some(&media::INVALID) => {
                if let Some(change) = self.changes.get_mut(&slot)
                    && change.version == loaded.version
                {
                    // The same bytes would only fail again.
                    change.wait = u32::MAX;
                }
                return;
            }
            Some(loaded) => {
                self.changes.remove(&slot);
                loaded
            }
            None if held => return,
            None => media::Loaded {
                version: Vec::new(),
                content: Err(media::MISSING),
            },
        };
        if let Some(old) = self.images.insert(slot, loaded)
            && let Ok(Some(image)) = old.content
        {
            cx.drop_image(image, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{tests::Fixture, *};
    use gpui::{TestAppContext, VisualTestContext};
    use std::{
        convert::Infallible,
        sync::{
            Mutex,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        task::Poll,
    };
    use tonic::{
        Request, Response, Status,
        codegen::{BoxFuture, Service, http},
        server::{Grpc, NamedService, UnaryService},
    };

    type Body = tonic::body::BoxBody;

    /// One file that every asset of the gallery reads, and how often its version was asked for.
    #[derive(Clone, Default)]
    struct Disk {
        file: Arc<Mutex<(Vec<u8>, u8)>>,
        stats: Arc<AtomicUsize>,
        reads: Arc<AtomicUsize>,
        /// Refuses every read, as a connection too slow for the file does.
        refuse: Arc<AtomicBool>,
        /// Keeps the bytes a read has already taken from arriving.
        hold: Arc<AtomicBool>,
        /// What the files are, if not PNG.
        media: Option<&'static str>,
    }

    impl Disk {
        fn write(&self, bytes: &[u8]) {
            let mut file = self.file.lock().unwrap();
            *file = (bytes.to_vec(), file.1 + 1);
        }
    }

    impl NamedService for Disk {
        const NAME: &'static str = "qrouton.v1.AssetService";
    }

    impl UnaryService<v1::AssetServiceStatRequest> for Disk {
        type Response = v1::AssetServiceStatResponse;
        type Future = std::future::Ready<Result<Response<Self::Response>, Status>>;
        fn call(&mut self, _: Request<v1::AssetServiceStatRequest>) -> Self::Future {
            self.stats.fetch_add(1, Ordering::SeqCst);
            let file = self.file.lock().unwrap();
            std::future::ready(Ok(Response::new(v1::AssetServiceStatResponse {
                size: file.0.len() as i64,
                version: vec![file.1],
                media_type: self.media.unwrap_or("image/png").into(),
                ..Default::default()
            })))
        }
    }

    impl UnaryService<v1::AssetServiceReadRequest> for Disk {
        type Response = v1::AssetServiceReadResponse;
        type Future = BoxFuture<Response<Self::Response>, Status>;
        fn call(&mut self, req: Request<v1::AssetServiceReadRequest>) -> Self::Future {
            self.reads.fetch_add(1, Ordering::SeqCst);
            let (data, version) = self.file.lock().unwrap().clone();
            let current = req.get_ref().version == [version];
            let disk = self.clone();
            Box::pin(async move {
                while disk.hold.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                if disk.refuse.load(Ordering::SeqCst) || !current {
                    return Err(Status::aborted("changed"));
                }
                Ok(Response::new(v1::AssetServiceReadResponse { data }))
            })
        }
    }

    impl Service<http::Request<Body>> for Disk {
        type Response = http::Response<Body>;
        type Error = Infallible;
        type Future = BoxFuture<Self::Response, Infallible>;
        fn poll_ready(&mut self, _: &mut std::task::Context<'_>) -> Poll<Result<(), Infallible>> {
            Poll::Ready(Ok(()))
        }
        fn call(&mut self, req: http::Request<Body>) -> Self::Future {
            let disk = self.clone();
            Box::pin(async move {
                use tonic::codec::ProstCodec;
                Ok(if req.uri().path().ends_with("/Stat") {
                    let codec = ProstCodec::<
                        v1::AssetServiceStatResponse,
                        v1::AssetServiceStatRequest,
                    >::default();
                    Grpc::new(codec).unary(disk, req).await
                } else {
                    let codec = ProstCodec::<
                        v1::AssetServiceReadResponse,
                        v1::AssetServiceReadRequest,
                    >::default();
                    Grpc::new(codec).unary(disk, req).await
                })
            })
        }
    }

    fn png(pixel: [u8; 3]) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(8, 4, image::Rgb(pixel))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    const RED: [u8; 3] = [200, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 200];
    const GREEN: [u8; 3] = [0, 200, 0];

    fn connect(runtime: &tokio::runtime::Runtime, disk: &Disk) -> Rpc {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let service = disk.clone();
        runtime.spawn(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            let incoming =
                tonic::transport::server::TcpIncoming::from_listener(listener, true, None);
            tonic::transport::Server::builder()
                .add_service(service)
                .serve_with_incoming(incoming.unwrap())
                .await
                .unwrap()
        });
        let _guard = runtime.enter();
        let mut rpc = Rpc::unreachable(runtime);
        rpc.channel = tonic::transport::Endpoint::from_shared(format!("http://{at}"))
            .unwrap()
            .connect_lazy();
        rpc
    }

    fn colour(f: &Fixture, slot: (i32, bool), cx: &mut VisualTestContext) -> Option<[u8; 3]> {
        f.gallery.read_with(cx, |g, _| {
            let image = g.images.get(&slot)?.content.as_ref().ok()?.as_ref()?;
            let [b, g, r, _] = image.as_bytes(0)?[..4] else {
                unreachable!()
            };
            Some([r, g, b])
        })
    }

    /// Driven only by `pass`, because GPUI's test scheduler refuses a wake from another thread.
    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// Passes `seconds` on the window's clock, with time for the replies between them.
    fn pass(seconds: usize, runtime: &tokio::runtime::Runtime, cx: &mut VisualTestContext) {
        for _ in 0..seconds {
            cx.executor().advance_clock(super::CHECK);
            for _ in 0..8 {
                runtime.block_on(async { tokio::time::sleep(Duration::from_millis(5)).await });
                cx.run_until_parked();
            }
        }
    }

    // Catches an open gallery that goes on showing a picture after its file was overwritten, or
    // that loses the reader's place when it takes the new one.
    #[gpui::test]
    fn an_overwritten_picture_replaces_the_one_on_screen(cx: &mut TestAppContext) {
        let runtime = runtime();
        let disk = Disk::default();
        disk.write(&png(RED));
        let (f, cx) = Fixture::open(cx);
        f.change(cx, |v| v.rpc = Some(connect(&runtime, &disk)));
        pass(1, &runtime, cx);
        assert_eq!(colour(&f, (1, false), cx), Some(RED));
        f.run(Op::All(true), cx);
        pass(1, &runtime, cx);
        assert_eq!(colour(&f, (2, true), cx), Some(RED));
        let place = f
            .gallery
            .read_with(cx, |g, _| (g.index, g.all, g.generation));
        disk.write(&png(BLUE));
        pass(4, &runtime, cx);
        for slot in [(1, false), (2, true)] {
            assert_eq!(colour(&f, slot, cx), Some(BLUE), "{slot:?}");
        }
        assert_eq!(
            f.gallery
                .read_with(cx, |g, _| (g.index, g.all, g.generation)),
            place
        );
        f.run(Op::Full, cx);
        disk.write(&png(GREEN));
        pass(4, &runtime, cx);
        assert_eq!(colour(&f, (1, false), cx), Some(GREEN));
        assert_eq!(colour(&f, (2, true), cx), Some(BLUE));
        assert!(f.gallery.read_with(cx, |g, _| g.inputs.full));
        f.run(Op::Leave, cx);
        pass(4, &runtime, cx);
        assert_eq!(colour(&f, (2, true), cx), Some(GREEN));
    }

    // Catches a file read while it is still growing.
    #[gpui::test]
    fn a_file_is_read_only_once_its_version_settles(cx: &mut TestAppContext) {
        let (runtime, disk) = (runtime(), Disk::default());
        disk.write(&png(RED));
        let (f, cx) = Fixture::open(cx);
        f.change(cx, |v| v.rpc = Some(connect(&runtime, &disk)));
        pass(1, &runtime, cx);
        let reads = disk.reads.load(Ordering::SeqCst);
        for _ in 0..4 {
            disk.write(&png(BLUE));
            pass(1, &runtime, cx);
        }
        assert_eq!(disk.reads.load(Ordering::SeqCst), reads);
        pass(2, &runtime, cx);
        assert_eq!(colour(&f, (1, false), cx), Some(BLUE));
    }

    // Catches a file finished while its first half is still loading never being read again.
    #[gpui::test]
    fn a_file_finished_during_a_slow_load_still_appears(cx: &mut TestAppContext) {
        let (runtime, disk) = (runtime(), Disk::default());
        disk.write(&png(RED));
        let (f, cx) = Fixture::open(cx);
        f.change(cx, |v| v.rpc = Some(connect(&runtime, &disk)));
        pass(1, &runtime, cx);
        disk.hold.store(true, Ordering::SeqCst);
        disk.write(&png(GREEN)[..30]);
        pass(3, &runtime, cx);
        disk.write(&png(GREEN));
        pass(4, &runtime, cx);
        disk.hold.store(false, Ordering::SeqCst);
        pass(4, &runtime, cx);
        assert_eq!(colour(&f, (1, false), cx), Some(GREEN));
    }

    // Catches a file that cannot be read being fetched at every check.
    #[gpui::test]
    fn reads_that_fail_are_tried_again_less_and_less_often(cx: &mut TestAppContext) {
        let (runtime, disk) = (runtime(), Disk::default());
        disk.write(&png(RED));
        let (f, cx) = Fixture::open(cx);
        f.change(cx, |v| v.rpc = Some(connect(&runtime, &disk)));
        pass(1, &runtime, cx);
        disk.refuse.store(true, Ordering::SeqCst);
        disk.write(&png(BLUE));
        let reads = disk.reads.load(Ordering::SeqCst);
        pass(40, &runtime, cx);
        let tried = disk.reads.load(Ordering::SeqCst) - reads;
        assert!((3..=5).contains(&tried), "{tried} reads");
        assert_eq!(colour(&f, (1, false), cx), Some(RED));
        disk.refuse.store(false, Ordering::SeqCst);
        pass(64, &runtime, cx);
        assert_eq!(colour(&f, (1, false), cx), Some(BLUE));
    }

    // Catches half a JPEG taking the place of a whole one, because its decoder fills in the rest.
    #[gpui::test]
    fn half_a_jpeg_never_replaces_the_picture(cx: &mut TestAppContext) {
        let runtime = runtime();
        let disk = Disk {
            media: Some("image/jpeg"),
            ..Default::default()
        };
        let jpeg = |shade: u8| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::RgbImage::from_fn(256, 256, |x, y| {
                image::Rgb([shade, (x * 7) as u8, (y * 13) as u8])
            })
            .write_to(&mut out, image::ImageFormat::Jpeg)
            .unwrap();
            out.into_inner()
        };
        disk.write(&jpeg(0));
        let (f, cx) = Fixture::open(cx);
        f.change(cx, |v| {
            v.rpc = Some(connect(&runtime, &disk));
            let photos = Arc::make_mut(v.documents.get_mut("photos").unwrap());
            for asset in &mut photos.assets {
                asset.source = "photo.jpg".into();
            }
        });
        pass(2, &runtime, cx);
        let first = colour(&f, (1, false), cx).unwrap();
        let next = jpeg(255);
        let half = &next[..next.len() / 2];
        assert!(media::decode(half, "image/jpeg", false).is_ok());
        disk.write(half);
        pass(4, &runtime, cx);
        assert_eq!(colour(&f, (1, false), cx), Some(first));
        disk.write(&next);
        pass(4, &runtime, cx);
        assert_ne!(colour(&f, (1, false), cx), Some(first));
    }

    // Catches a half-written file put on screen, read over and over, or never read again once it
    // is whole, and a gallery that holds on to the picture it replaced.
    #[gpui::test]
    fn a_half_written_picture_keeps_the_old_one_until_it_is_whole(cx: &mut TestAppContext) {
        let runtime = runtime();
        let disk = Disk::default();
        disk.write(&png(RED));
        let (f, cx) = Fixture::open(cx);
        f.change(cx, |v| v.rpc = Some(connect(&runtime, &disk)));
        pass(1, &runtime, cx);
        let old = f.gallery.read_with(cx, |g, _| {
            let image = g.images[&(1, false)].content.as_ref().unwrap();
            Arc::downgrade(image.as_ref().unwrap())
        });
        for part in [&png(GREEN)[..30], b""] {
            disk.write(part);
            pass(4, &runtime, cx);
            assert_eq!(colour(&f, (1, false), cx), Some(RED));
        }
        disk.write(&png(GREEN)[..30]);
        pass(3, &runtime, cx);
        let (reads, draws) = (disk.reads.load(Ordering::SeqCst), f.draws(cx).gallery);
        pass(10, &runtime, cx);
        assert_eq!(disk.reads.load(Ordering::SeqCst), reads);
        assert_eq!(f.draws(cx).gallery, draws);
        disk.write(&png(GREEN));
        pass(4, &runtime, cx);
        assert_eq!(colour(&f, (1, false), cx), Some(GREEN));
        pass(1, &runtime, cx);
        assert!(old.upgrade().is_none());
    }

    // Catches a file that could not be read when the gallery opened staying broken once it can.
    #[gpui::test]
    fn a_picture_that_failed_to_open_appears_once_its_file_is_whole(cx: &mut TestAppContext) {
        let runtime = runtime();
        let disk = Disk::default();
        let (f, cx) = Fixture::open(cx);
        f.change(cx, |v| v.rpc = Some(connect(&runtime, &disk)));
        for part in [b"".to_vec(), png(RED)[..30].to_vec()] {
            disk.write(&part);
            pass(4, &runtime, cx);
            assert_eq!(colour(&f, (1, false), cx), None);
        }
        disk.write(&png(RED));
        pass(4, &runtime, cx);
        assert_eq!(colour(&f, (1, false), cx), Some(RED));
    }

    // Catches a check that draws when nothing changed, asks for files that are not on screen, or
    // goes on after the gallery is hidden.
    #[gpui::test]
    fn checking_an_unchanged_gallery_is_cheap_and_ends_with_it(cx: &mut TestAppContext) {
        let runtime = runtime();
        let disk = Disk::default();
        disk.write(&png(RED));
        let (f, cx) = Fixture::open(cx);
        f.change(cx, |v| v.rpc = Some(connect(&runtime, &disk)));
        pass(1, &runtime, cx);
        let wait = |seconds, cx: &mut VisualTestContext| {
            let before = disk.stats.load(Ordering::SeqCst);
            pass(seconds, &runtime, cx);
            disk.stats.load(Ordering::SeqCst) - before
        };
        let draws = f.draws(cx).gallery;
        let asked = wait(4, cx);
        assert!((3..=4).contains(&asked), "{asked} checks of one file");
        assert_eq!(f.draws(cx).gallery, draws);
        f.change(cx, |v| v.surfaces.tabs.clear());
        wait(1, cx);
        assert_eq!(wait(3, cx), 0);
    }

    // Catches an overwritten video that the player or a copy refuses, because the gallery still
    // holds the version it opened with.
    #[gpui::test]
    fn an_overwritten_video_is_held_at_its_new_version(cx: &mut TestAppContext) {
        let runtime = runtime();
        let disk = Disk {
            media: Some("video/mp4"),
            ..Default::default()
        };
        disk.write(b"clip");
        let (f, cx) = Fixture::open(cx);
        f.change(cx, |v| {
            v.rpc = Some(connect(&runtime, &disk));
            let photos = Arc::make_mut(v.documents.get_mut("photos").unwrap());
            for asset in &mut photos.assets {
                (asset.source, asset.kind) = ("clip.mp4".into(), "video".into());
            }
        });
        pass(1, &runtime, cx);
        let version = |cx: &mut VisualTestContext| {
            f.gallery
                .read_with(cx, |g, _| g.images[&(1, false)].version.clone())
        };
        assert_eq!(version(cx), [1]);
        disk.write(b"longer clip");
        pass(4, &runtime, cx);
        assert_eq!(version(cx), [2]);
    }
}
