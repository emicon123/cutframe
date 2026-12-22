use super::*;
use crate::effects::EffectId;
use crate::media::MediaId;
use crate::model::{ClipSource, Rgba8};
use crate::time::{FLICKS_PER_SECOND, Speed};

const S: i64 = FLICKS_PER_SECOND;
const RATE: FrameRate = FrameRate::FPS_30;

fn frames(n: i64) -> Time {
    Time::from_frames(n, RATE)
}

fn secs(s: f64) -> Time {
    Time((s * S as f64).round() as i64)
}

fn transition(duration: Time) -> Transition {
    Transition {
        effect: EffectRef {
            id: "cross-dissolve".parse::<EffectId>().unwrap(),
            version: 1,
        },
        duration,
        params: BTreeMap::new(),
    }
}

fn card(start: Time, duration: Time) -> Clip {
    Clip::color("card", start, duration, Rgba8::BLACK)
}

/// A video track of back-to-back cards with these lengths, starting at 0.
fn track(lengths: &[Time]) -> Track {
    let mut track = Track::new(TrackKind::Video, "Video");
    let mut start = Time::ZERO;
    for &length in lengths {
        track.clips.push(card(start, length));
        start = start + length;
    }
    track
}

fn durations(track: &Track) -> Vec<Option<Time>> {
    track
        .clips
        .iter()
        .map(|c| c.transition.as_ref().map(|t| t.duration))
        .collect()
}

fn project_with(track: Track) -> Project {
    let mut project = Project::new("t");
    let main = project.main_index().unwrap();
    project.magnetic = false;
    project.tracks[main] = Track {
        id: project.main_track,
        ..track
    };
    project
}

#[test]
fn the_window_is_centred_on_the_cut_with_the_odd_flick_after_it() {
    let t = transition(Time(15));
    assert_eq!((t.before_cut(), t.after_cut()), (Time(7), Time(8)));
    assert_eq!(t.window(Time(100)), (Time(93), Time(108)));
    let even = transition(frames(16));
    assert_eq!(even.before_cut(), frames(8));
    assert_eq!(even.after_cut(), frames(8));
}

#[test]
fn the_active_transition_covers_its_window_with_progress() {
    let mut tr = track(&[secs(1.0), secs(1.0), secs(1.0)]);
    tr.clips[0].transition = Some(transition(secs(0.5)));
    let at = |s: f64| active_transition(&tr, secs(s));
    assert!(at(0.74).is_none());
    let start = at(0.75).unwrap();
    assert_eq!(start.left.id, tr.clips[0].id);
    assert_eq!(start.right.id, tr.clips[1].id);
    assert_eq!(start.start, secs(0.75));
    assert_eq!(start.progress, 0.0);
    assert!((at(1.0).unwrap().progress - 0.5).abs() < 1e-6);
    assert!(at(1.2499).unwrap().progress < 1.0);
    assert!(at(1.25).is_none(), "the window end is exclusive");
    assert!(at(2.0).is_none(), "the second cut has no transition");

    let mut text = tr.clone();
    text.kind = TrackKind::Text;
    assert!(active_transition(&text, secs(1.0)).is_none());
}

