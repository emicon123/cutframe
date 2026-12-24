use super::*;
use crate::command::test_support::{
    AUDIO, MAIN, OVERLAY, PushClip, color, empty, link, sound, video,
};
use crate::model::Clip;

const LOUD: f32 = -20.0;
const QUIET: f32 = -70.0;

fn ms(ms: i64) -> Time {
    Time(ms * FLICKS_PER_SECOND / 1000)
}

fn range(start: i64, end: i64) -> TimeRange {
    TimeRange::new(ms(start), ms(end))
}

/// Levels for `(milliseconds, level)` runs.
fn envelope(runs: &[(usize, f32)]) -> Vec<f32> {
    let run = |&(ms, level): &(usize, f32)| std::iter::repeat_n(level, ms / 10);
    runs.iter().flat_map(run).collect()
}

fn settings(min: i64, padding: i64) -> SilenceSettings {
    SilenceSettings {
        threshold_db: -45.0,
        min_silence: ms(min),
        padding: ms(padding),
    }
}

/// 50 fps: a frame is two windows.
fn detect(
    runs: &[(usize, f32)],
    covered: &[TimeRange],
    settings: SilenceSettings,
) -> Vec<TimeRange> {
    let rate = FrameRate::new(50, 1).unwrap();
    detect_silences(&envelope(runs), covered, &settings, rate)
}

#[test]
fn pauses_keep_their_padding_next_to_speech_only() {
    let runs = [
        (1000, QUIET),
        (1000, LOUD),
        (800, QUIET),
        (1000, LOUD),
        (600, QUIET),
    ];
    let all = [range(0, 4400)];
    assert_eq!(
        detect(&runs, &all, settings(500, 100)),
        [range(0, 900), range(2100, 2700), range(3900, 4400)]
    );
    // The length counts before the padding.
    assert_eq!(
        detect(&runs, &all, settings(700, 0)),
        [range(0, 1000), range(2000, 2800)]
    );
    assert_eq!(detect(&runs, &all, settings(800, 400)), [range(0, 600)]);
}

#[test]
fn a_click_in_a_pause_is_quiet_and_a_final_burst_is_speech() {
    let all = [range(0, 2650)];
    let click = [
        (1000, LOUD),
        (300, QUIET),
        (50, LOUD),
        (300, QUIET),
        (1000, LOUD),
    ];
    assert_eq!(detect(&click, &all, settings(500, 0)), [range(1000, 1640)]);
    // 60 ms is speech.
    let word = [
        (1000, LOUD),
        (300, QUIET),
        (60, LOUD),
        (300, QUIET),
        (1000, LOUD),
    ];
    assert_eq!(detect(&word, &all, settings(500, 0)), []);
    // The closure before a final "t" is short.
    let burst = [
        (1000, LOUD),
        (80, QUIET),
        (30, LOUD),
        (690, QUIET),
        (1000, LOUD),
    ];
    assert_eq!(
        detect(&burst, &[range(0, 2800)], settings(500, 0)),
        [range(1120, 1800)]
    );
}

#[test]
fn time_without_a_speech_clip_is_no_pause() {
    let runs = [(1000, LOUD), (3000, QUIET), (1000, LOUD)];
    let gap = [range(0, 2000), range(3000, 5000)];
    assert_eq!(
        detect(&runs, &gap, settings(500, 100)),
        [range(1100, 2000), range(3000, 3900)]
    );
    assert_eq!(detect(&runs, &[range(0, 1300)], settings(500, 0)), []);
    assert_eq!(detect(&runs, &[], settings(500, 0)), []);
    // Without any level at all.
    assert_eq!(
        detect(&[], &[range(0, 2000)], settings(500, 100)),
        [range(0, 2000)]
    );
}

#[test]
fn edges_round_inward_to_frames() {
    let runs = [(1000, LOUD), (1000, QUIET), (1000, LOUD)];
    let silences = detect_silences(
        &envelope(&runs),
        &[range(0, 3000)],
        &settings(500, 100),
        FrameRate::NTSC_30,
    );
    let frame = |n| Time::from_frames(n, FrameRate::NTSC_30);
    // 1.1 s is frame 32.97, 1.9 s is frame 56.94.
    assert_eq!(silences, [TimeRange::new(frame(33), frame(56))]);
}

