use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

use app_core::media::MediaPath;
use app_core::model::ClipSource;
use app_core::{
    AudioProps, Clip, ClipFields, Compressor, Document, MediaAsset, MediaId, Time, TrackId,
};
use engine::audio::loudness::measure_timeline;

use super::*;
use crate::jobs::JobHost;
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

const SR: u32 = 48_000;

/// Writes a 16-bit stereo WAV of six seconds: a 440 Hz tone for every other second over a quiet
/// hiss.
fn write_speech(path: &Path) {
    let mut data = Vec::new();
    let mut seed = 1u64;
    for k in 0..6 * SR {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let hiss = 0.004 * ((seed >> 40) as f64 / f64::from(1u32 << 23) - 1.0);
        let phase = std::f64::consts::TAU * 440.0 * f64::from(k) / f64::from(SR);
        let tone = if (k / SR).is_multiple_of(2) {
            0.1 * phase.sin()
        } else {
            0.0
        };
        let sample = ((hiss + tone) * 32_767.0) as i16;
        data.extend(sample.to_le_bytes());
        data.extend(sample.to_le_bytes());
    }
    let size = data.len() as u32;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(SR.to_le_bytes());
    wav.extend((SR * 4).to_le_bytes());
    wav.extend(4u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    wav.extend(data);
    std::fs::write(path, wav).unwrap();
}

struct Fixture {
    _dir: tempfile::TempDir,
    host: Arc<FakeHost>,
    rx: mpsc::Receiver<JobId>,
    jobs: JobManager,
    slot: Arc<JobSlot>,
    track: TrackId,
    /// At volumes 1, 0.25 and 0 (silent).
    clips: [ClipId; 3],
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("speech.wav");
        write_speech(&path);
        let probed = engine::media::probe(&path).unwrap();
        let media = MediaId::new();
        let mut project = Project::new("Sound");
        project.media.push(MediaAsset {
            id: media,
            kind: probed.kind,
            path: MediaPath::absolute(path.to_string_lossy()),
            fingerprint: engine::media::fingerprint(&path).unwrap(),
            info: probed.info,
        });
        let clip = |start: i64, volume: f32| {
            Clip::from(ClipFields {
                id: ClipId::new(),
                name: "speech".into(),
                start: Time::from_seconds(start),
                duration: Time::from_seconds(6),
                source: ClipSource::media_at(media, Time::ZERO),
                link: None,
                group: None,
                visual: None,
                audio: Some(AudioProps {
                    volume: app_core::Animated::constant(volume),
                    ..AudioProps::default()
                }),
                color: None,
                markers: Vec::new(),
                animations: app_core::effects::ClipAnimations::default(),
                effects: Vec::new(),
                transition: None,
            })
        };
        let clips = vec![clip(0, 1.0), clip(6, 0.25), clip(12, 0.0)];
        let ids = [clips[0].id, clips[1].id, clips[2].id];
        let track = &mut project.tracks[1];
        track.clips = clips;
        track.audio.compressor = Some(Compressor::default());
        let track = track.id;
        project.validate().unwrap();
        let (host, rx) = FakeHost::new();
        *host.document.lock().unwrap() = Document::new(project);
        let jobs = JobManager::with_workers(host.clone(), 1);
        Self {
            _dir: dir,
            host,
            rx,
            jobs,
            slot: Arc::default(),
            track,
            clips: ids,
        }
    }

    fn start(&self, job: SoundJob) -> Result<JobId, IpcError> {
        start(&self.slot, &self.jobs, self.host.snapshot().into(), job)
    }

    /// Runs `job` and returns its report, which must come before the end of the job.
    fn run(&self, job: SoundJob) -> SoundJobReport {
        let id = self.start(job).unwrap();
        while wait_finished(&self.rx) != id {}
        let events = self.host.events();
        let report = events
            .iter()
            .position(|e| matches!(e, Recorded::SoundJob(r) if r.job_id == id));
        let finished = events
            .iter()
            .position(|e| matches!(e, Recorded::Finished(j) if j.job_id == id && j.result.is_ok()));
        assert!(report.unwrap() < finished.unwrap());
        let Recorded::SoundJob(report) = events[report.unwrap()] else {
            unreachable!()
        };
        report
    }

    fn undo_label(&self) -> Option<HistoryLabel> {
        self.host.document.lock().unwrap().undo_label()
    }

    fn audio(&self, clip: ClipId) -> AudioProps {
        let project = self.host.snapshot();
        project.clip(clip).unwrap().1.audio.clone().unwrap()
    }
}

