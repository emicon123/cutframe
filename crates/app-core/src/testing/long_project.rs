//! A long, realistic project for measurements (design `performance.md` §5): one hour, by default
//! 500 clips. The same clip count always gives the same project, ids included.
//!
//! The media files do not exist: opened in the app, every item is offline.

use std::collections::BTreeMap;

use uuid::Uuid;

use crate::effects::{
    ClipAnimation, ClipAnimations, EffectInstance, EffectInstanceId, EffectRef, EffectSettings,
    ParamValue,
};
use crate::media::{
    AudioStreamInfo, ColorInfo, Fingerprint, HdrInfo, HdrTransfer, MediaAsset, MediaId, MediaInfo,
    MediaKind, MediaPath, Rotation, TRANSFER_HLG, VideoStreamInfo,
};
use crate::model::{
    Clip, ClipFields, ClipId, ClipSource, LinkId, Marker, MarkerId, Project, ProjectId, Rgba8,
    Track, TrackId, TrackKind,
};
use crate::props::{Animated, AudioProps, Easing, Keyframe, Vec2, VisualProps};
use crate::shape::{ShapeKind, ShapeStyle};
use crate::speed_curve::{SpeedCurve, SpeedCurvePreset};
use crate::time::{FrameRate, Rational, Speed, Time};
use crate::transition::Transition;

/// Length of the generated timeline.
pub const LENGTH: Time = Time::from_seconds(3_600);
/// The clip counts the design measures.
pub const CLIPS: usize = 500;
pub const MANY_CLIPS: usize = 1_000;

const VIDEO_LENGTH: Time = Time::from_seconds(600);
const SONG_LENGTH: Time = Time::from_seconds(480);

/// One hour with `clips` clips (a multiple of 100, 100 to 1,000): 60 % on the magnetic main track,
/// 20 % overlays (video, pictures, shapes, adjustments), 12 % titles and 8 % on audio tracks, with
/// transitions, keyframes, effects, animations, speed changes, links and markers.
///
/// # Panics
/// If `clips` is not one of the supported counts.
pub fn long_project(clips: usize) -> Project {
    assert!(
        clips.is_multiple_of(100) && (100..=1_000).contains(&clips),
        "clips must be a multiple of 100 in 100..=1000"
    );
    let mut project = Project::new("Long project");
    let mut generator = Generator {
        random: 0x0c07_f4a3_0e00_0700,
        rate: project.settings.frame_rate,
        media: Media::default(),
    };
    project.id = ProjectId(generator.id());
    project.media = generator.media(clips / 10);

    let main_track = project
        .main_index()
        .expect("a new project has a main track");
    let mut main = project.tracks.remove(main_track);
    main.id = TrackId(generator.id());
    main.clips = generator.main_clips(clips * 3 / 5);
    let detached = generator.detach_sound(&mut main.clips, clips / 25);

    let titles = generator.titles(clips * 3 / 25);
    let looks = generator.adjustments(clips / 25);
    let pictures = generator.pictures(clips * 3 / 50);
    let b_roll = generator.b_roll(clips / 10);
    let songs = generator.songs(clips / 50);
    let voice = generator.voice(clips / 50);

    project.main_track = main.id;
    project.magnetic = true;
    project.tracks = vec![
        generator.track(TrackKind::Text, "Text 1", titles),
        generator.track(TrackKind::Adjustment, "Adjustment 1", looks),
        generator.track(TrackKind::Video, "Video 3", pictures),
        generator.track(TrackKind::Video, "Video 2", b_roll),
        main,
        generator.track(TrackKind::Audio, "Audio 1", detached),
        generator.track(TrackKind::Audio, "Audio 2", voice),
        generator.track(TrackKind::Audio, "Audio 3", songs),
    ];
    project.markers = (1..=12)
        .map(|chapter| Marker {
            id: MarkerId(generator.id()),
            time: Time::from_seconds(chapter * 280),
            label: format!("Chapter {chapter}"),
            color: Rgba8::rgb(0xff, 0xb0, 0x20),
        })
        .collect();
    project
}

/// The imported items by what the clips take from them.
#[derive(Default)]
struct Media {
    videos: Vec<MediaId>,
    images: Vec<MediaId>,
    songs: Vec<MediaId>,
}

struct Generator {
    /// State of a splitmix64 sequence: values and ids.
    random: u64,
    rate: FrameRate,
    media: Media,
}

