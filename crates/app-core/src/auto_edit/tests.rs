use proptest::prelude::*;

use super::*;
use crate::command::test_support::{MAIN, PushClip, color, empty};
use crate::media::samples;
use crate::time::FrameRate;

fn s(seconds: i64) -> Time {
    Time::from_seconds(seconds)
}

fn ms(ms: i64) -> Time {
    Time(ms * FLICKS_PER_SECOND / 1000)
}

/// Videos of these lengths (seconds) and a song of `song` seconds, which comes first.
fn project(song: i64, videos: &[i64]) -> Project {
    let mut project = empty();
    project.media = vec![samples::audio(1)];
    project.media[0].info.duration = Some(s(song));
    for (i, &length) in videos.iter().enumerate() {
        let mut video = samples::video(i as u8 + 2);
        video.info.duration = Some(s(length));
        project.media.push(video);
    }
    project
}

fn sample(time: Time, rating: Option<f32>) -> Sample {
    Sample {
        time,
        rating,
        face: false,
        change: 0.0,
    }
}

/// Every video with a sample a second, all as good.
fn material(project: &Project) -> Vec<Material> {
    project.media[1..]
        .iter()
        .map(|asset| {
            let length = asset.info.duration.unwrap();
            let seconds = length.flicks() / FLICKS_PER_SECOND;
            Material {
                media: asset.id,
                footage: Some(Footage {
                    range: Time::ZERO..length,
                    samples: (0..seconds).map(|k| sample(s(k), Some(0.5))).collect(),
                    cuts: Vec::new(),
                }),
            }
        })
        .collect()
}

fn footage(material: &mut Material) -> &mut Footage {
    material.footage.as_mut().unwrap()
}

/// Beats every `step` ms from `first` ms to the end of the song.
fn beats(project: &Project, first: i64, step: i64) -> Vec<Time> {
    let song = project.media[0].info.duration.unwrap();
    (0..)
        .map(|i| ms(first + step * i))
        .take_while(|&t| t <= song)
        .collect()
}

fn settings(pace: AutoEditPace, length: i64) -> AutoEditSettings {
    AutoEditSettings {
        pace,
        length: Some(s(length)),
        keep_sound: false,
        excluded: Vec::new(),
    }
}

fn plan(
    project: &Project,
    material: &[Material],
    beats: &[Time],
    settings: &AutoEditSettings,
) -> AutoEditPlan {
    plan_auto_edit(project, material, beats, project.media[0].id, settings)
}

/// The media of the segments, by their place in the selection.
fn order(plan: &AutoEditPlan, material: &[Material]) -> Vec<usize> {
    let place = |s: &AutoEditSegment| material.iter().position(|m| m.media == s.moment.media);
    plan.segments.iter().map(|s| place(s).unwrap()).collect()
}

#[test]
fn the_pace_picks_how_many_beats_a_cut_lasts() {
    let project = project(60, &[60, 60]);
    let material = material(&project);
    let beats = beats(&project, 250, 500);
    for (pace, seconds) in [
        (AutoEditPace::Fast, 1),
        (AutoEditPace::Medium, 2),
        (AutoEditPace::Slow, 4),
    ] {
        let plan = plan(&project, &material, &beats, &settings(pace, 24));
        assert_eq!(plan.bpm, Some(120.0));
        assert_eq!(plan.duration, s(24));
        assert!(plan.segments.iter().all(|x| x.duration == s(seconds)));
        assert!(!plan.ends_early && plan.unused.is_empty());
    }
}

#[test]
fn media_take_turns_and_their_moments_are_in_time_order() {
    let project = project(60, &[20, 20, 20]);
    let mut material = material(&project);
    footage(&mut material[1]).samples[15].rating = Some(0.9);
    let beats = beats(&project, 0, 500);
    let plan = plan(
        &project,
        &material,
        &beats,
        &settings(AutoEditPace::Medium, 14),
    );
    // Seven places: in the last round only the best moment.
    assert_eq!(order(&plan, &material)[..6], [0, 1, 2, 0, 1, 2]);
    assert_eq!(plan.segments.len(), 7);
    for item in &material {
        let of_media = |x: &&AutoEditSegment| x.moment.media == item.media;
        let shown: Vec<Time> = plan
            .segments
            .iter()
            .filter(of_media)
            .map(|x| x.source_in)
            .collect();
        assert!(shown.windows(2).all(|w| w[1] - w[0] >= s(2)), "{shown:?}");
    }
    let best = plan.segments.iter().find(|x| x.moment.sample == s(15));
    assert_eq!(best.unwrap().source_in, s(14), "around its picture");
}

