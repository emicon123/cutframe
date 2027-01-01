use app_core::audio_fx::NOISE_BANDS;
use app_core::beats::BEAT_MARKER_COLOR;
use app_core::{Equalizer, Marker, Track, TrackId};

use super::*;
use crate::ipc::types::{ProjectState, TrackView};
use crate::moments::tests::{fixture, project_with};

/// Two 5 s colour cards, and a song at 1 s with a beat every half second from 0.25 s of it on.
fn song() -> (Document, [ClipId; 2], ClipId, TrackId) {
    let (doc, a, b) = testing::document();
    let mut project = doc.project().clone();
    let (sounding, clip) = project_with(fixture("h264-aac.mp4"), 100);
    let mut music = sounding.clip(clip).unwrap().1.clone();
    project.media.extend(sounding.media.clone());
    music.visual = None;
    music.start = Time::from_seconds(1);
    let beats = (0..).map(|beat| time_from_seconds(0.25 + 0.5 * f64::from(beat)).unwrap());
    music.markers = beats
        .take_while(|&at| at <= music.duration)
        .map(|at| Marker::new(at, "", BEAT_MARKER_COLOR))
        .collect();
    let mut track = Track::new(TrackKind::Audio, "Music");
    track.clips.push(music);
    let id = track.id;
    project.tracks.push(track);
    project.validate().unwrap();
    (Document::new(project), [a, b], clip, id)
}

fn view(doc: &Document, id: TrackId) -> TrackView {
    let state = ProjectState::new(
        doc,
        1,
        None,
        false,
        &Default::default(),
        &testing::catalog(),
        &Default::default(),
    );
    let mut tracks = state.project.tracks.into_iter();
    tracks.find(|track| track.id == id).unwrap()
}

#[test]
fn the_schemas_offer_the_presets_there_are() {
    let tools = mcp::tools::all_tools();
    let tool = tools.iter().find(|t| t.name == "set_track_audio").unwrap();
    let offered = |key: &str| tool.input_schema["properties"][key]["enum"].clone();
    let equalizer: Vec<_> = EQUALIZER_PRESETS.iter().map(|preset| preset.id).collect();
    assert_eq!(offered("equalizer"), json!(equalizer));
    let mut compressor = vec!["off"];
    compressor.extend(COMPRESSOR_PRESETS.iter().map(|preset| preset.id));
    assert_eq!(offered("compressor"), json!(compressor));
}

#[test]
fn clips_without_sound_and_on_locked_tracks_are_named() {
    let (doc, [card, _], music, _) = song();
    let mut project = doc.project().clone();
    assert_eq!(check_sound(&project, &[music]), Ok(()));
    testing::assert_names(check_sound(&project, &[music, card]), "has no sound");
    let unknown = check_sound(&project, &[ClipId::new()]);
    testing::assert_names(unknown, "not in the project");
    project.tracks.last_mut().unwrap().locked = true;
    testing::assert_names(check_sound(&project, &[music]), "locked");
}

