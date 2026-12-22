use proptest::prelude::*;

use super::*;
use crate::command::test_support::*;
use crate::{Document, EditPhase, SpeedCurvePreset};

fn set_speed(clips: Vec<ClipId>, percent: u16) -> SetClipSpeed {
    SetClipSpeed::new(clips, speed(percent))
}

#[test]
fn speed_keeps_the_start_and_the_source_range_and_ripples_the_main_track() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.5));
    let c = p.push_clip(MAIN, color(4.0, 2.0));
    // Over the card, 1 s into it.
    let o = p.push_clip(OVERLAY, color(5.0, 0.5));
    let after = assert_reversible(&mut set_speed(vec![v], 200), &p);
    let fast = clip(&after, v);
    assert_eq!((fast.start, fast.duration), (t(0.0), t(2.0)));
    assert_eq!(
        (fast.source_in(), fast.source_end()),
        (t(0.5), Some(t(4.5)))
    );
    assert_eq!(fast.speed(), speed(200));
    assert_eq!(clip(&after, c).start, t(2.0));
    assert_eq!(
        clip(&after, o).start,
        t(3.0),
        "the overlay follows its card"
    );

    let after = assert_reversible(&mut set_speed(vec![v], 50), &p);
    assert_eq!(clip(&after, v).duration, t(8.0));
    assert_eq!(clip(&after, c).start, t(8.0));
}

#[test]
fn followers_keep_their_content_moment_of_a_sped_up_clip() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    // Over source second 2 of the video.
    let o = p.push_clip(OVERLAY, color(2.0, 0.5));
    let after = assert_reversible(&mut set_speed(vec![v], 200), &p);
    assert_eq!(clip(&after, o).start, t(1.0));
    let after = assert_reversible(&mut set_speed(vec![v], 400), &p);
    assert_eq!(clip(&after, o).start, t(0.5));
}

#[test]
fn a_linked_pair_changes_together() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let s = p.push_clip(AUDIO, sound(&p, 0.0, 4.0, 0.0));
    link(&mut p, &[v, s]);
    let after = assert_reversible(&mut set_speed(vec![v], 200), &p);
    for id in [v, s] {
        let c = clip(&after, id);
        assert_eq!((c.duration, c.speed()), (t(2.0), speed(200)));
    }
}

#[test]
fn a_speed_that_runs_into_a_neighbour_off_the_magnetic_track_fails() {
    let mut p = empty();
    p.push_clip(MAIN, color(0.0, 8.0));
    let a = p.push_clip(OVERLAY, video(&p, 0.0, 2.0, 0.0));
    p.push_clip(OVERLAY, color(2.0, 2.0));
    assert_eq!(
        try_apply(&p, set_speed(vec![a], 50)),
        Err(CommandError::Overlap)
    );
    // Speeding up leaves room.
    assert!(try_apply(&p, set_speed(vec![a], 200)).is_ok());

    let mut p = empty();
    p.magnetic = false;
    let v = p.push_clip(MAIN, video(&p, 0.0, 2.0, 0.0));
    p.push_clip(MAIN, color(3.0, 2.0));
    assert_eq!(
        try_apply(&p, set_speed(vec![v], 50)),
        Err(CommandError::Overlap)
    );
    assert!(
        try_apply(&p, set_speed(vec![v], 80)).is_ok(),
        "2.5 s still fits"
    );
}

#[test]
fn a_clip_shorter_than_one_frame_is_invalid() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 0.5, 0.0));
    // 0.5 s at 100x is 5 ms, under a 30 fps frame.
    assert_eq!(
        try_apply(&p, set_speed(vec![v], 10_000)),
        Err(CommandError::InvalidValue)
    );
    assert!(
        try_apply(&p, set_speed(vec![v], 1_000)).is_ok(),
        "50 ms is enough"
    );
}

