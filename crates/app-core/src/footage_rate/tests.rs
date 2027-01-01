use super::*;
use crate::command::{AddClips, HistoryLabel, NewClipSource, Placement, TrackTarget};
use crate::media::samples;
use crate::model::{ClipId, Rgba8, Timeline, Track};
use crate::speed_curve::{SpeedCurve, SpeedCurvePreset};
use crate::{Document, TrackId};

fn s(seconds: i64) -> Time {
    Time::from_seconds(seconds)
}

fn ratio(num: i64, den: i64) -> Rational {
    Rational::new(num, den).unwrap()
}

/// A 5 s video with the average rate `num / den`.
fn video(num: i64, den: i64) -> MediaAsset {
    let mut asset = samples::video(1);
    asset.info.video.as_mut().unwrap().frame_rate = Some(ratio(num, den));
    asset
}

/// A new 30 fps project with `media`.
fn project(media: Vec<MediaAsset>) -> Project {
    let mut project = Project::new("Rates");
    project.media = media;
    project
}

/// `seconds` of `asset` from `start`.
fn clip(asset: &MediaAsset, start: i64, seconds: i64) -> Clip {
    let mut clip = Clip::color("clip", s(start), s(seconds), Rgba8::BLACK);
    clip.source = ClipSource::media_at(asset.id, Time::ZERO);
    clip
}

fn on_main(project: &mut Project, clips: Vec<Clip>) {
    let main = project.main_index().unwrap();
    project.tracks[main].clips = clips;
}

/// The seconds of 25 fps footage in a project with `edit` made to a 4 s clip of it.
fn counted(edit: impl FnOnce(&mut Clip)) -> Option<Time> {
    let asset = video(25, 1);
    let mut clip = clip(&asset, 0, 4);
    edit(&mut clip);
    let mut project = project(vec![asset]);
    on_main(&mut project, vec![clip]);
    FootageRates::of(&project).0.first().map(|(_, time)| *time)
}

/// The source of a media clip with another speed, direction or curve.
fn retime(clip: &mut Clip, new: Speed, backwards: bool, with: Option<SpeedCurve>) {
    match &mut clip.source {
        ClipSource::Media {
            speed,
            reverse,
            curve,
            ..
        }
        | ClipSource::Compound {
            speed,
            reverse,
            curve,
            ..
        } => (*speed, *reverse, *curve) = (new, backwards, with),
        _ => panic!("no timed source"),
    }
}

fn timeline(tracks: Vec<Track>) -> Timeline {
    Timeline {
        main_track: tracks[0].id,
        tracks,
        magnetic: false,
        markers: Vec::new(),
    }
}

fn video_track(clips: Vec<Clip>) -> Track {
    let mut track = Track::new(TrackKind::Video, "Video");
    track.clips = clips;
    track
}

#[test]
fn whole_multiples_suit_in_both_directions() {
    let (film, pal, ntsc) = (FrameRate::NTSC_24, FrameRate::FPS_25, FrameRate::NTSC_30);
    let fps_10 = FrameRate::new(10, 1).unwrap();
    let (f24, f30, f50, f60) = (
        FrameRate::FPS_24,
        FrameRate::FPS_30,
        FrameRate::FPS_50,
        FrameRate::FPS_60,
    );
    for (a, b, expected) in [
        (pal, pal, true),
        (ntsc, f30, true),
        (film, f24, true),
        (pal, f50, true),
        (f30, f60, true),
        (ntsc, f60, true),
        // A project rate that is not in the list.
        (f30, fps_10, true),
        (f24, fps_10, false),
        (f24, pal, false),
        (film, pal, false),
        (f24, f30, false),
        (film, ntsc, false),
        (pal, f30, false),
        (pal, ntsc, false),
        (f24, f60, false),
        (film, f60, false),
        (pal, f60, false),
        (f24, f50, false),
        (f30, f50, false),
        (f50, f60, false),
    ] {
        assert_eq!(suits(a, b), expected, "{a:?} in {b:?}");
        assert_eq!(suits(b, a), expected, "{b:?} in {a:?}");
    }
}

