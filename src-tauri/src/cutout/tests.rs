use std::sync::OnceLock;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;

use app_core::command::{Command, RemoveEffects, SetCutoutSubject, SplitClips};
use app_core::effects::{EffectInstance, EffectInstanceId, EffectRef, EffectSettings};
use app_core::media::{ColorInfo, MediaPath, Rotation, VideoStreamInfo};
use app_core::tracking::{RegionSample, TrackedRegion, TrackedRegionId, TrackedRegionKind};
use app_core::{ClipFields, ClipSource, MediaId, Rational, Rgba8, Vec2, VisualProps};
use engine::media::derived::{DerivedKind, DerivedStore};
use engine::media::mattes::file_hash;
use engine::media::patch::PatchWriter;

use super::fake::FakeModels;
use super::*;
use crate::jobs::HoldReason;
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

const W: usize = 96;
const H: usize = 64;
const FPS: i32 = 10;
/// 12.5 s: chunks 0, 1, 2 and a short 3.
const FRAMES: usize = 125;
/// A new scene begins here: 6 s, in chunk 1.
const CUT: usize = 60;

fn frame_time(n: usize) -> Time {
    Time::from_flicks(n as i64 * app_core::FLICKS_PER_SECOND / i64::from(FPS))
}

fn write_video(path: &Path) {
    let info = VideoStreamInfo {
        stream_index: 0,
        codec: "ffv1".into(),
        width: W as u32,
        height: H as u32,
        sample_aspect: Rational::ONE,
        rotation: Rotation::None,
        frame_rate: Rational::new(i64::from(FPS), 1).ok(),
        pixel_format: "yuv420p".into(),
        bit_depth: 8,
        color: ColorInfo::default(),
        hdr: None,
    };
    let mut writer = PatchWriter::create(path, &info, (W, H), (1, FPS)).unwrap();
    for n in 0..FRAMES {
        let luma = |at: usize| {
            let (x, y) = (at % W, at / W);
            if n < CUT {
                40 + (x + n / 4) as u16
            } else if (x / 12 + y / 12) % 2 == 0 {
                230
            } else {
                20
            }
        };
        let colour = vec![if n < CUT { 90 } else { 170 }; W * H / 4];
        let planes = [(0..W * H).map(luma).collect(), colour.clone(), colour];
        writer.write(frame_time(n), frame_time(1), &planes).unwrap();
    }
    writer.finish().unwrap();
}

fn asset(path: &Path) -> MediaAsset {
    let probed = engine::media::probe(path).unwrap();
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: engine::media::fingerprint(path).unwrap(),
        info: probed.info,
    }
}

fn catalog() -> Arc<EffectCatalog> {
    static CATALOG: OnceLock<Arc<EffectCatalog>> = OnceLock::new();
    let load = || {
        Arc::new(crate::effects::load(
            Some(&crate::effects::repository_dir()),
        ))
    };
    Arc::clone(CATALOG.get_or_init(load))
}

fn background_removal() -> EffectInstance {
    let effect = EffectRef {
        id: app_core::effects::CUTOUT.parse().unwrap(),
        version: 1,
    };
    EffectInstance::new(EffectInstanceId::new(), effect, &EffectSettings::default())
}

/// A clip of `media` from its start without its background.
fn cut_out(media: MediaId, start: Time, duration: Time) -> Clip {
    Clip::from(ClipFields {
        source: ClipSource::media_at(media, Time::ZERO),
        visual: Some(VisualProps::default()),
        effects: vec![background_removal()],
        ..Clip::color("Clip", start, duration, Rgba8::BLACK).into()
    })
}

/// An object in the middle, tracked in the frames of `frames`.
fn object(media: MediaId, frames: Range<usize>) -> TrackedRegion {
    let sample = |n| RegionSample {
        time: frame_time(n),
        center: Vec2 { x: 0.5, y: 0.5 },
        size: Vec2 { x: 0.4, y: 0.6 },
    };
    TrackedRegion {
        id: TrackedRegionId::new(),
        media,
        kind: TrackedRegionKind::Object,
        number: 1,
        name: None,
        track: RegionTrack {
            samples: frames.map(sample).collect(),
        },
    }
}

#[derive(Clone)]
struct Host {
    app: Arc<FakeHost>,
    playhead: Arc<Mutex<Time>>,
    states: Arc<Mutex<Vec<CutoutStates>>>,
    matte_changes: Arc<AtomicUsize>,
}

