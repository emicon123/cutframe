//! Voiceover recording in the shell (design `audio-basics.md` §4, §5.5, F2.78): the recorder
//! slot behind the `openRecorder` ... `discardRecording` commands, the transport around a take,
//! `recorder-status`, and the job that adds a finished take with `AddVoiceover`.
//!
//! - A take plays the timeline from the playhead (paused first if playing, the timeline as the
//!   target, loop off for the run and restored afterwards); with the timeline sound off the
//!   audio engine's output is silenced for the run.
//! - The take is written next to the project (`<project> audio/Voiceover <date time>.wav`), or
//!   to `Music/Cutframe` for a project never saved (`generated_media`).
//! - `stopRecording` and a lost device both end in [`start_add`]: probe the WAV, place it with
//!   [`Take::placement`] and the latency preference, `AddVoiceover` on a new "Voiceover N" track
//!   (one undo step).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use app_core::command::AddVoiceover;
use app_core::media::{MediaAsset, MediaPath, validate_asset};
use app_core::{MediaId, Project, Time};
use engine::audio::record::{
    self, CpalInput, InputBackend, OpenError, Recorder, RecorderError, RecorderEvent, StartTake,
    SyntheticInput, Take,
};
use engine::playback::{Playback, PlaybackTarget};
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::generated_media::{Locations, reserve_path};
use crate::import::{FileResult, probe_file};
use crate::ipc::IpcError;
use crate::ipc::events::RecorderStatus;
use crate::ipc::types::{
    AudioInput, InputChannel, JobId, JobStage, RecorderInfo, RecorderProblem, RecorderState,
};
use crate::jobs::{JobManager, Priority, edit_when_idle};
use crate::state::AppState;

/// In the e2e build, set to any value: the recorder uses a synthetic input (a steady tone) instead
/// of the microphones, so recording can be tested on a machine without one.
pub const SYNTHETIC_INPUT_ENV: &str = "CUTFRAME_E2E_SYNTHETIC_INPUT";

/// The synthetic input's id in `AudioInput.id`.
const SYNTHETIC_ID: &str = "synthetic";

fn synthetic_input() -> Option<SyntheticInput> {
    let wanted = crate::e2e::ENABLED && std::env::var_os(SYNTHETIC_INPUT_ENV).is_some();
    wanted.then_some(SyntheticInput {
        sample_rate: 48_000,
        channels: 1,
        frames: 480,
        value: 0.25,
        lose_after: None,
    })
}

/// What a take changed around it, undone when it ends.
#[derive(Debug, Clone, Copy, Default)]
struct RunRestore {
    /// Loop was on before the take.
    looping: bool,
}

/// The open recorder (at most one, while the Voiceover panel is open).
#[derive(Default)]
pub struct RecorderSlot {
    recorder: Mutex<Option<Recorder>>,
    /// Set while a take runs. A separate lock: the recorder thread's device-lost path takes it
    /// while a command may hold `recorder` waiting for that thread.
    run: Mutex<Option<RunRestore>>,
}

impl std::fmt::Debug for RecorderSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecorderSlot").finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn recorder_error(err: RecorderError) -> IpcError {
    match err {
        RecorderError::Closed => IpcError::Unavailable("the recorder is closed".into()),
        RecorderError::Busy => IpcError::Busy("already recording".into()),
        RecorderError::NotRecording => IpcError::Unavailable("not recording".into()),
        RecorderError::Io(err) => IpcError::io(&err),
    }
}

fn open_error(err: OpenError) -> IpcError {
    match err {
        OpenError::Blocked(message) => IpcError::MicrophoneBlocked(message),
        other => IpcError::Unavailable(other.to_string()),
    }
}

/// The input devices, the default first (`listAudioInputs`). Blocking: call off the main thread.
pub fn list_inputs() -> Result<Vec<AudioInput>, IpcError> {
    if synthetic_input().is_some() {
        return Ok(vec![AudioInput {
            id: SYNTHETIC_ID.into(),
            name: "Synthetic input".into(),
            is_default: true,
            channels: 1,
        }]);
    }
    let devices = record::list_inputs().map_err(IpcError::Unavailable)?;
    Ok(devices
        .into_iter()
        .map(|device| AudioInput {
            id: device.id,
            name: device.name,
            is_default: device.is_default,
            channels: device.channels,
        })
        .collect())
}

