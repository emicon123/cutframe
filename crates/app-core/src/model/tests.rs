//! The source mapping (design `clip-speed-audio.md` §3.2, §9).

use proptest::prelude::*;

use super::*;

fn media_clip(start: i64, duration: i64, source_in: i64, percent: u16, reverse: bool) -> Clip {
    Clip::from(ClipFields {
        source: ClipSource::Media {
            media: MediaId(uuid::Uuid::nil()),
            source_in: Time(source_in),
            speed: Speed::new(percent).expect("valid speed"),
            reverse,
            loop_len: None,
            curve: None,
        },
        ..Clip::color("c", Time(start), Time(duration), Rgba8::BLACK).into()
    })
}

/// The part of `clip` from `offset` on for `duration`, where it is on the timeline.
fn part(clip: &Clip, offset: i64, duration: i64) -> Clip {
    Clip::from(ClipFields {
        source: clip.sub_source(Time(offset), Time(duration)),
        start: clip.start + Time(offset),
        duration: Time(duration),
        ..clip.clone().into()
    })
}

#[test]
fn normal_speed_equals_the_plain_mapping() {
    let clip = media_clip(1_000, 500, 7_000, 100, false);
    assert_eq!(clip.source_end(), Some(Time(7_500)));
    for t in [1_000, 1_001, 1_250, 1_499] {
        assert_eq!(clip.source_time(Time(t)), Some(Time(7_000 + t - 1_000)));
    }
    assert_eq!(clip.source_time(Time(999)), None);
    assert_eq!(clip.source_time(Time(1_500)), None);
    assert_eq!(part(&clip, 100, 400).source_in(), Time(7_100));
}

#[test]
fn speed_scales_the_used_range() {
    let double = media_clip(0, 1_000, 100, 200, false);
    assert_eq!(double.source_end(), Some(Time(2_100)));
    assert_eq!(double.source_time(Time(10)), Some(Time(120)));
    let half = media_clip(0, 1_001, 0, 50, false);
    assert_eq!(half.source_end(), Some(Time(501)), "ceil(1001 / 2)");
    assert_eq!(half.source_time(Time(3)), Some(Time(1)));
}

#[test]
fn reverse_starts_at_the_end_of_the_range() {
    let clip = media_clip(10, 1_000, 500, 100, true);
    assert_eq!(clip.source_end(), Some(Time(1_500)));
    assert_eq!(clip.source_time(Time(10)), Some(Time(1_499)));
    assert_eq!(clip.source_time(Time(1_009)), Some(Time(500)));
    let fast = media_clip(0, 333, 0, 300, true);
    assert_eq!(fast.source_end(), Some(Time(999)));
    assert!(fast.source_time(Time(332)) >= Some(Time(0)));
    assert_eq!(fast.source_time(Time(0)), Some(Time(998)));
}

#[test]
fn frame_sample_time_is_the_frame_centre() {
    let frame = FrameRate::FPS_30.frame_duration();
    let half = Time(frame.flicks() / 2);
    let clip = media_clip(0, frame.flicks() * 10, 12_345, 100, false);
    for n in 0..10 {
        let t_n = Time(frame.flicks() * n);
        assert_eq!(
            clip.frame_sample_time(t_n, frame),
            Some(clip.source_time(t_n).unwrap() + half)
        );
    }
    assert_eq!(
        clip.frame_sample_time(Time(frame.flicks() * 10), frame),
        None
    );
    // A clip ending mid-frame samples its last instant, never past its range.
    let short = media_clip(0, frame.flicks() / 4, 0, 100, false);
    assert_eq!(
        short.frame_sample_time(Time::ZERO, frame),
        Some(Time(frame.flicks() / 4 - 1))
    );
}

