use proptest::prelude::*;

use super::*;
use crate::command::test_support::{
    AUDIO, MAIN, OVERLAY, PushClip, S, assert_reversible, clip, color, empty, ids, link, sound,
    starts, t, track_of, try_apply, video,
};
use crate::model::Rgba8;
use crate::time::FrameRate;

/// `project` with a 3 s song at `start` with beats every `step` seconds.
fn song(project: &mut Project, start: f64, step: f64) -> ClipId {
    let mut song = sound(project, start, 3.0, 0.0);
    song.markers = (0..)
        .map(|i| t(step * f64::from(i)))
        .take_while(|&b| b <= song.duration)
        .map(|b| Marker::new(b, "", BEAT_MARKER_COLOR))
        .collect();
    project.push_clip(AUDIO, song)
}

fn every(project: &Project, every: u32, offset: u32) -> BeatChoice {
    BeatChoice {
        track: project.tracks[AUDIO].id,
        every,
        offset,
    }
}

fn cut(
    project: &Project,
    choice: BeatChoice,
    mode: BeatCutMode,
) -> Result<(Project, BeatCutReport), CommandError> {
    let (mut command, report) = cut_to_beats(project, &choice, mode)?;
    assert_eq!(command.label(), HistoryLabel::CutToBeat);
    command.apply(&mut project.clone())?;
    Ok((assert_reversible(command.as_mut(), project), report))
}

fn ends_of(track: &Track) -> Vec<Time> {
    track.clips.iter().map(Clip::end).collect()
}

#[test]
fn detected_beats_replace_the_old_ones_and_keep_other_markers() {
    let mut p = empty();
    let id = song(&mut p, 0.0, 1.0);
    let note = Marker::new(t(1.5), "drop", Rgba8::rgb(1, 2, 3));
    p.tracks[AUDIO].clips[0].markers.insert(2, note.clone());

    let mut set = SetBeatMarkers::new(id, &[t(0.25), t(2.0), t(3.0), t(3.1), t(-0.1)]);
    assert_eq!(set.label(), HistoryLabel::DetectBeats);
    let after = assert_reversible(&mut set, &p);
    let times: Vec<_> = clip(&after, id).markers.iter().map(|m| m.time).collect();
    assert_eq!(times, [t(0.25), t(1.5), t(2.0), t(3.0)]);

    let mut clear = SetBeatMarkers::new(id, &[]);
    assert_eq!(clear.label(), HistoryLabel::ClearBeats);
    let after = assert_reversible(&mut clear, &p);
    assert_eq!(clip(&after, id).markers, [note]);
    let again = try_apply(&after, SetBeatMarkers::new(id, &[]));
    assert_eq!(again.unwrap_err(), CommandError::NothingToEdit);
}

#[test]
fn beats_are_not_written_to_a_locked_track() {
    let mut p = empty();
    let id = song(&mut p, 0.0, 1.0);
    p.tracks[AUDIO].locked = true;
    let result = try_apply(&p, SetBeatMarkers::new(id, &[t(1.0)]));
    let track = p.tracks[AUDIO].id;
    assert_eq!(result.unwrap_err(), CommandError::TrackLocked(track));
}

#[test]
fn every_clip_is_shortened_to_end_on_a_beat() {
    let mut p = empty();
    // 120 BPM from 0.1 s on.
    song(&mut p, 0.1, 0.5);
    let a = p.push_clip(MAIN, video(&p, 0.0, 1.3, 0.5));
    let b = p.push_clip(MAIN, color(1.3, 0.9));
    let c = p.push_clip(MAIN, color(2.2, 4.0));

    let (after, report) = cut(&p, every(&p, 2, 0), BeatCutMode::Shorten).unwrap();
    // Chosen beats: 0.1 (too near the start), 1.1, 2.1.
    assert_eq!(ends_of(&after.tracks[MAIN]), [t(1.1), t(1.6), t(2.1)]);
    assert_eq!(ids(&after.tracks[MAIN]), [a, b, c]);
    // `b` cannot reach 2.1 (it ends at 2.0): it ends on its last beat, 1.6.
    assert_eq!(
        report,
        BeatCutReport {
            cuts: 3,
            too_short: 0
        }
    );
    // The content stays, only the end goes; the music did not move.
    assert_eq!(clip(&after, a).source_in(), t(0.5));
    assert_eq!(after.tracks[AUDIO], p.tracks[AUDIO]);
}

