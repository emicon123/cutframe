use proptest::prelude::*;

use super::*;
use crate::model::{Clip, TrackKind};
use crate::text::TextAlign;

const SRT: &str = include_str!("../../tests/fixtures/subtitles/pl.srt");
const ASS: &str = include_str!("../../tests/fixtures/subtitles/karaoke.ass");
const LRC: &str = include_str!("../../tests/fixtures/subtitles/pl.lrc");

fn texts(parsed: &ParsedSubtitles) -> Vec<&str> {
    parsed.captions.iter().map(|c| c.text.as_str()).collect()
}

fn spans(parsed: &ParsedSubtitles) -> Vec<(Time, Time)> {
    parsed.captions.iter().map(|c| (c.start, c.end)).collect()
}

/// `text` in Windows-1250 bytes (the test's inverse of the decode table).
fn cp1250(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| match c as u32 {
            0..=0x7f => c as u8,
            code => {
                let index = CP1250
                    .iter()
                    .position(|&u| u32::from(u) == code)
                    .expect("in the code page");
                0x80 + index as u8
            }
        })
        .collect()
}

#[test]
fn decodes_utf8_utf16_and_windows_1250() {
    let text = "Zażółć gęślą jaźń ŻÓŁĆ";
    assert_eq!(decode(text.as_bytes()), text);
    let mut bom = vec![0xef, 0xbb, 0xbf];
    bom.extend_from_slice(text.as_bytes());
    assert_eq!(decode(&bom), text);
    let mut le = vec![0xff, 0xfe];
    le.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(decode(&le), text);
    let mut be = vec![0xfe, 0xff];
    be.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
    assert_eq!(decode(&be), text);
    let bytes = cp1250(text);
    assert_eq!(&bytes[..6], b"Za\xbf\xf3\xb3\xe6");
    assert_eq!(decode(&bytes), text);
}

#[test]
fn parses_srt_tolerantly() {
    let s = |v: i64| Time::from_seconds(v);
    let ms = |v: i64| Time(v * FLICKS_PER_MS);
    for text in [
        SRT.to_owned(),
        SRT.replace('\n', "\r\n"),
        format!("\u{feff}{SRT}"),
    ] {
        let parsed = parse_srt(&text).unwrap();
        assert_eq!(
            texts(&parsed),
            [
                "Zażółć gęślą jaźń",
                "Dzisiaj pokażę wam,\njak szybko zmontować film.",
                "Ostatnia linia"
            ]
        );
        assert_eq!(
            spans(&parsed),
            [(s(1), ms(3500)), (s(4), ms(6250)), (ms(62_003), s(3600))]
        );
        assert_eq!(parsed.skipped, 2);
        assert!(parsed.style.is_none());
        assert!(parsed.captions.iter().all(|c| c.words.is_empty()));
    }
    // An old Polish file in Windows-1250.
    let decoded = decode(&cp1250(SRT));
    assert_eq!(
        parse_srt(&decoded).unwrap().captions[0].text,
        "Zażółć gęślą jaźń"
    );
}

#[test]
fn srt_errors() {
    assert_eq!(
        parse_srt("just some text\n\nmore"),
        Err(SubtitleError::NotSubtitles)
    );
    assert_eq!(
        parse_srt("1\n00:00:02,000 --> 00:00:01,000\nbackwards\n"),
        Err(SubtitleError::Empty)
    );
    assert_eq!(parse("txt", SRT), Err(SubtitleError::NotSubtitles));
    assert!(parse("SRT", SRT).is_ok());
}

#[test]
fn parses_ass_events_and_karaoke() {
    let parsed = parse("ass", ASS).unwrap();
    assert_eq!(
        texts(&parsed),
        [
            "Zażółć gęślą jaźń",
            "Druga linia,\nz przecinkiem i spacją",
            "Pudełko"
        ]
    );
    assert_eq!(parsed.skipped, 1);
    let line = &parsed.captions[0];
    assert_eq!(
        (line.start, line.end),
        (Time::from_seconds(1), Time::from_seconds(3))
    );
    let words: Vec<(&str, i64, i64)> = line
        .words
        .iter()
        .map(|w| {
            (
                &line.text[w.bytes()],
                w.start.flicks() / FLICKS_PER_MS,
                w.end.flicks() / FLICKS_PER_MS,
            )
        })
        .collect();
    assert_eq!(
        words,
        [
            ("Za", 0, 500),
            ("żółć", 500, 800),
            ("gęślą", 800, 1400),
            ("jaźń", 1400, 1800)
        ]
    );
    assert!(parsed.captions[1].words.is_empty());
}