#[test]
fn allowed_durations_leave_room_for_the_neighbouring_transitions() {
    let mut tr = track(&[frames(30), frames(20), frames(30)]);
    // Alone: a <= 30 frames and b <= 20 frames, so at most 40 frames.
    assert_eq!(
        allowed_durations(&tr, 0, RATE),
        Some((frames(2), frames(40)))
    );
    // The middle clip already spends 12 frames before its own cut (a 24-frame transition).
    tr.clips[1].transition = Some(transition(frames(24)));
    assert_eq!(
        allowed_durations(&tr, 0, RATE),
        Some((frames(2), frames(16)))
    );
    // ... and the first cut's 16-frame transition spends 8 frames of it after the cut.
    tr.clips[0].transition = Some(transition(frames(16)));
    assert_eq!(
        allowed_durations(&tr, 1, RATE),
        Some((frames(2), frames(24)))
    );
    // No next clip, or a gap: no cut.
    assert_eq!(allowed_durations(&tr, 2, RATE), None);
    tr.clips[2].start = tr.clips[2].start + frames(1);
    assert_eq!(allowed_durations(&tr, 1, RATE), None);
    // Two one-frame clips hold exactly the two-frame minimum; a shorter one leaves no room.
    let short = track(&[frames(1), frames(1)]);
    assert_eq!(
        allowed_durations(&short, 0, RATE),
        Some((frames(2), frames(2)))
    );
    let shorter = track(&[frames(1), frames(1) - Time(1)]);
    assert_eq!(allowed_durations(&shorter, 0, RATE), None);
    let mut audio = track(&[frames(30), frames(30)]);
    audio.kind = TrackKind::Audio;
    assert_eq!(allowed_durations(&audio, 0, RATE), None);
}

#[test]
fn allowed_durations_round_down_to_whole_frames() {
    let tr = track(&[frames(10) + Time(5), frames(10) + Time(5)]);
    assert_eq!(
        allowed_durations(&tr, 0, RATE),
        Some((frames(2), frames(20)))
    );
}

#[test]
fn snapping_rounds_to_the_nearest_frame_with_a_two_frame_minimum() {
    assert_eq!(snap_duration(secs(0.5), RATE), frames(15));
    assert_eq!(
        snap_duration(frames(4) + Time(frames(1).flicks() / 2), RATE),
        frames(5)
    );
    assert_eq!(snap_duration(Time(1), RATE), frames(2));
    assert_eq!(
        snap_duration(secs(0.5), FrameRate::NTSC_30),
        Time::from_frames(15, FrameRate::NTSC_30),
        "14.985 frames"
    );
}

#[test]
fn normalize_drops_transitions_without_a_cut() {
    let mut tr = track(&[secs(1.0), secs(1.0), secs(1.0)]);
    for clip in &mut tr.clips {
        clip.transition = Some(transition(frames(10)));
    }
    // A gap after the second clip, and the last clip has no next clip.
    tr.clips[2].start = tr.clips[2].start + frames(1);
    let mut project = project_with(tr);
    normalize_transitions(&mut project);
    let main = project.main().unwrap();
    assert_eq!(durations(main), vec![Some(frames(10)), None, None]);
    assert_eq!(project.validate(), Ok(()));
}

#[test]
fn normalize_drops_transitions_off_video_tracks() {
    let mut project = Project::new("t");
    let mut tr = track(&[secs(1.0), secs(1.0)]);
    tr.kind = TrackKind::Text;
    for clip in &mut tr.clips {
        clip.source = ClipSource::Text {
            content: "a".into(),
            style: crate::text::TextStyle::default(),
            words: Vec::new(),
            spans: Vec::new(),
        };
    }
    tr.clips[0].transition = Some(transition(frames(10)));
    project.tracks.insert(0, tr);
    assert!(matches!(
        project.validate(),
        Err(crate::ValidationError::ClipTransition { .. })
    ));
    normalize_transitions(&mut project);
    assert!(project.tracks[0].clips[0].transition.is_none());
    assert_eq!(project.validate(), Ok(()));
}

