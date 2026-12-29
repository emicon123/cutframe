//! Property tests over random edit sequences (design `timeline-editing.md` §11, task 0280 gate):
//! no command leaves an invalid project (overlaps, gaps on a magnetic main track, broken links or groups),
//! undo and redo round-trip, and ripples on the main track keep followers on their anchors.

use proptest::prelude::*;

use super::test_support::*;
use super::*;
use crate::model::{Clip, ClipId, Project, Timeline, TrackKind};
use crate::time::{Time, TimeRange};
use crate::timeline::{Anchor, anchor_of};
use crate::{Document, EditPhase};

#[derive(Debug, Clone)]
enum Op {
    Move {
        clip: usize,
        ms: i64,
        track: usize,
    },
    Trim {
        clip: usize,
        end: bool,
        ms: i64,
    },
    Split {
        clip: Option<usize>,
        ms: i64,
    },
    Delete {
        clip: usize,
        ripple: bool,
    },
    DeleteGap {
        track: usize,
        ms: i64,
    },
    /// Cuts `(start, length)` spans out of a track and what is linked to it.
    CutRanges {
        track: usize,
        ranges: Vec<(i64, i64)>,
    },
    TrimToPlayhead {
        clip: Option<usize>,
        ms: i64,
        right: bool,
    },
    Magnetic(bool),
    Paste {
        clip: usize,
        ms: i64,
    },
    Duplicate {
        clip: usize,
    },
    Flag {
        track: usize,
        flag: usize,
    },
    Link {
        clips: Vec<usize>,
    },
    Unlink {
        clip: usize,
    },
    Group {
        clips: Vec<usize>,
    },
    Ungroup {
        clip: usize,
    },
    Detach {
        clip: usize,
    },
    Replace {
        clip: usize,
        media: usize,
    },
    MoveTrack {
        track: usize,
        index: u32,
    },
    Speed {
        clip: usize,
        percent: u16,
        drag: bool,
    },
    Curve {
        clip: usize,
        preset: usize,
        drag: bool,
    },
    Reverse {
        clip: usize,
        on: bool,
    },
    Freeze {
        clip: Option<usize>,
        ms: i64,
    },
    Property {
        clip: usize,
        value: usize,
        drag: bool,
    },
    /// Set (`ms` as duration, 0 = default) or remove (`ms < 0`) a transition after a clip.
    Transition {
        clip: usize,
        ms: i64,
    },
    TransitionDuration {
        clip: usize,
        ms: i64,
    },
    /// Track volume (index into `VOLUMES`), a drag or a typed value.
    TrackVolume {
        track: usize,
        volume: usize,
        drag: bool,
    },
    MasterVolume {
        volume: usize,
        drag: bool,
    },
    /// Toggles a volume keyframe at `ms` on a clip.
    ToggleVolumeKey {
        clip: usize,
        ms: i64,
    },
    /// Drags a clip's first volume keyframe (if it has one) to `ms` with `VOLUMES[volume]`.
    VolumeKey {
        clip: usize,
        ms: i64,
        volume: usize,
        drag: bool,
    },
    Combine {
        clips: Vec<usize>,
    },
    Uncombine {
        clip: usize,
    },
    /// Opens a compound of the open timeline, or goes back to the parent timeline.
    Open {
        clip: Option<usize>,
    },
    Undo,
    Redo,
}