#[test]
fn beats_are_listed_where_they_are_on_the_timeline() {
    let (mut doc, _, music, track) = song();
    let (_, clip) = doc.project().clip(music).unwrap();
    let all = beats_json(track, clip, None, None);
    let count = clip.markers.len();
    assert_eq!(all["beatCount"], count);
    assert_eq!(all["bpm"], 120.0);
    assert_eq!(all["beatsSec"][0], 1.25);
    assert_eq!(all["beatsSec"].as_array().unwrap().len(), count);
    assert!(all.get("note").is_none());

    let at = |seconds: f64| Some(time_from_seconds(seconds).unwrap());
    let part = beats_json(track, clip, at(1.3), at(1.8));
    assert_eq!(part["beatsSec"], json!([1.75]));
    assert_eq!(part["beatCount"], count, "of the whole clip");

    // What a job found is read from the clip, so it is right after a move too.
    let mut report = BeatDetectionReport {
        job_id: JobId(Uuid::new_v4()),
        clip: music,
        beats: count as u32,
        bpm: Some(119.98),
    };
    assert_eq!(found_beats_json(doc.project(), &report), all);
    report.clip = ClipId::new();
    let gone = found_beats_json(doc.project(), &report);
    assert_eq!(
        (&gone["beatCount"], &gone["bpm"]),
        (&json!(count), &json!(120.0))
    );
    report.beats = 0;
    let none = found_beats_json(doc.project(), &report);
    assert!(none["note"].as_str().unwrap().contains("no steady beat"));

    let mut long = clip.clone();
    let beat = |i: i64| Marker::new(Time::from_seconds(i), "", BEAT_MARKER_COLOR);
    long.markers = (0..MAX_BEATS as i64 + 5).map(beat).collect();
    let json = beats_json(track, &long, None, None);
    assert_eq!(json["beatsSec"].as_array().unwrap().len(), MAX_BEATS);
    assert!(json["note"].as_str().unwrap().contains("startSec 1001"));

    let changed = testing::edit(&mut doc, |project| {
        let (command, beats) = clear_edit(project, music)?;
        assert_eq!(beats, count);
        Ok(command.unwrap())
    });
    assert_eq!(changed, Ok(true));
    let (command, beats) = clear_edit(doc.project(), music).unwrap();
    assert!(command.is_none() && beats == 0);
}

#[test]
fn clips_are_cut_within_a_frame_of_the_beats() {
    for mode in ["split", "shorten"] {
        let (mut doc, _, music, track) = song();
        let args = json!({ "musicClipId": music, "mode": mode, "every": 2, "firstBeat": 2 });
        let mut cuts = 0;
        let changed = testing::edit(&mut doc, |project| {
            let (command, report) = beat_cut(project, &args)?;
            cuts = report.cuts;
            Ok(command)
        });
        assert_eq!(changed, Ok(true), "{mode}");
        assert!(cuts > 0, "{mode}");
        let project = doc.project();
        let frame = project.settings.frame_rate.frame_duration();
        let beats = beat_times(project.track(track).unwrap());
        let main = project.main().unwrap();
        let on_beat = main.clips[..main.clips.len() - 1]
            .iter()
            .filter(|clip| {
                let near = |beat: &&Time| (**beat - clip.end()).flicks().abs() <= frame.flicks();
                beats.iter().skip(1).step_by(2).any(|beat| near(&beat))
            })
            .count();
        assert!(on_beat >= 1, "{mode}");
        // Nothing is left to do.
        testing::assert_names(beat_cut(project, &args).map(|_| ()), "nothing to cut");
    }
}

#[test]
fn a_cut_to_beats_says_what_is_missing() {
    let (doc, [card, _], music, _) = song();
    let cut = |args: Value| beat_cut(doc.project(), &args).map(|_| ());
    for (args, key) in [
        (json!({ "mode": "split" }), "musicClipId"),
        (json!({ "musicClipId": music }), "mode"),
        (
            json!({ "musicClipId": music, "mode": "drop" }),
            "shorten or split",
        ),
        (
            json!({ "musicClipId": music, "mode": "split", "every": 17 }),
            "every",
        ),
        (
            json!({ "musicClipId": music, "mode": "split", "every": 0 }),
            "every",
        ),
        (
            json!({ "musicClipId": music, "mode": "split", "every": 2, "firstBeat": 3 }),
            "firstBeat",
        ),
        (
            json!({ "musicClipId": card, "mode": "split" }),
            "detect_beats",
        ),
    ] {
        testing::assert_names(cut(args), key);
    }

    // Music of the main track itself can only be split.
    let mut project = doc.project().clone();
    let main = project.main_index().unwrap();
    project.tracks[main].clips[0].markers = vec![
        Marker::new(Time::from_seconds(1), "", BEAT_MARKER_COLOR),
        Marker::new(Time::from_seconds(2), "", BEAT_MARKER_COLOR),
    ];
    let args = |mode: &str| json!({ "musicClipId": card, "mode": mode, "every": 1 });
    testing::assert_names(
        beat_cut(&project, &args("shorten")).map(|_| ()),
        "mode split",
    );
    assert_eq!(beat_cut(&project, &args("split")).unwrap().1.cuts, 2);
}

