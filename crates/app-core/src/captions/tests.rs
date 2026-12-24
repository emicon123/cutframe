use proptest::prelude::*;

use super::*;
use crate::time::FLICKS_PER_SECOND;

const MS: i64 = FLICKS_PER_SECOND / 1000;

fn ms(v: i64) -> Time {
    Time(v * MS)
}

fn word(start: i64, end: i64, bytes: Range<u32>) -> CaptionWord {
    CaptionWord {
        start: ms(start),
        end: ms(end),
        byte_start: bytes.start,
        byte_end: bytes.end,
    }
}

fn spoken<'a>(content: &'a str, words: &[CaptionWord]) -> Vec<&'a str> {
    words.iter().map(|w| &content[w.bytes()]).collect()
}

fn timed(text: &str, start: i64, end: i64) -> TimedWord {
    TimedWord {
        text: text.into(),
        start: ms(start),
        end: ms(end),
    }
}

#[test]
fn tokens_are_runs_of_non_whitespace() {
    let text = "  Zażółć gęślą\njaźń! ";
    let ranges = tokens(text);
    let found: Vec<&str> = ranges
        .iter()
        .map(|r| &text[r.start as usize..r.end as usize])
        .collect();
    assert_eq!(found, ["Zażółć", "gęślą", "jaźń!"]);
    assert!(tokens(" \n\t").is_empty());
}

#[test]
fn word_rules() {
    let text = "Zażółć gęślą";
    let ok = [word(0, 100, 0..10), word(100, 200, 11..19)];
    assert!(words_valid(text, &ok, ms(200)));
    assert!(words_valid(text, &[], ms(1)));
    let bad: [&[CaptionWord]; 7] = [
        &[word(100, 50, 0..10)],
        &[word(0, 300, 0..10)],
        &[word(0, 50, 0..3)],
        &[word(0, 50, 5..5)],
        &[word(0, 50, 0..40)],
        &[word(100, 200, 11..19), word(0, 100, 0..10)],
        &[word(0, 150, 0..10), word(100, 200, 11..19)],
    ];
    for words in bad {
        assert!(!words_valid(text, words, ms(200)), "{words:?}");
    }
    let many = vec![word(0, 0, 0..1); MAX_CAPTION_WORDS + 1];
    assert!(!words_valid("a", &many, ms(1)));
}

#[test]
fn the_active_word_is_the_last_started_one_before_its_end() {
    let words = [
        word(100, 200, 0..1),
        word(300, 400, 2..3),
        word(400, 400, 4..5),
    ];
    let at = |t| active_word(&words, ms(t)).map(|w| w.byte_start);
    assert_eq!(at(0), None);
    assert_eq!(at(100), Some(0));
    assert_eq!(at(199), Some(0));
    assert_eq!(at(250), None, "between words");
    assert_eq!(at(399), Some(2));
    assert_eq!(at(400), None, "zero-length words are never active");
    assert_eq!(active_word(&[], ms(0)), None);
}

#[test]
fn retiming_keeps_times_when_the_token_count_is_unchanged() {
    let old = "Zazolc gesla jazn";
    let words = [
        word(0, 100, 0..6),
        word(100, 250, 7..12),
        word(300, 400, 13..17),
    ];
    let new = "Zażółć gęślą jaźń";
    let out = retime_words(old, &words, new, ms(500));
    assert_eq!(spoken(new, &out), ["Zażółć", "gęślą", "jaźń"]);
    let times: Vec<_> = out.iter().map(|w| (w.start, w.end)).collect();
    assert_eq!(
        times,
        [(ms(0), ms(100)), (ms(100), ms(250)), (ms(300), ms(400))]
    );
    assert_eq!(retime_words(old, &words, old, ms(500)), words);
}

