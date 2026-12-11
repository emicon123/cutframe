use proptest::prelude::*;

use super::*;
use crate::captions::{SegmentOptions, TimedWord, segment};
use crate::command::test_support::*;
use crate::command::{Edge, SetText, SetTextStyle, SplitClips, TextStyleValue, TrimClip};
use crate::text::TextHighlight;
use crate::{Document, EditPhase};

/// One frame at the 30 fps of the test projects.
fn frame() -> Time {
    Time(S / 30)
}

fn frames(n: i64) -> Time {
    Time(n * S / 30)
}

fn word(start: Time, end: Time, bytes: std::ops::Range<u32>) -> CaptionWord {
    CaptionWord {
        start,
        end,
        byte_start: bytes.start,
        byte_end: bytes.end,
    }
}

fn caption(start: Time, end: Time, text: &str, words: Vec<CaptionWord>) -> NewCaption {
    NewCaption {
        start,
        end,
        text: text.into(),
        words,
    }
}

fn source(project: &Project, id: ClipId) -> (&str, &TextStyle, &[CaptionWord]) {
    match &clip(project, id).source {
        ClipSource::Text {
            content,
            style,
            words,
            ..
        } => (content, style, words),
        _ => panic!("not a text clip"),
    }
}

fn spoken(project: &Project, id: ClipId) -> Vec<String> {
    let (content, _, words) = source(project, id);
    words
        .iter()
        .map(|w| content[w.bytes()].to_owned())
        .collect()
}

/// `empty()` with a caption track on top: "Zażółć gęślą jaźń" (0..3 s, timed words, 1 s each),
/// "Bez czasów" (3..5 s, no words), "Trzeci" (6..7 s, no words).
fn with_captions() -> (Project, TrackId, [ClipId; 3]) {
    let mut add = AddCaptions::new(
        vec![
            caption(
                t(0.0),
                t(3.0),
                "Zażółć gęślą jaźń",
                vec![
                    word(t(0.0), t(1.0), 0..10),
                    word(t(1.0), t(2.0), 11..19),
                    word(t(2.0), t(3.0), 20..26),
                ],
            ),
            caption(t(3.0), t(5.0), "Bez czasów", vec![]),
            caption(t(6.0), t(7.0), "Trzeci", vec![]),
        ],
        TextStyle::default(),
        0.35,
        CaptionOrigin::Transcription,
    );
    let mut project = empty();
    add.apply(&mut project).unwrap();
    let ids: Vec<ClipId> = project.tracks[0].clips.iter().map(|c| c.id).collect();
    (project, add.track_id(), [ids[0], ids[1], ids[2]])
}

// ---- AddCaptions -------------------------------------------------------------------------------

#[test]
fn add_captions_creates_a_caption_track_on_top_and_reverts() {
    let p = empty();
    let mut add = AddCaptions::new(
        vec![caption(t(0.0), t(1.0), "Cześć", vec![])],
        TextStyle::default(),
        0.3,
        CaptionOrigin::Transcription,
    );
    let after = assert_reversible(&mut add, &p);
    let track = &after.tracks[0];
    assert_eq!(track.id, add.track_id());
    assert_eq!(track.kind, TrackKind::Caption);
    assert_eq!(track.name, "Captions 1");
    let clip = &track.clips[0];
    assert_eq!(clip.name, "Cześć");
    assert_eq!(clip.visual.as_ref().unwrap().position.value.y, 0.3);
    assert_eq!(add.label(), HistoryLabel::AddCaptions);
    let import = AddCaptions::new(vec![], TextStyle::default(), 0.0, CaptionOrigin::Import);
    assert_eq!(import.label(), HistoryLabel::ImportSubtitles);
}