impl Generator {
    fn next(&mut self) -> u64 {
        self.random = self.random.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.random;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number in `low..=high`.
    fn between(&mut self, low: i64, high: i64) -> i64 {
        low + (self.next() % (high - low + 1) as u64) as i64
    }

    /// An id that looks like the app's own (UUID v7).
    fn id(&mut self) -> Uuid {
        let mut bytes = [0; 16];
        bytes[..8].copy_from_slice(&self.next().to_be_bytes());
        bytes[8..].copy_from_slice(&self.next().to_be_bytes());
        uuid::Builder::from_random_bytes(bytes)
            .with_version(uuid::Version::SortRand)
            .into_uuid()
    }

    fn frames(&self, frames: i64) -> Time {
        Time::from_frames(frames, self.rate)
    }

    fn pick(&mut self, from: &[MediaId]) -> MediaId {
        from[self.next() as usize % from.len()]
    }

    fn track(&mut self, kind: TrackKind, name: &str, clips: Vec<Clip>) -> Track {
        Track {
            id: TrackId(self.id()),
            clips,
            ..Track::new(kind, name)
        }
    }

    // --- media ---

    /// `count` items: 70 % phone videos (4K HEVC HLG and 1080p H.264), 20 % photos, 10 % songs.
    fn media(&mut self, count: usize) -> Vec<MediaAsset> {
        (0..count)
            .map(|index| {
                let kind = match index % 10 {
                    0..7 => MediaKind::Video,
                    7 | 8 => MediaKind::Image,
                    _ => MediaKind::Audio,
                };
                self.asset(index, kind)
            })
            .collect()
    }

    fn asset(&mut self, index: usize, kind: MediaKind) -> MediaAsset {
        let id = MediaId(self.id());
        let uhd = index.is_multiple_of(2);
        let (file, container, duration, video) = match kind {
            MediaKind::Video => {
                self.media.videos.push(id);
                let stream = self.video_stream(uhd);
                (
                    format!("IMG_{index:04}.MOV"),
                    "mov",
                    Some(VIDEO_LENGTH),
                    Some(stream),
                )
            }
            MediaKind::Image => {
                self.media.images.push(id);
                let stream = VideoStreamInfo {
                    codec: "mjpeg".into(),
                    width: 4_032,
                    height: 3_024,
                    frame_rate: None,
                    pixel_format: "yuvj420p".into(),
                    ..self.video_stream(false)
                };
                (format!("IMG_{index:04}.JPG"), "image2", None, Some(stream))
            }
            MediaKind::Audio => {
                self.media.songs.push(id);
                (format!("Song {index}.mp3"), "mp3", Some(SONG_LENGTH), None)
            }
        };
        let audio = match kind {
            MediaKind::Image => Vec::new(),
            _ => vec![AudioStreamInfo {
                stream_index: u32::from(kind == MediaKind::Video),
                codec: if kind == MediaKind::Video {
                    "aac"
                } else {
                    "mp3"
                }
                .into(),
                sample_rate: 48_000,
                channels: 2,
            }],
        };
        MediaAsset {
            id,
            kind,
            path: MediaPath::absolute(format!("C:\\Users\\Example\\Videos\\Holiday 2026\\{file}")),
            fingerprint: Fingerprint {
                size: self.next() % 4_000_000_000,
                modified: 1_763_800_000_000,
                hash: self.id().simple().to_string(),
            },
            info: MediaInfo {
                container: container.into(),
                origin: Time::ZERO,
                duration,
                video,
                audio,
                animated: false,
            },
        }
    }

    fn video_stream(&self, uhd: bool) -> VideoStreamInfo {
        let color = |transfer: &str, primaries: &str| ColorInfo {
            primaries: Some(primaries.into()),
            transfer: Some(transfer.into()),
            matrix: Some(primaries.into()),
            range: Some("tv".into()),
        };
        VideoStreamInfo {
            stream_index: 0,
            codec: if uhd { "hevc" } else { "h264" }.into(),
            width: if uhd { 3_840 } else { 1_920 },
            height: if uhd { 2_160 } else { 1_080 },
            sample_aspect: Rational::ONE,
            rotation: Rotation::None,
            frame_rate: Rational::new(30, 1).ok(),
            pixel_format: if uhd { "yuv420p10le" } else { "yuv420p" }.into(),
            bit_depth: if uhd { 10 } else { 8 },
            color: if uhd {
                color(TRANSFER_HLG, "bt2020nc")
            } else {
                color("bt709", "bt709")
            },
            hdr: uhd.then_some(HdrInfo {
                transfer: HdrTransfer::Hlg,
                mastering_max_nits: None,
                max_cll_nits: None,
                dolby_vision: None,
            }),
        }
    }

    // --- clips ---

    /// A clip of `source` with the props its kind has; the caller adds the rest.
    fn clip(&mut self, name: String, start: i64, frames: i64, source: ClipSource) -> Clip {
        Clip::from(ClipFields {
            id: ClipId(self.id()),
            source,
            ..Clip::color(name, self.frames(start), self.frames(frames), Rgba8::BLACK).into()
        })
    }

    /// A clip of a random video, with its sound.
    fn video(&mut self, start: i64, frames: i64) -> Clip {
        let videos = std::mem::take(&mut self.media.videos);
        let media = self.pick(&videos);
        self.media.videos = videos;
        // Any clip fits after it, also at 350 %.
        let source_in = Time(self.between(0, VIDEO_LENGTH.flicks() / 4));
        let name = format!("IMG_{:04}.MOV", self.between(0, 9_999));
        let source = ClipSource::media_at(media, source_in);
        Clip::from(ClipFields {
            audio: Some(AudioProps::default()),
            ..self.clip(name, start, frames, source).into()
        })
    }

    fn photo(&mut self, start: i64, frames: i64) -> Clip {
        let images = std::mem::take(&mut self.media.images);
        let media = self.pick(&images);
        self.media.images = images;
        let name = format!("IMG_{:04}.JPG", self.between(0, 9_999));
        self.clip(name, start, frames, ClipSource::media_at(media, Time::ZERO))
    }

    /// `count` contiguous clips over the whole hour: mostly video, some photos and cards.
    fn main_clips(&mut self, count: usize) -> Vec<Clip> {
        let slot = LENGTH.to_frames(self.rate) / count as i64;
        let mut clips = Vec::with_capacity(count);
        let mut start = 0;
        let mut shift = 0;
        for index in 0..count {
            // Clips come in pairs of one long and one short, so every second cut is on the grid.
            shift = if index.is_multiple_of(2) {
                self.between(-slot / 3, slot / 3)
            } else {
                -shift
            };
            let frames = slot + shift;
            let mut clip = match index % 20 {
                0 => {
                    let mut photo = self.photo(start, frames);
                    photo.animations.combo = Some(animation("ken-burns", photo.duration));
                    photo
                }
                7 => self.clip(
                    "Card".into(),
                    start,
                    frames,
                    ClipSource::Color {
                        color: Rgba8::rgb(0x20, 0x30, 0x50),
                    },
                ),
                _ => self.video(start, frames),
            };
            self.dress(index, &mut clip);
            if index % 5 == 2 && index + 1 < count {
                clip.transition = Some(self.transition(index));
            }
            clips.push(clip);
            start += frames;
        }
        clips
    }

    /// Speed, looks, keyframes and sound of main clip `index`.
    fn dress(&mut self, index: usize, clip: &mut Clip) {
        let duration = clip.duration;
        let sounds = clip.audio.is_some();
        if let (ClipSource::Media { speed, curve, .. }, true) = (&mut clip.source, sounds) {
            match index % 50 {
                5 | 18 | 31 | 43 => *speed = Speed::new(150).expect("valid speed"),
                26 => *curve = SpeedCurve::build(&SpeedCurvePreset::Montage.points(), duration),
                _ => {}
            }
        }
        if index % 4 == 1 {
            clip.effects.push(self.look("warm-film", 0.8, &[]));
        }
        if index % 6 == 3 {
            let params = [("exposure", 0.1), ("contrast", 0.15), ("saturation", 0.2)];
            clip.effects.push(self.look("adjust", 1.0, &params));
        }
        if index % 25 == 11 {
            clip.effects
                .push(self.look("gaussian-blur", 1.0, &[("radius", 0.02)]));
        }
        if index % 10 == 4
            && let Some(visual) = &mut clip.visual
        {
            visual.scale = keyframes(duration, [Vec2::ONE, Vec2 { x: 1.3, y: 1.3 }, Vec2::ONE]);
            visual.position = keyframes(
                duration,
                [Vec2::ZERO, Vec2 { x: 0.05, y: -0.04 }, Vec2::ZERO],
            );
        }
        if let Some(audio) = &mut clip.audio {
            audio.fade_in = self.frames(3);
            audio.fade_out = self.frames(3);
            if index % 8 == 6 {
                audio.volume = keyframes(duration, [1.0, 0.3, 1.0]);
            }
        }
    }

    fn look(&mut self, id: &str, mix: f32, params: &[(&str, f32)]) -> EffectInstance {
        let settings = EffectSettings {
            params: params
                .iter()
                .map(|&(name, value)| (name.to_owned(), ParamValue::Number(value)))
                .collect(),
            mix: Some(mix),
            lut: None,
        };
        EffectInstance::new(EffectInstanceId(self.id()), effect(id), &settings)
    }

    fn transition(&self, index: usize) -> Transition {
        let (id, params) = match index % 3 {
            0 => (
                "slide",
                BTreeMap::from([("direction".into(), ParamValue::Choice("left".into()))]),
            ),
            1 => ("fade-black", BTreeMap::new()),
            _ => ("cross-dissolve", BTreeMap::new()),
        };
        Transition {
            effect: effect(id),
            duration: self.frames(15),
            params,
        }
    }

    /// Takes the sound of `count` video clips of `main` out into linked audio clips.
    fn detach_sound(&mut self, main: &mut [Clip], count: usize) -> Vec<Clip> {
        let candidates = main
            .iter_mut()
            .skip(1)
            .step_by(3)
            .filter(|c| c.audio.is_some());
        let mut sounds = Vec::with_capacity(count);
        for clip in candidates.step_by(4).take(count) {
            clip.link = Some(LinkId(self.id()));
            sounds.push(Clip::from(ClipFields {
                id: ClipId(self.id()),
                visual: None,
                audio: clip.audio.take(),
                animations: ClipAnimations::default(),
                effects: Vec::new(),
                transition: None,
                ..clip.clone().into()
            }));
        }
        assert_eq!(sounds.len(), count, "enough videos on the main track");
        sounds
    }

    /// `count` clips of `min..=max` seconds spread over the hour, each somewhere in its own part.
    fn spread(
        &mut self,
        count: usize,
        (min, max): (i64, i64),
        mut make: impl FnMut(&mut Self, usize, i64, i64) -> Clip,
    ) -> Vec<Clip> {
        let second = Time::from_seconds(1).to_frames(self.rate);
        let slot = LENGTH.to_frames(self.rate) / count as i64;
        (0..count)
            .map(|index| {
                let frames = self.between(min * second, max * second).min(slot);
                let start = index as i64 * slot + self.between(0, slot - frames);
                make(self, index, start, frames)
            })
            .collect()
    }

    fn titles(&mut self, count: usize) -> Vec<Clip> {
        const TEXTS: [&str; 5] = [
            "Day one",
            "The road to the mountains",
            "Źródło rzeki",
            "What we packed\nand what we forgot",
            "Subscribe for part two",
        ];
        self.spread(count, (3, 6), |this, index, start, frames| {
            let content = TEXTS[index % TEXTS.len()];
            let ClipSource::Text { style, .. } =
                ClipFields::from(Clip::text("", Time::ZERO, LENGTH, content)).source
            else {
                unreachable!("a text clip has a text source");
            };
            let source = ClipSource::Text {
                content: content.into(),
                style,
                words: Vec::new(),
                spans: Vec::new(),
            };
            let mut clip = this.clip(content.replace('\n', " "), start, frames, source);
            if index.is_multiple_of(2) {
                clip.animations.r#in = Some(animation("fade-in", this.frames(15)));
                clip.animations.out = Some(animation("fade-out", this.frames(15)));
            }
            clip
        })
    }

    fn adjustments(&mut self, count: usize) -> Vec<Clip> {
        self.spread(count, (5, 20), |this, _, start, frames| {
            let look = this.look("adjust", 1.0, &[("temperature", 0.2), ("shadows", 0.1)]);
            Clip::from(ClipFields {
                visual: None,
                effects: vec![look],
                ..this
                    .clip(
                        "Adjustment".into(),
                        start,
                        frames,
                        ClipSource::Adjustment {},
                    )
                    .into()
            })
        })
    }

    /// Photos and shapes in turn, moving in.
    fn pictures(&mut self, count: usize) -> Vec<Clip> {
        self.spread(count, (3, 6), |this, index, start, frames| {
            let mut clip = if index.is_multiple_of(2) {
                this.photo(start, frames)
            } else {
                let style = ShapeStyle::new(ShapeKind::Rectangle);
                this.clip("Shape".into(), start, frames, ClipSource::Shape { style })
            };
            clip.animations.r#in = Some(animation("slide-in-left", this.frames(18)));
            clip
        })
    }

    /// Muted picture-in-picture videos; every second one fades with keyframes.
    fn b_roll(&mut self, count: usize) -> Vec<Clip> {
        self.spread(count, (3, 8), |this, index, start, frames| {
            let mut clip = this.video(start, frames);
            clip.audio = None;
            let duration = clip.duration;
            let visual = clip.visual.as_mut().expect("a video clip has a picture");
            visual.scale = Animated::constant(Vec2 { x: 0.4, y: 0.4 });
            visual.position = Animated::constant(Vec2 { x: 0.27, y: -0.27 });
            if index.is_multiple_of(2) {
                visual.opacity = keyframes(duration, [0.0, 1.0, 0.0]);
            }
            clip
        })
    }

    /// Music under the whole hour, with a gap between songs.
    fn songs(&mut self, count: usize) -> Vec<Clip> {
        self.spread(count, (150, 170), |this, index, start, frames| {
            let media = this.media.songs[index % this.media.songs.len()];
            let mut audio = AudioProps {
                volume: Animated::constant(0.25),
                ..AudioProps::default()
            };
            audio.fade_out = this.frames(60);
            Clip::from(ClipFields {
                visual: None,
                audio: Some(audio),
                ..this
                    .clip(
                        format!("Song {index}.mp3"),
                        start,
                        frames,
                        ClipSource::media_at(media, Time::ZERO),
                    )
                    .into()
            })
        })
    }

    /// Voice-over takes: the sound of videos that are not shown.
    fn voice(&mut self, count: usize) -> Vec<Clip> {
        self.spread(count, (10, 40), |this, index, start, frames| {
            Clip::from(ClipFields {
                name: format!("Voiceover {}", index + 1),
                visual: None::<VisualProps>,
                ..this.video(start, frames).into()
            })
        })
    }
}

fn effect(id: &str) -> EffectRef {
    EffectRef {
        id: id.parse().expect("a valid effect id"),
        version: 1,
    }
}

fn animation(id: &str, duration: Time) -> ClipAnimation {
    ClipAnimation {
        effect: effect(id),
        duration,
    }
}

/// `values` at the start, the middle and the end of a clip of `duration`.
fn keyframes<T: Copy>(duration: Time, values: [T; 3]) -> Animated<T> {
    let times = [Time::ZERO, Time(duration.flicks() / 2), duration];
    Animated {
        value: values[0],
        keyframes: times
            .into_iter()
            .zip(values)
            .map(|(time, value)| Keyframe {
                time,
                value,
                easing: Easing::EaseInOut,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serialization::{from_json, to_json};

    #[test]
    fn it_is_an_hour_of_valid_clips_that_survive_save_and_load() {
        for count in [CLIPS, MANY_CLIPS] {
            let project = long_project(count);
            assert_eq!(project.validate(), Ok(()), "{count} clips");
            assert_eq!(project.clips().count(), count);
            assert_eq!(project.duration(), LENGTH);
            assert_eq!(from_json(&to_json(&project)).expect("loads"), project);
        }
    }

    #[test]
    fn it_is_the_same_every_time_and_has_the_planned_mix() {
        let project = long_project(CLIPS);
        assert_eq!(project, long_project(CLIPS));
        let on = |kind: TrackKind| -> usize {
            let tracks = project.tracks.iter().filter(|t| t.kind == kind);
            tracks.map(|t| t.clips.len()).sum()
        };
        assert_eq!(project.main().expect("main").clips.len(), 300);
        assert_eq!(on(TrackKind::Video) + on(TrackKind::Adjustment), 400);
        assert_eq!((on(TrackKind::Text), on(TrackKind::Audio)), (60, 40));
        let having = |test: fn(&Clip) -> bool| project.clips().filter(|c| test(c)).count();
        assert!(having(|c| c.transition.is_some()) >= 50);
        assert!(having(|c| !c.effects.is_empty()) >= 100);
        assert!(having(|c| c.link.is_some()) == 40);
        assert!(having(|c| c.curve().is_some()) >= 5);
    }

    /// Writes the project to the file `CUTFRAME_LONG_PROJECT_OUT`, with `CUTFRAME_LONG_PROJECT_CLIPS`
    /// clips (500), to open it in the app and measure the UI.
    #[test]
    #[ignore = "writes a project file; needs CUTFRAME_LONG_PROJECT_OUT"]
    fn write_long_project() {
        let Some(path) = std::env::var_os("CUTFRAME_LONG_PROJECT_OUT") else {
            eprintln!("skipped: CUTFRAME_LONG_PROJECT_OUT is not set");
            return;
        };
        let count = std::env::var("CUTFRAME_LONG_PROJECT_CLIPS")
            .map_or(CLIPS, |n| n.parse().expect("a clip count"));
        std::fs::write(&path, to_json(&long_project(count))).expect("write the project file");
        eprintln!("{count} clips written to {}", path.display());
    }
}