#[test]
fn freeze_holds_one_time() {
    let clip = Clip::from(ClipFields {
        source: ClipSource::Freeze {
            media: MediaId(uuid::Uuid::nil()),
            source_time: Time(42),
        },
        ..Clip::color("f", Time(100), Time(50), Rgba8::BLACK).into()
    });
    assert_eq!(clip.source_time(Time(100)), Some(Time(42)));
    assert_eq!(clip.source_time(Time(149)), Some(Time(42)));
    assert_eq!(clip.source_time(Time(150)), None);
    assert_eq!(clip.frame_sample_time(Time(120), Time(30)), Some(Time(42)));
    assert_eq!(clip.source_end(), None);
    assert_eq!(clip.source_in(), Time::ZERO);
    assert_eq!(clip.source.media(), Some(MediaId(uuid::Uuid::nil())));
    assert_eq!(clip.content_at(Time(120)), Time(20));
    assert_eq!(clip.offset_of_content(Time(20)), Time(20));
}

#[test]
fn extend_room_stops_at_the_media_limits() {
    let len = Time(10_000);
    // Forward 2x: 1 000..3 000 of 10 000 used.
    let clip = media_clip(0, 1_000, 1_000, 200, false);
    assert_eq!(clip.extend_room(len), (Time(500), Time(3_500)));
    // Reversed, the start edge reaches the top of the media, the end edge its start.
    let reversed = media_clip(0, 1_000, 1_000, 200, true);
    assert_eq!(reversed.extend_room(len), (Time(3_500), Time(500)));
    let card = Clip::color("c", Time(0), Time(10), Rgba8::BLACK);
    assert_eq!(card.extend_room(len), (Time(i64::MAX), Time(i64::MAX)));
}