impl CutoutHost for Host {
    fn media(&self) -> Option<OpenMedia> {
        Some(OpenMedia {
            project: lock(&self.app.document).root_snapshot(),
            statuses: lock(&self.app.statuses).clone(),
        })
    }

    fn shown(&self) -> Option<(Arc<Project>, Time)> {
        let project = lock(&self.app.document).snapshot();
        Some((project, *lock(&self.playhead)))
    }

    fn states_changed(&self, event: CutoutStatesChanged) {
        lock(&self.states).push(event.0);
    }

    fn mattes_changed(&self) {
        self.matte_changes.fetch_add(1, Ordering::Relaxed);
    }
}

/// Runs just before a chunk is stored; an error is what storing it gives.
type Hook = Box<dyn FnMut(&Bench, i64) -> Result<(), StoreError> + Send>;

/// The cutouts over a [`FakeHost`], a real store and the fake models.
struct Bench {
    host: Host,
    rx: Mutex<mpsc::Receiver<JobId>>,
    jobs: Arc<JobManager>,
    mattes: MatteStore,
    files: DerivedStore,
    models: FakeModels,
    cutouts: OnceLock<Arc<Cutouts>>,
    /// The chunks in the order they were stored.
    stored: Mutex<Vec<(i64, Chunk)>>,
    hook: Mutex<Option<Hook>>,
    dir: tempfile::TempDir,
}

impl Bench {
    /// One clip of the whole video, at the start of the main track.
    fn new() -> Arc<Self> {
        Self::with_clip(|_, _| {})
    }

    fn with_clip(change: impl FnOnce(&mut Project, &mut Clip)) -> Arc<Self> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Film.mov");
        write_video(&path);
        let asset = asset(&path);
        let mut clip = cut_out(asset.id, Time::ZERO, frame_time(FRAMES));
        let mut project = Project::new("Cutouts");
        project.media.push(asset);
        change(&mut project, &mut clip);
        let main = project.main_index().unwrap();
        project.tracks[main].clips.push(clip);
        Self::with_project(project, dir)
    }

    fn with_project(project: Project, dir: tempfile::TempDir) -> Arc<Self> {
        project.validate().unwrap();
        let (app, rx) = FakeHost::new();
        *lock(&app.document) = app_core::Document::new(project);
        let host = Host {
            app: Arc::clone(&app),
            playhead: Arc::default(),
            states: Arc::default(),
            matte_changes: Arc::default(),
        };
        let jobs = Arc::new(JobManager::with_workers(app, 1));
        let files = DerivedStore::open(&dir.path().join("cache"), u64::MAX / 4).unwrap();
        let mattes = MatteStore::default();
        mattes.attach(files.clone());
        let models = FakeModels::default();
        let bench = Arc::new(Self {
            host: host.clone(),
            rx: Mutex::new(rx),
            jobs: Arc::clone(&jobs),
            mattes: mattes.clone(),
            files,
            models: models.clone(),
            cutouts: OnceLock::new(),
            stored: Mutex::default(),
            hook: Mutex::default(),
            dir,
        });
        let models: Box<dyn CutoutModels> = match std::env::var_os(MODELS_ENV) {
            Some(dir) => Box::new(ModelStore::new(dir.into())),
            None => Box::new(models),
        };
        let mut cutouts = Cutouts::new(host, jobs, mattes, catalog(), models);
        let weak = Arc::downgrade(&bench);
        cutouts.commit = Box::new(move |store, key, step, chunk| {
            let bench = weak.upgrade().expect("the bench lives");
            let number = chunk_of(chunk.start());
            if let Some(hook) = &mut *lock(&bench.hook) {
                hook(&bench, number)?;
            }
            let copy = Chunk::parse(chunk.as_bytes().to_vec()).unwrap();
            store.commit(key, step, chunk)?;
            lock(&bench.stored).push((number, copy));
            Ok(())
        });
        bench.cutouts.set(Arc::new(cutouts)).unwrap();
        bench
    }

    fn cutouts(&self) -> &Arc<Cutouts> {
        self.cutouts.get().unwrap()
    }

    fn hook(&self, hook: impl FnMut(&Bench, i64) -> Result<(), StoreError> + Send + 'static) {
        *lock(&self.hook) = Some(Box::new(hook));
    }

    fn project(&self) -> Arc<Project> {
        lock(&self.host.app.document).root_snapshot()
    }

    fn clip(&self, index: usize) -> ClipId {
        self.project().clips().nth(index).unwrap().id
    }

    fn need(&self, index: usize) -> Need {
        let project = self.project();
        let clip = project.clips().nth(index).unwrap();
        needed(&project, clip, &catalog()).expect("needs mattes")
    }

    fn edit(&self, command: impl Command + 'static) {
        let mut document = lock(&self.host.app.document);
        document.execute(Box::new(command)).unwrap();
    }

    fn start(&self) -> Result<JobId, IpcError> {
        self.cutouts().start(&[], false)
    }

    /// The result of job `id`, which finishes next.
    fn finish(&self, id: JobId) -> Result<(), IpcError> {
        assert_eq!(wait_finished(&lock(&self.rx)), id);
        let events = self.host.app.events();
        let mut results = events.into_iter().filter_map(|event| match event {
            Recorded::Finished(event) if event.job_id == id => Some(event),
            _ => None,
        });
        results.next_back().unwrap().result
    }

    fn run(&self) -> Result<(), IpcError> {
        let id = self.start().expect("starts");
        self.finish(id)
    }

    fn order(&self) -> Vec<i64> {
        lock(&self.stored).iter().map(|(n, _)| *n).collect()
    }

    fn state(&self, index: usize) -> CutoutState {
        self.cutouts().update();
        let clip = self.clip(index);
        let states = self.cutouts().states();
        let own = states.clips.iter().find(|c| c.clip == clip);
        own.expect("a state").state
    }

    fn film(&self) -> PathBuf {
        self.dir.path().join("Film.mov")
    }
}

