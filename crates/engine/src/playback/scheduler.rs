//! The decode-ahead scheduler's lookahead (playback.md §7): which video clips start within the
//! next 1.5 s of playback (0.5 s while GPU memory is critical, `crate::budget`; times the rate,
//! wrapping at the loop end) and which source time each needs first. The render thread hands the result to the reader pool
//! (`ReaderPool::prime`), which pre-seeks a reader for each one. Pure.
//!
//! A clip that continues its predecessor on the same track in the source needs nothing: the
//! reader of the previous clip gets there by decoding on (a split point, also of a reversed clip,
//! whose reverse reader continues downwards; a freeze frame inserted at a split point and the
//! half after it). Reversed clips are primed at their first sample time, near the end of their
//! source range, on a reverse reader (`clip-speed-audio.md` §5.2); freeze frames at their
//! source time.
//!
//! A clip with an incoming transition (design `effects.md` §5.4) starts at the window start,
//! before its own start: it is primed for its handle's first sample time there, also when it
//! continues the previous clip's source (both sides are drawn at once, so the left clip's reader
//! cannot serve it). The left clip's reader simply decodes on into its own handle.
//!
//! A compound clip (design `compound-group-speed-curves.md` §4.6) that starts needs what shows
//! inside it then; while it plays forward, the clips that start inside it are looked for in the
//! part of its timeline that the lookahead covers.

use app_core::media::MediaKind;
use app_core::placement::video_sampling;
use app_core::transition::active_transition;
use app_core::{
    Clip, ClipSource, FrameRate, MediaAsset, MediaId, Project, Time, TimelineRef, Track, TrackKind,
};

use super::transport::Rate;
use crate::render::Pace;

/// How far ahead the scheduler looks at 1x while memory allows it.
pub const LOOKAHEAD: Time = Time(app_core::FLICKS_PER_SECOND * 3 / 2);

/// A clip that starts soon and needs a primed reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Need {
    pub media: MediaId,
    /// The sample time of the clip's first frame (as `build_plan` will ask for it).
    pub sample_time: Time,
    /// How many source frames next to it are needed too ([`app_core::FrameWork::neighbours`]).
    pub neighbours: (u8, u8),
    /// How the clip's source moves (which reader direction serves it).
    pub pace: Pace,
    /// Timeline time at which the clip starts (after a loop wrap: in the next loop).
    pub starts: Time,
}

/// The clips of `project` that start within `ahead` (at 1x; [`LOOKAHEAD`]) after `t` while
/// playing at `rate`, earliest first, into `needs` (cleared first). Nothing in reverse: reverse playback is a timed
/// scrub, one request per presented frame.
pub fn lookahead(
    project: &Project,
    t: Time,
    rate: Rate,
    looping: bool,
    ahead: Time,
    needs: &mut Vec<Need>,
) {
    needs.clear();
    if !rate.is_forward() {
        return;
    }
    let span = Time(ahead.flicks() * i64::from(rate.get()));
    let end = t + span;
    let duration = project.duration();
    let drawn = |t| first_frame_from(t, project.settings.frame_rate);
    let root = |out| Level {
        project,
        timeline: project.timeline(),
        drawn: &drawn,
        out,
        outer: Pace::NORMAL,
    };
    root(&|t| t).starting(t, end, false, needs);
    if looping && duration > Time::ZERO && end > duration {
        // After the wrap the clips at 0 start too.
        let rest = (end - duration).min(duration);
        root(&|t| t + duration).starting(Time::ZERO, rest, true, needs);
    }
    needs.sort_by_key(|need| need.starts);
}

/// A timeline (the project's, or one inside a compound) and how its times relate to the project
/// frames that show it.
struct Level<'a> {
    project: &'a Project,
    timeline: TimelineRef<'a>,
    /// The time of this timeline that the first project frame at or after a time of it shows.
    drawn: &'a dyn Fn(Time) -> Time,
    /// The time on the project's timeline (for [`Need::starts`]) of a time of this one.
    out: &'a dyn Fn(Time) -> Time,
    /// The pace of the compound around it.
    outer: Pace,
}

