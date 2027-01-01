use serde::{Deserialize, Serialize};
use tauri_specta::Event;

use app_core::{FrameRate, ProjectId, Time};
use engine::playback::TransportStatus;
use engine::transport::PlayState;

use super::IpcError;
use super::types::{
    AppInfo, CoverSuggestion, CutoutStates, ExportCapabilities, ExportOutcome, JobId, JobList,
    JobStage, LiveLoudness, LoudnessMeasurement, MediaFileResult, PlaybackTarget, PreviewBox,
    PreviewHandles, PreviewLayer, PreviewMask, PreviewPointerKind, ProjectState, ProxyStates,
    RecorderProblem, RecorderState, RenderCacheView, StereoLevel, TrackLevel, TransportStateView,
};

/// The session's encoder probe finished (once per session, after the first
/// `getExportCapabilities`). Replaces what `getExportCapabilities` returned; `probed` is `true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
pub struct ExportCapabilitiesChanged(pub ExportCapabilities);

/// Emitted after every change to the project (edit, undo, redo, new, open, save).
/// The UI keeps the payload with the highest `revision` and drops older ones.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, Event)]
pub struct ProjectChanged(pub ProjectState);

/// An edit met footage whose frame rate does not suit the project's (design `project-lifecycle.md`
/// §12), emitted right after its `project-changed`: at most once per footage rate and open project,
/// and whenever the project took the rate of its first footage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct FrameRateNotice {
    pub project: ProjectId,
    /// The project's rate after the edit.
    pub project_rate: FrameRate,
    /// The edit set it to match the first footage; one undo takes both back.
    pub matched: bool,
    /// New footage that does not suit it: offer `setProjectSettings` with this rate. Set with `matched` too
    /// when several files were added.
    pub footage_rate: Option<FrameRate>,
}

/// How an export ended, emitted once just before the export's `job-finished`. Not emitted for a
/// cancelled export (its `job-finished` carries `cancelled`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    pub job_id: JobId,
    pub outcome: ExportOutcome,
}

/// A `measureLoudness` job finished successfully, emitted once just before its `job-finished`
/// `Ok` (audio-polish.md §4.3).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct LoudnessReport {
    pub job_id: JobId,
    pub measurement: LoudnessMeasurement,
}

/// What `normalizeLoudness`, `normalizeClips` or `reduceNoise` did, emitted once just before its
/// `job-finished` `Ok` (pro-audio.md §5).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct SoundJobReport {
    pub job_id: JobId,
    /// Clips that were edited; for the whole timeline 1 when the master volume changed, else 0.
    pub changed: u32,
    /// Clips left alone: nothing to measure (silence, no pause to learn the noise from), or
    /// deleted or locked meanwhile.
    pub skipped: u32,
    /// Edited clips whose volume is at the top of its range: they may be quieter than the target.
    pub limited: u32,
    /// `normalizeLoudness`: the loudness reached, LUFS; `None` for a silent timeline.
    pub integrated: Option<f32>,
}

/// A transcription finished successfully, emitted once just before its `job-finished` `Ok`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionReport {
    pub job_id: JobId,
    /// The new caption track; `None` when nothing was recognised (no track added).
    pub track: Option<app_core::TrackId>,
    pub captions: u32,
    /// The language whisper used (a code, data not UI text), e.g. `"pl"`.
    pub language: String,
}

/// A silence analysis finished successfully, emitted once just before its `job-finished` `Ok`
/// (design `speech-tools.md` §5). `detectSilences` answers from now on.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct SilenceAnalysisReport {
    pub job_id: JobId,
    pub track: app_core::TrackId,
    /// A threshold between the track's noise and its speech, in whole dBFS.
    pub suggested_threshold_db: f32,
}

/// A project was collected into a folder (`startArchive`), emitted once just before its
/// `job-finished` `Ok` (design `versions-archive.md` §4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveReport {
    pub job_id: JobId,
    /// The collected project file; `revealExportedFile` accepts it.
    pub path: String,
    /// File names of media and LUTs that could not be found, so they are not in the folder.
    pub missing: Vec<String>,
}

/// A beat detection finished successfully, emitted once just before its `job-finished` `Ok`
/// (design `beats.md` §6).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct BeatDetectionReport {
    pub job_id: JobId,
    pub clip: app_core::ClipId,
    /// The beat markers written; 0 = no steady beat, nothing changed.
    pub beats: u32,
    /// Beats per minute; `None` with fewer than two beats.
    pub bpm: Option<f32>,
}

