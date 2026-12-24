use super::*;
use crate::captions::spread_words;
use crate::model::{Clip, ClipSource, TrackKind};

fn track(lines: &[&str]) -> Track {
    let mut track = Track::new(TrackKind::Caption, "Captions 1");
    for (i, text) in lines.iter().enumerate() {
        let length = Time::from_seconds(4);
        let mut clip = Clip::text("line", Time::from_seconds(4 * i as i64), length, *text);
        if let ClipSource::Text { words, .. } = &mut clip.source {
            *words = spread_words(text, length);
        }
        track.clips.push(clip);
    }
    track
}

fn found(lines: &[&str], language: FillerLanguage) -> Vec<(String, FillerTier)> {
    let matches = find_fillers(&track(lines), language);
    matches.into_iter().map(|m| (m.text, m.tier)).collect()
}

use FillerLanguage::{En, Pl};
use FillerTier::{Phrase, Sound};

#[test]
fn hesitations_match_however_long() {
    let polish = [
        "yyy", "Y", "Eee,", "ee", "hmm", "Hm...", "chm", "chmm", "umm", "ehm", "mmm", "yhm", "mhm",
        "ym", "yym", "emm", "y-y", "e-e", "yyy-eee",
    ];
    let english = [
        "um", "Umm,", "uh", "uhh", "uhm", "er", "erm", "errrm", "er-um", "hmm", "mhm", "mmm", "ehm",
    ];
    for (language, words) in [(Pl, &polish[..]), (En, &english)] {
        for word in words {
            let expected = vec![((*word).to_owned(), Sound)];
            assert_eq!(found(&[word], language), expected, "{language:?}");
        }
    }
}

#[test]
fn real_words_are_not_hesitations() {
    let polish = [
        "hum", "5 mm", "e", "um", "em", "em-dash", "my", "-", "je", "y-tak",
    ];
    let english = [
        "hum", "5 mm", "e", "y", "yyy", "err", "her", "uh-huh", "mm-hmm", "a", "-",
    ];
    for (language, texts) in [(Pl, &polish[..]), (En, &english)] {
        for text in texts {
            assert_eq!(found(&[text], language), [], "{language:?} {text}");
        }
    }
}

#[test]
fn the_longest_phrase_wins_and_stays_in_its_sentence() {
    let phrase = |text: &str| (text.to_owned(), Phrase);
    assert_eq!(
        found(&["No to znaczy, tak jakby w sensie"], Pl),
        [
            phrase("No"),
            phrase("to znaczy,"),
            phrase("tak jakby"),
            phrase("w sensie")
        ]
    );
    assert_eq!(
        found(&["po prostu yyy"], Pl),
        [phrase("po prostu"), ("yyy".into(), Sound)]
    );
    // Over the end of a line, but not of a sentence.
    assert_eq!(found(&["and you", "know what"], En), [phrase("you know")]);
    assert_eq!(found(&["I saw you. Know what"], En), []);
    assert_eq!(found(&["po?", "Prostu"], Pl), []);
    // Punctuation at the end of the phrase is fine.
    assert_eq!(found(&["I mean!"], En), [phrase("I mean!")]);
}

#[test]
fn matches_know_their_words_and_times() {
    let track = track(&["aa um", "bb you", "know"]);
    let found = find_fillers(&track, En);
    let word = |line: usize, index| WordRef {
        clip: track.clips[line].id,
        index,
    };
    let s = Time::from_seconds;
    assert_eq!((found[0].start, found[0].end), (s(2), s(4)));
    assert_eq!(found[0].words, [word(0, 1)]);
    assert_eq!(found[1].words, [word(1, 1), word(2, 0)]);
    assert_eq!(found[1].end, s(12));
}
