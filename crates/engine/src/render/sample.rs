//! One frame of one clip for auto adjust (design `effects.md`, task 0540 §C): the clip alone,
//! its own effects, transform, keyframes and animations left out, filling a frame 256 pixels wide
//! with the project's aspect, read back as RGBA8.
//!
//! Deviation from §C: it renders through an [`OfflineRenderer`] on the caller's thread (a job
//! worker) instead of a `PreviewHandle::sample_clip` message to the preview thread, so the
//! preview never stalls and the frame is exact (`FetchPolicy::Exact`).

use std::sync::Arc;

use app_core::props::{FitMode, VisualProps};
use app_core::{ClipId, Project, Time, Track, TrackKind};

use super::GpuContext;
use super::offline::{FailedMedia, OfflineOptions, OfflineRenderer, OutputFormat, RenderedFrame};

/// Width of the sampled frame in pixels.
pub const SAMPLE_WIDTH: u32 = 256;

/// A sampled frame: tight RGBA8 rows, top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampledFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The project that shows only `clip` of `project` at its own times, or `None` when the clip
/// does not exist or shows no media (colour, text and adjustment clips).
pub fn sample_project(project: &Project, clip: ClipId) -> Option<Project> {
    let (_, source) = project.clip(clip)?;
    source.source.media()?;
    let mut clip = source.clone();
    clip.effects.clear();
    clip.animations = Default::default();
    clip.visual = Some(VisualProps {
        fit: FitMode::Fill,
        ..VisualProps::default()
    });
    clip.link = None;
    clip.transition = None;
    let mut sample = project.clone();
    let track = Track {
        clips: vec![clip],
        ..Track::new(TrackKind::Video, "Sample")
    };
    sample.main_track = track.id;
    sample.tracks = vec![track];
    sample.background = Default::default();
    Some(sample)
}

/// Renders `clip` of `project` at `at` (clamped into the clip) on `gpu`. `None` when the clip
/// shows no media, or its media is offline or does not decode. Blocks while decoding: call it
/// from a worker.
pub fn sample_clip(
    gpu: Arc<GpuContext>,
    project: &Project,
    clip: ClipId,
    at: Time,
) -> Option<SampledFrame> {
    let sample = sample_project(project, clip)?;
    let source = &sample.tracks[0].clips[0];
    let rate = sample.settings.frame_rate;
    let first = source.start.to_frames(rate);
    let last = (source.end() - Time(1)).to_frames(rate).max(first);
    let n = at.to_frames(rate).clamp(first, last);
    let (w, h) = (sample.settings.width.max(1), sample.settings.height.max(1));
    let width = SAMPLE_WIDTH;
    let height = ((u64::from(width) * u64::from(h)) / u64::from(w)).clamp(1, 4096) as u32;
    let mut renderer = OfflineRenderer::new(
        gpu,
        OfflineOptions {
            max_readers: 1,
            max_hw_readers: 1,
            below_normal_priority: true,
            failed_media: FailedMedia::Error,
        },
    );
    match renderer.render_frame(&sample, n, (width, height), OutputFormat::Rgba8) {
        Ok(RenderedFrame::Rgba8(rgba)) => Some(SampledFrame {
            width,
            height,
            rgba: rgba.to_vec(),
        }),
        Ok(RenderedFrame::Gpu(_)) => None,
        Err(err) => {
            tracing::warn!(%err, ?clip, "cannot sample the clip");
            None
        }
    }
}

/// Longest side of the frame [`pick_color`] renders, in pixels.
pub const PICK_LONG_SIDE: u32 = 960;

/// The project that shows only `clip` of `project` where it is, with its transform, keyframes
/// and animations but without its effects (so a chroma key does not hide the colour being
/// picked; design `compositing.md` §4). `None` when the clip does not exist or draws nothing.
pub fn pick_project(project: &Project, clip: ClipId) -> Option<Project> {
    let (_, source) = project.clip(clip)?;
    source.visual.as_ref()?;
    let mut clip = source.clone();
    clip.effects.clear();
    clip.link = None;
    clip.transition = None;
    let mut sample = project.clone();
    let track = Track {
        clips: vec![clip],
        ..Track::new(TrackKind::Video, "Pick")
    };
    sample.main_track = track.id;
    sample.tracks = vec![track];
    sample.background = Default::default();
    Some(sample)
}

