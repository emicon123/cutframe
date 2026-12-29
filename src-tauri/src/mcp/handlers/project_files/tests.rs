use app_core::captions::NewCaption;
use app_core::command::{AddCaptions, CaptionOrigin};

use super::super::testing::assert_names;
use super::*;

#[test]
fn unsaved_work_is_only_replaced_when_told_so() {
    assert_eq!(may_replace(false, false), Ok(()));
    assert_eq!(may_replace(true, true), Ok(()));
    let error = may_replace(true, false).unwrap_err().to_string();
    assert!(error.contains("discardUnsaved"), "{error}");
}

#[test]
fn paths_are_absolute_and_files_are_not_overwritten() {
    assert_names(absolute_path(&json!({ "path": "a.srt" }), "path"), "path");
    assert_names(absolute_path(&json!({}), "path"), "path");
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.srt");
    let args = json!({ "path": file });
    assert_eq!(absolute_path(&args, "path").unwrap(), file);
    assert_eq!(check_overwrite(&file, &args), Ok(()));
    std::fs::write(&file, "x").unwrap();
    assert_names(check_overwrite(&file, &args), "overwrite");
    assert_eq!(
        check_overwrite(&file, &json!({ "overwrite": true })),
        Ok(())
    );
}

#[test]
fn the_subtitle_format_comes_from_the_extension() {
    let format = |args: Value, path: &str| subtitle_format(&args, Path::new(path));
    assert_eq!(format(json!({}), "/a.SRT"), Ok(SubtitleFormat::Srt));
    assert_eq!(
        format(json!({ "format": "txt" }), "/a.srt"),
        Ok(SubtitleFormat::Txt)
    );
    assert_names(format(json!({}), "/a.doc"), "format");
}

#[test]
fn the_only_caption_track_needs_no_id() {
    let mut doc = Document::new(Project::new("Captions"));
    assert_names(caption_track(doc.project(), &json!({})), "no caption track");
    let mut add = || {
        let caption = NewCaption {
            start: Time::ZERO,
            end: Time::from_seconds(1),
            text: "Hi".into(),
            words: Vec::new(),
        };
        let command = AddCaptions::new(
            vec![caption],
            app_core::TextStyle::default(),
            0.35,
            CaptionOrigin::Import,
        );
        let id = command.track_id();
        doc.execute(Box::new(command)).unwrap();
        (id, doc.snapshot())
    };
    let (first, project) = add();
    assert_eq!(caption_track(&project, &json!({})), Ok(first));
    let (second, project) = add();
    assert_names(caption_track(&project, &json!({})), "trackId");
    assert_eq!(
        caption_track(&project, &json!({ "trackId": second })),
        Ok(second)
    );
}

#[test]
fn a_new_project_takes_its_format_from_the_defaults() {
    let settings = format_settings(&json!({}), ProjectSettings::default()).unwrap();
    assert_eq!(settings, ProjectSettings::default());
    let args = json!({ "preset": "9:16", "fps": 60 });
    let settings = format_settings(&args, ProjectSettings::default()).unwrap();
    assert_eq!((settings.width, settings.height), (1080, 1920));
    assert_eq!(settings.frame_rate, FrameRate::FPS_60);
    assert_names(
        format_settings(&json!({ "preset": "2:1" }), ProjectSettings::default()),
        "preset",
    );
}
