use std::sync::mpsc;

use app_core::command::{HistoryLabel, RemoveUpscales, ShowUpscale};
use app_core::{Clip, ClipFields, Document, VisualProps};

use super::*;
use crate::derived::tests::{open_h264, test_gpu};
use crate::ipc::types::{ClipUpscaleView, UpscaleOfferView};
use crate::jobs::JobHost;
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

fn ms(ms: i64) -> Time {
    Time::from_flicks(ms * app_core::FLICKS_PER_SECOND / 1000)
}

fn open_test() -> Result<Tools, IpcError> {
    Ok((test_gpu(), UpscaleModel::synthetic(16, 1, 1)))
}

const SETUP: Setup = Setup {
    open: open_test,
    free_space: |_| None,
};

struct Bench {
    host: Arc<FakeHost>,
    rx: mpsc::Receiver<JobId>,
    jobs: JobManager,
    slot: Arc<UpscaleSlot>,
    probe: Arc<EncoderProbe>,
    dir: PathBuf,
    clip: ClipId,
}

impl Bench {
    /// A project with a clip of 200 ms, 200 ms into the video.
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("cutframe-upscale-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Street.mp4");
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/engine/tests/fixtures");
        std::fs::copy(fixtures.join("media/h264-aac.mp4"), &path).unwrap();
        let probed = engine::media::probe(&path).unwrap();
        let asset = MediaAsset {
            id: MediaId::new(),
            kind: probed.kind,
            path: MediaPath::absolute(path.to_string_lossy()),
            fingerprint: engine::media::fingerprint(&path).unwrap(),
            info: probed.info,
        };
        let mut project = Project::new("Street");
        let clip = Clip::from(ClipFields {
            source: ClipSource::media_at(asset.id, ms(200)),
            visual: Some(VisualProps::default()),
            ..Clip::color("Street", Time::ZERO, ms(200), app_core::Rgba8::BLACK).into()
        });
        let id = clip.id;
        project.media.push(asset);
        let main = project.main_index().unwrap();
        project.tracks[main].clips = vec![clip];
        project.validate().unwrap();
        let (host, rx) = FakeHost::new();
        *host.document.lock().unwrap() = Document::new(project);
        Self {
            jobs: JobManager::with_workers(host.clone(), 1),
            host,
            rx,
            slot: Arc::default(),
            probe: Arc::new(EncoderProbe::with_runner(open_h264)),
            dir,
            clip: id,
        }
    }

    fn start_with(&self, setup: Setup, timeline: OpenTimeline) -> Result<JobId, IpcError> {
        let locations = Locations {
            project_file: Some(self.dir.join("Street.cutframe")),
            music: None,
            fallback: self.dir.join("data"),
        };
        let (slot, probe) = (Arc::clone(&self.slot), Arc::clone(&self.probe));
        start(
            &self.jobs, slot, probe, setup, timeline, locations, self.clip,
        )
    }

    fn start(&self) -> Result<JobId, IpcError> {
        self.start_with(SETUP, self.host.snapshot().into())
    }

    fn result(&self, id: JobId) -> Result<(), IpcError> {
        while wait_finished(&self.rx) != id {}
        let mut events = self.host.events().into_iter();
        events
            .find_map(|e| match e {
                Recorded::Finished(f) if f.job_id == id => Some(f.result),
                _ => None,
            })
            .expect("finished")
    }

    /// Changes the project the document starts from.
    fn change(&self, change: impl FnOnce(&mut Project, usize)) {
        let mut project = (*self.host.snapshot()).clone();
        let main = project.main_index().unwrap();
        change(&mut project, main);
        *self.host.document.lock().unwrap() = Document::new(project);
    }

    fn view(&self) -> Option<ClipUpscaleView> {
        let project = self.host.snapshot();
        let (_, clip) = project.clip(self.clip).unwrap();
        ClipUpscaleView::of(&project, clip)
    }

    fn files(&self) -> usize {
        std::fs::read_dir(self.dir.join("Street patches")).map_or(0, Iterator::count)
    }

    fn untouched(&self) {
        assert_eq!(self.files(), 0);
        assert_eq!(self.host.document.lock().unwrap().history_len(), 0);
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_clip_gets_a_picture_twice_as_large() {
    let bench = Bench::new();
    assert_eq!(bench.view(), None);
    let id = bench.start().unwrap();
    assert_eq!(bench.result(id), Ok(()));

    let project = bench.host.snapshot();
    let (_, clip) = project.clip(bench.clip).unwrap();
    let upscale = project.upscale_of(clip).expect("shown").clone();
    let video = project.media[0].info.video.as_ref().unwrap();
    assert_eq!(upscale.picture, (video.width, video.height));
    assert_eq!(upscale.output, (video.width * 2, video.height * 2));
    let length = project.media[0].info.duration.unwrap();
    assert_eq!(
        (upscale.start, upscale.end),
        (Time::ZERO, length.min(ms(1400)))
    );
    let enhanced = project.media_asset(upscale.enhanced).unwrap();
    let larger = enhanced.info.video.as_ref().unwrap();
    assert_eq!((larger.width, larger.height), upscale.output);
    assert_eq!(enhanced.file_name(), "Street upscaled.mp4");
    let view = |shown| ClipUpscaleView {
        id: upscale.id,
        shown,
        complete: true,
    };
    assert_eq!(bench.view(), Some(view(true)));

    let path = PathBuf::from(&enhanced.path.absolute);
    {
        let mut doc = bench.host.document.lock().unwrap();
        assert_eq!(doc.undo_label(), Some(HistoryLabel::Upscale));
        assert_eq!(doc.history_len(), 1);
        let hide = ShowUpscale::new(bench.clip, upscale.id, false);
        doc.execute(Box::new(hide)).unwrap();
    }
    assert_eq!(bench.view(), Some(view(false)));
    {
        let mut doc = bench.host.document.lock().unwrap();
        doc.execute(Box::new(RemoveUpscales::new(upscale.media)))
            .unwrap();
        assert_eq!(doc.project().media.len(), 1);
        assert!(doc.undo() && doc.undo() && doc.undo());
        assert_eq!(doc.project().media.len(), 1);
    }
    assert_eq!(bench.view(), None);
    assert!(path.is_file(), "redo needs it");
}

#[test]
fn a_cancelled_run_leaves_nothing_and_can_be_repeated() {
    let bench = Bench::new();
    let id = bench.start().unwrap();
    assert!(matches!(bench.start(), Err(IpcError::Busy(_)) | Ok(_)));
    bench.jobs.cancel(id);
    if matches!(bench.result(id), Err(IpcError::Cancelled(_))) {
        bench.untouched();
        let id = bench.start().unwrap();
        assert_eq!(bench.result(id), Ok(()));
    }
    assert_eq!(bench.files(), 1);
}

#[test]
fn a_clip_that_is_gone_meanwhile_is_stale() {
    let bench = Bench::new();
    let timeline: OpenTimeline = bench.host.snapshot().into();
    bench.change(|project, main| project.tracks[main].clips.clear());
    let id = bench.start_with(SETUP, timeline).unwrap();
    assert!(matches!(bench.result(id), Err(IpcError::Stale(_))));
    bench.untouched();
}

#[test]
fn without_a_hardware_gpu_or_room_nothing_is_made() {
    let bench = Bench::new();
    let none = Setup {
        open: || Err(unavailable("no hardware GPU")),
        ..SETUP
    };
    let id = bench
        .start_with(none, bench.host.snapshot().into())
        .unwrap();
    assert!(matches!(bench.result(id), Err(IpcError::Unavailable(_))));
    bench.untouched();

    let full = Setup {
        free_space: |_| Some(SPARE_BYTES),
        ..SETUP
    };
    let result = bench.start_with(full, bench.host.snapshot().into());
    assert!(matches!(result, Err(IpcError::DiskFull(_))), "{result:?}");
    bench.untouched();
}

#[test]
fn refused_clips_start_nothing() {
    type Change = fn(&mut Project, usize);
    type Expected = fn(&IpcError) -> bool;
    let cases: [(&str, Change, Expected); 7] = [
        (
            "no clip",
            |p, main| p.tracks[main].clips.clear(),
            |e| matches!(e, IpcError::InvalidEdit(_)),
        ),
        (
            "a colour",
            |p, main| {
                p.tracks[main].clips[0].source = ClipSource::Color {
                    color: app_core::Rgba8::BLACK,
                }
            },
            |e| matches!(e, IpcError::InvalidEdit(_)),
        ),
        (
            "locked",
            |p, main| p.tracks[main].locked = true,
            |e| matches!(e, IpcError::TrackLocked(_)),
        ),
        (
            "too large",
            |p, _| p.media[0].info.video.as_mut().unwrap().width = 1922,
            |e| matches!(e, IpcError::Unavailable(_)),
        ),
        (
            "10 bit",
            |p, _| p.media[0].info.video.as_mut().unwrap().bit_depth = 10,
            |e| matches!(e, IpcError::Unavailable(_)),
        ),
        (
            "offline",
            |p, _| p.media[0].path = MediaPath::absolute("Z:/gone.mp4"),
            |e| matches!(e, IpcError::Unavailable(_)),
        ),
        (
            "too long",
            |p, main| {
                p.media[0].info.duration = Some(Time::from_seconds(600));
                p.tracks[main].clips[0].duration = MAX_RANGE + ms(1);
            },
            |e| matches!(e, IpcError::Unavailable(_)),
        ),
    ];
    for (what, change, expected) in cases {
        let bench = Bench::new();
        bench.change(change);
        let err = bench.start().expect_err(what);
        assert!(expected(&err), "{what}: {err:?}");
        bench.untouched();
    }
}

#[test]
fn the_offer_is_the_upright_size() {
    let bench = Bench::new();
    let mut asset = bench.host.snapshot().media[0].clone();
    let video = asset.info.video.as_mut().unwrap();
    let (width, height) = (video.width * 2, video.height * 2);
    video.rotation = app_core::media::Rotation::Cw90;
    let offer = UpscaleOfferView::of(&asset).unwrap();
    assert_eq!((offer.width, offer.height), (height, width));
    assert_eq!(offer.bytes_per_minute, 75_000_000, "10 Mb/s");
    asset.info.animated = true;
    assert_eq!(UpscaleOfferView::of(&asset), None);
}