#[test]
fn retiming_spreads_by_chars_when_the_token_count_changes() {
    let old = "ab cd";
    let words = [word(100, 200, 0..2), word(200, 500, 3..5)];
    let new = "a bcd ef";
    let out = retime_words(old, &words, new, ms(600));
    assert_eq!(spoken(new, &out), ["a", "bcd", "ef"]);
    // 6 chars over 100..500 ms: 1/6, 3/6, 2/6.
    let span = ms(400).flicks();
    assert_eq!(out[0].start, ms(100));
    assert_eq!(out[0].end, ms(100) + Time(span / 6));
    assert_eq!(out[1].end, ms(100) + Time(span * 4 / 6));
    assert_eq!(out[2].end, ms(500));
    for pair in out.windows(2) {
        assert_eq!(pair[0].end, pair[1].start, "contiguous");
    }
    assert!(words_valid(new, &out, ms(600)));
}

#[test]
fn retiming_without_words_or_text_gives_no_words() {
    assert!(retime_words("a b", &[], "a b c", ms(100)).is_empty());
    let words = [word(0, 50, 0..1)];
    assert!(retime_words("a", &words, "  ", ms(100)).is_empty());
}

#[test]
fn spread_words_cover_the_duration() {
    let out = spread_words("Hello wide world", ms(1000));
    assert_eq!(out.len(), 3);
    assert_eq!(out[0].start, Time::ZERO);
    assert_eq!(out[2].end, ms(1000));
    assert!(words_valid("Hello wide world", &out, ms(1000)));
    assert!(spread_words("   ", ms(1000)).is_empty());
}

#[test]
fn shifting_clamps_into_the_clip() {
    let mut words = [word(0, 100, 0..1), word(100, 300, 2..3)];
    shift_words(&mut words, ms(150), ms(100));
    assert_eq!((words[0].start, words[0].end), (ms(0), ms(0)));
    assert_eq!((words[1].start, words[1].end), (ms(0), ms(100)));
}

#[test]
fn splitting_divides_text_at_the_first_word_after_the_cut() {
    let text = "Zażółć gęślą jaźń";
    let words = [
        word(0, 100, 0..10),
        word(100, 200, 11..19),
        word(200, 300, 20..26),
    ];
    let CaptionSplit::Divided { left, right } = split_words_at(text, &words, ms(150)) else {
        panic!("divided");
    };
    assert_eq!(left.0, "Zażółć gęślą");
    assert_eq!(spoken(&left.0, &left.1), ["Zażółć", "gęślą"]);
    assert_eq!(left.1[1].end, ms(150), "clamped to the cut");
    assert_eq!(right.0, "jaźń");
    assert_eq!(right.1, [word(50, 150, 0..6)]);
    assert_eq!(split_words_at(text, &words, ms(0)), CaptionSplit::AllRight);
    assert_eq!(split_words_at(text, &words, ms(250)), CaptionSplit::AllLeft);
    assert_eq!(split_words_at(text, &[], ms(10)), CaptionSplit::NoWords);
}

fn options(max_chars: usize) -> SegmentOptions {
    SegmentOptions {
        max_chars,
        ..SegmentOptions::default()
    }
}

fn texts(lines: &[NewCaption]) -> Vec<&str> {
    lines.iter().map(|l| l.text.as_str()).collect()
}

#[test]
fn segment_breaks_at_pauses() {
    let words = [
        timed("raz", 0, 300),
        timed("dwa", 400, 700),
        timed("trzy", 1300, 1600),
    ];
    assert_eq!(texts(&segment(&words, &options(32))), ["raz dwa", "trzy"]);
}

#[test]
fn segment_breaks_before_a_line_gets_too_long() {
    let words = [
        timed("aaaa", 0, 100),
        timed("bbbb", 100, 200),
        timed("cc", 200, 300),
    ];
    assert_eq!(texts(&segment(&words, &options(9))), ["aaaa bbbb", "cc"]);
    assert_eq!(texts(&segment(&words, &options(8))), ["aaaa", "bbbb cc"]);
}

#[test]
fn segment_breaks_lines_longer_than_the_max_duration() {
    let words = [
        timed("a", 0, 2000),
        timed("b", 2000, 4000),
        timed("c", 4000, 6000),
    ];
    assert_eq!(texts(&segment(&words, &options(32))), ["a b", "c"]);
}