#[test]
fn only_video_and_audio_media_change_speed() {
    let mut p = empty();
    let i = p.push_clip(MAIN, image(&p, 0.0, 2.0));
    let v = p.push_clip(MAIN, video(&p, 2.0, 2.0, 0.0));
    let c = p.push_clip(MAIN, color(4.0, 1.0));
    let after = assert_reversible(&mut set_speed(vec![i, v, c], 200), &p);
    assert_eq!(clip(&after, i), clip(&p, i));
    assert_eq!(clip(&after, v).duration, t(1.0));
    assert_eq!(
        try_apply(&p, set_speed(vec![i, c], 200)),
        Err(CommandError::PropertyNotApplicable)
    );
    assert_eq!(
        try_apply(&p, set_speed(vec![], 200)),
        Err(CommandError::NothingToEdit)
    );
}

#[test]
fn a_reversed_clip_keeps_the_top_of_its_range() {
    let mut p = empty();
    let v = p.push_clip(MAIN, with_speed(video(&p, 0.0, 3.0, 1.0), 100, true));
    let first = clip(&p, v).source_time(Time::ZERO);
    let after = assert_reversible(&mut set_speed(vec![v], 300), &p);
    let fast = clip(&after, v);
    assert_eq!(fast.duration, t(1.0));
    assert_eq!(fast.source_end(), Some(t(4.0)));
    assert_eq!(fast.source_time(Time::ZERO), first, "the first frame stays");
}

#[test]
fn fades_shrink_with_the_clip() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let audio = p.tracks[MAIN].clips[0].audio.as_mut().unwrap();
    audio.fade_in = t(3.0);
    audio.fade_out = t(1.0);
    let after = assert_reversible(&mut set_speed(vec![v], 200), &p);
    let audio = clip(&after, v).audio.as_ref().unwrap();
    assert_eq!((audio.fade_in, audio.fade_out), (t(2.0), Time::ZERO));
}

#[test]
fn locked_targets_fail() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let s = p.push_clip(AUDIO, sound(&p, 0.0, 4.0, 0.0));
    link(&mut p, &[v, s]);
    p.tracks[AUDIO].locked = true;
    assert_eq!(
        try_apply(&p, set_speed(vec![v], 200)),
        Err(CommandError::TrackLocked(p.tracks[AUDIO].id))
    );
    assert_eq!(
        try_apply(&p, SetClipReverse::new(vec![v], true)),
        Err(CommandError::TrackLocked(p.tracks[AUDIO].id))
    );
}

#[test]
fn a_speed_drag_is_one_history_entry_and_changes_report_no_op() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let c = p.push_clip(MAIN, color(4.0, 1.0));
    assert!(!set_speed(vec![v], 100).changes(&p).unwrap());
    assert!(set_speed(vec![v], 150).changes(&p).unwrap());
    let mut doc = Document::new(p.clone());
    for percent in [150, 200, 400] {
        doc.edit(EditPhase::Update, Box::new(set_speed(vec![v], percent)))
            .unwrap();
        // Every update starts from the base, so nothing accumulates.
        assert_eq!(
            clip(doc.project(), v).duration,
            speed(percent).timeline_floor(t(4.0))
        );
        assert_eq!(clip(doc.project(), c).start, clip(doc.project(), v).end());
    }
    doc.edit(EditPhase::Commit, Box::new(set_speed(vec![v], 200)))
        .unwrap();
    assert_eq!(doc.history_len(), 1);
    assert_eq!(doc.undo_label(), Some(HistoryLabel::SetClipSpeed));
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
}

#[test]
fn reverse_moves_nothing_and_keeps_link_groups_in_step() {
    let mut p = empty();
    let v = p.push_clip(MAIN, with_speed(video(&p, 0.0, 2.0, 0.5), 200, false));
    let s = p.push_clip(AUDIO, with_speed(sound(&p, 0.0, 2.0, 0.5), 200, false));
    link(&mut p, &[v, s]);
    let o = p.push_clip(OVERLAY, color(1.0, 0.5));
    let after = assert_reversible(&mut SetClipReverse::new(vec![s], true), &p);
    for id in [v, s] {
        let (old, new) = (clip(&p, id), clip(&after, id));
        assert!(new.reversed());
        assert_eq!(
            (new.start, new.duration, new.source_in(), new.source_end()),
            (old.start, old.duration, old.source_in(), old.source_end())
        );
    }
    assert_eq!(clip(&after, o), clip(&p, o));
    assert!(!SetClipReverse::new(vec![v], true).changes(&after).unwrap());
    assert!(SetClipReverse::new(vec![v], false).changes(&after).unwrap());
    let i = p.push_clip(OVERLAY, image(&p, 3.0, 1.0));
    assert_eq!(
        try_apply(&p, SetClipReverse::new(vec![i], true)),
        Err(CommandError::PropertyNotApplicable)
    );
}

