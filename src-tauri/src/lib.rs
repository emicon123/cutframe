//! Desktop shell: wires the engine and the project model to the UI through Tauri.

mod archive;
mod audio_sync;
mod auto_edit;
mod autosave;
mod beats;
#[cfg(test)]
mod bench;
mod captions;
#[cfg(test)]
mod compound_tests;
mod content_search;
mod cover_suggestion;
mod cutout;
mod derived;
mod e2e;
mod effects;
mod export;
mod extract_audio;
mod face_blur;
mod ffmpeg_check;
mod fonts;
mod generated_media;
mod highlights;
mod import;
mod ipc;
mod jobs;
mod launch;
mod logging;
mod loudness;
mod luts;
#[cfg(target_os = "macos")]
mod macos_menu;
mod mcp;
mod media_paths;
mod media_status;
mod model_files;
mod models;
mod moments;
mod motion_analysis;
mod object_removal;
mod object_tracking;
mod preferences;
mod presets;
mod preview;
mod previews;
mod project_file;
mod protocol;
mod recent;
mod recorder;
mod recovery;
mod relink;
mod silence;
mod smoke_test;
mod sound_jobs;
mod state;
mod tts;
mod updater;
mod upscale;
mod versions;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use app_core::Project;
use tauri::{AppHandle, Manager, RunEvent, Window, WindowEvent};
use tauri_plugin_window_state::StateFlags;
use tauri_specta::{Builder, Event, collect_commands, collect_events};

use crate::derived::{Derived, TauriDerivedHost};
use crate::ipc::commands;
use crate::ipc::events::{
    AppInfoChanged, ArchiveReport, AudioLevels, AudioSyncReport, AutoReframeReport,
    BeatDetectionReport, ContentIndexChanged, CoverSuggestionReport, CutoutStatesChanged,
    ExportCapabilitiesChanged, ExportReport, FaceBlurReport, FacesFoundReport, FrameRateNotice,
    HighlightsAddedReport, JobFinished, JobProgress, JobsChanged, LoudnessReport, McpStatusChanged,
    MediaJobReport, ObjectRemovalReport, ObjectTrackingReport, OpenFileRequested, PlaybackTick,
    PreviewLayout, PreviewPointer, ProjectChanged, ProxyLayersChanged, ProxyStatesChanged,
    QuitRequested, RecorderStatus, RenderCacheChanged, SceneDetectionReport, SilenceAnalysisReport,
    SoundJobReport, StabilizationReport, TextToSpeechReport, TranscriptionReport, UpdateProgress,
};
use crate::jobs::{JobManager, Priority, TauriJobHost};
use crate::preview::Preview;
use crate::previews::Previews;
use crate::recent::RecentStore;
use crate::recovery::RecoveryStore;
use crate::state::{AppState, PreferencesState};

/// Where the generated TypeScript bindings live. Committed to the repo.
pub const BINDINGS_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../ui/src/bindings.ts");

/// Label of the editor window in `tauri.conf.json`.
const MAIN_WINDOW: &str = "main";

/// `value` as the `f64` with the same shortest decimal form (0.01, not 0.009999999776...), for
/// constants the UI compares typed values with. It narrows back to `value` exactly.
fn decimal(value: f32) -> f64 {
    value.to_string().parse().unwrap_or(f64::from(value))
}

/// `value` as JSON with every `f32` in its shortest decimal form, as [`decimal`] does for one
/// number: the UI compares whole styles with these constants.
fn decimals<T: serde::Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_string(value)
        .and_then(|json| serde_json::from_str(&json))
        .expect("a constant is plain JSON data")
}

