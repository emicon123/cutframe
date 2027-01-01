//! What the app works out on this computer (design `mcp-server.md` §6.7): search by content, auto enhance,
//! cover suggestions, cutouts and object removal. Each tool runs the command or job behind the
//! editor's own button. None of them downloads a model: that question is the user's to answer.

use app_core::command::{
    AddEffect, EffectInstanceRef, SetCutoutSubject, SetEffectEnabled, ShowObjectRemoval,
};
use app_core::effects::{CUTOUT, EffectRef};
use app_core::media::MediaKind;
use app_core::tracking::TrackedRegionId;
use app_core::{Clip, ClipSource, Vec2};

use super::automatic::wait_answer;
use super::*;
use crate::cutout::Cutouts;
use crate::ipc::commands;
use crate::ipc::events::ObjectTrackingReport;
use crate::ipc::types::{
    ClipCutout, ContentMatch, ContentQuery, ContentSearchStatus, CoverSuggestion, CutoutModel,
    CutoutState, ExportCover, JobKind, JobSummary, ObjectRemovalRequest, ObjectTrackingRequest,
    TrackedRegionView, TrackingFailure,
};

// ---- Search by content ------------------------------------------------------------------------

const SEARCH_MODEL: &str = "the search model is not on this computer, and a tool never downloads it. \
     Ask the user to press Content beside the search box of the media panel and then Download (about \
     760 MB, once; everything works offline afterwards), then call this again";
/// What one search can find at most, as in the media panel.
const MAX_MATCHES: u32 = 60;

pub(super) async fn search_content(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let (text, most) = search_request(args)?;
    let status = search_status(app).await?;
    searchable(&status)?;
    let matches =
        commands::search_content(app.clone(), app.state(), ContentQuery::Text { text }).await;
    let matches = matches.map_err(|err| err.to_string())?;
    let project = app.state::<AppState>().root_snapshot();
    Ok(ToolOutcome::json(&matches_json(
        &project, &matches, most, &status,
    )))
}

pub(super) async fn index_content(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let status = search_status(app).await?;
    if !status.downloaded {
        return Err(SEARCH_MODEL.into());
    }
    let mut answer = match status.job {
        None if status.pending == 0 => json!({ "status": "done" }),
        running => {
            let job = match running {
                Some(job) => job,
                None => commands::start_content_indexing(app.clone(), app.state(), false)
                    .await
                    .map_err(|err| err.to_string())?,
            };
            wait_answer(
                app,
                args,
                job,
                "; search_content finds what is ready so far",
            )
            .await?
        }
    };
    let status = search_status(app).await?;
    answer["searchable"] = json!(status.searchable);
    answer["pending"] = json!(status.pending);
    answer["skipped"] = json!(status.skipped);
    Ok(ToolOutcome::json(&answer))
}

async fn search_status(app: &AppHandle) -> Result<ContentSearchStatus, String> {
    commands::get_content_search_status(app.clone(), app.state())
        .await
        .map_err(|err| err.to_string())
}

fn search_request(args: &Value) -> Result<(String, usize), String> {
    let text = required_str(args, "query")?.trim();
    if text.is_empty() {
        return Err("query must describe what to find, e.g. \"a dog on the beach\"".into());
    }
    let most = opt_u32(args, "maxResults")?.unwrap_or(20);
    if !(1..=MAX_MATCHES).contains(&most) {
        return Err(format!("maxResults must be within 1..={MAX_MATCHES}"));
    }
    Ok((text.to_owned(), most as usize))
}

/// Why a search makes no sense yet.
fn searchable(status: &ContentSearchStatus) -> Result<(), String> {
    if !status.downloaded {
        return Err(SEARCH_MODEL.into());
    }
    if status.searchable > 0 || status.job.is_some() {
        return Ok(());
    }
    Err(if status.pending > 0 {
        "the media have not been looked through yet; call index_content first".into()
    } else {
        "there is no video or photo to search; import some with import_media".into()
    })
}

fn matches_json(
    project: &Project,
    matches: &[ContentMatch],
    most: usize,
    status: &ContentSearchStatus,
) -> Value {
    let found: Vec<Value> = matches
        .iter()
        .filter_map(|found| Some((found, project.media_asset(found.media)?)))
        .take(most)
        .map(|(found, asset)| {
            let mut json = json!({
                "mediaId": found.media,
                "name": name_of(asset),
                "kind": asset.kind,
            });
            if asset.kind == MediaKind::Video {
                json["startSec"] = json!(seconds(found.start));
                json["endSec"] = json!(seconds(found.end));
                json["bestSec"] = json!(seconds(found.best));
            }
            json
        })
        .collect();
    let mut json = json!({ "matches": found });
    if status.pending > 0 {
        let what = match status.job {
            Some(job) => format!("job {} is at it, search again later", job.0),
            None => "call index_content, then search again".into(),
        };
        json["note"] = json!(format!(
            "{} files are not looked through yet: {what}",
            status.pending
        ));
    }
    json
}

