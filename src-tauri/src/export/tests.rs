use std::sync::OnceLock;
use std::time::Duration;

use app_core::media::{MediaPath, samples};
use app_core::{Clip, ClipFields, ClipId, ClipSource, FLICKS_PER_SECOND, FrameRate, Rgba8, Time};
use engine::export::encoders::{EncoderError, EncoderFilter, EncoderKind, OptionSet};

use super::{check as check_with, prepare as prepare_with, *};
use crate::ipc::events::JobFinished;
use crate::ipc::types::{
    AudioExportFormat, EncoderKind as EncoderView, ExportQuality, ExportResolution, StillFormat,
    VideoCodec,
};
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

fn warp() -> Arc<GpuContext> {
    static GPU: OnceLock<Arc<GpuContext>> = OnceLock::new();
    Arc::clone(GPU.get_or_init(|| {
        Arc::new(GpuContext::for_tests().expect("the test GPU (WARP on Windows, Metal on macOS)"))
    }))
}

fn seconds(s: i64) -> Time {
    Time(s * FLICKS_PER_SECOND)
}

/// 160 x 90, 30 fps, `length` seconds of colour clips.
fn project(length: i64) -> Project {
    let mut project = Project::new("Export");
    project.settings.width = 160;
    project.settings.height = 90;
    project.settings.frame_rate = FrameRate::FPS_30;
    project.tracks[0].clips = vec![Clip::color(
        "Colour",
        Time::ZERO,
        seconds(length),
        Rgba8::rgb(0x40, 0x80, 0xc0),
    )];
    project
}

fn settings(path: &Path) -> ExportSettings {
    ExportSettings {
        path: path.to_string_lossy().into_owned(),
        target: ExportTarget::Video {
            settings: crate::ipc::types::VideoExportSettings {
                codec: VideoCodec::H264,
                resolution: ExportResolution::Project,
                frame_rate: None,
                quality: ExportQuality::Low,
                encoder: None,
            },
            range: None,
            cover: None,
        },
    }
}

/// [`check_with`] for projects without cutouts.
fn check(
    project: &Project,
    settings: &ExportSettings,
    report: Option<&ProbeReport>,
    free_space: &FreeSpace,
) -> Result<Checked, IpcError> {
    let (catalog, mattes) = Default::default();
    let cutouts = Cutouts {
        catalog: &catalog,
        mattes: &mattes,
    };
    check_with(project, settings, report, cutouts, free_space)
}

/// [`prepare_with`] for projects without cutouts.
fn prepare(
    project: Arc<Project>,
    project_file: Option<PathBuf>,
    settings: &ExportSettings,
    overwrite: bool,
    report: Option<&ProbeReport>,
    free_space: &FreeSpace,
) -> Result<Prepared, IpcError> {
    let (catalog, mattes) = Default::default();
    let cutouts = Cutouts {
        catalog: &catalog,
        mattes: &mattes,
    };
    let file = project_file;
    prepare_with(
        project, file, settings, overwrite, report, cutouts, free_space,
    )
}

fn plenty(_: &Path) -> Option<u64> {
    Some(u64::MAX / 2)
}

fn report(available: &[EncoderKind]) -> ProbeReport {
    ProbeReport::run_with(&EncoderFilter::default(), |kind, _| {
        if available.contains(&kind) {
            Ok(OptionSet::Full)
        } else {
            Err(EncoderError::NotInBuild("fake"))
        }
    })
}

#[test]
fn a_clean_check_has_the_plan_the_first_encoder_and_no_issues() {
    let dir = tempfile::tempdir().unwrap();
    // The second of the platform's chain (Quick Sync on Windows, software VideoToolbox on macOS).
    let second = engine::export::encoders::candidates(engine::export::plan::VideoCodec::H264)[1];
    let report = report(&[second, EncoderKind::OpenH264]);
    let checked = check(
        &project(2),
        &settings(&dir.path().join("Vlog")),
        Some(&report),
        &plenty,
    )
    .unwrap();
    let check = checked.check;
    assert_eq!((check.width, check.height, check.frames), (160, 90, 60));
    assert_eq!(check.duration, seconds(2));
    assert_eq!(check.audio_kbps, 384);
    assert_eq!(check.encoder, Some(EncoderView::from(second)));
    assert!(check.issues.is_empty(), "{:?}", check.issues);
    assert!(check.can_start);
    assert!(check.free_bytes.is_some());
    assert!(check.estimated_bytes.parse::<u64>().unwrap() > 0);
    assert_eq!(
        checked.path.unwrap(),
        dir.path().join("Vlog.mp4"),
        ".mp4 appended"
    );

    // Before the probe finished: no encoder and no codecUnavailable.
    let pending = check_of(&project(2), &dir.path().join("a.mp4"), None, &plenty);
    assert_eq!((pending.encoder, pending.can_start), (None, true));
}

fn check_of(
    project: &Project,
    path: &Path,
    report: Option<&ProbeReport>,
    free: &FreeSpace,
) -> ExportCheck {
    check(project, &settings(path), report, free).unwrap().check
}