/// The full IPC surface. Adding a command or event here is all it takes to expose it to the UI.
pub fn ipc_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .commands(collect_commands![
            commands::get_project,
            commands::add_track,
            commands::add_clips,
            commands::move_clips,
            commands::trim_clip,
            commands::split_clips,
            commands::delete_clips,
            commands::delete_gap,
            commands::trim_to_playhead,
            commands::set_magnetic,
            commands::add_marker,
            commands::remove_marker,
            commands::update_marker,
            commands::rename_clip,
            commands::set_clip_color,
            commands::set_clip_duration,
            commands::copy_clip_attributes,
            commands::paste_clip_attributes,
            commands::copy_clips,
            commands::cut_clips,
            commands::paste_clips,
            commands::duplicate_clips,
            commands::link_clips,
            commands::unlink_clips,
            commands::group_clips,
            commands::combine_clips,
            commands::uncombine_clip,
            commands::open_compound,
            commands::ungroup_clips,
            commands::detach_audio,
            commands::replace_clip_media,
            commands::set_clip_property,
            commands::reset_clip_properties,
            commands::apply_split_layout,
            commands::pick_preview_color,
            commands::toggle_keyframe,
            commands::move_keyframes,
            commands::set_volume_keyframe,
            commands::set_keyframe_easing,
            commands::remove_keyframes,
            commands::clear_animation,
            commands::evaluate_clip,
            commands::set_clip_animation,
            commands::set_clip_animation_duration,
            commands::set_transition,
            commands::set_transition_duration,
            commands::set_transition_param,
            commands::set_canvas_background,
            commands::set_clip_speed,
            commands::set_speed_curve,
            commands::set_clip_reverse,
            commands::insert_freeze_frame,
            commands::set_track_flag,
            commands::set_track_volume,
            commands::set_track_audio,
            commands::set_master_volume,
            commands::set_master_limiter,
            commands::move_track,
            commands::remove_track,
            commands::rename_track,
            commands::rename_project,
            commands::set_project_metadata,
            commands::cancel_gesture,
            commands::undo,
            commands::redo,
            commands::jump_to_history,
            commands::get_app_info,
            commands::get_about_info,
            commands::open_logs_folder,
            commands::set_preview_rect,
            commands::set_preview_visible,
            commands::set_preview_cursor,
            commands::set_preview_quality,
            commands::set_preview_view,
            commands::set_preview_overlay,
            commands::get_preview_layout,
            commands::set_skim,
            commands::set_playback_target,
            commands::seek,
            commands::toggle_playback,
            commands::pause_playback,
            commands::shuttle,
            commands::step_frames,
            commands::set_loop,
            commands::get_playback,
            commands::new_project,
            commands::open_project,
            commands::save_project,
            commands::save_project_as,
            commands::set_project_settings,
            commands::confirm_close,
            commands::list_recovery,
            commands::restore_recovery,
            commands::discard_recovery,
            commands::list_project_versions,
            commands::create_project_version,
            commands::restore_project_version,
            commands::delete_project_version,
            commands::start_archive,
            commands::import_media,
            commands::extract_audio,
            commands::measure_loudness,
            commands::normalize_loudness,
            commands::normalize_clips,
            commands::reduce_noise,
            commands::list_audio_inputs,
            commands::open_recorder,
            commands::close_recorder,
            commands::start_recording,
            commands::stop_recording,
            commands::discard_recording,
            commands::import_media_dialog,
            commands::cancel_job,
            commands::list_jobs,
            commands::generate_proxies,
            commands::remove_proxies,
            commands::get_proxy_states,
            commands::list_cutout_models,
            commands::get_cutout_states,
            commands::start_cutout,
            commands::start_face_analysis,
            commands::set_cutout_subject,
            commands::add_cutout_marks,
            commands::clear_cutout_marks,
            commands::render_preview_cache,
            commands::clear_preview_cache,
            commands::get_render_cache,
            commands::remove_media,
            commands::relink_media,
            commands::relink_media_folder,
            commands::reveal_media,
            commands::take_launch_path,
            commands::get_preferences,
            commands::set_preferences,
            commands::get_mcp_status,
            commands::set_mcp_enabled,
            commands::get_mcp_client_configs,
            commands::install_claude_extension,
            commands::get_ai_clients,
            commands::connect_ai_client,
            commands::get_cache_info,
            commands::clear_cache,
            commands::list_recent_projects,
            commands::remove_recent_project,
            commands::rename_project_file,
            commands::duplicate_project_file,
            commands::trash_project_file,
            commands::reveal_project_file,
            commands::check_for_update,
            commands::install_update,
            commands::restart_app,
            commands::get_export_capabilities,
            commands::check_export,
            commands::start_export,
            commands::reveal_exported_file,
            commands::open_exported_file,
            commands::set_text,
            commands::set_text_style,
            commands::set_text_span_style,
            commands::add_text_template,
            commands::set_shape_style,
            commands::list_fonts,
            commands::list_effects,
            commands::add_effect,
            commands::remove_effects,
            commands::set_effect_enabled,
            commands::move_effect,
            commands::set_effect_param,
            commands::reset_effect,
            commands::add_adjustment_clip,
            commands::auto_adjust,
            commands::apply_effect_to_all,
            commands::import_lut,
            commands::set_effect_lut,
            commands::relink_lut,
            commands::list_presets,
            commands::save_preset,
            commands::delete_preset,
            commands::list_text_presets,
            commands::save_text_preset,
            commands::delete_text_preset,
            commands::apply_preset,
            commands::set_preview_compare,
            commands::import_fonts,
            commands::import_fonts_dialog,
            commands::list_speech_models,
            commands::delete_speech_model,
            commands::start_transcription,
            commands::get_speech_tracks,
            commands::cut_words,
            commands::find_filler_words,
            commands::start_silence_analysis,
            commands::detect_silences,
            commands::remove_silences,
            commands::start_beat_detection,
            commands::clear_beats,
            commands::cut_to_beats,
            commands::start_audio_sync,
            commands::list_voices,
            commands::start_text_to_speech,
            commands::start_face_blur,
            commands::start_find_faces,
            commands::start_object_tracking,
            commands::start_object_removal,
            commands::show_object_removal,
            commands::start_upscale,
            commands::show_upscale,
            commands::remove_upscales,
            commands::get_content_search_status,
            commands::start_content_indexing,
            commands::search_content,
            commands::delete_content_models,
            commands::start_scene_detection,
            commands::suggest_covers,
            commands::start_stabilization,
            commands::set_stabilization,
            commands::start_auto_reframe,
            commands::start_highlight_analysis,
            commands::find_highlights,
            commands::start_adding_highlights,
            commands::start_auto_edit_analysis,
            commands::plan_auto_edit,
            commands::create_auto_edit,
            commands::rename_tracked_region,
            commands::remove_tracked_region,
            commands::blur_tracked_regions,
            commands::follow_tracked_region,
            commands::attach_tracked_region,
            commands::split_caption,
            commands::merge_captions,
            commands::import_subtitles_dialog,
            commands::export_subtitles_dialog,
        ])
        .events(collect_events![
            ProjectChanged,
            FrameRateNotice,
            QuitRequested,
            JobProgress,
            JobFinished,
            JobsChanged,
            MediaJobReport,
            ProxyStatesChanged,
            CutoutStatesChanged,
            RenderCacheChanged,
            ProxyLayersChanged,
            OpenFileRequested,
            AppInfoChanged,
            UpdateProgress,
            PlaybackTick,
            PreviewLayout,
            PreviewPointer,
            ExportCapabilitiesChanged,
            ExportReport,
            TranscriptionReport,
            LoudnessReport,
            SoundJobReport,
            SilenceAnalysisReport,
            BeatDetectionReport,
            AudioSyncReport,
            ArchiveReport,
            TextToSpeechReport,
            FaceBlurReport,
            FacesFoundReport,
            ObjectTrackingReport,
            ObjectRemovalReport,
            ContentIndexChanged,
            SceneDetectionReport,
            CoverSuggestionReport,
            StabilizationReport,
            AutoReframeReport,
            HighlightsAddedReport,
            McpStatusChanged,
            AudioLevels,
            RecorderStatus
        ])
        // The only place the UI gets the project file extension from (ADR-0002 amendment §1).
        .constant("PROJECT_FILE_EXTENSION", app_core::PROJECT_FILE_EXTENSION)
        // Lowercase, without dots: the drop filter of the media panel (design §4).
        .constant("MEDIA_EXTENSIONS", engine::media::MEDIA_EXTENSIONS)
        .constant("MAX_IMPORT_FILES", import::MAX_IMPORT_FILES)
        // Media panel previews over `media://` (design §4).
        .constant(
            "FILMSTRIP_FRAME_HEIGHT",
            app_core::media::FILMSTRIP_FRAME_HEIGHT,
        )
        .constant(
            "WAVEFORM_BUCKETS_PER_SECOND",
            app_core::media::WAVEFORM_BUCKETS_PER_SECOND,
        )
        .constant("POSTER_LONG_SIDE", app_core::media::POSTER_LONG_SIDE)
        // The range of `PreviewZoom::percent` (render-graph.md §8).
        .constant("PREVIEW_ZOOM_MIN_PERCENT", engine::render::MIN_ZOOM_PERCENT)
        .constant("PREVIEW_ZOOM_MAX_PERCENT", engine::render::MAX_ZOOM_PERCENT)
        // The shapes behind the presets of `setSpeedCurve`, for drawing them.
        .constant("SPEED_CURVE_PRESETS", ipc::types::speed_curve_presets())
        // The range of the absolute value of each `VisualProps::scale` axis (timeline-editing.md
        // §3.6); the UI clamps scale drags and typed values to it.
        .constant("CLIP_SCALE_MIN", decimal(app_core::props::MIN_SCALE))
        .constant("CLIP_SCALE_MAX", decimal(app_core::props::MAX_SCALE))
        // What the crop edge edits (`cropLeft`, ...) leave visible per axis; the UI clamps typed
        // insets the same way.
        .constant(
            "CLIP_CROP_MIN_VISIBLE",
            decimal(app_core::props::MIN_CROP_VISIBLE),
        )
        // The phase argument of gesture-capable commands (ADR-0006 §4). Exported on its own so the
        // UI's gesture helper can use it before the first such command lands.
        .typ::<app_core::EditPhase>()
        // Limits of the title editor (design `text.md` §3); the inspector keeps its sliders inside
        // the style ranges, which the commands enforce.
        .constant("MAX_TEXT_LEN", app_core::text::MAX_TEXT_LEN)
        .constant("DEFAULT_FONT_FAMILY", app_core::text::DEFAULT_FONT_FAMILY)
        .constant(
            "DEFAULT_TEXT_STYLE",
            decimals(&app_core::TextStyle::default()),
        )
        // The bundled text styles, caption styles and templates (design `text-advanced.md` §6.3).
        .constant("TEXT_LIBRARY", decimals(app_core::text::text_library()))
        // The presets of the equaliser and the compressor (design `pro-audio.md` §6.1).
        .constant(
            "EQUALIZER_PRESETS",
            decimals(&app_core::audio_fx::EQUALIZER_PRESETS),
        )
        .constant(
            "COMPRESSOR_PRESETS",
            decimals(&app_core::audio_fx::COMPRESSOR_PRESETS),
        )
        // The shortest transition the commands keep, in project frames (design `effects.md`
        // §4.5); the timeline stops an edge drag there.
        .constant(
            "MIN_TRANSITION_FRAMES",
            app_core::transition::MIN_TRANSITION_FRAMES,
        )
        // Time (flicks) and revisions are 64-bit; both stay far below 2^53 in practice.
        .dangerously_cast_bigints_to_number()
        .mocks()
}