#[test]
fn add_captions_rounds_to_frames_repairs_overlaps_and_drops_empty_lines() {
    let third = Time(S / 90);
    let p = empty();
    let mut add = AddCaptions::new(
        vec![
            // Starts a third of a frame late: rounds down to 0, words move with it.
            caption(
                third,
                frames(10) + third,
                "jeden dwa",
                vec![
                    word(Time::ZERO, frames(5), 0..5),
                    word(frames(5), frames(10), 6..9),
                ],
            ),
            caption(frames(9), frames(20), "nakłada się", vec![]),
            caption(frames(21), frames(30), "   ", vec![]),
            // Shorter than a frame after the overlap repair: dropped.
            caption(frames(15), frames(20) + third, "krótki", vec![]),
            // Zero length: gets one frame.
            caption(frames(40), frames(40), "zero", vec![]),
        ],
        TextStyle::default(),
        0.0,
        CaptionOrigin::Import,
    );
    let after = assert_reversible(&mut add, &p);
    let clips = &after.tracks[0].clips;
    let spans: Vec<_> = clips.iter().map(|c| (c.start, c.end())).collect();
    assert_eq!(
        spans,
        [
            (Time::ZERO, frames(10)),
            (frames(10), frames(20)),
            (frames(40), frames(41)),
        ]
    );
    let ClipSource::Text { words, .. } = &clips[0].source else {
        panic!()
    };
    assert_eq!(words[0].start, third, "timeline times are kept");
    assert_eq!(words[1].start, frames(5) + third, "shifted by the rounding");
    assert_eq!(words[1].end, frames(10), "clamped into the clip");
}

#[test]
fn add_captions_rejects_bad_input() {
    let p = empty();
    let ok = || vec![caption(t(0.0), t(1.0), "a", vec![])];
    let bad_style = TextStyle {
        size: 5.0,
        ..TextStyle::default()
    };
    let cases = [
        AddCaptions::new(vec![], TextStyle::default(), 0.0, CaptionOrigin::Import),
        AddCaptions::new(
            vec![caption(t(0.0), t(1.0), " ", vec![])],
            TextStyle::default(),
            0.0,
            CaptionOrigin::Import,
        ),
        AddCaptions::new(ok(), bad_style, 0.0, CaptionOrigin::Import),
        AddCaptions::new(ok(), TextStyle::default(), 0.6, CaptionOrigin::Import),
        AddCaptions::new(ok(), TextStyle::default(), f32::NAN, CaptionOrigin::Import),
        AddCaptions::new(
            vec![caption(
                t(0.0),
                t(1.0),
                &"x".repeat(MAX_TEXT_LEN + 1),
                vec![],
            )],
            TextStyle::default(),
            0.0,
            CaptionOrigin::Import,
        ),
    ];
    for add in cases {
        assert_eq!(try_apply(&p, add), Err(CommandError::InvalidValue));
    }
}

#[test]
fn add_captions_drops_invalid_words_and_is_one_undo_step() {
    let p = empty();
    let mut doc = Document::new(p.clone());
    let add = AddCaptions::new(
        vec![caption(
            t(0.0),
            t(1.0),
            "abc",
            vec![word(t(0.0), t(0.5), 0..40)],
        )],
        TextStyle::default(),
        0.0,
        CaptionOrigin::Transcription,
    );
    let track = add.track_id();
    doc.execute(Box::new(add)).unwrap();
    let id = doc.project().tracks[0].clips[0].id;
    assert!(source(doc.project(), id).2.is_empty());
    assert_eq!(doc.undo_label(), Some(HistoryLabel::AddCaptions));
    assert!(doc.undo());
    assert_eq!(doc.project(), &p);
    assert!(doc.redo());
    assert_eq!(
        doc.project().tracks[0].id,
        track,
        "redo recreates the same ids"
    );
    assert_eq!(doc.project().tracks[0].clips[0].id, id);
}

#[test]
fn many_captions_serialise_small() {
    let words: Vec<TimedWord> = (0..750)
        .map(|i| TimedWord {
            text: format!("słowo{i}"),
            start: t(f64::from(i) * 0.4),
            end: t(f64::from(i) * 0.4 + 0.3),
        })
        .collect();
    let lines = segment(&words, &SegmentOptions::default());
    let mut p = empty();
    let mut add = AddCaptions::new(
        lines,
        TextStyle::default(),
        0.3,
        CaptionOrigin::Transcription,
    );
    add.apply(&mut p).unwrap();
    let json = serde_json::to_string(&p).unwrap();
    assert!(json.len() < 1_000_000, "{} bytes", json.len());
}

