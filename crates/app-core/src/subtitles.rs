//! Subtitle files (design `captions.md` §3.6): SRT, ASS/SSA and LRC parsers and SRT/TXT writers.
//! Pure: the shell reads and writes the files.
//!
//! Parsers are tolerant: a block or line with unusable times is skipped and counted, never fatal.
//! They produce [`NewCaption`]s for [`crate::command::AddCaptions`], which rounds to the frame
//! grid and repairs overlaps.

use serde::{Deserialize, Serialize};

use crate::captions::{CaptionWord, NewCaption};
use crate::model::{ClipSource, Rgba8, Track};
use crate::text::{
    MAX_FAMILY_LEN, SHADOW_LENGTH_RANGE, STROKE_WIDTH_RANGE, TEXT_SIZE_RANGE, TextAlign, TextStyle,
};
use crate::time::Time;

/// Flicks in one millisecond.
const FLICKS_PER_MS: i64 = 705_600;
/// How long the last LRC line stays, without a next line to end it.
const LRC_LAST_LINE: Time = Time::from_seconds(3);
/// LRC metadata tags (`[ar:Artist]`); every other tag is a time.
const LRC_METADATA: [&str; 11] = [
    "ar", "al", "ti", "au", "by", "length", "re", "ve", "tool", "la", "#",
];
/// ASS `PlayResY` when the script does not say (libass default).
const ASS_DEFAULT_PLAY_RES_Y: f32 = 288.0;

/// A subtitle export format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum SubtitleFormat {
    /// SubRip: numbered blocks with times, CRLF, UTF-8 without BOM.
    Srt,
    /// Plain text: one caption per line.
    Txt,
}

impl SubtitleFormat {
    /// File extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            SubtitleFormat::Srt => "srt",
            SubtitleFormat::Txt => "txt",
        }
    }
}

/// The captions of a subtitle file.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedSubtitles {
    /// In file order (the command sorts and repairs overlaps).
    pub captions: Vec<NewCaption>,
    /// The file's main style (ASS only), built on [`TextStyle::default`].
    pub style: Option<TextStyle>,
    /// Blocks or lines skipped for unusable times.
    pub skipped: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SubtitleError {
    /// The file has the format's structure but no usable caption.
    #[error("the subtitle file has no usable captions")]
    Empty,
    /// The file is not in the format its extension says (or the extension is unknown).
    #[error("the file is not a subtitle file")]
    NotSubtitles,
}

/// Windows-1250 bytes 0x80..=0xFF (old Polish subtitle files); U+FFFD where undefined.
const CP1250: [u16; 128] = [
    0x20ac, 0xfffd, 0x201a, 0xfffd, 0x201e, 0x2026, 0x2020, 0x2021, //
    0xfffd, 0x2030, 0x0160, 0x2039, 0x015a, 0x0164, 0x017d, 0x0179, //
    0xfffd, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014, //
    0xfffd, 0x2122, 0x0161, 0x203a, 0x015b, 0x0165, 0x017e, 0x017a, //
    0x00a0, 0x02c7, 0x02d8, 0x0141, 0x00a4, 0x0104, 0x00a6, 0x00a7, //
    0x00a8, 0x00a9, 0x015e, 0x00ab, 0x00ac, 0x00ad, 0x00ae, 0x017b, //
    0x00b0, 0x00b1, 0x02db, 0x0142, 0x00b4, 0x00b5, 0x00b6, 0x00b7, //
    0x00b8, 0x0105, 0x015f, 0x00bb, 0x013d, 0x02dd, 0x013e, 0x017c, //
    0x0154, 0x00c1, 0x00c2, 0x0102, 0x00c4, 0x0139, 0x0106, 0x00c7, //
    0x010c, 0x00c9, 0x0118, 0x00cb, 0x011a, 0x00cd, 0x00ce, 0x010e, //
    0x0110, 0x0143, 0x0147, 0x00d3, 0x00d4, 0x0150, 0x00d6, 0x00d7, //
    0x0158, 0x016e, 0x00da, 0x0170, 0x00dc, 0x00dd, 0x0162, 0x00df, //
    0x0155, 0x00e1, 0x00e2, 0x0103, 0x00e4, 0x013a, 0x0107, 0x00e7, //
    0x010d, 0x00e9, 0x0119, 0x00eb, 0x011b, 0x00ed, 0x00ee, 0x010f, //
    0x0111, 0x0144, 0x0148, 0x00f3, 0x00f4, 0x0151, 0x00f6, 0x00f7, //
    0x0159, 0x016f, 0x00fa, 0x0171, 0x00fc, 0x00fd, 0x0163, 0x02d9, //
];