proptest! {
    /// 1x -> s -> 1x shortens the duration by at most `p / 100` flicks (not at all below 1x),
    /// never lengthens it, and never widens the used source range.
    #[test]
    fn a_speed_round_trip_keeps_the_duration(
        duration_ms in 40i64..4_000,
        percent in Speed::MIN..=Speed::MAX,
        reverse in any::<bool>(),
    ) {
        let mut p = empty();
        let d = Time(duration_ms * S / 1000);
        let v = p.push_clip(MAIN, with_speed(video(&p, 0.0, 0.1, 0.25), 100, reverse));
        p.tracks[MAIN].clips[0].duration = d;
        let Ok(fast) = try_apply(&p, set_speed(vec![v], percent)) else {
            // Only a clip under one frame at that speed fails.
            prop_assert!(speed(percent).timeline_floor(d) < p.settings.frame_rate.frame_duration());
            return Ok(());
        };
        let back = try_apply(&fast, set_speed(vec![v], 100)).unwrap();
        let lost = (d - clip(&back, v).duration).flicks();
        prop_assert!((0..=i64::from(percent) / 100).contains(&lost), "lost {}", lost);
        let range = |p: &Project| (clip(p, v).source_in(), clip(p, v).source_end().unwrap());
        let ((a0, e0), (a1, e1)) = (range(&p), range(&back));
        prop_assert!(a0 <= a1 && e1 <= e0, "the used range never grows");
    }
}

#[test]
fn the_sound_of_a_later_main_clip_moves_with_it() {
    let mut p = empty();
    let a = p.push_clip(MAIN, video(&p, 0.0, 2.0, 0.0));
    let b = p.push_clip(MAIN, video(&p, 2.0, 2.0, 0.0));
    let sa = p.push_clip(AUDIO, sound(&p, 0.0, 2.0, 0.0));
    let sb = p.push_clip(AUDIO, sound(&p, 2.0, 2.0, 0.0));
    link(&mut p, &[a, sa]);
    link(&mut p, &[b, sb]);
    let after = assert_reversible(&mut set_speed(vec![a, b], 200), &p);
    assert_eq!(clip(&after, b).start, t(1.0));
    assert_eq!(clip(&after, sb).start, t(1.0), "in sync with its video");
    assert_eq!(clip(&after, sb).duration, t(1.0));
}

// ---- Speed curves (design `compound-group-speed-curves.md` §3.3, §9) --------------------------

fn preset(clips: Vec<ClipId>, preset: SpeedCurvePreset) -> SetSpeedCurve {
    SetSpeedCurve::new(clips, &SpeedCurveChoice::Preset { preset }).unwrap()
}

fn custom(points: &[(u16, u16)]) -> SpeedCurveChoice {
    SpeedCurveChoice::Custom {
        points: points
            .iter()
            .map(|&(x, percent)| CurvePoint {
                x,
                speed: speed(percent),
            })
            .collect(),
    }
}

