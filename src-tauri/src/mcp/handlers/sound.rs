//! The sound of a project (design `mcp-server.md` §6.9): beats and cuts on them, loudness, noise
//! reduction, voice enhancement and the mixer. A client cannot hear, so every setting can be read back and
//! every measurement is in the answer.

use app_core::audio_fx::{
    COMPRESSOR_PRESETS, DuckSettings, Ducking, EQUALIZER_PRESETS, Preset, TrackAudio, preset_of,
};
use app_core::beats::{beat_times, is_beat, tempo};
use app_core::command::{
    BeatCutMode, BeatCutReport, SetBeatMarkers, SetMasterLimiter, SetMasterVolume, SetTrackAudio,
    SetTrackVolume,
};
use app_core::{BeatChoice, Clip};

use super::automatic::{wait_answer, words};
use super::local_ai::unique_clips;
use super::structure::{find_track, required_track_id};
use super::*;
use crate::ipc::events::BeatDetectionReport;
use crate::ipc::types::LoudnessMeasurement;
use crate::jobs::SoundClips;
use crate::sound_jobs::SoundJob;

/// The answer after a job that nothing but time can hold up.
const RESULT: &str = "; its result has what was found";

/// An error when one of `clips` is unknown, has no sound or is on a locked track: nothing is done then.
fn check_sound(project: &Project, clips: &[ClipId]) -> Result<(), String> {
    for &id in clips {
        let clip = find_clip(project, id)?;
        if clip.audio.is_none() {
            return Err(format!(
                "clip {id} ({}) has no sound; take clips with hasAudio true in get_project_summary",
                clip.name
            ));
        }
        let locked = project
            .clip(id)
            .is_some_and(|(track, _)| project.tracks[track].locked);
        if locked {
            return Err(format!(
                "clip {id} ({}) is on a locked track; unlock it with set_track_flag first, if the user \
                 agrees",
                clip.name
            ));
        }
    }
    Ok(())
}

// ---- Beats ------------------------------------------------------------------------------------

/// The most beats one answer lists: about eight minutes of music at 120 BPM.
const MAX_BEATS: usize = 1000;
/// As in the inspector.
const MAX_EVERY: u32 = 16;

pub(super) async fn detect_beats(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let clip = ClipId(required_uuid(args, "clipId")?);
    let state = app.state::<AppState>();
    let open = state.open_timeline();
    check_sound(&open.project, &[clip])?;
    let job = crate::beats::start(&state.jobs, &state.beats, open, clip)
        .map_err(|err| words(&err, ""))?;
    let next = "; its result has the beats, and so has get_beats";
    Ok(ToolOutcome::json(&wait_answer(app, args, job, next).await?))
}

pub(super) fn found_beats_json(project: &Project, report: &BeatDetectionReport) -> Value {
    if report.beats == 0 {
        return json!({
            "clipId": report.clip,
            "beatCount": 0,
            "note": "there is no steady beat in this sound, so nothing was changed; cut by what is seen \
                     or said instead",
        });
    }
    match project.clip(report.clip) {
        Some((track, clip)) => beats_json(project.tracks[track].id, clip, None, None),
        None => json!({
            "clipId": report.clip,
            "beatCount": report.beats,
            "bpm": report.bpm.map(tenths),
        }),
    }
}

pub(super) fn get_beats(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let project = app.state::<AppState>().snapshot();
    let id = ClipId(required_uuid(args, "clipId")?);
    find_clip(&project, id)?;
    let (start, end) = (opt_time(args, "startSec")?, opt_time(args, "endSec")?);
    let answer = project
        .clip(id)
        .map(|(track, clip)| beats_json(project.tracks[track].id, clip, start, end));
    Ok(ToolOutcome::json(&answer.unwrap_or_default()))
}

/// The beat markers of `clip`, each at its offset from the clip's start.
fn beats_of(markers: &[app_core::Marker]) -> Vec<Time> {
    let beats = markers.iter().filter(|marker| is_beat(marker));
    beats.map(|marker| marker.time).collect()
}