#[test]
fn the_check_lists_every_issue() {
    let dir = tempfile::tempdir().unwrap();
    let report = report(&[EncoderKind::OpenH264]);
    let ok = Some(&report);

    // Empty timeline, invalid path, missing folder.
    let empty = check_of(
        &Project::new("Empty"),
        &dir.path().join("a.mp4"),
        ok,
        &plenty,
    );
    assert_eq!(empty.issues, [ExportIssue::EmptyTimeline]);
    assert!(!empty.can_start);
    assert_eq!(empty.frames, 0);
    for bad in ["relative.mp4", "C:\\Videos\\clip.exe"] {
        let checked = check(&project(1), &settings(Path::new(bad)), ok, &plenty).unwrap();
        assert_eq!(checked.check.issues, [ExportIssue::InvalidPath], "{bad}");
    }
    let missing = check_of(
        &project(1),
        &dir.path().join("no").join("a.mp4"),
        ok,
        &plenty,
    );
    assert_eq!(missing.issues, [ExportIssue::FolderMissing]);

    // Offline media and the output is a source file.
    let mut with_media = project(1);
    let offline = samples::video(1);
    let mut source = samples::video(2);
    let source_path = dir.path().join("source.mp4");
    std::fs::write(&source_path, b"video").unwrap();
    source.path = MediaPath::absolute(source_path.to_string_lossy());
    for asset in [&offline, &source] {
        with_media.tracks[0].clips.push(Clip::from(ClipFields {
            source: ClipSource::media_at(asset.id, Time::ZERO),
            ..Clip::color("Media", seconds(1), seconds(1), Rgba8::BLACK).into()
        }));
    }
    with_media.media = vec![offline.clone(), source.clone()];
    let found = check_of(&with_media, &dir.path().join("SOURCE.MP4"), ok, &plenty);
    assert_eq!(
        found.issues,
        [
            ExportIssue::OutputIsSource { media: source.id },
            ExportIssue::FileExists,
            ExportIssue::MediaOffline { media: offline.id },
        ]
    );
    assert!(!found.can_start);

    // An existing file is not blocking; one held open is.
    let target = dir.path().join("exists.mp4");
    std::fs::write(&target, b"old").unwrap();
    let exists = check_of(&project(1), &target, ok, &plenty);
    assert_eq!(exists.issues, [ExportIssue::FileExists]);
    assert!(exists.can_start);
    // Only Windows has share modes; macOS files open elsewhere can still be replaced.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let _held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&target)
            .unwrap();
        let locked = check_of(&project(1), &target, ok, &plenty);
        assert_eq!(locked.issues, [ExportIssue::FileLocked]);
    }

    // No encoder for the codec, or the chosen one is not available.
    let none = report_none();
    let unavailable = check_of(&project(1), &dir.path().join("b.mp4"), Some(&none), &plenty);
    assert_eq!(unavailable.issues, [ExportIssue::CodecUnavailable]);
    let mut nvenc = settings(&dir.path().join("c.mp4"));
    let ExportTarget::Video {
        settings: video, ..
    } = &mut nvenc.target
    else {
        unreachable!()
    };
    video.encoder = Some(EncoderView::Nvenc);
    let checked = check(&project(1), &nvenc, ok, &plenty).unwrap().check;
    assert_eq!(checked.issues, [ExportIssue::CodecUnavailable]);

    // Less than 1.2 x the estimate free: a warning only.
    let tight = |_: &Path| Some(1000);
    let low = check_of(&project(1), &dir.path().join("d.mp4"), ok, &tight);
    assert_eq!(low.issues, [ExportIssue::LowDiskSpace]);
    assert!(low.can_start);
    assert_eq!(low.free_bytes.as_deref(), Some("1000"));
}

fn report_none() -> ProbeReport {
    report(&[])
}

#[test]
fn bad_settings_are_invalid_edits() {
    let dir = tempfile::tempdir().unwrap();
    let mut odd_rate = settings(&dir.path().join("a.mp4"));
    let ExportTarget::Video {
        settings: video, ..
    } = &mut odd_rate.target
    else {
        unreachable!()
    };
    video.frame_rate = Some(FrameRate::new(48, 1).unwrap());
    assert!(matches!(
        check(&project(1), &odd_rate, None, &plenty),
        Err(IpcError::InvalidEdit(_))
    ));
    let mut bitrate = settings(&dir.path().join("a.mp4"));
    let ExportTarget::Video {
        settings: video, ..
    } = &mut bitrate.target
    else {
        unreachable!()
    };
    video.quality = ExportQuality::Custom { kbps: 100 };
    assert!(matches!(
        prepare(Arc::new(project(1)), None, &bitrate, false, None, &plenty),
        Err(IpcError::InvalidEdit(_))
    ));
}

#[test]
fn prepare_refuses_blocking_issues_and_existing_files_without_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let empty = prepare(
        Arc::new(Project::new("Empty")),
        None,
        &settings(&dir.path().join("a.mp4")),
        true,
        None,
        &plenty,
    );
    assert!(matches!(empty, Err(IpcError::InvalidEdit(_))), "{empty:?}");
    let target = dir.path().join("exists.mp4");
    std::fs::write(&target, b"old").unwrap();
    let refused = prepare(
        Arc::new(project(1)),
        None,
        &settings(&target),
        false,
        None,
        &plenty,
    );
    assert!(
        matches!(refused, Err(IpcError::FileExists(_))),
        "{refused:?}"
    );
    assert!(
        prepare(
            Arc::new(project(1)),
            None,
            &settings(&target),
            true,
            None,
            &plenty
        )
        .is_ok()
    );
}

/// The probe of the tests: OpenH264 only, after 100 ms.
fn env(jobs: &JobManager) -> ExportEnv {
    let probe = Arc::new(EncoderProbe::with_runner(probe::tests::fake_runner));
    probe.report_or_start(jobs);
    ExportEnv {
        gpu: Some(warp()),
        probe,
        slot: Arc::default(),
        transport: None,
        files: Arc::default(),
        fonts: Default::default(),
        catalog: Arc::default(),
        luts: Default::default(),
        mattes: Default::default(),
    }
}

