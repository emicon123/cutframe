use super::*;
use crate::auto_edit::{AutoEditPace, AutoEditSettings, Material, plan_auto_edit};
use crate::beats::is_beat;
use crate::command::Command;
use crate::command::test_support::{
    AUDIO, MAIN, PushClip, assert_reversible, color, empty, sound, t,
};
use crate::model::Clip;
use crate::moments::{Footage, Sample};

/// The 5 s video, the photo and a song of 20 s with a beat every half second from 0.25 s on.
fn setup() -> (Project, Vec<Material>, Vec<Time>) {
    let mut project = empty();
    project.media[1].info.duration = Some(t(20.0));
    let footage = |seconds: f64| Footage {
        range: Time::ZERO..t(seconds),
        samples: (0..seconds as i64)
            .map(|k| Sample {
                time: Time::from_seconds(k),
                rating: Some(0.5),
                face: false,
                change: 0.0,
            })
            .collect(),
        cuts: Vec::new(),
    };
    let material = [(0, 5.0), (2, 1.0)]
        .map(|(i, seconds)| Material {
            media: project.media[i].id,
            footage: Some(footage(seconds)),
        })
        .into();
    let beats = (0..40).map(|i| t(0.25 + 0.5 * f64::from(i))).collect();
    (project, material, beats)
}

fn settings() -> AutoEditSettings {
    AutoEditSettings {
        pace: AutoEditPace::Medium,
        length: Some(t(6.0)),
        keep_sound: false,
        excluded: Vec::new(),
    }
}

#[test]
fn the_plan_goes_behind_the_main_track_with_the_music_on_a_new_track() {
    let (mut project, material, beats) = setup();
    project.push_clip(MAIN, color(0.0, 3.0));
    let old = project.push_clip(AUDIO, sound(&project, 0.0, 5.0, 0.0));
    let music = project.media[1].id;
    let plan = plan_auto_edit(&project, &material, &beats, music, &settings());
    for keep_sound in [false, true] {
        let mut edit = build_auto_edit(&project, &plan, music, &beats, keep_sound).unwrap();
        assert_eq!(edit.label(), HistoryLabel::AutoEdit);
        let after = assert_reversible(&mut edit, &project);
        let new: Vec<&Clip> = after.main().unwrap().clips[1..].iter().collect();
        let starts: Vec<Time> = new.iter().map(|c| c.start).collect();
        assert_eq!(starts, [t(3.0), t(5.0), t(7.0)]);
        assert!(new.iter().all(|c| c.duration == t(2.0)));
        assert_eq!(new[1].source.media(), Some(project.media[2].id));
        assert_eq!(new[1].source_in(), Time::ZERO);
        let volume = new[0].audio.as_ref().unwrap().volume.at(Time::ZERO);
        assert_eq!(volume, if keep_sound { 0.2 } else { 0.0 });

        assert_eq!(after.tracks.len(), project.tracks.len() + 1);
        assert!(after.clip(old).is_some());
        let songs: Vec<&Clip> = after
            .clips()
            .filter(|c| c.source.media() == Some(music))
            .collect();
        let [song] = songs[..] else {
            panic!("one song");
        };
        assert_eq!((song.start, song.duration), (t(3.0), t(6.0)));
        assert_eq!(song.source_in(), t(0.25), "from its first beat on");
        assert_eq!(song.audio.as_ref().unwrap().fade_out, t(1.0));
        assert!(song.markers.iter().all(is_beat));
        let marked: Vec<Time> = song.markers.iter().map(|m| m.time).collect();
        let expected: Vec<Time> = (0..=12).map(|i| t(0.5 * f64::from(i))).collect();
        assert_eq!(marked, expected);
    }
}

#[test]
fn a_whole_song_does_not_fade_and_an_even_grid_leaves_no_markers() {
    let (mut project, mut material, _) = setup();
    project.media[1].info.duration = Some(t(3.0));
    material.truncate(1);
    let music = project.media[1].id;
    let settings = AutoEditSettings {
        length: None,
        pace: AutoEditPace::Fast,
        ..settings()
    };
    let plan = plan_auto_edit(&project, &material, &[], music, &settings);
    let mut edit = build_auto_edit(&project, &plan, music, &[], false).unwrap();
    let after = assert_reversible(&mut edit, &project);
    let song = after
        .clips()
        .find(|c| c.source.media() == Some(music))
        .unwrap();
    assert_eq!((song.source_in(), song.duration), (Time::ZERO, t(3.0)));
    assert_eq!(song.audio.as_ref().unwrap().fade_out, Time::ZERO);
    assert!(song.markers.is_empty());
}

#[test]
fn what_cannot_be_made_is_refused() {
    let (mut project, material, beats) = setup();
    let music = project.media[1].id;
    let plan = plan_auto_edit(&project, &material, &beats, music, &settings());
    let refused = |project: &Project, plan: &AutoEditPlan, music| {
        build_auto_edit(project, plan, music, &beats, false).expect_err("refused")
    };
    let empty = AutoEditPlan {
        segments: Vec::new(),
        ..plan.clone()
    };
    assert_eq!(
        refused(&project, &empty, music),
        CommandError::NothingToEdit
    );
    let gone = MediaId::new();
    assert_eq!(
        refused(&project, &plan, gone),
        CommandError::MediaNotFound(gone)
    );
    project.tracks[MAIN].locked = true;
    let main = project.main_track;
    assert_eq!(
        refused(&project, &plan, music),
        CommandError::TrackLocked(main)
    );
}