/// Clips were compared by their sound, emitted once just before the job's `job-finished` `Ok`
/// (design `audio-sync.md` §5). Nothing changed when all that matched were in sync already.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct AudioSyncReport {
    pub job_id: JobId,
    /// Clips whose sound was found in one that stayed; they are in sync now.
    pub synced: Vec<app_core::ClipId>,
    /// Clips without a match; they stay where they were.
    pub unmatched: Vec<app_core::ClipId>,
    /// How many of `synced` lost their beginning, which would lie before the timeline's start.
    pub trimmed: u32,
    /// The most any of `synced` is off at the ends of what it shares, because the clocks of the
    /// two devices differ.
    pub drift: app_core::Time,
}

/// Titles or captions were read aloud, emitted once just before the job's `job-finished` `Ok`
/// (design `speech-tools.md` §5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct TextToSpeechReport {
    pub job_id: JobId,
    /// The new audio clips, in time order.
    pub clips: Vec<app_core::ClipId>,
    /// Texts that were blank, or deleted meanwhile.
    pub skipped: u32,
    /// New clips that still sound when the next one starts: a faster rate may help.
    pub overlapping: u32,
}

/// A face blur finished successfully, emitted once just before its `job-finished` `Ok`
/// (design `face-tracking.md` §4.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct FaceBlurReport {
    pub job_id: JobId,
    pub clip: app_core::ClipId,
    /// The `privacy-blur` instances added, in stack order; empty when no face was found (nothing
    /// was applied).
    pub effects: Vec<app_core::effects::EffectInstanceId>,
    /// Faces found but not blurred because of the cap of 8 per run.
    pub skipped: u32,
}

/// The faces of a clip were found (`startFindFaces`), emitted once just before the job's
/// `job-finished` `Ok` (design `region-tracking.md` §14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct FacesFoundReport {
    pub job_id: JobId,
    pub clip: app_core::ClipId,
    /// The stored regions (kind `face`) of the faces found in the clip, new ones and those stored
    /// before; empty when no face was found.
    pub faces: Vec<app_core::tracking::TrackedRegionId>,
    /// How many of them are new.
    pub added: u32,
    /// Faces left out: more than 64 in the clip, or the project is full.
    pub skipped: u32,
    /// Times a face's track was cut because two faces met: the same person then has several
    /// entries, and each must be chosen.
    pub meetings: u32,
}

/// An object tracking run ended successfully (also with nothing stored), emitted once just before
/// its `job-finished` `Ok` (design `region-tracking.md` §4.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct ObjectTrackingReport {
    pub job_id: JobId,
    pub clip: app_core::ClipId,
    /// The stored region; `None` with `failure` set.
    pub region: Option<app_core::tracking::TrackedRegionId>,
    /// Timeline span of `clip` the region covers (flicks), when stored.
    pub covered_start: Option<app_core::Time>,
    pub covered_end: Option<app_core::Time>,
    /// The object was lost before at least one end of the clip.
    pub partial: bool,
    pub failure: Option<super::types::TrackingFailure>,
}

/// An object was taken out of a clip's video, emitted once just before the job's `job-finished` `Ok`
/// (design `object-removal.md` §7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct ObjectRemovalReport {
    pub job_id: JobId,
    pub clip: app_core::ClipId,
    /// The stored removal, which the clip shows now.
    pub removal: app_core::ObjectRemovalId,
    /// The part of the new picture that no frame of the video shows and that was made up, 0..=1.
    pub made_up: f32,
}

/// The content index of one medium is done, or it was found unreadable (design `content-search.md`
/// §6): a search may find more now, and `getContentSearchStatus` counts it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct ContentIndexChanged {
    pub job_id: JobId,
    pub media: app_core::MediaId,
}

/// A clip was looked through for scene cuts, emitted once just before the job's `job-finished` `Ok`
/// (design `motion-analysis.md` §8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct SceneDetectionReport {
    pub job_id: JobId,
    pub clip: app_core::ClipId,
    /// Splits made; 0 when the video has one scene (nothing was changed).
    pub cuts: u32,
}

/// A clip was stabilised, emitted once just before the job's `job-finished` `Ok` (design
/// `motion-analysis.md` §8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct StabilizationReport {
    pub job_id: JobId,
    pub clip: app_core::ClipId,
    /// How much the picture is enlarged to hide its moving borders; 1 when it was steady already.
    pub zoom: f32,
}

