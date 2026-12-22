//! What an open compound clip means to the shell (design `compound-group-speed-curves.md` §4.8):
//! saving, autosaving, exporting and measuring always take the whole project, the UI and the
//! preview get the open timeline, and the playhead follows.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use app_core::command::{RenameClip, RenameProject, SetClipReverse, SetClipSpeed, SetSpeedCurve};
use app_core::serialization::CURRENT_SCHEMA_VERSION;
use app_core::{
    Clip, ClipId, ClipSource, FrameRate, Project, Rgba8, Speed, SpeedCurveChoice, SpeedCurvePreset,
    Time, Timeline, Track, TrackKind,
};
use engine::preview::{PreviewHandle, WakeProbe};
use engine::transport::SeekMode;

use crate::export::{check_session, start_session};
use crate::ipc::types::{
    AudioExportFormat, ExportCover, ExportQuality, ExportRange, ExportResolution, ExportSettings,
    ExportTarget, JobId, PlaybackTarget, StillFormat, TransportStateView, VideoCodec,
    VideoExportSettings,
};
use crate::ipc::{IpcError, commands};
use crate::jobs::{JobManager, JobSnapshot};
use crate::preview::Preview;
use crate::recovery::RecoveryStore;
use crate::state::AppState;

const RATE: FrameRate = FrameRate::FPS_30;

fn frame(n: i64) -> Time {
    Time::from_frames(n, RATE)
}

fn color(name: &str, start: i64, duration: i64) -> Clip {
    Clip::color(name, frame(start), frame(duration), Rgba8::BLACK)
}

fn timeline(clips: Vec<Clip>) -> Timeline {
    let mut track = Track::new(TrackKind::Video, "Video 1");
    track.clips = clips;
    Timeline {
        main_track: track.id,
        magnetic: false,
        tracks: vec![track],
        markers: Vec::new(),
    }
}

/// Main timeline (150 frames): a card, then the compound `outer` at 60 (90 frames): a card, then
/// the compound `inner` at 30 (60 frames).
struct Fixture {
    state: AppState,
    probe: WakeProbe,
    outer: ClipId,
    inner: ClipId,
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let inner = Clip::compound("Inner", frame(30), timeline(vec![color("deep", 0, 60)]));
        let inner_id = inner.id;
        let content = timeline(vec![color("card", 0, 30), inner]);
        let outer = Clip::compound("Outer", frame(60), content);
        let outer_id = outer.id;
        let mut project = Project::new("Whole");
        project.settings.frame_rate = RATE;
        project.settings.width = 160;
        project.settings.height = 90;
        project.tracks[0].clips = vec![color("intro", 0, 60), outer];
        project.validate().expect("a valid project");

        let dir = tempfile::tempdir().unwrap();
        let state = AppState::new(
            project,
            RecoveryStore::new(dir.path().join("recovery"), uuid::Uuid::now_v7()),
            JobManager::for_tests(),
            Arc::new(crate::previews::Previews::new(None)),
        );
        let (engine, probe) = PreviewHandle::detached(state.shared_snapshot());
        Self {
            state: state.with_preview(Some(Preview::detached(engine))),
            probe,
            outer: outer_id,
            inner: inner_id,
            dir,
        }
    }

    /// Every way to be inside: the compound, and the one nested in it.
    fn paths(&self) -> [Vec<ClipId>; 2] {
        [vec![self.outer], vec![self.outer, self.inner]]
    }

    fn open(&self, path: &[ClipId]) {
        self.state.test_open(path.to_vec()).expect("open");
    }

    fn seek(&self, n: i64) {
        self.state.seek(frame(n), SeekMode::Exact).unwrap();
    }

    fn playhead(&self) -> i64 {
        self.state.playback_tick().time.to_frames(RATE)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn settings(&self, name: &str, target: ExportTarget) -> ExportSettings {
        ExportSettings {
            path: self.file(name).to_string_lossy().into_owned(),
            target,
        }
    }
}