#[test]
fn an_export_reports_its_stages_then_the_report_then_finishes_and_a_second_one_is_busy() {
    let dir = tempfile::tempdir().unwrap();
    let (host, rx) = FakeHost::new();
    let jobs = JobManager::with_workers(host.clone(), 1);
    let env = env(&jobs);
    let target = dir.path().join("out.mp4");
    let prepared = prepare(
        Arc::new(project(2)),
        None,
        &settings(&target),
        false,
        None,
        &plenty,
    )
    .unwrap();
    let id = start(&jobs, env.clone(), prepared.clone()).unwrap();
    assert_eq!(env.slot.running(), Some(id));
    assert!(matches!(
        start(&jobs, env.clone(), prepared),
        Err(IpcError::Busy(_))
    ));
    // The probe's job finishes first, then the export's.
    let mut finished = wait_finished(&rx);
    if finished != id {
        finished = wait_finished(&rx);
    }
    assert_eq!(finished, id);
    assert_eq!(env.slot.running(), None, "the slot is free again");

    let events: Vec<Recorded> = host
        .events()
        .into_iter()
        .filter(|e| match e {
            Recorded::Progress(p) => p.job_id == id,
            Recorded::Finished(f) => f.job_id == id,
            Recorded::Export(_) => true,
            _ => false,
        })
        .collect();
    let mut stages: Vec<JobStage> = events
        .iter()
        .filter_map(|e| match e {
            Recorded::Progress(p) => Some(p.stage),
            _ => None,
        })
        .collect();
    stages.dedup();
    let order: Vec<JobStage> = [
        JobStage::ExportPreparing,
        JobStage::ExportEncoding,
        JobStage::ExportFinalizing,
    ]
    .into_iter()
    .filter(|s| stages.contains(s))
    .collect();
    assert_eq!(stages, order, "stages in order: {stages:?}");
    assert!(events.iter().all(|e| match e {
        Recorded::Progress(p) => (p.stage == JobStage::ExportEncoding) == p.progress.is_some(),
        _ => true,
    }));
    let n = events.len();
    match (&events[n - 2], &events[n - 1]) {
        (
            Recorded::Export(ExportReport {
                job_id,
                outcome:
                    ExportOutcome::Done {
                        encoder,
                        bytes,
                        path,
                        ..
                    },
            }),
            Recorded::Finished(JobFinished { result: Ok(()), .. }),
        ) => {
            assert_eq!(*job_id, id);
            assert_eq!(*encoder, Some(EncoderView::OpenH264));
            assert!(bytes.parse::<u64>().unwrap() > 0);
            assert_eq!(Path::new(path), target);
        }
        other => panic!("report then finished, got {other:?}"),
    }
    assert!(target.is_file());
}

#[test]
fn a_failed_export_reports_the_error_and_finishes_with_io_or_internal() {
    let dir = tempfile::tempdir().unwrap();
    let (host, rx) = FakeHost::new();
    let jobs = JobManager::with_workers(host.clone(), 1);
    let env = env(&jobs);
    // The media goes offline after the check.
    let copy = dir.path().join("clip.mp4");
    std::fs::write(&copy, b"video").unwrap();
    let mut asset = samples::video(3);
    asset.path = MediaPath::absolute(copy.to_string_lossy());
    let mut project = project(1);
    project.tracks[0].clips.push(Clip::from(ClipFields {
        source: ClipSource::media_at(asset.id, Time::ZERO),
        ..Clip::color("Media", seconds(1), seconds(1), Rgba8::BLACK).into()
    }));
    project.media = vec![asset.clone()];
    let prepared = prepare(
        Arc::new(project),
        None,
        &settings(&dir.path().join("out.mp4")),
        false,
        None,
        &plenty,
    )
    .unwrap();
    std::fs::remove_file(&copy).unwrap();
    let id = start(&jobs, env, prepared).unwrap();
    while wait_finished(&rx) != id {}
    let events = host.events();
    let report = events.iter().find_map(|e| match e {
        Recorded::Export(r) => Some(r.clone()),
        _ => None,
    });
    match report.map(|r| r.outcome) {
        Some(ExportOutcome::Failed { error, media, .. }) => {
            assert_eq!(error, crate::ipc::types::ExportErrorKind::MediaOffline);
            assert_eq!(media, Some(asset.id));
        }
        other => panic!("{other:?}"),
    }
    assert!(events.iter().any(|e| matches!(e,
        Recorded::Finished(JobFinished { job_id, result: Err(IpcError::Internal(_)) }) if *job_id == id)));
    assert_eq!(
        host.statuses.lock().unwrap().get(&asset),
        MediaStatus::Offline,
        "the media panel shows it offline"
    );
}

/// The clip of 1..2 s cuts out the people of a video that is there; one on a hidden track too.
fn with_cutouts(dir: &Path) -> (Project, [ClipId; 2]) {
    let file = dir.join("film.mp4");
    std::fs::write(&file, b"video").unwrap();
    let mut asset = samples::video(3);
    asset.path = MediaPath::absolute(file.to_string_lossy());
    let effect = app_core::effects::EffectRef {
        id: app_core::effects::CUTOUT.parse().unwrap(),
        version: 1,
    };
    let clip = || {
        Clip::from(ClipFields {
            source: ClipSource::media_at(asset.id, Time::ZERO),
            effects: vec![app_core::effects::EffectInstance::new(
                app_core::effects::EffectInstanceId::new(),
                effect.clone(),
                &Default::default(),
            )],
            ..Clip::color("Film", seconds(1), seconds(1), Rgba8::BLACK).into()
        })
    };
    let (seen, hidden) = (clip(), clip());
    let ids = [seen.id, hidden.id];
    let mut project = project(1);
    project.tracks[0].clips.push(seen);
    let mut track = app_core::Track::new(app_core::TrackKind::Video, "Hidden");
    track.hidden = true;
    track.clips.push(hidden);
    project.tracks.insert(0, track);
    project.media = vec![asset];
    project.validate().unwrap();
    (project, ids)
}