// ---- Auto enhance -----------------------------------------------------------------------------

pub(super) async fn auto_adjust(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let clips = unique_clips(args)?;
    let state = app.state::<AppState>();
    let project = state.snapshot();
    let mut skipped = Vec::new();
    for &id in &clips {
        let clip = find_clip(&project, id)?;
        if clip.source.media().is_none() || clip.visual.is_none() {
            skipped.push(id);
        }
    }
    if skipped.len() == clips.len() {
        return Err("none of these clips shows a video or a photo".into());
    }
    let playhead = state.playback_tick().time;
    commands::auto_adjust(app.clone(), app.state(), clips.clone(), playhead)
        .await
        .map_err(|err| err.to_string())?;
    let adjusted = clips
        .iter()
        .filter(|id| !skipped.contains(id))
        .map(|&id| {
            let clip = snapshot_clip(app, id)?;
            let adjust = clip
                .effects
                .iter()
                .find(|effect| effect.effect.id.as_str() == "adjust");
            Ok(json!({ "clipId": id, "adjust": adjust.map(effect_json) }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(ToolOutcome::json(
        &json!({ "adjusted": adjusted, "skipped": skipped }),
    ))
}

// ---- Covers -----------------------------------------------------------------------------------

pub(super) async fn suggest_covers(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let state = app.state::<AppState>();
    main_timeline_only(&state)?;
    let range = export_range(&state.root_snapshot(), args)?;
    let job = commands::suggest_covers(app.state(), range)
        .await
        .map_err(|err| err.to_string())?;
    let answer = wait_answer(app, args, job, "; its result has the times").await?;
    Ok(ToolOutcome::json(&answer))
}

pub(super) fn covers_json(covers: &[CoverSuggestion]) -> Value {
    let covers: Vec<Value> = covers
        .iter()
        .map(|cover| json!({ "atSec": seconds(cover.time), "hasFace": cover.has_face }))
        .collect();
    json!({ "covers": covers })
}

/// `coverAtSec` of an export: the frame shown at that time.
pub(super) fn export_cover(project: &Project, args: &Value) -> Result<Option<ExportCover>, String> {
    let Some(at) = opt_time(args, "coverAtSec")? else {
        return Ok(None);
    };
    let length = project.duration();
    if at < Time::ZERO || at >= length {
        return Err(format!(
            "coverAtSec must lie on the timeline (0 to {} s)",
            seconds(length)
        ));
    }
    let time = Time::from_frames(shown_frame(project, at), project.settings.frame_rate);
    Ok(Some(ExportCover::Frame { time }))
}

// ---- Cutouts ----------------------------------------------------------------------------------

pub(super) async fn remove_background(
    app: &AppHandle,
    args: &Value,
) -> Result<ToolOutcome, String> {
    let clips = unique_clips(args)?;
    let on = opt_bool(args, "enabled")?.unwrap_or(true);
    let state = app.state::<AppState>();
    let effect = commands::background_removal(&state.effects).map_err(|err| err.to_string())?;
    let build = |project: &Project| background_command(project, &clips, on, &effect);
    if !on {
        run_edit(app, build)?;
        return Ok(ToolOutcome::json(
            &json!({ "clipIds": clips, "backgroundRemoved": false }),
        ));
    }
    edit_with_cutouts(app, &clips, build)?;
    let mut answer = prepare(app, args, &clips).await?;
    answer["clipIds"] = json!(clips);
    answer["backgroundRemoved"] = json!(true);
    Ok(ToolOutcome::json(&answer))
}

/// The switch of the inspector's *Remove background*; `None` when it is as asked already.
fn background_command(
    project: &Project,
    clips: &[ClipId],
    on: bool,
    effect: &EffectRef,
) -> Result<Option<Box<dyn Command>>, String> {
    let mut commands: Vec<Box<dyn Command>> = Vec::new();
    let mut off = Vec::new();
    for &id in clips {
        let clip = find_clip(project, id)?;
        let own = clip
            .effects
            .iter()
            .find(|own| own.effect.id == effect.id && own.enabled);
        match (on, own) {
            (true, None) => {
                if !can_cut_out(project, clip) {
                    return Err(format!(
                        "clip {id} ({}) is no video or photo; nothing can be cut out of it",
                        clip.name
                    ));
                }
                // What is cut out (people, or an object the user chose) stays.
                let subject = clip.cutout().cloned().unwrap_or_default();
                commands.push(Box::new(SetCutoutSubject::new(
                    id,
                    subject,
                    Some(effect.clone()),
                )));
            }
            (false, Some(own)) => off.push(EffectInstanceRef {
                clip: id,
                effect: own.id,
            }),
            _ => {}
        }
    }
    if !off.is_empty() {
        return Ok(Some(Box::new(SetEffectEnabled::new(off, false))));
    }
    Ok((!commands.is_empty())
        .then(|| Box::new(Batch::new(HistoryLabel::SetCutout, commands)) as Box<dyn Command>))
}

/// `apply_effect` with a package that draws around the cutout of its clip.
pub(super) async fn apply_cutout_effect(
    app: &AppHandle,
    args: &Value,
    clips: Vec<ClipId>,
    effect: EffectId,
    command: impl Fn() -> AddEffect,
) -> Result<ToolOutcome, String> {
    let able = {
        let project = app.state::<AppState>().snapshot();
        let mut able = Vec::new();
        for &id in &clips {
            if can_cut_out(&project, find_clip(&project, id)?) && !able.contains(&id) {
                able.push(id);
            }
        }
        able
    };
    if able.is_empty() {
        return Err(format!(
            "{} follows a person in a video or a photo; none of these clips shows one",
            effect.as_str()
        ));
    }
    edit_with_cutouts(app, &able, |_| Ok(Some(Box::new(command()))))?;
    let mut answer = prepare(app, args, &able).await?;
    answer["clipIds"] = json!(clips);
    answer["effectId"] = json!(effect);
    Ok(ToolOutcome::json(&answer))
}

pub(super) async fn prepare_cutouts(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let clips = opt_clip_ids(args, "clipIds")?.unwrap_or_default();
    let missing = cutouts(app)?.downloads_for(&app.state::<AppState>().root_snapshot(), &clips);
    nothing_to_download(&missing)?;
    Ok(ToolOutcome::json(&prepare(app, args, &clips).await?))
}

fn cutouts(app: &AppHandle) -> Result<Arc<Cutouts>, String> {
    let cutouts = app.state::<AppState>().cutouts.clone();
    cutouts.ok_or_else(|| "cutouts need the GPU preview, which is not available".into())
}

/// Runs the edit, unless the cutouts that `clips` need after it lack a model.
fn edit_with_cutouts(
    app: &AppHandle,
    clips: &[ClipId],
    build: impl Fn(&Project) -> Result<Option<Box<dyn Command>>, String>,
) -> Result<(), String> {
    let cutouts = cutouts(app)?;
    let mut trial = (*app.state::<AppState>().snapshot()).clone();
    if let Some(mut command) = build(&trial)? {
        command.apply(&mut trial).map_err(|err| err.to_string())?;
    }
    nothing_to_download(&cutouts.downloads_for(&trial, clips))?;
    run_edit(app, build).map(|_| ())
}

fn nothing_to_download(missing: &[CutoutModel]) -> Result<(), String> {
    let what = match missing {
        [] => return Ok(()),
        [CutoutModel::People] => "the model that cuts out people (26 MB) is",
        [CutoutModel::Object] => "the model that cuts out objects (40 MB) is",
        _ => "the models that cut out people and objects (66 MB) are",
    };
    Err(format!(
        "{what} not on this computer, and a tool never downloads it. Nothing was changed. Ask the user \
         to select a clip, turn on Cutout > Remove background in the inspector and agree to the \
         download (once; everything works offline afterwards), then call this again"
    ))
}

/// Starts making the missing cutouts of `clips` (empty: of every clip that needs one) and waits.
async fn prepare(app: &AppHandle, args: &Value, clips: &[ClipId]) -> Result<Value, String> {
    match commands::start_cutout(app.state(), clips.to_vec(), false).await {
        Ok(job) => {
            let next = "; until then the whole picture shows and the video cannot be exported";
            wait_answer(app, args, job, next).await
        }
        Err(IpcError::Busy(_)) => Ok(json!({
            "status": "waiting",
            "next": "Another cutout is being prepared (runningJobs in get_project_summary). When it is \
                     done, call prepare_cutouts.",
        })),
        Err(err) => Err(format!("the cutout cannot be prepared: {err}")),
    }
}

/// As `canCutOut` of the inspector: a picture of a video or photo file, no looping sticker.
fn can_cut_out(project: &Project, clip: &Clip) -> bool {
    let still_or_once = match &clip.source {
        ClipSource::Media { loop_len, .. } => loop_len.is_none(),
        ClipSource::Freeze { .. } => true,
        _ => false,
    };
    let asset = clip.source.media().and_then(|id| project.media_asset(id));
    still_or_once
        && clip.visual.is_some()
        && asset.is_some_and(|asset| asset.kind != MediaKind::Audio && !asset.info.animated)
}

// ---- Objects ----------------------------------------------------------------------------------

/// How much larger than the tracked box the replaced area is, unless the client says so; the
/// inspector's *Normal*.
const DEFAULT_MARGIN: f32 = 0.1;

pub(super) async fn track_object(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let request = tracking_request(&app.state::<AppState>().snapshot(), args)?;
    let job = commands::start_object_tracking(app.state(), request)
        .await
        .map_err(|err| err.to_string())?;
    let answer = wait_answer(app, args, job, "; its result has the regionId").await?;
    Ok(ToolOutcome::json(&answer))
}

fn tracking_request(project: &Project, args: &Value) -> Result<ObjectTrackingRequest, String> {
    let clip = find_clip(project, ClipId(required_uuid(args, "clipId")?))?;
    let at = timeline_time(project, required_time(args, "atSec")?);
    if at < clip.start || at >= clip.end() {
        return Err(format!(
            "atSec must be inside the clip ({} to {} s)",
            seconds(clip.start),
            seconds(clip.end())
        ));
    }
    let part = |key| ranged(args, key, 0.0..=1.0)?.ok_or_else(|| format!("{key} is required"));
    Ok(ObjectTrackingRequest {
        clip: clip.id,
        at,
        center: Vec2 {
            x: part("centerX")?,
            y: part("centerY")?,
        },
        size: Vec2 {
            x: part("width")?,
            y: part("height")?,
        },
    })
}

pub(super) fn tracked_json(report: &ObjectTrackingReport) -> Value {
    if let Some(failure) = report.failure {
        return json!({
            "regionId": null,
            "failure": match failure {
                TrackingFailure::NoDetail => "there is too little detail in the box to follow it; draw \
                    it around something with edges or texture",
                TrackingFailure::LostAtStart => "the object was lost at once; try another frame where it \
                    is sharp and fully visible, and a box that fits it closely",
            },
        });
    }
    let mut json = json!({
        "regionId": report.region,
        "startSec": report.covered_start.map(seconds),
        "endSec": report.covered_end.map(seconds),
    });
    if report.partial {
        json["note"] = json!("the object was lost before an end of the clip");
    }
    json
}

pub(super) async fn remove_object(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let (clip, region) = object_of(app, args)?;
    let margin = ranged(args, "margin", 0.0..=1.0)?;
    // Without another margin there is nothing new to make of what is stored already.
    let stored = clip
        .removals
        .iter()
        .find(|removal| removal.region == region && removal.complete);
    if let (None, Some(stored)) = (margin, stored) {
        if !stored.shown {
            show_removal(app, clip.id, stored.id, true)?;
        }
        return Ok(ToolOutcome::json(&json!({
            "status": "done",
            "result": { "regionId": region, "removed": true },
        })));
    }
    let request = ObjectRemovalRequest {
        clip: clip.id,
        region,
        margin: margin.unwrap_or(DEFAULT_MARGIN),
    };
    let job = commands::start_object_removal(app.clone(), app.state(), request)
        .await
        .map_err(|err| err.to_string())?;
    let next = "; the video changes only then, as one undo step";
    Ok(ToolOutcome::json(&wait_answer(app, args, job, next).await?))
}

pub(super) fn removed_json(
    project: &Project,
    removal: app_core::ObjectRemovalId,
    made_up: f32,
) -> Value {
    json!({
        "regionId": project.object_removal(removal).map(|removal| removal.region),
        "removed": true,
        // No frame of the video shows this part of what is behind the object.
        "madeUp": number(made_up),
    })
}

pub(super) fn restore_object(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let (clip, region) = object_of(app, args)?;
    let shown = clip
        .removals
        .iter()
        .find(|removal| removal.region == region && removal.shown)
        .ok_or("this object is not taken out of the clip, so there is nothing to restore")?;
    show_removal(app, clip.id, shown.id, false)?;
    Ok(ToolOutcome::json(&json!({
        "clipId": clip.id,
        "regionId": region,
        "removed": false,
    })))
}

/// The clip and the `regionId` of one of its tracked or removed objects.
fn object_of(app: &AppHandle, args: &Value) -> Result<(ClipView, TrackedRegionId), String> {
    let clip = snapshot_clip(app, ClipId(required_uuid(args, "clipId")?))?;
    let region = TrackedRegionId(required_uuid(args, "regionId")?);
    has_object(&clip, region)?;
    Ok((clip, region))
}

fn has_object(clip: &ClipView, region: TrackedRegionId) -> Result<(), String> {
    let known = clip.tracked_regions.contains(&region)
        || clip.removals.iter().any(|removal| removal.region == region);
    known.then_some(()).ok_or_else(|| {
        "regionId is no object of this clip; track_object makes one, and trackedObjects of the clip in \
         get_project_summary lists them"
            .into()
    })
}

fn show_removal(
    app: &AppHandle,
    clip: ClipId,
    removal: app_core::ObjectRemovalId,
    shown: bool,
) -> Result<(), String> {
    state_edit(app, |doc| {
        doc.execute(Box::new(ShowObjectRemoval::new(clip, removal, shown)))
            .map(Some)
    })
    .map(|_| ())
}

// ---- Project summary --------------------------------------------------------------------------

/// What the summary says about the cutout and the objects of `clip`, where there is something.
pub(super) fn add_clip_state(
    json: &mut Value,
    clip: &ClipView,
    regions: &[TrackedRegionView],
    cutouts: &[ClipCutout],
) {
    if let Some(cutout) = cutouts.iter().find(|cutout| cutout.clip == clip.id) {
        let object = clip
            .visual
            .as_ref()
            .and_then(|visual| visual.cutout.region());
        let mut state = json!({
            "backgroundRemoved": clip.effects.iter()
                .any(|effect| effect.enabled && effect.effect.id.as_str() == CUTOUT),
            "subject": if object.is_some() { "object" } else { "people" },
            "state": match cutout.state {
                CutoutState::Ready { .. } => "ready",
                CutoutState::Missing { outdated: false } => "missing",
                CutoutState::Missing { outdated: true } => "outdated",
                CutoutState::Preparing => "preparing",
                CutoutState::Unavailable => "mediaOffline",
            },
        });
        if let Some(region) = object {
            state["regionId"] = json!(region);
        }
        json["cutout"] = state;
    }
    let name = |name: &Option<String>, kind: &str, number: u32| {
        name.clone().unwrap_or_else(|| format!("{kind} {number}"))
    };
    let mut objects: Vec<Value> = regions
        .iter()
        .filter(|region| clip.tracked_regions.contains(&region.id))
        .map(|region| {
            let kind = match region.kind {
                app_core::tracking::TrackedRegionKind::Object => "Object",
                app_core::tracking::TrackedRegionKind::Face => "Face",
            };
            json!({
                "regionId": region.id,
                "kind": region.kind,
                "name": name(&region.name, kind, region.number),
                "sourceStartSec": seconds(region.start),
                "sourceEndSec": seconds(region.end),
            })
        })
        .collect();
    for removal in &clip.removals {
        let state = match (removal.shown, removal.complete) {
            (true, true) => "removed",
            (true, false) => "partlyRemoved",
            (false, _) => "shownAgain",
        };
        let listed = objects
            .iter_mut()
            .find(|object| object["regionId"] == json!(removal.region));
        match listed {
            Some(object) => object["removal"] = json!(state),
            // Its track was deleted; the removal stays.
            None => objects.push(json!({
                "regionId": removal.region,
                "name": name(&removal.name, "Object", removal.number),
                "removal": state,
            })),
        }
    }
    if !objects.is_empty() {
        json["trackedObjects"] = json!(objects);
    }
}

/// The jobs somebody asked for, without those the app keeps itself ready with.
pub(super) fn running_json(jobs: &[JobSummary]) -> Vec<Value> {
    let upkeep = [
        JobKind::MediaCheck,
        JobKind::Previews,
        JobKind::EncoderProbe,
        JobKind::Proxy,
        JobKind::RenderCache,
    ];
    jobs.iter()
        .filter(|job| !upkeep.contains(&job.kind))
        .map(|job| {
            json!({
                "jobId": job.id,
                "kind": job.kind,
                "stage": job.stage,
                "state": job.state,
                "progress": job.progress,
                "subject": job.subject,
            })
        })
        .collect()
}

/// `clipIds`, each once.
pub(super) fn unique_clips(args: &Value) -> Result<Vec<ClipId>, String> {
    let mut clips: Vec<ClipId> = Vec::new();
    for id in required_clip_ids(args, "clipIds")? {
        if !clips.contains(&id) {
            clips.push(id);
        }
    }
    Ok(clips)
}

#[cfg(test)]
mod tests;