fn wait(state: &AppState, job: JobId) {
    for _ in 0..600 {
        if let Some(JobSnapshot::Finished { result }) = state.jobs.status(job) {
            return result.expect("the job succeeds");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the job did not finish");
}

fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tauri::async_runtime::block_on(future)
}

/// Changes something in the open timeline, so there is something to save.
fn edit_inside(state: &AppState, name: &str) {
    let clip = state.snapshot().tracks[0].clips[0].id;
    state.test_edit(|doc| doc.execute(Box::new(RenameClip::new(clip, name))).map(Some));
}

#[test]
fn the_ui_gets_the_open_timeline_and_the_way_back() {
    let f = Fixture::new();
    let main = f.state.project_state();
    assert_eq!(main.project.open_compounds, []);
    let [outer, inner] = f.paths();

    let inside = f.state.test_open(inner.clone()).unwrap().expect("opened");
    assert!(inside.revision > main.revision, "the UI takes it");
    assert!(!inside.dirty && !inside.history.can_undo, "not an edit");
    assert_eq!(inside.project.duration, frame(60));
    assert_eq!(inside.project.tracks[0].clips[0].name, "deep");
    let crumbs: Vec<_> = inside.project.open_compounds.iter().collect();
    assert_eq!([crumbs[0].clip, crumbs[1].clip], inner[..]);
    assert_eq!([&*crumbs[0].name, &*crumbs[1].name], ["Outer", "Inner"]);
    assert_eq!(f.state.snapshot().duration(), frame(60), "the engine too");
    assert_eq!(f.state.open_timeline().path, inner);

    // The same again is nothing new; one level up; back.
    assert!(f.state.test_open(inner).unwrap().is_none());
    let up = f.state.test_open(outer).unwrap().unwrap();
    assert_eq!(up.project.duration, frame(90));
    let back = f.state.test_open(Vec::new()).unwrap().unwrap();
    assert_eq!(back.project.duration, frame(150));
    assert!(back.revision > up.revision);
}

#[test]
fn a_wrong_path_or_an_open_gesture_is_an_invalid_edit_and_moves_nothing() {
    let f = Fixture::new();
    f.seek(70);
    let before = f.state.project_state().revision;
    let card = f.state.snapshot().tracks[0].clips[0].id;
    for path in [vec![card], vec![ClipId::new()], vec![f.inner]] {
        let result = f.state.test_open(path);
        assert!(
            matches!(result, Err(IpcError::InvalidEdit(_))),
            "{result:?}"
        );
    }
    f.state.test_edit(|doc| {
        doc.gesture_update(Box::new(RenameProject::new("Live")))
            .map(Some)
    });
    let result = f.state.test_open(vec![f.outer]);
    assert!(
        matches!(result, Err(IpcError::InvalidEdit(_))),
        "{result:?}"
    );
    assert_eq!(f.playhead(), 70);
    assert_eq!(f.state.project_state().revision, before + 1, "the gesture");
}

#[test]
fn media_used_only_outside_the_open_compound_still_counts_as_used() {
    let f = Fixture::new();
    let video = app_core::media::samples::video(1);
    let id = video.id;
    let mut project = (*f.state.root_snapshot()).clone();
    project.media.push(video);
    project.tracks[0].clips[0].source = ClipSource::media_at(id, Time::ZERO);
    project.validate().unwrap();
    f.state.test_replace(project, None, CURRENT_SCHEMA_VERSION);
    for path in f.paths() {
        f.open(&path);
        assert_eq!(f.state.project_state().project.media[0].used_by, 1);
    }
}

#[test]
fn save_and_autosave_write_the_whole_project() {
    for depth in 0..2 {
        let f = Fixture::new();
        let path = f.paths()[depth].clone();
        f.open(&path);
        edit_inside(&f.state, "edited inside");
        // A drag is running too: its base is what counts.
        let clip = f.state.snapshot().tracks[0].clips[0].id;
        f.state.test_edit(|doc| {
            doc.gesture_update(Box::new(RenameClip::new(clip, "live")))
                .map(Some)
        });
        assert!(f.state.is_dirty(), "closing asks to save");

        let check = |saved: &Project, what: &str| {
            assert_eq!(saved.duration(), frame(150), "{what}: all of it");
            let inside = saved.opened_at(&path).expect("the compounds are there");
            assert_eq!(inside.tracks[0].clips[0].name, "edited inside", "{what}");
        };
        let snapshot = f.state.save_snapshot();
        let file = f.file("saved.cutframe");
        commands::write_file(&snapshot, &file).unwrap();
        let read = crate::project_file::read_project_file(&file).unwrap();
        check(&read.project, "save");

        // The autosave, read back as after a crash (another session finds it).
        std::fs::create_dir_all(f.file("recovery")).unwrap();
        f.state.recovery().write(&snapshot, 1).unwrap();
        let id = f.state.recovery().session_id();
        let next = RecoveryStore::new(f.dir.path().join("recovery"), uuid::Uuid::now_v7());
        check(&next.load(id).unwrap().project, "autosave");

        f.state.test_mark_saved(&snapshot, file);
        assert_eq!(f.state.open_timeline().path, path, "still inside");
    }
}

#[test]
fn a_replaced_project_starts_on_its_main_timeline_at_zero() {
    let f = Fixture::new();
    let whole = (*f.state.root_snapshot()).clone();
    for restore in [false, true] {
        f.open(&[f.outer, f.inner]);
        f.seek(20);
        // The same project again: its compounds exist, so only a reset leaves them.
        if restore {
            f.state
                .test_replace_restored(whole.clone(), None, CURRENT_SCHEMA_VERSION);
        } else {
            f.state
                .test_replace(whole.clone(), None, CURRENT_SCHEMA_VERSION);
        }
        let state = f.state.project_state();
        assert_eq!(state.project.open_compounds, []);
        assert_eq!(state.project.duration, frame(150));
        assert_eq!(*f.state.snapshot(), whole);
        assert_eq!(f.playhead(), 0);
    }
}

fn video(range: Option<ExportRange>, cover: Option<ExportCover>) -> ExportTarget {
    ExportTarget::Video {
        settings: VideoExportSettings {
            codec: VideoCodec::H264,
            resolution: ExportResolution::Project,
            frame_rate: None,
            quality: ExportQuality::Low,
            encoder: None,
        },
        range,
        cover,
    }
}

#[test]
fn the_export_check_covers_the_whole_project() {
    let f = Fixture::new();
    for path in f.paths() {
        f.open(&path);
        let settings = f.settings("a.mp4", video(None, None));
        let check = block_on(check_session(&f.state, settings)).unwrap();
        assert_eq!((check.frames, check.duration), (150, frame(150)));
        let format = StillFormat::Png;
        let time = frame(140);
        let still = f.settings("a.png", ExportTarget::Still { format, time });
        let check = block_on(check_session(&f.state, still)).unwrap();
        assert_eq!(check.still_time, Some(frame(140)), "not clamped to 60");
    }
}

#[test]
fn an_export_writes_the_whole_project() {
    let f = Fixture::new();
    for (n, path) in f.paths().into_iter().enumerate() {
        f.open(&path);
        let name = format!("{n}.wav");
        let target = ExportTarget::Audio {
            format: AudioExportFormat::Wav,
            range: None,
        };
        let job = block_on(start_session(&f.state, f.settings(&name, target), false)).unwrap();
        wait(&f.state, job);
        let info = engine::media::probe(&f.file(&name)).unwrap().info;
        assert_eq!(info.duration, Some(frame(150)));
        // The transport belongs to the open timeline and was left alone.
        assert_eq!(f.state.open_timeline().path, path);
    }
}

#[test]
fn loudness_is_measured_over_the_whole_project() {
    let f = Fixture::new();
    f.open(&[f.outer]);
    let (project, revision) = f.state.root_at_revision();
    assert_eq!(project.duration(), frame(150));
    assert_eq!(revision, f.state.project_state().revision, "not stale");
    let job = f.state.measure_loudness();
    wait(&f.state, job);
}

/// Only what a compound shows can stop an export: a missing file it hides does not.
#[test]
fn hidden_missing_media_does_not_stop_an_export() {
    let f = Fixture::new();
    let missing = app_core::media::samples::video(1);
    assert!(!Path::new(&missing.path.absolute).exists());
    let mut project = (*f.state.root_snapshot()).clone();
    // Frames 0..30 of the outer compound use the missing file.
    let ClipSource::Compound { timeline, .. } = &mut project.tracks[0].clips[1].source else {
        panic!("the compound");
    };
    timeline.tracks[0].clips[0].source = ClipSource::media_at(missing.id, Time::ZERO);
    project.media.push(missing);
    let issues = |f: &Fixture, target| {
        let settings = f.settings("a.mp4", target);
        let check = block_on(check_session(&f.state, settings)).unwrap();
        (check.issues.len(), check.can_start)
    };
    f.state
        .test_replace(project.clone(), None, CURRENT_SCHEMA_VERSION);
    assert_eq!(issues(&f, video(None, None)), (1, false));
    let range = |start, end| {
        Some(ExportRange {
            start: frame(start),
            end: frame(end),
        })
    };
    assert_eq!(issues(&f, video(range(0, 60), None)), (0, true));
    assert_eq!(issues(&f, video(range(90, 150), None)), (0, true));
    let cover = |n| Some(ExportCover::Frame { time: frame(n) });
    assert_eq!(issues(&f, video(range(0, 60), cover(70))), (1, false));
    assert_eq!(issues(&f, video(range(0, 60), cover(100))), (0, true));

    // Trimmed away: the file is not needed any more, and the export runs.
    let clip = &mut project.tracks[0].clips[1];
    clip.duration = frame(60);
    if let ClipSource::Compound { source_in, .. } = &mut clip.source {
        *source_in = frame(30);
    }
    project.validate().unwrap();
    f.state.test_replace(project, None, CURRENT_SCHEMA_VERSION);
    assert_eq!(issues(&f, video(None, None)), (0, true));
    let target = ExportTarget::Audio {
        format: AudioExportFormat::Wav,
        range: None,
    };
    let settings = f.settings("trimmed.wav", target);
    let job = block_on(start_session(&f.state, settings, false)).unwrap();
    wait(&f.state, job);
}

#[test]
fn the_playhead_shows_the_same_moment_inside_and_back() {
    type Change = Box<dyn Fn(&Fixture)>;
    let edit = |f: &Fixture, command: Box<dyn app_core::command::Command>| {
        f.state.test_edit(|doc| doc.execute(command).map(Some));
    };
    let speed = |percent| Speed::new(percent).unwrap();
    let hero = SpeedCurveChoice::Preset {
        preset: SpeedCurvePreset::Hero,
    };
    let cases: Vec<(&str, Change, i64, Option<i64>)> = vec![
        ("plain", Box::new(|_| {}), 75, Some(15)),
        (
            "twice as fast",
            Box::new(move |f| {
                edit(f, Box::new(SetClipSpeed::new(vec![f.outer], speed(200))));
            }),
            75,
            Some(30),
        ),
        (
            "backwards",
            Box::new(move |f| {
                edit(f, Box::new(SetClipReverse::new(vec![f.outer], true)));
            }),
            75,
            Some(74),
        ),
        (
            "curved",
            Box::new(move |f| {
                let curve = SetSpeedCurve::new(vec![f.outer], &hero).unwrap();
                edit(f, Box::new(curve));
            }),
            75,
            None,
        ),
        (
            "trimmed",
            Box::new(|f| {
                let mut project = (*f.state.root_snapshot()).clone();
                let clip = &mut project.tracks[0].clips[1];
                clip.duration = frame(40);
                if let ClipSource::Compound { source_in, .. } = &mut clip.source {
                    *source_in = frame(20);
                }
                f.state.test_replace(project, None, CURRENT_SCHEMA_VERSION);
            }),
            75,
            Some(35),
        ),
    ];
    for (what, change, at, inside) in cases {
        let f = Fixture::new();
        change(&f);
        f.seek(at);
        f.state.toggle_playback().unwrap();
        while f.probe.next(Duration::from_millis(20)).is_some() {}
        f.open(&[f.outer]);
        let tick = f.state.playback_tick();
        assert_eq!(tick.state, TransportStateView::Paused, "{what}");
        let shown = f.state.root_snapshot();
        let clip = shown.clip(f.outer).unwrap().1;
        let expected = clip.nested_frame_time(frame(at), RATE.frame_duration());
        assert_eq!(Some(tick.time), expected, "{what}: the moment on screen");
        if let Some(inside) = inside {
            assert_eq!(f.playhead(), inside, "{what}");
        }
        f.open(&[]);
        assert_eq!(f.playhead(), at, "{what}: back");

        // From outside the clip: the start of its content.
        f.seek(10);
        f.open(&[f.outer]);
        assert_eq!(f.playhead(), 0, "{what}: outside");
    }
}

#[test]
fn opening_ends_a_source_preview_and_goes_by_the_timelines_playhead() {
    let f = Fixture::new();
    let video = app_core::media::samples::video(1);
    let media = video.id;
    let mut project = (*f.state.root_snapshot()).clone();
    project.media.push(video);
    f.state.test_replace(project, None, CURRENT_SCHEMA_VERSION);
    f.seek(75);
    f.state
        .set_playback_target(PlaybackTarget::Media { media })
        .unwrap();
    f.open(&[f.outer]);
    let tick = f.state.playback_tick();
    assert_eq!(tick.target, PlaybackTarget::Timeline);
    assert_eq!(f.playhead(), 15);
}

#[test]
fn undo_that_leaves_or_enters_a_compound_keeps_the_playhead_in_range() {
    let f = Fixture::new();
    f.open(&[f.outer, f.inner]);
    edit_inside(&f.state, "edited");
    f.open(&[]);
    f.seek(140);
    // The undone entry was made inside, so undo opens that compound (60 frames long).
    f.state.test_edit(|doc| Ok(doc.undo().then_some(())));
    let state = f.state.project_state();
    assert_eq!(state.project.open_compounds.len(), 2);
    let tick = f.state.playback_tick();
    assert_eq!(tick.time, frame(60), "clamped to the open timeline");
    assert_eq!(tick.state, TransportStateView::Paused);
}