/// The beats of `clip` on the timeline, those from `start` to `end` listed.
fn beats_json(
    track: app_core::TrackId,
    clip: &Clip,
    start: Option<Time>,
    end: Option<Time>,
) -> Value {
    let beats = beats_of(&clip.markers);
    let listed: Vec<Time> = beats
        .iter()
        .map(|&beat| clip.start + beat)
        .filter(|&at| start.is_none_or(|start| start <= at) && end.is_none_or(|end| at <= end))
        .collect();
    let shown = &listed[..listed.len().min(MAX_BEATS)];
    let mut json = json!({
        "clipId": clip.id,
        "trackId": track,
        "beatCount": beats.len(),
        "bpm": tempo(&beats).map(tenths),
        "beatsSec": shown.iter().copied().map(seconds).collect::<Vec<_>>(),
    });
    if let Some(&next) = listed.get(MAX_BEATS) {
        json["note"] = json!(format!(
            "only {MAX_BEATS} beats are listed; get_beats with startSec {} has the next ones",
            seconds(next)
        ));
    }
    json
}

/// `120.0`, not `119.99998`.
fn tenths(value: f32) -> f64 {
    (f64::from(value) * 10.0).round() / 10.0
}

pub(super) fn clear_beats(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let id = ClipId(required_uuid(args, "clipId")?);
    let mut cleared = 0;
    run_edit(app, |project| {
        let (command, beats) = clear_edit(project, id)?;
        cleared = beats;
        Ok(command)
    })?;
    Ok(ToolOutcome::json(
        &json!({ "clipId": id, "cleared": cleared }),
    ))
}

/// The edit that removes the beats of clip `id`, if it has some, and how many they are.
fn clear_edit(project: &Project, id: ClipId) -> Result<(Option<Box<dyn Command>>, usize), String> {
    let beats = beats_of(&find_clip(project, id)?.markers).len();
    let command = (beats > 0).then(|| Box::new(SetBeatMarkers::new(id, &[])) as Box<dyn Command>);
    Ok((command, beats))
}

pub(super) fn cut_to_beats(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let mut report = BeatCutReport::default();
    let project = run_edit(app, |project| {
        let (command, cut) = beat_cut(project, args)?;
        report = cut;
        Ok(Some(command))
    })?;
    Ok(ToolOutcome::json(&json!({
        "cuts": report.cuts,
        "tooShort": report.too_short,
        "durationSec": seconds(project.duration()),
    })))
}

/// The cut of the main track to the beats of the track with the music, and what it does.
fn beat_cut(project: &Project, args: &Value) -> Result<(Box<dyn Command>, BeatCutReport), String> {
    let id = ClipId(required_uuid(args, "musicClipId")?);
    find_clip(project, id)?;
    let mode = match required_str(args, "mode")? {
        "shorten" => BeatCutMode::Shorten,
        "split" => BeatCutMode::Split,
        other => return Err(format!("mode must be shorten or split, not '{other}'")),
    };
    let every = opt_u32(args, "every")?.unwrap_or(4);
    if !(1..=MAX_EVERY).contains(&every) {
        return Err(format!("every must be within 1..={MAX_EVERY}"));
    }
    let first = opt_u32(args, "firstBeat")?.unwrap_or(1);
    if !(1..=every).contains(&first) {
        return Err(format!(
            "firstBeat must be within 1..={every}, the beats between two cuts"
        ));
    }
    let track = project
        .clip(id)
        .map(|(track, _)| &project.tracks[track])
        .ok_or("the music clip is not in the project")?;
    if beat_times(track).is_empty() {
        return Err("the music has no beats yet; call detect_beats with this clip first".into());
    }
    let choice = BeatChoice {
        track: track.id,
        every,
        offset: first - 1,
    };
    let nothing = || {
        "nothing to cut: every cut is on a beat already, or no beat lies where the clips of the main track \
         are"
            .to_owned()
    };
    let (mut command, report) = app_core::command::cut_to_beats(project, &choice, mode)
        .map_err(|err| match err {
            CommandError::NothingToEdit => nothing(),
            CommandError::InvalidValue => "mode shorten needs the music on an audio track of its own, not \
                                           on the main track or linked to one of its clips; use mode split"
                .into(),
            other => other.to_string(),
        })?;
    // Whether shortening changes anything shows only when it runs.
    let mut trial = project.clone();
    command.apply(&mut trial).map_err(|err| match err {
        CommandError::NothingToEdit => nothing(),
        other => other.to_string(),
    })?;
    command.revert(&mut trial);
    Ok((command, report))
}

// ---- Loudness ---------------------------------------------------------------------------------

/// The loudness of YouTube, LUFS.
const DEFAULT_TARGET: f32 = -14.0;
/// Further than this from the target the answer says so, LU.
const MISSED: f32 = 1.0;

