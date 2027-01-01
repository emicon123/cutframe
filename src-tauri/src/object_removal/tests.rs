use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

use app_core::command::HistoryLabel;
use app_core::media::{ColorInfo, MediaPath};
use app_core::tracking::{RegionSample, TrackedRegionKind};
use app_core::{Clip, ClipFields, Document, Rational, Vec2, VisualProps};

use super::*;
use crate::jobs::JobHost;
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

const W: usize = 320;
const H: usize = 192;
const FRAMES: usize = 45;
const FPS: i32 = 30;

fn info(rotation: Rotation) -> VideoStreamInfo {
    VideoStreamInfo {
        stream_index: 0,
        codec: "ffv1".into(),
        width: W as u32,
        height: H as u32,
        sample_aspect: Rational::ONE,
        rotation,
        frame_rate: Rational::new(i64::from(FPS), 1).ok(),
        pixel_format: "yuv420p".into(),
        bit_depth: 8,
        color: ColorInfo::default(),
        hdr: None,
    }
}

fn frame_time(n: usize) -> Time {
    Time::from_flicks(n as i64 * app_core::FLICKS_PER_SECOND / i64::from(FPS))
}

/// The object in frame `n`, in pixels.
fn thing(n: usize) -> [f32; 4] {
    let x = 30.0 + 4.0 * n as f32;
    [x, 80.0, x + 36.0, 116.0]
}

/// Brightness of the scene, with or without the object.
fn luma(n: usize, x: usize, y: usize, with: bool) -> u16 {
    let [x0, y0, x1, y1] = thing(n);
    let (fx, fy) = (x as f32, y as f32);
    if with && fx > x0 && fx < x1 && fy > y0 && fy < y1 {
        return 235;
    }
    let wave = |a: f32, b: f32| (a * fx + b * fy).sin();
    (110.0 + 30.0 * wave(0.12, 0.05) + 25.0 * wave(-0.06, 0.15) + 20.0 * wave(0.3, 0.22)) as u16
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cutframe-removal-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A project with the video of [`luma`] and its object tracked.
fn project(dir: &Path) -> (Project, ClipId, TrackedRegionId) {
    let path = dir.join("Street.mov");
    let mut writer = PatchWriter::create(&path, &info(Rotation::None), (W, H), (1, FPS)).unwrap();
    for n in 0..FRAMES {
        let bright = (0..W * H).map(|at| luma(n, at % W, at / W, true)).collect();
        let colour = vec![128; W * H / 4];
        let planes = [bright, colour.clone(), colour];
        writer.write(frame_time(n), frame_time(1), &planes).unwrap();
    }
    writer.finish().unwrap();
    let probed = engine::media::probe(&path).unwrap();
    let asset = MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: engine::media::fingerprint(&path).unwrap(),
        info: probed.info,
    };
    let sample = |n: usize| {
        let [x0, y0, x1, y1] = thing(n);
        let (w, h) = (W as f32, H as f32);
        RegionSample {
            time: frame_time(n),
            center: Vec2 {
                x: (x0 + x1) / 2.0 / w,
                y: (y0 + y1) / 2.0 / h,
            },
            size: Vec2 {
                x: (x1 - x0) / w,
                y: (y1 - y0) / h,
            },
        }
    };
    let region = TrackedRegion {
        id: TrackedRegionId::new(),
        media: asset.id,
        kind: TrackedRegionKind::Object,
        number: 1,
        name: None,
        track: RegionTrack {
            samples: (0..FRAMES).map(sample).collect(),
        },
    };
    let region_id = region.id;
    let mut project = Project::new("Street");
    let clip = Clip::from(ClipFields {
        source: ClipSource::media_at(asset.id, Time::ZERO),
        visual: Some(VisualProps::default()),
        ..Clip::color(
            "Street",
            Time::ZERO,
            frame_time(FRAMES),
            app_core::Rgba8::BLACK,
        )
        .into()
    });
    let id = clip.id;
    project.media.push(asset);
    project.tracked_regions.push(region);
    let main = project.main_index().unwrap();
    project.tracks[main].clips = vec![clip];
    project.validate().unwrap();
    (project, id, region_id)
}

struct Bench {
    host: Arc<FakeHost>,
    rx: mpsc::Receiver<JobId>,
    jobs: JobManager,
    slot: Arc<RemovalSlot>,
    dir: PathBuf,
    request: Request,
}

impl Bench {
    fn new() -> Self {
        let dir = temp_dir();
        let (project, clip, region) = project(&dir);
        let (host, rx) = FakeHost::new();
        *host.document.lock().unwrap() = Document::new(project);
        let jobs = JobManager::with_workers(host.clone(), 1);
        Self {
            host,
            rx,
            jobs,
            slot: Arc::default(),
            dir,
            request: Request {
                clip,
                region,
                margin: 0.1,
            },
        }
    }

