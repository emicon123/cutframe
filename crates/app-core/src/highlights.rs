//! Choosing the best parts of a long clip (F4.12, design `auto-highlights-edit.md` §4): fragments
//! between two pauses, scored by speech, liveliness and picture. Pure and deterministic; nothing
//! here changes the project.

use serde::{Deserialize, Serialize};

use crate::command::frame_after_cut;
use crate::model::{Clip, Project, TrackKind};
use crate::moments::Footage;
use crate::silence::{ENVELOPE_WINDOW, SilenceSettings, detect_silences, suggest_threshold};
use crate::time::{FLICKS_PER_SECOND, Time, TimeRange};
use crate::transcript::spoken_words;

/// A clip has sound when at least 1 % of its envelope is louder than this, dBFS.
const AUDIBLE_DB: f32 = -50.0;
/// Shorter pauses are part of the speech.
const MIN_PAUSE: Time = Time(FLICKS_PER_SECOND * 3 / 10);
/// Kept of a pause next to the speech.
const PADDING: Time = Time(FLICKS_PER_SECOND / 10);
/// Without a transcript a pause this long ends a sentence.
const SENTENCE_PAUSE: Time = Time(FLICKS_PER_SECOND * 6 / 10);
/// Further than this from every edge, each whole second is one.
const EDGE_REACH: Time = Time::from_seconds(2);
/// The shortest fragment, in tenths of the asked length.
const MIN_LENGTH: i64 = 6;
/// A fragment with more pause than this, or one pause of [`LONG_PAUSE`], is not good.
const MAX_PAUSES: f32 = 0.4;
const LONG_PAUSE: Time = Time::from_seconds(4);
/// A fragment with more bad pictures than this is not good.
const MAX_BAD_PICTURES: f32 = 0.2;
/// Words per second of lively speech.
const FAST_SPEECH: f32 = 2.5;
/// The terms of the score: speech, lively, picture, face, motion.
const WEIGHTS: [f32; 5] = [0.35, 0.20, 0.25, 0.10, 0.10];
/// The first of [`WEIGHTS`] that needs no sound.
const FIRST_SILENT_TERM: usize = 2;
const SENTENCE_BONUS: f32 = 0.05;
const PAUSE_BONUS: f32 = 0.03;
/// A term is a reason when it is this much above the mean, weighted.
const MIN_LEAD: f32 = 0.005;
/// Words of [`Highlight::text`].
const TEXT_WORDS: usize = 12;

/// What the user asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct HighlightSettings {
    /// 10..=180 s.
    pub max_length: Time,
    /// 1..=10.
    pub count: u32,
}

impl HighlightSettings {
    pub fn is_valid(&self) -> bool {
        (Time::from_seconds(10)..=Time::from_seconds(180)).contains(&self.max_length)
            && (1..=10).contains(&self.count)
    }
}

/// What a fragment has more of than the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum HighlightReason {
    /// Dense speech.
    Speech,
    /// Loud, lively sound.
    Lively,
    /// Sharp, well lit pictures.
    Picture,
    Face,
    Motion,
}

const REASONS: [HighlightReason; 5] = [
    HighlightReason::Speech,
    HighlightReason::Lively,
    HighlightReason::Picture,
    HighlightReason::Face,
    HighlightReason::Motion,
];

/// One suggested fragment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Highlight {
    /// From the start of the clip, in whole frames.
    pub range: TimeRange,
    /// The media time of its best picture.
    pub picture: Time,
    /// At most two, the strongest first.
    pub reasons: Vec<HighlightReason>,
    /// Its first words, from the user's captions.
    pub text: Option<String>,
}

/// The suggestions for a clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct HighlightList {
    /// Best first; fewer than asked for when there are no more good ones.
    pub highlights: Vec<Highlight>,
    pub has_sound: bool,
    /// Captions over the clip were used.
    pub has_transcript: bool,
}

/// Where a fragment can start or end.
#[derive(Debug, Clone, Copy)]
struct Edge {
    at: Time,
    /// A scene cut in the pause, the better place if the length allows it.
    cut: Option<Time>,
    bonus: f32,
}

/// A spoken word, from the start of the clip.
struct Word<'a> {
    text: &'a str,
    start: Time,
    end: Time,
}