/// Writes `ui/src/bindings.ts`.
pub fn export_bindings() -> Result<(), specta_typescript::Error> {
    ipc_builder().export(specta_typescript::Typescript::default(), BINDINGS_PATH)
}

pub fn run() {
    let mut context = tauri::generate_context!();
    // e2e build only (`--features e2e`): every app folder under `CUTFRAME_DATA_DIR`.
    let e2e_root = e2e::data_dir(std::env::var_os(e2e::DATA_DIR_ENV).as_deref());
    if let Some(root) = &e2e_root {
        context.config_mut().app.app_directories_override = Some(e2e::directories(root));
    }
    // First: the FFmpeg check and early panics already go to the log file.
    let log_dir = logging::init(match &e2e_root {
        Some(root) => Some(e2e::log_dir(root)),
        None => logging::log_dir(&context.config().identifier),
    });
    if let Some(root) = &e2e_root {
        tracing::info!(root = %root.display(), "e2e build: app folders redirected");
    }

    // LGPL-only rule: log the linked FFmpeg, refuse a GPL/nonfree build in release.
    ffmpeg_check::check();

    let ipc = ipc_builder();
    #[cfg(debug_assertions)]
    if let Err(err) = ipc.export(specta_typescript::Typescript::default(), BINDINGS_PATH) {
        tracing::error!(%err, "failed to export TypeScript bindings");
    }

    // `--smoke-test`: render offscreen and (Windows, macOS) into the native preview, then exit
    // with a status code; see `smoke_test.rs` for the codes. Used by CI against the installed
    // build.
    let smoke_test = std::env::args().any(|arg| arg == smoke_test::FLAG);
    if smoke_test {
        smoke_test::start_watchdog();
    }

    let mut builder = tauri::Builder::default();
    // First plugin: a second process hands its arguments over and exits inside plugin init,
    // before `setup`, so it never takes a recovery lock or reads preferences. Off for the smoke
    // test and in the e2e build (a test app runs next to the user's own).
    let single_instance_env = std::env::var(launch::SINGLE_INSTANCE_ENV).ok();
    if launch::single_instance_enabled(
        smoke_test || e2e::ENABLED,
        cfg!(debug_assertions),
        single_instance_env.as_deref(),
    ) {
        builder = builder.plugin(tauri_plugin_single_instance::init(on_second_instance));
    }
    // The macOS menu bar (Edit items for the webview's text fields; Quit through the close flow).
    #[cfg(target_os = "macos")]
    {
        builder = builder
            .menu(macos_menu::build)
            .on_menu_event(macos_menu::on_menu_event);
    }
    builder
        // Before setup: macOS may hand over a file to open before setup runs (`on_run_event`).
        .manage(launch::LaunchFile::default())
        .plugin(tauri_plugin_dialog::init())
        // Rust side only (`updater.rs`, typed commands); the UI gets no updater permission.
        .plugin(tauri_plugin_updater::Builder::new().build())
        // Rust side only: restores the main window on creation and saves it on exit. The UI does
        // not call its JS API, so no capability permission is granted.
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED)
                .build(),
        )
        .invoke_handler(ipc.invoke_handler())
        .on_window_event(on_window_event)
        .register_asynchronous_uri_scheme_protocol(protocol::SCHEME, protocol::handle)
        .setup(move |app| {
            ipc.mount_events(app);
            check_log_dir(app.handle(), log_dir.as_deref());
            app.manage(logging::LogDir(log_dir));
            app.manage(updater::Updates::default());

            let main = app
                .get_webview_window(MAIN_WINDOW)
                .ok_or("main window missing from tauri.conf.json")?;
            let project = Project::new(commands::DEFAULT_PROJECT_NAME);
            let app_data_dir = app.path().app_data_dir()?;
            let recent = RecentStore::new(&app_data_dir);
            let recovery = RecoveryStore::new(app_data_dir.join("recovery"), uuid::Uuid::now_v7());
            let jobs = JobManager::new(Arc::new(TauriJobHost::new(app.handle().clone())));
            let preferences = load_preferences(app.handle())?;
            let interval = preferences.get().autosave_duration();
            let cwd = std::env::current_dir().unwrap_or_default();
            app.state::<launch::LaunchFile>()
                .set_from_args(launch::project_path_from_args(&launch::own_args(), &cwd));
            let previews = Arc::new(Previews::new(crate::previews::open_cache(
                &preferences.cache_root(),
            )));
            let spawner = jobs.spawner();
            // Effect packages are read once, before the first project and the first command
            // (design `effects.md` §3.1); a broken package is skipped with a warning.
            let effects =
                std::sync::Arc::new(effects::load(effects::bundled_dir(app.handle()).as_deref()));
            // Delete old cache versions and trim the current one, in the background.
            let housekeeping = Arc::clone(&previews);
            spawner.run(Priority::Background, move || housekeeping.clean_up());
            app.manage(protocol::MediaServer::start(protocol::context(
                app.handle(),
                Arc::clone(&previews),
                Arc::clone(&effects),
                spawner,
                recent.covers_dir().to_path_buf(),
            )));
            // Runtime offline detection: a preview generator that finds the file gone.
            let handle = app.handle().clone();
            previews.on_missing(Box::new(move |asset| {
                if let Some(state) = handle.try_state::<AppState>() {
                    state.report_missing(&handle, asset);
                }
            }));
            // Fonts load on their own thread: bundled first, then imported and system fonts;
            // each step redraws the preview (titles may change).
            let redraw = app.handle().clone();
            let fonts = fonts::Fonts::start(
                fonts::bundled_dir(app.handle()),
                app_data_dir.join(fonts::IMPORTED_FONTS_DIR),
                move || {
                    if let Some(state) = redraw.try_state::<AppState>() {
                        state.redraw_preview();
                    }
                },
            );
            let state = AppState::new(project, recovery.clone(), jobs, previews);
            // The engine reads the state's snapshot; every publish wakes it.
            let preview = Preview::create(
                &main,
                state.shared_snapshot(),
                fonts.handle.clone(),
                Arc::clone(&effects),
                state.luts.clone(),
                state.mattes.clone(),
            );
            // Only the preview reads proxies.
            let derived = preview.is_some().then(|| {
                Derived::new(
                    TauriDerivedHost::new(app.handle().clone()),
                    Arc::clone(&state.jobs),
                    Arc::clone(&state.encoder_probe),
                    &preferences.get(),
                    preferences.cache_root(),
                    state.mattes.clone(),
                )
            });
            // The mattes lie in the same cache.
            let cutouts = derived.is_some().then(|| {
                Arc::new(cutout::Cutouts::new(
                    cutout::TauriCutoutHost(app.handle().clone()),
                    Arc::clone(&state.jobs),
                    state.mattes.clone(),
                    Arc::clone(&effects),
                    cutout::models(&app_data_dir.join(models::CUTOUT_DIR)),
                ))
            });
            app.manage(
                state
                    .with_derived(derived.clone())
                    .with_cutouts(cutouts)
                    .with_fonts(fonts)
                    .with_effects(effects)
                    .with_presets(presets_path(app.handle()))
                    .with_preview(preview)
                    .with_preferences(preferences)
                    .with_recent(recent),
            );
            // Opens the video cache and deletes what an interrupted session left there.
            if let Some(derived) = derived {
                derived.queue_sync();
            }
            start_autosave(app.handle(), recovery, interval);

            // The local MCP connector (design `mcp-server.md` §6.1): disabled unless `mcp.json`
            // says otherwise. Started after `AppState` is managed, which tool calls read.
            let mcp = mcp::McpState::load(&app.path().app_config_dir()?, &app_data_dir);
            mcp.start_if_enabled(app.handle());
            app.manage(mcp);

            if smoke_test {
                smoke_test::run(app.handle().clone());
            }
            Ok(())
        })
        .build(context)
        .expect("error while building the application")
        .run(on_run_event);
}