impl<'a> Level<'a> {
    /// The tracks that decode video.
    fn tracks(&self) -> impl Iterator<Item = &'a Track> + use<'a> {
        let main = self.timeline.main_index();
        let drawn = main.map_or(self.timeline.tracks.len(), |main| main + 1);
        self.timeline.tracks[..drawn]
            .iter()
            .filter(|track| track.kind == TrackKind::Video && !track.hidden)
    }

    /// The needs of clips first drawn in `(from, to]` (`[from, to]` when `inclusive`).
    fn starting(&self, from: Time, to: Time, inclusive: bool, needs: &mut Vec<Need>) {
        let rate = self.project.settings.frame_rate;
        for track in self.tracks() {
            // A window starts at or after its left clip's start, so clips starting before `from`
            // are never first drawn after it; compounds that go on may hold clips that are.
            let first = track.clips.partition_point(|c| c.end() <= from);
            for (index, clip) in track.clips.iter().enumerate().skip(first) {
                let previous = index.checked_sub(1).map(|i| &track.clips[i]);
                // Where the clip is first drawn: its window start when a transition leads into it.
                let incoming = previous.and_then(|left| {
                    let transition = left.transition.as_ref()?;
                    (left.end() == clip.start).then(|| transition.window(left.end()).0)
                });
                let starts = incoming.unwrap_or(clip.start);
                if starts > to {
                    break;
                }
                let begins = starts > from || (inclusive && starts == from);
                if let Some(timeline) = clip.source.timeline() {
                    if begins {
                        self.shown(clip, (self.drawn)(starts), (self.out)(starts), needs);
                    }
                    let shown_from = if begins { starts } else { from };
                    self.inside(clip, timeline.view(), shown_from, to, needs);
                } else if begins
                    && (incoming.is_some()
                        || !previous.is_some_and(|left| continues(left, clip, rate)))
                {
                    self.shown(clip, (self.drawn)(starts), (self.out)(starts), needs);
                }
            }
        }
    }

    /// The needs of clips that start inside the compound `clip` while `(from, to]` plays. None
    /// inside a reversed one, whose readers would have to start at the end.
    fn inside(
        &self,
        clip: &Clip,
        timeline: TimelineRef<'_>,
        from: Time,
        to: Time,
        needs: &mut Vec<Need>,
    ) {
        let frame = self.project.settings.frame_rate.frame_duration();
        let last = to.min(clip.end() - Time(1));
        if clip.reversed() || last < from {
            return;
        }
        let nested = |t| clip.nested_frame_time(t, frame).unwrap_or(Time::ZERO);
        // The timeline time that first shows a nested time.
        let shows = |s| clip.start + clip.offset_of_content(s);
        Level {
            project: self.project,
            timeline,
            drawn: &|s| nested((self.drawn)(shows(s))),
            out: &|s| (self.out)(shows(s)),
            outer: Pace::of(clip, from).within(self.outer),
        }
        .starting(nested(from), nested(last), false, needs);
    }

