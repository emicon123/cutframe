use app_core::media::samples;
use app_core::tracking::{RegionSample, RegionTrack, TrackedRegion, TrackedRegionKind};

use super::*;
use crate::ipc::types::{JobStage, JobState};
use crate::moments::tests::{fixture, project_with};

fn status(downloaded: bool, searchable: u32, pending: u32) -> ContentSearchStatus {
    ContentSearchStatus {
        model_bytes: "1".into(),
        model_bytes_on_disk: "0".into(),
        downloaded,
        searchable,
        pending,
        skipped: 0,
        job: None,
    }
}

fn removal_effect() -> EffectRef {
    commands::background_removal(&testing::catalog()).unwrap()
}

/// A document with one 3 s video clip on the main track.
fn video() -> (Document, ClipId) {
    let (project, clip) = project_with(fixture("scene-cuts.mp4"), 100);
    (Document::new(project), clip)
}

fn view(doc: &Document, clip: ClipId) -> ClipView {
    let project = doc.project();
    let (track, clip) = project.clip(clip).unwrap();
    ClipView::new(
        clip,
        project.tracks[track].kind,
        project,
        &testing::catalog(),
    )
}

#[test]
fn a_search_needs_words_a_model_and_an_index() {
    let request = |args| search_request(&args);
    assert_eq!(
        request(json!({ "query": " rower na plaży " })).unwrap(),
        ("rower na plaży".into(), 20)
    );
    assert_eq!(
        request(json!({ "query": "x", "maxResults": 60 }))
            .unwrap()
            .1,
        60
    );
    for (args, key) in [
        (json!({}), "query"),
        (json!({ "query": "  " }), "query"),
        (json!({ "query": "x", "maxResults": 0 }), "maxResults"),
        (json!({ "query": "x", "maxResults": 61 }), "maxResults"),
    ] {
        testing::assert_names(request(args), key);
    }
    testing::assert_names(searchable(&status(false, 5, 0)), "Download");
    testing::assert_names(searchable(&status(true, 0, 2)), "index_content");
    testing::assert_names(searchable(&status(true, 0, 0)), "import_media");
    assert!(searchable(&status(true, 1, 2)).is_ok());
    // The first files may be done any moment.
    let running = ContentSearchStatus {
        job: Some(JobId(Uuid::new_v4())),
        ..status(true, 0, 2)
    };
    assert!(searchable(&running).is_ok());
}

#[test]
fn matches_are_named_with_their_source_times() {
    let (mut project, _) = project_with(fixture("scene-cuts.mp4"), 100);
    project.media.push(fixture("image.png"));
    let [film, photo] = [project.media[0].id, project.media[1].id];
    let found = |media, start, end, best| ContentMatch {
        media,
        start: Time::from_seconds(start),
        end: Time::from_seconds(end),
        best: Time::from_seconds(best),
    };
    let matches = [
        found(film, 0, 2, 1),
        // Removed from the project meanwhile.
        found(MediaId::new(), 0, 1, 0),
        found(photo, 0, 0, 0),
        found(film, 2, 3, 2),
    ];
    let json = matches_json(&project, &matches, 2, &status(true, 2, 0));
    assert_eq!(
        json,
        json!({ "matches": [
            {
                "mediaId": film, "name": "scene-cuts.mp4", "kind": "video",
                "startSec": 0.0, "endSec": 2.0, "bestSec": 1.0,
            },
            { "mediaId": photo, "name": "image.png", "kind": "image" },
        ]})
    );
    let json = matches_json(&project, &[], 20, &status(true, 1, 3));
    let note = json["note"].as_str().unwrap();
    assert!(note.contains("3 files") && note.contains("index_content"));
}

#[test]
fn a_missing_model_is_the_users_to_download() {
    assert!(nothing_to_download(&[]).is_ok());
    for (missing, size) in [
        (vec![CutoutModel::People], "26 MB"),
        (vec![CutoutModel::Object], "40 MB"),
        (vec![CutoutModel::People, CutoutModel::Object], "66 MB"),
    ] {
        testing::assert_names(nothing_to_download(&missing), size);
        testing::assert_names(nothing_to_download(&missing), "Remove background");
    }
}

