//! The project follows its first footage, and the notice when footage does not suit it (design
//! `project-lifecycle.md` §12).

use app_core::command::{
    AddClips, NewClipSource, Placement, SetCanvasBackground, SetProjectSettings, SplitClips,
};
use app_core::media::samples;
use app_core::{CanvasBackground, MediaAsset, ProjectSettings, Rational, Rgba8};

use super::*;

const F24: FrameRate = FrameRate::FPS_24;
const F25: FrameRate = FrameRate::FPS_25;
const F30: FrameRate = FrameRate::FPS_30;

fn video(seed: u8, rate: FrameRate) -> MediaAsset {
    let mut asset = samples::video(seed);
    asset.info.video.as_mut().unwrap().frame_rate =
        Some(Rational::new(rate.num().into(), rate.den().into()).unwrap());
    asset
}

/// A new project (30 fps) with a 25, a 24 and a 30 fps video and a photo.
fn project() -> Project {
    let mut project = Project::new("Rates");
    project.media = vec![
        video(1, F25),
        video(2, F24),
        video(3, F30),
        samples::image(4),
    ];
    project
}

const PAL: usize = 0;
const FILM: usize = 1;
const FULL: usize = 2;
const PHOTO: usize = 3;

fn app() -> AppState {
    AppState::for_tests(project())
}

type Notice = Option<FrameRateNotice>;

/// Appends media as `add_clips` does and gives the notice.
fn add(state: &AppState, media: &[usize]) -> Notice {
    let ids: Vec<_> = media
        .iter()
        .map(|&i| state.snapshot().media[i].id)
        .collect();
    let applied = state
        .apply_adding(|_| {
            let sources = ids.iter().map(|&media| NewClipSource::Media { media });
            let add = AddClips::new(sources.collect(), Placement::Append);
            Ok((Box::new(add), ()))
        })
        .expect("add");
    assert_eq!(
        applied.result.1.is_some(),
        applied.notice.is_some_and(|n| n.matched)
    );
    applied.notice
}

fn edit(
    state: &AppState,
    edit: impl FnOnce(&mut Document) -> Result<Option<()>, CommandError>,
) -> Notice {
    let applied = state.apply(|session| session.edit(edit).map_err(IpcError::from));
    applied.expect("edit").expect("a change").notice
}

fn undo(state: &AppState) -> Notice {
    edit(state, |doc| Ok(doc.undo().then_some(())))
}

fn set(state: &AppState, change: impl FnOnce(&mut ProjectSettings)) -> Notice {
    let mut settings = state.snapshot().settings;
    change(&mut settings);
    edit(state, |doc| {
        doc.execute(Box::new(SetProjectSettings::new(settings)))
            .map(Some)
    })
}

fn rate(state: &AppState) -> FrameRate {
    state.snapshot().settings.frame_rate
}

fn notice(state: &AppState, matched: bool, footage_rate: Option<FrameRate>) -> Notice {
    Some(FrameRateNotice {
        project: state.snapshot().id,
        project_rate: rate(state),
        matched,
        footage_rate,
    })
}

#[test]
fn a_match_is_undone_with_the_clip_and_does_not_come_back() {
    let state = app();
    let matched = add(&state, &[PAL]);
    assert_eq!(rate(&state), F25);
    assert_eq!(matched, notice(&state, true, None));

    assert_eq!(undo(&state), None);
    assert_eq!(rate(&state), F30);
    assert_eq!(state.snapshot().clips().count(), 0);

    // The user took the match back, so the same clip asks now.
    let asked = add(&state, &[PAL]);
    assert_eq!(rate(&state), F30);
    assert_eq!(asked, notice(&state, false, Some(F25)));
}

#[test]
fn redoing_a_match_says_nothing() {
    let state = app();
    add(&state, &[PAL]);
    undo(&state);
    assert_eq!(edit(&state, |doc| Ok(doc.redo().then_some(()))), None);
    assert_eq!(rate(&state), F25);
}

#[test]
fn a_match_of_several_files_also_names_the_rate_that_does_not_suit() {
    let state = app();
    let both = add(&state, &[FILM, PAL, PAL]);
    assert_eq!(rate(&state), F25);
    assert_eq!(both, notice(&state, true, Some(F24)));
    assert_eq!(add(&state, &[FILM]), None, "known by now");
}

#[test]
fn each_rate_is_noticed_once() {
    let state = app();
    assert_eq!(add(&state, &[PHOTO]), None);
    let first = add(&state, &[PAL]);
    assert_eq!(first, notice(&state, false, Some(F25)));
    assert_eq!(add(&state, &[PAL]), None);
    assert_eq!(add(&state, &[FULL]), None, "suits");
    let second = add(&state, &[FILM]);
    assert_eq!(second, notice(&state, false, Some(F24)));

    // Once the timeline is empty again the project still keeps its rate.
    while state.snapshot().clips().next().is_some() {
        assert_eq!(undo(&state), None);
    }
    assert_eq!(add(&state, &[PAL]), None);
    assert_eq!(rate(&state), F30);
}

