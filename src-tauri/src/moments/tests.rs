use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use app_core::media::MediaPath;
use app_core::{
    AudioProps, Clip, ClipFields, ClipId, ClipSource, Document, MediaId, Project, Speed,
    VisualProps,
};
use vision::Face;

use super::*;
use crate::ipc::types::{JobId, JobKind, JobStage};
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};
use crate::jobs::{JobManager, JobRequest};
use crate::motion_analysis::FaceSource;

/// The media at `path`, as an import makes it.
pub(crate) fn asset_at(path: &Path) -> MediaAsset {
    let probed = engine::media::probe(path).unwrap();
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: engine::media::fingerprint(path).unwrap(),
        info: probed.info,
    }
}

pub(crate) fn fixture(name: &str) -> MediaAsset {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/engine/tests/fixtures/media"
    );
    asset_at(&PathBuf::from(folder).join(name))
}

/// All of the video `asset` at `percent` of its speed, on the main track of a new project.
pub(crate) fn project_with(asset: MediaAsset, percent: u16) -> (Project, ClipId) {
    let mut project = Project::new("Moments");
    let clip = Clip::from(ClipFields {
        id: ClipId::new(),
        name: "clip".into(),
        start: Time::ZERO,
        duration: Time(asset.info.duration.unwrap().flicks() / i64::from(percent) * 100),
        source: ClipSource::Media {
            media: asset.id,
            source_in: Time::ZERO,
            speed: Speed::new(percent).unwrap(),
            reverse: false,
            loop_len: None,
            curve: None,
        },
        link: None,
        group: None,
        visual: Some(VisualProps::default()),
        audio: (!asset.info.audio.is_empty()).then(AudioProps::default),
        color: None,
        markers: Vec::new(),
        animations: app_core::effects::ClipAnimations::default(),
        effects: Vec::new(),
        transition: None,
    });
    let id = clip.id;
    project.media.push(asset);
    let main = project.main_index().unwrap();
    project.tracks[main].clips = vec![clip];
    project.validate().unwrap();
    (project, id)
}

pub(crate) fn host(project: &Project) -> (Arc<FakeHost>, mpsc::Receiver<JobId>, JobManager) {
    let (host, rx) = FakeHost::new();
    *host.document.lock().unwrap() = Document::new(project.clone());
    let jobs = JobManager::with_workers(host.clone(), 1);
    (host, rx, jobs)
}

pub(crate) fn result(
    host: &FakeHost,
    rx: &mpsc::Receiver<JobId>,
    id: JobId,
) -> Result<(), IpcError> {
    while wait_finished(rx) != id {}
    host.events()
        .into_iter()
        .find_map(|e| match e {
            Recorded::Finished(f) if f.job_id == id => Some(f.result),
            _ => None,
        })
        .expect("finished")
}

/// Calls `see` for every picture and finds nobody.
struct Nobody<F>(F);

impl<F: FnMut() + Send> Detect for Nobody<F> {
    fn detect(&mut self, _: &RgbImage) -> Result<Vec<Face>, VisionError> {
        (self.0)();
        Ok(Vec::new())
    }
}

/// A detector that finds nobody, and how often it was asked.
pub(crate) fn nobody() -> (FaceSource, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let faces = watched(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    });
    (faces, calls)
}

/// A detector that finds nobody and calls `see` for every picture.
pub(crate) fn watched(see: impl Fn() + Clone + Send + Sync + 'static) -> FaceSource {
    let load: Arc<LoadDetector> =
        Arc::new(move || Ok(Box::new(Nobody(see.clone())) as Box<dyn Detect>));
    FaceSource { cache: None, load }
}

/// Runs `body` in a job and returns what it gives.
fn in_job<T: Send + 'static>(body: impl FnOnce(&JobContext) -> T + Send + 'static) -> T {
    let (_host, _rx, jobs) = host(&Project::new("Job"));
    let (tx, done) = mpsc::channel();
    jobs.start_long(
        JobRequest::new(JobKind::Highlights, JobStage::RatingMoments),
        move |ctx| {
            tx.send(body(&ctx)).unwrap();
            ctx.finish(Ok(()));
        },
    );
    done.recv().unwrap()
}