#[test]
fn the_background_switch_works_like_the_inspectors() {
    let (mut doc, clip) = video();
    let effect = removal_effect();
    let mut switch = |on| {
        testing::edit(&mut doc, |project| {
            background_command(project, &[clip], on, &effect).map(|command| {
                command.unwrap_or_else(|| Box::new(Batch::new(HistoryLabel::SetCutout, vec![])))
            })
        })
        .map(|changed| {
            let (_, clip) = doc.project().clip(clip).unwrap();
            let own: Vec<bool> = clip.effects.iter().map(|effect| effect.enabled).collect();
            (changed, own)
        })
    };
    assert_eq!(switch(false), Ok((false, vec![])));
    assert_eq!(switch(true), Ok((true, vec![true])));
    assert_eq!(switch(true), Ok((false, vec![true])), "no second one");
    assert_eq!(switch(false), Ok((true, vec![false])));
    assert_eq!(switch(true), Ok((true, vec![true])), "the same one again");
}

#[test]
fn only_pictures_of_files_can_be_cut_out() {
    let (doc, card, _) = testing::document();
    let effect = removal_effect();
    let refused = background_command(doc.project(), &[card], true, &effect);
    testing::assert_names(refused.map(|_| ()), "no video or photo");
    let unknown = background_command(doc.project(), &[ClipId::new()], true, &effect);
    testing::assert_names(unknown.map(|_| ()), "not in the project");

    let (doc, clip) = video();
    let mut project = doc.project().clone();
    let (_, own) = project.clip(clip).unwrap();
    assert!(can_cut_out(&project, own));
    let own = own.clone();
    project.media[0].info.animated = true;
    assert!(!can_cut_out(&project, &own), "an animated sticker");
}

#[test]
fn a_cover_is_the_frame_that_was_printed() {
    let (doc, _, _) = testing::document();
    let project = doc.project();
    let rate = project.settings.frame_rate;
    for frame in [0, 1, 31, 299] {
        let time = Time::from_frames(frame, rate);
        let args = json!({ "coverAtSec": seconds(time) });
        assert_eq!(
            export_cover(project, &args),
            Ok(Some(ExportCover::Frame { time })),
            "{frame}"
        );
    }
    assert_eq!(export_cover(project, &json!({})), Ok(None));
    for at in [-1.0, 10.0] {
        testing::assert_names(
            export_cover(project, &json!({ "coverAtSec": at })),
            "coverAtSec",
        );
    }
    let covers = [CoverSuggestion {
        time: Time::from_seconds(2),
        has_face: true,
    }];
    assert_eq!(
        covers_json(&covers),
        json!({ "covers": [{ "atSec": 2.0, "hasFace": true }] })
    );
}

#[test]
fn a_box_to_track_is_checked_before_the_job() {
    let (doc, clip) = video();
    let args = |change: Value| {
        let mut args = json!({
            "clipId": clip, "atSec": 1.0,
            "centerX": 0.5, "centerY": 0.25, "width": 0.2, "height": 0.1,
        });
        for (key, value) in change.as_object().unwrap() {
            args[key] = value.clone();
        }
        args
    };
    let request = tracking_request(doc.project(), &args(json!({}))).unwrap();
    assert_eq!((request.clip, request.at), (clip, Time::from_seconds(1)));
    assert_eq!((request.center.y, request.size.x), (0.25, 0.2));
    for (change, key) in [
        (json!({ "atSec": 50 }), "atSec"),
        (json!({ "centerX": 1.5 }), "centerX"),
        (json!({ "height": null }), "height is required"),
        (json!({ "clipId": ClipId::new() }), "not in the project"),
    ] {
        testing::assert_names(tracking_request(doc.project(), &args(change)), key);
    }
}

#[test]
fn tracking_says_what_it_found_or_what_to_try() {
    let region = TrackedRegionId::new();
    let mut report = ObjectTrackingReport {
        job_id: JobId(Uuid::new_v4()),
        clip: ClipId::new(),
        region: Some(region),
        covered_start: Some(Time::ZERO),
        covered_end: Some(Time::from_seconds(2)),
        partial: false,
        failure: None,
    };
    assert_eq!(
        tracked_json(&report),
        json!({ "regionId": region, "startSec": 0.0, "endSec": 2.0 })
    );
    report.partial = true;
    assert!(tracked_json(&report)["note"].is_string());
    report.failure = Some(TrackingFailure::NoDetail);
    let json = tracked_json(&report);
    assert!(json["regionId"].is_null() && json["failure"].as_str().unwrap().contains("detail"));
}