/// The app's run-loop events. macOS delivers files opened from Finder, the Dock or a file
/// association here (`RunEvent::Opened`), never on the command line; other platforms need nothing.
fn on_run_event(app: &AppHandle, event: RunEvent) {
    #[cfg(target_os = "macos")]
    if let RunEvent::Opened { urls } = event {
        let Some(path) = urls.iter().find_map(|url| url.to_file_path().ok()) else {
            return;
        };
        tracing::info!(?path, "file opened by the system");
        if let Some(path) = app.state::<launch::LaunchFile>().offer(path) {
            open_in_running_app(app, Some(path));
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, event);
}

/// The log folder is resolved before Tauri starts; warns if Tauri would put it elsewhere.
fn check_log_dir(app: &AppHandle, log_dir: Option<&Path>) {
    match (app.path().app_log_dir(), log_dir) {
        (Ok(tauri_dir), Some(dir)) if tauri_dir != dir => tracing::warn!(
            log_dir = %dir.display(),
            app_log_dir = %tauri_dir.display(),
            "the log folder differs from Tauri's app_log_dir"
        ),
        _ => {}
    }
}

/// `presets.json` next to the preferences (task 0540 §F); read on first use.
fn presets_path(app: &AppHandle) -> PathBuf {
    app.path()
        .app_config_dir()
        .map(|dir| dir.join(presets::FILE_NAME))
        .unwrap_or_default()
}

/// Reads the preferences (defaults when missing or invalid) and creates the cache root. A < 1 KB
/// read on the main thread, once.
fn load_preferences(app: &AppHandle) -> tauri::Result<PreferencesState> {
    let path = app.path().app_config_dir()?.join(preferences::FILE_NAME);
    let startup = preferences::read_startup(&path);
    let app_cache_dir = app.path().app_cache_dir()?;
    let state = PreferencesState::new(startup, path, app_cache_dir);
    let root = state.cache_root();
    if let Err(err) = std::fs::create_dir_all(&root) {
        tracing::warn!(%err, root = %root.display(), "cannot create the cache folder");
    }
    Ok(state)
}

/// A second launch (e.g. a double-clicked project file while the app runs): bring the main window
/// to the front, then ask the UI to open the path it passed, if any.
fn on_second_instance(app: &AppHandle, argv: Vec<String>, cwd: String) {
    let path = launch::project_path_from_args(&argv, Path::new(&cwd));
    tracing::info!(?path, "second instance started");
    open_in_running_app(app, path);
}

/// Brings the main window to the front, then asks the UI to open `path`, if any.
fn open_in_running_app(app: &AppHandle, path: Option<PathBuf>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        // Windows' foreground lock may refuse focus; then the taskbar button flashes.
        for result in [window.unminimize(), window.show(), window.set_focus()] {
            if let Err(err) = result {
                tracing::warn!(%err, "cannot bring the main window to the front");
            }
        }
    }
    if let Some(path) = path {
        let event = OpenFileRequested {
            path: path.to_string_lossy().into_owned(),
        };
        if let Err(err) = event.emit(app) {
            tracing::error!(%err, "cannot forward the opened file to the UI");
        }
    }
}