#[test]
fn the_music_stays_when_it_starts_over_a_later_clip_and_titles_follow() {
    let mut p = empty();
    let music = song(&mut p, 3.0, 0.5);
    p.push_clip(MAIN, color(0.0, 3.3));
    let b = p.push_clip(MAIN, color(3.3, 2.0));
    let title = p.push_clip(OVERLAY, color(3.5, 0.5));

    let (after, _) = cut(&p, every(&p, 1, 0), BeatCutMode::Shorten).unwrap();
    assert_eq!(starts(&after.tracks[MAIN]), [t(0.0), t(3.0)]);
    assert_eq!(clip(&after, music).start, t(3.0));
    // 0.2 s into `b`, as before.
    assert_eq!(clip(&after, title).start - clip(&after, b).start, t(0.2));
}

#[test]
fn linked_sound_is_shortened_with_its_picture() {
    let mut p = empty();
    p.tracks.push(crate::model::Track::new(
        crate::model::TrackKind::Audio,
        "Sound",
    ));
    song(&mut p, 0.0, 1.0);
    let picture = p.push_clip(MAIN, video(&p, 0.0, 1.5, 0.0));
    let voice = p.push_clip(AUDIO + 1, sound(&p, 0.0, 1.5, 0.0));
    let picture2 = p.push_clip(MAIN, video(&p, 1.5, 1.4, 2.0));
    let voice2 = p.push_clip(AUDIO + 1, sound(&p, 1.5, 1.4, 2.0));
    link(&mut p, &[picture, voice]);
    link(&mut p, &[picture2, voice2]);

    let (after, _) = cut(&p, every(&p, 1, 0), BeatCutMode::Shorten).unwrap();
    for (picture, voice) in [(picture, voice), (picture2, voice2)] {
        let (picture, sound) = (clip(&after, picture), clip(&after, voice));
        assert_eq!(picture.duration, t(1.0));
        assert_eq!(
            (picture.start, picture.duration),
            (sound.start, sound.duration)
        );
        assert_eq!(track_of(&after, voice), AUDIO + 1);
    }

    p.tracks[AUDIO + 1].locked = true;
    let locked = cut(&p, every(&p, 1, 0), BeatCutMode::Shorten);
    let track = p.tracks[AUDIO + 1].id;
    assert_eq!(locked.unwrap_err(), CommandError::TrackLocked(track));
}

#[test]
fn clips_too_short_for_a_beat_are_counted() {
    let mut p = empty();
    song(&mut p, 0.0, 1.0);
    let a = p.push_clip(MAIN, color(0.0, 0.4));
    let b = p.push_clip(MAIN, color(0.4, 0.8));
    let c = p.push_clip(MAIN, color(1.2, 1.4));
    let (after, report) = cut(&p, every(&p, 1, 0), BeatCutMode::Shorten).unwrap();
    assert_eq!(ends_of(&after.tracks[MAIN]), [t(0.4), t(1.0), t(2.0)]);
    assert_eq!(
        report,
        BeatCutReport {
            cuts: 2,
            too_short: 1
        }
    );
    assert_eq!(ids(&after.tracks[MAIN]), [a, b, c]);
}

#[test]
fn clips_before_and_after_the_music_keep_their_length() {
    let mut p = empty();
    song(&mut p, 4.0, 0.5);
    p.push_clip(MAIN, color(0.0, 3.0));
    p.push_clip(MAIN, color(3.0, 2.2));
    p.push_clip(MAIN, color(5.2, 2.0));
    p.push_clip(MAIN, color(7.2, 5.0));
    let (after, report) = cut(&p, every(&p, 4, 0), BeatCutMode::Shorten).unwrap();
    // Chosen beats: 4 and 6; from 6 on there is no other one.
    assert_eq!(
        ends_of(&after.tracks[MAIN]),
        [t(3.0), t(4.0), t(6.0), t(11.0)]
    );
    assert_eq!(report.too_short, 0);
}

#[test]
fn gaps_stay_on_a_main_track_that_is_not_magnetic() {
    let mut p = empty();
    p.magnetic = false;
    song(&mut p, 0.0, 1.0);
    p.push_clip(MAIN, color(0.0, 1.5));
    p.push_clip(MAIN, color(2.0, 1.0));
    let (after, _) = cut(&p, every(&p, 1, 0), BeatCutMode::Shorten).unwrap();
    assert_eq!(starts(&after.tracks[MAIN]), [t(0.0), t(1.5)]);
    assert_eq!(ends_of(&after.tracks[MAIN]), [t(1.0), t(2.0)]);
}