#[test]
fn an_export_that_shows_an_unprepared_cutout_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (project, [seen, hidden]) = with_cutouts(dir.path());
    let catalog = crate::effects::load(Some(&crate::effects::repository_dir()));
    let mattes = MatteStore::default();
    let cutouts = Cutouts {
        catalog: &catalog,
        mattes: &mattes,
    };
    let issues = |project: &Project, settings: &ExportSettings| {
        let checked = check_with(project, settings, None, cutouts, &plenty).unwrap();
        (checked.check.issues, checked.check.can_start)
    };
    let mp4 = settings(&dir.path().join("out.mp4"));
    let part = |start, end, at: Option<i64>| {
        let mut settings = mp4.clone();
        if let ExportTarget::Video { range, cover, .. } = &mut settings.target {
            *range = Some(crate::ipc::types::ExportRange {
                start: seconds(start),
                end: seconds(end),
            });
            *cover = at
                .map(seconds)
                .map(|time| crate::ipc::types::ExportCover::Frame { time });
        }
        settings
    };
    let png = |at| still_settings(&dir.path().join("out.png"), StillFormat::Png, seconds(at));
    let refused = (vec![ExportIssue::CutoutNotReady { clip: seen }], false);
    let fine = (vec![], true);
    assert_eq!(issues(&project, &mp4), refused, "not the hidden one");
    assert_eq!(issues(&project, &part(1, 2, None)), refused);
    assert_eq!(issues(&project, &part(0, 1, None)), fine);
    assert_eq!(issues(&project, &part(0, 1, Some(1))), refused, "the cover");
    assert_eq!(issues(&project, &png(1)), refused);
    assert_eq!(issues(&project, &png(0)), fine);
    let wav = ExportSettings {
        path: dir.path().join("out.wav").to_string_lossy().into_owned(),
        target: ExportTarget::Audio {
            format: AudioExportFormat::Wav,
            range: None,
        },
    };
    assert_eq!(issues(&project, &wav), fine, "sound needs no picture");
    let start = prepare_with(
        Arc::new(project.clone()),
        None,
        &mp4,
        true,
        None,
        cutouts,
        &plenty,
    );
    assert!(matches!(start, Err(IpcError::InvalidEdit(_))));

    let mut shown = project.clone();
    shown.tracks[0].hidden = false;
    let both = [hidden, seen].map(|clip| ExportIssue::CutoutNotReady { clip });
    assert_eq!(issues(&shown, &mp4), (both.to_vec(), false));

    let mut retouched = project.clone();
    for clip in retouched.tracks.iter_mut().flat_map(|t| &mut t.clips) {
        for instance in &mut clip.effects {
            instance.effect.id = "makeup".parse().unwrap();
        }
    }
    let no_faces = (vec![ExportIssue::FacesNotReady { clip: seen }], false);
    assert_eq!(issues(&retouched, &mp4), no_faces);

    let store = |clip: ClipId| {
        let need = needed(&project, project.clip(clip).unwrap().1, &catalog).unwrap();
        for chunk in need.chunks.clone() {
            let mut data = engine::media::mattes::ChunkBuilder::new(chunk, (16, 16)).unwrap();
            let start = engine::media::mattes::chunk_start(chunk);
            data.push(start, false, &[9; 256]).unwrap();
            mattes.insert(need.key, need.step, Arc::new(data.finish().unwrap()));
        }
    };
    store(seen);
    assert_eq!(issues(&project, &mp4), fine);
}

#[test]
fn a_matte_that_is_gone_during_the_export_has_an_error_of_its_own() {
    let kind = engine::export::run::ExportErrorKind::CutoutMissing;
    let view = crate::ipc::types::ExportErrorKind::from(kind);
    assert_eq!(view, crate::ipc::types::ExportErrorKind::CutoutMissing);
}

#[test]
fn a_cancelled_export_has_no_report_and_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let (host, rx) = FakeHost::new();
    let jobs = JobManager::with_workers(host.clone(), 1);
    let env = env(&jobs);
    // Long enough that it cannot finish before the cancel, even on a fast machine.
    let prepared = prepare(
        Arc::new(project(600)),
        None,
        &settings(&dir.path().join("long.mp4")),
        false,
        None,
        &plenty,
    )
    .unwrap();
    let id = start(&jobs, env.clone(), prepared).unwrap();
    // Cancel once encoding has really started (a fixed sleep raced the export under load).
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !host.events().iter().any(|e| {
        matches!(e, Recorded::Progress(p) if p.job_id == id && p.stage == JobStage::ExportEncoding)
    }) {
        assert!(
            std::time::Instant::now() < deadline,
            "encoding started in time"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    env.slot.cancel(&jobs);
    while wait_finished(&rx) != id {}
    let events = host.events();
    let reports: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, Recorded::Export(_)))
        .collect();
    assert!(reports.is_empty(), "no report for a cancel: {reports:?}");
    assert!(events.contains(&Recorded::Finished(JobFinished {
        job_id: id,
        result: Err(IpcError::Cancelled("export cancelled".into())),
    })));
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        0,
        "no partial file"
    );
}

fn audio_settings(path: &Path, format: AudioExportFormat) -> ExportSettings {
    ExportSettings {
        path: path.to_string_lossy().into_owned(),
        target: ExportTarget::Audio {
            format,
            range: None,
        },
    }
}

fn still_settings(path: &Path, format: StillFormat, time: Time) -> ExportSettings {
    ExportSettings {
        path: path.to_string_lossy().into_owned(),
        target: ExportTarget::Still { format, time },
    }
}

#[test]
fn audio_checks_have_the_audio_summary_and_their_own_extensions() {
    let dir = tempfile::tempdir().unwrap();
    for (format, ext, kbps, bytes) in [
        (AudioExportFormat::Wav, "wav", 1536, "384044"),
        (AudioExportFormat::Mp3, "mp3", 320, "81600"),
        (AudioExportFormat::Aac, "m4a", 256, "65280"),
    ] {
        let checked = check(
            &project(2),
            &audio_settings(&dir.path().join("Mix"), format),
            None,
            &plenty,
        )
        .unwrap();
        let check = checked.check;
        assert!(check.issues.is_empty(), "{format:?}: {:?}", check.issues);
        assert!(check.can_start);
        assert_eq!(
            checked.path.unwrap(),
            dir.path().join(format!("Mix.{ext}")),
            "the extension is appended"
        );
        assert_eq!((check.width, check.height, check.frames), (0, 0, 0));
        assert_eq!((check.video_kbps, check.audio_kbps), (0, kbps));
        assert_eq!((check.sample_rate, check.duration), (48_000, seconds(2)));
        assert_eq!(check.estimated_bytes, bytes, "{format:?}");
        assert_eq!((check.encoder, check.still_time), (None, None));

        // Another target's extension is an invalid path.
        let mp4 = check_issues(
            &project(2),
            &audio_settings(&dir.path().join("Mix.mp4"), format),
        );
        assert_eq!(mp4, [ExportIssue::InvalidPath], "{format:?}");
    }
    assert_eq!(
        check_issues(
            &Project::new("Empty"),
            &audio_settings(&dir.path().join("a.wav"), AudioExportFormat::Wav)
        ),
        [ExportIssue::EmptyTimeline]
    );
    // `.mp3` for the WAV format is refused too.
    assert_eq!(
        check_issues(
            &project(1),
            &audio_settings(&dir.path().join("a.mp3"), AudioExportFormat::Wav)
        ),
        [ExportIssue::InvalidPath]
    );
}

