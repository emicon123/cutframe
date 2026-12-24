use proptest::prelude::*;

use super::*;
use crate::captions::CaptionWord;
use crate::command::test_support::*;
use crate::model::Marker;
use crate::time::FrameRate;
use crate::{Keyframe, Rgba8, SpeedCurve, SpeedCurvePreset};

fn range(start: f64, end: f64) -> TimeRange {
    TimeRange::new(t(start), t(end))
}

fn frames(n: i64) -> Time {
    Time::from_frames(n, FrameRate::FPS_30)
}

/// Cuts `ranges` (seconds) out of the tracks at `tracks`.
fn cut(project: &Project, ranges: &[(f64, f64)], tracks: &[usize]) -> RemoveTimeRanges {
    let ranges = ranges.iter().map(|&(a, b)| range(a, b)).collect();
    let tracks = tracks.iter().map(|&i| project.tracks[i].id).collect();
    RemoveTimeRanges::new(ranges, tracks, vec![], CutKind::Silences)
}

fn applied(project: &Project, ranges: &[(f64, f64)], tracks: &[usize]) -> Project {
    assert_reversible(&mut cut(project, ranges, tracks), project)
}

/// (start, duration, source_in) of every clip, in seconds.
fn places(track: &Track) -> Vec<(f64, f64, f64)> {
    let s = |t: Time| (t.as_seconds_f64() * 1000.0).round() / 1000.0;
    let place = |c: &Clip| (s(c.start), s(c.duration), s(c.source_in()));
    track.clips.iter().map(place).collect()
}

/// `empty()` with a long video, so clips can be 20 s.
fn long() -> Project {
    let mut p = empty();
    p.media[0].info.duration = Some(t(100.0));
    p
}

/// A linked picture on the main track and its sound on the audio track.
fn linked_pair(p: &mut Project, picture: (f64, f64), sound_at: (f64, f64)) -> [ClipId; 2] {
    let mut silent = video(p, picture.0, picture.1, picture.0);
    silent.audio = None;
    let sound = sound(p, sound_at.0, sound_at.1, sound_at.0);
    let ids = [p.push_clip(MAIN, silent), p.push_clip(AUDIO, sound)];
    link(p, &ids);
    ids
}

// ---- Cut tracks -------------------------------------------------------------------------------

#[test]
fn ranges_leave_the_main_track_and_its_sound_in_sync() {
    let mut p = long();
    let v = p.push_clip(MAIN, video(&p, 0.0, 10.0, 0.0));
    // Unsorted, overlapping and touching.
    let after = applied(
        &p,
        &[(6.0, 7.0), (2.0, 2.5), (2.4, 3.0), (7.0, 8.0)],
        &[MAIN],
    );
    assert_eq!(
        places(&after.tracks[MAIN]),
        [(0.0, 2.0, 0.0), (2.0, 3.0, 3.0), (5.0, 2.0, 8.0)]
    );
    assert_eq!(after.tracks[MAIN].clips[0].id, v);
}

#[test]
fn a_gap_on_a_free_main_track_stays() {
    let mut p = long();
    p.magnetic = false;
    p.push_clip(MAIN, video(&p, 1.0, 3.0, 0.0));
    p.push_clip(MAIN, video(&p, 6.0, 3.0, 10.0));
    // One range in a clip, one over a clip edge into the gap, one in the gap.
    let after = applied(&p, &[(2.0, 2.5), (3.5, 4.5), (5.0, 5.5)], &[MAIN]);
    assert_eq!(
        places(&after.tracks[MAIN]),
        [(1.0, 1.0, 0.0), (2.0, 1.0, 1.5), (4.0, 3.0, 10.0)]
    );
}

#[test]
fn a_j_and_l_cut_stay_in_sync_and_linked_per_part() {
    let mut p = long();
    p.magnetic = false;
    let [v, a] = linked_pair(&mut p, (2.0, 6.0), (1.0, 8.0));
    let old = clip(&p, v).link;
    let after = applied(&p, &[(4.0, 5.0), (6.0, 7.0)], &[AUDIO]);
    assert_eq!(
        places(&after.tracks[MAIN]),
        [(2.0, 2.0, 2.0), (4.0, 1.0, 5.0), (5.0, 1.0, 7.0)]
    );
    assert_eq!(
        places(&after.tracks[AUDIO]),
        [(1.0, 3.0, 1.0), (4.0, 1.0, 5.0), (5.0, 2.0, 7.0)]
    );
    let links = |track: usize| -> Vec<_> {
        let clips = &after.tracks[track].clips;
        clips.iter().map(|c| c.link).collect()
    };
    assert_eq!(links(MAIN), links(AUDIO));
    assert_eq!(links(MAIN)[0], old);
    let distinct: HashSet<_> = links(MAIN).into_iter().collect();
    assert_eq!(distinct.len(), 3);
    assert_eq!(clip(&after, a).link, old);
}