/// The transport of the preview, if there is one.
fn playback(app: &AppHandle) -> Option<Arc<Playback>> {
    let state = app.state::<AppState>();
    state
        .preview
        .as_ref()
        .filter(|preview| preview.is_available())
        .map(|preview| Arc::clone(preview.playback()))
}

fn emit_status(app: &AppHandle, status: RecorderStatus) {
    if let Err(err) = status.emit(app) {
        tracing::warn!(%err, "cannot emit recorder-status");
    }
}

impl RecorderSlot {
    /// Opens `input` (`None` = the default) for the Voiceover panel, closing (and discarding the
    /// take of) a recorder that is open. Blocking: call off the main thread.
    pub fn open(
        &self,
        app: &AppHandle,
        input: Option<String>,
        channel: InputChannel,
    ) -> Result<RecorderInfo, IpcError> {
        self.close(app, false);
        let backend: Box<dyn InputBackend> = match synthetic_input() {
            Some(synthetic) => Box::new(synthetic),
            None => Box::new(CpalInput),
        };
        let sink_app = app.clone();
        let events = Box::new(move |event: RecorderEvent| on_event(&sink_app, event));
        let recorder =
            Recorder::open(backend, input, channel.into(), events).map_err(open_error)?;
        let info = RecorderInfo::from(recorder.info());
        tracing::info!(input = %info.name, rate = info.sample_rate, "recorder open");
        *lock(&self.recorder) = Some(recorder);
        Ok(info)
    }

    /// Closes the recorder (discarding an active take); idempotent. With `report`, a `closed`
    /// status is emitted.
    pub fn close(&self, app: &AppHandle, report: bool) {
        let recorder = lock(&self.recorder).take();
        if let Some(recorder) = recorder {
            if lock(&self.run).is_some() {
                let _ = recorder.discard();
                self.end_run(app);
            }
            // Dropping joins the thread and closes the device.
            drop(recorder);
        }
        if report {
            emit_status(
                app,
                RecorderStatus {
                    state: RecorderState::Closed,
                    peak: 0.0,
                    recorded: Time::ZERO,
                    problem: None,
                },
            );
        }
    }

    /// Starts a take, then plays the timeline from the playhead (see the module docs).
    pub fn start(&self, app: &AppHandle, timeline_sound: bool) -> Result<(), IpcError> {
        let guard = lock(&self.recorder);
        let recorder = guard
            .as_ref()
            .filter(|recorder| recorder.is_open())
            .ok_or_else(|| IpcError::Unavailable("no recorder is open".into()))?;
        if lock(&self.run).is_some() {
            return Err(IpcError::Busy("already recording".into()));
        }
        let dir = Locations::of(app)?.dir();
        let path = reserve_path(&dir, &format!("Voiceover {}", local_timestamp()), "wav")
            .map_err(|err| IpcError::io(&err))?;

        let playback = playback(app);
        let mut restore = RunRestore::default();
        let playhead = match &playback {
            Some(playback) => {
                playback.pause();
                if playback.status().target != PlaybackTarget::Timeline {
                    let _ = playback.set_target(PlaybackTarget::Timeline);
                }
                restore.looping = playback.status().looping;
                if restore.looping {
                    playback.set_loop(false);
                }
                playback.audio().set_output_muted(!timeline_sound);
                playback.status().time
            }
            None => Time::ZERO,
        };
        let clock: record::ClockProbe = match playback.clone() {
            Some(playback) => Box::new(move || playback.audio().audible().map(|a| a.time)),
            None => Box::new(|| None),
        };
        *lock(&self.run) = Some(restore);
        let started = recorder.start(StartTake {
            path: path.clone(),
            playhead,
            clock,
        });
        if let Err(err) = started {
            drop(guard);
            self.end_run(app);
            record::remove_take(&path);
            return Err(recorder_error(err));
        }
        // Writing runs before the timeline plays, so file sample 0 precedes the first audible
        // timeline sample (§5.5.3).
        if let Some(playback) = &playback {
            playback.toggle();
        }
        Ok(())
    }

    /// Ends the take, pauses playback and starts the job that adds it. Returns the job.
    pub fn stop(&self, app: &AppHandle) -> Result<JobId, IpcError> {
        let take = {
            let guard = lock(&self.recorder);
            let recorder = guard
                .as_ref()
                .ok_or_else(|| IpcError::Unavailable("no recorder is open".into()))?;
            recorder.stop().map_err(recorder_error)?
        };
        self.end_run(app);
        Ok(start_add_for(app, take))
    }

