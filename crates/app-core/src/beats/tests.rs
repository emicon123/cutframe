//! The beat tracker on made-up onset strengths; real audio goes through it in
//! `engine/tests/beats.rs`.

use super::*;

const MS: i64 = FLICKS_PER_SECOND / 1000;

/// Onset strengths of `seconds` with a peak of a height at each `(time in seconds, height)`, one
/// value wide as the engine's are, over a floor of noise.
fn onsets(seconds: f64, noise: f64, hits: &[(f64, f64)]) -> Vec<f32> {
    let mut seed = 1u32;
    let mut out: Vec<f64> = (0..(seconds * RATE) as usize)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            noise * f64::from(seed >> 8) / f64::from(1 << 24)
        })
        .collect();
    for &(time, height) in hits {
        let at = time * RATE;
        for i in (at as usize).saturating_sub(4)..(at as usize + 5).min(out.len()) {
            out[i] += height * (-0.5 * (i as f64 - at).powi(2)).exp();
        }
    }
    out.into_iter().map(|v| v as f32).collect()
}

/// Beats every `60 / bpm` s from `first` until `end`.
fn grid(bpm: f64, first: f64, end: f64) -> Vec<f64> {
    (0..)
        .map(|i| first + 60.0 / bpm * f64::from(i))
        .take_while(|&t| t < end)
        .collect()
}

fn assert_beats(found: &[Time], expected: &[f64], tolerance_ms: i64) {
    let expected: Vec<Time> = expected
        .iter()
        .map(|t| Time((t * FLICKS_PER_SECOND as f64) as i64))
        .collect();
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for (f, e) in found.iter().zip(&expected) {
        let off = (*f - *e).flicks().abs();
        assert!(off <= tolerance_ms * MS, "beat at {e:?} found at {f:?}");
    }
}

#[test]
fn every_beat_of_a_steady_piece_is_found_at_common_tempos() {
    for bpm in [70.0, 87.0, 100.0, 120.0, 128.0, 140.0, 160.0] {
        let beats = grid(bpm, 0.33, 60.0);
        let hits: Vec<_> = beats.iter().map(|&t| (t, 1.0)).collect();
        assert_beats(&detect_beats(&onsets(60.0, 0.2, &hits)), &beats, 6);
    }
}

#[test]
fn a_slow_waltz_keeps_its_three_beats() {
    // A bass note on one, a chord on two and nothing on three, like Satie's first Gymnopedie: four
    // beats of 103 BPM last as long as such a bar.
    let beats = grid(77.0, 0.4, 90.0);
    let hits: Vec<_> = beats
        .iter()
        .enumerate()
        .filter(|(i, _)| i % 3 != 2)
        .map(|(i, &t)| (t, if i % 3 == 0 { 1.0 } else { 0.7 }))
        .collect();
    assert_beats(&detect_beats(&onsets(90.0, 0.1, &hits)), &beats, 12);
}

#[test]
fn a_very_fast_piece_gets_every_second_beat() {
    let hits: Vec<_> = grid(174.0, 0.33, 60.0).iter().map(|&t| (t, 1.0)).collect();
    let found = detect_beats(&onsets(60.0, 0.2, &hits));
    let step = (found[found.len() - 1] - found[0]).as_seconds_f64() / (found.len() - 1) as f64;
    assert!((60.0 / step - 87.0).abs() < 0.1, "{step}");
}

#[test]
fn hits_between_the_beats_do_not_move_or_double_them() {
    // Eighth-note hats, louder every other beat (backbeat).
    let beats = grid(120.0, 0.5, 60.0);
    let mut hits = Vec::new();
    for (i, &t) in beats.iter().enumerate() {
        hits.push((t, if i % 2 == 0 { 1.0 } else { 1.4 }));
        hits.push((t + 0.25, 0.5));
    }
    assert_beats(&detect_beats(&onsets(60.0, 0.2, &hits)), &beats, 6);
}