/// The matte of `chunk` at `time`: its middle and a corner.
fn look(chunk: &Chunk, time: Time) -> (u8, u8) {
    let alpha = chunk.decode(chunk.at(time)).unwrap();
    let (w, h) = chunk.size();
    let middle = (h / 2 * w + w / 2) as usize;
    (alpha[middle], alpha[0])
}

#[test]
fn a_job_makes_every_chunk_with_its_cuts_and_the_order_does_not_matter() {
    let bench = Bench::new();
    assert_eq!(bench.state(0), CutoutState::Missing { outdated: false });
    let changes = || bench.host.matte_changes.load(Ordering::Relaxed);
    let before = changes();
    bench.run().unwrap();
    assert_eq!(bench.order(), [0, 1, 2, 3]);
    assert_eq!(bench.state(0), CutoutState::Ready { gaps: false });
    assert_eq!(changes(), before + 1, "once for all chunks");
    let stored = lock(&bench.stored);
    for (number, chunk) in &*stored {
        let frames = if *number == 3 { 5 } else { 40 };
        assert_eq!(chunk.frames(), frames, "chunk {number}");
        assert_eq!(chunk.start(), chunk_start(*number));
        let cuts: Vec<_> = (0..frames).filter(|n| chunk.is_cut(*n)).collect();
        assert_eq!(cuts, if *number == 1 { vec![20] } else { vec![] });
        assert_eq!(look(chunk, chunk.time(3)), (255, 0));
    }

    // From the playhead on, then backwards: three runs, and the same files.
    let other = Bench::new();
    *lock(&other.host.playhead) = frame_time(95);
    other.run().unwrap();
    assert_eq!(other.order(), [2, 3, 1, 0]);
    for (number, chunk) in &*lock(&other.stored) {
        let same = &stored[*number as usize].1;
        assert_eq!(chunk.as_bytes(), same.as_bytes(), "chunk {number}");
    }
}

#[test]
fn the_clip_at_the_playhead_comes_first_and_shared_chunks_are_made_once() {
    // On a second track, later: the video from 8 s on.
    let bench = Bench::with_clip(|project, clip| {
        let media = project.media[0].id;
        let mut second = cut_out(media, clip.end(), frame_time(40));
        second.source = ClipSource::media_at(media, frame_time(80));
        let mut track = app_core::Track::new(app_core::TrackKind::Video, "Video 2");
        track.clips.push(second);
        project.tracks.insert(0, track);
    });
    *lock(&bench.host.playhead) = frame_time(FRAMES + 5);
    bench.run().unwrap();
    // The end of the second clip shows the frame at 12 s; then the rest of the first clip.
    let mut order = bench.order();
    assert_eq!(order[0], 2);
    order.sort_unstable();
    assert_eq!(order, [0, 1, 2, 3]);
}

