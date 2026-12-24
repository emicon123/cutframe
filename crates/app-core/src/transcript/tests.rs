use super::*;
use crate::captions::spread_words;
use crate::model::Clip;
use crate::time::Time;

fn s(seconds: i64) -> Time {
    Time::from_seconds(seconds)
}

/// Captions of 4 s each from 0 on, their words spread over them (none for `timed == false`).
fn project(lines: &[(&str, bool)]) -> Project {
    let mut p = Project::new("Transcript");
    let mut track = Track::new(TrackKind::Caption, "Captions 1");
    for (i, &(text, timed)) in lines.iter().enumerate() {
        let mut clip = Clip::text("line", s(4 * i as i64), s(4), text);
        if let ClipSource::Text { words, .. } = &mut clip.source
            && timed
        {
            *words = spread_words(text, s(4));
        }
        track.clips.push(clip);
    }
    p.tracks.insert(0, track);
    assert_eq!(p.validate(), Ok(()));
    p
}

fn word(p: &Project, line: usize, index: u32) -> WordRef {
    let clip = p.tracks[0].clips[line].id;
    WordRef { clip, index }
}

fn range(start: i64, end: i64) -> TimeRange {
    TimeRange::new(s(start), s(end))
}

#[test]
fn runs_of_words_become_one_range_also_over_lines() {
    let p = project(&[("aa bb cc dd", true), ("ee ff gg hh", true)]);
    let ranges = |words: &[(usize, u32)]| {
        let words: Vec<_> = words.iter().map(|&(l, i)| word(&p, l, i)).collect();
        word_ranges(&p, &words).unwrap()
    };
    assert_eq!(ranges(&[(0, 1)]), [range(1, 2)]);
    assert_eq!(ranges(&[(0, 2), (0, 1), (0, 2)]), [range(1, 3)]);
    assert_eq!(
        ranges(&[(1, 0), (0, 3), (1, 3)]),
        [range(3, 5), range(7, 8)]
    );
}

#[test]
fn a_caption_without_timings_is_not_cut_with_its_neighbours() {
    let p = project(&[("aa bb", true), ("no timings", false), ("cc dd", true)]);
    let words = [word(&p, 0, 1), word(&p, 2, 0)];
    assert_eq!(word_ranges(&p, &words), Ok(vec![range(2, 4), range(8, 10)]));
}

#[test]
fn a_word_without_length_has_no_range() {
    let mut p = project(&[("aa bb", true)]);
    if let ClipSource::Text { words, .. } = &mut p.tracks[0].clips[0].source {
        words[1].start = words[1].end;
    }
    assert_eq!(word_ranges(&p, &[word(&p, 0, 1)]), Ok(vec![]));
}

#[test]
fn words_must_exist_on_one_caption_track() {
    let mut p = project(&[("aa bb", true)]);
    let mut other = project(&[("cc dd", true)]);
    p.tracks.insert(0, other.tracks.remove(0));
    let (cc, aa) = (
        word(&p, 0, 0),
        WordRef {
            clip: p.tracks[1].clips[0].id,
            index: 0,
        },
    );
    assert!(word_ranges(&p, &[aa]).is_ok());
    let missing = ClipId::new();
    for (words, error) in [
        (vec![], CommandError::InvalidValue),
        (vec![aa, cc], CommandError::InvalidValue),
        (vec![WordRef { index: 2, ..aa }], CommandError::InvalidValue),
        (
            vec![
                aa,
                WordRef {
                    clip: missing,
                    index: 0,
                },
            ],
            CommandError::ClipNotFound(missing),
        ),
    ] {
        assert_eq!(word_ranges(&p, &words), Err(error));
    }
    p.tracks[1].kind = TrackKind::Text;
    assert_eq!(word_ranges(&p, &[aa]), Err(CommandError::InvalidValue));
}