/// Frames that make a good cover were looked for (`suggestCovers`), emitted once just before the
/// job's `job-finished` `Ok` (design `auto-enhance-cover.md` §3). The picture of `covers[i]` is
/// `media://cover-suggestion/<jobId>/<i>` until the next search finishes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct CoverSuggestionReport {
    pub job_id: JobId,
    /// Best first, at most three; empty when every frame is black, empty or blurred.
    pub covers: Vec<CoverSuggestion>,
}

/// Clips were reframed for the canvas, emitted once just before the job's `job-finished` `Ok`
/// (design `motion-analysis.md` §8). Every clip of the request is in `reframed` or `unchanged`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct AutoReframeReport {
    pub job_id: JobId,
    pub reframed: Vec<app_core::ClipId>,
    /// Those of `reframed` in which nobody was found: they fill the canvas, centred.
    pub without_subject: Vec<app_core::ClipId>,
    /// Clips whose picture has the ratio of the canvas already.
    pub unchanged: Vec<app_core::ClipId>,
}

/// Highlights were added to the timeline, emitted once just before the job's `job-finished` `Ok`
/// (design `auto-highlights-edit.md` §7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct HighlightsAddedReport {
    pub job_id: JobId,
    /// The new picture clips, one per range in the order of the request.
    pub clips: Vec<app_core::ClipId>,
    /// Those of `clips` moved to 9:16 in which nobody was found: they fill the canvas, centred.
    pub without_subject: Vec<app_core::ClipId>,
}

/// The local MCP bridge started, stopped or failed (design `mcp-server.md` §6.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
pub struct McpStatusChanged(pub super::types::McpStatus);

/// The user tried to close the main window while the project has unsaved changes or an export
/// runs. The close was stopped: ask (Save / Don't save / Cancel; "An export is running. Cancel it
/// and quit?"), cancel the export with `cancelJob` and wait for its `jobFinished` (at most 2 s),
/// then call `confirmClose` to close, or do nothing to stay open. A clean project with no export
/// closes without this event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct QuitRequested {
    /// The project has unsaved changes.
    pub unsaved: bool,
    /// An export is running.
    pub exporting: bool,
}

/// Progress of a running job, at most 10 Hz per job, only when it moved. Never emitted after the
/// job's `job-finished`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct JobProgress {
    pub job_id: JobId,
    pub stage: JobStage,
    /// 0..=1, `None` while the amount of work is not known yet (e.g. folders being listed).
    pub progress: Option<f32>,
}

/// The list of jobs changed: one was added, removed, or changed its state or stage. Carries the
/// whole list, at most 10 Hz. Progress alone does not send it (`job-progress` does). Drop a list
/// whose `revision` is older than the one shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, Event)]
pub struct JobsChanged(pub JobList);

/// The proxy state of a media item changed, or the project's media did. Carries all media of the
/// project. Drop one whose `revision` is older than the one shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
pub struct ProxyStatesChanged(pub ProxyStates);

/// The cutout state of a clip changed. Carries all clips that need one. Drop one whose `revision` is
/// older than the one shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
pub struct CutoutStatesChanged(pub CutoutStates);

/// The heavy parts of the open timeline, or which of them are rendered, changed. Carries the whole
/// view and replaces the last one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
pub struct RenderCacheChanged(pub RenderCacheView);

/// How many visible video layers of the preview are drawn from proxies now; the "Proxy" badge
/// shows while it is not 0. 0 until the first event; sent only on change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
pub struct ProxyLayersChanged(pub u32);

/// The end of a job. After `cancel_job` the result is `{ Err: { kind: "cancelled" } }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct JobFinished {
    pub job_id: JobId,
    pub result: Result<(), IpcError>,
}

/// Per-file results of a media job (import), emitted just before its `job-finished`. Not emitted
/// for a cancelled job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct MediaJobReport {
    pub job_id: JobId,
    pub files: Vec<MediaFileResult>,
}
/// A second launch of the app passed a project path (e.g. a double-click in Explorer). The window
/// was already brought to the front. Open it like File → Open, after the unsaved-changes prompt;
/// ignore it while another file action or prompt is running.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct OpenFileRequested {
    /// Absolute path as given on the command line; not checked (opening reports errors).
    pub path: String,
}