    /// Ends the take, pauses playback and deletes the file.
    pub fn discard(&self, app: &AppHandle) -> Result<(), IpcError> {
        {
            let guard = lock(&self.recorder);
            let recorder = guard
                .as_ref()
                .ok_or_else(|| IpcError::Unavailable("no recorder is open".into()))?;
            recorder.discard().map_err(recorder_error)?;
        }
        self.end_run(app);
        Ok(())
    }

    /// Undoes what [`Self::start`] changed around the take: pauses, plays the output again,
    /// restores loop.
    fn end_run(&self, app: &AppHandle) {
        let Some(restore) = lock(&self.run).take() else {
            return;
        };
        if let Some(playback) = playback(app) {
            playback.pause();
            playback.audio().set_output_muted(false);
            if restore.looping {
                playback.set_loop(true);
            }
        }
    }
}

/// Recorder events (recorder thread): `recorder-status`; a take ended by a lost device is kept.
fn on_event(app: &AppHandle, event: RecorderEvent) {
    match event {
        RecorderEvent::Status(status) => emit_status(app, RecorderStatus::from(status)),
        RecorderEvent::TakeEnded(take) => {
            let state = app.state::<AppState>();
            state.recorder.end_run(app);
            start_add_for(app, take);
        }
    }
}

fn start_add_for(app: &AppHandle, take: Take) -> JobId {
    let state = app.state::<AppState>();
    let latency = state.preferences().get().recording_latency;
    start_add(&state.jobs, take, latency)
}

/// `Voiceover N`: one more than the tracks already named `Voiceover ...`.
fn voiceover_name(project: &Project) -> String {
    let taken = project
        .tracks
        .iter()
        .filter(|track| track.name.starts_with("Voiceover"))
        .count();
    format!("Voiceover {}", taken + 1)
}

/// Starts the job that probes `take` and adds it with `AddVoiceover` (one undo step) at its
/// placement with the latency correction `latency`. A take that cannot be added stays on disk
/// (logged) so nothing recorded is lost.
pub fn start_add(jobs: &JobManager, take: Take, latency: Time) -> JobId {
    jobs.start(JobStage::Probing, Priority::Interactive, move |ctx| {
        let path = take.path.clone();
        let failed = |message: String| {
            tracing::warn!(path = %path.display(), %message, "the take was not added");
            Err(IpcError::Internal(message))
        };
        let (fingerprint, probed) = match probe_file(&take.path, &ctx) {
            FileResult::Probed {
                fingerprint,
                probed,
            } => (fingerprint, probed),
            FileResult::Failed(err) => {
                return ctx.finish(failed(format!("cannot probe the take: {err}")));
            }
            FileResult::Cancelled => {
                return ctx.finish(Err(IpcError::Cancelled("cancelled".into())));
            }
        };
        let asset = MediaAsset {
            id: MediaId::new(),
            kind: probed.kind,
            path: MediaPath::absolute(take.path.to_string_lossy()),
            fingerprint,
            info: probed.info,
        };
        if let Err(problem) = validate_asset(&asset) {
            return ctx.finish(failed(format!("invalid take: {problem}")));
        }
        let (start, source_in) = take.placement(latency);
        let duration = asset.info.duration.unwrap_or(Time::ZERO);
        // A take shorter than its pre-roll: keep it from its start instead of failing.
        let (start, source_in) = if source_in >= duration {
            (start, Time::ZERO)
        } else {
            (start, source_in)
        };
        tracing::info!(?start, ?source_in, frames = take.frames, "placing the take");
        let id = asset.id;
        let added = edit_when_idle(&ctx, |doc| {
            let name = voiceover_name(doc.project());
            doc.execute(Box::new(AddVoiceover::new(
                asset.clone(),
                start,
                source_in,
                name,
            )))?;
            Ok(((), true))
        });
        match added {
            Ok(Some(())) => {
                ctx.host().media_added(vec![id]);
                ctx.finish(Ok(()));
            }
            Ok(None) => ctx.finish(Err(IpcError::Cancelled("cancelled".into()))),
            Err(err) => ctx.finish(failed(format!("cannot add the take: {err}"))),
        }
    })
}