#[test]
fn a_curve_keeps_the_start_and_the_range_and_ripples_the_main_track() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.5));
    let s = p.push_clip(AUDIO, sound(&p, 0.0, 4.0, 0.5));
    link(&mut p, &[v, s]);
    let c = p.push_clip(MAIN, color(4.0, 2.0));
    let o = p.push_clip(OVERLAY, color(5.0, 0.5));
    // Over source second 2.5 of the video.
    let b = p.push_clip(OVERLAY, color(2.0, 0.5));
    // 100 % to 300 % evenly: mean 200 %, so 4 s of source take 2 s.
    let curve = custom(&[(0, 100), (10_000, 300)]);
    let mut command = SetSpeedCurve::new(vec![v], &curve).unwrap();
    let after = assert_reversible(&mut command, &p);
    let curved = clip(&after, v);
    assert_eq!((curved.start, curved.duration), (t(0.0), t(2.0)));
    // The last flick at 300 % would play 3 flicks of source and shows one.
    assert_eq!(
        (curved.source_in(), curved.source_end()),
        (t(0.5), Some(t(4.5) - Time(2)))
    );
    assert_eq!(curved.speed(), Speed::NORMAL);
    assert_eq!(clip(&after, s).source, {
        let ClipSource::Media { media, .. } = clip(&p, s).source else {
            unreachable!()
        };
        let mut same = curved.source.clone();
        if let ClipSource::Media { media: m, .. } = &mut same {
            *m = media;
        }
        same
    });
    assert_eq!(clip(&after, s).duration, curved.duration, "in step");
    assert_eq!(clip(&after, c).start, t(2.0));
    assert_eq!(clip(&after, o).start, t(3.0));
    let moment = clip(&after, b).start;
    assert_eq!(curved.source_time(moment), Some(t(2.5)), "same content");
    // The same choice again changes nothing; another one does; a constant speed removes it.
    assert!(!command.changes(&after).unwrap());
    assert!(
        preset(vec![v], SpeedCurvePreset::Hero)
            .changes(&after)
            .unwrap()
    );
    let back = assert_reversible(&mut set_speed(vec![v], 100), &after);
    let back = clip(&back, v);
    assert_eq!(back.curve(), None);
    assert_eq!(back.duration, t(4.0) - Time(2));
}

#[test]
fn a_reversed_curve_keeps_its_first_frame() {
    let mut p = empty();
    let v = p.push_clip(MAIN, with_speed(video(&p, 0.0, 2.0, 0.5), 100, true));
    for kind in SpeedCurvePreset::ALL {
        let after = assert_reversible(&mut preset(vec![v], kind), &p);
        let (old, new) = (clip(&p, v), clip(&after, v));
        assert_eq!(new.source_end(), old.source_end(), "{kind:?}");
        assert_eq!(new.source_time(new.start), old.source_time(old.start));
        let lost = (new.source_in() - old.source_in()).flicks();
        assert!((0..100).contains(&lost), "{kind:?}: {lost} flicks unused");
    }
}

#[test]
fn keyframes_and_markers_stay_on_their_content() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let times = [t(0.0), t(1.0), t(2.0), t(3.5), t(4.0)];
    let c = &mut p.tracks[MAIN].clips[0];
    c.visual.as_mut().unwrap().opacity.keyframes = times
        .iter()
        .enumerate()
        .map(|(i, &time)| crate::Keyframe {
            time,
            value: i as f32 / 4.0,
            easing: crate::Easing::Linear,
        })
        .collect();
    c.markers = vec![crate::Marker {
        id: crate::MarkerId::new(),
        time: t(2.0),
        label: String::new(),
        color: crate::Rgba8::BLACK,
    }];
    for reverse in [false, true] {
        p.tracks[MAIN].clips[0] = with_speed(p.tracks[MAIN].clips[0].clone(), 100, reverse);
        let old = clip(&p, v).clone();
        let check = |new: &Clip| {
            let keys = &new.visual.as_ref().unwrap().opacity.keyframes;
            assert_eq!(keys.len(), times.len());
            for (key, &was) in keys.iter().zip(&times) {
                let want = old.content_at(old.start + was);
                let got = new.content_at(new.start + key.time);
                // At most the source one timeline flick covers (10 at 10x) or the unused rest.
                assert!((want - got).flicks().abs() < 100, "{want:?} vs {got:?}");
            }
            assert_eq!(keys[4].time, new.duration, "the last stays at the end");
            let marker = new.markers[0].time;
            assert_eq!(marker, keys[2].time);
        };
        let hero = assert_reversible(&mut preset(vec![v], SpeedCurvePreset::Hero), &p);
        check(clip(&hero, v));
        let flash = assert_reversible(&mut preset(vec![v], SpeedCurvePreset::FlashIn), &hero);
        check(clip(&flash, v));
        let constant = assert_reversible(&mut set_speed(vec![v], 200), &flash);
        check(clip(&constant, v));
    }
}