#[test]
fn cancelling_keeps_what_is_finished_and_the_next_job_goes_on() {
    let bench = Bench::new();
    bench.hook(|bench, chunk| {
        if chunk == 1 {
            bench.cutouts().cancel();
        }
        Ok(())
    });
    assert!(matches!(bench.run(), Err(IpcError::Cancelled(_))));
    assert_eq!(bench.order(), [0, 1], "the one being stored is finished");
    assert_eq!(bench.state(0), CutoutState::Missing { outdated: false });
    bench.run().unwrap();
    assert_eq!(bench.order(), [0, 1, 2, 3]);
    // Everything is there: a job has nothing to do and needs no model.
    bench.models.absent.store(true, Ordering::Relaxed);
    bench.run().unwrap();
    assert_eq!(bench.order().len(), 4);
}

#[test]
fn the_job_waits_while_something_plays_and_only_one_runs() {
    let bench = Bench::new();
    bench.jobs.hold(HoldReason::Playback, true);
    let id = bench.start().unwrap();
    assert_eq!(bench.state(0), CutoutState::Preparing);
    assert!(matches!(bench.start(), Err(IpcError::Busy(_))));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(bench.order(), [] as [i64; 0]);
    bench.jobs.hold(HoldReason::Playback, false);
    bench.finish(id).unwrap();
    assert_eq!(bench.order().len(), 4);

    // Cancelled while it waits: nothing is left behind.
    let bench = Bench::new();
    bench.jobs.hold(HoldReason::Recording, true);
    let id = bench.start().unwrap();
    bench.cutouts().cancel();
    assert!(matches!(bench.finish(id), Err(IpcError::Cancelled(_))));
    assert_eq!(bench.state(0), CutoutState::Missing { outdated: false });
}

#[test]
fn an_object_is_kept_where_it_was_tracked_and_lost_elsewhere() {
    let bench = Bench::with_clip(|project, clip| {
        let region = object(project.media[0].id, 0..80);
        clip.visual.as_mut().unwrap().cutout = CutoutSubject::Object {
            region: region.id,
            marks: Vec::new(),
        };
        project.tracked_regions.push(region);
    });
    bench.run().unwrap();
    assert_eq!(bench.state(0), CutoutState::Ready { gaps: true });
    let stored = lock(&bench.stored);
    let (middle, corner) = look(&stored[0].1, frame_time(20));
    assert!(middle > 240 && corner == 0, "{middle} {corner}");
    // The last box also holds for the frame after it.
    assert!(look(&stored[1].1, frame_time(79)).0 > 240);
    assert_eq!(look(&stored[2].1, frame_time(100)), (0, 0));
}

#[test]
fn a_photo_has_one_matte() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Photo.jpg");
    let picture = RgbImage {
        width: 120,
        height: 80,
        data: vec![90; 120 * 80 * 3],
    };
    let jpeg = engine::media::picture::encode_jpeg(&picture).unwrap();
    std::fs::write(&path, jpeg).unwrap();
    let asset = asset(&path);
    let mut project = Project::new("Photo");
    let clip = cut_out(asset.id, Time::ZERO, Time::from_seconds(5));
    project.media.push(asset);
    let main = project.main_index().unwrap();
    project.tracks[main].clips.push(clip);
    let bench = Bench::with_project(project, dir);
    bench.run().unwrap();
    let stored = lock(&bench.stored);
    assert_eq!((stored.len(), stored[0].0, stored[0].1.frames()), (1, 0, 1));
    assert_eq!(look(&stored[0].1, Time::ZERO), (255, 0));
    drop(stored);
    assert_eq!(bench.state(0), CutoutState::Ready { gaps: false });
}

/// The first clip of a bench on the film with a moving head, with a retouch effect and no cutout.
fn retouched() -> Arc<Bench> {
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/engine/tests/fixtures/media");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Film.mov");
    std::fs::copy(fixtures.join("face-pan-2s.mkv"), &path).unwrap();
    let asset = asset(&path);
    let mut clip = cut_out(asset.id, Time::ZERO, Time::from_seconds(2));
    clip.effects[0].effect.id = "skin-smooth".parse().unwrap();
    let mut project = Project::new("Retouch");
    project.media.push(asset);
    let main = project.main_index().unwrap();
    project.tracks[main].clips.push(clip);
    Bench::with_project(project, dir)
}

fn face_state(bench: &Bench) -> CutoutState {
    bench.cutouts().update();
    let states = bench.cutouts().states();
    assert!(states.clips.is_empty(), "{states:?}");
    assert_eq!(states.faces.len(), 1);
    states.faces[0].state
}

