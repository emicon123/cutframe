use super::*;
use crate::Document;
use crate::captions::CaptionWord;
use crate::command::test_support::{
    AUDIO, MAIN, OVERLAY, PushClip, assert_reversible, clip, color, empty, link, sound, t, video,
    with_speed,
};
use crate::command::{AutoReframe, Batch, Command, SetProjectSettings};
use crate::model::Track;
use crate::time::FLICKS_PER_SECOND;
use crate::tracking::reframe::{SubjectScene, reframe};

fn range(start: f64, end: f64) -> TimeRange {
    TimeRange::new(t(start), t(end))
}

/// The 5 s video on the main track, its sound linked on the audio track, and a card behind it.
fn talk() -> (Project, ClipId, ClipId) {
    let mut project = empty();
    let mut picture = video(&project, 0.0, 5.0, 0.0);
    picture.audio = None;
    let picture = project.push_clip(MAIN, picture);
    let voice = project.push_clip(AUDIO, sound(&project, 0.0, 5.0, 0.0));
    link(&mut project, &[picture, voice]);
    project.push_clip(MAIN, color(5.0, 1.0));
    project.validate().unwrap();
    (project, picture, voice)
}

fn caption(start: f64, words: &[&str]) -> Clip {
    let content = words.join(" ");
    let mut clip = Clip::text("line", t(start), t(words.len() as f64 * 0.5), &content);
    let mut byte = 0;
    let timed = words
        .iter()
        .enumerate()
        .map(|(i, word)| {
            let from = byte;
            byte += word.len() as u32 + 1;
            CaptionWord {
                start: t(0.5 * i as f64),
                end: t(0.5 * i as f64 + 0.4),
                byte_start: from,
                byte_end: from + word.len() as u32,
            }
        })
        .collect();
    if let ClipSource::Text { words, .. } = &mut clip.source {
        *words = timed;
    }
    clip
}

#[test]
fn copies_go_to_the_end_with_their_sound_and_the_clip_stays() {
    let (project, picture, voice) = talk();
    // The later one was listed first.
    let ranges = [range(3.0, 4.5), range(1.0, 2.0)];
    let copies = copy_highlights(&project, picture, &ranges, "Highlight").unwrap();
    let mut paste = copies.paste;
    assert_eq!(paste.label(), HistoryLabel::AddHighlights);
    let after = assert_reversible(&mut paste, &project);
    assert_eq!(clip(&after, picture), clip(&project, picture));
    assert_eq!(clip(&after, voice), clip(&project, voice));
    let [late, early] = copies.clips[..] else {
        panic!("one per range");
    };
    for (id, name, start, source, length) in [
        (early, "Highlight 1", 6.0, 1.0, 1.0),
        (late, "Highlight 2", 7.0, 3.0, 1.5),
    ] {
        let copy = clip(&after, id);
        assert_eq!(copy.name, name);
        assert_eq!((copy.start, copy.duration), (t(start), t(length)));
        assert_eq!(copy.source_in(), t(source));
        let linked: Vec<&Clip> = after
            .clips()
            .filter(|c| c.link == copy.link && c.id != id)
            .collect();
        let [heard] = linked[..] else {
            panic!("{} linked", linked.len());
        };
        assert_eq!((heard.start, heard.duration), (copy.start, copy.duration));
        assert_eq!(heard.source_in(), copy.source_in());
        let audio = heard.audio.as_ref().unwrap();
        let fade = Time(FLICKS_PER_SECOND / 200);
        assert_eq!((audio.fade_in, audio.fade_out), (fade, fade));
    }
    assert_ne!(clip(&after, early).link, clip(&after, late).link);
}

#[test]
fn captions_come_along_word_by_word_from_visible_tracks() {
    let (mut project, picture, _) = talk();
    let mut shown = Track::new(TrackKind::Caption, "Captions");
    shown.clips = vec![
        caption(0.5, &["one", "two", "three"]),
        caption(2.0, &["four", "five."]),
    ];
    let mut hidden = Track::new(TrackKind::Caption, "Hidden");
    hidden.clips = vec![caption(0.5, &["no", "no", "no"])];
    hidden.hidden = true;
    project.tracks.insert(0, hidden);
    project.tracks.insert(0, shown);
    project.validate().unwrap();
    let copies = copy_highlights(&project, picture, &[range(1.0, 2.3)], "H").unwrap();
    let mut paste = copies.paste;
    let after = assert_reversible(&mut paste, &project);
    let lines: Vec<(&str, Time)> = after.tracks[0].clips[2..]
        .iter()
        .map(|c| match &c.source {
            ClipSource::Text { content, .. } => (content.as_str(), c.start),
            _ => panic!("a caption"),
        })
        .collect();
    assert_eq!(lines, [("two three", t(6.0)), ("four", t(7.0))]);
    assert_eq!(after.tracks[1].clips.len(), 1);
    assert_eq!(after.tracks.len(), project.tracks.len());
}