/// A media clip and the length of its media.
fn any_clip() -> impl Strategy<Value = (Clip, Time)> {
    (
        0..1_000_000i64,
        1..1_000_000i64,
        0..1_000_000i64,
        Speed::MIN..=Speed::MAX,
        any::<bool>(),
        0..1_000_000i64,
    )
        .prop_map(|(start, duration, source_in, percent, reverse, slack)| {
            let clip = media_clip(start, duration, source_in, percent, reverse);
            let len = clip.source_end().unwrap() + Time(slack);
            (clip, len)
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Every instant of the clip maps inside the used range, forward non-decreasing and
    /// reversed non-increasing, and the content round-trips for speeds of 1x and above.
    #[test]
    fn source_time_stays_in_range_and_is_monotonic(
        (clip, _) in any_clip(),
        offsets in prop::collection::vec(0.0..1.0f64, 2..16),
    ) {
        let (a, end) = (clip.source_in(), clip.source_end().unwrap());
        let mut ts: Vec<Time> = offsets
            .iter()
            .map(|f| clip.start + Time((f * clip.duration.flicks() as f64) as i64))
            .chain([clip.start, clip.end() - Time(1)])
            .collect();
        ts.sort();
        let mapped: Vec<Time> = ts.iter().map(|&t| clip.source_time(t).unwrap()).collect();
        for &s in &mapped {
            prop_assert!(a <= s && s < end, "{s:?} outside {a:?}..{end:?}");
        }
        let ordered = mapped.windows(2).all(|w| if clip.reversed() { w[0] >= w[1] } else { w[0] <= w[1] });
        prop_assert!(ordered);
        for &t in &ts {
            prop_assert_eq!(clip.content_at(t), clip.source_time(t).unwrap());
            if clip.speed() >= Speed::NORMAL {
                prop_assert_eq!(clip.start + clip.offset_of_content(clip.content_at(t)), t);
            } else {
                let back = clip.start + clip.offset_of_content(clip.content_at(t));
                prop_assert!(back <= t && clip.content_at(back) == clip.content_at(t));
            }
        }
    }

    /// A split at any interior point keeps every content moment within one flick, and both
    /// halves stay inside the original range.
    #[test]
    fn split_keeps_content_in_place((clip, _) in any_clip(), at in 0.0..1.0f64, probe in 0.0..1.0f64) {
        prop_assume!(clip.duration > Time(1));
        let offset = Time(1 + (at * (clip.duration.flicks() - 1) as f64) as i64).min(clip.duration - Time(1));
        let (at, rest) = (offset.flicks(), (clip.duration - offset).flicks());
        let (left, right) = (part(&clip, 0, at), part(&clip, at, rest));
        for half in [&left, &right] {
            prop_assert!(half.source_in() >= clip.source_in());
            prop_assert!(half.source_end() <= clip.source_end());
            let t = half.start + Time((probe * (half.duration.flicks() - 1) as f64) as i64);
            let (old, new) = (clip.source_time(t).unwrap(), half.source_time(t).unwrap());
            prop_assert!((old - new).flicks().abs() <= 1, "{old:?} vs {new:?}");
        }
    }

    /// Extending an edge by its room keeps the used range inside the media; one flick more
    /// leaves it (the room is exact).
    #[test]
    fn extend_room_is_exact((clip, len) in any_clip(), start_edge in any::<bool>()) {
        let (start_room, end_room) = clip.extend_room(len);
        let within = |extra: Time| {
            let (offset, duration) = if start_edge {
                (-extra, clip.duration + extra)
            } else {
                (Time::ZERO, clip.duration + extra)
            };
            let grown = part(&clip, offset.flicks(), duration.flicks());
            grown.source_in() >= Time::ZERO && grown.source_end().unwrap() <= len
        };
        let room = if start_edge { start_room } else { end_room };
        prop_assert!(within(room));
        prop_assert!(!within(room + Time(1)));
    }
}

// ---- Speed curves (design `compound-group-speed-curves.md` §3.2, §9) --------------------------

/// A curved clip whose window lies anywhere on (or past) its curve, and the length of its media.
fn curved_clip() -> impl Strategy<Value = (Clip, Time)> {
    let points = (
        10..=1000u16,
        prop::collection::vec((1..400_000i64, 10..=1000u16), 1..16),
    );
    (
        points,
        -500_000..3_000_000i64,
        0..1_000_000i64,
        2..2_000_000i64,
        0..1_000_000i64,
        any::<bool>(),
        0..1_000_000i64,
    )
        .prop_map(
            |((first, rest), offset, start, duration, source_in, reverse, slack)| {
                let mut clip = media_clip(start, duration, source_in, 100, reverse);
                let mut points = vec![(0, first)];
                for (step, percent) in rest {
                    points.push((points[points.len() - 1].0 + step, percent));
                }
                let ClipSource::Media { curve, .. } = &mut clip.source else {
                    unreachable!()
                };
                *curve = Some(SpeedCurve {
                    points: points
                        .iter()
                        .map(|&(at, percent)| crate::SpeedPoint {
                            at: Time(at),
                            speed: Speed::new(percent).unwrap(),
                        })
                        .collect(),
                    offset: Time(offset),
                });
                let len = clip.source_end().unwrap() + Time(slack);
                (clip, len)
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// The clip stays inside its used range, plays it all, moves one way, and content maps back
    /// to a moment that shows the same content.
    #[test]
    fn a_curved_clip_stays_in_range_and_round_trips(
        (clip, _) in curved_clip(),
        fractions in prop::collection::vec(0.0..1.0f64, 1..16),
    ) {
        let (a, end) = (clip.source_in(), clip.source_end().unwrap());
        let mut times: Vec<Time> = fractions
            .iter()
            .map(|f| clip.start + Time((f * clip.duration.flicks() as f64) as i64))
            .chain([clip.start, clip.end() - Time(1)])
            .collect();
        times.sort();
        let shown: Vec<Time> = times.iter().map(|&t| clip.source_time(t).unwrap()).collect();
        let (first, last) = (shown[0], shown[shown.len() - 1]);
        prop_assert_eq!(
            if clip.reversed() { (last, first) } else { (first, last) },
            (a, end - Time(1)),
            "the used range is exactly what plays"
        );
        let ordered = shown
            .windows(2)
            .all(|w| if clip.reversed() { w[0] >= w[1] } else { w[0] <= w[1] });
        prop_assert!(ordered);
        for &t in &times {
            let content = clip.content_at(t);
            let back = clip.start + clip.offset_of_content(content);
            prop_assert!(back <= t);
            prop_assert_eq!(clip.content_at(back), content);
        }
    }

    /// Splitting (twice, so a part of a part too) leaves every source time bit-identical, forward
    /// and reversed, inside the clip and in the handles past its edges.
    #[test]
    fn splits_of_a_curved_clip_are_bit_identical(
        (clip, _) in curved_clip(),
        cuts in (0.0..1.0f64, 0.0..1.0f64),
        probes in prop::collection::vec(0.0..1.0f64, 4),
    ) {
        let d = clip.duration.flicks();
        let cut = |d: i64, f: f64| (1 + (f * (d - 1) as f64) as i64).min(d - 1);
        let first = cut(d, cuts.0);
        let (left, right) = (part(&clip, 0, first), part(&clip, first, d - first));
        let mut parts = vec![left, right.clone()];
        if right.duration > Time(1) {
            let r = right.duration.flicks();
            let second = cut(r, cuts.1);
            parts.push(part(&right, 0, second));
            parts.push(part(&right, second, r - second));
        }
        for half in &parts {
            prop_assert!(clip.source_in() <= half.source_in());
            prop_assert!(half.source_end() <= clip.source_end());
            for f in &probes {
                let t = half.start + Time((f * half.duration.flicks() as f64) as i64);
                prop_assert_eq!(half.source_time(t), clip.source_time(t));
            }
            for t in [half.start - Time(500), half.end() + Time(500)] {
                prop_assert_eq!(half.content_at(t), clip.content_at(t));
            }
        }
        // Trimming back out gives the clip back.
        prop_assert_eq!(part(&right, -first, d), clip);
    }

    #[test]
    fn the_room_of_a_curved_clip_is_exact(
        (clip, len) in curved_clip(),
        start_edge in any::<bool>(),
    ) {
        let (at_start, at_end) = clip.extend_room(len);
        let within = |extra: Time| {
            let offset = if start_edge { -extra } else { Time::ZERO };
            let grown = part(&clip, offset.flicks(), (clip.duration + extra).flicks());
            grown.source_in() >= Time::ZERO && grown.source_end().unwrap() <= len
        };
        let room = if start_edge { at_start } else { at_end };
        prop_assert!(within(room), "{room:?}");
        prop_assert!(!within(room + Time(1)), "{room:?}");
    }
}

// ---- Compounds: nested frames, the playhead, used media (design §4.6, §4.8) -------------------

const RATE: FrameRate = FrameRate::FPS_30;

fn frame(n: i64) -> Time {
    Time::from_frames(n, RATE)
}

/// A timeline with one 60 frame colour clip.
fn sixty_frames() -> Timeline {
    let mut track = Track::new(TrackKind::Video, "Video 1");
    track
        .clips
        .push(Clip::color("inside", Time::ZERO, frame(60), Rgba8::BLACK));
    Timeline {
        main_track: track.id,
        magnetic: false,
        tracks: vec![track],
        markers: Vec::new(),
    }
}

/// [`sixty_frames`] as a compound at frame 10: `duration` frames from content frame `from` on.
fn compound_clip(from: i64, duration: i64, percent: u16, reversed: bool) -> Clip {
    let mut clip = Clip::compound("compound", frame(10), sixty_frames());
    clip.duration = frame(duration);
    if let ClipSource::Compound {
        source_in,
        speed,
        reverse,
        ..
    } = &mut clip.source
    {
        *source_in = frame(from);
        *speed = Speed::new(percent).unwrap();
        *reverse = reversed;
    }
    clip
}

fn curved_compound() -> Clip {
    let mut clip = compound_clip(0, 60, 100, false);
    let points = crate::SpeedCurvePreset::Hero.points();
    let built = SpeedCurve::build(&points, clip.duration).unwrap();
    // Long enough for the mapping to stay inside the content.
    while built.advance(clip.duration - Time(1)) >= frame(60) {
        clip.duration = clip.duration - frame(1);
    }
    if let ClipSource::Compound { curve, .. } = &mut clip.source {
        *curve = Some(built);
    }
    clip
}

fn nested(clip: &Clip, n: i64) -> i64 {
    let t = clip.nested_frame_time(frame(10 + n), RATE.frame_duration());
    t.unwrap().to_frames(RATE)
}

#[test]
fn a_compound_shows_the_start_of_the_content_each_frame_covers() {
    let plain = compound_clip(0, 60, 100, false);
    assert_eq!([0, 1, 59].map(|n| nested(&plain, n)), [0, 1, 59]);
    let trimmed = compound_clip(15, 30, 100, false);
    assert_eq!([0, 29].map(|n| nested(&trimmed, n)), [15, 44]);
    let fast = compound_clip(0, 30, 200, false);
    assert_eq!([0, 1, 29].map(|n| nested(&fast, n)), [0, 2, 58]);
    let reversed = compound_clip(0, 60, 100, true);
    assert_eq!([0, 1, 59].map(|n| nested(&reversed, n)), [59, 58, 0]);
    assert_eq!(
        plain.nested_frame_time(frame(10), RATE.frame_duration()),
        Some(Time::ZERO),
        "exact, not only the same frame"
    );
    let color = Clip::color("c", Time::ZERO, frame(1), Rgba8::BLACK);
    assert_eq!(color.nested_frame_time(Time::ZERO, frame(1)), None);
}

#[test]
fn transition_handles_of_a_compound_hold_its_edge_frames() {
    let whole = compound_clip(0, 60, 100, false);
    assert_eq!([-1, -9, 60, 75].map(|n| nested(&whole, n)), [0, 0, 59, 59]);
    // A trimmed one goes on into the hidden content first.
    let trimmed = compound_clip(15, 30, 100, false);
    assert_eq!(
        [-1, -20, 30, 80].map(|n| nested(&trimmed, n)),
        [14, 0, 45, 59]
    );
    let reversed = compound_clip(0, 60, 100, true);
    assert_eq!([-1, 60].map(|n| nested(&reversed, n)), [59, 0]);
}

/// `clip` on the main track of a project, and the path into it.
fn project_with(clip: Clip) -> (Project, Vec<ClipId>) {
    let mut project = Project::new("compounds");
    project.settings.frame_rate = RATE;
    let path = vec![clip.id];
    project.tracks[0].clips.push(clip);
    (project, path)
}

#[test]
fn the_playhead_follows_into_a_compound_and_back() {
    for (what, clip) in [
        ("plain", compound_clip(0, 60, 100, false)),
        ("trimmed", compound_clip(15, 30, 100, false)),
        ("fast", compound_clip(0, 30, 200, false)),
        ("fast, not a whole ratio", compound_clip(3, 30, 170, false)),
        ("slow", compound_clip(0, 120, 50, false)),
        ("reversed", compound_clip(0, 60, 100, true)),
        (
            "reversed, trimmed and fast",
            compound_clip(10, 20, 230, true),
        ),
        ("curved", curved_compound()),
    ] {
        let count = clip.duration.to_frames(RATE);
        let (project, path) = project_with(clip.clone());
        for n in 0..count {
            let t = frame(10 + n);
            let inside = project.playhead_between(&[], &path, t);
            assert_eq!(
                Some(inside),
                clip.nested_frame_time(t, RATE.frame_duration()),
                "{what}, frame {n}: the same picture"
            );
            let back = project.playhead_between(&path, &[], inside);
            assert_eq!(back, t, "{what}, frame {n}: back where it was");
        }
        // Outside the clip: its start; the other way, its edges.
        for t in [Time::ZERO, clip.end(), frame(500)] {
            assert_eq!(project.playhead_between(&[], &path, t), Time::ZERO);
        }
    }
}

#[test]
fn a_moment_the_compound_does_not_show_maps_to_its_nearest_edge() {
    let (project, path) = project_with(compound_clip(15, 30, 100, false));
    let out = |n| {
        project
            .playhead_between(&path, &[], frame(n))
            .to_frames(RATE)
    };
    assert_eq!([0, 14, 15, 44, 45, 60].map(out), [10, 10, 10, 39, 39, 39]);
    let (project, path) = project_with(compound_clip(15, 30, 100, true));
    let out = |n| {
        project
            .playhead_between(&path, &[], frame(n))
            .to_frames(RATE)
    };
    assert_eq!([0, 15, 44, 60].map(out), [39, 39, 10, 10]);
    // The second nested frame that a 2x frame covers is still that frame.
    let (project, path) = project_with(compound_clip(0, 30, 200, false));
    let out = |n| {
        project
            .playhead_between(&path, &[], frame(n))
            .to_frames(RATE)
    };
    assert_eq!([20, 21, 22].map(out), [20, 20, 21]);
}

#[test]
fn the_playhead_moves_between_any_two_levels() {
    let inner = compound_clip(0, 60, 100, false);
    let mut timeline = sixty_frames();
    timeline.tracks[0].clips = vec![inner.clone()];
    let outer = Clip::compound("outer", frame(5), timeline);
    let (project, _) = project_with(outer.clone());
    let deep = [outer.id, inner.id];
    let go = |from: &[ClipId], to: &[ClipId], n| {
        project.playhead_between(from, to, frame(n)).to_frames(RATE)
    };
    assert_eq!(go(&[], &deep, 20), 5, "5 frames, then 10 more");
    assert_eq!(go(&deep, &[], 5), 20);
    assert_eq!(go(&deep, &deep[..1], 5), 15);
    assert_eq!(go(&deep, &deep, 7), 7);
    assert_eq!(go(&[], &deep, 7), 0, "before the inner clip");
}

#[test]
fn only_media_that_is_shown_counts_as_used_in_a_range() {
    let media: Vec<MediaId> = (1..=4).map(|n| MediaId(uuid::Uuid::from_u128(n))).collect();
    let clip = |n: usize, start, duration| {
        Clip::from(ClipFields {
            source: ClipSource::media_at(media[n], Time::ZERO),
            ..Clip::color("m", frame(start), frame(duration), Rgba8::BLACK).into()
        })
    };
    // Inside: media 0 at 0..20, 1 at 20..40, 2 at 40..60, which a compound of 0..60 in the
    // compound under test wraps once more.
    let mut timeline = sixty_frames();
    timeline.tracks[0].clips = vec![clip(0, 0, 20), clip(1, 20, 20), clip(2, 40, 20)];
    let wrapped = Clip::compound("inner", Time::ZERO, timeline);
    let mut timeline = sixty_frames();
    timeline.tracks[0].clips = vec![wrapped];
    let used = |change: &dyn Fn(&mut Clip), from, to| -> Vec<usize> {
        let mut compound = compound_clip(20, 20, 100, false);
        *compound.source.timeline_mut().unwrap() = timeline.clone();
        change(&mut compound);
        let (mut project, _) = project_with(compound);
        project.tracks[0].clips.push(clip(3, 30, 10));
        project
            .media_in(frame(from), frame(to))
            .iter()
            .map(|id| media.iter().position(|m| m == id).unwrap())
            .collect()
    };
    let same = |_: &mut Clip| {};
    assert_eq!(used(&same, 0, 100), [1, 3], "frames 20..40 of the content");
    assert_eq!(used(&same, 0, 10), [] as [usize; 0], "before the compound");
    assert_eq!(used(&same, 30, 40), [3]);
    let whole = |c: &mut Clip| {
        *c = Clip::from(ClipFields {
            source: whole_range(&c.source),
            ..c.clone().into()
        })
    };
    assert_eq!(used(&whole, 0, 30), [0], "only the first 20 frames");
    let reversed = |c: &mut Clip| {
        whole(c);
        if let ClipSource::Compound { reverse, speed, .. } = &mut c.source {
            *reverse = true;
            *speed = Speed::new(300).unwrap();
        }
    };
    assert_eq!(used(&reversed, 0, 30), [0, 1, 2]);
    assert_eq!(used(&reversed, 10, 15), [2], "backwards from the end");
    // A transition shows 5 frames of the content after the compound's end.
    let dissolve = |c: &mut Clip| {
        c.transition = Some(crate::Transition {
            effect: crate::effects::EffectRef {
                id: "cross-dissolve".parse().unwrap(),
                version: 1,
            },
            duration: frame(10),
            params: Default::default(),
        });
    };
    assert_eq!(used(&dissolve, 0, 100), [1, 2, 3]);
    assert_eq!(used(&dissolve, 0, 26), [1, 3], "the next clip's handle");
}

#[test]
fn hidden_tracks_and_what_a_compound_does_not_show_are_not_visible() {
    let named = |name: &str, start, duration| {
        Clip::color(name, frame(start), frame(duration), Rgba8::BLACK)
    };
    let mut inner = sixty_frames();
    inner.tracks[0].clips = vec![named("early", 0, 20), named("late", 40, 20)];
    let mut covered = Track::new(TrackKind::Video, "Video 2");
    covered.clips.push(named("covered", 0, 60));
    covered.hidden = true;
    inner.tracks.push(covered);
    let mut compound = compound_clip(20, 40, 100, false);
    *compound.source.timeline_mut().unwrap() = inner;
    // On screen: frames 10..50, of which 30..50 show "late".
    let (mut project, _) = project_with(compound);
    project.tracks[0].clips.push(named("after", 50, 10));
    let mut names = |from, to, hidden| -> Vec<String> {
        project.tracks[0].hidden = hidden;
        let clips = project.visible_clips_in(frame(from), frame(to));
        clips.into_iter().map(|c| c.name.clone()).collect()
    };
    assert_eq!(names(0, 100, false), ["late", "after"]);
    assert_eq!(names(0, 30, false), [] as [&str; 0]);
    assert_eq!(names(35, 36, false), ["late"]);
    assert_eq!(names(0, 100, true), [] as [&str; 0]);
}

fn whole_range(source: &ClipSource) -> ClipSource {
    let mut source = source.clone();
    if let ClipSource::Compound { source_in, .. } = &mut source {
        *source_in = Time::ZERO;
    }
    source
}

#[test]
fn a_clip_is_saved_and_printed_like_its_fields() {
    let project = crate::testing::long_project::long_project(500);
    let compound = Clip::compound(
        "Compound",
        Time(5),
        Timeline {
            tracks: project.tracks.clone(),
            main_track: project.main_track,
            magnetic: true,
            markers: Vec::new(),
        },
    );
    for clip in project.clips().chain([&compound]) {
        let fields = ClipFields::from(clip.clone());
        let json = serde_json::to_string(clip).unwrap();
        assert_eq!(json, serde_json::to_string(&fields).unwrap());
        assert_eq!(&serde_json::from_str::<Clip>(&json).unwrap(), clip);
        assert_eq!(
            format!("{clip:#?}"),
            format!("{fields:#?}").replacen("ClipFields", "Clip", 1)
        );
        assert_eq!(&Clip::from(fields), clip);
    }
}

#[test]
fn writing_a_copy_of_a_clip_leaves_the_original_alone() {
    let original = Clip::color("A", Time(10), Time(100), Rgba8::BLACK);
    let mut copy = original.clone();
    copy.start = Time(50);
    assert!(copy.shares_fields_with(&original), "a move copies nothing");
    assert_ne!(copy, original);
    assert_eq!((original.start, copy.end()), (Time(10), Time(150)));

    copy.name = "B".into();
    assert!(!copy.shares_fields_with(&original));
    assert_eq!((original.name.as_str(), copy.name.as_str()), ("A", "B"));
}