    /// The needs of `clip` (all that shows, for a compound) drawn at `t`, which happens at
    /// project time `starts`.
    fn shown(&self, clip: &Clip, t: Time, starts: Time, needs: &mut Vec<Need>) {
        let frame = self.project.settings.frame_rate.frame_duration();
        let pace = Pace::of(clip, t).within(self.outer);
        if let Some(timeline) = clip.source.timeline() {
            let Some(nested) = clip.nested_frame_time(t, frame) else {
                return;
            };
            let level = Level {
                timeline: timeline.view(),
                outer: pace,
                ..*self
            };
            for track in level.tracks() {
                if let Some(active) = active_transition(track, nested) {
                    level.shown(active.left, nested, starts, needs);
                    level.shown(active.right, nested, starts, needs);
                } else if let Some(clip) = track
                    .clips
                    .iter()
                    .find(|c| c.start <= nested && nested < c.end())
                {
                    level.shown(clip, nested, starts, needs);
                }
            }
            return;
        }
        let (ClipSource::Media { media, .. } | ClipSource::Freeze { media, .. }) = clip.source
        else {
            return;
        };
        let Some(asset) = video_asset(self.project, media) else {
            return;
        };
        if let Some(sampling) = video_sampling(asset, clip, t, frame, pace.speed()) {
            let need = Need {
                media,
                sample_time: sampling.time,
                neighbours: sampling.work.neighbours(),
                pace,
                starts,
            };
            needs.push(need);
            // With it the pixels where objects were taken out.
            let patches = self.project.removals_of(clip);
            let shown = patches.filter(|r| (r.start..r.end).contains(&sampling.time));
            needs.extend(shown.map(|removal| Need {
                media: removal.patch,
                sample_time: sampling.time - removal.start,
                ..need
            }));
            // And its larger picture.
            let larger = self.project.upscale_of(clip);
            let shown = larger.filter(|u| (u.start..u.end).contains(&sampling.time));
            needs.extend(shown.map(|upscale| Need {
                media: upscale.enhanced,
                sample_time: sampling.time - upscale.start,
                ..need
            }));
        }
    }
}

fn video_asset(project: &Project, media: MediaId) -> Option<&MediaAsset> {
    project
        .media_asset(media)
        .filter(|asset| asset.kind == MediaKind::Video && asset.info.video.is_some())
}

/// The first project frame whose start lies inside `clip`.
fn first_frame(clip: &Clip, rate: FrameRate) -> Time {
    first_frame_from(clip.start, rate)
}

/// The first project frame that starts at or after `t`.
fn first_frame_from(t: Time, rate: FrameRate) -> Time {
    let frame = rate.frame_duration().flicks();
    let n = t.flicks().div_euclid(frame) + i64::from(t.flicks().rem_euclid(frame) != 0);
    Time::from_frames(n, rate)
}

/// The last project frame whose start lies inside `clip`.
fn last_frame(clip: &Clip, rate: FrameRate) -> Time {
    Time::from_frames((clip.end() - Time(1)).to_frames(rate), rate)
}

/// `next` follows `previous` directly in the timeline and continues it in the same media's
/// source, in the direction the reader of `previous` decodes: from the last sample time of
/// `previous` to the first of `next` is at most two project frames of source (at the cut, the
/// larger of what the two clips play in that time), forward for forward and freeze clips, downwards for reversed ones. One flick
/// back is allowed (the rounding of a split at a speed other than 1x).
fn continues(previous: &Clip, next: &Clip, rate: FrameRate) -> bool {
    if previous.end() != next.start
        || previous.source.media().is_none()
        || previous.source.media() != next.source.media()
        || previous.reversed() != next.reversed()
    {
        return false;
    }
    let frame = rate.frame_duration();
    let (Some(last), Some(first)) = (
        previous.frame_sample_time(last_frame(previous, rate), frame),
        next.frame_sample_time(first_frame(next, rate), frame),
    ) else {
        return false;
    };
    let two = Time(2 * frame.flicks());
    let step = previous
        .source_advance(previous.duration - two, two)
        .max(next.source_advance(Time::ZERO, two));
    let gap = if next.reversed() {
        last - first
    } else {
        first - last
    };
    gap >= -Time(1) && gap <= step
}

#[cfg(test)]
mod tests {
    use app_core::media::samples;
    use app_core::{ClipFields, FLICKS_PER_SECOND, Rgba8};

    use super::*;

    fn s(seconds: f64) -> Time {
        Time((seconds * FLICKS_PER_SECOND as f64).round() as i64)
    }

    fn media_clip(media: MediaId, start: Time, duration: Time, source_in: Time) -> Clip {
        Clip::from(ClipFields {
            source: ClipSource::media_at(media, source_in),
            ..Clip::color("V", start, duration, Rgba8::BLACK).into()
        })
    }

    fn need(media: MediaId, sample_time: Time, starts: Time) -> Need {
        Need {
            media,
            sample_time,
            neighbours: (0, 0),
            pace: Pace::NORMAL,
            starts,
        }
    }