#[test]
fn the_first_part_left_keeps_the_link_and_a_lone_part_has_none() {
    let mut p = long();
    p.magnetic = false;
    let [v, _] = linked_pair(&mut p, (0.0, 4.0), (0.0, 6.0));
    let old = clip(&p, v).link;
    let after = applied(&p, &[(0.0, 1.0), (4.0, 5.0)], &[MAIN]);
    let links = |track: usize| -> Vec<_> {
        let clips = &after.tracks[track].clips;
        clips.iter().map(|c| c.link).collect()
    };
    assert_eq!(links(MAIN), [old]);
    assert_eq!(links(AUDIO), [old, None]);
    assert!(after.clip(v).is_none(), "its first part was dropped");
}

#[test]
fn speed_reverse_and_curves_keep_showing_the_same_content() {
    let empty = long();
    let plain = || video(&empty, 0.0, 4.0, 1.0);
    let mut curved = plain();
    if let ClipSource::Media { curve, .. } = &mut curved.source {
        *curve = SpeedCurve::build(&SpeedCurvePreset::Montage.points(), t(4.0));
        assert!(curve.is_some());
    }
    for clip in [
        with_speed(plain(), 50, false),
        with_speed(plain(), 200, false),
        with_speed(plain(), 200, true),
        curved,
    ] {
        let mut p = empty.clone();
        p.push_clip(MAIN, clip);
        let after = applied(&p, &[(1.0, 1.5), (3.0, 3.5)], &[MAIN]);
        for (at, now) in [(0.5, 0.5), (1.7, 1.2), (2.9, 2.4), (3.8, 2.8)] {
            let shown = |p: &Project, at: f64| {
                let main = &p.tracks[MAIN].clips;
                main.iter()
                    .find_map(|c| c.source_time(t(at)))
                    .expect("shown")
            };
            let drift = shown(&p, at) - shown(&after, now);
            assert!(drift.flicks().abs() <= 4, "{drift:?} at {at}");
        }
    }
}

#[test]
fn new_cuts_fade_shortly_and_outer_edges_keep_their_fades() {
    let mut p = long();
    let mut v = video(&p, 0.0, 6.0, 0.0);
    let audio = v.audio.as_mut().unwrap();
    (audio.fade_in, audio.fade_out) = (t(1.0), t(0.5));
    p.push_clip(MAIN, v);
    let after = applied(&p, &[(0.5, 1.0), (3.0, 4.0)], &[MAIN]);
    let fades: Vec<_> = after.tracks[MAIN]
        .clips
        .iter()
        .map(|c| c.audio.as_ref().map(|a| (a.fade_in, a.fade_out)).unwrap())
        .collect();
    assert_eq!(
        fades,
        [
            (t(0.5) - CUT_FADE, CUT_FADE),
            (CUT_FADE, CUT_FADE),
            (CUT_FADE, t(0.5))
        ]
    );
    // A range that ends where a clip starts cuts nothing there.
    let mut p = long();
    p.push_clip(MAIN, video(&p, 0.0, 2.0, 0.0));
    let second = p.push_clip(MAIN, video(&p, 2.0, 2.0, 5.0));
    let after = applied(&p, &[(1.0, 2.0)], &[MAIN]);
    let audio = clip(&after, second).audio.clone().unwrap();
    assert_eq!(audio.fade_in, Time::ZERO);
}

