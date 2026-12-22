//! Voiceover recording in the shell (design `audio-basics.md` §4, §5.5, F2.78): the recorder
//! slot behind the `openRecorder` ... `discardRecording` commands, the transport around a take,
//! `recorder-status`, and the job that adds a finished take with `AddVoiceover`.
//!
//! - A take plays the timeline from the playhead (paused first if playing, the timeline as the
//!   target, loop off for the run and restored afterwards); with the timeline sound off the
//!   audio engine's output is silenced for the run. With `play_timeline` off
//!   (`audio-polish.md` §5.4) the transport is paused and stays paused, and the take goes at the
//!   playhead.
//! - The take is written next to the project (`<project> audio/Voiceover <date time>.wav`), or
//!   to `Music/Cutframe` for a project never saved (`generated_media`).
//! - `stopRecording` and a lost device both end in [`start_add`]: place the take with
//!   [`align_take`] and the latency preference; when the input and output clocks drifted apart by
//!   1 ms or more, resample the WAV to the timeline's pace (`aligningTake`, `audio-polish.md`
//!   §5.5); probe it; `AddVoiceover` on a new "Voiceover N" track (one undo step).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use app_core::command::AddVoiceover;
use app_core::media::{MediaAsset, MediaPath, validate_asset};
use app_core::{ClipId, MediaId, Project, Time};
use engine::audio::record::drift::{Alignment, align_take, drift_report, resample_take};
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
    AudioInput, InputChannel, JobId, JobKind, JobStage, RecorderInfo, RecorderProblem,
    RecorderState,
};
use crate::jobs::{HoldReason, JobManager, JobRequest, edit_when_idle, file_label};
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
#[derive(Debug, Clone, Default)]
struct RunRestore {
    /// Loop was on before the take.
    looping: bool,
    /// The take played the timeline (and may have muted it).
    played: bool,
    /// The timeline the take belongs to: the path of the compound open at its start.
    path: Vec<ClipId>,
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

