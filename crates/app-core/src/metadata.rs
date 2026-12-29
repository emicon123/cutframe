//! The YouTube texts of a project: title, description, hashtags and chapters (F4.20, schema v27,
//! design `mcp-server.md` §6.3). Cutframe stores them and lays them out for the upload form; it
//! never writes them itself.

use std::collections::HashSet;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::time::{FLICKS_PER_SECOND, MAX_IPC_FLICKS, Time};

/// Most characters of a title, of a chapter title and of a description: YouTube's own limits
/// (it states none for chapter titles).
pub const MAX_TITLE_CHARS: usize = 100;
pub const MAX_DESCRIPTION_CHARS: usize = 5000;
/// With more hashtags than this YouTube ignores all of them.
pub const MAX_HASHTAGS: usize = 60;
pub const MAX_CHAPTERS: usize = 100;
/// YouTube shows chapters only when there are this many, each at least this long.
const MIN_CHAPTERS: usize = 3;
const MIN_CHAPTER_SECONDS: i64 = 10;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectMetadata {
    pub title: String,
    pub description: String,
    /// Without the leading `#`.
    pub hashtags: Vec<String>,
    /// By start; no two in the same second, which is all a YouTube timestamp can say.
    pub chapters: Vec<Chapter>,
}

/// A chapter of the finished video. It is text, not a marker: it does not move with the clips.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Chapter {
    pub start: Time,
    pub title: String,
}

impl Chapter {
    /// The timestamp: `00:00`, or `1:00:00` from an hour on.
    pub fn timestamp(&self) -> String {
        let seconds = whole_seconds(self.start);
        let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
        if hours > 0 {
            format!("{hours}:{minutes:02}:{seconds:02}")
        } else {
            format!("{minutes:02}:{seconds:02}")
        }
    }
}

/// New values for some of the fields; `None` keeps what is there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase", default)]
pub struct MetadataPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub hashtags: Option<Vec<String>>,
    pub chapters: Option<Vec<Chapter>>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MetadataError {
    #[error("the title is longer than {MAX_TITLE_CHARS} characters")]
    TitleTooLong,
    #[error("the description is longer than {MAX_DESCRIPTION_CHARS} characters")]
    DescriptionTooLong,
    #[error("there are more than {MAX_HASHTAGS} hashtags")]
    TooManyHashtags,
    #[error("there are more than {MAX_CHAPTERS} chapters")]
    TooManyChapters,
    #[error("the chapter at {0} has no title")]
    EmptyChapterTitle(String),
    #[error("the title of the chapter at {0} is longer than {MAX_TITLE_CHARS} characters")]
    ChapterTitleTooLong(String),
    #[error("a chapter starts before 0 or after the largest supported time")]
    ChapterOutOfRange,
    #[error("two chapters start at {0}")]
    DuplicateChapter(String),
}

/// Why YouTube would refuse the texts or not show the chapters. Never blocks an edit: a list of
/// chapters is written one by one, and the video may still change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum MetadataIssue {
    /// `<` or `>` in the title or the text to upload.
    AngleBrackets,
    /// Description, chapters and hashtags together are over the limit of a description.
    UploadTextTooLong,
    TooFewChapters,
    FirstChapterNotAtZero,
    ChapterTooShort,
    ChapterAfterEnd,
}

impl MetadataIssue {
    /// For the AI client; the UI has its own translations.
    pub fn explanation(self) -> &'static str {
        match self {
            Self::AngleBrackets => "YouTube does not accept < or > in the title or description",
            Self::UploadTextTooLong => {
                "the description with its chapters and hashtags is longer than YouTube's 5000 characters"
            }
            Self::TooFewChapters => "YouTube shows chapters only when there are at least 3",
            Self::FirstChapterNotAtZero => {
                "YouTube shows chapters only when the first one starts at 0"
            }
            Self::ChapterTooShort => "YouTube needs every chapter to be at least 10 seconds long",
            Self::ChapterAfterEnd => "a chapter starts after the end of the video",
        }
    }
}

fn whole_seconds(time: Time) -> i64 {
    time.flicks().div_euclid(FLICKS_PER_SECOND)
}

/// One line: every run of white space becomes a space.
fn one_line(text: &str) -> String {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|word| word.chars().filter(|c| !c.is_control()).collect())
        .filter(|word: &String| !word.is_empty())
        .collect();
    words.join(" ")
}

fn too_long(text: &str, limit: usize) -> bool {
    text.chars().count() > limit
}

/// `#Two words!` → `Twowords`: a hashtag ends at white space and at punctuation.
fn hashtag(text: &str) -> String {
    let keep = |c: &char| {
        !(c.is_whitespace() || c.is_control() || (c.is_ascii_punctuation() && *c != '_'))
    };
    text.chars().filter(keep).collect()
}