/// The transport (playback.md §8): at most 60 Hz while playing, and once after every change
/// (play, pause, shuttle, seek, step, loop toggle, target change, end of playback, project
/// replaced), so the last state always arrives; a skim change sends none. Ignore a tick whose
/// `seek` is older than the generation the last `seek` or `stepFrames` returned.
/// `getPlayback` returns the same payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackTick {
    /// Timeline time of the frame on screen (its start) while playing; the playhead while
    /// paused. Media time while `target` is a media item. Never the skim time (`setSkim`).
    /// Between ticks the UI may extrapolate `time + elapsed x rate` for drawing.
    pub time: Time,
    pub state: TransportStateView,
    /// -8..=8 (1, 2, 4, 8 forward, negative reverse), 0 while paused.
    pub rate: i8,
    pub looping: bool,
    /// The newest seek generation the engine has applied.
    pub seek: u32,
    /// Frames dropped since the last play start (skipped or shown late).
    pub dropped_frames: u32,
    /// What plays (`setPlaybackTarget`).
    pub target: PlaybackTarget,
}

impl PlaybackTick {
    /// The tick of a session without a preview engine: paused at 0.
    pub const IDLE: Self = Self {
        time: Time::ZERO,
        state: TransportStateView::Paused,
        rate: 0,
        looping: false,
        seek: 0,
        dropped_frames: 0,
        target: PlaybackTarget::Timeline,
    };
}

impl From<TransportStatus> for PlaybackTick {
    fn from(status: TransportStatus) -> Self {
        Self {
            time: status.time,
            state: match status.state {
                PlayState::Paused => TransportStateView::Paused,
                PlayState::Prerolling | PlayState::Playing => TransportStateView::Playing,
            },
            rate: status.rate,
            looping: status.looping,
            seek: status.seek_gen,
            dropped_frames: status.dropped_frames,
            target: status.target.into(),
        }
    }
}

/// The layout of the paused frame on screen (preview-manipulation.md §4), for hit-testing and
/// drag math over the native preview: every coordinate is in preview-window pixels (physical,
/// origin at the top left of the `setPreviewRect` rectangle, `y` down; see `PreviewPoint`), for
/// the current render size, zoom, pan and window size. Emitted from the render thread only while
/// paused, after a present whose layout differs from the last one emitted (so at most once per
/// composite, and only on change), and once again after playback ends. Never during playback:
/// manipulate only while paused. `getPreviewLayout` returns the last one.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct PreviewLayout {
    /// Where the canvas is drawn; `canvasRect.width` window pixels are one canvas width (the
    /// unit of `VisualProps.position.x`), `canvasRect.height` one canvas height. Canvas pixel
    /// `cx` is at `canvasRect.x + cx x canvasRect.width / canvasWidth`.
    pub canvas_rect: PreviewBox,
    /// Bottom to top, as composited. Empty for a source preview and before the first frame.
    pub layers: Vec<PreviewLayer>,
    /// The clip with handles (exactly one selected clip with a layer at the frame, on an
    /// unlocked track) and its rotation handle; `None` otherwise.
    pub handles: Option<PreviewHandles>,
    /// The handles of the mask named by `setPreviewOverlay.mask`, when its clip has handles.
    pub mask: Option<PreviewMask>,
    /// The source-UV mapping of `setPreviewOverlay.region.clip` when it has an exposed layer at
    /// the frame (with or without handles); `None` otherwise.
    pub region: Option<super::types::PreviewRegion>,
    /// The boxes of `setPreviewOverlay.faces` in the picture at the frame, for clicks on them.
    pub faces: Vec<super::types::PreviewFace>,
}

impl From<&engine::render::PreviewLayout> for PreviewLayout {
    fn from(layout: &engine::render::PreviewLayout) -> Self {
        let [x, y, width, height] = layout.canvas_rect;
        Self {
            canvas_rect: PreviewBox {
                x,
                y,
                width,
                height,
            },
            layers: layout.layers.iter().map(PreviewLayer::from).collect(),
            handles: layout.handles.map(|handles| PreviewHandles {
                clip: handles.clip,
                rotate: handles.rotate.into(),
            }),
            mask: layout.mask.as_ref().map(PreviewMask::from),
            region: layout
                .region
                .as_ref()
                .map(super::types::PreviewRegion::from),
            faces: layout
                .faces
                .iter()
                .map(super::types::PreviewFace::from)
                .collect(),
        }
    }
}