/// The colour of `clip` (alone, effects left out) at canvas pixel `point` of the frame at `at`
/// (clamped into the clip): the chroma key's colour picker. `None` when the clip draws nothing
/// there (outside its picture, offline media) or does not exist. Blocks while decoding: call it
/// from a worker.
pub fn pick_color(
    gpu: Arc<GpuContext>,
    project: &Project,
    clip: ClipId,
    at: Time,
    point: (f32, f32),
) -> Option<app_core::Rgba8> {
    let sample = pick_project(project, clip)?;
    let source = &sample.tracks[0].clips[0];
    let rate = sample.settings.frame_rate;
    let first = source.start.to_frames(rate);
    let last = (source.end() - Time(1)).to_frames(rate).max(first);
    let n = at.to_frames(rate).clamp(first, last);
    let (w, h) = (sample.settings.width.max(1), sample.settings.height.max(1));
    let scale = (PICK_LONG_SIDE as f32 / w.max(h) as f32).min(1.0);
    let size = (
        ((w as f32 * scale).round() as u32).max(1),
        ((h as f32 * scale).round() as u32).max(1),
    );
    let (px, py) = (point.0 * scale, point.1 * scale);
    if !(px >= 0.0 && py >= 0.0 && px < size.0 as f32 && py < size.1 as f32) {
        return None;
    }
    let mut renderer = OfflineRenderer::new(
        gpu,
        OfflineOptions {
            // One is enough unless the clip is a compound.
            max_readers: 4,
            max_hw_readers: 1,
            below_normal_priority: true,
            failed_media: FailedMedia::Error,
        },
    );
    match renderer.render_frame(&sample, n, size, OutputFormat::Rgba8) {
        Ok(RenderedFrame::Rgba8(rgba)) => {
            let at = ((py as usize) * size.0 as usize + px as usize) * 4;
            let p = rgba.get(at..at + 4)?;
            Some(app_core::Rgba8 {
                r: p[0],
                g: p[1],
                b: p[2],
                a: 255,
            })
        }
        Ok(RenderedFrame::Gpu(_)) => None,
        Err(err) => {
            tracing::warn!(%err, ?clip, "cannot pick a colour of the clip");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use app_core::effects::{EffectInstance, EffectInstanceId, EffectRef, EffectSettings};
    use app_core::media::samples;
    use app_core::{Clip, ClipFields, ClipSource, Rgba8};

    use super::*;

    #[test]
    fn the_sample_project_holds_the_clip_alone_without_looks() {
        let mut project = Project::new("Sample");
        let media = samples::video(1);
        let media_id = media.id;
        project.media.push(media);
        let mut clip = Clip::from(ClipFields {
            source: ClipSource::media_at(media_id, Time::ZERO),
            ..Clip::color(
                "Clip",
                Time::from_seconds(1),
                Time::from_seconds(2),
                Rgba8::BLACK,
            )
            .into()
        });
        clip.effects.push(EffectInstance::new(
            EffectInstanceId::new(),
            EffectRef {
                id: "adjust".parse().unwrap(),
                version: 1,
            },
            &EffectSettings::default(),
        ));
        let id = clip.id;
        let colour = Clip::color("Colour", Time::ZERO, Time::from_seconds(1), Rgba8::BLACK);
        let colour_id = colour.id;
        let main = project.main_index().unwrap();
        project.tracks[main].clips = vec![colour, clip];

        let sample = sample_project(&project, id).unwrap();
        assert_eq!(sample.tracks.len(), 1);
        let only = &sample.tracks[0].clips[..];
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].id, id);
        assert!(only[0].effects.is_empty());
        assert_eq!(only[0].visual.as_ref().unwrap().fit, FitMode::Fill);
        assert_eq!(sample.main_track, sample.tracks[0].id);
        assert!(
            sample_project(&project, colour_id).is_none(),
            "colour clips show no media"
        );
    }
}
