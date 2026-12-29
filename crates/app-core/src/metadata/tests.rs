use proptest::prelude::*;

use super::*;

fn chapter(seconds: f64, title: &str) -> Chapter {
    Chapter {
        start: Time((seconds * FLICKS_PER_SECOND as f64) as i64),
        title: title.to_owned(),
    }
}

fn set(patch: MetadataPatch) -> Result<ProjectMetadata, MetadataError> {
    ProjectMetadata::default().patched(patch)
}

fn with_chapters(chapters: Vec<Chapter>) -> Result<ProjectMetadata, MetadataError> {
    set(MetadataPatch {
        chapters: Some(chapters),
        ..Default::default()
    })
}

fn full() -> ProjectMetadata {
    set(MetadataPatch {
        title: Some("  Wyprawa \n w góry ".into()),
        description: Some("\r\nPierwszy dzień.\r\n\r\nDrugi dzień.\n ".into()),
        hashtags: Some(
            ["#Góry", "góry", " two words ", "#", "co-op", "a_b"]
                .map(String::from)
                .to_vec(),
        ),
        chapters: Some(vec![
            chapter(3725.0, "Szczyt"),
            chapter(0.0, "Start"),
            chapter(65.9, " W \t drodze "),
        ]),
    })
    .unwrap()
}

#[test]
fn texts_are_tidied() {
    let all = full();
    assert_eq!(all.title, "Wyprawa w góry");
    assert_eq!(all.description, "Pierwszy dzień.\n\nDrugi dzień.");
    assert_eq!(all.hashtags, ["Góry", "twowords", "coop", "a_b"]);
    let titles: Vec<&str> = all.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Start", "W drodze", "Szczyt"]);
    assert!(all.is_tidy());
}

#[test]
fn a_patch_keeps_the_fields_it_does_not_name() {
    let before = full();
    let patch = MetadataPatch {
        title: Some(String::new()),
        ..Default::default()
    };
    let after = before.patched(patch).unwrap();
    assert_eq!(after.title, "");
    assert_eq!(after.chapters, before.chapters);
    assert_eq!(after.description, before.description);
    assert_eq!(before.patched(MetadataPatch::default()), Ok(before));
}

#[test]
fn the_upload_text_has_the_chapters_and_hashtags() {
    assert_eq!(
        full().upload_text(),
        "Pierwszy dzień.\n\nDrugi dzień.\n\n\
         00:00 Start\n01:05 W drodze\n1:02:05 Szczyt\n\n\
         #Góry #twowords #coop #a_b"
    );
    let only_chapters = with_chapters(vec![chapter(0.0, "A")]).unwrap();
    assert_eq!(only_chapters.upload_text(), "00:00 A");
    assert_eq!(ProjectMetadata::default().upload_text(), "");
}

#[test]
fn limits_count_characters() {
    let title = |n| MetadataPatch {
        title: Some("ż".repeat(n)),
        ..Default::default()
    };
    assert!(set(title(MAX_TITLE_CHARS)).is_ok());
    assert_eq!(
        set(title(MAX_TITLE_CHARS + 1)),
        Err(MetadataError::TitleTooLong)
    );
    let description = |n| MetadataPatch {
        description: Some("ż".repeat(n)),
        ..Default::default()
    };
    assert!(set(description(MAX_DESCRIPTION_CHARS)).is_ok());
    assert_eq!(
        set(description(MAX_DESCRIPTION_CHARS + 1)),
        Err(MetadataError::DescriptionTooLong)
    );
    let tags = |n: usize| MetadataPatch {
        hashtags: Some((0..n).map(|i| format!("t{i}")).collect()),
        ..Default::default()
    };
    assert!(set(tags(MAX_HASHTAGS)).is_ok());
    assert_eq!(
        set(tags(MAX_HASHTAGS + 1)),
        Err(MetadataError::TooManyHashtags)
    );
    let chapters = |n: usize| (0..n).map(|i| chapter(i as f64, "c")).collect();
    assert!(with_chapters(chapters(MAX_CHAPTERS)).is_ok());
    assert_eq!(
        with_chapters(chapters(MAX_CHAPTERS + 1)),
        Err(MetadataError::TooManyChapters)
    );
}

#[test]
fn bad_chapters_are_refused() {
    let refused = |chapters| with_chapters(chapters).unwrap_err();
    assert_eq!(
        refused(vec![chapter(-0.5, "a")]),
        MetadataError::ChapterOutOfRange
    );
    assert_eq!(
        refused(vec![chapter(61.0, " \n")]),
        MetadataError::EmptyChapterTitle("01:01".into())
    );
    assert_eq!(
        refused(vec![chapter(0.0, &"x".repeat(MAX_TITLE_CHARS + 1))]),
        MetadataError::ChapterTitleTooLong("00:00".into())
    );
    // Both would read 00:12.
    assert_eq!(
        refused(vec![chapter(12.9, "a"), chapter(12.0, "b")]),
        MetadataError::DuplicateChapter("00:12".into())
    );
}

#[test]
fn issues_follow_the_rules_of_youtube() {
    use MetadataIssue::*;
    let issues = |starts: &[f64], duration: i64| {
        with_chapters(starts.iter().map(|&s| chapter(s, "c")).collect())
            .unwrap()
            .issues(Time::from_seconds(duration))
    };
    assert_eq!(issues(&[], 0), []);
    assert_eq!(issues(&[0.0, 10.0, 20.0], 30), []);
    assert_eq!(issues(&[0.0, 10.0], 30), [TooFewChapters]);
    assert_eq!(issues(&[1.0, 11.0, 21.0], 40), [FirstChapterNotAtZero]);
    assert_eq!(issues(&[0.0, 9.0, 20.0], 40), [ChapterTooShort]);
    assert_eq!(issues(&[0.0, 10.0, 20.0], 29), [ChapterTooShort]);
    assert_eq!(issues(&[0.0, 10.0, 20.0], 20), [ChapterAfterEnd]);

    let texts = |title: &str, description: String| {
        let patch = MetadataPatch {
            title: Some(title.into()),
            description: Some(description),
            hashtags: Some(vec!["tag".into()]),
            ..Default::default()
        };
        set(patch).unwrap().issues(Time::ZERO)
    };
    assert_eq!(texts("a < b", String::new()), [AngleBrackets]);
    assert_eq!(texts("a", "x -> y".into()), [AngleBrackets]);
    assert_eq!(
        texts("a", "x".repeat(MAX_DESCRIPTION_CHARS)),
        [UploadTextTooLong]
    );
}

proptest! {
    /// Whatever is typed, what is stored is stable: tidying it again changes nothing.
    #[test]
    fn tidying_is_idempotent(
        title in ".{0,60}",
        description in "(?s).{0,200}",
        hashtags in prop::collection::vec(".{0,12}", 0..8),
        chapters in prop::collection::vec((0i64..4_000_000_000_000, ".{0,20}"), 0..6),
    ) {
        let patch = MetadataPatch {
            title: Some(title),
            description: Some(description),
            hashtags: Some(hashtags),
            chapters: Some(
                chapters
                    .into_iter()
                    .map(|(start, title)| Chapter { start: Time(start), title })
                    .collect(),
            ),
        };
        if let Ok(stored) = set(patch) {
            prop_assert!(stored.is_tidy());
        }
    }
}