// ---- Validation --------------------------------------------------------------------------------

#[test]
fn caption_tracks_hold_text_clips_only() {
    let (mut p, _, _) = with_captions();
    assert_eq!(p.validate(), Ok(()));
    let card = color(10.0, 1.0);
    let id = card.id;
    p.push_clip(0, card);
    assert_eq!(
        p.validate(),
        Err(crate::ValidationError::ClipTrackMismatch {
            clip: id,
            kind: TrackKind::Caption
        })
    );
}

#[test]
fn caption_tracks_belong_to_the_overlay_section() {
    let (mut p, _, _) = with_captions();
    let track = p.tracks.remove(0);
    let id = track.id;
    p.tracks.push(track);
    assert_eq!(p.validate(), Err(crate::ValidationError::TrackSection(id)));
}

#[test]
fn bad_words_fail_validation() {
    let (mut p, _, [a, _, _]) = with_captions();
    if let ClipSource::Text { words, .. } = &mut p.tracks[0].clips[0].source {
        words[0].byte_end = 3;
    }
    assert_eq!(
        p.validate(),
        Err(crate::ValidationError::CaptionWords { clip: a })
    );
}

// ---- SplitCaption ------------------------------------------------------------------------------

#[test]
fn split_caption_with_words_cuts_at_the_next_word() {
    let (p, _, [a, _, _]) = with_captions();
    // Caret before "gęślą" (byte 11), on the space (10) and inside "gęślą" (12).
    for at in [10, 11] {
        let mut split = SplitCaption::new(a, at);
        let after = assert_reversible(&mut split, &p);
        let right = split.right_id();
        assert_eq!(source(&after, a).0, "Zażółć");
        assert_eq!(source(&after, right).0, "gęślą jaźń");
        assert_eq!(clip(&after, a).end(), t(1.0));
        assert_eq!(clip(&after, right).start, t(1.0));
        assert_eq!(spoken(&after, a), ["Zażółć"]);
        assert_eq!(spoken(&after, right), ["gęślą", "jaźń"]);
        assert_eq!(source(&after, right).2[0].start, Time::ZERO);
    }
    let mut split = SplitCaption::new(a, 12);
    let after = assert_reversible(&mut split, &p);
    let right = split.right_id();
    assert_eq!(source(&after, a).0, "Zażółć g");
    assert_eq!(spoken(&after, a), ["Zażółć", "g"]);
    assert_eq!(source(&after, right).0, "ęślą jaźń");
    assert_eq!(
        clip(&after, right).start,
        t(2.0),
        "the next word after the caret"
    );
}

#[test]
fn split_caption_without_words_cuts_by_chars() {
    let (p, _, [_, b, _]) = with_captions();
    // "Bez czasów": 4 of 10 chars left of byte 4.
    let mut split = SplitCaption::new(b, 4);
    let after = assert_reversible(&mut split, &p);
    assert_eq!(source(&after, b).0, "Bez");
    assert_eq!(source(&after, split.right_id()).0, "czasów");
    assert_eq!(clip(&after, b).end(), t(3.0) + frames(24));
    assert_eq!(clip(&after, split.right_id()).name, "czasów");
    assert_eq!(split.label(), HistoryLabel::SplitCaption);
}

#[test]
fn split_caption_rejects_bad_offsets_and_tracks() {
    let (p, track, [a, b, _]) = with_captions();
    for at in [0, 3, 10_000, 26] {
        assert_eq!(
            try_apply(&p, SplitCaption::new(a, at)),
            Err(CommandError::InvalidValue),
            "{at}"
        );
    }
    // A blank half.
    let mut blank = p.clone();
    if let ClipSource::Text { content, .. } = &mut blank.tracks[0].clips[1].source {
        *content = "  Bez".into();
    }
    assert_eq!(
        try_apply(&blank, SplitCaption::new(b, 1)),
        Err(CommandError::InvalidValue)
    );
    let mut locked = p.clone();
    locked.tracks[0].locked = true;
    assert_eq!(
        try_apply(&locked, SplitCaption::new(a, 11)),
        Err(CommandError::TrackLocked(track))
    );
    // A title on a text track is not a caption.
    let mut titled = p.clone();
    titled
        .tracks
        .insert(1, Track::new(TrackKind::Text, "Text 1"));
    let title = titled.push_clip(1, Clip::text("T", t(0.0), t(2.0), "a b"));
    assert_eq!(
        try_apply(&titled, SplitCaption::new(title, 1)),
        Err(CommandError::InvalidValue)
    );
    // Halves shorter than a frame.
    let mut short = p.clone();
    if let ClipSource::Text { words, .. } = &mut short.tracks[0].clips[0].source {
        words[1].start = Time(1);
        words[0].end = Time(1);
    }
    assert_eq!(
        try_apply(&short, SplitCaption::new(a, 11)),
        Err(CommandError::InvalidValue)
    );
}