    /// One video media; the main track holds `clips` as (start, duration, source_in) seconds.
    fn one_media(clips: &[(f64, f64, f64)]) -> (Project, MediaId) {
        let mut project = Project::new("Test");
        let asset = samples::video(1);
        let media = asset.id;
        project.media.push(asset);
        let main = project.main_index().unwrap();
        for &(start, duration, source_in) in clips {
            project.tracks[main]
                .clips
                .push(media_clip(media, s(start), s(duration), s(source_in)));
        }
        (project, media)
    }

    fn needs(project: &Project, t: f64, rate: i8, looping: bool) -> Vec<Need> {
        let mut needs = Vec::new();
        lookahead(
            project,
            s(t),
            Rate::new(rate).unwrap(),
            looping,
            LOOKAHEAD,
            &mut needs,
        );
        needs
    }

    const HALF: i64 = FLICKS_PER_SECOND / 60;

    #[test]
    fn a_jump_cut_in_the_window_needs_a_primed_reader() {
        // 0..2 s plays source 0..2, 2..4 s jumps to source 10..12.
        let (project, media) = one_media(&[(0.0, 2.0, 0.0), (2.0, 2.0, 10.0)]);
        assert_eq!(needs(&project, 0.0, 1, false), [], "the cut is 2 s away");
        assert_eq!(
            needs(&project, 0.6, 1, false),
            [need(media, s(10.0) + Time(HALF), s(2.0))]
        );
        // The active clip itself needs nothing.
        assert_eq!(needs(&project, 2.0, 1, false), []);
        // At 2x the window is 3 s.
        assert_eq!(needs(&project, 0.1, 1, false), []);
        assert_eq!(needs(&project, 0.1, 2, false).len(), 1);
        assert_eq!(
            needs(&project, 0.6, -1, false),
            [],
            "reverse is a timed scrub"
        );
    }

    #[test]
    fn a_larger_picture_is_needed_with_its_video() {
        let (mut project, media) = one_media(&[(0.0, 2.0, 0.0), (2.0, 2.0, 10.0)]);
        let enhanced = samples::video(2);
        let upscale = app_core::Upscale {
            id: app_core::UpscaleId::new(),
            media,
            source_hash: project.media[0].fingerprint.hash.clone(),
            enhanced: enhanced.id,
            start: s(9.0),
            end: s(13.0),
            picture: (1920, 1080),
            output: (3840, 2160),
        };
        project.media.push(enhanced);
        let main = project.main_index().unwrap();
        let visual = project.tracks[main].clips[1].visual.get_or_insert_default();
        visual.upscale = Some(upscale.id);
        project.upscales.push(upscale.clone());
        let source = need(media, s(10.0) + Time(HALF), s(2.0));
        let larger = need(upscale.enhanced, s(1.0) + Time(HALF), s(2.0));
        assert_eq!(needs(&project, 0.6, 1, false), [source, larger]);
        // Not outside the stretch that has one.
        project.upscales[0].start = s(11.0);
        assert_eq!(needs(&project, 0.6, 1, false), [source]);
    }

    #[test]
    fn a_split_point_continues_the_reader() {
        // A split at 2 s: the second half continues the source.
        let (project, _) = one_media(&[(0.0, 2.0, 5.0), (2.0, 2.0, 7.0)]);
        assert_eq!(needs(&project, 1.0, 1, false), []);
        // A gap in the timeline is a new start even with continuous source times.
        let (project, _) = one_media(&[(0.0, 2.0, 5.0), (2.5, 2.0, 7.0)]);
        assert_eq!(needs(&project, 1.0, 1, false).len(), 1);
    }

    #[test]
    fn the_window_wraps_at_the_loop_end() {
        let (project, media) = one_media(&[(0.0, 2.0, 3.0), (2.0, 2.0, 0.0)]);
        // 0.5 s before the end: the clip at 0 starts the next loop 0.5 s from now.
        let wrapped = needs(&project, 3.5, 1, true);
        assert_eq!(wrapped, [need(media, s(3.0) + Time(HALF), s(4.0))]);
        assert_eq!(needs(&project, 3.5, 1, false), []);
    }