    /// Starts a take, then plays the timeline from the playhead unless `play_timeline` is off
    /// (see the module docs).
    pub fn start(
        &self,
        app: &AppHandle,
        timeline_sound: bool,
        play_timeline: bool,
    ) -> Result<(), IpcError> {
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
        let mut restore = RunRestore {
            looping: false,
            played: play_timeline,
            path: app.state::<AppState>().open_timeline().path,
        };
        let playhead = match &playback {
            Some(playback) if !play_timeline => {
                playback.pause();
                playback.status().time
            }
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
        let clock: Option<record::ClockProbe> = match playback.clone() {
            Some(playback) if play_timeline => Some(Box::new(move || {
                playback
                    .audio()
                    .audible_now()
                    .map(|(audible, nanos)| (audible.time, nanos))
            })),
            _ => None,
        };
        *lock(&self.run) = Some(restore);
        let state = app.state::<AppState>();
        state.jobs.hold(HoldReason::Recording, true);
        let started = recorder.start(StartTake {
            path: path.clone(),
            playhead,
            play: play_timeline,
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
        if let Some(playback) = playback.as_ref().filter(|_| play_timeline) {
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
        let path = self.end_run(app);
        Ok(start_add_for(app, take, path))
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

    /// Undoes what [`Self::start`] changed around a take that played: pauses, plays the output
    /// again, restores loop. A take without playback changed nothing. Returns the timeline the
    /// take belongs to.
    fn end_run(&self, app: &AppHandle) -> Vec<ClipId> {
        let restore = lock(&self.run).take().unwrap_or_default();
        let state = app.state::<AppState>();
        state.jobs.hold(HoldReason::Recording, false);
        if !restore.played {
            return restore.path;
        }
        if let Some(playback) = playback(app) {
            playback.pause();
            playback.audio().set_output_muted(false);
            if restore.looping {
                playback.set_loop(true);
            }
        }
        restore.path
    }
}

/// Recorder events (recorder thread): `recorder-status`; a take ended by a lost device is kept.
fn on_event(app: &AppHandle, event: RecorderEvent) {
    match event {
        RecorderEvent::Status(status) => emit_status(app, RecorderStatus::from(status)),
        RecorderEvent::TakeEnded(take) => {
            let state = app.state::<AppState>();
            let path = state.recorder.end_run(app);
            start_add_for(app, *take, path);
        }
    }
}

fn start_add_for(app: &AppHandle, take: Take, path: Vec<ClipId>) -> JobId {
    let state = app.state::<AppState>();
    let latency = state.preferences().get().recording_latency;
    start_add(&state.jobs, take, latency, path)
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

/// Starts the job that aligns `take` (with the latency correction `latency`), resamples it when
/// its clocks drifted (stage `aligningTake`), probes it (stage `probing`) and adds it with
/// `AddVoiceover` (one undo step) to the timeline `path` leads to (the compound open at its
/// start; empty = the main timeline). A take that cannot be added stays on disk (logged) so nothing
/// recorded is lost; a failed resampling keeps the original file and places it as it is.
pub fn start_add(jobs: &JobManager, take: Take, latency: Time, timeline: Vec<ClipId>) -> JobId {
    let job =
        JobRequest::new(JobKind::Voiceover, JobStage::Probing).subject(file_label(&take.path));
    jobs.start(job, move |ctx| {
        let path = take.path.clone();
        let failed = |message: String| {
            tracing::warn!(path = %path.display(), %message, "the take was not added");
            Err(IpcError::Internal(message))
        };
        let Alignment {
            start,
            source_in,
            ratio,
        } = align_take(&take, latency);
        let report = drift_report(&take);
        tracing::info!(
            played = take.played,
            drift_ppm = ?report.ppm,
            input_span_s = report.input_span_s,
            output_span_s = report.output_span_s,
            input_rms_ns = ?report.input_rms_ns,
            output_rms_ms = ?report.output_rms_ms,
            corrected = ratio.is_some(),
            "aligning the take"
        );
        if let Some(ratio) = ratio {
            ctx.set_stage(JobStage::AligningTake);
            let resampled = resample_take(
                &take.path,
                ratio,
                &mut |done, total| {
                    ctx.set_progress(
                        usize::try_from(done).unwrap_or(usize::MAX),
                        usize::try_from(total).unwrap_or(usize::MAX),
                    );
                },
                ctx.cancel_flag(),
            );
            match resampled {
                Ok(frames) => tracing::info!(frames, "the take was resampled"),
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {
                    return ctx.finish(Err(IpcError::Cancelled("cancelled".into())));
                }
                Err(err) => tracing::warn!(%err, "cannot resample the take; adding it as it is"),
            }
            ctx.set_stage(JobStage::Probing);
        }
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
            doc.at_path(&timeline, |doc| {
                let name = voiceover_name(doc.project());
                doc.execute(Box::new(AddVoiceover::new(
                    asset.clone(),
                    start,
                    source_in,
                    name,
                )))
            })?;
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
                play: true,
                clock: None,
            })
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400));
        let mut take = recorder.stop().unwrap();
        assert_eq!(take.path, path);
        // As if the timeline became audible 100 ms after the file's first sample.
        take.output
            .add((take.c0 + 100_000_000) as f64, playhead.flicks() as f64);

        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host.clone(), 1);
        let id = start_add(&jobs, take, Time::ZERO, Vec::new());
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

    /// The take's clip after the add job: (start, source_in, duration), and the file's frames
    /// (from the probed duration).
    fn add_and_place(take: Take) -> (Time, Time, Time, i64) {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host.clone(), 1);
        let id = start_add(&jobs, take, Time::ZERO, Vec::new());
        assert_eq!(wait_finished(&rx), id);
        let doc = host.document.lock().unwrap();
        let track = doc
            .project()
            .tracks
            .iter()
            .find(|t| t.name == "Voiceover 1")
            .expect("a new track");
        let clip = &track.clips[0];
        let app_core::ClipSource::Media {
            media, source_in, ..
        } = clip.source
        else {
            panic!("a media clip")
        };
        let duration = doc
            .project()
            .media_asset(media)
            .unwrap()
            .info
            .duration
            .unwrap();
        let frames = engine::audio::samples_before(duration, 48_000);
        (clip.start, source_in, clip.duration, frames)
    }

    /// A 12 s take written directly, with fitted clocks: the input runs `ppm` fast, the file
    /// starts 250 ms before the playhead (10 s) is audible.
    fn drifting_take(dir: &std::path::Path, ppm: f64, played: bool) -> Take {
        let path = reserve_path(dir, "Voiceover drift", "wav").unwrap();
        let rate = 48_000u32;
        let frames = 12 * u64::from(rate);
        let mut writer = engine::audio::wav::WavWriter::float_mono(&path, rate).unwrap();
        writer.write(&vec![0.25; frames as usize]).unwrap();
        writer.finalize().unwrap();
        let c0 = 1e12;
        let ns_per_sample = 1e9 / (f64::from(rate) * (1.0 + ppm * 1e-6));
        let mut input = engine::audio::record::drift::LineFit::new(1e9 / f64::from(rate));
        for s in (0..frames).step_by(512) {
            input.add(s as f64, c0 + s as f64 * ns_per_sample);
        }
        let flicks_per_ns = FLICKS_PER_SECOND as f64 / 1e9;
        let playhead = Time::from_seconds(10);
        let mut output = engine::audio::record::drift::LineFit::new(flicks_per_ns);
        let mut n = c0 + 250e6;
        while n < c0 + 12e9 {
            let t = playhead.flicks() as f64 + (n - c0 - 250e6) * flicks_per_ns;
            output.add(n, t);
            n += 5e6;
        }
        Take {
            path,
            sample_rate: rate,
            frames,
            c0: c0 as u64,
            start_nanos: c0 as u64,
            playhead,
            played,
            input,
            output,
        }
    }

    #[test]
    fn a_take_lands_in_the_compound_it_was_recorded_in() {
        let dir = tempfile::tempdir().unwrap();
        let (host, rx) = FakeHost::new();
        let mut project = Project::new("vo");
        let black = app_core::Rgba8::BLACK;
        let picture = app_core::Clip::color("C", Time::ZERO, Time::from_seconds(30), black);
        let id = picture.id;
        project.tracks[0].clips.push(picture);
        *host.document.lock().unwrap() = app_core::Document::new(project);
        let path = host.inside_compound(vec![id]).path;
        let jobs = JobManager::with_workers(host.clone(), 1);
        let take = drifting_take(dir.path(), 0.0, false);
        let job = start_add(&jobs, take, Time::ZERO, path.clone());
        assert_eq!(wait_finished(&rx), job);
        let doc = host.document.lock().unwrap();
        let named = |tracks: &[app_core::Track]| tracks.iter().any(|t| t.name == "Voiceover 1");
        assert!(doc.open_path().is_empty());
        assert!(!named(&doc.root().tracks));
        assert!(named(&doc.root().nested_timeline(&path).unwrap().tracks));
        assert_eq!(doc.root().media.len(), 1);
    }

    /// A 500 ppm drift over 12 s (6 ms) is resampled away: the file gets the timeline's pace.
    #[test]
    fn a_drifting_take_is_resampled_before_it_is_added() {
        let dir = std::env::temp_dir().join(format!("cutframe-vo-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let (start, source_in, _, frames) = add_and_place(drifting_take(&dir, 500.0, true));
        // The input ran fast: 12 s of timeline are 12 x 48,000 x (1 - 500 ppm) samples less.
        let expected = (12.0_f64 * 48_000.0 / (1.0 + 500e-6)).round() as i64;
        assert_eq!(frames, expected);
        assert_eq!(start, Time::from_seconds(10));
        assert_eq!(source_in, engine::audio::sample_offset(12_000, 48_000));
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(leftovers.len(), 1, "no temporary file: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A take that did not play the timeline goes at the playhead from its first sample and is
    /// never resampled.
    #[test]
    fn a_take_without_playback_lands_at_the_playhead() {
        let dir = std::env::temp_dir().join(format!("cutframe-vo-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let (start, source_in, duration, frames) = add_and_place(drifting_take(&dir, 500.0, false));
        assert_eq!((start, source_in), (Time::from_seconds(10), Time::ZERO));
        assert_eq!(frames, 12 * 48_000);
        assert_eq!(duration, Time::from_seconds(12));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