#[test]
fn measured_rates_snap_to_the_nearest_common_one() {
    for (num, den, expected) in [
        (25, 1, Some(FrameRate::FPS_25)),
        (24000, 1001, Some(FrameRate::NTSC_24)),
        (2998, 100, Some(FrameRate::NTSC_30)),
        (30000, 1001, Some(FrameRate::NTSC_30)),
        (2999, 100, Some(FrameRate::FPS_30)),
        (60000, 1001, Some(FrameRate::FPS_60)),
        // The edges of the 2 %.
        (2350, 100, Some(FrameRate::NTSC_24)),
        (2349, 100, None),
        (2447, 100, Some(FrameRate::FPS_24)),
        (2451, 100, Some(FrameRate::FPS_25)),
        (2549, 100, Some(FrameRate::FPS_25)),
        (2551, 100, None),
        (4901, 100, Some(FrameRate::FPS_50)),
        (4899, 100, None),
        (6119, 100, Some(FrameRate::FPS_60)),
        (6121, 100, None),
        // Nothing common, and slow motion.
        (10, 1, None),
        (15, 1, None),
        (27, 1, None),
        (48, 1, None),
        (120, 1, None),
        (240, 1, None),
    ] {
        assert_eq!(common_rate(ratio(num, den)), expected, "{num}/{den}");
    }
}

#[test]
fn only_videos_have_a_footage_rate() {
    assert_eq!(footage_rate(&video(25, 1)), Some(FrameRate::FPS_25));
    assert_eq!(footage_rate(&samples::audio(1)), None);
    assert_eq!(footage_rate(&samples::image(1)), None);
    let mut sticker = video(25, 1);
    sticker.info.animated = true;
    assert_eq!(footage_rate(&sticker), None);
    let mut unknown = video(25, 1);
    unknown.info.video.as_mut().unwrap().frame_rate = None;
    assert_eq!(footage_rate(&unknown), None);
}

#[test]
fn only_video_shown_at_normal_speed_counts() {
    assert_eq!(counted(|_| {}), Some(s(4)));
    assert_eq!(
        counted(|c| retime(c, Speed::NORMAL, true, None)),
        Some(s(4)),
        "backwards"
    );
    let double = Speed::new(200).unwrap();
    assert_eq!(counted(|c| retime(c, double, false, None)), None, "speed");
    let curve = SpeedCurve::build(&SpeedCurvePreset::Hero.points(), s(4)).unwrap();
    assert_eq!(
        counted(|c| retime(c, Speed::NORMAL, false, Some(curve))),
        None,
        "a curve"
    );
    let freeze = |c: &mut Clip| {
        c.source = ClipSource::Freeze {
            media: c.source.media().unwrap(),
            source_time: Time::ZERO,
        };
    };
    assert_eq!(counted(freeze), None, "a freeze frame");
    let color = ClipSource::Color {
        color: Rgba8::BLACK,
    };
    assert_eq!(counted(|c| c.source = color), None, "a generated clip");
}

#[test]
fn sound_photos_and_hidden_tracks_do_not_count() {
    let (footage, photo) = (video(25, 1), samples::image(2));
    let mut project = project(vec![footage.clone(), photo.clone()]);
    on_main(&mut project, vec![clip(&photo, 0, 5)]);
    let audio = project.tracks.len() - 1;
    assert_eq!(project.tracks[audio].kind, TrackKind::Audio);
    project.tracks[audio].clips = vec![clip(&footage, 0, 5)];
    let mut hidden = video_track(vec![clip(&footage, 0, 5)]);
    hidden.hidden = true;
    project.tracks.insert(0, hidden);
    assert_eq!(FootageRates::of(&project), FootageRates::default());

    project.tracks[0].hidden = false;
    assert_eq!(
        FootageRates::of(&project).0,
        [(FrameRate::FPS_25, s(5))],
        "an overlay counts"
    );
}

#[test]
fn the_rate_with_the_most_time_wins_and_the_first_one_on_a_tie() {
    let (pal, film, full) = (video(25, 1), video(24, 1), video(30, 1));
    let mut project = project(vec![pal.clone(), film.clone(), full.clone()]);
    assert_eq!(FootageRates::of(&project).longest(), None);

    on_main(
        &mut project,
        vec![
            clip(&film, 0, 3),
            clip(&pal, 3, 2),
            clip(&full, 5, 5),
            clip(&pal, 10, 1),
        ],
    );
    let rates = FootageRates::of(&project);
    assert_eq!(
        rates.0,
        [
            (FrameRate::FPS_24, s(3)),
            (FrameRate::FPS_25, s(3)),
            (FrameRate::FPS_30, s(5)),
        ]
    );
    assert_eq!(rates.longest(), Some(FrameRate::FPS_30));
    let unsuited = [FrameRate::FPS_24, FrameRate::FPS_25];
    assert_eq!(rates.unsuited(FrameRate::FPS_30), unsuited);
    assert_eq!(
        rates.unsuited(FrameRate::FPS_25),
        [FrameRate::FPS_30, FrameRate::FPS_24]
    );
    // 24 and 25 fps do not add up against 30.
    assert_eq!(rates.mismatch(FrameRate::FPS_30), None);
    assert_eq!(rates.mismatch(FrameRate::FPS_25), Some(FrameRate::FPS_30));

    let main = project.main_index().unwrap();
    project.tracks[main].clips.remove(2);
    let tie = FootageRates::of(&project);
    assert_eq!(tie.longest(), Some(FrameRate::FPS_24));
}

