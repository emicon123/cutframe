//! The region tracker on real footage from `%CUTFRAME_TEST_MEDIA%\faces\` (outside the
//! repository), as the object tracking job runs it: long side 960, one step per source frame
//! (every n-th above 30 fps), forward and backward from the middle of the clip. The starting
//! boxes come from the face detector on the start frame: the largest face, and a box on the
//! person's upper body under it (an "object" with clothes texture). Prints, per box, how far each
//! direction got (and where it was lost), how often the tracked box agrees with a detected face
//! (IoU >= 0.3, checked every 5th step), and the decode and tracking speed. Skips when the
//! variable is unset.
//!
//! `cargo test -p vision --release --test region_real_media -- --ignored --nocapture`

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use app_core::media::MediaPath;
use app_core::{FLICKS_PER_SECOND, MediaAsset, Time, Vec2};
use engine::media::analysis::{analysis_frames, analysis_frames_backward};
use engine::media::picture::RgbImage;
use vision::{
    Face, FaceDetector, GreyImage, Region, RegionTracker, RegionTrackerOptions, Step,
    finish_region_track, iou,
};

const LONG_SIDE: u32 = 960;
/// Check the detector every this many steps.
const CHECK_EVERY: i64 = 5;

fn media_dir() -> Option<PathBuf> {
    std::env::var_os("CUTFRAME_TEST_MEDIA").map(|dir| PathBuf::from(dir).join("faces"))
}

fn asset(path: &Path) -> MediaAsset {
    let probed = engine::media::probe(path).unwrap();
    MediaAsset {
        id: app_core::MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: engine::media::fingerprint(path).unwrap(),
        info: probed.info,
    }
}

/// The job's grid at 1x (`object_tracking::grid`).
fn grid(asset: &MediaAsset) -> Time {
    let f = FLICKS_PER_SECOND;
    let d = asset
        .info
        .video
        .as_ref()
        .and_then(|v| v.frame_rate)
        .and_then(|r| {
            let (num, den) = (i64::from(r.num()), i64::from(r.den()));
            (num > 0 && (f * den) % num == 0).then(|| f * den / num)
        })
        .unwrap_or(f / 30);
    Time::from_flicks(((f / 30) / d).max(1) * d)
}

fn grey(picture: &RgbImage) -> GreyImage {
    GreyImage::from_rgb(&picture.data, picture.width, picture.height).unwrap()
}

/// One frame of a run: the grey picture and, every [`CHECK_EVERY`] steps, the detected faces.
struct Frame {
    grey: GreyImage,
    faces: Option<Vec<Face>>,
}

/// One direction: found boxes, misses, where it was lost, tracking time and steps.
#[derive(Default)]
struct Run {
    found: Vec<(Time, Region)>,
    misses: usize,
    lost_at: Option<Time>,
    steps: usize,
    track: Duration,
    /// (checked frames that have a face, of those the ones where the box agrees).
    agreement: (usize, usize),
}

impl Run {
    fn step(&mut self, tracker: &mut RegionTracker, t: Time, frame: &Frame) -> ControlFlow<()> {
        let started = Instant::now();
        let step = tracker.step(&frame.grey);
        self.track += started.elapsed();
        self.steps += 1;
        match step {
            Step::Found { region, .. } => {
                self.found.push((t, region));
                if let Some(faces) = &frame.faces
                    && !faces.is_empty()
                {
                    self.agreement.0 += 1;
                    let boxed = Face {
                        center: region.center,
                        size: region.size,
                        score: 1.0,
                    };
                    if faces.iter().any(|f| iou(f.bounds(), boxed.bounds()) >= 0.3) {
                        self.agreement.1 += 1;
                    }
                }
                ControlFlow::Continue(())
            }
            Step::Missed => {
                self.misses += 1;
                ControlFlow::Continue(())
            }
            Step::Lost => {
                self.lost_at = Some(t);
                ControlFlow::Break(())
            }
        }
    }

    fn describe(&self, face: bool) -> String {
        let lost = self.lost_at.map_or("to the end".to_owned(), |t| {
            format!("lost at {:.2} s", t.as_seconds_f64())
        });
        let agree = if face && self.agreement.0 > 0 {
            format!(
                ", agrees with the detector {}/{} ({:.0} %)",
                self.agreement.1,
                self.agreement.0,
                100.0 * self.agreement.1 as f64 / self.agreement.0 as f64
            )
        } else {
            String::new()
        };
        format!(
            "{} found, {} missed, {lost}{agree}",
            self.found.len(),
            self.misses
        )
    }
}