fn op() -> impl Strategy<Value = Op> {
    let ms = -1_000..40_000i64;
    // Times near the clips of the sample, where splits, gaps and playhead trims find something.
    let near = 0..12_000i64;
    prop_oneof![
        3 => (0..64usize, ms.clone(), 0..6usize).prop_map(|(clip, ms, track)| Op::Move { clip, ms, track }),
        3 => (0..64usize, any::<bool>(), ms.clone()).prop_map(|(clip, end, ms)| Op::Trim { clip, end, ms }),
        3 => (prop::option::of(0..64usize), near.clone()).prop_map(|(clip, ms)| Op::Split { clip, ms }),
        3 => (0..64usize, any::<bool>()).prop_map(|(clip, ripple)| Op::Delete { clip, ripple }),
        2 => (0..6usize, near.clone()).prop_map(|(track, ms)| Op::DeleteGap { track, ms }),
        2 => (0..6usize, prop::collection::vec((near.clone(), 1..1_500i64), 1..4))
            .prop_map(|(track, ranges)| Op::CutRanges { track, ranges }),
        2 => (prop::option::of(0..64usize), near, any::<bool>())
            .prop_map(|(clip, ms, right)| Op::TrimToPlayhead { clip, ms, right }),
        1 => any::<bool>().prop_map(Op::Magnetic),
        2 => (0..64usize, ms).prop_map(|(clip, ms)| Op::Paste { clip, ms }),
        2 => (0..64usize).prop_map(|clip| Op::Duplicate { clip }),
        2 => (0..6usize, 0..3usize).prop_map(|(track, flag)| Op::Flag { track, flag }),
        2 => prop::collection::vec(0..64usize, 0..4).prop_map(|clips| Op::Link { clips }),
        1 => (0..64usize).prop_map(|clip| Op::Unlink { clip }),
        2 => prop::collection::vec(0..64usize, 0..4).prop_map(|clips| Op::Group { clips }),
        1 => (0..64usize).prop_map(|clip| Op::Ungroup { clip }),
        2 => (0..64usize).prop_map(|clip| Op::Detach { clip }),
        2 => (0..64usize, 0..4usize).prop_map(|(clip, media)| Op::Replace { clip, media }),
        1 => (0..6usize, 0..7u32).prop_map(|(track, index)| Op::MoveTrack { track, index }),
        2 => (0..64usize, prop_oneof![Just(10u16), Just(50), Just(100), Just(150), Just(200), Just(400), 10..=10_000u16], any::<bool>())
            .prop_map(|(clip, percent, drag)| Op::Speed { clip, percent, drag }),
        2 => (0..64usize, 0..6usize, any::<bool>())
            .prop_map(|(clip, preset, drag)| Op::Curve { clip, preset, drag }),
        1 => (0..64usize, any::<bool>()).prop_map(|(clip, on)| Op::Reverse { clip, on }),
        2 => (prop::option::of(0..64usize), 0..12_000i64).prop_map(|(clip, ms)| Op::Freeze { clip, ms }),
        2 => (0..64usize, 0..PROPERTY_VALUES.len(), any::<bool>())
            .prop_map(|(clip, value, drag)| Op::Property { clip, value, drag }),
        2 => (0..64usize, -500..3_000i64).prop_map(|(clip, ms)| Op::Transition { clip, ms }),
        1 => (0..64usize, 1..4_000i64).prop_map(|(clip, ms)| Op::TransitionDuration { clip, ms }),
        1 => (0..6usize, 0..VOLUMES.len(), any::<bool>())
            .prop_map(|(track, volume, drag)| Op::TrackVolume { track, volume, drag }),
        1 => (0..VOLUMES.len(), any::<bool>()).prop_map(|(volume, drag)| Op::MasterVolume { volume, drag }),
        1 => (0..64usize, 0..12_000i64).prop_map(|(clip, ms)| Op::ToggleVolumeKey { clip, ms }),
        2 => (0..64usize, -1_000..6_000i64, 0..VOLUMES.len(), any::<bool>())
            .prop_map(|(clip, ms, volume, drag)| Op::VolumeKey { clip, ms, volume, drag }),
        3 => prop::collection::vec(0..64usize, 1..4).prop_map(|clips| Op::Combine { clips }),
        1 => (0..64usize).prop_map(|clip| Op::Uncombine { clip }),
        2 => prop::option::weighted(0.7, 0..64usize).prop_map(|clip| Op::Open { clip }),
        1 => Just(Op::Undo),
        1 => Just(Op::Redo),
    ]
}

fn ms(ms: i64) -> Time {
    Time(ms * S / 1000)
}

/// Property values the sequences set, valid and not.
const PROPERTY_VALUES: [PropertyValue; 17] = [
    PropertyValue::Volume(2.0),
    PropertyValue::PositionX(0.25),
    PropertyValue::ScaleXKeepRatio(3.0),
    PropertyValue::RotateBy(90.0),
    PropertyValue::CropLeft(0.995),
    PropertyValue::Volume(9.0),
    PropertyValue::FadeIn(Time(3 * S)),
    PropertyValue::FadeOut(Time(S / 2)),
    PropertyValue::Opacity(0.5),
    PropertyValue::PreservePitch(false),
    PropertyValue::Rotation(f32::NAN),
    PropertyValue::Pan(-0.5),
    PropertyValue::Pan(1.5),
    PropertyValue::FadeInCurve(crate::FadeCurve::Smooth),
    PropertyValue::Pitch(-4.0),
    PropertyValue::Pitch(40.0),
    PropertyValue::VoiceEffect(Some(crate::VoiceEffect {
        kind: crate::VoiceEffectKind::Echo,
        amount: 0.5,
    })),
];