impl From<record::RecorderStatus> for RecorderStatus {
    fn from(status: record::RecorderStatus) -> Self {
        Self {
            state: match status.state {
                record::RecorderState::Monitoring => RecorderState::Monitoring,
                record::RecorderState::Recording => RecorderState::Recording,
                record::RecorderState::Closed => RecorderState::Closed,
            },
            peak: status.peak,
            recorded: status.recorded,
            problem: status.problem.map(|problem| match problem {
                record::RecorderProblem::DeviceLost => RecorderProblem::DeviceLost,
                record::RecorderProblem::WriteFailed => RecorderProblem::WriteFailed,
                record::RecorderProblem::DroppedAudio => RecorderProblem::DroppedAudio,
            }),
        }
    }
}

/// The local date and time as `YYYY-MM-DD HH-MM-SS` (for file names). Windows: the system's
/// local time; elsewhere UTC.
fn local_timestamp() -> String {
    #[cfg(windows)]
    {
        // SAFETY: fills and returns a plain struct; no pointers are kept.
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        format!(
            "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        )
    }
    #[cfg(not(windows))]
    {
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        utc_timestamp(seconds)
    }
}

/// `seconds` since the Unix epoch as `YYYY-MM-DD HH-MM-SS` (UTC).
#[cfg_attr(windows, allow(dead_code))]
fn utc_timestamp(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}-{:02}-{:02}",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use app_core::FLICKS_PER_SECOND;

    use super::*;
    use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

    #[test]
    fn utc_timestamps_are_civil_dates() {
        assert_eq!(utc_timestamp(0), "1970-01-01 00-00-00");
        assert_eq!(utc_timestamp(1_795_000_000), "2026-11-18 11-06-40");
        assert_eq!(utc_timestamp(951_782_400), "2000-02-29 00-00-00");
    }

    #[test]
    fn voiceover_tracks_are_numbered() {
        let mut project = Project::new("vo");
        assert_eq!(voiceover_name(&project), "Voiceover 1");
        project.tracks.push(app_core::Track::new(
            app_core::TrackKind::Audio,
            "Voiceover 1",
        ));
        assert_eq!(voiceover_name(&project), "Voiceover 2");
    }

    /// A real take from the synthetic input, added by the job: one undo step with a new track
    /// and a clip at the placement.
    #[test]
    fn a_stopped_take_lands_on_a_new_track_at_its_placement() {
        let events = Arc::new(Mutex::new(0usize));
        let counter = Arc::clone(&events);
        let recorder = Recorder::open(
            Box::new(SyntheticInput {
                sample_rate: 48_000,
                channels: 1,
                frames: 480,
                value: 0.5,
                lose_after: None,
            }),
            None,
            engine::audio::record::InputChannel::Mix,
            Box::new(move |_| *counter.lock().unwrap() += 1),
        )
        .unwrap();
        let dir = std::env::temp_dir().join(format!("cutframe-vo-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = reserve_path(&dir, "Voiceover test", "wav").unwrap();
        let playhead = Time::from_seconds(4);
        recorder
            .start(StartTake {
                path: path.clone(),
                playhead,
                clock: Box::new(|| None),
            })
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400));
        let mut take = recorder.stop().unwrap();
        assert_eq!(take.path, path);
        // As if the timeline became audible 100 ms after the file's first sample.
        take.first_reading = Some((playhead, take.c0 + 100_000_000));

        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host.clone(), 1);
        let id = start_add(&jobs, take, Time::ZERO);
        assert_eq!(wait_finished(&rx), id);
        assert!(
            host.events()
                .iter()
                .any(|e| matches!(e, Recorded::Finished(f) if f.job_id == id && f.result.is_ok()))
        );
        let doc = host.document.lock().unwrap();
        assert_eq!(
            doc.undo_label(),
            Some(app_core::command::HistoryLabel::RecordVoiceover)
        );
        let track = doc
            .project()
            .tracks
            .iter()
            .find(|t| t.name == "Voiceover 1")
            .expect("a new track");
        let clip = &track.clips[0];
        assert_eq!(clip.start, playhead);
        let app_core::ClipSource::Media { source_in, .. } = clip.source else {
            panic!("a media clip")
        };
        assert_eq!(source_in, Time(FLICKS_PER_SECOND / 10));
        assert!(*events.lock().unwrap() > 0, "statuses were reported");
        drop(doc);
        let _ = std::fs::remove_dir_all(PathBuf::from(&dir));
    }
}