#[test]
fn edges_round_to_frames_and_slivers_go_with_the_range() {
    // Tenths of a frame.
    let tenths = |n: i64| Time(frames(n).flicks() / 10);
    let mut p = long();
    // The sound has a cut 0.4 frames after the range, the picture 1.2 frames after it: without the
    // first sliver the second one is too short as well.
    for (track, at) in [(MAIN, tenths(462)), (AUDIO, tenths(454))] {
        for (start, end) in [(Time::ZERO, at), (at, tenths(900))] {
            let mut c = video(&p, 0.0, 1.0, 5.0);
            (c.start, c.duration) = (start, end - start);
            if track == AUDIO {
                c.visual = None;
            }
            p.push_clip(track, c);
        }
    }
    let near = |n: i64, off: i64| Time(frames(n).flicks() + off);
    let ranges = vec![TimeRange::new(near(30, 1000), near(45, -1000))];
    let tracks = vec![p.tracks[AUDIO].id, p.main_track];
    let mut command = RemoveTimeRanges::new(ranges, tracks, vec![], CutKind::Silences);
    let after = assert_reversible(&mut command, &p);
    for track in [MAIN, AUDIO] {
        let clips = &after.tracks[track].clips;
        assert_eq!(clips.len(), 2);
        assert_eq!(
            (clips[0].duration, clips[1].start),
            (frames(30), frames(30))
        );
        assert_eq!(clips[1].duration, tenths(900 - 462));
    }
}

#[test]
fn keyframes_and_markers_stay_with_their_content() {
    let mut p = long();
    let mut v = video(&p, 0.0, 4.0, 0.0);
    let key = |s: f64, value: f32| Keyframe {
        time: t(s),
        value,
        easing: crate::Easing::Linear,
    };
    v.visual.as_mut().unwrap().opacity.keyframes = vec![key(0.0, 0.0), key(4.0, 1.0)];
    v.markers = vec![
        Marker::new(t(0.5), "a", Rgba8::BLACK),
        Marker::new(t(3.0), "b", Rgba8::BLACK),
    ];
    p.push_clip(MAIN, v);
    p.markers = vec![Marker::new(t(3.0), "chapter", Rgba8::BLACK)];
    let after = applied(&p, &[(1.0, 2.0)], &[MAIN]);
    let [a, b] = &after.tracks[MAIN].clips[..] else {
        panic!("two parts")
    };
    assert_eq!(a.markers.len(), 1);
    assert_eq!(b.markers[0].time, t(1.0));
    let opacity = |c: &Clip, s: f64| c.visual.as_ref().unwrap().opacity.at(t(s));
    assert!((opacity(a, 0.5) - 0.125).abs() < 1e-4);
    assert!((opacity(b, 0.0) - 0.5).abs() < 1e-4);
    assert_eq!(after.markers, p.markers, "timeline markers do not move");
}

// ---- Scope and errors -------------------------------------------------------------------------

#[test]
fn the_scope_closes_over_links_but_not_captions_or_groups() {
    let mut p = long();
    p.magnetic = false;
    p.tracks.push(Track::new(TrackKind::Audio, "Audio 2"));
    p.tracks.push(Track::new(TrackKind::Audio, "Audio 3"));
    p.tracks
        .insert(0, Track::new(TrackKind::Caption, "Captions 1"));
    // Now: caption, overlay, main, audio 1, audio 2, audio 3.
    let v = p.push_clip(2, video(&p, 0.0, 2.0, 0.0));
    let a = p.push_clip(3, sound(&p, 0.0, 2.0, 0.0));
    let b = p.push_clip(3, sound(&p, 3.0, 2.0, 0.0));
    let c = p.push_clip(4, sound(&p, 3.0, 2.0, 0.0));
    let caption = p.push_clip(0, Clip::text("c", t(0.0), t(1.0), "hi"));
    let other = p.push_clip(1, color(0.0, 1.0));
    link(&mut p, &[v, a]);
    link(&mut p, &[b, c]);
    link(&mut p, &[caption, other]);
    let id = |i: usize| p.tracks[i].id;
    // Audio 2 reaches the main track over audio 1.
    assert_eq!(cut_scope(&p, &[id(4)]), Ok(vec![id(2), id(3), id(4)]));
    assert_eq!(cut_scope(&p, &[id(5)]), Ok(vec![id(5)]));
    assert_eq!(cut_scope(&p, &[id(1)]), Ok(vec![id(1)]));
    assert_eq!(cut_scope(&p, &[id(0)]), Ok(vec![]));
    let missing = TrackId::new();
    assert_eq!(
        cut_scope(&p, &[id(1), missing]),
        Err(CommandError::TrackNotFound(missing))
    );
}

#[test]
fn a_locked_cut_track_fails_and_other_locked_tracks_stay() {
    let mut p = long();
    linked_pair(&mut p, (0.0, 6.0), (0.0, 6.0));
    p.push_clip(OVERLAY, color(4.0, 1.0));
    p.tracks[OVERLAY].locked = true;
    let after = applied(&p, &[(1.0, 2.0)], &[MAIN]);
    assert_eq!(after.tracks[OVERLAY], p.tracks[OVERLAY]);
    p.tracks[AUDIO].locked = true;
    let locked = p.tracks[AUDIO].id;
    assert_eq!(
        try_apply(&p, cut(&p, &[(1.0, 2.0)], &[MAIN])),
        Err(CommandError::TrackLocked(locked))
    );
}

