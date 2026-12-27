use std::path::{Path, PathBuf};
use std::sync::mpsc;

use app_core::command::{Edge, HistoryLabel, TrimClip};
use app_core::media::MediaPath;
use app_core::model::ClipSource;
use app_core::{
    Animated, AudioProps, ClipFields, Document, FLICKS_PER_SECOND, MediaAsset, MediaId, Project,
    Track, TrackKind,
};

use super::*;
use crate::jobs::JobHost;
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

const RATE: usize = 16_000;

/// `seconds` of hisses of random length and loudness, a repeatable one per `seed`.
fn sound(seconds: usize, mut seed: u32) -> Vec<f32> {
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    let mut wave = Vec::new();
    while wave.len() < seconds * RATE {
        let (length, level) = (0.05 + 0.2 * random(), 0.1 + 0.6 * random());
        wave.extend((0..(length * RATE as f32) as usize).map(|_| level * (2.0 * random() - 1.0)));
        wave.extend(std::iter::repeat_n(
            0.0,
            (0.15 * random() * RATE as f32) as usize,
        ));
    }
    wave
}

fn write_wav(dir: &Path, name: &str, wave: &[f32]) -> PathBuf {
    let data: Vec<u8> = wave
        .iter()
        .flat_map(|s| ((s * 32_767.0) as i16).to_le_bytes())
        .collect();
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
    let path = dir.join(name);
    std::fs::write(&path, wav).unwrap();
    path
}

struct Fixture {
    host: Arc<FakeHost>,
    rx: mpsc::Receiver<JobId>,
    jobs: JobManager,
    slot: Arc<SyncSlot>,
    /// The scene as the camera, the recorder and an unrelated device heard it.
    camera: ClipId,
    recorder: ClipId,
    other: ClipId,
    _dir: tempfile::TempDir,
}

impl Fixture {
    /// One clip per audio track: the camera from 2 s on (its track is locked, so it stays), the
    /// recorder from 40 s on and turned down, another scene from 80 s on. The recorder ran from
    /// 4.5 s before the camera on.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let scene = sound(30, 11);
        let mut project = Project::new("Interview");
        let mut add = |name: &str, wave: &[f32], start: i64, locked: bool| {
            let path = write_wav(dir.path(), name, wave);
            let probed = engine::media::probe(&path).unwrap();
            let media = MediaId::new();
            let duration = Time::from_seconds((wave.len() / RATE) as i64);
            project.media.push(MediaAsset {
                id: media,
                kind: probed.kind,
                path: MediaPath::absolute(path.to_string_lossy()),
                fingerprint: engine::media::fingerprint(&path).unwrap(),
                info: probed.info,
            });
            let clip = Clip::from(ClipFields {
                id: ClipId::new(),
                name: name.into(),
                start: Time::from_seconds(start),
                duration,
                source: ClipSource::media_at(media, Time::ZERO),
                link: None,
                group: None,
                visual: None,
                audio: Some(AudioProps {
                    volume: Animated::constant(0.0),
                    ..AudioProps::default()
                }),
                color: None,
                markers: Vec::new(),
                animations: app_core::effects::ClipAnimations::default(),
                effects: Vec::new(),
                transition: None,
            });
            let id = clip.id;
            let mut track = Track::new(TrackKind::Audio, name);
            track.locked = locked;
            track.clips.push(clip);
            project.tracks.push(track);
            id
        };
        let camera = add("camera.wav", &scene[9 * RATE / 2..20 * RATE], 2, true);
        let recorder = add("recorder.wav", &scene, 40, false);
        let other = add("other.wav", &sound(20, 12), 80, false);
        project.validate().unwrap();
        let (host, rx) = FakeHost::new();
        *host.document.lock().unwrap() = Document::new(project);
        let jobs = JobManager::with_workers(host.clone(), 1);
        Self {
            host,
            rx,
            jobs,
            slot: Arc::default(),
            camera,
            recorder,
            other,
            _dir: dir,
        }
    }

    fn start(&self, clips: &[ClipId]) -> Result<JobId, IpcError> {
        start(&self.jobs, &self.slot, self.host.snapshot().into(), clips)
    }

    fn wait(&self, id: JobId) -> (Option<AudioSyncReport>, Result<(), IpcError>) {
        while wait_finished(&self.rx) != id {}
        let mut report = None;
        for event in self.host.events() {
            match event {
                Recorded::AudioSync(r) if r.job_id == id => report = Some(r),
                Recorded::Finished(f) if f.job_id == id => return (report, f.result),
                _ => {}
            }
        }
        panic!("the job finished");
    }

    fn clip(&self, id: ClipId) -> Clip {
        self.host.snapshot().clip(id).unwrap().1.clone()
    }
}

