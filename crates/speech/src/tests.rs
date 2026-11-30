use super::*;

const CS: i64 = FLICKS_PER_CENTISECOND;

fn token(text: &[u8], cs: i64) -> Token {
    Token {
        bytes: text.to_vec(),
        special: false,
        start: Time(cs * CS),
    }
}

fn special(cs: i64) -> Token {
    Token {
        bytes: b"[_TT_150]".to_vec(),
        special: true,
        start: Time(cs * CS),
    }
}

fn words(list: &[TimedWord]) -> Vec<(&str, i64, i64)> {
    list.iter()
        .map(|w| (w.text.as_str(), w.start.flicks() / CS, w.end.flicks() / CS))
        .collect()
}

#[test]
fn words_start_at_leading_spaces_and_end_at_the_next_word() {
    let tokens = [
        special(0),
        token(b" Dzi", 10),
        token(b"siaj", 20),
        token(b" po", 50),
        token(b"ka", 60),
        token(b"\xc5", 70),
        token(b"\xbc\xc4\x99", 75),
        token(b",", 90),
        special(100),
        token(b" wam!", 110),
    ];
    assert_eq!(
        words(&group_tokens(&tokens, Time(200 * CS))),
        [
            ("Dzisiaj", 10, 50),
            ("pokażę,", 50, 110),
            ("wam!", 110, 200)
        ]
    );
}

#[test]
fn a_segment_may_start_without_a_space_and_times_never_go_back() {
    let tokens = [token(b"Tak", 30), token(b" nie", 20), token(b"  ", 40)];
    assert_eq!(
        words(&group_tokens(&tokens, Time(10 * CS))),
        [("Tak", 30, 30), ("nie", 30, 40)]
    );
    assert!(group_tokens(&[special(0)], Time(100)).is_empty());
}

#[test]
fn the_model_table_matches_the_adr() {
    assert_eq!(ModelKind::Fast.file().bytes, 264_464_607);
    assert_eq!(ModelKind::Accurate.file().bytes, 574_041_195);
    for model in MODELS {
        assert!(model.url.contains(MODEL_REPO_COMMIT));
        assert!(model.url.ends_with(model.file));
        assert_eq!(model.sha256.len(), 64);
    }
}

#[test]
fn languages_are_whisper_codes() {
    assert!(language_known("pl") && language_known("en") && language_known("uk"));
    assert!(!language_known("xx") && !language_known("") && !language_known("PL"));
    assert!(!language_known("auto"));
}