// ---- MergeCaptions -----------------------------------------------------------------------------

#[test]
fn merge_captions_joins_text_and_words() {
    let (p, _, [a, b, c]) = with_captions();
    let mut merge = MergeCaptions::new(vec![b, a]);
    let after = assert_reversible(&mut merge, &p);
    assert_eq!(merge.merged(), Some(a));
    assert_eq!(after.tracks[0].clips.len(), 2);
    assert_eq!(source(&after, a).0, "Zażółć gęślą jaźń Bez czasów");
    assert_eq!(clip(&after, a).end(), t(5.0));
    // "Bez czasów" had no words: spread over its own 3..5 s.
    assert_eq!(
        spoken(&after, a),
        ["Zażółć", "gęślą", "jaźń", "Bez", "czasów"]
    );
    let words = source(&after, a).2;
    assert_eq!(words[3].start, t(3.0));
    assert_eq!(words[4].end, t(5.0));

    // Three clips across a gap, none of the others with words.
    let mut merge = MergeCaptions::new(vec![a, b, c]);
    let after = assert_reversible(&mut merge, &p);
    assert_eq!(clip(&after, a).end(), t(7.0));
    assert_eq!(merge.label(), HistoryLabel::MergeCaptions);

    // No words anywhere: none after.
    let mut merge = MergeCaptions::new(vec![b, c]);
    let after = assert_reversible(&mut merge, &p);
    assert!(source(&after, b).2.is_empty());
    assert_eq!(source(&after, b).0, "Bez czasów Trzeci");
}

#[test]
fn merge_captions_rejects_bad_selections() {
    let (p, track, [a, b, c]) = with_captions();
    let cases = [vec![a], vec![a, a], vec![a, c]];
    for clips in cases {
        assert_eq!(
            try_apply(&p, MergeCaptions::new(clips)),
            Err(CommandError::InvalidValue)
        );
    }
    let mut two = p.clone();
    let mut other = AddCaptions::new(
        vec![caption(t(0.0), t(1.0), "x", vec![])],
        TextStyle::default(),
        0.0,
        CaptionOrigin::Import,
    );
    other.apply(&mut two).unwrap();
    let x = two.tracks[0].clips[0].id;
    assert_eq!(
        try_apply(&two, MergeCaptions::new(vec![x, a])),
        Err(CommandError::InvalidValue),
        "different tracks"
    );
    let mut locked = p.clone();
    locked.tracks[0].locked = true;
    assert_eq!(
        try_apply(&locked, MergeCaptions::new(vec![a, b])),
        Err(CommandError::TrackLocked(track))
    );
    let mut long = p.clone();
    if let ClipSource::Text { content, .. } = &mut long.tracks[0].clips[1].source {
        *content = "x".repeat(MAX_TEXT_LEN - 5);
    }
    assert_eq!(
        try_apply(&long, MergeCaptions::new(vec![a, b])),
        Err(CommandError::InvalidValue)
    );
}

// ---- Existing edits on captions -----------------------------------------------------------------

#[test]
fn a_timeline_split_partitions_words_and_text() {
    let (p, _, [a, _, _]) = with_captions();
    let mut doc = Document::new(p);
    doc.execute(Box::new(SplitClips::new(vec![a], t(1.5))))
        .unwrap();
    let after = doc.project();
    let right = after.tracks[0].clips[1].id;
    assert_eq!(source(after, a).0, "Zażółć gęślą");
    assert_eq!(spoken(after, a), ["Zażółć", "gęślą"]);
    assert_eq!(source(after, a).2[1].end, t(1.5));
    assert_eq!(source(after, right).0, "jaźń");
    assert_eq!(source(after, right).2[0].start, t(0.5));
    assert_eq!(after.validate(), Ok(()));
}