#[test]
fn edits_without_a_result_fail() {
    let mut p = long();
    p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    for (ranges, error) in [
        (&[][..], CommandError::NothingToEdit),
        (&[(1.0, 1.001)], CommandError::NothingToEdit),
        (&[(5.0, 6.0)], CommandError::NothingToEdit),
        (&[(2.0, 2.0)], CommandError::InvalidValue),
        (&[(2.0, 1.0)], CommandError::InvalidValue),
        (&[(0.0, 4.0)], CommandError::InvalidValue),
        // Everything but a sliver.
        (&[(0.01, 4.0)], CommandError::InvalidValue),
    ] {
        assert_eq!(
            try_apply(&p, cut(&p, ranges, &[MAIN])),
            Err(error),
            "{ranges:?}"
        );
    }
    let word = |clip| WordRef { clip, index: 0 };
    let words = |w| RemoveTimeRanges::new(vec![], vec![p.main_track], vec![w], CutKind::Words);
    let missing = ClipId::new();
    assert_eq!(
        try_apply(&p, words(word(missing))),
        Err(CommandError::ClipNotFound(missing))
    );
    let picture = p.tracks[MAIN].clips[0].id;
    assert_eq!(
        try_apply(&p, words(word(picture))),
        Err(CommandError::InvalidValue)
    );
}

#[test]
fn the_kind_names_the_history_entry() {
    for (kind, label) in [
        (CutKind::Silences, HistoryLabel::RemoveSilences),
        (CutKind::Words, HistoryLabel::CutWords),
        (CutKind::Fillers, HistoryLabel::RemoveFillerWords),
    ] {
        let command = RemoveTimeRanges::new(vec![], vec![], vec![], kind);
        assert_eq!(command.label(), label);
    }
}

// ---- Other clips ------------------------------------------------------------------------------

#[test]
fn other_clips_follow_only_when_the_picture_is_cut() {
    let mut p = long();
    p.push_clip(MAIN, video(&p, 0.0, 10.0, 0.0));
    p.push_clip(AUDIO, sound(&p, 0.0, 10.0, 20.0));
    let title = p.push_clip(OVERLAY, color(5.0, 1.0));
    let voice_only = applied(&p, &[(1.0, 2.0)], &[AUDIO]);
    assert_eq!(voice_only.tracks[MAIN], p.tracks[MAIN]);
    assert_eq!(clip(&voice_only, title).start, t(5.0));
    let after = applied(&p, &[(1.0, 2.0)], &[AUDIO, MAIN]);
    assert_eq!(clip(&after, title).start, t(4.0));
}

#[test]
fn followers_are_deleted_moved_or_trimmed_on_their_own_track() {
    let mut p = long();
    p.push_clip(MAIN, video(&p, 0.0, 10.0, 0.0));
    let inside = p.push_clip(OVERLAY, color(2.0, 1.0));
    let first = p.push_clip(OVERLAY, color(4.0, 2.0));
    let second = p.push_clip(OVERLAY, color(6.0, 1.0));
    let last = p.push_clip(OVERLAY, color(9.0, 1.0));
    let music = p.push_clip(AUDIO, sound(&p, 0.0, 10.0, 20.0));
    let ranges = [(2.0, 3.0), (5.0, 5.5), (9.5, 10.0)];
    let after = applied(&p, &ranges, &[MAIN]);
    let place = |id| {
        let c = clip(&after, id);
        (c.start, c.duration)
    };
    assert!(after.clip(inside).is_none());
    // Trimmed at the next title instead of moving to another track.
    assert_eq!(place(first), (t(3.0), t(1.5)));
    assert_eq!(place(second), (t(4.5), t(1.0)));
    // Trimmed at the new end, like the music.
    assert_eq!(place(last), (t(7.5), t(0.5)));
    assert_eq!(place(music), (t(0.0), t(8.0)));
    assert_eq!(clip(&after, music).source_in(), t(20.0));
    assert_eq!(after.tracks.len(), p.tracks.len());
}

#[test]
fn music_that_outlasts_the_video_keeps_its_length() {
    let mut p = long();
    p.push_clip(MAIN, video(&p, 0.0, 10.0, 0.0));
    p.push_clip(AUDIO, sound(&p, 0.0, 12.0, 20.0));
    let after = applied(&p, &[(2.0, 3.0)], &[MAIN]);
    assert_eq!(after.tracks[AUDIO], p.tracks[AUDIO]);
}