fn check_issues(project: &Project, settings: &ExportSettings) -> Vec<ExportIssue> {
    check(project, settings, None, &plenty)
        .unwrap()
        .check
        .issues
}

#[test]
fn still_checks_have_the_canvas_size_the_frame_time_and_the_offline_media_at_that_time() {
    let dir = tempfile::tempdir().unwrap();
    // 1 s colour clip, then a missing media file from 1 s to 2 s.
    let mut with_media = project(1);
    let offline = samples::video(4);
    with_media.tracks[0].clips.push(Clip::from(ClipFields {
        source: ClipSource::media_at(offline.id, Time::ZERO),
        ..Clip::color("Media", seconds(1), seconds(1), Rgba8::BLACK).into()
    }));
    with_media.media = vec![offline.clone()];
    let frame = FrameRate::FPS_30.frame_duration();

    let at = |time: Time, format: StillFormat, name: &str| {
        check(
            &with_media,
            &still_settings(&dir.path().join(name), format, time),
            None,
            &plenty,
        )
        .unwrap()
    };
    let checked = at(Time(frame.0 * 10 + 5), StillFormat::Png, "Frame");
    let summary = &checked.check;
    assert!(summary.issues.is_empty(), "{:?}", summary.issues);
    assert_eq!(
        (summary.width, summary.height, summary.frames),
        (160, 90, 1)
    );
    assert_eq!(summary.still_time, Some(Time(frame.0 * 10)), "frame 10");
    assert_eq!(summary.duration, Time::ZERO);
    assert_eq!(
        checked.path.as_deref(),
        Some(&*dir.path().join("Frame.png"))
    );
    let jpeg = at(seconds(5), StillFormat::Jpeg, "Frame");
    assert_eq!(jpeg.path.as_deref(), Some(&*dir.path().join("Frame.jpg")));
    // Past the end: the last frame, which shows the offline clip.
    assert_eq!(jpeg.check.still_time, Some(Time(frame.0 * 59)));
    assert_eq!(
        jpeg.check.issues,
        [ExportIssue::MediaOffline { media: offline.id }]
    );
    assert_eq!(
        at(Time::ZERO, StillFormat::Jpeg, "a.png").check.issues,
        [ExportIssue::InvalidPath]
    );
    assert!(matches!(
        check(
            &with_media,
            &still_settings(&dir.path().join("a"), StillFormat::Png, Time(1 << 54)),
            None,
            &plenty
        ),
        Err(IpcError::InvalidEdit(_))
    ));
    assert_eq!(
        check_issues(
            &Project::new("Empty"),
            &still_settings(&dir.path().join("a"), StillFormat::Png, Time::ZERO)
        ),
        [ExportIssue::EmptyTimeline]
    );
}

/// Waits for the job `id` to finish and returns its export report.
fn report_of(host: &FakeHost, rx: &std::sync::mpsc::Receiver<JobId>, id: JobId) -> ExportReport {
    while wait_finished(rx) != id {}
    host.events()
        .into_iter()
        .find_map(|e| match e {
            Recorded::Export(r) if r.job_id == id => Some(r),
            _ => None,
        })
        .expect("a report")
}