#[test]
fn a_video_is_sampled_cut_and_remembered() {
    let asset = fixture("scene-cuts.mp4");
    let (faces, calls) = nobody();
    let counted = Arc::clone(&calls);
    let (first, second, other) = in_job(move |ctx| {
        let cache = MomentCache::default();
        let mut looker = Looker {
            ctx,
            cache: &cache,
            load: &*faces.load,
            detector: None,
        };
        let whole = Time::ZERO..asset.info.duration.unwrap();
        let mut steps = Vec::new();
        let first = looker
            .look_at(&asset, whole.clone(), &mut |done| steps.push(done))
            .unwrap();
        assert!(steps.is_sorted() && steps.iter().all(|s| (0.0..=1.0).contains(s)));
        let looked = counted.load(Ordering::Relaxed);
        let second = looker.look_at(&asset, whole, &mut |_| {}).unwrap();
        assert_eq!(counted.load(Ordering::Relaxed), looked, "from memory");
        // A part that lies between two grid points.
        let part = Time(FLICKS_PER_SECOND * 11 / 10)..Time(FLICKS_PER_SECOND * 14 / 10);
        let other = looker.look_at(&asset, part, &mut |_| {}).unwrap();
        (first, second, other)
    });
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(first.cuts, [1, 2].map(Time::from_seconds));
    assert!(first.samples.len() >= 6, "{:?}", first.samples);
    assert!(first.samples.is_sorted_by(|a, b| a.time < b.time));
    assert!(first.samples.iter().all(|s| s.rating.is_some() && !s.face));
    assert_eq!(first.samples[0].change, 0.0);
    assert!(first.samples.iter().any(|s| s.change > MAYBE_CUT));
    assert_eq!((other.samples.len(), &other.cuts[..]), (1, &[][..]));
    assert_eq!(other.samples[0].time, other.range.start);
}

#[test]
fn photos_and_animated_stickers_are_one_picture_and_a_damaged_file_says_so() {
    let media = ["image.png", "animated.gif", "animated.webp"].map(fixture);
    let mut damaged = fixture("scene-cuts.mp4");
    damaged.path = fixture("image.png").path;
    let error = in_job(move |ctx| {
        let (faces, _) = nobody();
        let cache = MomentCache::default();
        let mut looker = Looker {
            ctx,
            cache: &cache,
            load: &*faces.load,
            detector: None,
        };
        for asset in &media {
            let whole = Time::ZERO..asset.info.duration.unwrap_or(Time::ZERO);
            let footage = looker.look_at(asset, whole, &mut |_| {}).unwrap();
            let [sample] = footage.samples[..] else {
                panic!("one picture");
            };
            assert!(sample.time == Time::ZERO && sample.rating.is_some());
        }
        damaged.path = MediaPath::absolute("C:\\nowhere\\at all.mp4");
        looker
            .look_at(&damaged, Time::ZERO..Time::from_seconds(3), &mut |_| {})
            .unwrap_err()
    });
    assert!(error.is_the_files_fault(), "{error:?}");
}

#[test]
fn only_differing_neighbours_and_the_ends_are_searched_for_cuts() {
    let s = Time::from_seconds;
    let sample = |time, change| Sample {
        time: s(time),
        rating: None,
        face: false,
        change,
    };
    let samples = [
        sample(1, 0.0),
        sample(2, 0.1),
        sample(4, 0.3),
        sample(6, 0.0),
    ];
    let found = suspects(&(s(0)..s(7)), &samples);
    assert_eq!(found, [s(0)..s(1), s(2)..s(4), s(6)..s(7)]);
    assert_eq!(suspects(&(s(1)..s(6)), &samples), [s(2)..s(4)]);
    assert_eq!(suspects(&(s(0)..s(7)), &[]), []);
}

/// How long looking through real media takes (the numbers of the design, §3.4).
#[test]
#[ignore = "needs CUTFRAME_TEST_MEDIA; timing, run in release by hand"]
fn real_media_timing() {
    let Some(folder) = std::env::var_os("CUTFRAME_TEST_MEDIA").map(PathBuf::from) else {
        eprintln!("CUTFRAME_TEST_MEDIA is not set");
        return;
    };
    for name in [
        "phone-iphone-4k-hevc-hlg-dv84-30s.mov",
        "phone-android-4k60-hevc-30s.mp4",
        "phone-1080p-h264-sdr-30s.mp4",
        "long-1080p-h264-5min.mp4",
        "people/talking-1080p-ccbysa.webm",
    ] {
        let asset = asset_at(&folder.join(name));
        let length = asset.info.duration.unwrap();
        let (footage, elapsed) = in_job(move |ctx| {
            let cache = MomentCache::default();
            let mut looker = Looker {
                ctx,
                cache: &cache,
                load: &crate::face_blur::load_yunet,
                detector: None,
            };
            let started = Instant::now();
            let mut sampled = None;
            let footage = looker
                .look_at(&asset, Time::ZERO..length, &mut |done| {
                    if done >= SAMPLES_SHARE {
                        sampled.get_or_insert_with(|| started.elapsed());
                    }
                })
                .unwrap();
            (footage, (sampled, started.elapsed()))
        });
        eprintln!(
            "{name}: {:.0} s, {} samples ({} rated, {} with a face), {} cuts; pictures {:?}, all {:?}",
            length.as_seconds_f64(),
            footage.samples.len(),
            footage
                .samples
                .iter()
                .filter(|s| s.rating.is_some())
                .count(),
            footage.samples.iter().filter(|s| s.face).count(),
            footage.cuts.len(),
            elapsed.0,
            elapsed.1
        );
    }
}