#[test]
fn more_media_than_places_shows_the_best_ones() {
    let project = project(60, &[20; 5]);
    let mut material = material(&project);
    for (i, rating) in [(0, 0.2), (1, 0.8), (2, 0.3), (3, 0.9), (4, 0.7)] {
        for sample in &mut footage(&mut material[i]).samples {
            sample.rating = Some(rating);
        }
    }
    let beats = beats(&project, 0, 500);
    let plan = plan(
        &project,
        &material,
        &beats,
        &settings(AutoEditPace::Medium, 6),
    );
    assert_eq!(order(&plan, &material), [1, 3, 4]);
    let unused = |i: usize| UnusedMedia {
        media: material[i].media,
        reason: UnusedReason::NoRoom,
    };
    assert_eq!(plan.unused, [unused(0), unused(2)]);
}

#[test]
fn media_that_cannot_be_used_say_why_and_the_edit_ends_early() {
    let project = project(60, &[5, 5, 5, 5]);
    let mut material = material(&project);
    material[0].footage = None;
    for sample in &mut footage(&mut material[1]).samples {
        sample.rating = None;
    }
    // A cut every 0.3 s: no scene lasts a beat.
    footage(&mut material[2]).cuts = (1..17).map(|i| ms(300 * i)).collect();
    let beats = beats(&project, 0, 500);
    let plan = plan(
        &project,
        &material,
        &beats,
        &settings(AutoEditPace::Medium, 30),
    );
    let reasons: Vec<UnusedReason> = plan.unused.iter().map(|u| u.reason).collect();
    assert_eq!(
        reasons,
        [
            UnusedReason::Unreadable,
            UnusedReason::NoGoodPicture,
            UnusedReason::TooShort
        ]
    );
    assert_eq!(order(&plan, &material), [3, 3]);
    assert!(plan.ends_early);
    assert_eq!(plan.duration, s(4));
}

#[test]
fn a_short_scene_ends_on_the_last_beat_it_reaches() {
    let project = project(60, &[20, 20]);
    let mut material = material(&project);
    // Its longest scene lasts 1.8 s: three beats.
    let short = footage(&mut material[0]);
    short.range.end = ms(3_500);
    short.samples.truncate(3);
    short.cuts = vec![ms(900), ms(2_700)];
    let beats = beats(&project, 0, 500);
    let plan = plan(
        &project,
        &material,
        &beats,
        &settings(AutoEditPace::Medium, 6),
    );
    let first = plan.segments[0];
    assert_eq!((first.source_in, first.duration), (ms(900), ms(1_500)));
    assert_eq!(plan.segments[1].start, ms(1_500));
    assert_eq!(plan.segments[1].duration, s(2));
    assert_eq!(plan.duration, s(6));
}

#[test]
fn an_excluded_moment_gives_way_to_another_one() {
    let project = project(60, &[20]);
    let mut material = material(&project);
    footage(&mut material[0]).samples[8].rating = Some(0.9);
    footage(&mut material[0]).samples[3].rating = Some(0.8);
    let beats = beats(&project, 0, 500);
    let mut settings = settings(AutoEditPace::Medium, 2);
    let shown = |settings: &AutoEditSettings| {
        plan(&project, &material, &beats, settings)
            .segments
            .first()
            .map(|x| x.moment)
    };
    let first = shown(&settings).unwrap();
    assert_eq!(first.sample, s(8));
    settings.excluded.push(first);
    let second = shown(&settings).unwrap();
    assert_eq!(second.sample, s(3));
    settings.excluded.push(second);
    let third = shown(&settings).unwrap();
    // Not nearly the same picture again.
    for other in [8, 3] {
        assert!((third.sample - s(other)).flicks().abs() >= s(2).flicks());
    }
}

#[test]
fn photos_and_stickers_last_any_time() {
    let mut project = project(60, &[2]);
    project.media.push(samples::image(9));
    project.media[1].info.animated = true;
    let footage = Footage {
        range: Time::ZERO..Time(1),
        samples: vec![sample(Time::ZERO, None)],
        cuts: Vec::new(),
    };
    let material: Vec<Material> = project.media[1..]
        .iter()
        .map(|asset| Material {
            media: asset.id,
            footage: Some(footage.clone()),
        })
        .collect();
    let beats = beats(&project, 0, 500);
    let mut settings = settings(AutoEditPace::Slow, 30);
    let edit = plan(&project, &material, &beats, &settings);
    assert_eq!(order(&edit, &material), [0, 1], "each once");
    assert!(edit.segments.iter().all(|x| x.duration == s(4)));
    settings.excluded = vec![edit.segments[1].moment];
    let edit = plan(&project, &material, &beats, &settings);
    assert_eq!(order(&edit, &material), [0]);
    assert!(edit.unused.is_empty(), "the user took it out");
}

