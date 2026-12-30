//! Looking through a video for its good parts (design `auto-highlights-edit.md` §3.1), for the
//! highlights and the auto edit.
//!
//! - One picture every half second to two seconds is measured like a cover; only where neighbours
//!   differ is every frame decoded, to find the scene cut between them.
//! - What was found is kept for the session by the content of the file and the range, and dropped with the
//!   project ([`MomentCache::clear`]).

use std::collections::HashMap;
use std::ops::{ControlFlow, Range};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use app_core::media::MediaKind;
use app_core::moments::{Footage, Sample};
use app_core::{FLICKS_PER_SECOND, MediaAsset, Time};
use engine::media::analysis::{sampled_frames, source_frames};
use engine::media::picture::{RgbImage, fit_long_side};
use engine::media::previews::upright_picture;
use engine::media::{MediaError, MediaErrorKind};
use vision::cover::{CoverLook, look, rate};
use vision::{Glance, SceneDetector, VisionError};

use crate::face_blur::{Detect, LoadDetector, VIDEO_LONG_SIDE};
use crate::ipc::IpcError;
use crate::jobs::JobContext;
use crate::motion_analysis::media_error;

/// Pictures looked at in a short range; a longer one gets one every [`INTERVALS`] at most.
const FEWEST: i64 = 8;
const INTERVALS: (Time, Time) = (Time(FLICKS_PER_SECOND / 2), Time::from_seconds(2));
/// Two samples that differ more may have a scene cut between them.
const MAYBE_CUT: f32 = 0.15;
/// The scene detector sees this much on both sides of where the cut may be.
const AROUND: Time = Time(FLICKS_PER_SECOND * 6 / 10);
/// The part of the progress for the samples; the rest is for the cuts.
const SAMPLES_SHARE: f32 = 0.88;

/// What the last looks found, by content hash and range.
#[derive(Debug, Default)]
pub struct MomentCache(Mutex<HashMap<(String, Time, Time), Arc<Footage>>>);

impl MomentCache {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(String, Time, Time), Arc<Footage>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Another project was opened.
    pub fn clear(&self) {
        self.lock().clear();
    }
}

/// What a look needs besides the media; the face detector is loaded for the first picture.
pub struct Looker<'a> {
    pub ctx: &'a JobContext,
    pub cache: &'a MomentCache,
    pub load: &'a LoadDetector,
    pub detector: Option<Box<dyn Detect>>,
}

/// Why a look failed.
#[derive(Debug)]
pub enum LookError {
    /// The file cannot be read, or the job was cancelled.
    Media(MediaError),
    Model(VisionError),
}

impl LookError {
    /// Whether another file may do better.
    pub fn is_the_files_fault(&self) -> bool {
        matches!(self, Self::Media(err) if err.kind != MediaErrorKind::Cancelled)
    }
}

impl From<LookError> for IpcError {
    fn from(err: LookError) -> Self {
        match err {
            LookError::Media(err) => media_error(err),
            LookError::Model(err) => Self::Internal(err.to_string()),
        }
    }
}