/// Track, master and keyframe volumes the sequences set, valid and not.
const VOLUMES: [f32; 5] = [0.0, 0.5, 2.0, 4.0, 4.5];

/// Video and colour clips on the main track, overlays over them (one pair linked to sound), a
/// music bed and loose sound on the audio track. Media: `empty()`'s plus a 2 s video with sound.
fn sample(magnetic: bool, lengths: &[u8]) -> Project {
    let mut p = empty();
    let mut short = crate::media::samples::video(9);
    short.info.duration = Some(t(2.0));
    p.media.push(short);
    p.magnetic = magnetic;
    let mut at = 0.0;
    for (i, &len) in lengths.iter().enumerate() {
        let len = 0.5 + f64::from(len % 8) * 0.5;
        if !magnetic {
            at += f64::from(len as u8 % 2);
        }
        if i % 2 == 0 {
            let len = len.min(4.0);
            // Some clips play at half speed backwards (their range is half as long).
            let clip = video(&p, at, len, 0.5);
            let clip = if i % 4 == 2 {
                with_speed(clip, 50, true)
            } else {
                clip
            };
            let v = p.push_clip(MAIN, clip);
            if i % 4 == 0 {
                let s = p.push_clip(AUDIO, sound(&p, at, len, 0.5));
                link(&mut p, &[v, s]);
            }
            at += len;
        } else {
            p.push_clip(MAIN, color(at, len));
            p.push_clip(OVERLAY, color(at + 0.25, 0.25));
            at += len;
        }
    }
    // The first video clips cut out a tracked object, so every edit meets cutouts.
    let region = cutout_region(&p);
    let marks = vec![crate::CutoutMark {
        at: crate::Vec2 { x: 0.5, y: 0.5 },
        keep: true,
    }];
    let subject = crate::CutoutSubject::Object {
        region: region.id,
        marks,
    };
    p.tracked_regions.push(region);
    for clip in p.tracks[MAIN].clips.iter_mut().step_by(4) {
        clip.visual.as_mut().expect("draws").cutout = subject.clone();
    }
    // A 0.5 s dissolve on every cut of the main track, so every edit meets transitions.
    let main: Vec<ClipId> = p.tracks[MAIN].clips.iter().map(|c| c.id).collect();
    let _ = SetTransition::new(main, Some(dissolve()), None).apply(&mut p);
    assert_eq!(p.validate(), Ok(()));
    p
}

/// An object standing still in the first 4 s of the 5 s video.
fn cutout_region(project: &Project) -> crate::tracking::TrackedRegion {
    let sample = |k| crate::tracking::RegionSample {
        time: Time(k * S),
        center: crate::Vec2 { x: 0.5, y: 0.5 },
        size: crate::Vec2 { x: 0.2, y: 0.4 },
    };
    crate::tracking::TrackedRegion {
        id: crate::tracking::TrackedRegionId::new(),
        media: project.media[0].id,
        kind: crate::tracking::TrackedRegionKind::Object,
        number: 1,
        name: None,
        track: crate::tracking::RegionTrack {
            samples: (0..5).map(sample).collect(),
        },
    }
}

fn dissolve() -> TransitionChoice {
    TransitionChoice {
        effect: crate::effects::EffectRef {
            id: "cross-dissolve".parse().expect("a valid id"),
            version: 1,
        },
        default_duration: ms(500),
        params: None,
    }
}

fn pick(project: &Project, i: usize) -> Option<ClipId> {
    let clips: Vec<ClipId> = project.clips().map(|c| c.id).collect();
    (!clips.is_empty()).then(|| clips[i % clips.len()])
}