#[test]
fn segment_breaks_after_sentences_and_late_clauses() {
    let words = [
        timed("Tak.", 0, 100),
        timed("Nie?", 100, 200),
        timed("Może", 200, 300),
    ];
    assert_eq!(
        texts(&segment(&words, &options(32))),
        ["Tak.", "Nie?", "Może"]
    );
    // A comma breaks only when the line already has 60 % of max_chars (6 of 10).
    let words = [timed("ab,", 0, 100), timed("cd", 100, 200)];
    assert_eq!(texts(&segment(&words, &options(10))), ["ab, cd"]);
    let words = [timed("abcdef,", 0, 100), timed("gh", 100, 200)];
    assert_eq!(texts(&segment(&words, &options(10))), ["abcdef,", "gh"]);
}

#[test]
fn segment_keeps_long_words_on_their_own_line() {
    let long = "Konstantynopolitańczykowianeczka";
    let words = [
        timed("a", 0, 100),
        timed(long, 100, 900),
        timed("b", 900, 1000),
    ];
    assert_eq!(texts(&segment(&words, &options(10))), ["a", long, "b"]);
}

#[test]
fn segment_holds_lines_until_the_next_start() {
    let words = [
        timed("a.", 0, 100),
        timed("b", 150, 300),
        timed("c.", 2000, 2100),
    ];
    let lines = segment(&words, &options(32));
    assert_eq!(lines[0].end, ms(150), "hold capped at the next start");
    assert_eq!(lines[1].end, ms(500), "200 ms hold");
    assert_eq!(lines[0].words, [word(0, 100, 0..2)]);
    assert_eq!(lines[2].words, [word(0, 100, 0..2)]);
}

#[test]
fn segment_sanitises_overlaps_and_drops_blank_words() {
    let words = [
        timed("a", 0, 200),
        timed(" ", 100, 150),
        timed("b", 150, 250),
    ];
    let lines = segment(&words, &options(32));
    assert_eq!(texts(&lines), ["a b"]);
    assert_eq!(lines[0].words[1].start, ms(200));
}

fn arb_words() -> impl Strategy<Value = Vec<TimedWord>> {
    prop::collection::vec(("[a-zżółć]{1,12}[.,?]?", 0i64..3000, 0i64..1500), 0..60).prop_map(
        |items| {
            let mut t = 0;
            items
                .into_iter()
                .map(|(text, gap, len)| {
                    // Some overlap on purpose: a start may fall before the previous end.
                    let start = (t + gap - 200).max(0);
                    t = start + len;
                    timed(&text, start, t)
                })
                .collect()
        },
    )
}

proptest! {
    #[test]
    fn segmented_lines_are_sorted_valid_and_keep_every_word(
        words in arb_words(),
        max_chars in 10usize..60,
    ) {
        let lines = segment(&words, &options(max_chars));
        let mut joined: Vec<String> = Vec::new();
        for line in &lines {
            joined.extend(spoken(&line.text, &line.words).into_iter().map(str::to_owned));
        }
        let expected: Vec<String> = words.iter().map(|w| w.text.clone()).collect();
        prop_assert_eq!(joined, expected);
        for pair in lines.windows(2) {
            prop_assert!(pair[0].end <= pair[1].start);
        }
        for line in &lines {
            prop_assert!(line.start < line.end);
            prop_assert!(words_valid(&line.text, &line.words, line.end - line.start));
        }
    }

    #[test]
    fn retimed_words_are_always_valid(
        old_tokens in prop::collection::vec("[a-ząę]{1,6}", 1..8),
        new_text in "[a-ząę \n]{0,40}",
        duration in 1i64..10_000,
    ) {
        let old = old_tokens.join(" ");
        let words = spread_words(&old, ms(duration));
        let out = retime_words(&old, &words, &new_text, ms(duration));
        prop_assert!(words_valid(&new_text, &out, ms(duration)));
    }
}

// ---- Removing words ---------------------------------------------------------------------------

/// `content` with one word per token, 100 ms each.
fn tokenised(content: &str) -> Vec<CaptionWord> {
    let word = |(i, r): (usize, Range<u32>)| word(i as i64 * 100, i as i64 * 100 + 100, r);
    tokens(content).into_iter().enumerate().map(word).collect()
}

