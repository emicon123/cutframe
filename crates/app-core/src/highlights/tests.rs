use proptest::prelude::*;

use super::*;
use crate::captions::CaptionWord;
use crate::command::test_support::{MAIN, PushClip, empty, video};
use crate::model::{ClipFields, Track};
use crate::moments::Sample;

const LOUD: f32 = -20.0;
const QUIET: f32 = -70.0;

fn s(seconds: i64) -> Time {
    Time::from_seconds(seconds)
}

fn ms(ms: i64) -> Time {
    Time(ms * FLICKS_PER_SECOND / 1000)
}

/// One clip that shows all of a video of `seconds`, at 3 s of the timeline.
fn recording(seconds: i64) -> (Project, Clip) {
    let mut project = empty();
    project.magnetic = false;
    project.media[0].info.duration = Some(s(seconds));
    let clip = video(&project, 3.0, seconds as f64, 0.0);
    project.push_clip(MAIN, clip.clone());
    project.validate().unwrap();
    (project, clip)
}

fn footage(seconds: i64, rating: impl Fn(i64) -> Option<f32>) -> Footage {
    let sample = |k: i64| Sample {
        time: s(2 * k),
        rating: rating(2 * k),
        face: false,
        change: 0.05,
    };
    Footage {
        range: Time::ZERO..s(seconds),
        samples: (0..(seconds + 1) / 2).map(sample).collect(),
        cuts: Vec::new(),
    }
}

/// Speech for 3.5 s, then a pause of half a second, over and over; silent where `silent`.
fn talk(seconds: i64, silent: impl Fn(i64) -> bool) -> Vec<f32> {
    (0..seconds * 100)
        .map(|w| {
            if silent(w / 100) || w % 400 >= 350 {
                QUIET
            } else {
                LOUD
            }
        })
        .collect()
}

fn settings(seconds: i64, count: u32) -> HighlightSettings {
    HighlightSettings {
        max_length: s(seconds),
        count,
    }
}

/// How much of `range` lies in `from..to` seconds.
fn inside(range: TimeRange, from: i64, to: i64) -> Time {
    (range.end.min(s(to)) - range.start.max(s(from))).max(Time::ZERO)
}

#[test]
fn a_ten_minute_talk_gives_fragments_that_are_not_silent_or_blurred() {
    let (project, clip) = recording(600);
    let envelope = talk(600, |t| (120..180).contains(&t));
    let footage = footage(600, |t| (!(300..360).contains(&t)).then_some(0.6));
    for length in [15, 30, 60] {
        let list = find_highlights(&project, &clip, &footage, &envelope, &settings(length, 5));
        assert!(list.has_sound && !list.has_transcript);
        assert_eq!(list.highlights.len(), 5, "{length} s");
        for highlight in &list.highlights {
            let range = highlight.range;
            let long = range.end - range.start;
            assert!(long <= s(length) && long >= Time(s(length).flicks() / 10 * 6));
            assert!(inside(range, 120, 180) < LONG_PAUSE, "{range:?}");
            assert!(5 * inside(range, 300, 360).flicks() <= long.flicks() + s(4).flicks());
            // Speech runs from 0 to 3.5 s of every 4 s.
            let at = |t: Time| t.flicks().rem_euclid(s(4).flicks());
            let start = at(range.start);
            assert!(start == 0 || start >= ms(3_850).flicks(), "{range:?}");
            assert!((ms(3_550).flicks()..=ms(3_650).flicks()).contains(&at(range.end)));
            assert_eq!(highlight.text, None);
        }
    }
}

#[test]
fn the_livelier_and_better_looking_part_comes_first_and_says_why() {
    let (project, clip) = recording(300);
    let mut envelope = talk(300, |_| false);
    for level in &mut envelope[10_000..14_000] {
        if *level == LOUD {
            *level = -8.0;
        }
    }
    let mut footage = footage(300, |t| {
        Some(if (100..140).contains(&t) { 0.9 } else { 0.4 })
    });
    footage.samples[60].rating = Some(0.95);
    let list = find_highlights(&project, &clip, &footage, &envelope, &settings(30, 3));
    let best = &list.highlights[0];
    assert!(inside(best.range, 100, 140) > s(17), "{:?}", best.range);
    assert_eq!(best.picture, s(120));
    assert_eq!(
        best.reasons,
        [HighlightReason::Lively, HighlightReason::Picture]
    );
}