#[test]
fn faces_are_found_by_a_job_of_their_own() {
    let bench = retouched();
    assert_eq!(face_state(&bench), CutoutState::Missing { outdated: false });
    assert!(matches!(bench.start(), Err(IpcError::InvalidEdit(_))));
    let id = bench.cutouts().start_faces(&[bench.clip(0)]).unwrap();
    bench.finish(id).unwrap();
    assert_eq!(face_state(&bench), CutoutState::Ready { gaps: false });

    let stored = lock(&bench.stored);
    let chunk = &stored[0].1;
    // The middle of the head goes from x 55 to x 265 of 320 in two seconds.
    let middle = |time: Time| {
        let table = chunk.decode(chunk.at(time)).unwrap();
        let values = app_core::faces::face_values(&table).unwrap();
        assert!(values[0] > 0.5, "{}", values[0]);
        let xs = values[1..app_core::faces::FACE_VALUES].iter().step_by(2);
        xs.sum::<f32>() / app_core::faces::FACE_POINTS as f32
    };
    let (early, late) = (middle(frame_time(2)), middle(frame_time(18)));
    assert!(
        (early - 0.24).abs() < 0.05 && (late - 0.76).abs() < 0.05,
        "{early} {late}"
    );
}

#[test]
fn the_face_of_a_drawing_is_found_where_it_was_drawn() {
    let media = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/engine/tests/fixtures/media");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Drawn.png");
    std::fs::copy(media.join("drawn-face.png"), &path).unwrap();
    let asset = asset(&path);
    let mut clip = cut_out(asset.id, Time::ZERO, Time::from_seconds(2));
    clip.effects[0].effect.id = "makeup".parse().unwrap();
    let mut project = Project::new("Drawn");
    project.media.push(asset);
    let main = project.main_index().unwrap();
    project.tracks[main].clips.push(clip);
    let bench = Bench::with_project(project, dir);
    let id = bench.cutouts().start_faces(&[]).unwrap();
    bench.finish(id).unwrap();
    let table = lock(&bench.stored)[0].1.decode(0).unwrap();
    let found = app_core::faces::face_values(&table).unwrap();
    let drawn = std::fs::read(media.join("drawn-face.points")).unwrap();
    let drawn = app_core::faces::face_values(&drawn).unwrap();
    assert!(found[0] > 0.9, "{}", found[0]);
    let points = 1..app_core::faces::FACE_VALUES;
    let away = points
        .clone()
        .map(|at| (found[at] - drawn[at]).abs())
        .sum::<f32>();
    let away = away / points.len() as f32;
    assert!(away < 0.02, "{away}");
}

#[test]
fn a_cancelled_face_job_leaves_no_partial_chunk() {
    let bench = retouched();
    bench.jobs.hold(HoldReason::Playback, true);
    let id = bench.cutouts().start_faces(&[]).unwrap();
    assert_eq!(face_state(&bench), CutoutState::Preparing);
    assert!(matches!(
        bench.cutouts().start_faces(&[]),
        Err(IpcError::Busy(_))
    ));
    bench.cutouts().cancel();
    assert!(matches!(bench.finish(id), Err(IpcError::Cancelled(_))));
    assert_eq!(face_state(&bench), CutoutState::Missing { outdated: false });
    assert!(lock(&bench.stored).is_empty());
}

#[test]
fn no_matte_of_a_changed_or_missing_file_is_stored() {
    type Damage = fn(&Path);
    let damages: [(Damage, MediaStatus); 2] = [
        (
            |path| std::fs::write(path, b"another film").unwrap(),
            MediaStatus::Changed,
        ),
        (
            |path| std::fs::remove_file(path).unwrap(),
            MediaStatus::Offline,
        ),
    ];
    for (damage, status) in damages {
        // The decoder has the file open, so it is swapped between two runs: the playhead is at the end,
        // which makes the job begin with chunk 3 alone.
        let bench = Bench::new();
        *lock(&bench.host.playhead) = frame_time(FRAMES);
        bench.hook(move |bench, _| {
            let film = bench.film();
            let moved = std::fs::rename(&film, film.with_extension("old"));
            if moved.is_ok() {
                std::fs::write(&film, b"").unwrap();
                damage(&film);
            }
            Ok(())
        });
        let result = bench.run();
        assert!(
            matches!(result, Err(IpcError::Unavailable(_))),
            "{result:?}"
        );
        assert_eq!(bench.order(), [3], "made from the old file");
        let recorded = lock(&bench.host.app.statuses).get(&bench.project().media[0]);
        assert_eq!(recorded, status);
        assert_eq!(bench.state(0), CutoutState::Unavailable);
        assert!(matches!(bench.start(), Err(IpcError::Unavailable(_))));
    }
}

