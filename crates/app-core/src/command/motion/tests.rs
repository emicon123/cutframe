use super::*;
use crate::command::ApplyClipAttributes;
use crate::command::RemoveMedia;
use crate::command::attributes::ClipAttributes;
use crate::command::test_support::{
    AUDIO, MAIN, PushClip, S, assert_reversible, empty, image, link, sound, t, try_apply, video,
};
use crate::media::MediaId;
use crate::model::ClipSource;
use crate::motion::MotionStep;
use crate::props::Keyframe;
use crate::time::Speed;

fn path(media: MediaId, from: f64, seconds: f64) -> MotionPath {
    let frames: Vec<_> = (0..(seconds * 30.0) as i64)
        .map(|k| {
            let dy = if k % 2 == 0 { 0.01 } else { -0.01 };
            let step = MotionStep {
                dy,
                ..MotionStep::default()
            };
            (t(from) + Time(k * S / 30), step)
        })
        .collect();
    MotionPath::new(media, t(from + seconds), &frames).unwrap()
}

fn one_clip(source_in: f64, duration: f64) -> (Project, ClipId) {
    let mut p = empty();
    let clip = video(&p, 0.0, duration, source_in);
    let id = p.push_clip(MAIN, clip);
    (p, id)
}

fn starts(p: &Project, track: usize) -> Vec<f64> {
    p.tracks[track]
        .clips
        .iter()
        .map(|c| c.start.flicks() as f64 / S as f64)
        .collect()
}

#[test]
fn a_clip_is_split_where_the_new_scene_begins_with_its_sound() {
    let (mut p, id) = one_clip(1.0, 4.0);
    let detached = sound(&p, 0.0, 4.0, 1.0);
    let other = p.push_clip(AUDIO, detached);
    link(&mut p, &[id, other]);
    // 2.0 s and 3.5 s of the media are 1.0 s and 2.5 s of the clip; the others lie outside.
    let cuts = [t(0.5), t(1.0), t(2.0), t(3.5), t(5.0)];
    let (mut batch, count) = split_at_scene_cuts(&p, id, &cuts).unwrap();
    assert_eq!(count, 2);
    assert_eq!(batch.label(), HistoryLabel::SplitAtSceneCuts);
    let after = assert_reversible(&mut batch, &p);
    assert_eq!(starts(&after, MAIN), [0.0, 1.0, 2.5]);
    assert_eq!(starts(&after, AUDIO), [0.0, 1.0, 2.5]);
    assert_eq!(after.tracks[MAIN].clips[0].id, id);
}

#[test]
fn speed_and_reverse_find_the_same_cut() {
    for (percent, reverse) in [
        (50, false),
        (200, false),
        (100, true),
        (50, true),
        (175, true),
    ] {
        let (mut p, id) = one_clip(0.0, 2.0);
        let clip = &mut p.tracks[MAIN].clips[0];
        if let ClipSource::Media {
            speed, reverse: r, ..
        } = &mut clip.source
        {
            *speed = Speed::new(percent).unwrap();
            *r = reverse;
        }
        assert_eq!(p.validate(), Ok(()));
        let clip = p.tracks[MAIN].clips[0].clone();
        let middle = clip.source_time(t(1.0)).unwrap();
        let (mut batch, count) = split_at_scene_cuts(&p, id, &[middle]).unwrap();
        assert_eq!(count, 1);
        let after = assert_reversible(&mut batch, &p);
        let frame = p.settings.frame_rate.frame_duration();
        let at = after.tracks[MAIN].clips[1].start;
        // The frame before the split shows one side, the frame at it the other.
        let side = |t: Time| clip.frame_sample_time(t, frame).unwrap() >= middle;
        assert!(side(at) != side(at - frame), "{percent} {reverse}");
    }
}

#[test]
fn nothing_to_split_is_an_error() {
    let (mut p, id) = one_clip(0.0, 2.0);
    let split = |p: &Project, id, cuts: &[Time]| split_at_scene_cuts(p, id, cuts).map(|_| ());
    assert_eq!(split(&p, id, &[]), Err(CommandError::NothingToEdit));
    assert_eq!(split(&p, id, &[t(3.0)]), Err(CommandError::NothingToEdit));
    let photo = image(&p, 2.0, 1.0);
    let photo = p.push_clip(MAIN, photo);
    assert_eq!(split(&p, photo, &[t(0.5)]), Err(CommandError::InvalidValue));
    let missing = ClipId::new();
    assert_eq!(
        split(&p, missing, &[t(1.0)]),
        Err(CommandError::ClipNotFound(missing))
    );
}

#[test]
fn stabilising_stores_the_path_and_the_zoom() {
    let (p, id) = one_clip(0.0, 3.0);
    let media = p.media[0].id;
    let mut command = StabilizeClip::new(id, StabilizeLevel::Medium, Some(path(media, 0.0, 4.0)));
    let on = assert_reversible(&mut command, &p);
    let steady = on.tracks[MAIN].clips[0].visual.as_ref().unwrap().stabilize;
    let zoom = steady.unwrap().zoom;
    assert!(zoom > 1.005 && zoom < 1.03, "{zoom}");
    assert_eq!(on.motion_paths.len(), 1);

    // Another level needs no path; the same one changes nothing.
    let mut stronger = StabilizeClip::new(id, StabilizeLevel::Strong, None);
    let strong = assert_reversible(&mut stronger, &on);
    assert_eq!(strong.motion_paths, on.motion_paths);
    assert_eq!(
        try_apply(
            &strong,
            StabilizeClip::new(id, StabilizeLevel::Strong, None)
        ),
        Err(CommandError::NothingToEdit)
    );

    let off = assert_reversible(&mut RemoveStabilization::new(id), &strong);
    assert_eq!(off.tracks, p.tracks);
    assert_eq!(off.motion_paths, on.motion_paths, "the analysis stays");
    assert_eq!(
        try_apply(&off, RemoveStabilization::new(id)),
        Err(CommandError::NothingToEdit)
    );
}

