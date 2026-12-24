//! Finding filler words in a transcript (design `speech-tools.md` §4.4): hesitation sounds, which
//! are safe to cut, and phrases, which often are real words and need a look.

use serde::{Deserialize, Serialize};

use crate::model::Track;
use crate::time::Time;
use crate::transcript::{SpokenWord, WordRef, spoken_words};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum FillerLanguage {
    Pl,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum FillerTier {
    /// A hesitation ("yyy", "um").
    Sound,
    /// Words that are often used as filler ("you know").
    Phrase,
}

/// One filler in a transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct FillerMatch {
    pub words: Vec<WordRef>,
    /// The words as written, joined with spaces.
    pub text: String,
    /// Timeline time of the first word's start and the last word's end.
    pub start: Time,
    pub end: Time,
    pub tier: FillerTier,
}

/// A sound with repeated letters written once, and the letters it needs at least.
type Sound = (&'static str, usize);

/// "mm" is left out, because it also means millimetres.
const COMMON_SOUNDS: [Sound; 5] = [("m", 3), ("hm", 2), ("mhm", 3), ("chm", 3), ("ehm", 3)];
const POLISH_SOUNDS: [Sound; 6] = [
    ("um", 3),
    ("y", 1),
    ("e", 2),
    ("ym", 2),
    ("em", 3),
    ("yhm", 3),
];
const ENGLISH_SOUNDS: [Sound; 4] = [("um", 2), ("uh", 2), ("uhm", 3), ("erm", 3)];

const POLISH_PHRASES: [&[&str]; 10] = [
    &["znaczy"],
    &["to", "znaczy"],
    &["wiesz"],
    &["jakby"],
    &["tak", "jakby"],
    &["w", "sensie"],
    &["no"],
    &["po", "prostu"],
    &["generalnie"],
    &["w", "zasadzie"],
];
const ENGLISH_PHRASES: [&[&str]; 8] = [
    &["like"],
    &["you", "know"],
    &["i", "mean"],
    &["basically"],
    &["actually"],
    &["sort", "of"],
    &["kind", "of"],
    &["literally"],
];

impl FillerLanguage {
    fn phrases(self) -> &'static [&'static [&'static str]] {
        match self {
            FillerLanguage::Pl => &POLISH_PHRASES,
            FillerLanguage::En => &ENGLISH_PHRASES,
        }
    }

    /// Whether `word` (normalised) is a hesitation: a sound, or sounds joined with hyphens, where
    /// one letter of a drawn-out vowel is enough ("e-e").
    fn is_sound(self, word: &str) -> bool {
        if word.contains('-') {
            let vowel = |part: &str| self == FillerLanguage::Pl && matches!(part, "y" | "e");
            return word.split('-').all(|p| vowel(p) || self.is_simple_sound(p));
        }
        self.is_simple_sound(word)
    }

    fn is_simple_sound(self, word: &str) -> bool {
        let own: &[Sound] = match self {
            FillerLanguage::Pl => &POLISH_SOUNDS,
            FillerLanguage::En => &ENGLISH_SOUNDS,
        };
        // "err" is a verb, so "er" does not stretch.
        if self == FillerLanguage::En && word == "er" {
            return true;
        }
        let length = word.chars().count();
        let mut letters: Vec<char> = word.chars().collect();
        letters.dedup();
        let once: String = letters.into_iter().collect();
        COMMON_SOUNDS
            .iter()
            .chain(own)
            .any(|&(sound, min)| once == sound && length >= min)
    }
}

/// `word` in lower case without punctuation around it.
fn normalised(word: &str) -> String {
    word.to_lowercase()
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_owned()
}

/// The fillers of the caption track `track`, in time order. They never share a word: at each word
/// the longest phrase wins. A phrase may go over the end of a caption but not of a sentence.
pub fn find_fillers(track: &Track, language: FillerLanguage) -> Vec<FillerMatch> {
    let spoken = spoken_words(track);
    let words: Vec<String> = spoken.iter().map(|w| normalised(w.text)).collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < words.len() {
        let phrase = language
            .phrases()
            .iter()
            .filter(|p| {
                words[at..].len() >= p.len() && words[at..].iter().zip(**p).all(|(a, b)| a == b)
            })
            .map(|p| p.len())
            .filter(|&length| {
                spoken[at..at + length]
                    .windows(2)
                    .all(|w| joined(&w[0], &w[1]))
            })
            .max();
        let (length, tier) = match phrase {
            Some(length) => (length, FillerTier::Phrase),
            None if language.is_sound(&words[at]) => (1, FillerTier::Sound),
            None => {
                at += 1;
                continue;
            }
        };
        let filler = &spoken[at..at + length];
        let text: Vec<&str> = filler.iter().map(|w| w.text).collect();
        found.push(FillerMatch {
            words: filler.iter().map(|w| w.word).collect(),
            text: text.join(" "),
            start: filler[0].time.start,
            end: filler[length - 1].time.end,
            tier,
        });
        at += length;
    }
    found
}

/// Whether `next` can go on a phrase after `word`: they are neighbours in one sentence.
fn joined(word: &SpokenWord<'_>, next: &SpokenWord<'_>) -> bool {
    word.number + 1 == next.number && !word.text.ends_with(['.', '?', '!'])
}

#[cfg(test)]
mod tests;