impl Looker<'_> {
    fn measure(&mut self, picture: &RgbImage) -> Result<CoverLook, VisionError> {
        let detector = match &mut self.detector {
            Some(detector) => detector,
            none => none.insert((self.load)()?),
        };
        let faces = detector.detect(picture)?;
        look(&picture.data, picture.width, picture.height, &faces)
    }

    /// What `range` (media time, inside the media) of `asset` shows. Of a photo or an animated sticker only
    /// the first picture matters. `progress` gets `0..=1`.
    pub fn look_at(
        &mut self,
        asset: &MediaAsset,
        range: Range<Time>,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Arc<Footage>, LookError> {
        let key = (asset.fingerprint.hash.clone(), range.start, range.end);
        if let Some(known) = self.cache.lock().get(&key) {
            return Ok(Arc::clone(known));
        }
        let started = Instant::now();
        let still = asset.kind == MediaKind::Image || asset.info.animated;
        let footage = Arc::new(if still {
            self.still(asset)?
        } else {
            let samples =
                self.samples(asset, &range, &mut |done| progress(SAMPLES_SHARE * done))?;
            let sampled = started.elapsed();
            let cuts = self.cuts(asset, &range, &samples, &mut |done| {
                progress(SAMPLES_SHARE + (1.0 - SAMPLES_SHARE) * done);
            })?;
            tracing::info!(
                seconds = (range.end - range.start).as_seconds_f64(),
                samples = samples.len(),
                rated = samples.iter().filter(|s| s.rating.is_some()).count(),
                cuts = cuts.len(),
                sampled_ms = sampled.as_millis() as u64,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "looked for moments"
            );
            Footage {
                range,
                samples,
                cuts,
            }
        });
        self.cache.lock().insert(key, Arc::clone(&footage));
        Ok(footage)
    }

    fn still(&mut self, asset: &MediaAsset) -> Result<Footage, LookError> {
        let path = Path::new(&asset.path.absolute);
        let picture = upright_picture(path, VIDEO_LONG_SIDE, self.ctx.cancel_flag())
            .map_err(LookError::Media)?;
        let look = self.measure(&picture).map_err(LookError::Model)?;
        Ok(Footage {
            range: Time::ZERO..asset.info.duration.unwrap_or(Time::ZERO),
            // The user picked it: a dark or blurred one counts, but least.
            samples: vec![Sample {
                time: Time::ZERO,
                rating: Some(rate(&[look])[0].unwrap_or(0.0)),
                face: look.face.is_some(),
                change: 0.0,
            }],
            cuts: Vec::new(),
        })
    }

    fn samples(
        &mut self,
        asset: &MediaAsset,
        range: &Range<Time>,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Vec<Sample>, LookError> {
        let path = Path::new(&asset.path.absolute);
        let length = (range.end - range.start).flicks();
        let interval = Time(length / FEWEST).clamp(INTERVALS.0, INTERVALS.1);
        let first = u32::try_from(-(-range.start.flicks()).div_euclid(interval.flicks()))
            .unwrap_or(u32::MAX);
        let count = u32::try_from(
            (range.end - Time(1) - Time(interval.flicks() * i64::from(first)))
                .flicks()
                .div_euclid(interval.flicks())
                + 1,
        )
        .unwrap_or(0);

        let mut seen: Vec<(Time, CoverLook, f32)> = Vec::new();
        let mut before: Option<Glance> = None;
        let mut failure = None;
        let ctx = self.ctx;
        let mut see = |time: Time, picture: &RgbImage| {
            // The picture shown at a point can begin before the range, or stay for several points.
            if time < range.start || seen.last().is_some_and(|(last, ..)| time <= *last) {
                return ControlFlow::Continue(());
            }
            match self.measure(picture) {
                Ok(look) => {
                    let glance = Glance::new(&picture.data, picture.width, picture.height);
                    let change = match (&glance, &before) {
                        (Some(now), Some(before)) => now.distance(before),
                        _ => 0.0,
                    };
                    before = glance;
                    seen.push((time, look, change));
                    ControlFlow::Continue(())
                }
                Err(err) => {
                    failure = Some(err);
                    ControlFlow::Break(())
                }
            }
        };
        sampled_frames(
            path,
            asset,
            first..first.saturating_add(count),
            interval,
            size(asset),
            ctx.cancel_flag(),
            &mut |k, time, picture| {
                let flow = see(time, picture);
                progress((k - first + 1) as f32 / count as f32);
                flow
            },
        )
        .map_err(LookError::Media)?;
        if seen.is_empty() && failure.is_none() {
            // Shorter than the interval, between two points.
            source_frames(
                path,
                asset,
                range.clone(),
                VIDEO_LONG_SIDE,
                self.ctx.cancel_flag(),
                &mut |frame| {
                    match self.measure(frame.picture) {
                        Ok(look) => seen.push((frame.time, look, 0.0)),
                        Err(err) => failure = Some(err),
                    }
                    ControlFlow::Break(())
                },
            )
            .map_err(LookError::Media)?;
        }
        if let Some(err) = failure {
            return Err(LookError::Model(err));
        }
        let looks: Vec<CoverLook> = seen.iter().map(|(_, look, _)| *look).collect();
        Ok(seen
            .into_iter()
            .zip(rate(&looks))
            .map(|((time, look, change), rating)| Sample {
                time,
                rating,
                face: look.face.is_some(),
                change,
            })
            .collect())
    }

    /// The first frames of new scenes, where the samples leave room for some.
    fn cuts(
        &self,
        asset: &MediaAsset,
        range: &Range<Time>,
        samples: &[Sample],
        progress: &mut dyn FnMut(f32),
    ) -> Result<Vec<Time>, LookError> {
        let suspects = suspects(range, samples);
        let mut looks: Vec<Range<Time>> = Vec::new();
        for suspect in &suspects {
            let around =
                (suspect.start - AROUND).max(range.start)..(suspect.end + AROUND).min(range.end);
            match looks.last_mut() {
                Some(last) if around.start <= last.end => last.end = last.end.max(around.end),
                _ => looks.push(around),
            }
        }
        let total: i64 = looks.iter().map(|l| (l.end - l.start).flicks()).sum();
        let mut before = 0;
        let mut cuts = Vec::new();
        for around in looks {
            let mut scenes = SceneDetector::new();
            source_frames(
                Path::new(&asset.path.absolute),
                asset,
                around.clone(),
                VIDEO_LONG_SIDE,
                self.ctx.cancel_flag(),
                &mut |frame| {
                    let picture = frame.picture;
                    scenes.push(frame.time, &picture.data, picture.width, picture.height);
                    let done = before + (frame.until - around.start).flicks();
                    progress(done as f32 / total as f32);
                    ControlFlow::Continue(())
                },
            )
            .map_err(LookError::Media)?;
            cuts.extend(scenes.finish());
            before += (around.end - around.start).flicks();
        }
        cuts.retain(|cut| suspects.iter().any(|s| s.start < *cut && *cut <= s.end));
        Ok(cuts)
    }
}

/// Where cuts may be: between samples that differ, and before the first and after the last one.
fn suspects(range: &Range<Time>, samples: &[Sample]) -> Vec<Range<Time>> {
    let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
        return Vec::new();
    };
    std::iter::once(range.start..first.time)
        .chain(
            samples
                .windows(2)
                .filter(|pair| pair[1].change > MAYBE_CUT)
                .map(|pair| pair[0].time..pair[1].time),
        )
        .chain([last.time..range.end])
        .filter(|span| span.start < span.end)
        .collect()
}

/// The size pictures of `asset` are looked at in: upright, never larger than they are.
fn size(asset: &MediaAsset) -> (u32, u32) {
    let (w, h) = asset
        .info
        .video
        .as_ref()
        .map_or((VIDEO_LONG_SIDE, VIDEO_LONG_SIDE), |v| v.display_size());
    if w.max(h) > VIDEO_LONG_SIDE {
        fit_long_side(w, h, VIDEO_LONG_SIDE)
    } else {
        (w.max(1), h.max(1))
    }
}

#[cfg(test)]
pub(crate) mod tests;