fn with_captions(project: &mut Project, sentences: impl Iterator<Item = (Time, &'static str)>) {
    let mut track = Track::new(TrackKind::Caption, "Captions");
    for (start, text) in sentences {
        let mut words = Vec::new();
        let mut byte = 0;
        for (i, word) in text.split(' ').enumerate() {
            let at = ms(400 * i as i64);
            words.push(CaptionWord {
                start: at,
                end: at + ms(390),
                byte_start: byte,
                byte_end: byte + word.len() as u32,
            });
            byte += word.len() as u32 + 1;
        }
        let mut clip = Clip::from(ClipFields {
            ..Clip::text("line", start, ms(3_500), text).into()
        });
        if let crate::model::ClipSource::Text { words: own, .. } = &mut clip.source {
            *own = words;
        }
        track.clips.push(clip);
    }
    project.tracks.insert(0, track);
    project.validate().unwrap();
}

#[test]
fn with_captions_fragments_are_whole_sentences_and_begin_with_their_words() {
    let (mut project, clip) = recording(120);
    // Two lines make one sentence.
    let lines = (0..30).map(|i| {
        let text = if i % 2 == 0 {
            "this is how it all begins"
        } else {
            "and here is how it ends."
        };
        (clip.start + s(4 * i), text)
    });
    with_captions(&mut project, lines);
    let envelope = talk(120, |_| false);
    let footage = footage(120, |_| Some(0.5));
    let list = find_highlights(&project, &clip, &footage, &envelope, &settings(30, 3));
    assert!(list.has_transcript);
    assert_eq!(list.highlights.len(), 3);
    for highlight in &list.highlights {
        let text = highlight.text.as_deref().unwrap();
        assert_eq!(text, "this is how it all begins and here is how it ends.");
        let after = highlight.range.end.flicks().rem_euclid(s(8).flicks());
        assert!(after > s(7).flicks(), "{:?}", highlight.range);
    }

    // Captions over less than half of the clip say nothing about the rest.
    project.tracks[0].clips.truncate(10);
    let list = find_highlights(&project, &clip, &footage, &envelope, &settings(30, 3));
    assert!(!list.has_transcript);
    assert!(list.highlights.iter().all(|h| h.text.is_none()));
}

#[test]
fn without_sound_the_scenes_give_the_edges() {
    let (project, clip) = recording(100);
    let mut footage = footage(100, |_| Some(0.5));
    footage.cuts = [5, 30, 65, 90].map(s).into();
    // The jump to another scene is not movement, which would favour fragments over a cut.
    for sample in &mut footage.samples {
        if [6, 30, 66, 90].map(s).contains(&sample.time) {
            sample.change = 1.5;
        }
    }
    for envelope in [Vec::new(), vec![-80.0; 10_000]] {
        let list = find_highlights(&project, &clip, &footage, &envelope, &settings(30, 2));
        assert!(!list.has_sound);
        assert_eq!(list.highlights.len(), 2);
        for highlight in &list.highlights {
            let edges = [highlight.range.start, highlight.range.end];
            assert!(edges.iter().all(|e| footage.cuts.contains(e)), "{edges:?}");
        }
    }
}

#[test]
fn a_scene_cut_in_the_pause_is_the_edge() {
    let (project, clip) = recording(24);
    // Speech, a pause at 4.0..5.0 s, speech, a pause at 20.0..21.0 s, speech.
    let quiet = |w: usize| (400..500).contains(&w) || (2_000..2_100).contains(&w);
    let envelope: Vec<f32> = (0..2_400)
        .map(|w| if quiet(w) { QUIET } else { LOUD })
        .collect();
    let mut footage = footage(24, |_| Some(0.5));
    footage.cuts = vec![ms(4_500), ms(20_500)];
    let list = find_highlights(&project, &clip, &footage, &envelope, &settings(16, 1));
    // The frame that shows the cut: sampled in its middle.
    assert_eq!(
        list.highlights[0].range,
        TimeRange::new(ms(4_500), ms(20_500))
    );
}

#[test]
fn a_steady_noise_and_a_short_clip_are_handled() {
    let (project, clip) = recording(60);
    let noise = vec![-25.0; 6_000];
    let footage = footage(60, |_| Some(0.5));
    let list = find_highlights(&project, &clip, &footage, &noise, &settings(15, 3));
    assert_eq!(list.highlights.len(), 3, "whole seconds are edges");
    let (project, clip) = recording(5);
    let list = find_highlights(&project, &clip, &footage, &noise[..500], &settings(15, 3));
    assert!(list.highlights.is_empty());
}

#[test]
fn a_faster_backward_clip_finds_its_pictures() {
    let (mut project, _) = recording(200);
    let clip =
        crate::command::test_support::with_speed(video(&project, 3.0, 100.0, 0.0), 200, true);
    project.tracks[MAIN].clips = vec![clip.clone()];
    project.validate().unwrap();
    // Good pictures at the media's 20..60 s: shown from 70 to 90 s.
    let footage = footage(200, |t| Some(if (20..60).contains(&t) { 0.9 } else { 0.3 }));
    let list = find_highlights(&project, &clip, &footage, &[], &settings(20, 1));
    let best = &list.highlights[0];
    assert!(inside(best.range, 70, 90) >= s(12), "{:?}", best.range);
    assert!((s(20)..s(60)).contains(&best.picture));
}

#[test]
fn settings_have_limits() {
    assert!(settings(10, 1).is_valid() && settings(180, 10).is_valid());
    for bad in [
        settings(9, 1),
        settings(181, 1),
        settings(30, 0),
        settings(30, 11),
    ] {
        assert!(!bad.is_valid(), "{bad:?}");
    }
}

proptest! {
    /// Whatever the sound and the pictures: every fragment keeps the rules, none overlap, and the same
    /// input gives the same list.
    #[test]
    fn fragments_keep_the_rules(
        runs in prop::collection::vec((5usize..700, -80.0f32..-10.0), 1..120),
        ratings in prop::collection::vec(prop::option::weighted(0.8, 0.0f32..1.0), 100),
        cuts in prop::collection::btree_set(1i64..200_000, 0..12),
        length in 10i64..60,
        count in 1u32..=10,
        ntsc: bool,
    ) {
        let (mut project, clip) = recording(200);
        if ntsc {
            project.settings.frame_rate = crate::FrameRate::new(30_000, 1001).unwrap();
        }
        let mut envelope: Vec<f32> = runs
            .iter()
            .flat_map(|&(n, level)| std::iter::repeat_n(level, n))
            .collect();
        envelope.resize(20_000, -75.0);
        let mut footage = footage(200, |t| ratings[(t / 2) as usize]);
        footage.cuts = cuts.into_iter().map(ms).collect();
        let settings = settings(length, count);
        let list = find_highlights(&project, &clip, &footage, &envelope, &settings);
        prop_assert_eq!(
            &list,
            &find_highlights(&project, &clip, &footage, &envelope, &settings)
        );
        prop_assert!(list.highlights.len() <= count as usize);
        let whole = [TimeRange::new(Time::ZERO, clip.duration)];
        let pauses = if list.has_sound {
            let every = SilenceSettings {
                threshold_db: suggest_threshold(&envelope, &whole),
                min_silence: MIN_PAUSE,
                padding: Time::ZERO,
            };
            detect_silences(&envelope, &whole, &every, project.settings.frame_rate)
        } else {
            Vec::new()
        };
        for (i, highlight) in list.highlights.iter().enumerate() {
            let range = highlight.range;
            let long = range.end - range.start;
            prop_assert!(range.start >= Time::ZERO && range.end <= clip.duration);
            prop_assert!(long <= settings.max_length);
            prop_assert!(10 * long.flicks() >= 6 * settings.max_length.flicks() - 10);
            let frame = project.settings.frame_rate.frame_duration().flicks();
            prop_assert_eq!(range.start.flicks() % frame, 0);
            prop_assert_eq!(range.end.flicks() % frame, 0);
            let paused: Vec<Time> = pauses
                .iter()
                .map(|p| (p.end.min(range.end) - p.start.max(range.start)).max(Time::ZERO))
                .collect();
            prop_assert!(paused.iter().all(|p| *p < LONG_PAUSE));
            let sum: i64 = paused.iter().map(|p| p.flicks()).sum();
            prop_assert!(sum as f64 <= 0.4001 * long.flicks() as f64);
            let samples = footage.samples_in(&(range.start..range.end));
            prop_assert!(samples[0].rating.is_some());
            let bad = samples.iter().filter(|s| s.rating.is_none()).count();
            prop_assert!(5 * bad <= samples.len());
            prop_assert!(samples.iter().any(|s| s.time == highlight.picture));
            for other in &list.highlights[..i] {
                prop_assert!(range.end <= other.range.start || other.range.end <= range.start);
            }
        }
    }
}