/// Takes this session's recovery lock and starts the autosave thread with `interval` (`None` =
/// off). Failures only disable autosave (logged); the app still starts.
fn start_autosave(app: &AppHandle, recovery: RecoveryStore, interval: Option<Duration>) {
    tracing::info!(session = %recovery.session_id(), "recovery session");
    let lock = recovery
        .acquire_lock()
        .inspect_err(|err| tracing::warn!(%err, "cannot lock the recovery directory"))
        .ok();
    let handle = app.clone();
    let snapshot = move || handle.state::<AppState>().save_snapshot();
    match autosave::spawn(recovery, lock, interval, snapshot) {
        Ok(autosave) => app.state::<AppState>().set_autosave(autosave),
        Err(err) => tracing::error!(%err, "failed to start the autosave thread"),
    }
}

/// Closing the main window with unsaved changes or a running export is stopped and handed to the
/// UI (`QuitRequested { unsaved, exporting }`), which asks, cancels the export and calls
/// `confirm_close`. A clean project without an export closes right away, even if the webview
/// does not respond.
///
/// When the main window is gone (clean close, or `confirm_close` after Save / Don't save), the
/// autosave thread deletes this session's recovery files.
fn on_window_event(window: &Window, event: &WindowEvent) {
    if window.label() != MAIN_WINDOW {
        return;
    }
    if let WindowEvent::Destroyed = event {
        if let Some(state) = window.try_state::<AppState>() {
            state.shutdown_autosave();
            // Quit cancels a transcription without asking (design `captions.md` 4.1).
            state.transcription.cancel(&state.jobs);
            state.silence.cancel(&state.jobs);
            state.beats.cancel(&state.jobs);
            state.audio_sync.cancel(&state.jobs);
            state.sound_jobs.cancel(&state.jobs);
            // And a face analysis (design `face-tracking.md` §4.1).
            state.face_blur.cancel(&state.jobs);
            // And an object tracking run (design `region-tracking.md` §4.2).
            state.object_tracking.cancel(&state.jobs);
            // And an object removal, whose unfinished file it deletes.
            state.object_removal.cancel(&state.jobs);
            // And an upscale, whose unfinished file it deletes.
            state.upscale.cancel(&state.jobs);
            // And the look through the media, which goes on where it stopped next time.
            state.content_search.cancel(&state.jobs);
            // And the motion analyses (design `motion-analysis.md` §8).
            state.motion.cancel(&state.jobs);
            state.cover_suggestions.cancel(&state.jobs);
            state.highlights.cancel(&state.jobs);
            state.auto_edit.cancel(&state.jobs);
            // And a cutout, whose finished parts stay.
            if let Some(cutouts) = &state.cutouts {
                cutouts.cancel();
            }
            // Nothing queued starts any more, and a paused job wakes up and ends.
            state.jobs.shutdown();
        }
        // The bridge removes its session file, so `cutframe --mcp` reports "not running" instead
        // of connecting to a dead pipe (design `mcp-server.md` §6.1).
        if let Some(mcp) = window.try_state::<mcp::McpState>() {
            mcp.shutdown();
        }
        return;
    }
    let WindowEvent::CloseRequested { api, .. } = event else {
        return;
    };
    let Some(state) = window.try_state::<AppState>() else {
        return;
    };
    let request = QuitRequested {
        unsaved: state.is_dirty(),
        exporting: state.exports.running().is_some(),
    };
    if !request.unsaved && !request.exporting {
        return;
    }
    match request.emit(window.app_handle()) {
        Ok(()) => api.prevent_close(),
        // Without the event nobody would ever close the window; let it close.
        Err(err) => tracing::error!(%err, "failed to ask the UI about unsaved changes"),
    }
}