pub(super) async fn measure_loudness(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let job = app.state::<AppState>().measure_loudness();
    Ok(ToolOutcome::json(
        &wait_answer(app, args, job, RESULT).await?,
    ))
}

pub(super) fn loudness_json(measured: &LoudnessMeasurement) -> Value {
    let mut json = json!({
        "integratedLufs": measured.integrated.map(tenths),
        "truePeakDb": measured.true_peak.map(tenths),
        "loudnessRangeLu": measured.range.map(tenths),
    });
    if measured.integrated.is_none() {
        json["note"] = json!("the timeline is silent, or too quiet to measure");
    }
    json
}

pub(super) async fn normalize_loudness(
    app: &AppHandle,
    args: &Value,
) -> Result<ToolOutcome, String> {
    let target = ranged(args, "targetLufs", -40.0..=-5.0)?.unwrap_or(DEFAULT_TARGET);
    let state = app.state::<AppState>();
    let job = if args.get("clipIds").is_none_or(Value::is_null) {
        state.normalize_loudness(target)
    } else {
        let clips = unique_clips(args)?;
        check_sound(&state.snapshot(), &clips)?;
        state.start_clip_sound_job(SoundJob::NormalizeClips { clips, target })
    };
    let job = job.map_err(|err| words(&err, ""))?;
    Ok(ToolOutcome::json(
        &wait_answer(app, args, job, RESULT).await?,
    ))
}

pub(super) fn normalized_json(target: f32, integrated: Option<f32>) -> Value {
    let mut json = json!({
        "targetLufs": tenths(target),
        "integratedLufs": integrated.map(tenths),
    });
    match integrated {
        None => json["note"] = json!("the timeline is silent; nothing was changed"),
        Some(reached) if (reached - target).abs() > MISSED => {
            json["note"] = json!(
                "this is as close as the master volume gets; bring the quiet clips up first with \
                 normalize_loudness and clipIds"
            );
        }
        Some(_) => {}
    }
    json
}

// ---- Noise and voice --------------------------------------------------------------------------

pub(super) async fn reduce_noise(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let clips = unique_clips(args)?;
    let amount = ranged(args, "strength", 0.0..=1.0)?;
    let state = app.state::<AppState>();
    check_sound(&state.snapshot(), &clips)?;
    if amount == Some(0.0) {
        run_edit(app, |_| {
            let off = SetClipProperty::new(clips.clone(), PropertyValue::Denoise(0.0));
            Ok(Some(Box::new(off)))
        })?;
        return Ok(ToolOutcome::json(
            &json!({ "status": "done", "result": { "changed": clips, "skipped": [] } }),
        ));
    }
    let job = state
        .start_clip_sound_job(SoundJob::ReduceNoise { clips, amount })
        .map_err(|err| words(&err, ""))?;
    Ok(ToolOutcome::json(
        &wait_answer(app, args, job, RESULT).await?,
    ))
}

pub(super) fn clips_json(clips: &SoundClips) -> Value {
    let mut json = json!({ "changed": clips.changed, "skipped": clips.skipped });
    let mut notes = Vec::new();
    if !clips.skipped.is_empty() {
        notes.push(
            "skipped clips gave nothing to measure: they are silent, or for the noise have no pause in which \
             it is heard alone",
        );
    }
    if !clips.limited.is_empty() {
        json["limited"] = json!(clips.limited);
        notes.push("limited clips are at the highest volume and may be quieter than the target");
    }
    if !notes.is_empty() {
        json["note"] = json!(notes.join("; "));
    }
    json
}

pub(super) fn enhance_voice(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let clips = unique_clips(args)?;
    let strength = ranged(args, "strength", 0.0..=1.0)?.unwrap_or(0.5);
    run_edit(app, |project| {
        check_sound(project, &clips)?;
        let edit = SetClipProperty::new(clips.clone(), PropertyValue::Enhance(strength));
        Ok(Some(Box::new(edit)))
    })?;
    Ok(ToolOutcome::json(
        &json!({ "clipIds": clips, "voiceEnhancement": number(strength) }),
    ))
}

/// Adds what a clip's summary says about its sound besides the volume, and its beats.
pub(super) fn add_clip_sound(json: &mut Value, clip: &ClipView) {
    if let Some(audio) = &clip.audio {
        if audio.fx.denoises() {
            json["noiseReduction"] = json!(number(audio.fx.denoise));
        }
        if audio.fx.enhance > 0.0 {
            json["voiceEnhancement"] = json!(number(audio.fx.enhance));
        }
    }
    let beats = beats_of(&clip.markers);
    if !beats.is_empty() {
        json["beatCount"] = json!(beats.len());
    }
}