#[test]
fn normalize_shortens_later_transitions_first_and_drops_what_does_not_fit() {
    // Clips of 60, 20, 60, 3 and 60 frames with a transition on each of the first four cuts.
    let mut tr = track(&[frames(60), frames(20), frames(60), frames(3), frames(60)]);
    tr.clips[0].transition = Some(transition(frames(30)));
    tr.clips[1].transition = Some(transition(frames(24)));
    tr.clips[2].transition = Some(transition(frames(10)));
    tr.clips[3].transition = Some(transition(frames(10)));
    let mut project = project_with(tr);
    assert!(project.validate().is_err());
    normalize_transitions(&mut project);
    let main = project.main().unwrap();
    // The first fits (15 frames on each side) and keeps its length.
    assert_eq!(
        main.clips[0].transition.as_ref().unwrap().duration,
        frames(30)
    );
    // The second shares the 20-frame clip with the first: a <= 20 - 15 = 5 frames, so 10.
    assert_eq!(
        main.clips[1].transition.as_ref().unwrap().duration,
        frames(10)
    );
    // Into the 3-frame clip: b <= 3 frames, so 6 frames.
    assert_eq!(
        main.clips[2].transition.as_ref().unwrap().duration,
        frames(6)
    );
    // Out of it: a <= 3 - 3 = 0 frames: d <= 1 flick, below the minimum, dropped.
    assert!(main.clips[3].transition.is_none());
    assert_eq!(project.validate(), Ok(()));
    let normalized = project.clone();
    normalize_transitions(&mut project);
    assert_eq!(project, normalized, "normalize is idempotent");
}

#[test]
fn normalize_keeps_fitting_transitions_unchanged_even_below_the_minimum() {
    let mut tr = track(&[secs(1.0), secs(1.0)]);
    tr.clips[0].transition = Some(transition(Time(1000)));
    let mut project = project_with(tr);
    assert_eq!(project.validate(), Ok(()));
    let before = project.clone();
    normalize_transitions(&mut project);
    assert_eq!(project, before);
}

#[test]
fn validation_checks_the_transition_rules() {
    let invalid = |edit: &dyn Fn(&mut Track)| {
        let mut tr = track(&[secs(1.0), secs(1.0), secs(1.0)]);
        tr.clips[0].transition = Some(transition(frames(10)));
        edit(&mut tr);
        matches!(
            project_with(tr).validate(),
            Err(crate::ValidationError::ClipTransition { .. })
        )
    };
    assert!(!invalid(&|_| {}), "the base is valid");
    assert!(invalid(&|t| t.clips[0]
        .transition
        .as_mut()
        .unwrap()
        .duration = Time::ZERO));
    assert!(invalid(&|t| t.clips[0]
        .transition
        .as_mut()
        .unwrap()
        .effect
        .version = 0));
    assert!(invalid(&|t| {
        t.clips[0]
            .transition
            .as_mut()
            .unwrap()
            .params
            .insert("x".into(), ParamValue::Number(f32::NAN));
    }));
    assert!(invalid(
        &|t| t.clips[2].transition = Some(transition(frames(10)))
    ));
    assert!(invalid(&|t| {
        t.clips[2].start = t.clips[2].start + Time(1);
        t.clips[1].transition = Some(transition(frames(10)));
    }));
    // Two transitions sharing the middle clip: 0.5 s + 0.5 s fits, more does not.
    assert!(!invalid(&|t| {
        t.clips[0].transition = Some(transition(secs(1.0)));
        t.clips[1].transition = Some(transition(secs(1.0)));
    }));
    assert!(invalid(&|t| {
        t.clips[0].transition = Some(transition(secs(1.0)));
        t.clips[1].transition = Some(transition(secs(1.0) + Time(2)));
    }));
    // A transition longer than twice the right clip.
    assert!(invalid(
        &|t| t.clips[0].transition = Some(transition(secs(2.0) + Time(1)))
    ));
}

// ---- Handles (`Clip::handle_sample_time`, design §4.5) ----

/// A 2 s media clip at 10 s using source 1 s..3 s of a 5 s video, at `percent`, maybe reversed.
fn media_clip(percent: u16, reverse: bool) -> Clip {
    let mut clip = card(secs(10.0), secs(2.0));
    clip.source = ClipSource::Media {
        media: MediaId::new(),
        source_in: secs(1.0),
        speed: Speed::new(percent).unwrap(),
        reverse,
        loop_len: None,
        curve: None,
    };
    clip
}