#[test]
fn a_full_disk_or_cache_ends_the_job_and_keeps_the_rest() {
    let bench = Bench::new();
    bench.hook(|_, chunk| match chunk {
        2 => Err(StoreError::DiskFull),
        _ => Ok(()),
    });
    assert!(matches!(bench.run(), Err(IpcError::DiskFull(_))));
    assert_eq!(bench.order(), [0, 1]);

    let bench = Bench::new();
    bench.cutouts().update();
    bench.hook(|bench, chunk| {
        if chunk == 1 {
            // The files of the open project are pinned, so there is no room for another one.
            bench.files.set_limit(1);
        }
        Ok(())
    });
    assert!(matches!(bench.run(), Err(IpcError::CacheFull(_))));
    assert_eq!(bench.order(), [0]);
    assert_eq!(bench.mattes.missing(&bench.need(0)), [1, 2, 3]);
}

#[test]
fn a_chunk_that_is_evicted_during_the_job_is_made_again_but_not_for_ever() {
    let bench = Bench::new();
    let need = bench.need(0);
    let evict = move |bench: &Bench| {
        let hash = file_hash(need.key, need.step, 0);
        let _ = bench.files.remove(DerivedKind::Matte, &hash);
        bench.mattes.refresh();
    };
    bench.hook(move |bench, chunk| {
        if chunk == 2 {
            evict(bench);
        }
        Ok(())
    });
    bench.run().unwrap();
    assert_eq!(bench.order(), [0, 1, 2, 3, 0]);
    assert_eq!(bench.state(0), CutoutState::Ready { gaps: false });

    let bench = Bench::new();
    bench.hook(move |bench, _| {
        evict(bench);
        Ok(())
    });
    bench.run().unwrap();
    assert_eq!(bench.order(), [0, 1, 2, 3, 0], "and it stays");
}

#[test]
fn a_model_is_downloaded_only_with_consent() {
    let bench = Bench::new();
    bench.models.absent.store(true, Ordering::Relaxed);
    assert!(matches!(bench.start(), Err(IpcError::Unavailable(_))));
    let id = bench.cutouts().start(&[], true).unwrap();
    bench.finish(id).unwrap();
    let info = bench.cutouts().models();
    assert_eq!(info.len(), 2);
    assert_eq!(
        (info[0].model, info[0].bytes.as_str()),
        (CutoutModel::People, "25888640")
    );
    assert!(info[0].downloaded);
    let stages: Vec<_> = lock(&bench.host.app.lists)
        .iter()
        .flat_map(|list| list.jobs.iter().map(|job| (job.kind, job.stage)))
        .collect();
    assert!(
        stages.contains(&(JobKind::Cutout, JobStage::CuttingOut)),
        "{stages:?}"
    );
}

#[test]
fn missing_models_are_known_before_the_edit() {
    let bench = Bench::new();
    bench.models.absent.store(true, Ordering::Relaxed);
    let project = lock(&bench.host.app.document).root_snapshot();
    let cutouts = bench.cutouts();
    let clip = bench.clip(0);
    assert_eq!(cutouts.downloads_for(&project, &[]), [CutoutModel::People]);
    assert_eq!(
        cutouts.downloads_for(&project, &[clip]),
        [CutoutModel::People]
    );
    assert_eq!(cutouts.downloads_for(&project, &[ClipId::new()]), []);
    bench.models.absent.store(false, Ordering::Relaxed);
    assert_eq!(cutouts.downloads_for(&project, &[]), []);
    // Made already: nothing is needed for it any more.
    bench.run().unwrap();
    bench.models.absent.store(true, Ordering::Relaxed);
    assert_eq!(cutouts.downloads_for(&project, &[clip]), []);
}

#[test]
fn what_cannot_be_prepared_is_refused_at_once() {
    let bench = Bench::new();
    let unknown = bench.cutouts().start(&[ClipId::new()], false);
    assert!(matches!(unknown, Err(IpcError::InvalidEdit(_))));
    let clip = bench.clip(0);
    let instance = bench.project().clips().next().unwrap().effects[0].id;
    bench.edit(RemoveEffects::new(vec![
        app_core::command::EffectInstanceRef {
            clip,
            effect: instance,
        },
    ]));
    for clips in [&[][..], &[clip][..]] {
        let nothing = bench.cutouts().start(clips, false);
        assert!(matches!(nothing, Err(IpcError::InvalidEdit(_))));
    }
    bench.cutouts().update();
    assert_eq!(bench.cutouts().states().clips, []);
}

