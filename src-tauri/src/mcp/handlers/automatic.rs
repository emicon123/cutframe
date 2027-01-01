//! What the app finds in the footage by itself (design `mcp-server.md` §6.6): scene cuts, highlights and
//! Auto edit. Each maps to the jobs and edits behind the editor's own buttons.

use app_core::media::MediaKind;
use app_core::{
    AutoEditPace, AutoEditPlan, AutoEditSettings, Highlight, HighlightSettings, MomentRef,
    TimeRange, UnusedReason,
};

use super::*;
use crate::ipc::types::AddHighlightsRequest;
use crate::jobs::{JobOutput, SceneCuts};
use crate::motion_analysis::{Target, start_scene_detection, start_scene_listing};

/// How far a time the tools printed may be from the one it means.
const PRINTED: Time = Time::from_flicks(app_core::FLICKS_PER_SECOND / 1000);

// ---- Jobs -------------------------------------------------------------------------------------

/// Waits `waitSec` for `job` and answers like `get_job_status`. `next`: what to do once it is done.
pub(super) async fn wait_answer(
    app: &AppHandle,
    args: &Value,
    job: JobId,
    next: &str,
) -> Result<Value, String> {
    let wait = opt_f64(args, "waitSec")?.unwrap_or(60.0).clamp(0.0, 300.0);
    wait_for_job(app, job, Duration::from_secs_f64(wait)).await;
    let mut answer = job_answer(app, job)?;
    if answer["status"] == "running" {
        answer["next"] = json!(format!("Ask get_job_status until it is done{next}."));
    }
    Ok(answer)
}

pub(super) async fn cancel_job(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let job = JobId(required_uuid(args, "jobId")?);
    job_answer(app, job)?;
    app.state::<AppState>().jobs.cancel(job);
    wait_for_job(app, job, Duration::from_secs(5)).await;
    Ok(ToolOutcome::json(&job_answer(app, job)?))
}

/// The output of a job in seconds.
pub(super) fn output_json(project: &Project, output: &JobOutput) -> Value {
    match output {
        JobOutput::Scenes(scenes) => scenes_json(project, scenes),
        JobOutput::Clips(clips) => json!({ "clipIds": clips }),
        JobOutput::Covers(covers) => local_ai::covers_json(covers),
        JobOutput::Tracked(report) => local_ai::tracked_json(report),
        JobOutput::Removed { removal, made_up } => {
            local_ai::removed_json(project, *removal, *made_up)
        }
        JobOutput::Beats(report) => sound::found_beats_json(project, report),
        JobOutput::Loudness(measured) => sound::loudness_json(measured),
        JobOutput::Normalized { target, integrated } => {
            sound::normalized_json(*target, *integrated)
        }
        JobOutput::SoundClips(clips) => sound::clips_json(clips),
    }
}

/// `err` in words; `stale` says what to do when there is no usable analysis.
pub(super) fn words(err: &IpcError, stale: &str) -> String {
    match err {
        IpcError::Stale(_) => stale.to_owned(),
        IpcError::Busy(what) => {
            format!("busy: {what}; wait until it is done, then call this again")
        }
        other => other.to_string(),
    }
}

// ---- Scene cuts -------------------------------------------------------------------------------