impl Word<'_> {
    fn middle(&self) -> Time {
        Time(i64::midpoint(self.start.flicks(), self.end.flicks()))
    }

    fn ends_sentence(&self) -> bool {
        self.text
            .trim_end_matches(['"', '\'', '”', '’', '»', ')', ' '])
            .ends_with(['.', '?', '!', '…'])
    }
}

/// A sample at its place in the clip.
struct Shown {
    at: Time,
    media: Time,
    rating: Option<f32>,
}

/// Sums of values up to each index, to add up any stretch at once.
struct Sums(Vec<f64>);

impl Sums {
    fn new(values: impl IntoIterator<Item = f32>) -> Self {
        let mut sums = vec![0.0];
        let mut sum = 0.0;
        for value in values {
            sum += f64::from(value);
            sums.push(sum);
        }
        Self(sums)
    }

    fn of(&self, from: usize, to: usize) -> f32 {
        (self.0[to] - self.0[from]) as f32
    }
}

/// A fragment that breaks no rule.
struct Candidate {
    start: Time,
    end: Time,
    /// `0..=1` each once `lively` and `motion` are put in relation to the others.
    terms: [f32; 5],
    bonus: f32,
    score: f32,
}

/// The best fragments of `clip` (a video clip of the open timeline). `footage` is what its video
/// shows in the clip's source range, `envelope` its loudness from its start on
/// ([`ENVELOPE_WINDOW`]; empty without sound).
pub fn find_highlights(
    project: &Project,
    clip: &Clip,
    footage: &Footage,
    envelope: &[f32],
    settings: &HighlightSettings,
) -> HighlightList {
    let words = transcript(project, clip);
    let mut local = clip.clone();
    local.start = Time::ZERO;
    let clip = &local;

    let audible = envelope.iter().filter(|l| **l > AUDIBLE_DB).count();
    let has_sound = audible > 0 && audible * 100 >= envelope.len();
    let envelope = if has_sound { envelope } else { &[] };
    let whole = [TimeRange::new(Time::ZERO, clip.duration)];
    let threshold = suggest_threshold(envelope, &whole);
    let pauses = if has_sound {
        let every_pause = SilenceSettings {
            threshold_db: threshold,
            min_silence: MIN_PAUSE,
            padding: Time::ZERO,
        };
        let rate = project.settings.frame_rate;
        detect_silences(envelope, &whole, &every_pause, rate)
    } else {
        Vec::new()
    };
    let mut cuts: Vec<Time> = footage
        .cuts
        .iter()
        .filter_map(|&cut| frame_after_cut(project, clip, cut))
        .collect();
    cuts.sort_unstable();

    let (starts, ends) = edges(project, clip, &pauses, &cuts, has_sound, &words);
    let look = Look::new(clip, footage, envelope, threshold, &pauses, &words);
    let max = settings.max_length;
    let min = Time(max.flicks() / 10 * MIN_LENGTH);
    let allowed = |start: Time, end: Time| (min..=max).contains(&(end - start));
    let mut candidates = Vec::new();
    for start in &starts {
        let from = ends.partition_point(|e| e.at - start.at < min);
        for end in ends[from..].iter().take_while(|e| e.at - start.at <= max) {
            let (mut a, mut b) = (start.at, end.at);
            if let Some(cut) = end.cut.filter(|&cut| allowed(a, cut)) {
                b = cut;
            }
            if let Some(cut) = start.cut.filter(|&cut| allowed(cut, b)) {
                a = cut;
            }
            if let Some(terms) = look.terms(a, b) {
                candidates.push(Candidate {
                    start: a,
                    end: b,
                    terms,
                    bonus: start.bonus + end.bonus,
                    score: 0.0,
                });
            }
        }
    }

    let means = score(&mut candidates, has_sound);
    let chosen = choose(candidates, max, settings.count as usize);
    HighlightList {
        highlights: chosen
            .iter()
            .map(|c| Highlight {
                range: TimeRange::new(c.start, c.end),
                picture: look.best_picture(c.start, c.end),
                reasons: reasons(c, &means),
                text: look.text(c.start, c.end),
            })
            .collect(),
        has_sound,
        has_transcript: !words.is_empty(),
    }
}