/// The command for `op` on `project`, if it builds one.
fn command(
    project: &Project,
    op: &Op,
    clipboard: &mut Option<ClipboardContent>,
) -> Option<Box<dyn Command>> {
    let track = |i: usize| {
        project
            .tracks
            .get(i % project.tracks.len().max(1))
            .map(|t| t.id)
    };
    Some(match *op {
        Op::Move {
            clip,
            ms: m,
            track: tr,
        } => {
            let id = pick(project, clip)?;
            let target = match project.tracks.get(tr) {
                Some(t) => TrackTarget::Existing { track: t.id },
                None => TrackTarget::New { index: 0 },
            };
            Box::new(MoveClips::new(vec![id], id, ms(m), target, true))
        }
        Op::Trim { clip, end, ms: m } => {
            let edge = if end { Edge::End } else { Edge::Start };
            Box::new(TrimClip::new(pick(project, clip)?, edge, ms(m), true))
        }
        Op::Split { clip, ms: m } => {
            let clips = match clip {
                Some(c) => vec![pick(project, c)?],
                None => vec![],
            };
            Box::new(SplitClips::new(clips, ms(m)))
        }
        Op::Delete { clip, ripple } => {
            let id = pick(project, clip)?;
            if ripple && clip % 3 == 0 {
                *clipboard = ClipboardContent::copy(project, &[id]).ok();
                Box::new(DeleteClips::cut(vec![id]))
            } else {
                Box::new(DeleteClips::new(vec![id], ripple))
            }
        }
        Op::DeleteGap { track: tr, ms: m } => Box::new(DeleteGap::new(track(tr)?, ms(m))),
        Op::CutRanges {
            track: tr,
            ref ranges,
        } => {
            let range = |&(start, len)| TimeRange::new(ms(start), ms(start + len));
            let ranges = ranges.iter().map(range).collect();
            Box::new(RemoveTimeRanges::new(
                ranges,
                vec![track(tr)?],
                vec![],
                CutKind::Silences,
            ))
        }
        Op::TrimToPlayhead { clip, ms: m, right } => {
            let clips = match clip {
                Some(c) => vec![pick(project, c)?],
                None => vec![],
            };
            let side = if right { Side::Right } else { Side::Left };
            Box::new(TrimToPlayhead::new(clips, ms(m), side))
        }
        Op::Magnetic(on) => Box::new(SetMagnetic::new(on)),
        Op::Paste { clip, ms: m } => {
            if clipboard.is_none() || clip % 2 == 0 {
                *clipboard = ClipboardContent::copy(project, &[pick(project, clip)?]).ok();
            }
            Box::new(PasteClips::new(clipboard.clone()?, ms(m.max(0))))
        }
        Op::Duplicate { clip } => {
            Box::new(PasteClips::duplicate(project, &[pick(project, clip)?]).ok()?)
        }
        Op::Flag { track: tr, flag } => {
            let id = track(tr)?;
            let tr = project.track(id)?;
            let (flag, current) = [
                (TrackFlag::Muted, tr.muted),
                (TrackFlag::Hidden, tr.hidden),
                (TrackFlag::Locked, tr.locked),
            ][flag % 3];
            Box::new(SetTrackFlag::new(id, flag, !current))
        }
        Op::Link { ref clips } => {
            let ids = clips
                .iter()
                .map(|&c| pick(project, c))
                .collect::<Option<Vec<_>>>()?;
            Box::new(LinkClips::new(ids))
        }
        Op::Group { ref clips } => {
            let ids = clips
                .iter()
                .map(|&c| pick(project, c))
                .collect::<Option<Vec<_>>>()?;
            Box::new(GroupClips::new(ids))
        }
        Op::Ungroup { clip } => Box::new(UngroupClips::new(vec![pick(project, clip)?])),
        Op::Unlink { clip } => Box::new(UnlinkClips::new(vec![pick(project, clip)?])),
        Op::Detach { clip } => Box::new(DetachAudio::new(vec![pick(project, clip)?])),
        Op::Replace { clip, media } => {
            let media = project.media.get(media % project.media.len())?.id;
            Box::new(ReplaceClipMedia::new(pick(project, clip)?, media))
        }
        Op::MoveTrack { track: tr, index } => Box::new(MoveTrack::new(track(tr)?, index as usize)),
        Op::Speed { clip, percent, .. } => {
            let speed = crate::time::Speed::new(percent)?;
            Box::new(SetClipSpeed::new(vec![pick(project, clip)?], speed))
        }
        Op::Curve { clip, preset, .. } => {
            let preset = crate::SpeedCurvePreset::ALL[preset];
            let choice = crate::SpeedCurveChoice::Preset { preset };
            Box::new(SetSpeedCurve::new(vec![pick(project, clip)?], &choice).ok()?)
        }
        Op::Reverse { clip, on } => Box::new(SetClipReverse::new(vec![pick(project, clip)?], on)),
        Op::Freeze { clip, ms: m } => {
            let clip = match clip {
                Some(c) => Some(pick(project, c)?),
                None => None,
            };
            Box::new(InsertFreezeFrame::new(clip, ms(m), Time(S)))
        }
        Op::Property { clip, value, .. } => Box::new(SetClipProperty::new(
            vec![pick(project, clip)?],
            PROPERTY_VALUES[value],
        )),
        Op::Transition { clip, ms: m } => Box::new(SetTransition::new(
            vec![pick(project, clip)?],
            (m >= 0).then(dissolve),
            (m > 0).then(|| ms(m)),
        )),
        Op::TransitionDuration { clip, ms: m } => {
            Box::new(SetTransitionDuration::new(pick(project, clip)?, ms(m)))
        }
        Op::TrackVolume {
            track: tr, volume, ..
        } => Box::new(SetTrackVolume::new(track(tr)?, VOLUMES[volume])),
        Op::MasterVolume { volume, .. } => Box::new(SetMasterVolume::new(VOLUMES[volume])),
        Op::ToggleVolumeKey { clip, ms: m } => {
            let id = pick(project, clip)?;
            let target = AnimRef {
                clip: id,
                target: AnimTarget::Clip {
                    property: PropertyKey::Volume,
                },
            };
            Box::new(ToggleKeyframe::new(vec![target], ms(m)))
        }
        Op::VolumeKey {
            clip,
            ms: m,
            volume,
            ..
        } => {
            let id = pick(project, clip)?;
            let key = project
                .clip(id)?
                .1
                .audio
                .as_ref()?
                .volume
                .keyframes
                .first()?
                .time;
            Box::new(SetVolumeKeyframe::new(id, key, ms(m), VOLUMES[volume]))
        }
        Op::Combine { ref clips } => {
            let ids = clips
                .iter()
                .map(|&c| pick(project, c))
                .collect::<Option<Vec<_>>>()?;
            Box::new(CombineClips::new(ids, "Compound"))
        }
        Op::Uncombine { clip } => {
            let compounds: Vec<ClipId> = compounds(project);
            let id = compounds.get(clip % compounds.len().max(1))?;
            Box::new(UncombineClip::new(*id))
        }
        Op::Open { .. } | Op::Undo | Op::Redo => return None,
    })
}