#[test]
fn a_strip_changes_only_what_is_given_and_reads_back() {
    let (mut doc, _, _, id) = song();
    let set = |doc: &mut Document, args: Value| {
        testing::edit(doc, |project| strip_edit(project, id, &args))
    };
    let read = |doc: &Document| {
        let track = view(doc, id);
        changed_strip(track.volume, &track.audio)
    };
    assert_eq!(read(&doc), None);

    let music = json!({
        "volume": 0.6, "equalizer": "underVoice", "compressor": "music", "ducking": "duck",
        "duckAmountDb": 18, "duckReleaseSec": 1.2,
    });
    assert_eq!(set(&mut doc, music.clone()), Ok(true));
    let mut expected = music.clone();
    expected["duckAmountDb"] = json!(18.0);
    expected["duckThresholdDb"] = json!(-40.0);
    expected["duckAttackSec"] = json!(0.12);
    assert_eq!(read(&doc), Some(expected.clone()));
    assert_eq!(set(&mut doc, music), Ok(false), "no second step");

    // One more setting keeps the others, also those of the ducking.
    assert_eq!(
        set(&mut doc, json!({ "pan": -0.5, "duckAttackSec": 0.3 })),
        Ok(true)
    );
    expected["pan"] = json!(-0.5);
    expected["duckAttackSec"] = json!(0.3);
    assert_eq!(read(&doc), Some(expected.clone()));
    assert_eq!(
        set(&mut doc, expected.clone()),
        Ok(false),
        "a strip can be sent back"
    );

    let off = json!({
        "volume": 1, "pan": 0, "equalizer": "flat", "compressor": "off", "ducking": "trigger",
    });
    assert_eq!(set(&mut doc, off), Ok(true));
    assert_eq!(read(&doc), None);
    assert_eq!(set(&mut doc, json!({ "volume": 0.5 })), Ok(true));
    assert_eq!(doc.undo_label(), Some(HistoryLabel::SetTrackVolume));
}

#[test]
fn a_strip_says_what_it_does_not_take() {
    let (doc, _, _, id) = song();
    let mut project = doc.project().clone();
    let text = Track::new(TrackKind::Text, "T");
    let text_id = text.id;
    project.tracks.insert(0, text);
    for (args, key) in [
        (json!({}), "at least one"),
        (json!({ "volume": 4.1 }), "volume"),
        (json!({ "pan": 2 }), "pan"),
        (json!({ "equalizer": "loud" }), "underVoice"),
        (json!({ "compressor": "loud" }), "off, voice"),
        (json!({ "ducking": "loud" }), "ducking"),
        (json!({ "duckAmountDb": 10 }), "add ducking duck"),
        (
            json!({ "ducking": "ignore", "duckAmountDb": 10 }),
            "need ducking duck",
        ),
        (
            json!({ "ducking": "duck", "duckAmountDb": 41 }),
            "duckAmountDb",
        ),
        (
            json!({ "ducking": "duck", "duckThresholdDb": 1 }),
            "duckThresholdDb",
        ),
        (
            json!({ "ducking": "duck", "duckAttackSec": 120 }),
            "duckAttackSec",
        ),
        (
            json!({ "ducking": "duck", "duckReleaseSec": 0 }),
            "duckReleaseSec",
        ),
    ] {
        testing::assert_names(strip_edit(&project, id, &args).map(|_| ()), key);
    }
    let on_text = strip_edit(&project, text_id, &json!({ "volume": 1 }));
    testing::assert_names(on_text.map(|_| ()), "no sound");
}