/// The words spoken over `clip`, from the caption track with the most of them; none when they span less than
/// half of the clip.
fn transcript<'a>(project: &'a Project, clip: &Clip) -> Vec<Word<'a>> {
    let words = project
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Caption)
        .map(|track| {
            spoken_words(track)
                .into_iter()
                .map(|w| Word {
                    text: w.text.trim(),
                    start: w.time.start - clip.start,
                    end: w.time.end - clip.start,
                })
                .filter(|w| Time::ZERO <= w.middle() && w.middle() < clip.duration)
                .collect::<Vec<_>>()
        })
        // The first one of equals.
        .rev()
        .max_by_key(Vec::len)
        .unwrap_or_default();
    match words.as_slice() {
        [first, .., last] if 2 * (last.end - first.start).flicks() >= clip.duration.flicks() => {
            words
        }
        _ => Vec::new(),
    }
}

/// Where fragments can start and end, both in time order.
fn edges(
    project: &Project,
    clip: &Clip,
    pauses: &[TimeRange],
    cuts: &[Time],
    has_sound: bool,
    words: &[Word<'_>],
) -> (Vec<Edge>, Vec<Edge>) {
    let frame = project.settings.frame_rate.frame_duration().flicks();
    let down = |t: Time| Time(t.flicks().div_euclid(frame) * frame);
    let up = |t: Time| Time(-(-t.flicks()).div_euclid(frame) * frame);
    let end = down(clip.duration);
    // Whether a sentence ends right before `at`; `None` without a transcript.
    let sentence = |at: Time| {
        let before = words.partition_point(|w| w.middle() < at);
        (!words.is_empty()).then(|| before == 0 || words[before - 1].ends_sentence())
    };
    let bonus = |at: Time, long: bool| {
        if sentence(at).unwrap_or(long) {
            SENTENCE_BONUS
        } else {
            PAUSE_BONUS
        }
    };

    let (mut starts, mut ends) = (Vec::new(), Vec::new());
    if pauses.first().is_none_or(|p| p.start > Time::ZERO) {
        starts.push(Edge {
            at: Time::ZERO,
            cut: None,
            bonus: 0.0,
        });
    }
    for pause in pauses {
        let long = pause.end - pause.start >= SENTENCE_PAUSE;
        let from = cuts.partition_point(|&c| c < pause.start);
        let to = cuts.partition_point(|&c| c <= pause.end);
        if pause.end < end {
            let at = down(pause.end - PADDING).max(pause.start);
            starts.push(Edge {
                at,
                cut: cuts[from..to].last().copied(),
                bonus: bonus(at, long),
            });
        }
        if pause.start > Time::ZERO {
            let at = up(pause.start + PADDING).min(pause.end);
            ends.push(Edge {
                at,
                cut: cuts[from..to].first().copied(),
                bonus: bonus(at, long),
            });
        }
    }
    if pauses.last().is_none_or(|p| p.end < end) {
        ends.push(Edge {
            at: end,
            cut: None,
            bonus: 0.0,
        });
    }
    if !has_sound {
        for &at in cuts {
            let edge = Edge {
                at,
                cut: None,
                bonus: bonus(at, false),
            };
            starts.push(edge);
            ends.push(edge);
        }
    }

    // Noise and music without pauses.
    let mut known: Vec<Time> = starts.iter().chain(&ends).map(|e| e.at).collect();
    known.extend([Time::ZERO, end]);
    known.sort_unstable();
    for second in 1..clip.duration.flicks() / FLICKS_PER_SECOND {
        let at = down(Time::from_seconds(second));
        let next = known.partition_point(|&k| k < at);
        let near =
            |k: Option<&Time>| k.is_some_and(|&k| (k - at).flicks().abs() <= EDGE_REACH.flicks());
        let paused = {
            let i = pauses.partition_point(|p| p.end <= at);
            pauses.get(i).is_some_and(|p| p.start <= at)
        };
        if paused || near(known.get(next)) || near(next.checked_sub(1).map(|i| &known[i])) {
            continue;
        }
        let edge = Edge {
            at,
            cut: None,
            bonus: if sentence(at) == Some(true) {
                SENTENCE_BONUS
            } else {
                0.0
            },
        };
        starts.push(edge);
        ends.push(edge);
    }
    starts.sort_by_key(|e| e.at);
    ends.sort_by_key(|e| e.at);
    (starts, ends)
}

/// What is known about the clip, ready to be added up over any fragment.
struct Look<'a> {
    samples: Vec<Shown>,
    ratings: Sums,
    rated: Sums,
    faces: Sums,
    changes: Sums,
    /// Samples whose change is not a jump to another scene.
    steady: Sums,
    windows: usize,
    /// Levels above the threshold, and how many there are.
    levels: Sums,
    loud: Sums,
    pauses: &'a [TimeRange],
    words: &'a [Word<'a>],
}