pub(super) async fn detect_scenes(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let split = opt_bool(args, "split")?.unwrap_or(false);
    let (media, clip) = (opt_str(args, "mediaId")?, opt_str(args, "clipId")?);
    let state = app.state::<AppState>();
    let open = state.open_timeline();
    let started = match (media, clip) {
        (Some(_), None) if split => return Err("split needs a clipId".into()),
        (Some(id), None) => {
            let asset = online_media(&open.project, MediaId(parse_uuid(id, "mediaId")?))?;
            let start = opt_time(args, "startSec")?.unwrap_or(Time::ZERO);
            let end = opt_time(args, "endSec")?
                .or(asset.info.duration)
                .unwrap_or(Time::ZERO);
            start_scene_listing(&state.jobs, &state.motion, asset, start..end, None)
        }
        (None, Some(id)) => {
            if opt_time(args, "startSec")?.is_some() || opt_time(args, "endSec")?.is_some() {
                return Err("startSec and endSec go with mediaId; a clip is its own range".into());
            }
            let clip = ClipId(parse_uuid(id, "clipId")?);
            if split {
                start_scene_detection(&state.jobs, &state.motion, open, clip)
            } else {
                let target = Target::video(&open.project, clip).map_err(|err| err.to_string())?;
                let (asset, used) = (&target.asset, target.used.clone());
                start_scene_listing(&state.jobs, &state.motion, asset, used, Some(clip))
            }
        }
        _ => return Err("give either mediaId or clipId".into()),
    };
    let job = started.map_err(|err| words(&err, ""))?;
    let answer = wait_answer(app, args, job, "; its result has the cuts").await?;
    Ok(ToolOutcome::json(&answer))
}

fn scenes_json(project: &Project, scenes: &SceneCuts) -> Value {
    let clip = scenes.clip.and_then(|id| project.clip(id)).map(|(_, c)| c);
    let cuts: Vec<Value> = scenes
        .cuts
        .iter()
        .map(|&cut| {
            let mut json = json!({ "sourceSec": seconds(cut) });
            // After a split the clip ends at its first cut.
            if scenes.split.is_none()
                && let Some(at) =
                    clip.and_then(|clip| app_core::command::frame_after_cut(project, clip, cut))
            {
                json["atSec"] = json!(seconds(at));
            }
            json
        })
        .collect();
    let mut json = json!({
        "mediaId": scenes.media,
        "sourceStartSec": seconds(scenes.range.start),
        "sourceEndSec": seconds(scenes.range.end),
        "cuts": cuts,
    });
    if let Some(splits) = scenes.split {
        json["splits"] = json!(splits);
    }
    json
}

// ---- Highlights -------------------------------------------------------------------------------

const FIND_FIRST: &str =
    "there is no analysis of this clip as it is now; call find_highlights first";

pub(super) async fn find_highlights(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let clip = ClipId(required_uuid(args, "clipId")?);
    let settings = HighlightSettings {
        max_length: opt_time(args, "maxLengthSec")?.unwrap_or(Time::from_seconds(30)),
        count: opt_u32(args, "count")?.unwrap_or(5),
    };
    if !settings.is_valid() {
        return Err("maxLengthSec must be within 10..=180 and count within 1..=10".into());
    }
    let state = app.state::<AppState>();
    if state.highlights.analysed(&state.open_timeline()) != Some(clip) {
        let job = state
            .highlights
            .start(
                &state.jobs,
                &state.moments,
                crate::ipc::commands::face_source(&state),
                state.open_timeline(),
                clip,
            )
            .map_err(|err| words(&err, FIND_FIRST))?;
        let answer = wait_answer(app, args, job, ", then call find_highlights again").await?;
        if answer["status"] != "done" {
            return Ok(ToolOutcome::json(&answer));
        }
    }
    let open = state.open_timeline();
    let list = state
        .highlights
        .find(&open, &settings)
        .map_err(|err| words(&err, FIND_FIRST))?;
    let clip = find_clip(&open.project, clip)?;
    Ok(ToolOutcome::json(&json!({
        "status": "done",
        "clipId": clip.id,
        "hasSound": list.has_sound,
        "hasTranscript": list.has_transcript,
        "highlights": list.highlights.iter()
            .map(|highlight| highlight_json(clip.start, highlight))
            .collect::<Vec<_>>(),
    })))
}

fn highlight_json(clip_start: Time, highlight: &Highlight) -> Value {
    json!({
        "startSec": seconds(clip_start + highlight.range.start),
        "endSec": seconds(clip_start + highlight.range.end),
        "bestSourceSec": seconds(highlight.picture),
        "reasons": highlight.reasons,
        "text": highlight.text,
    })
}