fn compounds(project: &Project) -> Vec<ClipId> {
    let compound = |c: &&Clip| c.source.timeline().is_some();
    project.clips().filter(compound).map(|c| c.id).collect()
}

/// `inner` as a compound in a project with other clips around it: on the main track before a clip
/// it pushes along, or on an overlay track with a clip 2 s after its end.
fn wrapped(inner: Project, magnetic: bool, on_main: bool) -> (Project, ClipId) {
    let mut p = empty();
    p.media = inner.media;
    p.tracked_regions = inner.tracked_regions;
    p.magnetic = magnetic;
    let timeline = Timeline {
        tracks: inner.tracks,
        main_track: inner.main_track,
        magnetic: inner.magnetic,
        markers: inner.markers,
    };
    p.push_clip(MAIN, color(0.0, 1.0));
    let compound = Clip::compound("Compound", t(1.0), timeline);
    let end = compound.end();
    let mut later = color(0.0, 1.0);
    let id = if on_main {
        let id = p.push_clip(MAIN, compound);
        later.start = end;
        p.push_clip(MAIN, later);
        p.push_clip(OVERLAY, color(0.5, 1.0));
        let mut follower = color(0.0, 0.5);
        follower.start = end + t(0.25);
        p.push_clip(OVERLAY, follower);
        id
    } else {
        let id = p.push_clip(OVERLAY, compound);
        later.start = end + t(2.0);
        p.push_clip(OVERLAY, later);
        id
    };
    assert_eq!(p.validate(), Ok(()));
    (p, id)
}

/// The document of a sequence: `sample` inside one compound per entry of `around` (magnetic, on the
/// main track), innermost first, and open.
fn opened(sample: Project, around: &[(bool, bool)]) -> Document {
    let mut root = sample;
    let mut path = Vec::new();
    for &(magnetic, on_main) in around {
        let (outer, id) = wrapped(root, magnetic, on_main);
        root = outer;
        path.insert(0, id);
    }
    let mut doc = Document::new(root);
    doc.set_open_path(path).expect("the compounds exist");
    doc
}