/// The promise of F3.58 from the files to the timeline, whatever the volume.
#[test]
fn a_recorder_is_synced_with_the_camera_as_one_undo_step() {
    let f = Fixture::new();
    let before = f.host.snapshot();
    let id = f.start(&[f.camera, f.recorder, f.other]).unwrap();
    let (report, result) = f.wait(id);
    result.unwrap();
    let report = report.expect("a report before the end");
    assert_eq!(report.synced, [f.recorder]);
    assert_eq!(report.unmatched, [f.other]);
    // It belongs 2.5 s before the timeline's start: what lies there is cut off.
    assert_eq!(report.trimmed, 1);
    let recorder = f.clip(f.recorder);
    assert_eq!(recorder.start, Time::ZERO);
    let cut = recorder.source_in().flicks();
    let off = (cut - 5 * FLICKS_PER_SECOND / 2).abs();
    assert!(off < FLICKS_PER_SECOND / 1_000, "{off} flicks off");
    assert_eq!(f.clip(f.camera), *before.clip(f.camera).unwrap().1);
    assert_eq!(f.clip(f.other), *before.clip(f.other).unwrap().1);

    // Once more changes nothing.
    let id = f.start(&[f.camera, f.recorder]).unwrap();
    let (report, result) = f.wait(id);
    result.unwrap();
    assert_eq!(report.unwrap().synced, [f.recorder]);

    let mut doc = f.host.document.lock().unwrap();
    assert_eq!(doc.undo_label(), Some(HistoryLabel::SyncByAudio));
    doc.undo();
    assert_eq!(doc.project().tracks, before.tracks);
    assert_eq!(doc.undo_label(), None);
}

#[test]
fn clips_without_a_common_sound_stay() {
    let f = Fixture::new();
    let id = f.start(&[f.camera, f.other]).unwrap();
    let (report, result) = f.wait(id);
    result.unwrap();
    let report = report.unwrap();
    assert_eq!((report.synced.len(), report.unmatched), (0, vec![f.other]));
    assert_eq!(f.host.document.lock().unwrap().undo_label(), None);
}

#[test]
fn a_clip_trimmed_meanwhile_is_stale() {
    let f = Fixture::new();
    // The snapshot is older than the document, as after an edit during the job.
    let before = f.host.snapshot();
    let trim = TrimClip::new(f.recorder, Edge::Start, Time::from_seconds(41), false);
    let edit = |command| f.host.document.lock().unwrap().execute(command);
    edit(Box::new(trim)).unwrap();
    let id = start(&f.jobs, &f.slot, before.into(), &[f.camera, f.recorder]).unwrap();
    let (report, result) = f.wait(id);
    assert!(report.is_none());
    assert!(matches!(result, Err(IpcError::Stale(_))), "{result:?}");
    assert_eq!(f.clip(f.recorder).start, Time::from_seconds(41));
}

#[test]
fn one_clip_and_unknown_ones_are_refused() {
    let f = Fixture::new();
    for clips in [vec![f.camera], vec![f.camera, ClipId::new()], vec![]] {
        let refused = f.start(&clips);
        assert!(
            matches!(refused, Err(IpcError::InvalidEdit(_))),
            "{refused:?}"
        );
    }
}