#[test]
fn speed_and_reverse_keep_showing_the_same_pictures() {
    for (percent, reverse) in [(200, false), (50, false), (200, true), (100, true)] {
        let mut project = empty();
        let source = with_speed(video(&project, 1.0, 2.0, 0.5), percent, reverse);
        let id = project.push_clip(OVERLAY, source.clone());
        project.validate().unwrap();
        let copies = copy_highlights(&project, id, &[range(0.5, 1.5)], "H").unwrap();
        let mut paste = copies.paste;
        let after = assert_reversible(&mut paste, &project);
        let copy = clip(&after, copies.clips[0]);
        assert_eq!(after.clip(copy.id).unwrap().0, MAIN);
        for offset in [0.0, 0.3, 0.9] {
            let (was, is) = (
                source.source_time(t(1.5 + offset)).unwrap(),
                copy.source_time(copy.start + t(offset)).unwrap(),
            );
            assert!((was - is).flicks().abs() <= 1, "{percent} {reverse}");
        }
    }
}

#[test]
fn a_main_track_that_is_not_magnetic_gets_them_at_its_end_too() {
    let (mut project, picture, _) = talk();
    project.magnetic = false;
    project.tracks[MAIN].clips[1].start = t(9.0);
    let copies = copy_highlights(&project, picture, &[range(0.0, 1.0)], "H").unwrap();
    let mut paste = copies.paste;
    let after = assert_reversible(&mut paste, &project);
    assert_eq!(clip(&after, copies.clips[0]).start, t(10.0));
}

#[test]
fn what_cannot_be_copied_is_refused() {
    let (mut project, picture, voice) = talk();
    let card = project.tracks[MAIN].clips[1].id;
    let refused = |project: &Project, id, ranges: &[TimeRange]| {
        copy_highlights(project, id, ranges, "H").expect_err("refused")
    };
    let good = [range(1.0, 2.0)];
    for ranges in [
        &[][..],
        &[range(1.0, 1.0)],
        &[range(2.0, 1.0)],
        &[range(-1.0, 1.0)],
        &[range(4.0, 5.1)],
        &[range(2.0, 3.0), range(1.0, 2.5)],
        &[TimeRange::new(Time(i64::MIN), Time(i64::MAX))],
    ] {
        let err = refused(&project, picture, ranges);
        assert_eq!(err, CommandError::InvalidValue, "{ranges:?}");
    }
    for id in [card, voice] {
        assert_eq!(refused(&project, id, &good), CommandError::InvalidValue);
    }
    let gone = ClipId::new();
    assert_eq!(
        refused(&project, gone, &good),
        CommandError::ClipNotFound(gone)
    );
    project.tracks[MAIN].locked = true;
    let main = project.main_track;
    assert_eq!(
        refused(&project, picture, &good),
        CommandError::TrackLocked(main)
    );
}

/// As the shell puts them together for 9:16.
#[test]
fn an_upright_format_and_the_reframed_copies_are_one_undo_step() {
    let (project, picture, _) = talk();
    let mut copies =
        copy_highlights(&project, picture, &[range(0.0, 1.0), range(2.0, 3.0)], "H").unwrap();
    let mut upright = project.settings;
    (upright.width, upright.height) = (1080, 1920);
    let mut settings = SetProjectSettings::new(upright);
    let mut scratch = project.clone();
    settings.apply(&mut scratch).unwrap();
    copies.paste.apply(&mut scratch).unwrap();
    let nobody = |clip: &Clip| SubjectScene {
        range: clip.source_in()..clip.source_end().unwrap(),
        subject: None,
    };
    let edits = copies
        .clips
        .iter()
        .map(|&id| {
            let copy = clip(&scratch, id);
            let edit = reframe(&scratch, copy, &[nobody(copy)]).unwrap();
            (id, edit.expect("a wide picture"))
        })
        .collect();
    copies.paste.revert(&mut scratch);
    settings.revert(&mut scratch);
    assert_eq!(scratch, project);

    let mut document = Document::new(project.clone());
    let batch = Batch::new(
        HistoryLabel::AddHighlights,
        vec![
            Box::new(settings),
            Box::new(copies.paste),
            Box::new(AutoReframe::new(edits)),
        ],
    );
    document.execute(Box::new(batch)).unwrap();
    let after = document.project().clone();
    assert_eq!((after.settings.width, after.settings.height), (1080, 1920));
    for &id in &copies.clips {
        let fit = clip(&after, id).visual.as_ref().unwrap().fit;
        assert_eq!(fit, crate::props::FitMode::Fill);
    }
    assert_eq!(document.history_len(), 1);
    document.undo();
    assert_eq!(document.project(), &project);
    assert!(document.redo());
    assert_eq!(document.project(), &after);
}