#[test]
fn opening_splitting_undoing_and_changing_the_rate_say_nothing() {
    let state = app();
    add(&state, &[PHOTO]);
    add(&state, &[PAL]);
    let file = Project::clone(&state.snapshot());

    state.test_replace(file, None, CURRENT_SCHEMA_VERSION);
    assert_eq!(add(&state, &[PAL]), None, "the file had such footage");
    let pal = state.snapshot().clips().last().unwrap().clone();
    let split = edit(&state, |doc| {
        let at = pal.start + Time::from_seconds(1);
        doc.execute(Box::new(SplitClips::new(vec![pal.id], at)))
            .map(Some)
    });
    assert_eq!(split, None);
    assert_eq!(undo(&state), None);

    // The user decides: what does not suit the new rate is known.
    assert_eq!(set(&state, |s| s.frame_rate = F24), None);
    assert_eq!(undo(&state), None);
    let film = add(&state, &[FILM]);
    assert_eq!(film, notice(&state, false, Some(F24)));
}

#[test]
fn a_notice_waits_for_the_end_of_a_gesture() {
    let state = app();
    add(&state, &[PHOTO]);
    let media = state.snapshot().media[PAL].id;
    let step = |phase| {
        edit(&state, |doc| {
            let source = NewClipSource::Media { media };
            let add = AddClips::new(vec![source], Placement::Append);
            doc.edit(phase, Box::new(add)).map(Some)
        })
    };
    assert_eq!(step(app_core::EditPhase::Update), None);
    let committed = step(app_core::EditPhase::Commit);
    assert_eq!(committed, notice(&state, false, Some(F25)));
}

/// Whether the first 25 fps video sets the rate of the empty timeline after `prepare`.
fn matches_after(prepare: impl FnOnce(&AppState)) -> bool {
    let state = app();
    prepare(&state);
    assert_eq!(state.snapshot().clips().count(), 0);
    add(&state, &[PAL]).is_some_and(|notice| notice.matched)
}

#[test]
fn the_rate_stays_open_until_somebody_chooses_it() {
    assert!(matches_after(|_| {}));
    assert!(matches_after(|state| {
        set(state, |s| (s.width, s.height) = (1080, 1920));
    }));
    assert!(matches_after(|state| {
        let color = Rgba8::rgb(1, 2, 3);
        edit(state, |doc| {
            let background = CanvasBackground::Color { color };
            doc.execute(Box::new(SetCanvasBackground::new(background)))
                .map(Some)
        });
    }));

    assert!(!matches_after(|state| {
        set(state, |s| s.frame_rate = F24);
    }));
    assert!(
        !matches_after(|state| {
            set(state, |s| s.frame_rate = F24);
            undo(state);
        }),
        "undo does not open it again"
    );
    assert!(!matches_after(AppState::keep_frame_rate));
    assert!(
        !matches_after(|state| state.test_replace(project(), None, CURRENT_SCHEMA_VERSION)),
        "an opened project"
    );
    assert!(
        !matches_after(|state| {
            state.test_replace_restored(project(), None, CURRENT_SCHEMA_VERSION);
        }),
        "a restored project"
    );
    assert!(
        !matches_after(|state| {
            add(state, &[PHOTO, PAL]);
            undo(state);
        }),
        "a match that was undone"
    );
    assert!(
        !matches_after(|state| {
            add(state, &[PHOTO]);
            add(state, &[PAL]);
            undo(state);
            undo(state);
        }),
        "a notice that was shown"
    );
}

#[test]
fn a_new_project_is_open_only_without_a_chosen_rate() {
    for open in [true, false] {
        let state = app();
        state.keep_frame_rate();
        state.publish_replaced(|session| {
            session.replace_new(project(), None, CURRENT_SCHEMA_VERSION, open);
        });
        let notice = add(&state, &[PAL]).expect("a notice");
        assert_eq!(notice.matched, open);
    }
}

#[test]
fn the_state_names_the_rate_most_of_the_footage_has() {
    let state = app();
    let mismatch = || state.project_state().project.frame_rate_mismatch;
    add(&state, &[FULL]);
    add(&state, &[PAL]);
    assert_eq!(mismatch(), None, "half of it");
    add(&state, &[PAL]);
    assert_eq!(mismatch(), Some(F25));
    set(&state, |s| s.frame_rate = F25);
    assert_eq!(mismatch(), None);
}
