use app_core::media::samples;
use app_core::{MediaAsset, Rational};

use super::*;

fn video(seed: u8, fps: i64) -> MediaAsset {
    let mut asset = samples::video(seed);
    asset.info.video.as_mut().unwrap().frame_rate = Some(Rational::new(fps, 1).unwrap());
    asset
}

/// The app with a new project that has `media`, and the ids.
fn app(media: Vec<MediaAsset>) -> (AppState, Vec<MediaId>) {
    let ids = media.iter().map(|asset| asset.id).collect();
    let mut project = Project::new("MCP");
    project.media = media;
    (AppState::for_tests(project), ids)
}

/// `add_clip` without a window.
fn add(state: &AppState, media: MediaId, args: &Value) -> Value {
    let (ids, matched) = state.test_adding(|project| {
        add_clip_command(project, args, media, Time::from_seconds(5)).map_err(IpcError::InvalidEdit)
    });
    add_answer(&state.snapshot(), media, &ids, matched)
}

#[test]
fn fps_takes_the_common_rates_as_people_write_them() {
    let read = |value: Value| fps(&json!({ "fps": value }));
    for (value, rate) in [
        (json!(23.976), FrameRate::NTSC_24),
        (json!(23.98), FrameRate::NTSC_24),
        (json!(24), FrameRate::FPS_24),
        (json!(25), FrameRate::FPS_25),
        (json!(25.0), FrameRate::FPS_25),
        (json!(29.97), FrameRate::NTSC_30),
        (json!(29.97002997), FrameRate::NTSC_30),
        (json!(30), FrameRate::FPS_30),
        (json!(50), FrameRate::FPS_50),
        (json!(60), FrameRate::FPS_60),
    ] {
        assert_eq!(read(value.clone()), Ok(Some(rate)), "{value}");
    }
    assert_eq!(fps(&json!({})), Ok(None));
    assert_eq!(read(Value::Null), Ok(None));
    assert_eq!(
        read(json!(59.94)),
        Err("fps must be 23.976, 24, 25, 29.97, 30, 50 or 60, not 59.94".into())
    );
    for bad in [json!(0), json!(-25), json!(48), json!("25")] {
        testing::assert_names(read(bad), "fps");
    }
}

/// A client that checks arguments against the schema can send back any rate a tool printed.
#[test]
fn the_schemas_offer_the_printed_common_rates() {
    let printed: Vec<f64> = COMMON_RATES.map(|rate| printed(rate.as_f64())).into();
    let tools = mcp::tools::all_tools();
    for name in ["set_project_format", "new_project"] {
        let tool = tools.iter().find(|tool| tool.name == name).unwrap();
        let fps = &tool.input_schema["properties"]["fps"];
        assert_eq!(fps["type"], "number");
        let offered = fps["enum"].as_array().unwrap().iter();
        let offered: Vec<f64> = offered.map(|value| value.as_f64().unwrap()).collect();
        assert_eq!(offered, printed, "{name}");
    }
}

#[test]
fn the_format_takes_a_rate_and_keeps_it_without_one() {
    let current = ProjectSettings::default();
    let settings = format_settings(&json!({ "fps": 29.97 }), current).unwrap();
    assert_eq!(settings.frame_rate, FrameRate::NTSC_30);
    let settings = format_settings(&json!({ "preset": "9:16" }), settings).unwrap();
    assert_eq!(settings.frame_rate, FrameRate::NTSC_30);
}

#[test]
fn the_first_video_sets_the_rate_in_one_undo_step() {
    let (state, ids) = app(vec![video(1, 25)]);
    // 1.03 s is frame 31 of 30 fps, and frame 26 of 25 fps.
    let args = json!({ "placement": "drop", "atSec": 1.03 });
    let answer = add(&state, ids[0], &args);
    assert_eq!(answer["frameRateMatched"], 25.0);
    assert!(answer.get("frameRateWarning").is_none(), "{answer}");
    let project = state.snapshot();
    let clip = project.clips().next().unwrap();
    assert_eq!(answer["clipIds"], json!([clip.id]));
    assert_eq!(clip.start, Time::from_frames(26, FrameRate::FPS_25));
    assert_eq!(project.settings.frame_rate, FrameRate::FPS_25);

    state.test_edit(|doc| Ok(doc.undo().then_some(())));
    let project = state.snapshot();
    assert_eq!(project.clips().count(), 0);
    assert_eq!(project.settings.frame_rate, FrameRate::FPS_30);
}

#[test]
fn every_video_that_does_not_suit_gets_the_warning() {
    let (state, ids) = app(vec![video(1, 30), video(2, 25), samples::audio(3)]);
    let args = json!({});
    let plain = add(&state, ids[0], &args);
    let keys: Vec<&String> = plain.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["clipIds", "sessionSeconds"], "30 fps in 30 fps");
    for _ in 0..2 {
        let answer = add(&state, ids[1], &args);
        assert_eq!(
            answer["frameRateWarning"],
            "This video is 25 fps but the project is 30 fps, so its motion will look uneven. If it \
             is the main footage, call set_project_format with fps 25: no clip moves and it can be \
             undone."
        );
        assert!(answer.get("frameRateMatched").is_none(), "{answer}");
    }
    assert!(add(&state, ids[2], &args).get("frameRateWarning").is_none());
}

#[test]
fn the_project_warning_names_the_rate_of_most_of_the_footage() {
    let (state, ids) = app(vec![video(1, 30), video(2, 24)]);
    let warning = || project_warning(&state.project_state().project);
    add(&state, ids[0], &json!({}));
    add(&state, ids[1], &json!({}));
    assert_eq!(warning(), None, "half of it");
    add(&state, ids[1], &json!({}));
    assert_eq!(
        warning().unwrap(),
        "Most of the footage is 24 fps but the project is 30 fps, so motion looks uneven. Call \
         set_project_format with fps 24: no clip moves and it can be undone."
    );
}