#[test]
#[ignore = "needs CUTFRAME_TEST_MEDIA; slow, run in release by hand"]
fn real_clips() {
    let Some(dir) = media_dir() else {
        eprintln!("skipped: CUTFRAME_TEST_MEDIA is not set");
        return;
    };
    let mut detector = FaceDetector::new().unwrap();
    for name in [
        "315-720.mp4",
        "42323-1080.mp4",
        "41813-1080.mp4",
        "23381-720.mp4",
    ] {
        let path = dir.join(name);
        if !path.is_file() {
            eprintln!("{name}: missing, skipped");
            continue;
        }
        let asset = asset(&path);
        let duration = asset.info.duration.unwrap();
        let grid = grid(&asset);
        let g = grid.flicks();
        let cancel = AtomicBool::new(false);
        let start_k = duration.flicks() / 2 / g;
        let start_t = Time::from_flicks(start_k * g);
        let mut detect = |picture: &RgbImage| {
            detector
                .detect(&picture.data, picture.width, picture.height)
                .unwrap()
        };

        // Decode forward from the middle once, keeping the frames (a 30 s clip at 960 x 540
        // grey is ~250 MB at most; the clips are shorter in half).
        let started = Instant::now();
        let mut start_frame: Option<(GreyImage, Vec<Face>)> = None;
        let mut forward_frames: Vec<(i64, Frame)> = Vec::new();
        let forward_stats = analysis_frames(
            &path,
            &asset,
            start_t..duration,
            grid,
            LONG_SIDE,
            &|_| false,
            &cancel,
            &mut |k, picture| {
                if k == start_k {
                    start_frame = Some((grey(picture), detect(picture)));
                } else {
                    let faces = ((k - start_k) % CHECK_EVERY == 0).then(|| detect(picture));
                    forward_frames.push((
                        k,
                        Frame {
                            grey: grey(picture),
                            faces,
                        },
                    ));
                }
                ControlFlow::Continue(())
            },
        )
        .unwrap();
        let mut backward_frames: Vec<(i64, Frame)> = Vec::new();
        let backward_stats = analysis_frames_backward(
            &path,
            &asset,
            Time::ZERO..start_t,
            grid,
            LONG_SIDE,
            Time::from_seconds(2),
            &cancel,
            &mut |picture| {
                (
                    grey(picture),
                    // Decided per frame index below; detect on all and drop the unused.
                    Some(detect(picture)),
                )
            },
            &mut |k, (grey, faces)| {
                let faces = faces.filter(|_| (start_k - k) % CHECK_EVERY == 0);
                backward_frames.push((k, Frame { grey, faces }));
                ControlFlow::Continue(())
            },
        )
        .unwrap();
        let (start_grey, faces) = start_frame.expect("the start frame");
        eprintln!(
            "{name}: {:.1} s, grid {:.4} s, start {:.2} s, {} + {} frames decoded in {:.1} s (forward {:.1} s, backward {:.1} s decode), {} faces at the start",
            duration.as_seconds_f64(),
            grid.as_seconds_f64(),
            start_t.as_seconds_f64(),
            forward_frames.len(),
            backward_frames.len(),
            started.elapsed().as_secs_f64(),
            forward_stats.decode_time.as_secs_f64(),
            backward_stats.decode_time.as_secs_f64(),
            faces.len(),
        );
        let Some(face) = faces
            .iter()
            .filter(|f| f.score >= 0.6)
            .max_by(|a, b| (a.size.x * a.size.y).total_cmp(&(b.size.x * b.size.y)))
        else {
            eprintln!("  no face at the start: nothing to track");
            continue;
        };
        // The face box, and the upper body under it (1.6 face widths x 1.4 face heights,
        // starting half a face height below the chin), cut to the picture.
        let body = {
            let top = face.center.y + face.size.y;
            let h = (face.size.y * 1.4).min(0.98 - top);
            let w = (face.size.x * 1.6).min(0.98);
            let cx = face.center.x.clamp(w / 2.0 + 0.01, 0.99 - w / 2.0);
            (h >= 0.03).then_some(Region {
                center: Vec2 {
                    x: cx,
                    y: top + h / 2.0,
                },
                size: Vec2 { x: w, y: h },
            })
        };
        let face_box = Region {
            center: face.center,
            size: face.size,
        };
        let boxes = [("face", Some(face_box)), ("upper body", body)];
        for (what, region) in boxes {
            let Some(region) = region else {
                eprintln!("  {what}: no room under the face");
                continue;
            };
            let options = RegionTrackerOptions {
                min_side_px: 10,
                ..RegionTrackerOptions::default()
            };
            let tracker = match RegionTracker::new(&start_grey, region, options) {
                Ok(tracker) => tracker,
                Err(err) => {
                    eprintln!("  {what}: cannot start: {err}");
                    continue;
                }
            };
            let mut forward = Run::default();
            let mut t1 = tracker.clone();
            for (k, frame) in &forward_frames {
                if forward
                    .step(&mut t1, Time::from_flicks(k * g), frame)
                    .is_break()
                {
                    break;
                }
            }
            let mut backward = Run::default();
            let mut t2 = tracker;
            for (k, frame) in &backward_frames {
                if backward
                    .step(&mut t2, Time::from_flicks(k * g), frame)
                    .is_break()
                {
                    break;
                }
            }
            let track =
                finish_region_track((start_t, region), &backward.found, &forward.found, grid);
            let (first, last) = track.span();
            let steps = forward.steps + backward.steps;
            let total = forward_frames.len() + backward_frames.len();
            let track_time = forward.track + backward.track;
            eprintln!(
                "  {what} ({:.0} x {:.0} px): covers {:.2}..{:.2} s = {:.0} % of the clip, {} stored samples; forward {}; backward {}; {:.2} ms per step ({steps} steps of {total})",
                region.size.x * start_grey.width as f32,
                region.size.y * start_grey.height as f32,
                first.as_seconds_f64(),
                last.as_seconds_f64(),
                100.0 * (last - first).as_seconds_f64() / duration.as_seconds_f64(),
                track.samples.len(),
                forward.describe(what == "face"),
                backward.describe(what == "face"),
                track_time.as_secs_f64() * 1000.0 / steps.max(1) as f64,
            );
            assert!(track.check());
        }
    }
}