/// The text of a subtitle file: UTF-8 (BOM stripped), UTF-16 LE/BE with a BOM, else
/// Windows-1250.
pub fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| unit(pair))
            .collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        return utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        return utf16(rest, u16::from_be_bytes);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes
            .iter()
            .map(|&b| match b {
                0..=0x7f => char::from(b),
                _ => char::from_u32(u32::from(CP1250[usize::from(b - 0x80)]))
                    .unwrap_or(char::REPLACEMENT_CHARACTER),
            })
            .collect(),
    }
}

/// Parses `text` by the file extension (`srt`, `ass`/`ssa`, `lrc`; case-insensitive).
pub fn parse(extension: &str, text: &str) -> Result<ParsedSubtitles, SubtitleError> {
    match extension.to_ascii_lowercase().as_str() {
        "srt" => parse_srt(text),
        "ass" | "ssa" => parse_ass(text),
        "lrc" => parse_lrc(text),
        _ => Err(SubtitleError::NotSubtitles),
    }
}

// ---- Shared helpers ------------------------------------------------------------------------------

fn ms(ms: i64) -> Time {
    Time(ms.saturating_mul(FLICKS_PER_MS))
}

/// A clock `[[H:]MM:]SS[.,]fff` in milliseconds: hours and minutes optional, the fraction (1-3
/// digits; more are cut) optional.
fn parse_clock(text: &str) -> Option<i64> {
    let text = text.trim();
    let (whole, fraction) = match text.find([',', '.']) {
        Some(at) => (&text[..at], Some(&text[at + 1..])),
        None => (text, None),
    };
    let number = |s: &str| -> Option<i64> {
        if s.is_empty() || s.len() > 9 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse().ok()
    };
    let parts: Vec<&str> = whole.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut seconds = 0i64;
    for part in &parts {
        seconds = seconds * 60 + number(part)?;
    }
    let millis = match fraction {
        None => 0,
        Some(f) => {
            let digits: String = f.chars().take(3).collect();
            number(&digits)? * 10i64.pow(3 - digits.len() as u32)
        }
    };
    Some(seconds * 1000 + millis)
}

