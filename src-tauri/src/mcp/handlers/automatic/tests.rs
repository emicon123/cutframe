use app_core::{AutoEditSegment, UnusedMedia};

use super::*;
use crate::moments::tests::{fixture, project_with};

fn at(seconds: f64) -> Time {
    time_from_seconds(seconds).unwrap()
}

#[test]
fn cuts_have_their_source_and_timeline_times() {
    let (mut project, clip) = project_with(fixture("scene-cuts.mp4"), 200);
    let main = project.main_index().unwrap();
    project.tracks[main].clips[0].start = Time::from_seconds(10);
    let mut scenes = SceneCuts {
        media: project.media[0].id,
        clip: Some(clip),
        range: Time::ZERO..Time::from_seconds(3),
        cuts: vec![Time::from_seconds(1), Time::from_seconds(2)],
        split: None,
    };
    let json = scenes_json(&project, &scenes);
    // Twice as fast, from 10 s on.
    assert_eq!(
        json["cuts"],
        json!([{ "sourceSec": 1.0, "atSec": 10.5 }, { "sourceSec": 2.0, "atSec": 11.0 }])
    );
    assert_eq!(json["sourceEndSec"], 3.0);
    assert!(json.get("splits").is_none());

    scenes.split = Some(2);
    let json = output_json(&project, &JobOutput::Scenes(scenes));
    assert_eq!(json["splits"], 2);
    assert_eq!(json["cuts"][0], json!({ "sourceSec": 1.0 }));
}

#[test]
fn highlights_come_back_as_the_ranges_they_were() {
    let (mut project, clip) = project_with(fixture("scene-cuts.mp4"), 100);
    let main = project.main_index().unwrap();
    let rate = project.settings.frame_rate;
    let placed = &mut project.tracks[main].clips[0];
    // Off the frame grid at both ends, like most recordings.
    placed.start = Time::from_flicks(7_654_321);
    placed.duration = Time::from_frames(80, rate) + Time::from_flicks(1_234_567);
    let (start, duration) = (placed.start, placed.duration);
    let ranges = [
        TimeRange::new(Time::from_frames(1, rate), Time::from_frames(31, rate)),
        TimeRange::new(Time::from_frames(40, rate), duration),
    ];
    let printed: Vec<Value> = ranges
        .iter()
        .map(|&range| {
            highlight_json(
                start,
                &Highlight {
                    range,
                    picture: Time::ZERO,
                    reasons: Vec::new(),
                    text: None,
                },
            )
        })
        .collect();
    let args = json!({ "clipId": clip, "ranges": printed, "vertical": true });
    let request = highlights_request(&project, &args).unwrap();
    assert_eq!(request.ranges, ranges);
    assert_eq!(
        (request.name.as_str(), request.vertical),
        ("Highlight", true)
    );

    for (args, key) in [
        (json!({ "clipId": clip }), "ranges"),
        (json!({ "clipId": clip, "ranges": [] }), "ranges"),
        (
            json!({ "clipId": clip, "ranges": [{ "startSec": 2, "endSec": 1 }] }),
            "endSec",
        ),
        (
            json!({ "clipId": ClipId::new(), "ranges": printed }),
            "not in",
        ),
    ] {
        testing::assert_names(highlights_request(&project, &args), key);
    }
}

#[test]
fn auto_edit_settings_are_those_of_the_tab() {
    let media = MediaId::new();
    let sample = Time::from_flicks(1_234_567_890);
    let moment = |id: MediaId, time: Time| {
        ((time - sample).flicks().abs() < PRINTED.flicks())
            .then_some(MomentRef { media: id, sample })
    };
    let settings = auto_edit_settings(&json!({}), moment).unwrap();
    assert_eq!(settings.pace, AutoEditPace::Medium);
    assert_eq!((settings.length, settings.keep_sound), (None, false));
    let args = json!({
        "pace": "fast",
        "lengthSec": 20,
        "keepSound": true,
        "excluded": [{ "mediaId": media, "momentSec": seconds(sample) }],
    });
    let settings = auto_edit_settings(&args, moment).unwrap();
    assert_eq!(settings.length, Some(at(20.0)));
    assert_eq!(settings.excluded, [MomentRef { media, sample }]);
    for (args, key) in [
        (json!({ "pace": "wild" }), "pace"),
        (json!({ "lengthSec": 0.5 }), "lengthSec"),
        (json!({ "excluded": 3 }), "excluded"),
        (
            json!({ "excluded": [{ "mediaId": media, "momentSec": 9 }] }),
            "no moment",
        ),
    ] {
        testing::assert_names(auto_edit_settings(&args, moment), key);
    }
}

#[test]
fn a_plan_says_what_it_shows_and_what_it_leaves_out() {
    let (mut project, _) = project_with(fixture("scene-cuts.mp4"), 100);
    project.media.push(fixture("image.png"));
    let [video, photo] = [project.media[0].id, project.media[1].id];
    let plan = AutoEditPlan {
        segments: vec![
            AutoEditSegment {
                moment: MomentRef {
                    media: video,
                    sample: at(1.5),
                },
                source_in: at(1.0),
                start: Time::ZERO,
                duration: at(2.0),
            },
            AutoEditSegment {
                moment: MomentRef {
                    media: photo,
                    sample: Time::ZERO,
                },
                source_in: Time::ZERO,
                start: at(2.0),
                duration: at(1.0),
            },
        ],
        duration: at(3.0),
        bpm: Some(120.0),
        ends_early: true,
        unused: vec![UnusedMedia {
            media: video,
            reason: UnusedReason::NoRoom,
        }],
    };
    let json = plan_json(&project, &plan);
    assert_eq!(json["bpm"], 120.0);
    assert_eq!(json["endsEarly"], true);
    assert_eq!(
        json["segments"][0],
        json!({
            "mediaId": video, "name": "scene-cuts.mp4", "startSec": 0.0, "durationSec": 2.0,
            "momentSec": 1.5, "sourceStartSec": 1.0, "sourceEndSec": 3.0,
        })
    );
    assert!(json["segments"][1].get("sourceStartSec").is_none());
    assert!(
        json["unused"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("full")
    );
}

#[test]
fn errors_say_what_to_do() {
    let stale = IpcError::Stale("x".into());
    assert!(words(&stale, FIND_FIRST).contains("find_highlights"));
    assert!(words(&stale, PREPARE_FIRST).contains("prepare_auto_edit"));
    let busy = IpcError::Busy("scenes are being detected".into());
    assert!(words(&busy, "").contains("scenes are being detected; wait"));
}

#[test]
fn offline_media_is_named() {
    let (mut project, _) = project_with(fixture("scene-cuts.mp4"), 100);
    let id = project.media[0].id;
    assert!(online_media(&project, id).is_ok());
    project.media[0].path = app_core::media::MediaPath::absolute("C:\\nowhere\\gone.mp4");
    testing::assert_names(online_media(&project, id), "gone.mp4 is offline");
    testing::assert_names(online_media(&project, MediaId::new()), "list_media");
}