#[test]
fn states_follow_edits_and_the_files_of_the_project_are_pinned() {
    let bench = Bench::new();
    bench.run().unwrap();
    assert_eq!(bench.state(0), CutoutState::Ready { gaps: false });
    bench.files.evict(0).unwrap();
    bench.files.set_limit(1);
    bench.files.evict(0).unwrap();
    bench.mattes.refresh();
    assert!(bench.mattes.contains(&bench.need(0)), "pinned");

    // Both halves find the mattes of the whole.
    let clip = bench.clip(0);
    bench.edit(SplitClips::new(vec![clip], frame_time(50)));
    let ready = CutoutState::Ready { gaps: false };
    assert_eq!([bench.state(0), bench.state(1)], [ready, ready]);

    // Another subject is another set of mattes.
    let region = object(bench.project().media[0].id, 0..FRAMES);
    let subject = CutoutSubject::Object {
        region: region.id,
        marks: Vec::new(),
    };
    let mut project = (*bench.project()).clone();
    project.tracked_regions.push(region);
    *lock(&bench.host.app.document) = app_core::Document::new(project);
    bench.edit(SetCutoutSubject::new(clip, subject, None));
    assert_eq!(bench.state(0), CutoutState::Missing { outdated: true });
    assert_eq!(bench.state(1), ready);

    // One event per change, and none without.
    let events = lock(&bench.host.states).len();
    bench.cutouts().update();
    let states = lock(&bench.host.states);
    assert_eq!(states.len(), events);
    assert!(
        states
            .windows(2)
            .all(|pair| pair[0].revision < pair[1].revision)
    );
}

#[test]
fn a_replaced_project_cancels_the_job() {
    let bench = Bench::new();
    let state = AppState::for_tests(Project::new("Old"));
    let state = state.with_cutouts(Some(Arc::clone(bench.cutouts())));
    bench.jobs.hold(HoldReason::Playback, true);
    let id = bench.start().unwrap();
    state.test_replace(Project::new("New"), None, 1);
    assert!(matches!(bench.finish(id), Err(IpcError::Cancelled(_))));
    assert_eq!(bench.order(), [] as [i64; 0]);
}

#[test]
fn runs_start_near_the_playhead() {
    assert_eq!(next_run(&[], 3), None);
    assert_eq!(next_run(&[0, 1, 2, 3, 4, 5], 0), Some(0..4));
    assert_eq!(next_run(&[0, 1, 5, 6, 9], 4), Some(5..7));
    assert_eq!(next_run(&[2, 6], 4), Some(6..7), "what plays next");
    assert_eq!(next_run(&[0, 1], 9), Some(1..2));

    let mut shown = Project::new("Places");
    let main = shown.main_index().unwrap();
    let colour = |start, name: &str| {
        Clip::color(
            name,
            Time::from_seconds(start),
            Time::from_seconds(2),
            Rgba8::BLACK,
        )
    };
    shown.tracks[main].clips = vec![colour(0, "a"), colour(5, "b")];
    let ids: Vec<_> = shown.clips().map(|clip| clip.id).collect();
    let at = Time::from_seconds(3);
    assert_eq!(place(&shown, at, ids[0]).0, Time::from_seconds(1));
    assert_eq!(place(&shown, at, ids[1]).0, Time::from_seconds(2));
    assert_eq!(place(&shown, Time::from_seconds(6), ids[1]).0, Time::ZERO);
    assert_eq!(place(&shown, at, ClipId::new()).0, Time(i64::MAX));
}

/// The folder with the real models, for [`a_real_film_loses_its_background`].
const MODELS_ENV: &str = "CUTFRAME_CUTOUT_MODELS";

/// The most memory this process had in use, MiB.
#[cfg(windows)]
fn peak_memory() -> String {
    let command = format!(
        "(Get-Process -Id {}).PeakWorkingSet64 / 1MB",
        std::process::id()
    );
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &command])
        .output();
    output.map_or_else(
        |err| err.to_string(),
        |output| String::from_utf8_lossy(&output.stdout).trim().to_owned(),
    )
}

#[cfg(not(windows))]
fn peak_memory() -> String {
    "unknown".into()
}