/// Cuts of 2 s around samples 2 s apart, as the analysis of a long video takes them: a cut that is a
/// part of a frame longer after rounding must not cost every other moment.
#[test]
fn rounding_the_cuts_to_frames_keeps_all_moments() {
    for ntsc in [false, true] {
        let mut project = project(120, &[30, 30]);
        if ntsc {
            project.settings.frame_rate = FrameRate::NTSC_30;
        } else {
            // The edit starts between two frames.
            let recording = color(0.0, 10.017);
            project.tracks[MAIN].clips.push(recording);
        }
        let mut material = material(&project);
        for item in &mut material {
            footage(item)
                .samples
                .retain(|x| x.time.flicks() % s(2).flicks() == 0);
        }
        let beats = beats(&project, 0, 500);
        let plan = plan(
            &project,
            &material,
            &beats,
            &AutoEditSettings {
                length: None,
                ..settings(AutoEditPace::Medium, 1)
            },
        );
        assert!(plan.duration >= s(50), "ntsc {ntsc}: {:?}", plan.duration);
    }
}

#[test]
fn a_song_without_a_beat_is_cut_at_even_distances() {
    let project = project(20, &[60]);
    let material = material(&project);
    let mut whole = settings(AutoEditPace::Fast, 1);
    whole.length = None;
    let plan = plan(&project, &material, &[], &whole);
    assert_eq!(plan.bpm, None);
    assert_eq!(plan.duration, s(20));
    assert!(plan.segments.iter().all(|x| x.duration == s(1)));
}

proptest! {
    /// Any tempo, frame rate and place on the timeline: every cut is within half a frame of its beat, also
    /// after ten minutes, and no segment shows a scene cut or a bad picture.
    #[test]
    fn cuts_lie_on_the_beats_and_segments_inside_scenes(
        step in 250i64..1_500,
        first in 0i64..3_000,
        at in 0i64..5_000_000_000,
        rate in prop::sample::select(vec![(24, 1), (25, 1), (30_000, 1001), (30, 1), (60_000, 1001), (60, 1)]),
        cuts in prop::collection::btree_set(1i64..900_000, 0..60),
        bad in prop::collection::btree_set(0usize..900, 0..60),
        pace in prop::sample::select(vec![AutoEditPace::Fast, AutoEditPace::Medium, AutoEditPace::Slow]),
        whole: bool,
    ) {
        let mut project = project(600, &[900, 900, 7]);
        project.magnetic = false;
        project.settings.frame_rate = crate::FrameRate::new(rate.0, rate.1).unwrap();
        let mut before = color(0.0, 1.0);
        before.duration = Time(at + FLICKS_PER_SECOND);
        project.push_clip(MAIN, before);
        let mut material = material(&project);
        footage(&mut material[0]).cuts = cuts.iter().copied().map(ms).collect();
        for &i in &bad {
            footage(&mut material[1]).samples[i].rating = None;
        }
        let beats = beats(&project, first, step);
        let mut settings = settings(pace, 45);
        if whole {
            settings.length = None;
        }
        let plan = plan(&project, &material, &beats, &settings);
        prop_assert!(!plan.segments.is_empty());
        let main_end = end_of_main(&project);
        let frame = project.settings.frame_rate.frame_duration().flicks();
        let mut start = Time::ZERO;
        for segment in &plan.segments {
            prop_assert_eq!(segment.start, start);
            prop_assert!(segment.duration.flicks() > 0);
            start = start + segment.duration;
            let nearest = beats
                .iter()
                .map(|&b| (b - beats[0] - start).flicks().abs())
                .min()
                .unwrap();
            prop_assert!(2 * nearest <= frame + 1, "{} of {}", nearest, frame);
            prop_assert_eq!((main_end + start).flicks() % frame, 0);
            let item = material.iter().find(|m| m.media == segment.moment.media).unwrap();
            let footage = item.footage.as_ref().unwrap();
            let shown = segment.source_in..segment.source_in + segment.duration;
            prop_assert!(shown.start >= footage.range.start && shown.end <= footage.range.end);
            prop_assert!(!footage.cuts.iter().any(|c| shown.start < *c && *c < shown.end));
            prop_assert!(footage.samples_in(&shown).iter().all(|s| s.rating.is_some()));
        }
        prop_assert_eq!(plan.duration, start);
        if let Some(length) = settings.length {
            prop_assert!(plan.duration.flicks() <= length.flicks() + frame);
        }
        // No part of a medium twice.
        for (i, a) in plan.segments.iter().enumerate() {
            for b in &plan.segments[..i] {
                prop_assert!(
                    a.moment.media != b.moment.media
                        || a.source_in + a.duration <= b.source_in
                        || b.source_in + b.duration <= a.source_in
                );
            }
        }
    }
}