/// The project is valid, and the open timeline is what the path says.
fn check_document(doc: &Document) -> Result<(), TestCaseError> {
    check_invariants(doc.root())?;
    match doc.root().opened_at(doc.open_path()) {
        Some(view) => prop_assert_eq!(doc.project(), &view),
        None => {
            prop_assert!(doc.open_path().is_empty());
            prop_assert!(
                std::ptr::eq(doc.project(), doc.root()),
                "no copy without a compound"
            );
        }
    }
    Ok(())
}

fn check_invariants(project: &Project) -> Result<(), TestCaseError> {
    prop_assert_eq!(project.validate(), Ok(()));
    for c in project.all_clips() {
        let length = c
            .source
            .media()
            .and_then(|m| project.media_asset(m))
            .and_then(|m| m.info.duration);
        if let (Some(end), Some(length)) = (c.source_end(), length) {
            prop_assert!(c.source_in() >= Time::ZERO && end <= length);
        }
    }
    Ok(())
}

/// [`Op::Open`]: the `clip`-th compound of the open timeline, or the parent for `None`.
fn open(doc: &mut Document, clip: Option<usize>) {
    let mut path = doc.open_path().to_vec();
    match clip {
        Some(i) => {
            let compounds = compounds(doc.project());
            path.extend(compounds.get(i % compounds.len().max(1)));
        }
        None => {
            path.pop();
        }
    }
    doc.set_open_path(path).expect("the path exists");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Random sequences of every timeline command keep the project valid, a failed command
    /// changes nothing, and undoing everything gives the start while redoing everything gives
    /// the end. All of it holds inside an open compound, also a nested one.
    #[test]
    fn random_edit_sequences_keep_the_project_valid_and_undo_round_trips(
        magnetic in any::<bool>(),
        lengths in prop::collection::vec(0u8..16, 2..8),
        around in prop::collection::vec(any::<(bool, bool)>(), 0..3),
        ops in prop::collection::vec(op(), 1..32),
    ) {
        let mut doc = opened(sample(magnetic, &lengths), &around);
        let start = doc.root().clone();
        let mut clipboard = None;
        for op in &ops {
            match op {
                Op::Undo => { doc.undo(); }
                Op::Redo => { doc.redo(); }
                Op::Open { clip } => open(&mut doc, *clip),
                _ => {
                    let root = doc.root_snapshot();
                    let before = doc.project().clone();
                    let Some(command) = command(&before, op, &mut clipboard) else { continue };
                    let gesture = matches!(op, Op::Move { .. } | Op::Trim { .. });
                    let drag = matches!(
                        op,
                        Op::Speed { drag: true, .. }
                            | Op::Curve { drag: true, .. }
                            | Op::Property { drag: true, .. }
                            | Op::TransitionDuration { .. }
                            | Op::TrackVolume { drag: true, .. }
                            | Op::MasterVolume { drag: true, .. }
                            | Op::VolumeKey { drag: true, .. }
                    );
                    let result = if drag {
                        // An update, then the same value committed: one entry from the base.
                        let again = super::sequence_tests::command(&before, op, &mut clipboard.clone());
                        match doc.edit(EditPhase::Update, command) {
                            Ok(()) => doc.edit(EditPhase::Commit, again.expect("same command")),
                            Err(err) => Err(err),
                        }
                    } else if gesture {
                        doc.edit(EditPhase::Commit, command)
                    } else {
                        doc.execute(command)
                    };
                    prop_assert!(!doc.has_gesture(), "every gesture is closed");
                    if result.is_err() {
                        prop_assert_eq!(doc.root(), &*root, "a failed edit changes nothing");
                    }
                }
            }
            check_document(&doc)?;
        }
        let cursor = doc.history_cursor();
        let end = doc.root().clone();
        while doc.undo() {}
        check_document(&doc)?;
        prop_assert_eq!(doc.root(), &start, "undo of everything gives the start state");
        while doc.redo() {}
        prop_assert_eq!(doc.history_cursor(), doc.history_len());
        if cursor == doc.history_len() {
            prop_assert_eq!(doc.root(), &end, "redo of everything gives the end state");
        }
    }

    /// Undo of a whole sequence (locks, links, detaches and track moves included) gives the
    /// exact start state.
    #[test]
    fn undoing_a_whole_sequence_restores_the_start(
        magnetic in any::<bool>(),
        lengths in prop::collection::vec(0u8..16, 2..8),
        around in prop::collection::vec(any::<(bool, bool)>(), 0..3),
        ops in prop::collection::vec(op(), 1..24),
    ) {
        let mut doc = opened(sample(magnetic, &lengths), &around);
        let start = doc.root().clone();
        let mut clipboard = None;
        for op in &ops {
            if let Op::Open { clip } = op {
                open(&mut doc, *clip);
                continue;
            }
            let Some(command) = command(doc.project(), op, &mut clipboard) else { continue };
            let _ = doc.execute(command);
        }
        let end = doc.root().clone();
        while doc.undo() {}
        prop_assert_eq!(doc.root(), &start);
        while doc.redo() {}
        prop_assert_eq!(doc.root(), &end);
        doc.jump_to(0).expect("in range");
        prop_assert_eq!(doc.root(), &start);
        check_document(&doc)?;
    }

    /// Combining clips and uncombining them at once puts every clip of the project back at its
    /// time, on a track of its kind.
    #[test]
    fn uncombining_restores_what_was_combined(
        magnetic in any::<bool>(),
        lengths in prop::collection::vec(0u8..16, 2..8),
        picks in prop::collection::vec(0..64usize, 1..5),
    ) {
        let start = sample(magnetic, &lengths);
        let ids: Vec<ClipId> = picks.iter().filter_map(|&i| pick(&start, i)).collect();
        let mut combine = CombineClips::new(ids, "Compound");
        let mut project = start.clone();
        match combine.apply(&mut project) {
            Ok(()) => {}
            Err(CommandError::NotCombinable | CommandError::Overlap) => return Ok(()),
            Err(err) => return Err(TestCaseError::fail(err.to_string())),
        }
        prop_assert_eq!(start.clips().count(), {
            let clip = project.clip(combine.clip_id()).expect("the compound").1;
            project.clips().count() - 1 + clip.source.timeline().expect("compound").view().clips().count()
        });
        UncombineClip::new(combine.clip_id()).apply(&mut project).expect("uncombine");
        let places = |p: &Project| {
            let mut places: Vec<_> = p
                .tracks
                .iter()
                .flat_map(|t| t.clips.iter().map(move |c| (c.id, c.start, c.duration, c.source.clone(), t.kind, t.id == p.main_track)))
                .collect();
            places.sort_by_key(|p| p.0);
            places
        };
        prop_assert_eq!(places(&project), places(&start));
    }
}