#[test]
fn maps_the_main_ass_style() {
    let style = parse_ass(ASS).unwrap().style.expect("a style");
    assert_eq!(style.font.family, "Montserrat");
    assert_eq!(style.font.weight, 700);
    assert!(!style.font.italic);
    assert!((style.size - 0.1).abs() < 1e-6);
    assert_eq!(style.fill.color, "#ffff00ff".parse().unwrap());
    assert!(style.stroke.enabled && !style.background.enabled);
    assert_eq!(style.stroke.color, "#101010ff".parse().unwrap());
    assert!((style.stroke.width - 0.05).abs() < 1e-6);
    assert!(style.shadow.enabled);
    assert_eq!(style.shadow.color, "#0000007f".parse().unwrap());
    assert!((style.shadow.distance - 0.025).abs() < 1e-6);
    assert_eq!(style.align, TextAlign::Center);
    assert_eq!(style.check(), Ok(()));

    // BorderStyle 3: a box in the outline colour, no stroke; alignment 7 is left.
    let boxed = ASS.replace(",Default,,", ",Box,,");
    let style = parse_ass(&boxed).unwrap().style.expect("a style");
    assert_eq!(style.font.family, "Noto Sans");
    assert!(style.font.italic && style.font.weight == 400);
    assert!(style.background.enabled && !style.stroke.enabled && !style.shadow.enabled);
    assert_eq!(style.background.color, "#000000bf".parse().unwrap());
    assert_eq!(style.align, TextAlign::Left);

    // Legacy SSA alignment: 3 is right.
    let ssa = "[V4 Styles]\nFormat: Name, Fontname, Fontsize, Alignment\nStyle: Default,Arial,20,3\n\
               [Events]\nDialogue: Marked=0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hi\n";
    let style = parse("ssa", ssa).unwrap().style.expect("a style");
    assert_eq!(style.align, TextAlign::Right);
    assert!(
        (style.size - 20.0 / 288.0).abs() < 1e-6,
        "PlayResY defaults to 288"
    );
}

#[test]
fn ass_errors() {
    assert_eq!(
        parse_ass("[Script Info]\nTitle: x\n"),
        Err(SubtitleError::NotSubtitles)
    );
    assert_eq!(
        parse_ass("[Events]\nFormat: Start, End, Text\nComment: 0:00:00.00,0:00:01.00,x\n"),
        Err(SubtitleError::Empty)
    );
}

#[test]
fn parses_lrc_with_offset_and_repeated_tags() {
    let parsed = parse("LRC", LRC).unwrap();
    let ms = |v: i64| Time(v * FLICKS_PER_MS);
    assert_eq!(
        texts(&parsed),
        [
            "Pierwsza linia",
            "Refren z tagami",
            "Po przerwie",
            "Refren z tagami"
        ]
    );
    assert_eq!(
        spans(&parsed),
        [
            (ms(1000), ms(3500)),
            (ms(3500), ms(7750)),
            (ms(9500), ms(19_500)),
            (ms(19_500), ms(22_500))
        ]
    );
    assert_eq!(parsed.skipped, 1);
    assert_eq!(parse_lrc("no tags here"), Err(SubtitleError::NotSubtitles));
    assert_eq!(parse_lrc("[00:01.00]\n"), Err(SubtitleError::Empty));
}

fn caption_track(lines: &[(i64, i64, &str)]) -> Track {
    let mut track = Track::new(TrackKind::Caption, "Captions 1");
    track.clips = lines
        .iter()
        .map(|&(start, end, text)| Clip::text("c", Time(start), Time(end - start), text))
        .collect();
    track
}

#[test]
fn writes_srt_and_txt() {
    let ms = FLICKS_PER_MS;
    let track = caption_track(&[
        (ms * 1000 + 5, ms * 2500 - 5, "Zażółć\ngęślą"),
        (ms * 3_600_000, ms * 3_601_000, "  "),
        (ms * 3_723_004, ms * 3_724_000, "jaźń"),
    ]);
    assert_eq!(
        write_srt(&track),
        "1\r\n00:00:01,000 --> 00:00:02,500\r\nZażółć\r\ngęślą\r\n\r\n\
         2\r\n01:02:03,004 --> 01:02:04,000\r\njaźń\r\n\r\n"
    );
    assert_eq!(write_txt(&track), "Zażółć gęślą\njaźń\n");
    assert_eq!(SubtitleFormat::Srt.extension(), "srt");
}

#[test]
fn touching_srt_cues_off_the_millisecond_grid_do_not_overlap() {
    // Cuts on a 30 fps grid fall between milliseconds (one frame is 33.33 ms).
    let frame = 705_600_000 / 30;
    let track = caption_track(&[(0, 136 * frame, "one"), (136 * frame, 200 * frame, "two")]);
    let srt = write_srt(&track);
    assert!(
        srt.contains("00:00:04,533\r\n") && srt.contains("00:00:04,533 --> "),
        "{srt}"
    );
}

proptest! {
    /// Writing SRT and parsing it back gives the track's captions at millisecond precision.
    #[test]
    fn srt_round_trips(lines in prop::collection::vec(("[a-ząęż]{1,8}( [a-z]{1,5})?", 1i64..5000, 1i64..5000), 1..20)) {
        let mut t = 0;
        let mut spans = Vec::new();
        for (text, gap, length) in &lines {
            let start = t + gap;
            t = start + length;
            spans.push((start * FLICKS_PER_MS, t * FLICKS_PER_MS, text.as_str()));
        }
        let track = caption_track(&spans);
        let parsed = parse_srt(&write_srt(&track)).unwrap();
        prop_assert_eq!(parsed.skipped, 0);
        let expected: Vec<(Time, Time, &str)> =
            spans.iter().map(|&(s, e, text)| (Time(s), Time(e), text)).collect();
        let got: Vec<(Time, Time, &str)> =
            parsed.captions.iter().map(|c| (c.start, c.end, c.text.as_str())).collect();
        prop_assert_eq!(got, expected);
    }
}
