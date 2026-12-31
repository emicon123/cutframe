use proptest::prelude::*;

use super::*;
use crate::command::test_support::*;
use crate::command::{RelinkMedia, RemoveMedia};
use crate::media::samples;
use crate::time::Time;
use crate::{Document, ValidationError};

fn file(n: u8) -> MediaAsset {
    let mut asset = samples::video(n);
    asset.id = MediaId::new();
    asset
}

fn upscale(p: &Project, enhanced: &MediaAsset) -> Upscale {
    Upscale {
        id: UpscaleId::new(),
        media: p.media[0].id,
        source_hash: p.media[0].fingerprint.hash.clone(),
        enhanced: enhanced.id,
        start: Time::ZERO,
        end: Time::from_seconds(3),
        picture: (1920, 1080),
        output: (3840, 2160),
    }
}

fn shown(p: &Project, clip: ClipId) -> Option<UpscaleId> {
    p.upscale_of(p.clip(clip).unwrap().1).map(|u| u.id)
}

/// Two clips of one video, the first of them upscaled.
fn upscaled() -> (Project, [ClipId; 2], Upscale) {
    let mut p = empty();
    let clips = [0.0, 3.0].map(|at| {
        let clip = video(&p, at, 3.0, 0.0);
        p.push_clip(MAIN, clip)
    });
    let enhanced = file(40);
    let made = upscale(&p, &enhanced);
    let command = &mut ApplyUpscale::new(clips[0], made.clone(), enhanced);
    let after = assert_reversible(command, &p);
    (after, clips, made)
}

#[test]
fn an_upscale_brings_its_file_and_is_shown() {
    let (p, clips, made) = upscaled();
    assert_eq!(shown(&p, clips[0]), Some(made.id));
    assert_eq!(shown(&p, clips[1]), None);
    assert!(p.is_patch(made.enhanced), "hidden like a patch");
    let used = |from, to| p.media_in(Time::from_seconds(from), Time::from_seconds(to));
    assert_eq!(
        used(0, 1),
        [made.media, made.enhanced],
        "an export needs it"
    );
}

#[test]
fn a_clip_is_offered_what_it_shows_or_the_newest() {
    let (p, clips, first) = upscaled();
    let offer = |p: &Project, clip| {
        let found = p.upscale_for(p.clip(clip).unwrap().1);
        found.map(|(u, on)| (u.id, on))
    };
    assert_eq!(offer(&p, clips[1]), Some((first.id, false)));
    let enhanced = file(41);
    let second = upscale(&p, &enhanced);
    let command = &mut ApplyUpscale::new(clips[1], second.clone(), enhanced);
    let p = assert_reversible(command, &p);
    assert_eq!(offer(&p, clips[0]), Some((first.id, true)));
    assert_eq!(offer(&p, clips[1]), Some((second.id, true)));
    let off = assert_reversible(&mut ShowUpscale::new(clips[0], first.id, false), &p);
    assert_eq!(offer(&off, clips[0]), Some((second.id, false)));
    // Worked on elsewhere in the video.
    let mut apart = off.clone();
    for upscale in &mut apart.upscales {
        upscale.start = Time::from_seconds(5);
        upscale.end = Time::from_seconds(6);
    }
    assert_eq!(offer(&apart, clips[0]), None);
}

#[test]
fn the_original_can_be_shown_and_any_clip_can_use_a_stored_one() {
    let (p, clips, made) = upscaled();
    let mut off = ShowUpscale::new(clips[0], made.id, false);
    assert_eq!(off.label(), HistoryLabel::ShowOriginal);
    let p = assert_reversible(&mut off, &p);
    assert_eq!(shown(&p, clips[0]), None);
    let mut on = ShowUpscale::new(clips[1], made.id, true);
    assert_eq!(on.label(), HistoryLabel::Upscale);
    let p = assert_reversible(&mut on, &p);
    assert_eq!(shown(&p, clips[1]), Some(made.id));
    let same = try_apply(&p, ShowUpscale::new(clips[1], made.id, true));
    assert_eq!(same, Err(CommandError::NothingToEdit));
    let unknown = try_apply(&p, ShowUpscale::new(clips[1], UpscaleId::new(), true));
    assert_eq!(unknown, Err(CommandError::InvalidValue));
}

#[test]
fn removing_takes_every_version_of_the_video_and_undo_brings_them_back() {
    let (p, clips, first) = upscaled();
    let enhanced = file(41);
    let second = upscale(&p, &enhanced);
    let command = &mut ApplyUpscale::new(clips[1], second.clone(), enhanced);
    let p = assert_reversible(command, &p);
    let gone = assert_reversible(&mut RemoveUpscales::new(first.media), &p);
    assert!(gone.upscales.is_empty());
    assert!(gone.media_asset(first.enhanced).is_none());
    assert!(gone.media_asset(second.enhanced).is_none());
    assert_eq!(shown(&gone, clips[0]), None, "the id names nothing");
    let again = try_apply(&gone, RemoveUpscales::new(first.media));
    assert_eq!(again, Err(CommandError::NothingToEdit));
}