impl<'a> Look<'a> {
    /// `clip` starts at 0.
    fn new(
        clip: &Clip,
        footage: &Footage,
        envelope: &[f32],
        threshold: f32,
        pauses: &'a [TimeRange],
        words: &'a [Word<'a>],
    ) -> Self {
        // A jump to another scene is no movement.
        let jumps: Vec<Time> = footage
            .samples
            .windows(2)
            .filter(|pair| {
                let next = footage.cuts.partition_point(|c| *c <= pair[0].time);
                footage.cuts.get(next).is_some_and(|c| *c <= pair[1].time)
            })
            .map(|pair| pair[1].time)
            .collect();
        let jump = |s: &crate::moments::Sample| jumps.binary_search(&s.time).is_ok();
        let mut samples: Vec<_> = footage
            .samples
            .iter()
            .map(|s| (clip.offset_of_content(s.time), s))
            .collect();
        samples.sort_by_key(|(at, _)| *at);
        let sums = |value: &dyn Fn(&crate::moments::Sample) -> f32| {
            Sums::new(samples.iter().map(|(_, s)| value(s)))
        };
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let above = |level: f32| level > threshold;
        Self {
            ratings: sums(&|s| s.rating.unwrap_or(0.0)),
            rated: sums(&|s| flag(s.rating.is_some())),
            faces: sums(&|s| flag(s.face)),
            changes: sums(&|s| if jump(s) { 0.0 } else { s.change }),
            steady: sums(&|s| flag(!jump(s))),
            windows: envelope.len(),
            levels: Sums::new(envelope.iter().map(|&l| if above(l) { l } else { 0.0 })),
            loud: Sums::new(envelope.iter().map(|&l| flag(above(l)))),
            samples: samples
                .iter()
                .map(|(at, s)| Shown {
                    at: *at,
                    media: s.time,
                    rating: s.rating,
                })
                .collect(),
            pauses,
            words,
        }
    }

    /// The indices of the samples inside `start..end`.
    fn samples(&self, start: Time, end: Time) -> (usize, usize) {
        (
            self.samples.partition_point(|s| s.at < start),
            self.samples.partition_point(|s| s.at < end),
        )
    }

    fn words(&self, start: Time, end: Time) -> &[Word<'a>] {
        let from = self.words.partition_point(|w| w.middle() < start);
        let to = self.words.partition_point(|w| w.middle() < end);
        &self.words[from..to]
    }

    /// The terms of a fragment, `lively` and `motion` as measured; `None` for one that is silent, blurred
    /// or unknown.
    fn terms(&self, start: Time, end: Time) -> Option<[f32; 5]> {
        let length = (end - start).flicks() as f32;
        let (mut speech, mut lively) = (0.0, 0.0);
        if self.windows > 0 {
            let first = self.pauses.partition_point(|p| p.end <= start);
            let mut paused = Time::ZERO;
            for pause in self.pauses[first..].iter().take_while(|p| p.start < end) {
                let part = pause.end.min(end) - pause.start.max(start);
                if part >= LONG_PAUSE {
                    return None;
                }
                paused = paused + part;
            }
            let share = paused.flicks() as f32 / length;
            if share > MAX_PAUSES {
                return None;
            }
            speech = ((1.0 - share - 0.6) / 0.4).clamp(0.0, 1.0);
            if !self.words.is_empty() {
                let words = self.words(start, end).len() as f32;
                let pace = words * FLICKS_PER_SECOND as f32 / length;
                speech = f32::midpoint(speech, (pace / FAST_SPEECH).min(1.0));
            }
            let window = |t: Time| {
                let index = t.flicks() / ENVELOPE_WINDOW.flicks();
                usize::try_from(index).unwrap_or(0).min(self.windows)
            };
            let (from, to) = (window(start), window(end));
            let loud = self.loud.of(from, to);
            if loud < 1.0 {
                return None;
            }
            lively = self.levels.of(from, to) / loud;
        }

        let (from, to) = self.samples(start, end);
        let count = (to - from) as f32;
        if from == to || self.samples[from].rating.is_none() {
            return None;
        }
        let rated = self.rated.of(from, to);
        if count - rated > MAX_BAD_PICTURES * count {
            return None;
        }
        Some([
            speech,
            lively,
            self.ratings.of(from, to) / rated,
            self.faces.of(from, to) / count,
            self.changes.of(from, to) / self.steady.of(from, to).max(1.0),
        ])
    }

    /// The media time of the best sample of a fragment that has one.
    fn best_picture(&self, start: Time, end: Time) -> Time {
        let (from, to) = self.samples(start, end);
        self.samples[from..to]
            .iter()
            .rev()
            .max_by(|a, b| a.rating.unwrap_or(0.0).total_cmp(&b.rating.unwrap_or(0.0)))
            .map_or(Time::ZERO, |s| s.media)
    }

    fn text(&self, start: Time, end: Time) -> Option<String> {
        let words: Vec<&str> = self
            .words(start, end)
            .iter()
            .take(TEXT_WORDS)
            .map(|w| w.text)
            .collect();
        (!words.is_empty()).then(|| words.join(" "))
    }
}