#[test]
fn a_clip_is_split_at_every_chosen_beat_with_its_sound() {
    let mut p = empty();
    song(&mut p, 0.0, 0.5);
    let picture = p.push_clip(MAIN, video(&p, 0.0, 2.8, 1.0));
    let (after, report) = cut(&p, every(&p, 2, 1), BeatCutMode::Split).unwrap();
    assert_eq!(
        starts(&after.tracks[MAIN]),
        [t(0.0), t(0.5), t(1.5), t(2.5)]
    );
    assert_eq!(
        report,
        BeatCutReport {
            cuts: 3,
            too_short: 0
        }
    );
    assert_eq!(after.tracks[MAIN].clips[0].id, picture);
    let sources: Vec<_> = after.tracks[MAIN]
        .clips
        .iter()
        .map(Clip::source_in)
        .collect();
    assert_eq!(sources, [t(1.0), t(1.5), t(2.5), t(3.5)]);
}

#[test]
fn a_clip_can_be_split_at_its_own_beats_but_not_shortened_to_them() {
    let mut p = empty();
    let mut film = video(&p, 0.0, 3.0, 0.0);
    film.markers = [1.0, 2.0]
        .map(|b| Marker::new(t(b), "", BEAT_MARKER_COLOR))
        .to_vec();
    p.push_clip(MAIN, film);
    let choice = BeatChoice {
        track: p.main_track,
        ..every(&p, 1, 0)
    };
    let (after, _) = cut(&p, choice, BeatCutMode::Split).unwrap();
    assert_eq!(starts(&after.tracks[MAIN]), [t(0.0), t(1.0), t(2.0)]);
    let shortened = cut(&p, choice, BeatCutMode::Shorten);
    assert_eq!(shortened.unwrap_err(), CommandError::InvalidValue);
}

#[test]
fn nothing_to_cut_and_bad_choices_are_errors() {
    let mut p = empty();
    let none = |p: &Project, mode| cut(p, every(p, 1, 0), mode).unwrap_err();
    p.push_clip(MAIN, color(0.0, 2.0));
    for mode in [BeatCutMode::Split, BeatCutMode::Shorten] {
        assert_eq!(none(&p, mode), CommandError::NothingToEdit, "no beats");
    }
    song(&mut p, 0.0, 1.0);
    // The only end is on a beat already.
    assert_eq!(
        cut(&p, every(&p, 2, 0), BeatCutMode::Shorten).unwrap_err(),
        CommandError::NothingToEdit
    );
    assert_eq!(
        cut(&p, every(&p, 0, 0), BeatCutMode::Split).unwrap_err(),
        CommandError::InvalidValue
    );
    let unknown = BeatChoice {
        track: TrackId::new(),
        every: 1,
        offset: 0,
    };
    assert_eq!(
        cut(&p, unknown, BeatCutMode::Split).unwrap_err(),
        CommandError::TrackNotFound(unknown.track)
    );
}

proptest! {
    /// Whatever the clips and the beats, the edit is valid and reversible, and as many ends as it
    /// says lie within half a frame of a beat.
    #[test]
    fn cuts_land_within_half_a_frame_of_a_beat(
        lengths in prop::collection::vec(1i64..4_000, 1..12),
        first in 0i64..900,
        step in 180i64..1_100,
        every_nth in 1u32..5,
        start in 0i64..500,
        ntsc: bool,
        split: bool,
        magnetic: bool,
    ) {
        const MS: i64 = S / 1000;
        let mut p = empty();
        p.magnetic = magnetic;
        if ntsc {
            p.settings.frame_rate = FrameRate::NTSC_30;
        }
        let frame = p.settings.frame_rate.frame_duration();
        let mut at = Time::ZERO;
        for length in lengths {
            let length = Time((length * MS).max(frame.flicks()));
            let mut card = color(0.0, 1.0);
            (card.start, card.duration) = (at, length);
            at = at + length;
            p.push_clip(MAIN, card);
        }
        let mut music = sound(&p, 0.0, 3.0, 0.0);
        music.start = Time(start * MS);
        music.markers = (0..)
            .map(|i| Time((first + i * step) * MS))
            .take_while(|&b| b <= music.duration)
            .map(|b| Marker::new(b, "", BEAT_MARKER_COLOR))
            .collect();
        p.push_clip(AUDIO, music);

        let mode = if split { BeatCutMode::Split } else { BeatCutMode::Shorten };
        if let Ok((after, report)) = cut(&p, every(&p, every_nth, 0), mode) {
            prop_assert_eq!(&after.tracks[AUDIO], &p.tracks[AUDIO]);
            let beats = beat_times(&after.tracks[AUDIO]);
            let on_beat = |end: &Time| {
                beats.iter().any(|&b| 2 * (b - *end).flicks().abs() <= frame.flicks())
            };
            let on_beat = ends_of(&after.tracks[MAIN]).iter().filter(|e| on_beat(e)).count();
            prop_assert!(on_beat >= report.cuts as usize);
        }
    }
}
