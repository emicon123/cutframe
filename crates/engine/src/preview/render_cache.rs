//! The render cache in playback (`docs/design/performance.md` §4.4): which frames are shown from a
//! rendered segment, and the readers that have to be ready when playback enters or leaves one.

use app_core::media::MediaId;
use app_core::{ClipId, FrameWork, Project, Rgba8, Time};

use super::*;
use crate::media::readers::segment_stream;
use crate::render::{
    Affine2, BackgroundPlan, ConvertParams, FetchPolicy, FrameLookup, FrameProvider, FrameRef,
    LayerContent, LayerPlan, Pace,
};

impl Scene {
    /// The frame of `plan` from the render cache (performance.md §4.4), as a plan of one layer
    /// and its picture. Only while playing forward at up to 2x (faster playback decodes keyframes
    /// only), and only when that very frame is decoded; else the frame is drawn live. The segments
    /// must belong to this very snapshot and to the LUTs and fonts in use, so a picture from
    /// before an edit is never shown.
    pub(super) fn cached(
        &mut self,
        project: &Arc<Project>,
        plan: &RenderPlan,
    ) -> Option<(RenderPlan, CachedFrame)> {
        if !self.uses_cache() {
            return None;
        }
        self.readers.begin_frame();
        if !self.cache_is_current() {
            return None;
        }
        let frame = self.readers.segment_frame(project, plan.frame)?;
        let (width, height) = plan.canvas;
        let stream = segment_stream(frame.visible(), None);
        let layer = LayerPlan {
            clip: ClipId::NIL,
            content: LayerContent::Video {
                media: MediaId::NIL,
                sample_time: plan.time,
                pace: Pace::NORMAL,
                frames: FrameWork::NONE,
                convert: ConvertParams::for_video(&stream),
                patches: Vec::new(),
                upscale: None,
            },
            transform: Affine2::rect(0.0, 0.0, width as f32, height as f32),
            crop: Default::default(),
            stabilize: None,
            opacity: 1.0,
            blend: Default::default(),
            effects: Vec::new(),
            matte: None,
            faces: None,
        };
        let cached = RenderPlan {
            frame: plan.frame,
            time: plan.time,
            canvas: plan.canvas,
            render_size: plan.render_size,
            background: BackgroundPlan::Color(Rgba8::BLACK),
            layers: vec![layer],
            transitions: Vec::new(),
        };
        Some((cached, CachedFrame(frame)))
    }

    fn uses_cache(&self) -> bool {
        (1..=2).contains(&self.readers.rate())
    }

    fn cache_is_current(&self) -> bool {
        self.readers
            .segments_match(self.luts.generation(), self.fonts.generation())
    }

    /// Playback shows a segment at `time` as soon as it is decoded: worth a moment of preroll,
    /// or a heavy section starts with frames drawn live.
    pub(super) fn has_segment(&self, project: &Arc<Project>, time: Time) -> bool {
        let frame = time.to_frames(project.settings.frame_rate);
        self.uses_cache()
            && self.cache_is_current()
            && self.readers.segments(project).any(|s| s.contains(frame))
    }

    /// Opens readers for what playback needs soon after the frame at `time`: clips that start
    /// (`needs`, from the scheduler), segments of the render cache that start, and the clips that
    /// show when it ends. Clips that start inside a segment need nothing.
    pub(super) fn prime(
        &mut self,
        project: &Arc<Project>,
        time: Time,
        rate: Rate,
        looping: bool,
        ahead: Time,
        needs: &[Need],
    ) {
        let use_cache = self.uses_cache() && self.cache_is_current();
        let frame_rate = project.settings.frame_rate;
        let mut segments: Vec<(i64, i64)> = Vec::new();
        if use_cache {
            let frame = time.to_frames(frame_rate);
            let last = frame + (Time(ahead.flicks() * i64::from(rate.get()))).to_frames(frame_rate);
            let duration = project.duration().to_frames(frame_rate);
            // Playback that loops goes on at 0.
            let laps = [0, duration];
            let laps = if looping && duration > 0 {
                &laps[..]
            } else {
                &laps[..1]
            };
            for lap in laps {
                let ranges = self.readers.segments(project);
                segments.extend(
                    ranges
                        .map(|s| (s.first_frame + lap, s.end_frame() + lap))
                        .filter(|&(start, end)| start <= last && end >= frame),
                );
            }
            for &(start, _) in segments.iter().filter(|(start, _)| *start > frame) {
                self.readers.prime_segment(
                    project,
                    if start >= duration {
                        start - duration
                    } else {
                        start
                    },
                );
            }
            let ends = |frame: i64| {
                segments
                    .iter()
                    .any(|&(start, end)| (start..end).contains(&frame))
            };
            let exit = segments
                .iter()
                .map(|&(_, end)| end)
                .find(|&end| (frame + 1..=last).contains(&end) && end < duration && !ends(end));
            if let Some(exit) = exit {
                self.prime_live(project, exit);
            }
        }
        for need in needs {
            let starts = need.starts.to_frames(frame_rate);
            let covered = segments
                .iter()
                .any(|&(start, end)| (start..end).contains(&starts));
            if !covered {
                self.readers
                    .prime(need.media, need.sample_time, need.neighbours, need.pace);
            }
        }
    }

    /// Readers for every video layer of frame `frame`, drawn live.
    fn prime_live(&mut self, project: &Arc<Project>, frame: i64) {
        if self.exit.as_ref().is_none_or(|(known, _)| *known != frame) {
            let starts = Time::from_frames(frame, project.settings.frame_rate);
            let size = (project.settings.width, project.settings.height);
            let text = self.compositor.text_engine();
            let plan = build_plan_with(project, starts, size, text, &self.catalog);
            let mut needs = Vec::new();
            video_needs(&plan, starts, &mut needs);
            self.exit = Some((frame, needs));
        }
        if let Some((_, needs)) = &self.exit {
            for need in needs {
                self.readers
                    .prime(need.media, need.sample_time, need.neighbours, need.pace);
            }
        }
    }
}

/// The video layers of `plan`, compounds included.
fn video_needs(plan: &RenderPlan, starts: Time, needs: &mut Vec<Need>) {
    for layer in &plan.layers {
        match &layer.content {
            LayerContent::Video {
                media,
                sample_time,
                pace,
                frames,
                patches,
                upscale,
                ..
            } => {
                let need = Need {
                    media: *media,
                    sample_time: *sample_time,
                    neighbours: frames.neighbours(),
                    pace: *pace,
                    starts,
                };
                needs.push(need);
                let shown = patches.iter().filter(|p| p.covers(*sample_time));
                needs.extend(shown.map(|patch| Need {
                    media: patch.media,
                    sample_time: *sample_time - patch.start,
                    ..need
                }));
                let larger = upscale.iter().filter(|u| u.covers(*sample_time));
                needs.extend(larger.map(|upscale| Need {
                    media: upscale.media,
                    sample_time: *sample_time - upscale.start,
                    ..need
                }));
            }
            LayerContent::Compound(inside) => video_needs(inside, starts, needs),
            _ => {}
        }
    }
}

/// A decoded frame of the render cache, the only picture of its plan.
pub(super) struct CachedFrame(FrameRef);

impl FrameProvider for CachedFrame {
    fn video(&mut self, _: MediaId, _: Time, _: Pace, _: FetchPolicy) -> FrameLookup {
        FrameLookup::Exact(self.0.clone())
    }

    fn image(&mut self, _: MediaId, _: FetchPolicy) -> FrameLookup {
        FrameLookup::Missing
    }
}

#[cfg(test)]
mod tests;