// ---- Following ------------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Ripple {
    Delete { clip: usize, ripple: bool },
    DeleteGap { ms: i64 },
    TrimToPlayhead { ms: i64, right: bool },
    MagneticOn,
    Paste { clip: usize, ms: i64 },
    Duplicate { clip: usize },
}

fn ripple() -> impl Strategy<Value = Ripple> {
    prop_oneof![
        (0..16usize, any::<bool>()).prop_map(|(clip, ripple)| Ripple::Delete { clip, ripple }),
        (0..12_000i64).prop_map(|ms| Ripple::DeleteGap { ms }),
        (0..12_000i64, any::<bool>()).prop_map(|(ms, right)| Ripple::TrimToPlayhead { ms, right }),
        Just(Ripple::MagneticOn),
        (0..16usize, 0..30_000i64).prop_map(|(clip, ms)| Ripple::Paste { clip, ms }),
        (0..16usize).prop_map(|clip| Ripple::Duplicate { clip }),
    ]
}

/// Video clips on the main track (with gaps when not magnetic), unlinked followers on the
/// overlay and audio tracks, a linked overlay + sound pair, and a locked audio track.
fn following_sample(magnetic: bool, lengths: &[u8], followers: &[(u8, u16)]) -> Project {
    let mut p = empty();
    p.magnetic = magnetic;
    let mut at = 0.0;
    for &len in lengths {
        if !magnetic {
            at += f64::from(len % 2);
        }
        let len = 1.0 + f64::from(len % 4) * 0.75;
        p.push_clip(MAIN, video(&p, at, len, 0.5));
        at += len;
    }
    let locked = p.tracks.len();
    p.tracks.push(Track::new(TrackKind::Audio, "Audio 2"));
    for &(track, start) in followers {
        let start = f64::from(start % 200) * 0.1;
        let (index, clip) = match track % 3 {
            0 => (OVERLAY, color(start, 0.3)),
            1 => (AUDIO, sound(&p, start, 0.3, 0.0)),
            _ => (locked, sound(&p, start, 0.3, 0.0)),
        };
        if crate::timeline::is_free(&p.tracks[index], clip.start, clip.end(), &[]) {
            p.push_clip(index, clip);
        }
    }
    let o = color(at + 1.0, 0.5);
    let s = sound(&p, at + 1.25, 0.5, 0.0);
    if crate::timeline::is_free(&p.tracks[OVERLAY], o.start, o.end(), &[])
        && crate::timeline::is_free(&p.tracks[AUDIO], s.start, s.end(), &[])
    {
        let ids = [p.push_clip(OVERLAY, o), p.push_clip(AUDIO, s)];
        link(&mut p, &ids);
    }
    p.tracks[locked].locked = true;
    assert_eq!(p.validate(), Ok(()));
    p
}