#[cfg(test)]
mod tests {
    /// Regenerates the bindings. CI runs this and fails if `git diff` shows changes.
    #[test]
    fn export_typescript_bindings() {
        super::export_bindings().expect("bindings export");
    }

    #[test]
    fn float_constants_are_exported_in_their_shortest_decimal_form() {
        let min = app_core::props::MIN_SCALE;
        assert_eq!(super::decimal(min), 0.01);
        assert_eq!(super::decimal(min) as f32, min);
        assert_eq!(super::decimal(app_core::props::MAX_SCALE), 100.0);
    }

    #[test]
    fn the_text_constants_print_short_decimals_and_keep_every_style() {
        fn numbers(value: &serde_json::Value, found: &mut Vec<String>) {
            match value {
                serde_json::Value::Number(number) => found.push(number.to_string()),
                serde_json::Value::Array(items) => items.iter().for_each(|v| numbers(v, found)),
                serde_json::Value::Object(map) => map.values().for_each(|v| numbers(v, found)),
                _ => {}
            }
        }
        let library = app_core::text::text_library();
        let (style, all) = (
            super::decimals(&app_core::TextStyle::default()),
            super::decimals(library),
        );
        assert_eq!(style["size"], 0.08);
        let mut found = Vec::new();
        numbers(&style, &mut found);
        numbers(&all, &mut found);
        assert!(found.len() > 300);
        for number in found {
            assert!(number.len() <= 6, "{number}");
        }

        let back = |value: &serde_json::Value| -> app_core::TextStyle {
            serde_json::from_value(value["style"].clone()).unwrap()
        };
        let entries = |list: &str| all[list].as_array().unwrap().iter().map(back);
        let styles = library.styles.iter().map(|p| p.style.clone());
        assert!(entries("styles").eq(styles));
        let captions = library.caption_styles.iter().map(|p| p.style.clone());
        assert!(entries("captionStyles").eq(captions));
        let templates = library.templates.iter().map(|t| t.style.clone());
        assert!(entries("templates").eq(templates));
    }

    /// The installer's file association must use the extension the app saves with
    /// (ADR-0002 amendment §1). The JSON cannot reference the constant, so this test ties them.
    #[test]
    fn file_association_uses_the_project_extension() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tauri.conf.json");
        let config: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect("tauri.conf.json"))
                .expect("tauri.conf.json is JSON");
        let associations = config["bundle"]["fileAssociations"]
            .as_array()
            .unwrap_or_else(|| panic!("{path}: bundle.fileAssociations is missing"));
        assert_eq!(associations.len(), 1, "one association: {associations:?}");
        assert_eq!(
            associations[0]["ext"],
            serde_json::json!([app_core::PROJECT_FILE_EXTENSION]),
            "bundle.fileAssociations[0].ext must be [PROJECT_FILE_EXTENSION]"
        );
    }
}