#[test]
fn settings_of_the_users_own_show_their_values() {
    let audio = TrackAudio {
        equalizer: Equalizer {
            low_cut: 90.0,
            mid: 1.5,
            ..Equalizer::default()
        },
        compressor: Some(app_core::Compressor {
            attack: 20.0,
            ..app_core::Compressor::default()
        }),
        ..TrackAudio::default()
    };
    let json = changed_strip(1.0, &audio).unwrap();
    assert_eq!(json["equalizer"]["lowCutHz"], 90.0);
    assert_eq!(json["equalizer"]["midDb"], 1.5);
    assert_eq!(json["compressor"]["attackSec"], 0.02);
    assert_eq!(json.as_object().unwrap().len(), 2);
}

#[test]
fn the_master_is_one_step_and_shows_when_it_differs() {
    let (mut doc, ..) = song();
    let mut set = |args: Value| {
        let changed = testing::edit(&mut doc, |_| master_edit(&args));
        let project = doc.project();
        changed.map(|_| changed_master(project.master_volume, project.master_limiter))
    };
    assert_eq!(
        set(json!({ "volume": 0.8, "limiter": false })),
        Ok(Some(json!({ "volume": 0.8, "limiter": false })))
    );
    assert_eq!(
        set(json!({ "limiter": true })),
        Ok(Some(json!({ "volume": 0.8 })))
    );
    assert_eq!(set(json!({ "volume": 1 })), Ok(None));
    testing::assert_names(set(json!({})), "volume or limiter");
    testing::assert_names(set(json!({ "volume": 5 })), "volume");
}

#[test]
fn measurements_say_what_they_mean() {
    let measured = |integrated, true_peak| {
        let engine = engine::audio::LoudnessMeasurement {
            integrated,
            true_peak,
            ..Default::default()
        };
        loudness_json(&LoudnessMeasurement::new(engine, 1.0, 1))
    };
    let json = measured(Some(-14.04), Some(-1.26));
    assert_eq!(
        (&json["integratedLufs"], &json["truePeakDb"]),
        (&json!(-14.0), &json!(-1.3))
    );
    assert!(json.get("note").is_none());
    assert!(
        measured(None, None)["note"]
            .as_str()
            .unwrap()
            .contains("silent")
    );

    assert!(normalized_json(-14.0, Some(-14.3)).get("note").is_none());
    assert!(normalized_json(-14.0, None)["note"].is_string());
    let missed = normalized_json(-14.0, Some(-20.0));
    assert!(missed["note"].as_str().unwrap().contains("clipIds"));

    let (a, b) = (ClipId::new(), ClipId::new());
    let all = SoundClips {
        changed: vec![a],
        ..SoundClips::default()
    };
    assert_eq!(clips_json(&all), json!({ "changed": [a], "skipped": [] }));
    let some = SoundClips {
        changed: vec![a],
        skipped: vec![b],
        limited: vec![a],
    };
    let json = clips_json(&some);
    assert_eq!(json["limited"], json!([a]));
    let note = json["note"].as_str().unwrap();
    assert!(note.contains("silent") && note.contains("highest volume"));
}

#[test]
fn the_summary_shows_the_sound_of_a_clip() {
    let (mut doc, _, music, id) = song();
    let read = |doc: &Document| {
        let mut json = json!({});
        add_clip_sound(&mut json, &view(doc, id).clips[0]);
        json
    };
    let beats = doc.project().clip(music).unwrap().1.markers.len();
    assert_eq!(read(&doc), json!({ "beatCount": beats }));
    let learn = app_core::command::ReduceNoise::new(
        [(music, vec![-60.0; NOISE_BANDS])].into_iter().collect(),
        0.4,
    );
    doc.execute(Box::new(learn)).unwrap();
    let enhance = SetClipProperty::new(vec![music], PropertyValue::Enhance(0.7));
    doc.execute(Box::new(enhance)).unwrap();
    assert_eq!(
        read(&doc),
        json!({ "beatCount": beats, "noiseReduction": 0.4, "voiceEnhancement": 0.7 })
    );
}