/// `text` without `<i> <b> <u> <s> <font ...>` tags (and their closing forms) and `{\...}`
/// override blocks.
fn strip_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['<', '{']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let close = if tail.starts_with('<') { '>' } else { '}' };
        let is_tag = if close == '>' {
            let name = tail[1..].trim_start_matches('/').to_ascii_lowercase();
            ["i>", "b>", "u>", "s>", "font"]
                .iter()
                .any(|t| name.starts_with(t))
        } else {
            tail[1..].starts_with('\\')
        };
        match tail.find(close).filter(|_| is_tag) {
            Some(end) => rest = &tail[end + 1..],
            None => {
                out.push_str(&tail[..1]);
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The result of a parser: `NotSubtitles` when nothing looked like the format, `Empty` when
/// nothing was usable.
fn finish(
    captions: Vec<NewCaption>,
    style: Option<TextStyle>,
    skipped: u32,
    recognised: bool,
) -> Result<ParsedSubtitles, SubtitleError> {
    if !recognised {
        return Err(SubtitleError::NotSubtitles);
    }
    if captions.is_empty() {
        return Err(SubtitleError::Empty);
    }
    Ok(ParsedSubtitles {
        captions,
        style,
        skipped,
    })
}

// ---- SRT -----------------------------------------------------------------------------------------

/// SubRip: blocks separated by blank lines, an optional index line, `start --> end` (`,` or `.`
/// before the milliseconds, a position suffix ignored), then the text lines. Tags are stripped.
/// A block with unusable times or `end <= start` is skipped and counted.
pub fn parse_srt(text: &str) -> Result<ParsedSubtitles, SubtitleError> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut captions = Vec::new();
    let mut skipped = 0u32;
    let mut recognised = false;
    let mut block: Vec<&str> = Vec::new();
    let mut flush = |block: &mut Vec<&str>| {
        let lines = std::mem::take(block);
        let Some(arrow) = lines.iter().position(|l| l.contains("-->")) else {
            return;
        };
        recognised = true;
        let (from, to) = lines[arrow].split_once("-->").expect("has an arrow");
        let to = to.split_whitespace().next().unwrap_or("");
        let content = strip_tags(&lines[arrow + 1..].join("\n"));
        match (parse_clock(from), parse_clock(to)) {
            (Some(start), Some(end)) if end > start => {
                let content = content.trim();
                if !content.is_empty() {
                    captions.push(NewCaption {
                        start: ms(start),
                        end: ms(end),
                        text: content.to_owned(),
                        words: Vec::new(),
                    });
                }
            }
            _ => skipped += 1,
        }
    };
    for line in text.lines() {
        if line.trim().is_empty() {
            flush(&mut block);
        } else {
            block.push(line);
        }
    }
    flush(&mut block);
    finish(captions, None, skipped, recognised)
}

// ---- ASS / SSA -----------------------------------------------------------------------------------

/// An ASS colour `&HAABBGGRR` (or `&HBBGGRR`, trailing `&` allowed); ASS alpha 0 is opaque.
fn ass_colour(text: &str) -> Option<Rgba8> {
    let hex = text
        .trim()
        .trim_start_matches(['&', 'H', 'h'])
        .trim_end_matches('&');
    let value = u32::from_str_radix(hex, 16).ok()?;
    let byte = |shift: u32| ((value >> shift) & 0xff) as u8;
    Some(Rgba8 {
        r: byte(0),
        g: byte(8),
        b: byte(16),
        a: 255 - byte(24),
    })
}

/// One style or event line by its `Format:` field names (lower case).
type AssFields = std::collections::HashMap<String, String>;

fn fields(format: &[String], line: &str) -> AssFields {
    format
        .iter()
        .cloned()
        .zip(
            line.splitn(format.len().max(1), ',')
                .map(|v| v.trim().to_owned()),
        )
        .collect()
}

/// The `TextStyle` subset of an ASS style (design §3.6). `ssa` selects the legacy SSA alignment.
fn ass_style(style: &AssFields, play_res_y: f32, ssa: bool) -> TextStyle {
    let mut out = TextStyle::default();
    let get = |key: &str| style.get(key).map(String::as_str).unwrap_or("");
    let number = |key: &str| get(key).parse::<f32>().ok().filter(|v| v.is_finite());
    let flag = |key: &str| matches!(get(key), "-1" | "1");
    let family = get("fontname");
    if !family.trim().is_empty() && family.len() <= MAX_FAMILY_LEN {
        family.clone_into(&mut out.font.family);
    }
    if flag("bold") {
        out.font.weight = 700;
    }
    out.font.italic = flag("italic");
    out.underline = flag("underline");
    let font_size = number("fontsize").filter(|&v| v > 0.0).unwrap_or(20.0);
    out.size = (font_size / play_res_y).clamp(*TEXT_SIZE_RANGE.start(), *TEXT_SIZE_RANGE.end());
    if let Some(colour) = ass_colour(get("primarycolour")) {
        out.fill.color = colour;
    }
    let outline_colour = ass_colour(get("outlinecolour"));
    let outline = number("outline").unwrap_or(0.0);
    if number("borderstyle") == Some(3.0) {
        out.background.enabled = true;
        if let Some(colour) = outline_colour {
            out.background.color = colour;
        }
        out.stroke.enabled = false;
    } else if outline > 0.0 {
        out.stroke.enabled = true;
        if let Some(colour) = outline_colour {
            out.stroke.color = colour;
        }
        out.stroke.width =
            (outline / font_size).clamp(*STROKE_WIDTH_RANGE.start(), *STROKE_WIDTH_RANGE.end());
    }
    let shadow = number("shadow").unwrap_or(0.0);
    if shadow > 0.0 {
        out.shadow.enabled = true;
        if let Some(colour) = ass_colour(get("backcolour")) {
            out.shadow.color = colour;
        }
        out.shadow.distance =
            (shadow / font_size).clamp(*SHADOW_LENGTH_RANGE.start(), *SHADOW_LENGTH_RANGE.end());
        out.shadow.angle = 45.0;
    }
    if let Some(alignment) = number("alignment").map(|v| v as i32) {
        // ASS: numpad layout (1-9). SSA: 1-3 bottom, +4 top, +8 middle.
        let column = if ssa {
            (alignment - 1).rem_euclid(4)
        } else {
            (alignment - 1).rem_euclid(3)
        };
        out.align = match column {
            0 => TextAlign::Left,
            2 => TextAlign::Right,
            _ => TextAlign::Center,
        };
    }
    out
}

/// Ends the open karaoke syllable `(start byte in text, start, end)`: a word over its trimmed
/// bytes, if any.
fn close_syllable(text: &str, syllable: Option<(usize, Time, Time)>, words: &mut Vec<CaptionWord>) {
    if let Some((from, start, end)) = syllable {
        let part = &text[from..];
        let byte_start = from + (part.len() - part.trim_start().len());
        let byte_end = from + part.trim_end().len();
        if byte_start < byte_end {
            words.push(CaptionWord {
                start,
                end,
                byte_start: byte_start as u32,
                byte_end: byte_end as u32,
            });
        }
    }
}

/// The text of a `Dialogue:` line without overrides, and karaoke words when it has `\k` tags:
/// each tagged run up to the next tag is one word, its time accumulated from the line start
/// (centiseconds).
fn ass_text(raw: &str) -> (String, Vec<CaptionWord>) {
    let mut text = String::new();
    let mut words = Vec::new();
    let mut syllable: Option<(usize, Time, Time)> = None;
    let mut clock = Time::ZERO;
    let mut rest = raw;
    while !rest.is_empty() {
        if let Some(block) = rest.strip_prefix('{')
            && let Some(end) = block.find('}')
        {
            for tag in block[..end].split('\\').skip(1) {
                let lower = tag.to_ascii_lowercase();
                let value = ["kf", "ko", "k"]
                    .iter()
                    .find_map(|name| lower.strip_prefix(name))
                    .and_then(|v| v.trim().parse::<i64>().ok());
                if let Some(centiseconds) = value {
                    close_syllable(&text, syllable.take(), &mut words);
                    let end = clock + ms(centiseconds.max(0) * 10);
                    syllable = Some((text.len(), clock, end));
                    clock = end;
                }
            }
            rest = &block[end + 1..];
            continue;
        }
        if let Some(tail) = rest.strip_prefix('\\') {
            let replacement = match tail.chars().next() {
                Some('N' | 'n') => Some('\n'),
                Some('h') => Some(' '),
                _ => None,
            };
            if let Some(c) = replacement {
                text.push(c);
                rest = &tail[1..];
                continue;
            }
        }
        let c = rest.chars().next().expect("not empty");
        text.push(c);
        rest = &rest[c.len_utf8()..];
    }
    close_syllable(&text, syllable, &mut words);
    // Trim the text and move the word ranges with it.
    let lead = (text.len() - text.trim_start().len()) as u32;
    let words = words
        .into_iter()
        .map(|w| CaptionWord {
            byte_start: w.byte_start - lead,
            byte_end: w.byte_end - lead,
            ..w
        })
        .collect();
    (text.trim().to_owned(), words)
}

/// ASS/SSA: `Dialogue:` lines of `[Events]` in the order of its `Format:` line (`Text` is the
/// rest of the line), `Comment:` lines ignored; `\N`/`\n` become line breaks, `\h` a space,
/// override blocks are stripped, karaoke tags (`\k`, `\kf`, `\K`, `\ko`) become words. The style
/// most lines use is mapped to a `TextStyle` (§3.6).
pub fn parse_ass(text: &str) -> Result<ParsedSubtitles, SubtitleError> {
    const DEFAULT_EVENT_FORMAT: &str =
        "Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text";
    let names = |list: &str| -> Vec<String> {
        list.split(',')
            .map(|f| f.trim().to_ascii_lowercase())
            .collect()
    };
    let mut section = String::new();
    let mut play_res_y = ASS_DEFAULT_PLAY_RES_Y;
    let mut style_format: Vec<String> = Vec::new();
    let mut styles: Vec<AssFields> = Vec::new();
    let mut ssa = false;
    let mut event_format = names(DEFAULT_EVENT_FORMAT);
    let mut captions = Vec::new();
    let mut used_styles: Vec<String> = Vec::new();
    let mut skipped = 0u32;
    let mut recognised = false;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].to_ascii_lowercase();
            ssa |= section == "v4 styles";
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match (section.as_str(), key.trim().to_ascii_lowercase().as_str()) {
            ("script info", "playresy") => {
                if let Ok(v) = value.trim().parse::<f32>()
                    && v.is_finite()
                    && v > 0.0
                {
                    play_res_y = v;
                }
            }
            ("v4+ styles" | "v4 styles", "format") => style_format = names(value),
            ("v4+ styles" | "v4 styles", "style") => styles.push(fields(&style_format, value)),
            ("events", "format") => {
                event_format = names(value);
                recognised = true;
            }
            ("events", "dialogue") => {
                recognised = true;
                let event = fields(&event_format, value);
                let get = |k: &str| event.get(k).map(String::as_str).unwrap_or("");
                match (parse_clock(get("start")), parse_clock(get("end"))) {
                    (Some(start), Some(end)) if end > start => {
                        let (content, words) = ass_text(get("text"));
                        if !content.is_empty() {
                            used_styles.push(get("style").trim_start_matches('*').to_owned());
                            captions.push(NewCaption {
                                start: ms(start),
                                end: ms(end),
                                text: content,
                                words,
                            });
                        }
                    }
                    _ => skipped += 1,
                }
            }
            _ => {}
        }
    }
    // The style most lines use; ties go to the one used first.
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for name in &used_styles {
        match counts.iter_mut().find(|(n, _)| n == name) {
            Some((_, count)) => *count += 1,
            None => counts.push((name, 1)),
        }
    }
    let main = counts
        .iter()
        .enumerate()
        .max_by_key(|(index, (_, count))| (*count, std::cmp::Reverse(*index)))
        .map(|(_, (name, _))| *name);
    let style = main
        .and_then(|name| {
            styles
                .iter()
                .find(|s| s.get("name").is_some_and(|n| n.eq_ignore_ascii_case(name)))
        })
        .map(|s| ass_style(s, play_res_y, ssa));
    finish(captions, style, skipped, recognised)
}