fn ripple_command(project: &Project, op: &Ripple) -> Option<Box<dyn Command>> {
    let main = project.main()?;
    let main_clip =
        |i: usize| (!main.clips.is_empty()).then(|| main.clips[i % main.clips.len()].id);
    Some(match *op {
        Ripple::Delete { clip, ripple } => {
            Box::new(DeleteClips::new(vec![main_clip(clip)?], ripple))
        }
        Ripple::DeleteGap { ms: m } => Box::new(DeleteGap::new(main.id, ms(m))),
        Ripple::TrimToPlayhead { ms: m, right } => {
            let side = if right { Side::Right } else { Side::Left };
            Box::new(TrimToPlayhead::new(vec![], ms(m), side))
        }
        Ripple::MagneticOn => Box::new(SetMagnetic::new(true)),
        Ripple::Paste { clip, ms: m } => {
            let content = ClipboardContent::copy(project, &[main_clip(clip)?]).ok()?;
            Box::new(PasteClips::new(content, ms(m)))
        }
        Ripple::Duplicate { clip } => {
            Box::new(PasteClips::duplicate(project, &[main_clip(clip)?]).ok()?)
        }
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// A main-track ripple keeps every unclamped follower on the same content moment of its
    /// anchor, never changes a follower's shape, keeps link groups together, deletes only what
    /// the command deletes, and leaves locked tracks bit-identical.
    #[test]
    fn main_track_ripples_keep_followers_on_their_anchors(
        magnetic in any::<bool>(),
        lengths in prop::collection::vec(0u8..16, 1..7),
        followers in prop::collection::vec((0u8..3, 0u16..200), 0..12),
        op in ripple(),
    ) {
        let before = following_sample(magnetic, &lengths, &followers);
        let Some(mut command) = ripple_command(&before, &op) else { return Ok(()) };
        let mut after = before.clone();
        if command.apply(&mut after).is_err() {
            return Ok(());
        }
        prop_assert_eq!(after.validate(), Ok(()));

        let locked: Vec<_> = before.tracks.iter().filter(|t| t.locked).collect();
        for track in locked {
            prop_assert_eq!(after.track(track.id), Some(track), "locked tracks stay put");
        }

        let old_main = &before.main().unwrap().clips;
        let new_main = &after.main().unwrap().clips;
        let main_id = before.main_track;
        let deletes = matches!(op, Ripple::Delete { .. });
        let followers: Vec<&Clip> = before
            .tracks
            .iter()
            .filter(|t| t.id != main_id && !t.locked)
            .flat_map(|t| t.clips.iter())
            .collect();
        for old in &followers {
            let Some((_, new)) = after.clip(old.id) else {
                prop_assert!(deletes, "only a delete removes followers");
                continue;
            };
            prop_assert_eq!((new.duration, new.source_in()), (old.duration, old.source_in()), "no shape change");
            if old.link.is_some() {
                continue;
            }
            if let Some(Anchor::Inside { clip, content }) = anchor_of(old_main, old.start)
                && let Some(anchor) = new_main.iter().find(|c| c.id == clip)
            {
                let offset = anchor.offset_of_content(content);
                if Time::ZERO < offset && offset < anchor.duration {
                    prop_assert_eq!(new.start, anchor.start + offset, "follower keeps its anchor offset");
                }
            }
        }
        // Link groups keep their internal offsets.
        for old in &followers {
            let Some(link) = old.link else { continue };
            let mates: Vec<&&Clip> = followers.iter().filter(|c| c.link == Some(link)).collect();
            let new: Vec<Option<Time>> = mates.iter().map(|c| after.clip(c.id).map(|(_, n)| n.start - c.start)).collect();
            prop_assert!(new.windows(2).all(|w| w[0] == w[1]), "groups move together");
        }
    }
}