#[test]
fn the_timeline_lands_on_the_target_as_one_undo_step() {
    let f = Fixture::new();
    let report = f.run(SoundJob::NormalizeTimeline { target: -16.0 });
    assert_eq!((report.changed, report.skipped), (1, 0));
    assert!((report.integrated.unwrap() + 16.0).abs() <= 0.5);
    assert_eq!(
        f.jobs.output(report.job_id),
        Some(JobOutput::Normalized {
            target: -16.0,
            integrated: report.integrated,
        })
    );
    assert_eq!(f.undo_label(), Some(HistoryLabel::NormalizeLoudness));
    let project = f.host.snapshot();
    assert_ne!(project.master_volume, 1.0);
    let cancel = AtomicBool::new(false);
    let measured = measure_timeline(&project, SR, &mut |_, _| {}, &cancel).unwrap();
    assert!((measured.integrated.unwrap() + 16.0).abs() <= 1.0);

    // Again: already there, no second entry.
    let entries = f.host.document.lock().unwrap().history_len();
    assert_eq!(
        f.run(SoundJob::NormalizeTimeline { target: -16.0 }).changed,
        0
    );
    assert_eq!(f.host.document.lock().unwrap().history_len(), entries);
}

#[test]
fn clips_are_brought_to_one_level_and_silent_ones_are_skipped() {
    let f = Fixture::new();
    let clips = f.clips.to_vec();
    let report = f.run(SoundJob::NormalizeClips {
        clips,
        target: -23.0,
    });
    assert_eq!((report.changed, report.skipped, report.limited), (2, 1, 0));
    assert_eq!(
        f.jobs.output(report.job_id),
        Some(JobOutput::SoundClips(SoundClips {
            changed: f.clips[..2].to_vec(),
            skipped: f.clips[2..].to_vec(),
            limited: Vec::new(),
        }))
    );
    let project = f.host.snapshot();
    let cancel = AtomicBool::new(false);
    for clip in &f.clips[..2] {
        // On the target already: nothing is left to correct.
        let factor = normalize_clip(&project, *clip, -23.0, &mut |_, _| {}, &cancel).unwrap();
        assert_eq!(factor, Some(1.0));
    }
    assert_eq!(f.audio(f.clips[2]).volume.value, 0.0);
    assert!(f.host.document.lock().unwrap().undo());
    assert_eq!(f.audio(f.clips[1]).volume.value, 0.25);

    // Out of reach: the volume stops at its top and the report says so.
    let report = f.run(SoundJob::NormalizeClips {
        clips: vec![f.clips[1]],
        target: -5.0,
    });
    assert_eq!((report.changed, report.limited), (1, 1));
    assert_eq!(f.audio(f.clips[1]).volume.value, MAX_VOLUME);
}

#[test]
fn noise_is_learned_and_reduction_turned_on() {
    let f = Fixture::new();
    // The volume of a clip does not matter: also the silent one has noise in its source.
    let report = f.run(SoundJob::ReduceNoise {
        clips: f.clips.to_vec(),
        amount: None,
    });
    assert_eq!((report.changed, report.skipped), (3, 0));
    assert_eq!(f.undo_label(), Some(HistoryLabel::ReduceNoise));
    let fx = f.audio(f.clips[0]).fx;
    assert_eq!(fx.denoise, DENOISE_AMOUNT);
    assert_eq!(fx.noise_profile.len(), app_core::audio_fx::NOISE_BANDS);

    // Learning again keeps the amount, unless another one is given.
    let clips = vec![f.clips[0]];
    for (amount, denoise) in [(Some(0.8), 0.8), (None, 0.8), (Some(0.3), 0.3)] {
        let clips = clips.clone();
        f.run(SoundJob::ReduceNoise { clips, amount });
        assert_eq!(f.audio(f.clips[0]).fx.denoise, denoise);
    }
}

#[test]
fn what_cannot_be_edited_is_refused_or_left_out() {
    let f = Fixture::new();
    let refused = |job| matches!(f.start(job), Err(IpcError::InvalidEdit(_)));
    assert!(refused(SoundJob::NormalizeTimeline { target: 0.0 }));
    assert!(refused(SoundJob::NormalizeTimeline { target: f32::NAN }));
    assert!(refused(SoundJob::ReduceNoise {
        clips: vec![ClipId::new()],
        amount: None,
    }));

    // Locked after the job looked at the project: nothing is edited.
    let before = f.host.snapshot();
    f.host
        .document
        .lock()
        .unwrap()
        .execute(Box::new(app_core::command::SetTrackFlag::new(
            f.track,
            app_core::command::TrackFlag::Locked,
            true,
        )))
        .unwrap();
    let job = SoundJob::ReduceNoise {
        clips: f.clips.to_vec(),
        amount: None,
    };
    let id = start(&f.slot, &f.jobs, before.into(), job.clone()).unwrap();
    while wait_finished(&f.rx) != id {}
    let events = f.host.events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Recorded::SoundJob(r) if (r.changed, r.skipped) == (0, 3)))
    );
    assert!(refused(job));
}

#[test]
fn a_cancelled_job_edits_nothing() {
    let f = Fixture::new();
    let id = f
        .start(SoundJob::NormalizeTimeline { target: -30.0 })
        .unwrap();
    f.slot.cancel(&f.jobs);
    while wait_finished(&f.rx) != id {}
    assert_eq!(f.undo_label(), None);
    assert_eq!(f.jobs.output(id), None);
}