#[test]
fn a_reversed_follower_is_trimmed_at_its_end() {
    let mut p = long();
    p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let r = with_speed(sound(&p, 0.0, 4.0, 10.0), 100, true);
    let id = p.push_clip(AUDIO, r);
    let after = applied(&p, &[(1.0, 2.0)], &[MAIN]);
    let (old, new) = (clip(&p, id), clip(&after, id));
    assert_eq!(new.duration, t(3.0));
    assert_eq!(old.source_time(t(0.5)), new.source_time(t(0.5)));
}

#[test]
fn a_link_group_outside_the_scope_moves_as_one() {
    let mut p = long();
    p.push_clip(MAIN, video(&p, 0.0, 10.0, 0.0));
    let o = p.push_clip(OVERLAY, color(4.0, 1.0));
    let s = p.push_clip(AUDIO, sound(&p, 6.0, 1.0, 0.0));
    link(&mut p, &[o, s]);
    let after = applied(&p, &[(1.0, 2.0), (5.5, 5.8)], &[MAIN]);
    assert_eq!(clip(&after, o).start, t(3.0));
    assert_eq!(clip(&after, s).start, t(5.0));
    // Only a range around all of it deletes it.
    let after = applied(&p, &[(3.0, 5.5)], &[MAIN]);
    assert_eq!(clip(&after, o).start, t(3.0));
    let after = applied(&p, &[(3.0, 7.0)], &[MAIN]);
    assert!(after.clip(o).is_none() && after.clip(s).is_none());
    // A member on a locked track holds the group.
    p.tracks[AUDIO].locked = true;
    let after = applied(&p, &[(1.0, 2.0)], &[MAIN]);
    assert_eq!(clip(&after, o).start, t(4.0));
}

#[test]
fn a_voiceover_past_the_picture_moves_what_lies_over_its_tail() {
    let mut p = long();
    p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    p.push_clip(AUDIO, sound(&p, 0.0, 10.0, 0.0));
    let sticker = p.push_clip(OVERLAY, color(8.0, 1.0));
    let after = applied(&p, &[(6.0, 7.0)], &[AUDIO, MAIN]);
    assert_eq!(clip(&after, sticker).start, t(7.0));
    assert_eq!(after.tracks[MAIN], p.tracks[MAIN]);
    // Also without any picture.
    let mut p = long();
    p.push_clip(AUDIO, sound(&p, 0.0, 10.0, 0.0));
    let sticker = p.push_clip(OVERLAY, color(8.0, 1.0));
    let after = applied(&p, &[(6.0, 7.0)], &[AUDIO, MAIN]);
    assert_eq!(clip(&after, sticker).start, t(7.0));
}

// ---- Captions ---------------------------------------------------------------------------------

const CAPTIONS: usize = 0;

/// Ten seconds of video with a caption track on top (index 0); the caption at 2 s has one word per
/// (text, start, end), in seconds from its start.
fn captioned(words: &[(&str, f64, f64)], duration: f64) -> (Project, ClipId) {
    let mut p = long();
    p.push_clip(MAIN, video(&p, 0.0, 10.0, 0.0));
    p.tracks
        .insert(0, Track::new(TrackKind::Caption, "Captions 1"));
    let id = p.push_clip(CAPTIONS, caption(2.0, duration, words));
    assert_eq!(p.validate(), Ok(()));
    (p, id)
}

fn caption(start: f64, duration: f64, words: &[(&str, f64, f64)]) -> Clip {
    let mut text = String::new();
    let mut timed = Vec::new();
    for (i, &(word, from, to)) in words.iter().enumerate() {
        if i > 0 {
            text.push(' ');
        }
        let byte_start = text.len() as u32;
        text.push_str(word);
        timed.push(CaptionWord {
            start: t(from),
            end: t(to),
            byte_start,
            byte_end: text.len() as u32,
        });
    }
    let mut clip = Clip::text("caption", t(start), t(duration), text);
    if let ClipSource::Text { words, .. } = &mut clip.source {
        *words = timed;
    }
    clip
}