const LEN: Option<Time> = Some(Time(5 * S));

#[test]
fn handles_continue_the_mapping_and_hold_the_edge_frames() {
    let frame = RATE.frame_duration();
    let half = Time(frame.flicks() / 2);
    let clip = media_clip(100, false);
    let at = |s: f64| clip.handle_sample_time(secs(s), frame, LEN);
    // Inside: exactly the frame the clip shows anyway.
    for s in [10.0, 10.5, 11.9] {
        assert_eq!(at(s), clip.frame_sample_time(secs(s), frame));
    }
    // Before the start: the media before source_in, down to 0, then the first frame is held.
    assert_eq!(at(9.5), Some(secs(0.5) + half));
    assert_eq!(at(8.0), Some(Time::ZERO));
    // After the end: the media after the used range, up to the last flick.
    assert_eq!(at(13.0), Some(secs(4.0) + half));
    assert_eq!(at(14.5), Some(Time(5 * S - 1)));
    // Unknown length: no upper clamp.
    assert_eq!(
        clip.handle_sample_time(secs(14.5), frame, None),
        Some(secs(5.5) + half)
    );
}

#[test]
fn handles_follow_speed_and_direction() {
    let frame = RATE.frame_duration();
    let half = Time(frame.flicks() / 2);
    // 2x forward: 2 s of timeline use 4 s of source (1 s..5 s); 0.25 s before the start is 0.5 s
    // of source before source_in.
    let fast = media_clip(200, false);
    assert_eq!(
        fast.handle_sample_time(secs(9.75), frame, LEN),
        Some(secs(0.5) + Time(half.flicks() * 2))
    );
    assert_eq!(
        fast.handle_sample_time(secs(12.5), frame, LEN),
        Some(Time(5 * S - 1)),
        "the used range already reaches the end: held"
    );
    // Reversed at 1x: the clip plays 3 s down to 1 s, so before its start comes the media
    // after 3 s and after its end the media before 1 s.
    let reversed = media_clip(100, true);
    assert_eq!(
        reversed.handle_sample_time(secs(9.5), frame, LEN),
        Some(secs(3.5) - half - Time(1))
    );
    assert_eq!(
        reversed.handle_sample_time(secs(12.5), frame, LEN),
        Some(secs(0.5) - half - Time(1))
    );
    assert_eq!(
        reversed.handle_sample_time(secs(14.0), frame, LEN),
        Some(Time::ZERO)
    );
}

#[test]
fn stills_and_cards_always_have_handles() {
    let frame = RATE.frame_duration();
    let mut freeze = card(secs(10.0), secs(2.0));
    freeze.source = ClipSource::Freeze {
        media: MediaId::new(),
        source_time: secs(1.5),
    };
    assert_eq!(
        freeze.handle_sample_time(secs(8.0), frame, LEN),
        Some(secs(1.5))
    );
    let colour = card(secs(10.0), secs(2.0));
    assert_eq!(colour.handle_sample_time(secs(8.0), frame, LEN), None);
    // Images run at 1x from 0 with no length: before the start the clamp holds 0.
    let mut image = card(secs(10.0), secs(2.0));
    image.source = ClipSource::media_at(MediaId::new(), Time::ZERO);
    assert_eq!(
        image.handle_sample_time(secs(9.0), frame, None),
        Some(Time::ZERO)
    );
    assert!(image.handle_sample_time(secs(13.0), frame, None).is_some());
}

#[test]
fn handle_local_time_clamps_into_the_clip() {
    let clip = card(secs(10.0), secs(2.0));
    assert_eq!(clip.handle_local_time(secs(9.0)), Time::ZERO);
    assert_eq!(clip.handle_local_time(secs(11.0)), secs(1.0));
    assert_eq!(clip.handle_local_time(secs(13.0)), secs(2.0));
}