// ---- LRC -----------------------------------------------------------------------------------------

/// LRC: `[mm:ss.xx]text` lines (several time tags per line make several captions); metadata tags
/// ignored except `[offset:+/-ms]`; enhanced `<mm:ss.xx>` word tags stripped. A caption ends at the
/// next caption's start (the last after 3 s); an empty timed line only ends the previous one.
pub fn parse_lrc(text: &str) -> Result<ParsedSubtitles, SubtitleError> {
    let mut offset = 0i64;
    let mut entries: Vec<(i64, String)> = Vec::new();
    let mut skipped = 0u32;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let mut rest = line.trim();
        let mut times = Vec::new();
        let mut bad = false;
        while let Some(tag) = rest.strip_prefix('[') {
            let Some(end) = tag.find(']') else {
                break;
            };
            let inner = &tag[..end];
            rest = tag[end + 1..].trim_start();
            let key = inner
                .split_once(':')
                .map(|(k, _)| k.trim().to_ascii_lowercase());
            match key.as_deref() {
                Some("offset") => {
                    let value = inner.split_once(':').map_or("", |(_, v)| v.trim());
                    offset = value.parse().unwrap_or(0);
                }
                Some(k) if LRC_METADATA.contains(&k) => {}
                _ => match parse_clock(inner) {
                    Some(t) => times.push(t),
                    None => bad = true,
                },
            }
        }
        if bad && times.is_empty() {
            skipped += 1;
            continue;
        }
        let words = strip_lrc_word_tags(rest);
        entries.extend(times.into_iter().map(|t| (t, words.clone())));
    }
    let recognised = !entries.is_empty() || skipped > 0;
    let mut entries: Vec<(i64, String)> = entries
        .into_iter()
        .map(|(t, s)| ((t - offset).max(0), s))
        .collect();
    entries.sort_by_key(|(t, _)| *t);
    let mut captions = Vec::new();
    for (index, (time, line)) in entries.iter().enumerate() {
        if line.is_empty() {
            continue;
        }
        let start = ms(*time);
        let end = entries
            .get(index + 1)
            .map_or(start + LRC_LAST_LINE, |(next, _)| ms(*next));
        captions.push(NewCaption {
            start,
            end,
            text: line.clone(),
            words: Vec::new(),
        });
    }
    finish(captions, None, skipped, recognised)
}