    #[test]
    fn hidden_tracks_images_and_colour_clips_need_nothing() {
        let (mut project, _) = one_media(&[(0.0, 1.0, 0.0)]);
        let image = samples::image(2);
        let image_id = image.id;
        project.media.push(image);
        let main = project.main_index().unwrap();
        project.tracks[main]
            .clips
            .push(media_clip(image_id, s(1.0), s(1.0), Time::ZERO));
        project.tracks[main]
            .clips
            .push(Clip::color("C", s(2.0), s(1.0), Rgba8::BLACK));
        assert_eq!(needs(&project, 0.5, 2, false), []);

        let (mut project, _) = one_media(&[(0.0, 1.0, 0.0), (1.0, 1.0, 9.0)]);
        project.tracks[main].hidden = true;
        assert_eq!(needs(&project, 0.5, 1, false), []);
    }

    #[test]
    fn a_clip_off_the_frame_grid_starts_at_its_first_whole_frame() {
        let frame = FLICKS_PER_SECOND / 30;
        let (project, media) = one_media(&[(0.0, 1.0, 0.0)]);
        let mut project = project;
        let main = project.main_index().unwrap();
        // Starts a third of a frame into frame 30.
        project.tracks[main].clips.push(media_clip(
            media,
            Time(30 * frame + frame / 3),
            s(1.0),
            s(4.0),
        ));
        let need = needs(&project, 0.5, 1, false)[0];
        assert_eq!(
            need.sample_time,
            s(4.0) + Time(frame - frame / 3) + Time(HALF)
        );
    }

    fn set_source(clip: &mut Clip, speed: u16, reverse: bool) {
        if let ClipSource::Media {
            speed: ref mut clip_speed,
            reverse: ref mut clip_reverse,
            ..
        } = clip.source
        {
            *clip_speed = app_core::Speed::new(speed).unwrap();
            *clip_reverse = reverse;
        }
    }

    /// A clip of `project`'s main track split at `at` seconds, both halves with the source
    /// mapping the split gives (`Clip::sub_source`).
    fn split(project: &mut Project, at: f64) {
        let main = project.main_index().unwrap();
        let clip = project.tracks[main].clips.pop().unwrap();
        let offset = s(at) - clip.start;
        let rest = clip.duration - offset;
        let mut left = clip.clone();
        left.duration = offset;
        let mut right = clip.clone();
        right.start = clip.start + offset;
        right.duration = rest;
        for (half, (from, length)) in [
            (&mut left, (Time::ZERO, offset)),
            (&mut right, (offset, rest)),
        ] {
            half.source = clip.sub_source(from, length);
        }
        project.tracks[main].clips.extend([left, right]);
    }

    #[test]
    fn reversed_clips_are_primed_near_their_source_end_and_their_halves_continue() {
        // A jump cut to a reversed clip of source 10..12 s at 2 s.
        let (mut project, _) = one_media(&[(0.0, 2.0, 0.0), (2.0, 2.0, 10.0)]);
        let main = project.main_index().unwrap();
        set_source(&mut project.tracks[main].clips[1], 100, true);
        let first = needs(&project, 0.6, 1, false);
        assert_eq!(first.len(), 1);
        assert_eq!(
            first[0].pace,
            Pace::Reverse {
                speed: app_core::Speed::NORMAL
            }
        );
        // The first frame shows the end of the range: 12 s - 1 flick - half a frame.
        assert_eq!(first[0].sample_time, s(12.0) - Time(1) - Time(HALF));

        // Split in the middle (also at 2x): the second half continues downwards.
        for speed in [100, 200, 50] {
            let (mut project, _) = one_media(&[(0.0, 4.0, 10.0)]);
            set_source(&mut project.tracks[main].clips[0], speed, true);
            split(&mut project, 1.7);
            assert_eq!(needs(&project, 1.0, 1, false), [], "{speed}%");
        }
        // A forward split at a speed other than 1x continues too (one flick of rounding).
        let (mut project, _) = one_media(&[(0.0, 4.0, 10.0)]);
        set_source(&mut project.tracks[main].clips[0], 150, false);
        split(&mut project, 1.7);
        assert_eq!(needs(&project, 1.0, 1, false), []);
        // A reversed half after a forward half does not.
        let (mut project, _) = one_media(&[(0.0, 4.0, 10.0)]);
        split(&mut project, 2.0);
        set_source(&mut project.tracks[main].clips[1], 100, true);
        assert_eq!(needs(&project, 1.0, 1, false).len(), 1);
    }