#[test]
fn the_suggestion_lies_between_noise_and_speech() {
    let covered = [range(0, 4000)];
    let suggest = |runs: &[(usize, f32)]| suggest_threshold(&envelope(runs), &covered);
    let noisy = suggest(&[(1000, -50.0), (3000, -20.0)]);
    assert!((-45.0..=-30.0).contains(&noisy), "{noisy}");
    // All speech.
    assert_eq!(suggest(&[(4000, -20.0)]), -40.0);
    // Clamped, and digital silence does not count as noise.
    assert_eq!(suggest(&[(2000, -90.0), (2000, -10.0)]), -30.0);
    assert_eq!(suggest(&[(4000, -89.0)]), -60.0);
    assert_eq!(suggest(&[(4000, -90.0)]), -45.0);
    assert_eq!(suggest(&[]), -45.0);
    // Only covered windows count.
    let runs = [(2000, -20.0), (2000, -50.0)];
    assert_eq!(
        suggest_threshold(&envelope(&runs), &[range(0, 2000)]),
        -40.0
    );
}

#[test]
fn settings_have_ranges() {
    assert!(settings(500, 100).is_valid());
    for bad in [
        settings(99, 0),
        settings(10_001, 0),
        settings(500, -1),
        settings(500, 1001),
    ] {
        assert!(!bad.is_valid(), "{bad:?}");
    }
    for threshold_db in [-81.0, -9.0, f32::NAN] {
        let bad = SilenceSettings {
            threshold_db,
            ..settings(500, 0)
        };
        assert!(!bad.is_valid());
    }
}

#[test]
fn speech_tracks_are_the_ones_that_sound_and_detached_sound_forces_the_picture() {
    let mut p = empty();
    let mut silent = video(&p, 0.0, 2.0, 0.0);
    silent.audio = None;
    let v = p.push_clip(MAIN, silent);
    let a = p.push_clip(AUDIO, sound(&p, 0.0, 2.0, 0.0));
    link(&mut p, &[v, a]);
    p.push_clip(OVERLAY, color(0.0, 1.0));
    let mut loose = Track::new(TrackKind::Audio, "Audio 2");
    let b = sound(&p, 1.0, 1.0, 0.0);
    let b_id = b.id;
    loose.clips.push(b);
    p.tracks.push(loose);
    let listed = |p: &Project| -> Vec<_> {
        let index = |id| p.track_index(id).unwrap();
        let tracks = speech_tracks(p).into_iter();
        tracks
            .map(|s| (index(s.track), s.forces_main, s.is_default))
            .collect()
    };
    assert_eq!(
        listed(&p),
        [(MAIN, true, true), (AUDIO, true, false), (3, false, false)]
    );
    assert_eq!(speech_clips(&p, p.main_track), [a]);
    assert_eq!(speech_clips(&p, p.tracks[3].id), [b_id]);
    // Without the picture the topmost audio track is the default.
    p.tracks[AUDIO].muted = true;
    assert_eq!(listed(&p), [(3, false, true)]);
    p.tracks[3].volume = 0.0;
    assert_eq!(listed(&p), []);
}

#[test]
fn titles_linked_to_sound_are_no_speech_track() {
    let mut p = empty();
    let a = p.push_clip(AUDIO, sound(&p, 0.0, 2.0, 0.0));
    let mut text = Track::new(TrackKind::Text, "Text 1");
    let title = Clip::text("title", Time::ZERO, ms(500), "title");
    let ids = [a, title.id];
    text.clips.push(title);
    p.tracks.insert(0, text);
    link(&mut p, &ids);
    let tracks: Vec<_> = speech_tracks(&p).iter().map(|s| s.track).collect();
    assert_eq!(tracks, [p.tracks[AUDIO + 1].id]);
}

/// Budget (design §9): one slider step over an hour in 10 ms.
#[test]
#[ignore = "timing needs a release build: cargo test -p app-core --release -- --ignored silence_timing"]
fn detect_silence_timing() {
    let runs: Vec<_> = (0..1200)
        .flat_map(|_| [(2200, LOUD), (800, QUIET)])
        .collect();
    // Speech is uneven: levels go up and down around it.
    let mut levels = envelope(&runs);
    for (i, level) in levels.iter_mut().enumerate() {
        *level += ((i * 7919) % 23) as f32;
    }
    let covered = [range(0, 3_600_000)];
    let started = std::time::Instant::now();
    let runs = 50;
    for _ in 0..runs {
        let found = detect_silences(&levels, &covered, &settings(500, 100), FrameRate::FPS_30);
        assert_eq!(found.len(), 1200);
    }
    let each = started.elapsed() / runs;
    let started = std::time::Instant::now();
    suggest_threshold(&levels, &covered);
    println!(
        "detect_silences, 1 h: {each:?}; suggest_threshold: {:?}",
        started.elapsed()
    );
    assert!(each <= std::time::Duration::from_millis(10), "{each:?}");
}