#[test]
fn a_new_path_replaces_the_ones_inside_it_and_leaves_with_its_media() {
    let (mut p, id) = one_clip(1.0, 2.0);
    let media = p.media[0].id;
    p.motion_paths = vec![path(media, 1.5, 1.0), path(media, 3.5, 1.5)];
    let mut command = StabilizeClip::new(id, StabilizeLevel::Light, Some(path(media, 0.5, 3.0)));
    let after = assert_reversible(&mut command, &p);
    let spans: Vec<_> = after.motion_paths.iter().map(|m| m.start).collect();
    assert_eq!(spans, [t(3.5), t(0.5)]);

    let mut unused = after.clone();
    unused.tracks[MAIN].clips.clear();
    let gone = assert_reversible(&mut RemoveMedia::new(vec![media]), &unused);
    assert!(gone.motion_paths.is_empty());
}

#[test]
fn stabilising_the_wrong_thing_is_refused() {
    let (mut p, id) = one_clip(0.0, 2.0);
    let photo = image(&p, 2.0, 1.0);
    let photo = p.push_clip(MAIN, photo);
    let level = StabilizeLevel::Light;
    assert_eq!(
        try_apply(&p, StabilizeClip::new(photo, level, None)),
        Err(CommandError::InvalidValue)
    );
    let foreign = path(p.media[2].id, 0.0, 1.0);
    assert_eq!(
        try_apply(&p, StabilizeClip::new(id, level, Some(foreign))),
        Err(CommandError::InvalidValue)
    );
    p.tracks[MAIN].locked = true;
    let track = p.tracks[MAIN].id;
    assert_eq!(
        try_apply(&p, StabilizeClip::new(id, level, None)),
        Err(CommandError::TrackLocked(track))
    );
    // A photo cannot carry it in a file either.
    p.tracks[MAIN].clips[1].visual.as_mut().unwrap().stabilize =
        Some(Stabilize { level, zoom: 1.0 });
    assert_eq!(
        p.validate(),
        Err(crate::validate::ValidationError::Stabilize(photo))
    );
}

#[test]
fn pasted_attributes_keep_the_targets_own_stabilisation() {
    let (mut p, id) = one_clip(0.0, 2.0);
    let second = video(&p, 2.0, 2.0, 2.0);
    let second = p.push_clip(MAIN, second);
    let own = Stabilize {
        level: StabilizeLevel::Light,
        zoom: 1.02,
    };
    p.tracks[MAIN].clips[0].visual.as_mut().unwrap().stabilize = Some(own);
    p.tracks[MAIN].clips[0]
        .visual
        .as_mut()
        .unwrap()
        .opacity
        .value = 0.5;
    let stabilize = |p: &Project, i: usize| {
        let visual = p.tracks[MAIN].clips[i].visual.as_ref().unwrap();
        (visual.stabilize, visual.opacity.value)
    };
    let copied = ClipAttributes::of(&p.tracks[MAIN].clips[0]);
    let after = assert_reversible(&mut ApplyClipAttributes::new(second, copied), &p);
    assert_eq!(stabilize(&after, 1), (None, 0.5));
    let plain = ClipAttributes::of(&p.tracks[MAIN].clips[1]);
    let after = assert_reversible(&mut ApplyClipAttributes::new(id, plain), &p);
    assert_eq!(stabilize(&after, 0), (Some(own), 1.0));
}

#[test]
fn reframing_replaces_fit_scale_and_position_only() {
    let (mut p, id) = one_clip(0.0, 2.0);
    let visual = p.tracks[MAIN].clips[0].visual.as_mut().unwrap();
    visual.scale.value = Vec2 { x: -2.0, y: 2.0 };
    visual.rotation.value = 10.0;
    let position = Animated {
        value: Vec2 { x: 0.1, y: 0.0 },
        keyframes: vec![Keyframe {
            time: Time::ZERO,
            value: Vec2 { x: 0.1, y: 0.0 },
            easing: crate::props::Easing::Linear,
        }],
    };
    let reframe = Reframe {
        scale: 1.25,
        position: position.clone(),
    };
    let mut command = AutoReframe::new(vec![(id, reframe.clone())]);
    let after = assert_reversible(&mut command, &p);
    let visual = after.tracks[MAIN].clips[0].visual.as_ref().unwrap();
    assert_eq!(visual.fit, FitMode::Fill);
    assert_eq!(visual.scale, Animated::constant(Vec2 { x: -1.25, y: 1.25 }));
    assert_eq!((&visual.position, visual.rotation.value), (&position, 10.0));
    assert_eq!(
        try_apply(&after, AutoReframe::new(vec![(id, reframe)])),
        Err(CommandError::NothingToEdit)
    );
}