    #[test]
    fn halves_of_a_curved_clip_continue_and_a_cut_is_primed_at_its_speed() {
        for reverse in [false, true] {
            for at in [0.5, 1.7, 2.0, 3.0] {
                let (mut project, _) = one_media(&[(0.0, 4.0, 10.0)]);
                let main = project.main_index().unwrap();
                let clip = &mut project.tracks[main].clips[0];
                set_source(clip, 100, reverse);
                if let ClipSource::Media { ref mut curve, .. } = clip.source {
                    let points = app_core::SpeedCurvePreset::Montage.points();
                    *curve = app_core::SpeedCurve::build(&points, s(4.0));
                }
                split(&mut project, at);
                assert_eq!(needs(&project, at - 0.4, 1, false), [], "{at} {reverse}");
                // Without the first half the second starts cold: primed where the map says.
                let clips = &mut project.tracks[main].clips;
                clips[0] = Clip::color("C", Time::ZERO, s(at), Rgba8::BLACK);
                let right = clips[1].clone();
                let need = needs(&project, at - 0.4, 1, false);
                assert_eq!(need.len(), 1);
                assert_eq!(
                    need[0].sample_time,
                    right.source_time(s(at) + Time(HALF)).unwrap()
                );
                let speed = right.speed_at(s(at));
                assert_eq!(
                    need[0].pace,
                    if reverse {
                        Pace::Reverse { speed }
                    } else {
                        Pace::Forward { speed }
                    }
                );
            }
        }
    }

    #[test]
    fn freeze_frames_are_primed_unless_they_continue_a_split_point() {
        let (mut project, media) = one_media(&[(0.0, 2.0, 0.0)]);
        let main = project.main_index().unwrap();
        let freeze = |start: f64, source_time: f64| {
            Clip::from(ClipFields {
                source: ClipSource::Freeze {
                    media,
                    source_time: s(source_time),
                },
                ..Clip::color("F", s(start), s(1.0), Rgba8::BLACK).into()
            })
        };
        // A freeze of source 7 s after a clip that ends at source 2 s: primed, still.
        project.tracks[main].clips.push(freeze(2.0, 7.0));
        assert_eq!(
            needs(&project, 1.0, 1, false),
            [Need {
                media,
                sample_time: s(7.0),
                neighbours: (0, 0),
                pace: Pace::Still,
                starts: s(2.0)
            }]
        );
        // Inserted at the split point (the frame under the playhead, InsertFreezeFrame), and the
        // right half after it: one reader goes on through all three.
        let (mut project, media) = one_media(&[(0.0, 4.0, 0.0)]);
        let frame = FrameRate::FPS_30.frame_duration();
        let shown = project.tracks[main].clips[0].frame_sample_time(s(2.0), frame);
        split(&mut project, 2.0);
        let mut right = project.tracks[main].clips.pop().unwrap();
        right.start = s(3.0);
        let mut still = freeze(2.0, 0.0);
        still.source = ClipSource::Freeze {
            media,
            source_time: shown.unwrap(),
        };
        project.tracks[main].clips.extend([still, right]);
        assert_eq!(needs(&project, 1.0, 1, false), []);
        assert_eq!(needs(&project, 2.5, 1, false), []);
    }

    fn with_transition(project: &mut Project, seconds: f64) {
        let main = project.main_index().unwrap();
        project.tracks[main].clips[0].transition = Some(app_core::Transition {
            effect: app_core::effects::EffectRef {
                id: "cross-dissolve".parse().unwrap(),
                version: 1,
            },
            duration: s(seconds),
            params: Default::default(),
        });
    }