#[test]
fn curves_are_refused_where_speeds_are() {
    let mut p = empty();
    let i = p.push_clip(OVERLAY, image(&p, 0.0, 1.0));
    let short = p.push_clip(OVERLAY, video(&p, 2.0, 0.05, 0.0));
    let a = p.push_clip(OVERLAY, video(&p, 4.0, 1.0, 0.0));
    p.push_clip(OVERLAY, color(5.0, 1.0));
    use SpeedCurvePreset::{Bullet, Hero};
    assert_eq!(
        try_apply(&p, preset(vec![i], Hero)),
        Err(CommandError::PropertyNotApplicable)
    );
    assert_eq!(
        try_apply(&p, preset(vec![short], Bullet)),
        Err(CommandError::InvalidValue),
        "under one frame"
    );
    let slow = custom(&[(0, 100), (10_000, 50)]);
    assert_eq!(
        try_apply(&p, SetSpeedCurve::new(vec![a], &slow).unwrap()),
        Err(CommandError::Overlap)
    );
    for bad in [custom(&[(0, 100)]), custom(&[(0, 100), (10_000, 1001)])] {
        assert!(matches!(
            SetSpeedCurve::new(vec![a], &bad),
            Err(CommandError::InvalidValue)
        ));
    }
}

#[test]
fn split_and_trimmed_curves_keep_every_source_time() {
    use crate::command::{Edge, SplitClips, TrimClip};
    let mut p = empty();
    for reverse in [false, true] {
        p.tracks[MAIN].clips.clear();
        let v = p.push_clip(MAIN, with_speed(video(&p, 0.0, 3.0, 0.5), 100, reverse));
        let p = assert_reversible(&mut preset(vec![v], SpeedCurvePreset::Montage), &p);
        let whole = clip(&p, v).clone();
        let at = Time(whole.duration.flicks() * 2 / 5 + 7);
        let split = assert_reversible(&mut SplitClips::new(vec![v], at), &p);
        let halves = &split.tracks[MAIN].clips;
        assert_eq!(halves.len(), 2);
        for half in halves {
            for f in 0..=100 {
                let o = Time((half.duration.flicks() - 1) * f / 100);
                assert_eq!(
                    half.source_time(half.start + o),
                    whole.source_time(half.start + o)
                );
            }
        }
        // Trim the end in and out again: the clip is what it was.
        let mut trim = TrimClip::new(v, Edge::End, at, true);
        let short = assert_reversible(&mut trim, &p);
        assert_eq!(clip(&short, v).duration, at);
        let mut trim = TrimClip::new(v, Edge::End, whole.duration, true);
        let long = assert_reversible(&mut trim, &short);
        assert_eq!(clip(&long, v), &whole);
    }
}

proptest! {
    /// The clip a curve makes never uses more source than before, wastes far less than an audio
    /// sample (14 700 flicks), and re-applying the curve is a no-op.
    #[test]
    fn a_fitted_curve_uses_the_range(
        span_ms in 200i64..4_000,
        first in 10..=1000u16,
        rest in prop::collection::vec((100..600u16, 10..=1000u16), 0..14),
        last in 10..=1000u16,
        reverse in any::<bool>(),
    ) {
        let mut points = vec![(0, first)];
        for (step, percent) in rest {
            points.push((points[points.len() - 1].0 + step, percent));
        }
        points.push((10_000, last));
        let mut p = empty();
        let v = p.push_clip(MAIN, with_speed(video(&p, 0.0, 0.1, 0.25), 100, reverse));
        p.tracks[MAIN].clips[0].duration = Time(span_ms * S / 1000);
        let choice = custom(&points);
        let command = SetSpeedCurve::new(vec![v], &choice).unwrap();
        let Ok(after) = try_apply(&p, command) else { return Ok(()) };
        let (old, new) = (clip(&p, v), clip(&after, v));
        let waste = (old.source_span() - new.source_span()).flicks();
        prop_assert!((0..200).contains(&waste), "{waste} flicks unused");
        prop_assert!(!SetSpeedCurve::new(vec![v], &choice).unwrap().changes(&after).unwrap());
        // Constant again: at most the source of one flick at 10x is lost on the way.
        let back = try_apply(&after, set_speed(vec![v], 100)).unwrap();
        prop_assert!((old.duration - clip(&back, v).duration).flicks() < 200);
    }
}