#[test]
fn a_timeline_split_before_every_word_keeps_the_text() {
    let (mut p, _, [a, _, _]) = with_captions();
    if let ClipSource::Text { words, .. } = &mut p.tracks[0].clips[0].source {
        words[0].start = t(0.5);
    }
    let mut doc = Document::new(p);
    doc.execute(Box::new(SplitClips::new(vec![a], t(0.2))))
        .unwrap();
    let after = doc.project();
    let right = after.tracks[0].clips[1].id;
    assert_eq!(source(after, a).0, "Zażółć gęślą jaźń");
    assert!(source(after, a).2.is_empty());
    assert_eq!(source(after, right).0, "Zażółć gęślą jaźń");
    assert_eq!(spoken(after, right).len(), 3);
}

#[test]
fn trims_clamp_words() {
    let (p, _, [a, _, _]) = with_captions();
    let mut doc = Document::new(p);
    doc.edit(
        EditPhase::Commit,
        Box::new(TrimClip::new(a, Edge::Start, t(1.5), true)),
    )
    .unwrap();
    let after = doc.project();
    let words = source(after, a).2;
    assert_eq!((words[0].start, words[0].end), (Time::ZERO, Time::ZERO));
    assert_eq!((words[1].start, words[1].end), (Time::ZERO, t(0.5)));
    assert_eq!((words[2].start, words[2].end), (t(0.5), t(1.5)));
    assert_eq!(after.validate(), Ok(()));
}

#[test]
fn set_text_retimes_words_deterministically_while_typing() {
    let (p, _, [a, _, _]) = with_captions();
    // Same token count: times kept.
    let after = assert_reversible(&mut SetText::new(a, "Zazolc gesla jazn"), &p);
    assert_eq!(source(&after, a).2[1].start, t(1.0));
    assert_eq!(spoken(&after, a), ["Zazolc", "gesla", "jazn"]);

    let mut doc = Document::new(p.clone());
    for typed in ["Zażółć", "Zażółć gęś", "Zażółć gęślą jaźń i"] {
        doc.edit(EditPhase::Update, Box::new(SetText::new(a, typed)))
            .unwrap();
    }
    let typed = doc.project().clone();
    let mut fresh = Document::new(p);
    fresh
        .edit(
            EditPhase::Update,
            Box::new(SetText::new(a, "Zażółć gęślą jaźń i")),
        )
        .unwrap();
    assert_eq!(&typed, fresh.project(), "each update starts from the base");
    assert_eq!(source(&typed, a).2.len(), 4);
}

#[test]
fn the_highlight_is_a_style_value() {
    let (p, _, [a, b, c]) = with_captions();
    let highlight = TextHighlight {
        enabled: true,
        box_enabled: true,
        ..TextHighlight::default()
    };
    let after = assert_reversible(
        &mut SetTextStyle::new(vec![a, b, c], TextStyleValue::Highlight(highlight)),
        &p,
    );
    for id in [a, b, c] {
        assert_eq!(source(&after, id).1.highlight, highlight);
    }
}

proptest! {
    /// Any sequence of splits, trims, text edits, caption splits and merges on captioned clips
    /// leaves a valid project.
    #[test]
    fn caption_edits_keep_the_project_valid(
        ops in prop::collection::vec((0u8..5, 0usize..8, 0.0f64..8.0, "[a-zóź ]{0,20}"), 1..25)
    ) {
        let (p, _, _) = with_captions();
        let mut doc = Document::new(p);
        for (op, pick, at, text) in ops {
            let clips: Vec<ClipId> = doc.project().tracks[0].clips.iter().map(|c| c.id).collect();
            if clips.is_empty() {
                break;
            }
            let id = clips[pick % clips.len()];
            let command: Box<dyn Command> = match op {
                0 => Box::new(SplitClips::new(vec![id], t(at))),
                1 => {
                    let edge = if pick % 2 == 0 { Edge::Start } else { Edge::End };
                    let _ = doc.edit(EditPhase::Commit, Box::new(TrimClip::new(id, edge, t(at), true)));
                    continue;
                }
                2 => Box::new(SetText::new(id, text)),
                3 => {
                    let content = source(doc.project(), id).0.len() as u32;
                    Box::new(SplitCaption::new(id, (at as u32 * 3).min(content)))
                }
                _ => match clips.get(pick % clips.len() + 1) {
                    Some(&next) => Box::new(MergeCaptions::new(vec![id, next])),
                    None => continue,
                },
            };
            let _ = doc.execute(command);
            prop_assert_eq!(doc.project().validate(), Ok(()));
        }
        prop_assert!(frame() > Time::ZERO);
    }
}