#[test]
fn exactly_half_is_no_mismatch() {
    let (pal, ntsc, double) = (video(25, 1), video(30000, 1001), video(60, 1));
    let mut project = project(vec![pal.clone(), ntsc.clone(), double.clone()]);
    let suited = [clip(&ntsc, 0, 2), clip(&double, 2, 2)];
    let with = |project: &mut Project, seconds| {
        let mut clips = suited.to_vec();
        clips.push(clip(&pal, 4, seconds));
        on_main(project, clips);
        FootageRates::of(project).mismatch(FrameRate::FPS_30)
    };
    assert_eq!(with(&mut project, 4), None);
    assert_eq!(with(&mut project, 5), Some(FrameRate::FPS_25));
    assert_eq!(
        FootageRates::default().mismatch(FrameRate::FPS_30),
        None,
        "no footage"
    );
}

#[test]
fn a_compound_counts_with_the_part_its_clip_uses() {
    let (pal, full) = (video(25, 1), video(30, 1));
    // 0..4 s at 25 fps, then 4..10 s at 30 fps, in a compound in a compound.
    let inner = timeline(vec![video_track(vec![clip(&pal, 0, 4), clip(&full, 4, 6)])]);
    let mut hidden = video_track(vec![clip(&pal, 0, 10)]);
    hidden.hidden = true;
    let nested = Clip::compound("inner", s(1), inner);
    let outer = Clip::compound(
        "outer",
        s(20),
        timeline(vec![video_track(vec![nested]), hidden]),
    );
    let of = |edit: &dyn Fn(&mut Clip)| {
        let mut compound = outer.clone();
        edit(&mut compound);
        let mut project = project(vec![pal.clone(), full.clone()]);
        on_main(&mut project, vec![compound]);
        FootageRates::of(&project).0
    };
    let (f25, f30) = (FrameRate::FPS_25, FrameRate::FPS_30);
    assert_eq!(of(&|_| {}), [(f25, s(4)), (f30, s(6))]);
    // 2..7 s of the outer one: 1..6 s of the inner one.
    let trim = |clip: &mut Clip| {
        clip.duration = s(5);
        let ClipSource::Compound { source_in, .. } = &mut clip.source else {
            panic!("a compound");
        };
        *source_in = s(2);
    };
    assert_eq!(of(&trim), [(f25, s(3)), (f30, s(2))]);
    // Backwards the same part is used.
    let backwards = |clip: &mut Clip| {
        trim(clip);
        retime(clip, Speed::NORMAL, true, None);
    };
    assert_eq!(of(&backwards), [(f25, s(3)), (f30, s(2))]);
    let fast = |clip: &mut Clip| retime(clip, Speed::new(200).unwrap(), false, None);
    assert_eq!(of(&fast), []);
}

#[test]
fn a_part_of_a_reversed_compound_is_counted_from_its_end() {
    let (pal, full) = (video(25, 1), video(30, 1));
    let inner = timeline(vec![video_track(vec![clip(&pal, 0, 4), clip(&full, 4, 6)])]);
    let mut nested = Clip::compound("inner", s(0), inner);
    retime(&mut nested, Speed::NORMAL, true, None);
    let mut outer = Clip::compound("outer", s(0), timeline(vec![video_track(vec![nested])]));
    // The first 7 s played are 10..3 s of the inner one.
    outer.duration = s(7);
    let mut project = project(vec![pal, full]);
    on_main(&mut project, vec![outer]);
    assert_eq!(
        FootageRates::of(&project).0,
        [(FrameRate::FPS_25, s(1)), (FrameRate::FPS_30, s(6))]
    );
}

// ---- The project follows its first footage ----------------------------------------------------

type Built = Result<(Box<dyn Command>, Vec<ClipId>), CommandError>;

fn append(media: &[&MediaAsset]) -> impl Fn(&Project) -> Built {
    let sources: Vec<NewClipSource> = media
        .iter()
        .map(|asset| NewClipSource::Media { media: asset.id })
        .collect();
    move |_| {
        let add = AddClips::new(sources.clone(), Placement::Append);
        let ids = add.clip_ids().to_vec();
        Ok((Box::new(add), ids))
    }
}