/// Scores the candidates and returns the mean of each weighted term.
fn score(candidates: &mut [Candidate], has_sound: bool) -> [f32; 5] {
    // Level (dB) and motion have no scale of their own: from the lowest to the highest there is.
    for (term, least) in [(1, 1.0), (4, 0.01)] {
        let values = candidates.iter().map(|c| c.terms[term]);
        let low = values.clone().fold(f32::INFINITY, f32::min);
        let spread = values.fold(f32::NEG_INFINITY, f32::max) - low;
        for candidate in candidates.iter_mut() {
            let value = &mut candidate.terms[term];
            *value = if spread < least {
                0.5
            } else {
                (*value - low) / spread
            };
        }
    }
    let first = if has_sound { 0 } else { FIRST_SILENT_TERM };
    let total: f32 = WEIGHTS[first..].iter().sum();
    let mut means = [0.0; 5];
    let count = candidates.len().max(1) as f32;
    for candidate in candidates.iter_mut() {
        for (i, term) in candidate.terms.iter_mut().enumerate() {
            *term *= if i < first { 0.0 } else { WEIGHTS[i] / total };
            means[i] += *term / count;
        }
        candidate.score = candidate.terms.iter().sum::<f32>() + candidate.bonus;
    }
    means
}

/// The best `count` candidates that do not overlap, best first; those at least `apart` from each
/// other go before the rest.
fn choose(mut candidates: Vec<Candidate>, apart: Time, count: usize) -> Vec<Candidate> {
    candidates.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(a.start.cmp(&b.start))
            .then(a.end.cmp(&b.end))
    });
    let mut chosen: Vec<usize> = Vec::new();
    for gap in [apart, Time::ZERO] {
        for (i, c) in candidates.iter().enumerate() {
            if chosen.len() >= count {
                break;
            }
            let clear = |&o: &usize| {
                let other = &candidates[o];
                c.start >= other.end + gap || c.end + gap <= other.start
            };
            if chosen.iter().all(clear) {
                chosen.push(i);
            }
        }
    }
    chosen.sort_unstable();
    let mut index = 0;
    candidates.retain(|_| {
        index += 1;
        chosen.binary_search(&(index - 1)).is_ok()
    });
    candidates
}

fn reasons(candidate: &Candidate, means: &[f32; 5]) -> Vec<HighlightReason> {
    let mut leads: Vec<(f32, HighlightReason)> = candidate
        .terms
        .iter()
        .zip(means)
        .zip(REASONS)
        .map(|((term, mean), reason)| (term - mean, reason))
        .filter(|(lead, _)| *lead > MIN_LEAD)
        .collect();
    leads.sort_by(|a, b| b.0.total_cmp(&a.0));
    leads.into_iter().take(2).map(|(_, r)| r).collect()
}

#[cfg(test)]
mod tests;