#[test]
fn an_audio_export_needs_no_gpu_or_probe_takes_the_slot_and_registers_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let (host, rx) = FakeHost::new();
    let jobs = JobManager::with_workers(host.clone(), 1);
    let env = ExportEnv {
        gpu: None,
        probe: Arc::new(EncoderProbe::with_runner(probe::tests::fake_runner)),
        slot: Arc::default(),
        transport: None,
        files: Arc::default(),
        fonts: Default::default(),
        catalog: Arc::default(),
        luts: Default::default(),
        mattes: Default::default(),
    };
    let target = dir.path().join("mix.wav");
    let prepared = prepare(
        Arc::new(project(1)),
        None,
        &audio_settings(&target, AudioExportFormat::Wav),
        false,
        None,
        &plenty,
    )
    .unwrap();
    // Not exported yet: reveal and open refuse it.
    let (seen, opener) = recorder();
    let raw = target.to_string_lossy().into_owned();
    assert!(matches!(
        env.files.open_with(&raw, &opener),
        Err(IpcError::InvalidEdit(_))
    ));

    let id = start(&jobs, env.clone(), prepared.clone()).unwrap();
    assert!(matches!(
        start(&jobs, env.clone(), prepared),
        Err(IpcError::Busy(_))
    ));
    match report_of(&host, &rx, id).outcome {
        ExportOutcome::Done {
            path,
            bytes,
            encoder,
            ..
        } => {
            assert_eq!(Path::new(&path), target);
            assert_eq!(encoder, None);
            // 1 s at 48 kHz, 16-bit stereo, plus the header.
            assert!(bytes.parse::<u64>().unwrap() >= 192_044, "{bytes}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(env.slot.running(), None);
    let stages: Vec<JobStage> = host
        .events()
        .iter()
        .filter_map(|e| match e {
            Recorded::Progress(p) if p.job_id == id => Some(p.stage),
            _ => None,
        })
        .collect();
    assert!(
        stages.iter().all(|s| matches!(
            s,
            JobStage::ExportPreparing | JobStage::ExportEncoding | JobStage::ExportFinalizing
        )),
        "{stages:?}"
    );
    assert!(
        !host
            .events()
            .iter()
            .any(|e| matches!(e, Recorded::Capabilities(_))),
        "no encoder probe for audio"
    );
    // The finished file is accepted now, and only it.
    env.files.open_with(&raw, &opener).unwrap();
    assert_eq!(*seen.lock().unwrap(), std::slice::from_ref(&target));
    let other = dir.path().join("other.wav");
    std::fs::write(&other, b"RIFF").unwrap();
    assert!(matches!(
        env.files.open_with(&other.to_string_lossy(), &opener),
        Err(IpcError::InvalidEdit(_))
    ));
}

#[test]
fn video_and_stills_need_a_gpu() {
    let dir = tempfile::tempdir().unwrap();
    let (host, _rx) = FakeHost::new();
    let jobs = JobManager::with_workers(host, 1);
    let env = ExportEnv {
        gpu: None,
        ..env(&jobs)
    };
    for settings in [
        settings(&dir.path().join("a.mp4")),
        still_settings(&dir.path().join("a.png"), StillFormat::Png, Time::ZERO),
    ] {
        let prepared =
            prepare(Arc::new(project(1)), None, &settings, false, None, &plenty).unwrap();
        assert!(matches!(
            start(&jobs, env.clone(), prepared),
            Err(IpcError::Unavailable(_))
        ));
    }
}

#[test]
fn a_still_runs_on_the_pool_while_an_export_runs_and_reports_like_one() {
    let dir = tempfile::tempdir().unwrap();
    let (host, rx) = FakeHost::new();
    let jobs = JobManager::with_workers(host.clone(), 1);
    let env = env(&jobs);
    // A long video export holds the slot.
    let long = prepare(
        Arc::new(project(600)),
        None,
        &settings(&dir.path().join("long.mp4")),
        false,
        None,
        &plenty,
    )
    .unwrap();
    let video = start(&jobs, env.clone(), long).unwrap();
    let target = dir.path().join("frame.png");
    let still = prepare(
        Arc::new(project(2)),
        None,
        &still_settings(&target, StillFormat::Png, seconds(1)),
        false,
        None,
        &plenty,
    )
    .unwrap();
    let id = start(&jobs, env.clone(), still).expect("no busy for a still");
    assert_eq!(
        env.slot.running(),
        Some(video),
        "the still does not take the slot"
    );
    match report_of(&host, &rx, id).outcome {
        ExportOutcome::Done { path, encoder, .. } => {
            assert_eq!(Path::new(&path), target);
            assert_eq!(encoder, None);
        }
        other => panic!("{other:?}"),
    }
    let png = std::fs::read(&target).unwrap();
    assert_eq!(png[..8], [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    let (seen, opener) = recorder();
    env.files
        .open_with(&target.to_string_lossy(), &opener)
        .unwrap();
    assert_eq!(seen.lock().unwrap().len(), 1);
    env.slot.cancel(&jobs);
    while wait_finished(&rx) != video {}
}

#[test]
fn a_cancelled_audio_export_has_no_report_and_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let (host, rx) = FakeHost::new();
    let jobs = JobManager::with_workers(host.clone(), 1);
    let env = env(&jobs);
    let target = dir.path().join("long.m4a");
    let prepared = prepare(
        Arc::new(project(3600)),
        None,
        &audio_settings(&target, AudioExportFormat::Aac),
        false,
        None,
        &plenty,
    )
    .unwrap();
    let id = start(&jobs, env.clone(), prepared).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !host.events().iter().any(|e| {
        matches!(e, Recorded::Progress(p) if p.job_id == id && p.stage == JobStage::ExportEncoding)
    }) {
        assert!(
            std::time::Instant::now() < deadline,
            "encoding started in time"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    env.slot.cancel(&jobs);
    while wait_finished(&rx) != id {}
    let events = host.events();
    assert!(!events.iter().any(|e| matches!(e, Recorded::Export(_))));
    assert!(events.contains(&Recorded::Finished(JobFinished {
        job_id: id,
        result: Err(IpcError::Cancelled("export cancelled".into())),
    })));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    assert!(env.files.resolve(&target.to_string_lossy()).is_err());
}

/// An opener that records the paths it was given (instead of starting Explorer or a player).
fn recorder() -> (Arc<std::sync::Mutex<Vec<PathBuf>>>, Box<files::Opener>) {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let opener: Box<files::Opener> = Box::new(move |path: &Path| {
        sink.lock().unwrap().push(path.to_path_buf());
        Ok(())
    });
    (seen, opener)
}

fn video_settings_with(
    path: &Path,
    range: Option<crate::ipc::types::ExportRange>,
    cover: Option<ExportCover>,
) -> ExportSettings {
    let mut settings = settings(path);
    let ExportTarget::Video {
        range: r, cover: c, ..
    } = &mut settings.target
    else {
        unreachable!()
    };
    (*r, *c) = (range, cover);
    settings
}

const HALF_SECOND: Time = Time(FLICKS_PER_SECOND / 2);

fn range(start: Time, end: Time) -> Option<crate::ipc::types::ExportRange> {
    Some(crate::ipc::types::ExportRange { start, end })
}

#[test]
fn a_range_sets_the_plan_and_an_invalid_one_is_a_blocking_issue() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.mp4");
    let whole = check(&project(4), &settings(&path), None, &plenty)
        .unwrap()
        .check;
    let part = check(
        &project(4),
        &video_settings_with(&path, range(seconds(1), seconds(2)), None),
        None,
        &plenty,
    )
    .unwrap()
    .check;
    assert_eq!((part.frames, part.duration), (30, seconds(1)));
    assert!(
        part.can_start && part.issues.is_empty(),
        "{:?}",
        part.issues
    );
    let bytes = |c: &ExportCheck| c.estimated_bytes.parse::<u64>().unwrap();
    assert_eq!(
        bytes(&part) * 4,
        bytes(&whole),
        "the estimate follows the range"
    );
    // An end past the timeline is clamped.
    let to_end = check(
        &project(4),
        &video_settings_with(&path, range(seconds(3), seconds(60)), None),
        None,
        &plenty,
    )
    .unwrap()
    .check;
    assert_eq!(to_end.frames, 30);
    for (start, end) in [
        (seconds(4), seconds(5)),
        (seconds(2), seconds(2)),
        (Time(-1), seconds(1)),
    ] {
        let bad = check(
            &project(4),
            &video_settings_with(&path, range(start, end), None),
            None,
            &plenty,
        )
        .unwrap()
        .check;
        assert_eq!(
            bad.issues,
            [ExportIssue::InvalidRange],
            "{start:?}..{end:?}"
        );
        assert!(!bad.can_start);
        assert_eq!(bad.frames, 0);
    }
    // Audio: the range to the sample.
    let wav = dir.path().join("a.wav");
    let checked = check(
        &project(4),
        &audio_with_range(&wav, range(seconds(1), seconds(3))),
        None,
        &plenty,
    )
    .unwrap()
    .check;
    assert_eq!(checked.duration, seconds(2));
    assert_eq!(checked.estimated_bytes, (44 + 4 * 2 * 48_000).to_string());
    let bad = check(
        &project(4),
        &audio_with_range(&wav, range(seconds(5), seconds(6))),
        None,
        &plenty,
    )
    .unwrap()
    .check;
    assert_eq!(bad.issues, [ExportIssue::InvalidRange]);
}

/// A WAV export of `range`.
fn audio_with_range(path: &Path, range: Option<crate::ipc::types::ExportRange>) -> ExportSettings {
    ExportSettings {
        path: path.to_string_lossy().into_owned(),
        target: ExportTarget::Audio {
            format: AudioExportFormat::Wav,
            range,
        },
    }
}

#[test]
fn range_and_cover_times_outside_2_pow_53_are_invalid_edits() {
    let path = Path::new("C:\\Videos\\a.mp4");
    let far = Time(MAX_IPC_TIME + 1);
    for settings in [
        video_settings_with(path, range(Time::ZERO, far), None),
        video_settings_with(path, range(Time(-MAX_IPC_TIME - 1), seconds(1)), None),
        video_settings_with(path, None, Some(ExportCover::Frame { time: far })),
    ] {
        assert!(
            matches!(
                check(&project(1), &settings, None, &plenty),
                Err(IpcError::InvalidEdit(_))
            ),
            "{settings:?}"
        );
    }
    let mut audio = audio_settings(path, AudioExportFormat::Mp3);
    let ExportTarget::Audio { range: r, .. } = &mut audio.target else {
        unreachable!()
    };
    *r = range(Time::ZERO, far);
    assert!(matches!(
        check(&project(1), &audio, None, &plenty),
        Err(IpcError::InvalidEdit(_))
    ));
}

#[test]
fn an_image_cover_must_be_an_existing_image_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.mp4");
    let image = dir.path().join("Cover.PNG");
    std::fs::write(&image, b"png").unwrap();
    let text = dir.path().join("cover.txt");
    std::fs::write(&text, b"txt").unwrap();
    let folder = dir.path().join("folder.jpg");
    std::fs::create_dir(&folder).unwrap();
    let issues_of = |cover: ExportCover| {
        check(
            &project(1),
            &video_settings_with(&path, None, Some(cover)),
            None,
            &plenty,
        )
        .unwrap()
        .check
        .issues
    };
    let image_cover = |p: &Path| ExportCover::Image {
        path: p.to_string_lossy().into_owned(),
    };
    assert_eq!(
        issues_of(image_cover(&image)),
        [],
        "any case of the extension"
    );
    assert_eq!(
        issues_of(ExportCover::Frame { time: seconds(60) }),
        [],
        "any time"
    );
    for bad in [
        image_cover(&dir.path().join("missing.jpg")),
        image_cover(&text),
        image_cover(&folder),
        ExportCover::Image {
            path: "cover.jpg".into(),
        },
    ] {
        assert_eq!(
            issues_of(bad.clone()),
            [ExportIssue::CoverMissing],
            "{bad:?}"
        );
    }
    // The checked plan carries the cover to the job.
    let checked = check(
        &project(1),
        &video_settings_with(&path, None, Some(image_cover(&image))),
        None,
        &plenty,
    )
    .unwrap();
    assert!(matches!(
        checked.plan,
        Some(TargetPlan::Video {
            cover: Some(CoverSource::Image { .. }),
            ..
        })
    ));
}

#[test]
fn offline_media_is_listed_only_for_the_range_and_the_cover_frame() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.mp4");
    // An offline clip at 2..3 s of a 4 s timeline.
    let mut with_media = project(4);
    let offline = samples::video(1);
    with_media.tracks[0].clips.push(Clip::from(ClipFields {
        source: ClipSource::media_at(offline.id, Time::ZERO),
        ..Clip::color("Media", seconds(2), seconds(1), Rgba8::BLACK).into()
    }));
    with_media.media = vec![offline.clone()];
    let issues_of = |range, cover| {
        check(
            &with_media,
            &video_settings_with(&path, range, cover),
            None,
            &plenty,
        )
        .unwrap()
        .check
        .issues
    };
    let missing = [ExportIssue::MediaOffline { media: offline.id }];
    assert_eq!(issues_of(None, None), missing, "the whole timeline");
    assert_eq!(issues_of(range(Time::ZERO, seconds(2)), None), []);
    assert_eq!(issues_of(range(seconds(3), seconds(4)), None), []);
    assert_eq!(
        issues_of(range(seconds(1), seconds(2) + Time(1)), None),
        missing
    );
    assert_eq!(
        issues_of(
            range(Time::ZERO, seconds(1)),
            Some(ExportCover::Frame {
                time: seconds(2) + HALF_SECOND
            })
        ),
        missing,
        "the cover frame needs the media too"
    );
    let mut audio = audio_settings(&dir.path().join("a.wav"), AudioExportFormat::Wav);
    let ExportTarget::Audio { range: r, .. } = &mut audio.target else {
        unreachable!()
    };
    *r = range(Time::ZERO, seconds(1));
    assert_eq!(check_issues(&with_media, &audio), []);
}

#[test]
fn targets_without_range_or_cover_deserialize_as_none_and_new_keys_are_stable() {
    let video: ExportTarget = serde_json::from_value(serde_json::json!({
        "kind": "video",
        "settings": {
            "codec": "h264",
            "resolution": "p1080",
            "frameRate": null,
            "quality": { "kind": "recommended" },
            "encoder": null
        }
    }))
    .unwrap();
    assert!(matches!(
        video,
        ExportTarget::Video {
            range: None,
            cover: None,
            ..
        }
    ));
    let audio: ExportTarget =
        serde_json::from_value(serde_json::json!({ "kind": "audio", "format": "wav" })).unwrap();
    assert!(matches!(audio, ExportTarget::Audio { range: None, .. }));

    let ranged = ExportTarget::Audio {
        format: AudioExportFormat::Aac,
        range: range(Time(1), Time(2)),
    };
    assert_eq!(
        serde_json::to_value(&ranged).unwrap(),
        serde_json::json!({ "kind": "audio", "format": "aac", "range": { "start": 1, "end": 2 } })
    );
    for (cover, json) in [
        (
            ExportCover::Frame { time: Time(5) },
            serde_json::json!({ "kind": "frame", "time": 5 }),
        ),
        (
            ExportCover::Image {
                path: "C:\\c.png".into(),
            },
            serde_json::json!({ "kind": "image", "path": "C:\\c.png" }),
        ),
    ] {
        assert_eq!(serde_json::to_value(&cover).unwrap(), json);
        assert_eq!(serde_json::from_value::<ExportCover>(json).unwrap(), cover);
    }
    assert_eq!(
        serde_json::to_value(ExportIssue::InvalidRange).unwrap(),
        serde_json::json!({ "kind": "invalidRange" })
    );
    assert_eq!(
        serde_json::to_value(ExportIssue::CoverMissing).unwrap(),
        serde_json::json!({ "kind": "coverMissing" })
    );
    assert!(ExportIssue::InvalidRange.is_blocking() && ExportIssue::CoverMissing.is_blocking());
    let kind: crate::ipc::types::ExportErrorKind =
        engine::export::run::ExportErrorKind::CoverFailed.into();
    assert_eq!(serde_json::to_value(kind).unwrap(), "coverFailed");
}

#[test]
fn an_export_with_a_cover_hands_the_home_cover_over_before_its_report() {
    let dir = tempfile::tempdir().unwrap();
    let (host, rx) = FakeHost::new();
    let jobs = JobManager::with_workers(host.clone(), 1);
    let env = env(&jobs);
    let target = dir.path().join("cover.mp4");
    let project = Arc::new(project(1));
    let project_file = dir.path().join("Project.cutframe");
    let prepared = prepare(
        Arc::clone(&project),
        Some(project_file.clone()),
        &video_settings_with(
            &target,
            range(Time::ZERO, HALF_SECOND),
            Some(ExportCover::Frame { time: HALF_SECOND }),
        ),
        false,
        None,
        &plenty,
    )
    .unwrap();
    let id = start(&jobs, env, prepared).unwrap();
    let mut finished = wait_finished(&rx);
    if finished != id {
        finished = wait_finished(&rx);
    }
    assert_eq!(finished, id);
    let events: Vec<Recorded> = host
        .events()
        .into_iter()
        .filter(|e| matches!(e, Recorded::Cover(_) | Recorded::Export(_)))
        .collect();
    match &events[..] {
        [
            Recorded::Cover(cover),
            Recorded::Export(ExportReport {
                outcome: ExportOutcome::Done { .. },
                ..
            }),
        ] => {
            assert_eq!(cover.project, project.id);
            assert_eq!(cover.project_file.as_deref(), Some(project_file.as_path()));
            assert_eq!(
                engine::export::mux::jpeg_size(&cover.jpeg),
                Some((320, 180)),
                "the home size"
            );
        }
        other => panic!("cover then report, got {other:?}"),
    }
    assert!(target.is_file());
}

/// Judged against the rate of the export, not the project's, and never in the way (task 1003).
#[test]
fn footage_that_does_not_suit_the_export_rate_is_a_warning() {
    use app_core::Rational;
    let dir = tempfile::tempdir().unwrap();
    let mut asset = samples::video(1);
    let file = dir.path().join("pal.mp4");
    std::fs::write(&file, b"online").unwrap();
    asset.path = MediaPath::absolute(file.to_string_lossy());
    asset.info.video.as_mut().unwrap().frame_rate = Some(Rational::new(25, 1).unwrap());
    let mut project = project(2);
    let mut clip = project.clips().next().unwrap().clone();
    clip.source = ClipSource::media_at(asset.id, Time::ZERO);
    project.media.push(asset);
    let main = project.main_index().unwrap();
    project.tracks[main].clips = vec![clip];

    let issues = |frame_rate: Option<FrameRate>| {
        let mut settings = settings(&dir.path().join("out.mp4"));
        let ExportTarget::Video {
            settings: video, ..
        } = &mut settings.target
        else {
            panic!("a video");
        };
        video.frame_rate = frame_rate;
        let check = check(&project, &settings, None, &plenty).unwrap().check;
        assert!(check.can_start);
        check.issues
    };
    let differs = [ExportIssue::FrameRateDiffers {
        footage: FrameRate::FPS_25,
    }];
    assert_eq!(issues(None), differs, "the project's 30 fps");
    assert_eq!(issues(Some(FrameRate::FPS_60)), differs);
    assert_eq!(issues(Some(FrameRate::FPS_25)), []);
    assert_eq!(issues(Some(FrameRate::FPS_50)), []);
    assert_eq!(
        serde_json::to_value(differs[0]).unwrap(),
        serde_json::json!({ "kind": "frameRateDiffers", "footage": { "num": 25, "den": 1 } })
    );
}