/// Makes the edit, checks that it is one history entry that undoes and redoes exactly, and gives the rate
/// it matched.
fn run(doc: &mut Document, build: impl Fn(&Project) -> Built) -> Option<FrameRate> {
    let (before, entries) = (doc.root_snapshot(), doc.history_len());
    let first = match_first_footage(doc.root(), build).expect("build");
    doc.execute(first.command).expect("execute");
    let after = doc.root_snapshot();
    assert_eq!(after.validate(), Ok(()));
    for id in first.value {
        assert!(after.clip(id).is_some(), "the ids are of the clips made");
    }
    assert_eq!(doc.history_len(), entries + 1);
    assert!(doc.undo());
    assert_eq!(*doc.root(), *before);
    assert!(doc.redo());
    assert_eq!(*doc.root(), *after);
    first.matched
}

#[test]
fn a_new_project_takes_the_rate_of_its_first_video() {
    let (pal, double, ntsc) = (video(25, 1), video(60, 1), video(30000, 1001));
    for (asset, matched) in [
        (&pal, Some(FrameRate::FPS_25)),
        (&double, None),
        (&ntsc, None),
    ] {
        let mut doc = Document::new(project(vec![asset.clone()]));
        let canvas = doc.root().settings;
        assert_eq!(run(&mut doc, append(&[asset])), matched);
        assert_eq!(doc.undo_label(), Some(HistoryLabel::AddClips));
        let expected = ProjectSettings {
            frame_rate: matched.unwrap_or(FrameRate::FPS_30),
            ..canvas
        };
        assert_eq!(doc.root().settings, expected, "only the rate changes");
    }
}

#[test]
fn of_several_files_the_longest_rate_counts() {
    let (pal, full) = (video(25, 1), video(30, 1));
    let media = vec![pal.clone(), full.clone()];
    let mut doc = Document::new(project(media.clone()));
    assert_eq!(
        run(&mut doc, append(&[&full, &pal, &pal])),
        Some(FrameRate::FPS_25)
    );
    let mut doc = Document::new(project(media));
    assert_eq!(run(&mut doc, append(&[&full, &full, &pal])), None);
}

#[test]
fn a_photo_first_and_a_timeline_with_clips_change_no_rate() {
    let (pal, photo) = (video(25, 1), samples::image(2));
    let mut doc = Document::new(project(vec![pal.clone(), photo.clone()]));
    assert_eq!(run(&mut doc, append(&[&photo])), None);
    assert_eq!(run(&mut doc, append(&[&pal])), None);
    assert_eq!(doc.root().settings.frame_rate, FrameRate::FPS_30);
}

#[test]
fn the_edit_is_built_on_the_grid_of_the_new_rate() {
    let pal = video(25, 1);
    let mut doc = Document::new(project(vec![pal.clone()]));
    let old = doc.root().settings.frame_rate;
    // Frame 31 of 30 fps: 1.0333 s, nearest to frame 26 of 25 fps.
    let start = Time::from_frames(31, old);
    let build = |project: &Project| -> Built {
        let rate = project.settings.frame_rate;
        let drop = Placement::Drop {
            track: TrackTarget::New { index: 0 },
            start,
        };
        let placement = if rate == old {
            drop
        } else {
            drop.on_frames(rate)
        };
        let add = AddClips::new(vec![NewClipSource::Media { media: pal.id }], placement);
        let ids = add.clip_ids().to_vec();
        Ok((Box::new(add), ids))
    };
    assert_eq!(run(&mut doc, build), Some(FrameRate::FPS_25));
    let clip = doc.root().clips().next().unwrap();
    assert_eq!(clip.start, Time::from_frames(26, FrameRate::FPS_25));
}

#[test]
fn a_failing_edit_gives_its_error() {
    let doc = Document::new(project(Vec::new()));
    let gone = video(25, 1);
    let result = match_first_footage(doc.root(), append(&[&gone]));
    assert_eq!(result.err(), Some(CommandError::MediaNotFound(gone.id)));
}

#[test]
fn placements_go_to_the_nearest_frame() {
    let rate = FrameRate::FPS_25;
    let frame = rate.frame_duration();
    let off = Time(frame.flicks() * 7 + frame.flicks() / 3);
    let on = Time(frame.flicks() * 7);
    let track = TrackTarget::Existing {
        track: TrackId::new(),
    };
    for (given, expected) in [
        (Placement::Append, Placement::Append),
        (Placement::Insert { at: off }, Placement::Insert { at: on }),
        (
            Placement::Overlay { at: off },
            Placement::Overlay { at: on },
        ),
        (
            Placement::Drop { track, start: off },
            Placement::Drop { track, start: on },
        ),
    ] {
        assert_eq!(given.on_frames(rate), expected);
        assert_eq!(expected.on_frames(rate), expected, "no second change");
    }
}