// ---- Mixer ------------------------------------------------------------------------------------

/// The range of a track's and the master's volume.
const VOLUME: std::ops::RangeInclusive<f64> = 0.0..=4.0;

pub(super) fn set_track_audio(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let id = required_track_id(args)?;
    let project = run_edit(app, |project| strip_edit(project, id, args).map(Some))?;
    let track = find_track(&project, id)?;
    let mut answer = strip_json(track.volume, &track.audio);
    answer["trackId"] = json!(id);
    Ok(ToolOutcome::json(&answer))
}

/// The mixer strip of track `id` with the given settings; the others stay.
fn strip_edit(
    project: &Project,
    id: app_core::TrackId,
    args: &Value,
) -> Result<Box<dyn Command>, String> {
    let track = find_track(project, id)?;
    if !matches!(track.kind, TrackKind::Video | TrackKind::Audio) {
        return Err("this track has no sound; take a video or an audio track".into());
    }
    let volume = ranged(args, "volume", VOLUME)?;
    let mut audio = track.audio;
    let before = audio;
    let mut given = volume.is_some();
    if let Some(pan) = ranged(args, "pan", -1.0..=1.0)? {
        (audio.pan, given) = (pan, true);
    }
    if let Some(name) = opt_str(args, "equalizer")? {
        audio.equalizer = preset(&EQUALIZER_PRESETS, "equalizer", name, "")?;
        given = true;
    }
    if let Some(name) = opt_str(args, "compressor")? {
        audio.compressor = match name {
            "off" => None,
            name => Some(preset(&COMPRESSOR_PRESETS, "compressor", name, "off, ")?),
        };
        given = true;
    }
    if let Some(ducking) = ducking(before.ducking, args)? {
        (audio.ducking, given) = (ducking, true);
    }
    if !given {
        return Err(
            "give at least one of volume, pan, equalizer, compressor, ducking or a duck… setting"
                .into(),
        );
    }
    let mut commands: Vec<Box<dyn Command>> = Vec::new();
    if let Some(volume) = volume {
        commands.push(Box::new(SetTrackVolume::new(id, volume)));
    }
    let label = if audio == before {
        HistoryLabel::SetTrackVolume
    } else {
        commands.push(Box::new(SetTrackAudio::new(id, audio)));
        HistoryLabel::SetTrackAudio
    };
    Ok(Box::new(Batch::new(label, commands)))
}

fn preset<T: Copy>(presets: &[Preset<T>], key: &str, name: &str, also: &str) -> Result<T, String> {
    let found = presets.iter().find(|preset| preset.id == name);
    found.map(|preset| preset.settings).ok_or_else(|| {
        let ids: Vec<_> = presets.iter().map(|preset| preset.id).collect();
        format!(
            "{key} must be one of {also}{}, not '{name}'",
            ids.join(", ")
        )
    })
}

/// The part in ducking that `args` ask for; `None` when they say nothing about it.
fn ducking(now: Ducking, args: &Value) -> Result<Option<Ducking>, String> {
    let amount = ranged(args, "duckAmountDb", 0.0..=40.0)?;
    let threshold = ranged(args, "duckThresholdDb", -60.0..=0.0)?;
    let attack = ranged(args, "duckAttackSec", 0.005..=2.0)?;
    let release = ranged(args, "duckReleaseSec", 0.05..=5.0)?;
    let detailed = [amount, threshold, attack, release]
        .iter()
        .any(Option::is_some);
    let current = match now {
        Ducking::Duck(settings) => Some(settings),
        Ducking::Trigger | Ducking::Ignore => None,
    };
    let base = match (opt_str(args, "ducking")?, current) {
        (Some("duck"), current) => current.unwrap_or_default(),
        (Some(other @ ("trigger" | "ignore")), _) => {
            if detailed {
                return Err(format!(
                    "the duck… settings need ducking duck, not '{other}'"
                ));
            }
            return Ok(Some(if other == "ignore" {
                Ducking::Ignore
            } else {
                Ducking::Trigger
            }));
        }
        (Some(other), _) => {
            return Err(format!(
                "ducking must be duck, trigger or ignore, not '{other}'"
            ));
        }
        (None, _) if !detailed => return Ok(None),
        (None, Some(settings)) => settings,
        (None, None) => {
            return Err("this track is not turned down under speech; add ducking duck".into());
        }
    };
    let milliseconds = |seconds: f32| (seconds * 1000.0).round();
    Ok(Some(Ducking::Duck(DuckSettings {
        amount: amount.unwrap_or(base.amount),
        threshold: threshold.unwrap_or(base.threshold),
        attack: attack.map_or(base.attack, milliseconds),
        release: release.map_or(base.release, milliseconds),
    })))
}