/// `content` without the words at `gone`, and the words left.
fn without(content: &str, gone: &[usize]) -> (String, Vec<String>) {
    let words = tokenised(content);
    let remove: Vec<bool> = (0..words.len()).map(|i| gone.contains(&i)).collect();
    let (text, kept, _) = remove_words(content, &words, &[], &remove);
    assert!(words_valid(&text, &kept, ms(100_000)), "{text:?} {kept:?}");
    let spoken = spoken(&text, &kept).into_iter().map(str::to_owned);
    let spoken = spoken.collect();
    (text, spoken)
}

#[test]
fn removed_words_leave_one_space_and_no_loose_ends() {
    let text = "yyy Zażółć  gęślą\njaźń, no";
    for (gone, left) in [
        (&[][..], text),
        (&[0], "Zażółć  gęślą\njaźń, no"),
        (&[1], "yyy gęślą\njaźń, no"),
        (&[2], "yyy Zażółć  jaźń, no"),
        (&[4], "yyy Zażółć  gęślą\njaźń,"),
        (&[1, 2], "yyy jaźń, no"),
        (&[0, 4], "Zażółć  gęślą\njaźń,"),
        (&[0, 1, 2, 3, 4], ""),
    ] {
        let (content, words) = without(text, gone);
        assert_eq!(content, left, "without {gone:?}");
        let expected: Vec<&str> = left.split_whitespace().collect();
        assert_eq!(words, expected);
    }
}

#[test]
fn removed_syllables_and_text_without_timing_keep_what_is_around_them() {
    // Karaoke syllables: no whitespace between the words.
    let words = [word(0, 1, 0..2), word(1, 2, 2..4), word(2, 3, 5..8)];
    let (text, kept, _) = remove_words("kara oke", &words, &[], &[false, true, false]);
    assert_eq!(
        (text.as_str(), spoken(&text, &kept)),
        ("ka oke", vec!["ka", "oke"])
    );
    // "(b)" has no timing: it is not a word, so it stays.
    let words = [word(0, 1, 0..1), word(1, 2, 6..7)];
    let (text, kept, _) = remove_words("a (b) c", &words, &[], &[true, true]);
    assert_eq!((text.as_str(), kept.len()), ("(b)", 0));
}

#[test]
fn removed_words_take_their_spans_along() {
    use crate::text::{SpanStyle, spans_valid};
    let bold = SpanStyle {
        weight: Some(700),
        ..SpanStyle::default()
    };
    let span = |start, end| TextSpan {
        start,
        end,
        style: bold,
    };
    let content = "żaba je żuka";
    let words = tokenised(content);
    // Bold: "ba je żu".
    let spans = [span(3, 12)];
    let (text, _, left) = remove_words(content, &words, &spans, &[false, true, false]);
    assert_eq!(text, "żaba żuka");
    assert_eq!(left, [span(3, 9)]);
    assert_eq!(spans_valid(&text, &left), Ok(()));
    let (text, _, left) = remove_words(content, &words, &spans, &[false, true, true]);
    assert_eq!((text.as_str(), left), ("żaba", vec![span(3, 5)]));
}

proptest! {
    /// Whatever words go, the rest is the same words in the same order with valid ranges.
    #[test]
    fn the_words_left_are_the_ones_not_removed(
        tokens in prop::collection::vec(("[aąbż,.]{1,4}", "[ \n]{1,2}", any::<bool>()), 1..12),
    ) {
        let content: String = tokens.iter().map(|(t, s, _)| format!("{t}{s}")).collect();
        let gone: Vec<usize> = (0..tokens.len()).filter(|&i| tokens[i].2).collect();
        let (text, words) = without(&content, &gone);
        let expected: Vec<&str> = tokens.iter().filter(|t| !t.2).map(|t| t.0.as_str()).collect();
        prop_assert_eq!(&words, &expected);
        prop_assert_eq!(text.split_whitespace().collect::<Vec<_>>(), expected);
    }
}