/// Ten seconds of a real film from analysis to the exported file, with the real models:
///
/// ```text
/// CUTFRAME_CUTOUT_MODELS=models CUTFRAME_CUTOUT_VIDEO=people.webm CUTFRAME_CUTOUT_OUT=out.mp4 \
///   cargo test --release -p cutframe --lib a_real_film -- --ignored --nocapture --exact
/// ```
///
/// People stay in front of green, or with `CUTFRAME_CUTOUT_BOX=0.5,0.5,0.3,0.8` (middle and size of a box
/// that does not move) the object there. Look at the frames of the file it writes.
#[test]
#[ignore = "needs the real models and a film"]
fn a_real_film_loses_its_background() {
    use crate::export::{self, ExportEnv};
    use crate::ipc::types as view;
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let (Some(_), Some(film), Some(out)) = (
        var(MODELS_ENV),
        var("CUTFRAME_CUTOUT_VIDEO"),
        var("CUTFRAME_CUTOUT_OUT"),
    ) else {
        panic!("set the three variables");
    };
    let length = Time::from_seconds(10);
    let asset = asset(&film);
    let (width, height) = asset.info.video.as_ref().unwrap().display_size();
    let mut project = Project::new("Film");
    (project.settings.width, project.settings.height) = (width, height);
    let mut track = app_core::Track::new(app_core::TrackKind::Video, "Video 2");
    let mut clip = cut_out(asset.id, Time::ZERO, length);
    if let Ok(given) = std::env::var("CUTFRAME_CUTOUT_BOX") {
        let at: Vec<f32> = given.split(',').map(|v| v.parse().unwrap()).collect();
        let mut region = object(asset.id, 0..101);
        for sample in &mut region.track.samples {
            sample.center = Vec2 { x: at[0], y: at[1] };
            sample.size = Vec2 { x: at[2], y: at[3] };
        }
        clip.visual.as_mut().unwrap().cutout = CutoutSubject::Object {
            region: region.id,
            marks: Vec::new(),
        };
        project.tracked_regions.push(region);
    }
    track.clips.push(clip);
    project.media.push(asset);
    let green = Rgba8::rgb(0, 200, 0);
    let main = project.main_index().unwrap();
    project.tracks[main].clips = vec![Clip::color("Green", Time::ZERO, length, green)];
    project.tracks.insert(0, track);
    let bench = Bench::with_project(project, tempfile::tempdir().unwrap());

    let started = Instant::now();
    let id = bench.start().unwrap();
    bench
        .jobs
        .wait(id, Duration::from_secs(1800))
        .unwrap()
        .unwrap();
    let elapsed = started.elapsed().as_secs_f64();
    let stored = lock(&bench.stored);
    let frames: usize = stored.iter().map(|(_, chunk)| chunk.frames()).sum();
    let bytes: usize = stored.iter().map(|(_, chunk)| chunk.as_bytes().len()).sum();
    println!(
        "{width} x {height}: {frames} mattes of {:?} in {elapsed:.1} s ({:.1} per second), {} bytes each, peak {} MiB",
        stored[0].1.size(),
        frames as f64 / elapsed,
        bytes / frames,
        peak_memory()
    );
    drop(stored);

    let settings = view::ExportSettings {
        path: out.to_string_lossy().into_owned(),
        target: view::ExportTarget::Video {
            settings: view::VideoExportSettings {
                codec: view::VideoCodec::H264,
                resolution: view::ExportResolution::Project,
                frame_rate: None,
                quality: view::ExportQuality::High,
                encoder: None,
            },
            range: None,
            cover: None,
        },
    };
    let catalog = catalog();
    let cutouts = export::Cutouts {
        catalog: &catalog,
        mattes: &bench.mattes,
    };
    let plenty = |_: &Path| Some(u64::MAX / 2);
    let prepared = export::prepare(
        bench.project(),
        None,
        &settings,
        true,
        None,
        cutouts,
        &plenty,
    )
    .unwrap();
    let env = ExportEnv {
        gpu: Some(Arc::new(engine::render::GpuContext::new().unwrap())),
        probe: Arc::default(),
        slot: Arc::default(),
        transport: None,
        files: Arc::default(),
        fonts: engine::text::FontLibraryHandle::empty(),
        catalog: Arc::clone(&catalog),
        luts: Default::default(),
        mattes: bench.mattes.clone(),
    };
    let started = Instant::now();
    let id = export::start(&bench.jobs, env, prepared).unwrap();
    bench
        .jobs
        .wait(id, Duration::from_secs(1800))
        .unwrap()
        .unwrap();
    println!(
        "exported in {:.1} s, peak {} MiB",
        started.elapsed().as_secs_f64(),
        peak_memory()
    );
}