    fn start(&self, request: Request) -> Result<JobId, IpcError> {
        let locations = Locations {
            project_file: Some(self.dir.join("Street.cutframe")),
            music: None,
            fallback: self.dir.join("data"),
        };
        let timeline = self.host.snapshot().into();
        let slot = Arc::clone(&self.slot);
        start(&self.jobs, slot, timeline, locations, request)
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

    /// Files in the folder for patches.
    fn files(&self) -> usize {
        std::fs::read_dir(self.dir.join("Street patches")).map_or(0, Iterator::count)
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn the_background_takes_the_place_of_the_object() {
    let bench = Bench::new();
    let id = bench.start(bench.request).unwrap();
    assert_eq!(bench.result(id), Ok(()));
    let report = bench.host.events().into_iter().find_map(|e| match e {
        Recorded::ObjectRemoval(r) => Some(r),
        _ => None,
    });
    let report = report.expect("a report");
    assert_eq!((report.job_id, report.clip), (id, bench.request.clip));
    assert!(report.made_up < 0.01, "{}", report.made_up);
    let output = JobOutput::Removed {
        removal: report.removal,
        made_up: report.made_up,
    };
    assert_eq!(bench.jobs.output(id), Some(output));

    let project = bench.host.snapshot();
    let (_, clip) = project.clip(bench.request.clip).unwrap();
    let removal = project.removals_of(clip).next().expect("shown").clone();
    assert_eq!(removal.id, report.removal);
    assert_eq!(
        (removal.start, removal.end),
        (Time::ZERO, frame_time(FRAMES))
    );
    // Every frame of the patch is the scene without the object, at the same time as its frame.
    let patch = project.media_asset(removal.patch).unwrap();
    let range = Time::ZERO..removal.end;
    let mut n = 0;
    let mut sum = 0;
    let path = Path::new(&patch.path.absolute);
    stored_frames(path, patch, range, &AtomicBool::new(false), &mut |frame| {
        assert_eq!(frame.time, frame_time(n));
        let (left, top) = removal.path.at(frame.time);
        let width = frame.size.0;
        for (at, value) in frame.planes[0].iter().enumerate() {
            let (x, y) = (left as usize + at % width, top as usize + at / width);
            sum += u64::from(value.abs_diff(luma(n, x, y, false)));
        }
        n += 1;
        ControlFlow::Continue(())
    })
    .unwrap();
    assert_eq!(n, FRAMES);
    let mean = sum as f64 / (n as u32 * removal.tile.0 * removal.tile.1) as f64;
    assert!(mean < 1.0, "{mean}");

    let mut doc = bench.host.document.lock().unwrap();
    assert_eq!(doc.undo_label(), Some(HistoryLabel::RemoveObject));
    assert_eq!(doc.history_len(), 1);
    assert!(doc.undo());
    assert_eq!(doc.project().media.len(), 1);
    assert!(path.is_file(), "redo needs it");
}

#[test]
fn a_cancelled_run_leaves_nothing_and_can_be_repeated() {
    let bench = Bench::new();
    let id = bench.start(bench.request).unwrap();
    let again = bench.start(bench.request);
    // The first run may be over already on a fast machine.
    assert!(matches!(again, Err(IpcError::Busy(_)) | Ok(_)));
    bench.jobs.cancel(id);
    if matches!(bench.result(id), Err(IpcError::Cancelled(_))) {
        assert_eq!(bench.files(), 0);
        assert_eq!(bench.host.document.lock().unwrap().history_len(), 0);
    }
    if again.is_err() {
        let id = bench.start(bench.request).unwrap();
        assert_eq!(bench.result(id), Ok(()));
    }
}

#[test]
fn a_clip_that_is_gone_meanwhile_is_stale() {
    let bench = Bench::new();
    let timeline: OpenTimeline = bench.host.snapshot().into();
    let mut emptied = (*bench.host.snapshot()).clone();
    let main = emptied.main_index().unwrap();
    emptied.tracks[main].clips.clear();
    *bench.host.document.lock().unwrap() = Document::new(emptied);
    let locations = Locations {
        project_file: Some(bench.dir.join("Street.cutframe")),
        music: None,
        fallback: bench.dir.join("data"),
    };
    let slot = Arc::clone(&bench.slot);
    let id = start(&bench.jobs, slot, timeline, locations, bench.request).unwrap();
    assert!(matches!(bench.result(id), Err(IpcError::Stale(_))));
    assert_eq!(bench.files(), 0);
}

#[test]
fn wrong_requests_start_nothing() {
    let bench = Bench::new();
    let refused = |request: Request| {
        let result = bench.start(request);
        assert!(
            matches!(result, Err(IpcError::InvalidEdit(_))),
            "{result:?}"
        );
    };
    refused(Request {
        clip: ClipId::new(),
        ..bench.request
    });
    refused(Request {
        region: TrackedRegionId::new(),
        ..bench.request
    });
    refused(Request {
        margin: 1.5,
        ..bench.request
    });
}

#[test]
fn the_tile_covers_the_object_in_every_rotation() {
    // Upright: a tall box at the top left.
    let track = RegionTrack {
        samples: vec![RegionSample {
            time: Time::ZERO,
            center: Vec2 { x: 0.2, y: 0.3 },
            size: Vec2 { x: 0.1, y: 0.2 },
        }],
    };
    let object = |rotation| {
        let shape = Shape::new(&info(rotation), &track, 0.0).unwrap();
        let object = shape.object(Time::ZERO);
        let tile = shape.tile(object);
        assert!(tile.x as f32 <= object[0] - shape.soft || tile.x == 0);
        assert!((tile.x + tile.width) as f32 >= object[2] + shape.soft);
        assert!(tile.y as f32 <= object[1] - shape.soft || tile.y == 0);
        let bottom = tile.y + tile.height;
        assert!(bottom as f32 >= object[3] + shape.soft || bottom == H);
        let center = ((object[0] + object[2]) / 2.0, (object[1] + object[3]) / 2.0);
        (
            (center.0 / W as f32 * 100.0).round() as i32,
            (center.1 / H as f32 * 100.0).round() as i32,
        )
    };
    assert_eq!(object(Rotation::None), (20, 30));
    assert_eq!(object(Rotation::Cw90), (30, 80));
    assert_eq!(object(Rotation::Cw180), (80, 70));
    assert_eq!(object(Rotation::Cw270), (70, 20));
}

/// Shows `path` for at most `length` in place of the made-up street, with an object at `place` (centre
/// and size, both axes 0..1) from the clip's start (0) to its end (1).
fn film(
    bench: &Bench,
    path: &Path,
    length: Time,
    place: impl Fn(f32) -> (Vec2, Vec2),
) -> MediaAsset {
    let probed = engine::media::probe(path).unwrap();
    let mut doc = bench.host.document.lock().unwrap();
    let mut project = doc.project().clone();
    let length = probed.info.duration.unwrap().min(length);
    let asset = &mut project.media[0];
    asset.path = MediaPath::absolute(path.to_string_lossy());
    asset.fingerprint = engine::media::fingerprint(path).unwrap();
    asset.info = probed.info;
    let asset = asset.clone();
    let main = project.main_index().unwrap();
    project.tracks[main].clips[0].duration = length;
    let sample = |n: i64| {
        let (center, size) = place(n as f32 / 60.0);
        let time = Time(length.0 * n / 60);
        RegionSample { time, center, size }
    };
    project.tracked_regions[0].track.samples = (0..=60).map(sample).collect();
    project.validate().unwrap();
    *doc = Document::new(project);
    asset
}

/// Nothing in the picture but the object: the camera's motion cannot be found.
#[test]
fn a_plain_background_stays_plain() {
    let bench = Bench::new();
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/engine/tests/fixtures/media/face-pan-2s.mkv");
    // A 90 pixel square moves from x 10 to 220 of 320, at y 45 of 180.
    film(&bench, &path, Time::from_seconds(2), |at| {
        let center = Vec2 {
            x: (55.0 + 210.0 * at) / 320.0,
            y: 0.5,
        };
        (
            center,
            Vec2 {
                x: 90.0 / 320.0,
                y: 0.5,
            },
        )
    });
    let request = Request {
        margin: 0.25,
        ..bench.request
    };
    let id = bench.start(request).unwrap();
    assert_eq!(bench.result(id), Ok(()));
    let project = bench.host.snapshot();
    let removal = &project.object_removals[0];
    let patch = project.media_asset(removal.patch).unwrap();
    let path = Path::new(&patch.path.absolute);
    let range = Time::ZERO..removal.end - removal.start;
    let mut worst = 0;
    stored_frames(path, patch, range, &AtomicBool::new(false), &mut |frame| {
        for plane in frame.planes {
            let (low, high) = (plane.iter().min().unwrap(), plane.iter().max().unwrap());
            worst = worst.max(high - low);
        }
        ControlFlow::Continue(())
    })
    .unwrap();
    assert!(worst <= 8, "{worst}");
}

/// The time a removal takes, on (at most) ten seconds of a video of one's own:
///
/// ```text
/// CUTFRAME_REMOVAL_VIDEO=clip.mp4 cargo test --release -p cutframe --lib measure_a_removal -- --ignored --nocapture
/// ```
///
/// An object of a tenth of the picture's height crosses its middle half (`CUTFRAME_REMOVAL_SIZE`: other
/// fractions).
#[test]
#[ignore = "a measurement"]
fn measure_a_removal() {
    let Some(path) = std::env::var_os("CUTFRAME_REMOVAL_VIDEO").map(PathBuf::from) else {
        return;
    };
    let size = std::env::var("CUTFRAME_REMOVAL_SIZE").ok();
    let size: f32 = size.map_or(0.1, |s| s.parse().unwrap());
    let bench = Bench::new();
    let video = film(&bench, &path, Time::from_seconds(10), |at| {
        (
            Vec2 {
                x: 0.25 + 0.5 * at,
                y: 0.5,
            },
            Vec2 {
                x: size * 0.6,
                y: size,
            },
        )
    });
    let info = video.info.video.unwrap();
    let started = std::time::Instant::now();
    let id = bench.start(bench.request).unwrap();
    assert_eq!(bench.result(id), Ok(()));
    println!(
        "{} x {}, object {size} of the height: {:.1} s",
        info.width,
        info.height,
        started.elapsed().as_secs_f64()
    );
}