/// Hits in sixteenths of a 4/4 bar, `(place, height)`, repeated at `bpm` for 90 s from 0.5 s.
fn bars(bpm: f64, bar: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let sixteenth = 15.0 / bpm;
    grid(bpm / 4.0, 0.5, 90.0)
        .into_iter()
        .flat_map(|start| bar.iter().map(move |&(at, h)| (start + at * sixteenth, h)))
        .collect()
}

#[test]
fn syncopated_accents_do_not_set_the_tempo() {
    // Accents 3-3-3-3-4 and 6-6-4 sixteenths apart over a quieter beat, as in two real songs that
    // were read as 109 instead of 82 and 80 instead of 120 BPM (2026-12-25).
    let swung = [0.0, 3.0, 6.0, 9.0, 12.0].map(|at| (at, 1.0));
    let tresillo = [0.0, 6.0, 12.0].map(|at| (at, 1.0));
    let pulse = [0.0, 4.0, 8.0, 12.0].map(|at| (at, 0.6));
    for (bpm, accents) in [(82.0, &swung[..]), (120.0, &tresillo[..])] {
        let hits = bars(bpm, &[accents, &pulse[..]].concat());
        let found = detect_beats(&onsets(90.0, 0.2, &hits));
        let beats = grid(bpm, 0.5, 90.0);
        assert_beats(&found, &beats[..found.len()], 11);
        assert!(beats.len() - found.len() < 4, "{} beats", found.len());
    }
}

#[test]
fn a_quiet_passage_of_off_beats_does_not_shift_the_beat() {
    let beats = grid(150.0, 0.5, 120.0);
    let hits: Vec<_> = beats
        .iter()
        .map(|&t| {
            if (50.0..80.0).contains(&t) {
                (t + 0.2, 0.6)
            } else {
                (t, 1.0)
            }
        })
        .collect();
    assert_beats(&detect_beats(&onsets(120.0, 0.2, &hits)), &beats, 6);
}

#[test]
fn a_missing_beat_is_filled_in_and_a_drifting_tempo_is_followed() {
    let mut beats = Vec::new();
    let mut at = 0.4;
    for i in 0..100 {
        beats.push(at);
        // Between 116 and 124 BPM and back.
        at += 0.5 + 0.017 * (f64::from(i) / 12.0).sin();
    }
    let present = beats.iter().enumerate().filter(|(i, _)| i % 9 != 4);
    let hits: Vec<_> = present.map(|(_, &t)| (t, 1.0)).collect();
    let found = detect_beats(&onsets(at, 0.2, &hits));
    assert_beats(&found, &beats, 25);
}

#[test]
fn a_quiet_beginning_and_end_have_no_beats() {
    let beats = grid(120.0, 10.0, 40.0);
    let hits: Vec<_> = beats.iter().map(|&t| (t, 1.0)).collect();
    assert_beats(&detect_beats(&onsets(50.0, 0.0, &hits)), &beats, 6);
}

#[test]
fn noise_silence_and_scraps_have_no_beat() {
    assert_eq!(detect_beats(&[]), []);
    assert_eq!(detect_beats(&[1.0; 5]), []);
    assert_eq!(detect_beats(&onsets(30.0, 0.0, &[])), []);
    assert_eq!(detect_beats(&onsets(60.0, 1.0, &[])), []);
    // Hits like syllables: no steady distance.
    let mut at = 0.0;
    let mut hits = Vec::new();
    for i in 0..200u32 {
        at += 0.12 + f64::from(i * 7919 % 97) / 97.0 * 0.5;
        hits.push((at, 1.0));
    }
    assert_eq!(detect_beats(&onsets(at, 0.2, &hits)), []);
}

#[test]
fn a_choice_counts_from_one_and_starts_inside_its_step() {
    let choice = |every, offset| BeatChoice {
        track: TrackId::new(),
        every,
        offset,
    };
    assert!(choice(1, 0).is_valid());
    assert!(choice(4, 3).is_valid());
    assert!(!choice(4, 4).is_valid());
    assert!(!choice(0, 0).is_valid());
    assert!(!choice(65, 0).is_valid());
}