// ---- Rich-text spans follow split and merge (design `text-advanced.md` §3.3) ------------------

fn styled(start: u32, end: u32, weight: u16) -> crate::text::TextSpan {
    crate::text::TextSpan {
        start,
        end,
        style: crate::text::SpanStyle {
            weight: Some(weight),
            ..Default::default()
        },
    }
}

fn spans_of(project: &Project, id: ClipId) -> Vec<crate::text::TextSpan> {
    match &clip(project, id).source {
        ClipSource::Text { spans, .. } => spans.clone(),
        _ => panic!("not a text clip"),
    }
}

/// `with_captions()` with "ć gę" (8..14) at 700 and "jaźń" (20..26) at 300 in the first caption
/// and "Bez" (0..3) at 700 in the second.
fn with_styled_captions() -> (Project, [ClipId; 3]) {
    let (mut p, _, ids) = with_captions();
    if let ClipSource::Text { spans, .. } = &mut p.tracks[0].clips[0].source {
        *spans = vec![styled(8, 14, 700), styled(20, 26, 300)];
    }
    if let ClipSource::Text { spans, .. } = &mut p.tracks[0].clips[1].source {
        *spans = vec![styled(0, 3, 700)];
    }
    assert_eq!(p.validate(), Ok(()));
    (p, ids)
}

#[test]
fn split_caption_divides_the_spans() {
    let (p, [a, _, _]) = with_styled_captions();
    let mut split = SplitCaption::new(a, 11);
    let after = assert_reversible(&mut split, &p);
    let right = split.right_id();
    assert_eq!(spans_of(&after, a), [styled(8, 10, 700)]);
    assert_eq!(
        spans_of(&after, right),
        [styled(0, 3, 700), styled(9, 15, 300)]
    );
    assert_eq!(after.validate(), Ok(()));
}

#[test]
fn a_timeline_split_of_a_caption_divides_the_spans() {
    let (p, [a, b, _]) = with_styled_captions();
    let mut doc = Document::new(p);
    doc.execute(Box::new(SplitClips::new(vec![a, b], t(1.5))))
        .unwrap();
    doc.execute(Box::new(SplitClips::new(vec![b], t(4.0))))
        .unwrap();
    let after = doc.project();
    let right = after.tracks[0].clips[1].id;
    assert_eq!(spans_of(after, a), [styled(8, 14, 700)]);
    assert_eq!(spans_of(after, right), [styled(0, 6, 300)]);
    // A caption without words keeps its whole text, and its spans, on both halves.
    let b_right = after.tracks[0].clips[3].id;
    assert_eq!(spans_of(after, b), [styled(0, 3, 700)]);
    assert_eq!(spans_of(after, b_right), [styled(0, 3, 700)]);
    assert_eq!(after.validate(), Ok(()));
}

#[test]
fn merge_captions_shifts_the_spans_of_later_parts() {
    let (p, [a, b, _]) = with_styled_captions();
    let mut merge = MergeCaptions::new(vec![a, b]);
    let after = assert_reversible(&mut merge, &p);
    assert_eq!(source(&after, a).0, "Zażółć gęślą jaźń Bez czasów");
    assert_eq!(
        spans_of(&after, a),
        [styled(8, 14, 700), styled(20, 26, 300), styled(27, 30, 700)]
    );
    assert_eq!(after.validate(), Ok(()));
}