/// Mouse input over the native preview window (ADR-0005 amendment 2026-12-15), Windows only:
/// never emitted on other platforms, where the DOM receives the input itself. One event per
/// Windows message, in order, not coalesced. While a button is held the shell captures the mouse,
/// so a drag keeps reporting outside the window until the last `up` or a `cancel`. Re-dispatch
/// each one as a DOM event on the preview slot. The preview window never takes keyboard focus.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct PreviewPointer {
    pub kind: PreviewPointerKind,
    /// Preview-window physical pixels, origin top left (the `preview-layout` space). Outside the
    /// window (negative or past the size) while the mouse is captured.
    pub x: i32,
    pub y: i32,
    /// The button that changed (`down`, `up`, `dblclick`): 0 left, 1 middle, 2 right (DOM
    /// `button`); 0 for the other kinds.
    pub button: u8,
    /// Buttons held after the message (DOM `buttons`): 1 left, 2 right, 4 middle.
    pub buttons: u8,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    /// `wheel` only, DOM sign and pixels: positive scrolls down; one notch (`WHEEL_DELTA` 120)
    /// is 100, as Chromium. 0 for the other kinds.
    pub delta_y: f64,
}

/// The GPU or the preview mode changed at runtime: the GPU was lost and the preview restarted
/// (`gpu.fallback` is `deviceLost`), or it gave up (`previewMode` is `unavailable`). Replaces the
/// `AppInfo` from `getAppInfo`. Rare.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, Event)]
pub struct AppInfoChanged(pub AppInfo);

/// Progress of the download that `installUpdate` started (F0.12). `downloading` comes at most
/// 10 Hz; each download ends with exactly one `ready` or `failed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum UpdateProgress {
    /// Byte counts are decimal strings (64-bit, ADR-0003 §3). `total` is `None` when the server
    /// does not send a length.
    Downloading {
        downloaded: String,
        total: Option<String>,
    },
    /// Downloaded and the signature verified: `restartApp` installs it and starts the new version.
    Ready,
    /// The download or the verification failed; `installUpdate` may be called again. `error.kind`
    /// is `unavailable` (network), `updateRejected` (bad signature or file) or `io`/`internal`.
    Failed { error: IpcError },
}

/// Peaks of what was audible since the previous event (audio-basics.md §4, F2.82), linear (1.0 =
/// 0 dBFS; above 1 the master clips). A track is listed when one of its voices played in the window; unlisted tracks are
/// silent (at most 32 tracks are metered). Emitted from the render thread at most 30 Hz while
/// playing at 1x, read against the audio clock so the meters move with what is heard; once with
/// zeros and no tracks when playback stops. Never while paused, scrubbing or shuttling. The UI
/// does peak hold and fall-off.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, specta::Type, Event)]
pub struct AudioLevels {
    /// After the master volume and the master limiter (audio-polish.md §5.1), before the final
    /// clamp: with the limiter on it stays at or below the −1 dBTP ceiling (sample peaks); above
    /// 1 only with the limiter off.
    pub master: StereoLevel,
    /// The limiter's largest gain reduction in the window, dB, >= 0 (0: none, or the limiter is
    /// off).
    pub reduction: f32,
    /// The newest loudness reading audible in the window (10 Hz, audio-polish.md §5.2.2);
    /// `None` when none became audible (keep the last one). The stop event carries `None`.
    pub loudness: Option<LiveLoudness>,
    pub tracks: Vec<TrackLevel>,
}

impl From<&engine::audio::MixLevels> for AudioLevels {
    fn from(levels: &engine::audio::MixLevels) -> Self {
        Self {
            master: StereoLevel {
                left: levels.master[0],
                right: levels.master[1],
            },
            reduction: levels.reduction,
            loudness: levels.loudness.map(Into::into),
            tracks: levels
                .tracks()
                .iter()
                .map(|&(track, peak)| TrackLevel { track, peak })
                .collect(),
        }
    }
}

/// The Voiceover panel's recorder (design `audio-basics.md` §4, F2.78). At most 30 Hz while the
/// recorder is open, and once on every state change (`openRecorder`, `startRecording`,
/// `stopRecording`, `discardRecording`). `closed` comes once when the recorder closes
/// (`closeRecorder`, or after the device was lost: then with `problem: deviceLost`, after the
/// kept take's job started).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct RecorderStatus {
    pub state: RecorderState,
    /// The input peak since the previous event: linear, mono, 1.0 = 0 dBFS.
    pub peak: f32,
    /// The length of the take so far; 0 while monitoring.
    pub recorded: Time,
    /// Sticky until the next take or `openRecorder`.
    pub problem: Option<RecorderProblem>,
}
