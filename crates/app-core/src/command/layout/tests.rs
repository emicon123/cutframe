use super::*;
use crate::command::test_support::*;
use crate::props::{Easing, Keyframe};

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

fn visual(p: &Project, id: ClipId) -> &VisualProps {
    clip(p, id).visual.as_ref().unwrap()
}

/// Main: the 1920x1080 video; overlay: the 4032x3024 photo, both at 0..4 s.
fn two() -> (Project, ClipId, ClipId) {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let i = p.push_clip(OVERLAY, image(&p, 0.0, 4.0));
    (p, v, i)
}

#[test]
fn side_by_side_puts_the_main_track_left_and_crops_to_the_cell() {
    let (mut p, v, i) = two();
    // Keyframes on position are replaced by the static cell centre.
    p.tracks[MAIN].clips[0]
        .visual
        .as_mut()
        .unwrap()
        .position
        .keyframes = vec![
        Keyframe {
            time: t(0.0),
            value: Vec2::ZERO,
            easing: Easing::Linear,
        },
        Keyframe {
            time: t(1.0),
            value: Vec2 { x: 0.3, y: 0.0 },
            easing: Easing::Linear,
        },
    ];
    // The overlay is passed first: the order comes from the tracks.
    let after = assert_reversible(
        &mut ApplySplitLayout::new(vec![i, v], SplitLayout::SideBySide),
        &p,
    );
    let left = visual(&after, v);
    assert!(left.position.keyframes.is_empty());
    assert!(close(left.position.value.x, -0.25) && close(left.position.value.y, 0.0));
    // 16:9 into a 960x1080 cell (8:9): keep half of the width.
    let crop = left.crop.value;
    assert!(close(crop.left, 0.25) && close(crop.right, 0.25) && crop.top == 0.0);
    // The 960x1080 visible part fits the canvas at height 1080 already: scale 1.
    assert!(close(left.scale.value.x, 1.0) && close(left.scale.value.y, 1.0));

    let right = visual(&after, i);
    assert!(close(right.position.value.x, 0.25));
    // 4:3 into 8:9: cut the width to 2/3.
    let keep = (8.0 / 9.0) / (4.0 / 3.0);
    assert!(close(right.crop.value.left, (1.0 - keep) / 2.0));
    assert!(close(right.scale.value.x, 1.0));
    assert_eq!(right.fit, FitMode::Fit);
}

#[test]
fn top_bottom_crops_vertically_and_scales_up() {
    let (p, v, i) = two();
    let after = assert_reversible(
        &mut ApplySplitLayout::new(vec![v, i], SplitLayout::TopBottom),
        &p,
    );
    let top = visual(&after, v);
    assert!(close(top.position.value.y, -0.25));
    // 16:9 into 1920x540 (32:9): keep half the height; 1920x540 fits the canvas at width 1920.
    assert!(close(top.crop.value.top, 0.25) && close(top.crop.value.bottom, 0.25));
    assert!(close(top.scale.value.x, 1.0));
}

#[test]
fn colour_cards_scale_to_the_cell() {
    let mut p = empty();
    let a = p.push_clip(MAIN, color(0.0, 2.0));
    let b = p.push_clip(OVERLAY, color(0.0, 2.0));
    let after = assert_reversible(
        &mut ApplySplitLayout::new(vec![a, b], SplitLayout::TopBottom),
        &p,
    );
    let card = visual(&after, b);
    assert!(close(card.scale.value.x, 1.0) && close(card.scale.value.y, 0.5));
    assert_eq!(card.crop.value, CropInsets::default());
}

#[test]
fn the_clip_count_must_match_the_layout() {
    let (p, v, i) = two();
    assert_eq!(
        try_apply(&p, ApplySplitLayout::new(vec![v, i], SplitLayout::Grid)),
        Err(CommandError::InvalidValue)
    );
    assert_eq!(
        try_apply(
            &p,
            ApplySplitLayout::new(vec![v, v], SplitLayout::SideBySide)
        ),
        Err(CommandError::InvalidValue)
    );
    assert_eq!(
        try_apply(&p, ApplySplitLayout::new(vec![], SplitLayout::SideBySide)),
        Err(CommandError::NothingToEdit)
    );
}

#[test]
fn sound_only_clips_and_locked_tracks_fail() {
    let mut p = empty();
    let v = p.push_clip(MAIN, video(&p, 0.0, 4.0, 0.0));
    let s = p.push_clip(AUDIO, sound(&p, 0.0, 3.0, 0.0));
    assert_eq!(
        try_apply(
            &p,
            ApplySplitLayout::new(vec![v, s], SplitLayout::SideBySide)
        ),
        Err(CommandError::PropertyNotApplicable)
    );
    let (mut p, v, i) = two();
    p.tracks[OVERLAY].locked = true;
    assert!(matches!(
        try_apply(
            &p,
            ApplySplitLayout::new(vec![v, i], SplitLayout::SideBySide)
        ),
        Err(CommandError::TrackLocked(_))
    ));
}

#[test]
fn every_layout_has_cells_inside_the_canvas() {
    for layout in SplitLayout::ALL {
        let cells = layout.cells();
        assert!((2..=4).contains(&cells.len()));
        let area: f32 = cells.iter().map(|c| c.w * c.h).sum();
        assert!(close(area, 1.0), "{layout:?} covers the canvas");
        for c in cells {
            assert!(c.x >= 0.0 && c.y >= 0.0 && c.x + c.w <= 1.0 + 1e-6 && c.y + c.h <= 1.0 + 1e-6);
        }
    }
}