impl ProjectMetadata {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// With the values of `patch`, tidied: trimmed, hashtags without `#`, spaces and repeats,
    /// chapters in time order.
    pub fn patched(&self, patch: MetadataPatch) -> Result<Self, MetadataError> {
        Self {
            title: patch.title.unwrap_or_else(|| self.title.clone()),
            description: patch
                .description
                .unwrap_or_else(|| self.description.clone()),
            hashtags: patch.hashtags.unwrap_or_else(|| self.hashtags.clone()),
            chapters: patch.chapters.unwrap_or_else(|| self.chapters.clone()),
        }
        .tidied()
    }

    fn tidied(self) -> Result<Self, MetadataError> {
        let title = one_line(&self.title);
        if too_long(&title, MAX_TITLE_CHARS) {
            return Err(MetadataError::TitleTooLong);
        }
        let description: String = self
            .description
            .replace("\r\n", "\n")
            .chars()
            .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
            .collect();
        let description = description.trim().to_owned();
        if too_long(&description, MAX_DESCRIPTION_CHARS) {
            return Err(MetadataError::DescriptionTooLong);
        }

        let mut seen = HashSet::new();
        let hashtags: Vec<String> = self
            .hashtags
            .iter()
            .map(|tag| hashtag(tag))
            .filter(|tag| !tag.is_empty() && seen.insert(tag.to_lowercase()))
            .collect();
        if hashtags.len() > MAX_HASHTAGS {
            return Err(MetadataError::TooManyHashtags);
        }

        let mut chapters = self.chapters;
        if chapters.len() > MAX_CHAPTERS {
            return Err(MetadataError::TooManyChapters);
        }
        chapters.sort_by_key(|chapter| chapter.start);
        for chapter in &mut chapters {
            if !(Time::ZERO..=Time(MAX_IPC_FLICKS)).contains(&chapter.start) {
                return Err(MetadataError::ChapterOutOfRange);
            }
            chapter.title = one_line(&chapter.title);
            if chapter.title.is_empty() {
                return Err(MetadataError::EmptyChapterTitle(chapter.timestamp()));
            }
            if too_long(&chapter.title, MAX_TITLE_CHARS) {
                return Err(MetadataError::ChapterTitleTooLong(chapter.timestamp()));
            }
        }
        let same = |pair: &&[Chapter]| whole_seconds(pair[0].start) == whole_seconds(pair[1].start);
        if let Some(pair) = chapters.windows(2).find(same) {
            return Err(MetadataError::DuplicateChapter(pair[0].timestamp()));
        }
        Ok(Self {
            title,
            description,
            hashtags,
            chapters,
        })
    }

    /// Whether these are values [`Self::patched`] makes: what a project file must hold.
    pub(crate) fn is_tidy(&self) -> bool {
        self.clone().tidied().as_ref() == Ok(self)
    }

    /// What goes into YouTube's description field: the description, the chapters one per line and
    /// the hashtags, with an empty line between them.
    pub fn upload_text(&self) -> String {
        let mut chapters = String::new();
        for chapter in &self.chapters {
            // Writing to a string never fails.
            let _ = writeln!(chapters, "{} {}", chapter.timestamp(), chapter.title);
        }
        let hashtags: Vec<String> = self.hashtags.iter().map(|tag| format!("#{tag}")).collect();
        [
            self.description.as_str(),
            chapters.trim_end(),
            &hashtags.join(" "),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
    }

    /// What YouTube would object to in a video of `duration`.
    pub fn issues(&self, duration: Time) -> Vec<MetadataIssue> {
        let text = self.upload_text();
        let starts: Vec<i64> = self
            .chapters
            .iter()
            .map(|c| whole_seconds(c.start))
            .collect();
        let end = whole_seconds(duration);
        let after_end = self.chapters.iter().any(|c| c.start >= duration);
        let short = |(from, to): (&i64, &i64)| to - from < MIN_CHAPTER_SECONDS;
        // A last chapter after the end has its own issue.
        let last_short = !after_end && starts.last().is_some_and(|last| short((last, &end)));
        let any = !starts.is_empty();
        [
            (
                self.title.contains(['<', '>']) || text.contains(['<', '>']),
                MetadataIssue::AngleBrackets,
            ),
            (
                too_long(&text, MAX_DESCRIPTION_CHARS),
                MetadataIssue::UploadTextTooLong,
            ),
            (
                any && starts.len() < MIN_CHAPTERS,
                MetadataIssue::TooFewChapters,
            ),
            (
                starts.first().is_some_and(|&first| first != 0),
                MetadataIssue::FirstChapterNotAtZero,
            ),
            (
                last_short || starts.iter().zip(starts.iter().skip(1)).any(short),
                MetadataIssue::ChapterTooShort,
            ),
            (any && after_end, MetadataIssue::ChapterAfterEnd),
        ]
        .into_iter()
        .filter_map(|(found, issue)| found.then_some(issue))
        .collect()
    }
}

#[cfg(test)]
mod tests;
