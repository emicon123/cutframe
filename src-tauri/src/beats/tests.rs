use std::f32::consts::TAU;
use std::path::Path;
use std::sync::mpsc;

use app_core::beats::is_beat;
use app_core::command::{Edge, HistoryLabel, SetTrackVolume, TrimClip};
use app_core::media::MediaPath;
use app_core::model::ClipSource;
use app_core::{ClipFields, Document, FLICKS_PER_SECOND, MediaAsset, MediaId};

use super::*;
use crate::jobs::JobHost;
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

const RATE: usize = 16_000;

/// 20 s of a drum-like thump every half second (120 BPM) from 0.25 s on, as a WAV in `dir`.
pub(crate) fn write_track(dir: &Path, thumps: bool) -> std::path::PathBuf {
    let mut data = Vec::new();
    for i in 0..20 * RATE {
        let t = i as f32 / RATE as f32 - 0.25;
        let since = t.rem_euclid(0.5);
        let level = if thumps && t >= 0.0 {
            (-since / 0.06).exp()
        } else {
            0.0
        };
        let sample = 0.6 * level * (TAU * 90.0 * since).sin();
        data.extend(((sample * 32_767.0) as i16).to_le_bytes());
    }
    let (rate, len) = (RATE as u32, data.len() as u32);
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    // PCM, one channel.
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend((2 * rate).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(len.to_le_bytes());
    wav.extend(data);
    let path = dir.join("music.wav");
    std::fs::write(&path, wav).unwrap();
    path
}

struct Fixture {
    host: Arc<FakeHost>,
    rx: mpsc::Receiver<JobId>,
    jobs: JobManager,
    slot: Arc<BeatSlot>,
    clip: ClipId,
    _dir: tempfile::TempDir,
}

impl Fixture {
    /// The track from its second 1 on, 18 s long, at 3 s on the timeline, turned down.
    fn new(thumps: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = write_track(dir.path(), thumps);
        let probed = engine::media::probe(&path).unwrap();
        let media = MediaId::new();
        let mut project = Project::new("Music");
        project.media.push(MediaAsset {
            id: media,
            kind: probed.kind,
            path: MediaPath::absolute(path.to_string_lossy()),
            fingerprint: engine::media::fingerprint(&path).unwrap(),
            info: probed.info,
        });
        let clip = Clip::from(ClipFields {
            id: ClipId::new(),
            name: "music".into(),
            start: Time::from_seconds(3),
            duration: Time::from_seconds(18),
            source: ClipSource::media_at(media, Time::from_seconds(1)),
            link: None,
            group: None,
            visual: None,
            audio: Some(AudioProps {
                volume: Animated::constant(0.0),
                fade_in: Time::from_seconds(5),
                ..AudioProps::default()
            }),
            color: None,
            markers: Vec::new(),
            animations: app_core::effects::ClipAnimations::default(),
            effects: Vec::new(),
            transition: None,
        });
        let id = clip.id;
        project.tracks[1].clips.push(clip);
        project.validate().unwrap();
        let (host, rx) = FakeHost::new();
        *host.document.lock().unwrap() = Document::new(project);
        let jobs = JobManager::with_workers(host.clone(), 1);
        Self {
            host,
            rx,
            jobs,
            slot: Arc::default(),
            clip: id,
            _dir: dir,
        }
    }

    fn start(&self) -> Result<JobId, IpcError> {
        start(
            &self.jobs,
            &self.slot,
            self.host.snapshot().into(),
            self.clip,
        )
    }

    fn wait(&self, id: JobId) -> (Option<BeatDetectionReport>, Result<(), IpcError>) {
        while wait_finished(&self.rx) != id {}
        let mut report = None;
        for event in self.host.events() {
            match event {
                Recorded::BeatDetection(r) if r.job_id == id => report = Some(r),
                Recorded::Finished(f) if f.job_id == id => {
                    return (report, f.result);
                }
                _ => {}
            }
        }
        panic!("the job finished");
    }

    fn beats(&self) -> Vec<Time> {
        let project = self.host.snapshot();
        let (_, clip) = project.clip(self.clip).unwrap();
        assert!(clip.markers.iter().all(is_beat));
        clip.markers.iter().map(|m| m.time).collect()
    }
}

/// The promise of F3.20 and F3.21 from the file to the markers, whatever the volume and fades.
#[test]
fn the_beats_of_a_120_bpm_track_become_markers_within_one_frame_as_one_undo_step() {
    let f = Fixture::new(true);
    let track = f.host.snapshot().tracks[1].id;
    let quiet = Box::new(SetTrackVolume::new(track, 0.0));
    f.host.document.lock().unwrap().execute(quiet).unwrap();

    let id = f.start().unwrap();
    let (report, result) = f.wait(id);
    result.unwrap();
    let report = report.expect("a report before the end");
    assert_eq!(f.jobs.output(id), Some(JobOutput::Beats(report)));
    let beats = f.beats();
    assert_eq!(report.beats as usize, beats.len());
    assert!((report.bpm.unwrap() - 120.0).abs() < 2.5, "{report:?}");
    // The clip starts at second 1 of the file: beats at 0.25, 0.75, ... of the clip.
    assert!((34..=36).contains(&beats.len()), "{}", beats.len());
    let frame = FLICKS_PER_SECOND / 60;
    for beat in beats {
        let off = (beat.flicks() - FLICKS_PER_SECOND / 4).rem_euclid(FLICKS_PER_SECOND / 2);
        let off = off.min(FLICKS_PER_SECOND / 2 - off);
        assert!(off <= frame, "{beat:?} is {off} flicks off");
    }

    let mut doc = f.host.document.lock().unwrap();
    assert_eq!(doc.undo_label(), Some(HistoryLabel::DetectBeats));
    doc.undo();
    assert!(doc.project().clip(f.clip).unwrap().1.markers.is_empty());
}

#[test]
fn a_track_without_a_beat_changes_nothing() {
    let f = Fixture::new(false);
    let id = f.start().unwrap();
    let (report, result) = f.wait(id);
    result.unwrap();
    let report = report.unwrap();
    assert_eq!((report.beats, report.bpm), (0, None));
    assert_eq!(f.host.document.lock().unwrap().undo_label(), None);
}

#[test]
fn a_cancelled_job_marks_nothing() {
    let f = Fixture::new(true);
    let id = f.start().unwrap();
    f.slot.cancel(&f.jobs);
    let (report, result) = f.wait(id);
    assert!(matches!(result, Err(IpcError::Cancelled(_))), "{result:?}");
    assert!(report.is_none() && f.beats().is_empty());
    assert_eq!(f.jobs.output(id), None);
}

#[test]
fn a_clip_trimmed_meanwhile_is_stale() {
    let f = Fixture::new(true);
    // The snapshot is older than the document, as after an edit during the job.
    let before = f.host.snapshot();
    let trim = TrimClip::new(f.clip, Edge::Start, Time::from_seconds(4), false);
    f.host
        .document
        .lock()
        .unwrap()
        .execute(Box::new(trim))
        .unwrap();
    let id = start(&f.jobs, &f.slot, before.into(), f.clip).unwrap();
    let (report, result) = f.wait(id);
    assert!(report.is_none());
    assert!(matches!(result, Err(IpcError::Stale(_))), "{result:?}");
    assert!(f.beats().is_empty());
}

#[test]
fn a_clip_without_sound_an_unknown_one_and_a_locked_track_are_refused() {
    let mut f = Fixture::new(true);
    let mut project = (*f.host.snapshot()).clone();
    project.tracks[1].locked = true;
    let locked = start(&f.jobs, &f.slot, Arc::new(project).into(), f.clip);
    assert!(matches!(locked, Err(IpcError::TrackLocked(_))));
    let mut project = (*f.host.snapshot()).clone();
    project.tracks[1].clips[0].audio = None;
    let mute = start(&f.jobs, &f.slot, Arc::new(project).into(), f.clip);
    assert!(matches!(mute, Err(IpcError::InvalidEdit(_))));
    f.clip = ClipId::new();
    assert!(matches!(f.start(), Err(IpcError::InvalidEdit(_))));
}