pub(super) async fn add_highlights(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let state = app.state::<AppState>();
    let open = state.open_timeline();
    let request = highlights_request(&open.project, args)?;
    let job = state
        .highlights
        .start_adding(
            &state.jobs,
            crate::ipc::commands::face_source(&state),
            open,
            request,
        )
        .map_err(|err| match err {
            IpcError::InvalidEdit(_) => "ranges must lie inside the clip, without overlaps".into(),
            other => words(&other, FIND_FIRST),
        })?;
    let answer = wait_answer(app, args, job, "; its result has the new clips").await?;
    Ok(ToolOutcome::json(&answer))
}

/// `ranges` in timeline seconds as whole frames from the start of the clip.
fn highlights_request(project: &Project, args: &Value) -> Result<AddHighlightsRequest, String> {
    let clip = find_clip(project, ClipId(required_uuid(args, "clipId")?))?;
    let frame = project.settings.frame_rate.frame_duration().flicks();
    let inside = |time: Time| {
        let time = time - clip.start;
        if (time - clip.duration).flicks().abs() <= PRINTED.flicks() {
            return clip.duration;
        }
        Time::from_flicks((time.flicks() + frame / 2).div_euclid(frame) * frame)
    };
    let ranges = args
        .get("ranges")
        .and_then(Value::as_array)
        .filter(|ranges| !ranges.is_empty())
        .ok_or("ranges must list at least one { startSec, endSec }")?
        .iter()
        .map(|range| {
            let (start, end) = (
                required_time(range, "startSec")?,
                required_time(range, "endSec")?,
            );
            if end <= start {
                return Err("endSec must be after startSec".to_owned());
            }
            Ok(TimeRange::new(inside(start), inside(end)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(AddHighlightsRequest {
        clip: clip.id,
        ranges,
        name: opt_str(args, "name")?.unwrap_or("Highlight").to_owned(),
        vertical: opt_bool(args, "vertical")?.unwrap_or(false),
    })
}

// ---- Auto edit --------------------------------------------------------------------------------

const PREPARE_FIRST: &str =
    "nothing is prepared for the media as they are now; call prepare_auto_edit first";

pub(super) async fn prepare_auto_edit(
    app: &AppHandle,
    args: &Value,
) -> Result<ToolOutcome, String> {
    let media = required_strings(args, "mediaIds")?
        .iter()
        .map(|id| parse_uuid(id, "mediaIds").map(MediaId))
        .collect::<Result<Vec<_>, _>>()?;
    let music = MediaId(required_uuid(args, "musicMediaId")?);
    let state = app.state::<AppState>();
    let project = state.open_timeline().project;
    let song = online_media(&project, music)?;
    if song.kind != MediaKind::Audio {
        return Err(format!(
            "musicMediaId: {} is not a sound file",
            name_of(song)
        ));
    }
    let job = state
        .auto_edit
        .start(
            &state.jobs,
            &state.moments,
            Arc::new(crate::face_blur::load_yunet),
            project,
            &media,
            music,
        )
        .map_err(|err| words(&err, PREPARE_FIRST))?;
    let answer = wait_answer(app, args, job, ", then call plan_auto_edit").await?;
    Ok(ToolOutcome::json(&answer))
}

pub(super) fn plan_auto_edit(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let (project, plan, _) = planned(app, args)?;
    Ok(ToolOutcome::json(&plan_json(&project, &plan)))
}

pub(super) fn create_auto_edit(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let (before, plan, settings) = planned(app, args)?;
    if plan.segments.is_empty() {
        return Err("the plan has no clips; plan_auto_edit says why the media are not used".into());
    }
    let state = app.state::<AppState>();
    let matched = crate::ipc::commands::add_auto_edit(app, &state, &settings)
        .map_err(|err| words(&err, PREPARE_FIRST))?;
    let after = state.snapshot();
    let added = app_core::timeline::added_clips(&before, &after);
    let start = added
        .iter()
        .filter_map(|&id| after.clip(id).map(|(_, clip)| clip.start))
        .min();
    let mut answer = json!({
        "clipIds": added,
        "startSec": start.map(seconds),
        "endSec": seconds(after.duration()),
    });
    if let Some(rate) = matched {
        answer["frameRateMatched"] = json!(frame_rate::printed(rate.as_f64()));
    }
    Ok(ToolOutcome::json(&answer))
}

fn planned(
    app: &AppHandle,
    args: &Value,
) -> Result<(Arc<Project>, AutoEditPlan, AutoEditSettings), String> {
    let state = app.state::<AppState>();
    let settings = auto_edit_settings(args, |media, time| {
        state.auto_edit.moment_near(media, time, PRINTED)
    })?;
    let project = state.open_timeline().project;
    let plan = state
        .auto_edit
        .plan(&project, &settings)
        .map_err(|err| words(&err, PREPARE_FIRST))?;
    Ok((project, plan, settings))
}

/// `moment`: the moment of a medium at a time the plan printed.
fn auto_edit_settings(
    args: &Value,
    moment: impl Fn(MediaId, Time) -> Option<MomentRef>,
) -> Result<AutoEditSettings, String> {
    let pace = match opt_str(args, "pace")?.unwrap_or("medium") {
        "fast" => AutoEditPace::Fast,
        "medium" => AutoEditPace::Medium,
        "slow" => AutoEditPace::Slow,
        other => return Err(format!("pace must be fast, medium or slow, not '{other}'")),
    };
    let excluded = match args.get("excluded") {
        None | Some(Value::Null) => Vec::new(),
        Some(list) => list
            .as_array()
            .ok_or("excluded must be a list of { mediaId, momentSec }")?
            .iter()
            .map(|item| {
                let media = MediaId(required_uuid(item, "mediaId")?);
                let time = required_time(item, "momentSec")?;
                moment(media, time).ok_or_else(|| {
                    format!(
                        "excluded: {} s is no moment of media {media}; copy momentSec from \
                         plan_auto_edit",
                        seconds(time)
                    )
                })
            })
            .collect::<Result<Vec<_>, String>>()?,
    };
    let settings = AutoEditSettings {
        pace,
        length: opt_time(args, "lengthSec")?,
        keep_sound: opt_bool(args, "keepSound")?.unwrap_or(false),
        excluded,
    };
    if !settings.is_valid() {
        return Err("lengthSec must be within 1..=3600".into());
    }
    Ok(settings)
}

fn plan_json(project: &Project, plan: &AutoEditPlan) -> Value {
    let name = |id: MediaId| project.media_asset(id).map(name_of);
    let segments: Vec<Value> = plan
        .segments
        .iter()
        .map(|segment| {
            let media = segment.moment.media;
            let mut json = json!({
                "mediaId": media,
                "name": name(media),
                "startSec": seconds(segment.start),
                "durationSec": seconds(segment.duration),
                "momentSec": seconds(segment.moment.sample),
            });
            if project
                .media_asset(media)
                .is_some_and(|asset| asset.kind == MediaKind::Video)
            {
                json["sourceStartSec"] = json!(seconds(segment.source_in));
                json["sourceEndSec"] = json!(seconds(segment.source_in + segment.duration));
            }
            json
        })
        .collect();
    let unused: Vec<Value> = plan
        .unused
        .iter()
        .map(|unused| {
            json!({
                "mediaId": unused.media,
                "name": name(unused.media),
                "reason": match unused.reason {
                    UnusedReason::Unreadable => "the file is offline or damaged",
                    UnusedReason::NoGoodPicture => "its pictures are black, empty or blurred",
                    UnusedReason::TooShort => "no scene of it lasts a beat",
                    UnusedReason::NoRoom => "the edit was full before its turn",
                },
            })
        })
        .collect();
    json!({
        "durationSec": seconds(plan.duration),
        "bpm": plan.bpm.map(number),
        "endsEarly": plan.ends_early,
        "segments": segments,
        "unused": unused,
    })
}

#[cfg(test)]
mod tests;