/// The text and the words (text, start, end in ms) of a caption.
fn spoken(project: &Project, id: ClipId) -> (String, Vec<(String, i64, i64)>) {
    let ClipSource::Text { content, words, .. } = &clip(project, id).source else {
        panic!("a caption")
    };
    let ms = |t: Time| (t.as_seconds_f64() * 1000.0).round() as i64;
    let words = words
        .iter()
        .map(|w| (content[w.bytes()].to_owned(), ms(w.start), ms(w.end)))
        .collect();
    (content.clone(), words)
}

fn w(text: &str, start: i64, end: i64) -> (String, i64, i64) {
    (text.to_owned(), start, end)
}

#[test]
fn a_pause_inside_a_word_only_shortens_it() {
    let (p, c) = captioned(&[("Zażółć", 0.0, 1.5), ("gęślą", 1.5, 2.0)], 2.0);
    let after = applied(&p, &[(2.5, 3.0)], &[main_of(&p)]);
    assert_eq!(clip(&after, c).duration, t(1.5));
    assert_eq!(
        spoken(&after, c),
        (
            "Zażółć gęślą".into(),
            vec![w("Zażółć", 0, 1000), w("gęślą", 1000, 1500)]
        )
    );
}

fn main_of(p: &Project) -> usize {
    p.main_index().unwrap()
}

#[test]
fn words_inside_a_range_go_from_the_text() {
    let words = [
        ("no", 0.0, 0.5),
        ("więc", 0.5, 1.0),
        ("yyy", 1.0, 1.5),
        ("tak", 1.5, 2.0),
    ];
    let (p, c) = captioned(&words, 2.0);
    let after = applied(&p, &[(2.0, 2.5), (3.0, 3.5)], &[main_of(&p)]);
    assert_eq!(clip(&after, c).start, t(2.0));
    assert_eq!(
        spoken(&after, c),
        (
            "więc tak".into(),
            vec![w("więc", 0, 500), w("tak", 500, 1000)]
        )
    );
}

#[test]
fn rounding_a_range_never_takes_the_word_next_to_it() {
    // "b" is shorter than a frame; the range asked for ends where it starts.
    let end = 0.99;
    let words = [("a", 0.0, end), ("b", end, 1.0), ("c", 1.0, 2.0)];
    let (p, c) = captioned(&words, 2.0);
    let after = applied(&p, &[(2.0, 2.0 + end)], &[main_of(&p)]);
    assert_eq!(spoken(&after, c).0, "b c");
}

#[test]
fn listed_words_go_even_without_time() {
    let (p, c) = captioned(&[("a", 0.0, 0.5), ("b", 0.5, 0.5), ("c", 0.5, 1.0)], 1.0);
    let main = p.main_track;
    let word = |index| WordRef { clip: c, index };
    let cut = |words| RemoveTimeRanges::new(vec![], vec![main], words, CutKind::Words);
    let after = assert_reversible(&mut cut(vec![word(1)]), &p);
    assert_eq!(spoken(&after, c).0, "a c");
    assert_eq!(after.tracks[1..], p.tracks[1..], "only the text changes");
    assert_eq!(
        try_apply(&p, cut(vec![word(3)])),
        Err(CommandError::InvalidValue)
    );
    let mut locked = p.clone();
    locked.tracks[CAPTIONS].locked = true;
    let track = locked.tracks[CAPTIONS].id;
    assert_eq!(
        try_apply(&locked, cut(vec![word(1)])),
        Err(CommandError::TrackLocked(track))
    );
    // Without listed words a locked caption track just stays.
    let after = applied(&locked, &[(0.0, 1.0)], &[main_of(&p)]);
    assert_eq!(after.tracks[CAPTIONS], locked.tracks[CAPTIONS]);
}

#[test]
fn captions_without_text_or_time_go_and_untimed_text_stays() {
    let (mut p, c) = captioned(&[("yyy", 0.0, 0.8)], 1.0);
    let srt = p.push_clip(
        CAPTIONS,
        Clip::text("srt", t(4.0), t(2.0), "without timings"),
    );
    let after = applied(&p, &[(2.0, 2.8), (4.5, 5.0)], &[main_of(&p)]);
    assert!(after.clip(c).is_none());
    assert_eq!(clip(&after, srt).start, t(3.2));
    assert_eq!(clip(&after, srt).duration, t(1.5));
    let ClipSource::Text { content, .. } = &clip(&after, srt).source else {
        panic!()
    };
    assert_eq!(content, "without timings");
    // A caption track cut empty goes too.
    let after = applied(&p, &[(1.0, 7.0)], &[main_of(&p)]);
    assert!(after.tracks.iter().all(|t| t.kind != TrackKind::Caption));
}