#[test]
fn locked_tracks_keep_what_they_show() {
    let (mut p, clips, made) = upscaled();
    p.tracks[MAIN].locked = true;
    let locked = Err(CommandError::TrackLocked(p.tracks[MAIN].id));
    let enhanced = file(41);
    let other = upscale(&p, &enhanced);
    assert_eq!(
        try_apply(&p, ApplyUpscale::new(clips[1], other, enhanced)),
        locked
    );
    assert_eq!(
        try_apply(&p, ShowUpscale::new(clips[0], made.id, false)),
        locked
    );
    assert_eq!(try_apply(&p, RemoveUpscales::new(made.media)), locked);
    // Nothing there shows it any more.
    p.tracks[MAIN].clips[0].visual.as_mut().unwrap().upscale = None;
    assert!(try_apply(&p, RemoveUpscales::new(made.media)).is_ok());
}

#[test]
fn the_file_goes_only_with_its_video() {
    let (mut p, _, made) = upscaled();
    assert_eq!(
        try_apply(&p, RemoveMedia::new(vec![made.enhanced])),
        Err(CommandError::MediaInUse(made.enhanced))
    );
    p.tracks[MAIN].clips.clear();
    let after = assert_reversible(&mut RemoveMedia::new(vec![made.media]), &p);
    assert!(after.upscales.is_empty());
    assert!(after.media_asset(made.enhanced).is_none());
}

#[test]
fn another_video_file_does_not_get_the_picture() {
    let (p, clips, _) = upscaled();
    let mut asset = p.media[0].clone();
    asset.fingerprint.hash = "ff".repeat(16);
    let after = assert_reversible(&mut RelinkMedia::new(asset), &p);
    assert_eq!(shown(&after, clips[0]), None);
}

#[test]
fn wrong_upscales_are_refused_and_invalid() {
    let (p, clips, _) = upscaled();
    let asset = file(41);
    let good = upscale(&p, &asset);
    let refused = |change: &dyn Fn(&mut Upscale)| {
        let mut bad = good.clone();
        change(&mut bad);
        let result = try_apply(&p, ApplyUpscale::new(clips[0], bad.clone(), asset.clone()));
        assert_eq!(result, Err(CommandError::InvalidValue));
        let mut project = p.clone();
        project.media.push(asset.clone());
        project.upscales.push(bad.clone());
        let expected = Err(ValidationError::Upscale(bad.id));
        assert_eq!(project.validate(), expected);
    };
    refused(&|u| u.end = u.start);
    refused(&|u| u.output = (3840, 2161));
    refused(&|u| (u.picture, u.output) = ((0, 10), (0, 20)));
    refused(&|u| (u.picture, u.output) = ((1922, 10), (3844, 20)));
    refused(&|u| u.media = p.media[2].id);
    refused(&|u| u.enhanced = MediaId::new());
    refused(&|u| u.id = p.upscales[0].id);
    refused(&|u| u.enhanced = p.upscales[0].enhanced);
}

#[derive(Debug, Clone)]
enum Op {
    Apply(usize),
    Show(usize, usize, bool),
    Remove,
    RemoveMedia,
    Undo,
    Redo,
}

proptest! {
    /// Any order of edits leaves a valid project, and undoing all of them the first one.
    #[test]
    fn random_edits_stay_valid_and_undo(ops in prop::collection::vec(prop_oneof![
        3 => (0usize..2).prop_map(Op::Apply),
        3 => (0usize..2, 0usize..4, any::<bool>()).prop_map(|(c, u, on)| Op::Show(c, u, on)),
        1 => Just(Op::Remove),
        1 => Just(Op::RemoveMedia),
        2 => Just(Op::Undo),
        1 => Just(Op::Redo),
    ], 0..40)) {
        let (start, clips, made) = upscaled();
        let mut doc = Document::new(start.clone());
        for op in ops {
            let project = doc.snapshot();
            // Refused edits are fine: they change nothing.
            let _ = match op {
                Op::Apply(clip) => {
                    let enhanced = file(50);
                    let new = upscale(&project, &enhanced);
                    doc.execute(Box::new(ApplyUpscale::new(clips[clip], new, enhanced)))
                }
                Op::Show(clip, n, on) => {
                    let id = project.upscales.get(n).map_or_else(UpscaleId::new, |u| u.id);
                    doc.execute(Box::new(ShowUpscale::new(clips[clip], id, on)))
                }
                Op::Remove => doc.execute(Box::new(RemoveUpscales::new(made.media))),
                Op::RemoveMedia => {
                    let id = project.media.last().unwrap().id;
                    doc.execute(Box::new(RemoveMedia::new(vec![id])))
                }
                Op::Undo => { doc.undo(); Ok(()) }
                Op::Redo => { doc.redo(); Ok(()) }
            };
            prop_assert_eq!(doc.project().validate(), Ok(()));
        }
        while doc.undo() {}
        prop_assert_eq!(doc.project(), &start);
    }
}