/// `text` without `<mm:ss.xx>` word tags, trimmed.
fn strip_lrc_word_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        match tail.find('>') {
            Some(end) if parse_clock(&tail[..end]).is_some() => rest = &tail[end + 1..],
            _ => {
                out.push('<');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out.trim().to_owned()
}

// ---- Writers -------------------------------------------------------------------------------------

/// The captions of `track` in time order with their times; blank texts skipped.
fn track_captions(track: &Track) -> impl Iterator<Item = (Time, Time, &str)> {
    track.clips.iter().filter_map(|clip| match &clip.source {
        ClipSource::Text { content, .. } if !content.trim().is_empty() => {
            Some((clip.start, clip.end(), content.as_str()))
        }
        _ => None,
    })
}

fn srt_clock(ms: i64) -> String {
    let (h, rest) = (ms / 3_600_000, ms % 3_600_000);
    let (m, rest) = (rest / 60_000, rest % 60_000);
    let (s, millis) = (rest / 1000, rest % 1000);
    format!("{h:02}:{m:02}:{s:02},{millis:03}")
}

/// `time` to the nearest millisecond (halves up). Both edges of a cue round the same way, so a cue
/// that starts where the previous one ends gets the same millisecond and the two never overlap.
fn nearest_ms(time: Time) -> i64 {
    (time.flicks() + FLICKS_PER_MS / 2).div_euclid(FLICKS_PER_MS)
}

/// SubRip of every caption of `track` in order, numbered from 1: both edges rounded to the nearest
/// millisecond (touching captions stay touching), line breaks kept, CRLF line endings, UTF-8
/// without BOM. Blank captions are skipped; hidden or locked does not matter.
pub fn write_srt(track: &Track) -> String {
    let mut out = String::new();
    for (index, (start, end, content)) in track_captions(track).enumerate() {
        let start_ms = nearest_ms(start);
        let end_ms = nearest_ms(end).max(start_ms + 1);
        let content = content.trim().replace("\r\n", "\n").replace('\n', "\r\n");
        out.push_str(&format!(
            "{}\r\n{} --> {}\r\n{content}\r\n\r\n",
            index + 1,
            srt_clock(start_ms),
            srt_clock(end_ms),
        ));
    }
    out
}

/// One caption per line (inner line breaks become spaces), LF line endings.
pub fn write_txt(track: &Track) -> String {
    let mut out = String::new();
    for (_, _, content) in track_captions(track) {
        let words: Vec<&str> = content.split_whitespace().collect();
        out.push_str(&words.join(" "));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests;