#[test]
fn captions_follow_when_only_the_voice_is_cut() {
    let (mut p, c) = captioned(&[("a", 0.0, 1.0)], 1.0);
    let voice = p.tracks.len() - 1;
    p.push_clip(voice, sound(&p, 0.0, 10.0, 20.0));
    let after = applied(&p, &[(0.0, 1.0)], &[voice]);
    assert_eq!(clip(&after, c).start, t(1.0));
}

// ---- Properties -------------------------------------------------------------------------------

/// Clips for the main track, a linked and a loose sound track, followers and captions, all off the
/// frame grid. Lengths and offsets in milliseconds.
#[derive(Debug, Clone)]
struct Sample {
    magnetic: bool,
    /// (length, gap before, J/L offsets, speed, reverse)
    main: Vec<(i64, i64, i64, i64, usize, bool)>,
    /// (start, length) on the overlay and on the audio track, dropped when not free.
    others: Vec<(bool, i64, i64)>,
    captions: Vec<(i64, i64)>,
}

fn sample() -> impl Strategy<Value = Sample> {
    let clip = (
        40..3_000i64,
        0..400i64,
        -30..30i64,
        -30..30i64,
        0..4usize,
        any::<bool>(),
    );
    (
        any::<bool>(),
        prop::collection::vec(clip, 1..6),
        prop::collection::vec((any::<bool>(), 0..14_000i64, 20..3_000i64), 0..8),
        prop::collection::vec((0..14_000i64, 40..2_000i64), 0..5),
    )
        .prop_map(|(magnetic, main, others, captions)| Sample {
            magnetic,
            main,
            others,
            captions,
        })
}

fn ms(ms: i64) -> Time {
    Time(ms * S / 1000)
}

const LINKED: usize = 3;
const LOOSE: usize = 4;