/// A mixer strip as [`set_track_audio`] takes it; settings of the user's own show their values.
fn strip_json(volume: f32, audio: &TrackAudio) -> Value {
    let eq = &audio.equalizer;
    let equalizer = preset_of(&EQUALIZER_PRESETS, eq).map_or_else(
        || {
            json!({
                "lowCutHz": number(eq.low_cut),
                "lowDb": number(eq.low),
                "lowMidDb": number(eq.low_mid),
                "midDb": number(eq.mid),
                "highMidDb": number(eq.high_mid),
                "highDb": number(eq.high),
            })
        },
        |id| json!(id),
    );
    let compressor = audio.compressor.map_or(json!("off"), |c| {
        preset_of(&COMPRESSOR_PRESETS, &c).map_or_else(
            || {
                json!({
                    "thresholdDb": number(c.threshold),
                    "ratio": number(c.ratio),
                    "attackSec": number(c.attack / 1000.0),
                    "releaseSec": number(c.release / 1000.0),
                    "makeupDb": number(c.makeup),
                })
            },
            |id| json!(id),
        )
    });
    let mut json = json!({
        "volume": number(volume),
        "pan": number(audio.pan),
        "equalizer": equalizer,
        "compressor": compressor,
    });
    match audio.ducking {
        Ducking::Trigger => json["ducking"] = json!("trigger"),
        Ducking::Ignore => json["ducking"] = json!("ignore"),
        Ducking::Duck(duck) => {
            json["ducking"] = json!("duck");
            json["duckAmountDb"] = json!(number(duck.amount));
            json["duckThresholdDb"] = json!(number(duck.threshold));
            json["duckAttackSec"] = json!(number(duck.attack / 1000.0));
            json["duckReleaseSec"] = json!(number(duck.release / 1000.0));
        }
    }
    json
}

/// What of a mixer strip differs from a new track's; `None` when nothing does.
pub(super) fn changed_strip(volume: f32, audio: &TrackAudio) -> Option<Value> {
    changed(
        strip_json(volume, audio),
        &strip_json(1.0, &TrackAudio::default()),
    )
}

pub(super) fn set_master_audio(app: &AppHandle, args: &Value) -> Result<ToolOutcome, String> {
    let project = run_edit(app, |_| master_edit(args).map(Some))?;
    Ok(ToolOutcome::json(&master_json(
        project.master_volume,
        project.master_limiter,
    )))
}

fn master_edit(args: &Value) -> Result<Box<dyn Command>, String> {
    let (volume, limiter) = (ranged(args, "volume", VOLUME)?, opt_bool(args, "limiter")?);
    let volume = volume.map(|volume| Box::new(SetMasterVolume::new(volume)) as Box<dyn Command>);
    let limiter = limiter.map(|on| Box::new(SetMasterLimiter::new(on)) as Box<dyn Command>);
    match (volume, limiter) {
        (Some(volume), Some(limiter)) => Ok(Box::new(Batch::new(
            HistoryLabel::SetMasterVolume,
            vec![volume, limiter],
        ))),
        (one, other) => one.or(other).ok_or_else(|| "give volume or limiter".into()),
    }
}

fn master_json(volume: f32, limiter: bool) -> Value {
    json!({ "volume": number(volume), "limiter": limiter })
}

/// What of the master differs from a new project's; `None` when nothing does.
pub(super) fn changed_master(volume: f32, limiter: bool) -> Option<Value> {
    changed(master_json(volume, limiter), &master_json(1.0, true))
}

/// The fields of `now` that are not in `default` with the same value.
fn changed(mut now: Value, default: &Value) -> Option<Value> {
    let fields = now.as_object_mut()?;
    fields.retain(|key, value| default.get(key) != Some(value));
    (!fields.is_empty()).then_some(now)
}

#[cfg(test)]
mod tests;