    #[test]
    fn a_clip_with_an_incoming_transition_is_primed_for_its_handle_at_the_window_start() {
        // A jump cut at 2 s to source 3 s (of 5 s) with a 1 s transition: the window starts at
        // 1.5 s, where the right clip shows source 2.5 s.
        let (mut project, media) = one_media(&[(0.0, 2.0, 0.0), (2.0, 2.0, 3.0)]);
        with_transition(&mut project, 1.0);
        assert_eq!(
            needs(&project, 0.1, 1, false),
            [need(media, s(2.5) + Time(HALF), s(1.5))]
        );
        assert_eq!(needs(&project, 1.5, 1, false), [], "the window has started");
        // Without handle media the first frame is the held first frame.
        let (mut project, media) = one_media(&[(0.0, 2.0, 0.0), (2.0, 2.0, 0.2)]);
        with_transition(&mut project, 1.0);
        assert_eq!(
            needs(&project, 0.1, 1, false),
            [need(media, Time::ZERO, s(1.5))]
        );
    }

    #[test]
    fn a_split_point_with_a_transition_needs_a_second_reader() {
        // Both halves are drawn at once inside the window: the left reader cannot serve both.
        let (mut project, media) = one_media(&[(0.0, 2.0, 1.0), (2.0, 2.0, 3.0)]);
        assert_eq!(needs(&project, 1.0, 1, false), []);
        with_transition(&mut project, 1.0);
        assert_eq!(
            needs(&project, 1.0, 1, false),
            [need(media, s(2.5) + Time(HALF), s(1.5))]
        );
    }

    /// `project` with everything after its first clip in one compound, which `change` edits.
    fn with_compound(project: &Project, change: impl Fn(&mut Clip)) -> Project {
        use app_core::command::{CombineClips, Command};
        let clips: Vec<_> = project.clips().skip(1).map(|c| c.id).collect();
        let mut combined = project.clone();
        CombineClips::new(clips, "Compound")
            .apply(&mut combined)
            .expect("combine");
        let main = combined.main_index().unwrap();
        change(&mut combined.tracks[main].clips[1]);
        combined
    }

    #[test]
    fn clips_inside_a_compound_are_primed_like_clips_on_the_timeline() {
        // The compound starts at 2 s and has a jump cut at 4 s.
        let (plain, _) = one_media(&[(0.0, 2.0, 0.0), (2.0, 2.0, 3.0), (4.0, 2.0, 1.0)]);
        let project = with_compound(&plain, |_| {});
        for at in [0.0, 0.6, 1.9, 2.0, 2.7, 3.9, 4.0] {
            assert_eq!(
                needs(&project, at, 1, false),
                needs(&plain, at, 1, false),
                "at {at} s"
            );
        }
        assert_eq!(needs(&project, 2.7, 1, false).len(), 1, "the cut inside");

        // At 2x the cut inside comes 1 s after the compound's start.
        let fast = with_compound(&plain, |clip| {
            clip.duration = s(2.0);
            let ClipSource::Compound { speed, .. } = &mut clip.source else {
                panic!("a compound");
            };
            *speed = app_core::Speed::new(200).unwrap();
        });
        let inside = needs(&fast, 2.5, 1, false);
        assert_eq!(inside.len(), 1);
        assert!((inside[0].starts - s(3.0)).flicks().abs() <= 2 * HALF);
        assert_eq!(
            inside[0].pace,
            Pace::Forward {
                speed: app_core::Speed::new(200).unwrap()
            }
        );
        // Backwards only the compound's start is primed.
        let reversed = with_compound(&plain, |clip| {
            let ClipSource::Compound { reverse, .. } = &mut clip.source else {
                panic!("a compound");
            };
            *reverse = true;
        });
        assert_eq!(needs(&reversed, 0.6, 1, false).len(), 1);
        assert_eq!(needs(&reversed, 2.7, 1, false), []);
    }
}