/// Tracks: captions, overlay, main, linked sound, loose sound.
fn build(sample: &Sample) -> Project {
    let mut p = long();
    p.magnetic = sample.magnetic;
    p.tracks
        .insert(0, Track::new(TrackKind::Caption, "Captions 1"));
    p.tracks.push(Track::new(TrackKind::Audio, "Audio 2"));
    let main = main_of(&p);
    let mut at = Time::ZERO;
    let mut sound_end = Time::ZERO;
    for (i, &(length, gap, start_off, end_off, speed, reverse)) in sample.main.iter().enumerate() {
        if !sample.magnetic {
            at = at + ms(gap);
        }
        let percent = [100, 50, 200, 130][speed];
        let mut v = video(&p, 0.0, 1.0, 5.0);
        (v.start, v.duration) = (at, ms(length));
        let mut v = with_speed(v, percent, reverse);
        v.audio = None;
        let mut s = sound(&p, 0.0, 1.0, 5.0);
        s.start = (at + ms(start_off)).max(sound_end);
        s.duration = at + ms(length + end_off) - s.start;
        at = v.end();
        let v = p.push_clip(main, v);
        if s.duration >= ms(1) && i % 3 != 2 {
            sound_end = s.end();
            let s = p.push_clip(LINKED, s);
            link(&mut p, &[v, s]);
        }
    }
    for &(overlay, start, length) in &sample.others {
        let (track, mut c) = if overlay {
            (1, color(0.0, 1.0))
        } else {
            (LOOSE, sound(&p, 0.0, 1.0, 5.0))
        };
        (c.start, c.duration) = (ms(start), ms(length));
        if crate::timeline::is_free(&p.tracks[track], c.start, c.end(), &[]) {
            p.push_clip(track, c);
        }
    }
    for &(start, length) in &sample.captions {
        let half = length as f64 / 2000.0;
        let mut c = caption(
            0.0,
            2.0 * half,
            &[("raz", 0.0, half), ("dwa", half, 2.0 * half)],
        );
        c.start = ms(start);
        if crate::timeline::is_free(&p.tracks[CAPTIONS], c.start, c.end(), &[]) {
            p.push_clip(CAPTIONS, c);
        }
    }
    assert_eq!(p.validate(), Ok(()));
    p
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(384))]

    /// Any ranges on any project: the result is valid, undo and redo are exact, every moment kept
    /// shows the same content at its new place, and linked parts keep their offset.
    #[test]
    fn cut_tracks_keep_every_moment_that_is_left(
        sample in sample(),
        ranges in prop::collection::vec((0..15_000i64, 1..1_500i64), 1..8),
        voice_only in any::<bool>(),
        times in prop::collection::vec(0..15_000i64, 16),
    ) {
        let p = build(&sample);
        let ranges: Vec<TimeRange> = ranges
            .iter()
            .map(|&(start, length)| TimeRange::new(ms(start), ms(start + length)))
            .collect();
        let input = [p.tracks[if voice_only { LOOSE } else { 2 }].id];
        let mut command = RemoveTimeRanges::new(ranges.clone(), input.to_vec(), vec![], CutKind::Silences);
        let mut after = p.clone();
        if let Err(err) = command.apply(&mut after) {
            prop_assert!(matches!(err, CommandError::NothingToEdit | CommandError::InvalidValue), "{err}");
            prop_assert_eq!(&after, &p);
            return Ok(());
        }
        prop_assert_eq!(after.validate(), Ok(()));
        let mut again = after.clone();
        command.revert(&mut again);
        prop_assert_eq!(&again, &p);
        command.apply(&mut again).expect("redo");
        prop_assert_eq!(&again, &after);

        let scope = cut_scope(&p, &input).unwrap();
        let frame = p.settings.frame_rate.frame_duration();
        let tracks = || p.tracks.iter().filter(|t| scope.contains(&t.id)).map(|t| &t.clips);
        let cuts = Cuts::new(absorb_slivers(on_the_grid(&ranges, p.duration(), frame), tracks, frame));
        for old in p.tracks.iter().filter(|t| scope.contains(&t.id)) {
            let new = after.track(old.id).map_or(&[][..], |t| &t.clips);
            let left = |clips: &[Clip]| clips.iter().fold(Time::ZERO, |sum, c| sum + c.duration);
            let removed = old.clips.iter().fold(Time::ZERO, |sum, c| {
                let inside = cuts.overlapping(c.start, c.end());
                inside.iter().fold(sum, |sum, r| sum + (r.end.min(c.end()) - r.start.max(c.start)))
            });
            prop_assert_eq!(left(new), left(&old.clips) - removed);
            for &at in &times {
                let at = ms(at);
                if cuts.contain(at, at + Time(1)) {
                    continue;
                }
                let shown = |clips: &[Clip], at: Time| clips.iter().find_map(|c| c.source_time(at));
                match (shown(&old.clips, at), shown(new, cuts.map(at))) {
                    (Some(a), Some(b)) => prop_assert!((a - b).flicks().abs() <= 32, "{a:?} {b:?}"),
                    (None, None) => {}
                    other => prop_assert!(false, "{other:?} at {at:?}"),
                }
            }
        }
        // Parts of one link still belong together: both were next to each other before.
        for c in after.clips().filter(|c| c.link.is_some()) {
            let mates = after.clips().filter(|m| m.link == c.link);
            for mate in mates {
                prop_assert!((mate.start - c.start).flicks().abs() <= ms(100).flicks());
            }
        }
    }
}

/// Budget (design §9): 600 ranges in an hour with linked sound and 1 200 captions in 50 ms.
#[test]
#[ignore = "timing needs a release build: cargo test -p app-core --release -- --ignored remove_ranges_timing"]
fn remove_ranges_timing() {
    let mut p = long();
    p.media[0].info.duration = Some(t(3600.0));
    linked_pair(&mut p, (0.0, 3600.0), (0.0, 3600.0));
    let mut captions = Track::new(TrackKind::Caption, "Captions 1");
    captions.clips = (0..1200)
        .map(|i| {
            let words: Vec<_> = (0..8)
                .map(|w| ("słowo", f64::from(w) * 0.35, f64::from(w + 1) * 0.35))
                .collect();
            caption(f64::from(i) * 3.0, 2.8, &words)
        })
        .collect();
    p.tracks.insert(0, captions);
    assert_eq!(p.validate(), Ok(()));
    let ranges: Vec<_> = (0..600)
        .map(|i| (f64::from(i) * 6.0 + 1.0, f64::from(i) * 6.0 + 1.8))
        .collect();
    let mut total = std::time::Duration::ZERO;
    let runs = 20;
    for _ in 0..runs {
        let mut command = cut(&p, &ranges, &[main_of(&p)]);
        let mut edited = p.clone();
        let started = std::time::Instant::now();
        command.apply(&mut edited).expect("cut");
        total += started.elapsed();
        assert_eq!(edited.tracks[main_of(&p)].clips.len(), 601);
    }
    let each = total / runs;
    println!("RemoveTimeRanges, 600 ranges: {each:?}");
    assert!(each <= std::time::Duration::from_millis(50), "{each:?}");
}