#[test]
fn the_summary_shows_cutouts_and_objects() {
    let (mut doc, clip) = video();
    let fields = |doc: &Document, state: Option<CutoutState>| {
        let regions: Vec<TrackedRegionView> = crate::ipc::types::ProjectState::new(
            doc,
            1,
            None,
            false,
            &Default::default(),
            &testing::catalog(),
            &Default::default(),
        )
        .project
        .tracked_regions;
        let cutouts: Vec<ClipCutout> = state
            .map(|state| ClipCutout { clip, state })
            .into_iter()
            .collect();
        let mut json = json!({});
        add_clip_state(&mut json, &view(doc, clip), &regions, &cutouts);
        json
    };
    assert_eq!(fields(&doc, None), json!({}), "nothing to say");

    let command = background_command(doc.project(), &[clip], true, &removal_effect());
    doc.execute(command.unwrap().unwrap()).unwrap();
    for (state, word) in [
        (CutoutState::Ready { gaps: false }, "ready"),
        (CutoutState::Missing { outdated: false }, "missing"),
        (CutoutState::Missing { outdated: true }, "outdated"),
        (CutoutState::Preparing, "preparing"),
    ] {
        assert_eq!(
            fields(&doc, Some(state))["cutout"],
            json!({ "backgroundRemoved": true, "subject": "people", "state": word })
        );
    }

    let media = doc.project().media[0].clone();
    let sample = |tenth: i64| RegionSample {
        time: Time::from_flicks(tenth * app_core::FLICKS_PER_SECOND / 10),
        center: Vec2 { x: 0.5, y: 0.5 },
        size: Vec2 { x: 0.2, y: 0.2 },
    };
    let region = TrackedRegion {
        id: TrackedRegionId::new(),
        media: media.id,
        kind: TrackedRegionKind::Object,
        number: 1,
        name: None,
        track: RegionTrack {
            samples: (0..=20).map(sample).collect(),
        },
    };
    let add = app_core::command::AddTrackedRegion::new(region);
    let region = add.id();
    doc.execute(Box::new(add)).unwrap();
    let mut expected = json!({
        "regionId": region, "kind": "object", "name": "Object 1",
        "sourceStartSec": 0.0, "sourceEndSec": 2.0,
    });
    assert_eq!(fields(&doc, None)["trackedObjects"], json!([expected]));

    let patch = samples::video(2);
    let removal = app_core::ObjectRemoval {
        id: app_core::ObjectRemovalId::new(),
        media: media.id,
        source_hash: media.fingerprint.hash.clone(),
        region,
        name: None,
        number: 1,
        patch: patch.id,
        start: Time::ZERO,
        end: Time::from_seconds(5),
        picture: (1920, 1080),
        tile: (200, 100),
        path: Arc::new(app_core::TilePath(vec![app_core::TileStep {
            time: Time::ZERO,
            x: 0,
            y: 0,
        }])),
    };
    let id = removal.id;
    let remove = app_core::command::RemoveObject::new(clip, removal, patch);
    doc.execute(Box::new(remove)).unwrap();
    expected["removal"] = json!("removed");
    assert_eq!(fields(&doc, None)["trackedObjects"], json!([expected]));
    assert_eq!(
        removed_json(doc.project(), id, 0.25),
        json!({ "regionId": region, "removed": true, "madeUp": 0.25 })
    );
    assert!(has_object(&view(&doc, clip), region).is_ok());
    testing::assert_names(
        has_object(&view(&doc, clip), TrackedRegionId::new()),
        "track_object",
    );

    doc.execute(Box::new(ShowObjectRemoval::new(clip, id, false)))
        .unwrap();
    expected["removal"] = json!("shownAgain");
    assert_eq!(fields(&doc, None)["trackedObjects"], json!([expected]));
}

#[test]
fn running_jobs_can_be_asked_about() {
    let id = JobId(Uuid::new_v4());
    let job = JobSummary {
        id,
        kind: JobKind::Cutout,
        stage: JobStage::CuttingOut,
        state: JobState::Running,
        progress: Some(0.5),
        subject: Some("film.mp4".into()),
    };
    let previews = JobSummary {
        kind: JobKind::Previews,
        stage: JobStage::GeneratingPreviews,
        ..job.clone()
    };
    assert_eq!(
        json!(running_json(&[previews, job])),
        json!([{
            "jobId": id, "kind": "cutout", "stage": "cuttingOut", "state": "running", "progress": 0.5,
            "subject": "film.mp4",
        }])
    );
}

#[test]
fn clips_are_taken_once() {
    let clip = ClipId::new();
    assert_eq!(
        unique_clips(&json!({ "clipIds": [clip, clip] })),
        Ok(vec![clip])
    );
    testing::assert_names(unique_clips(&json!({ "clipIds": [] })), "clipIds");
}
