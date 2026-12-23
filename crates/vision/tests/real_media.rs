//! The whole face pipeline (frames → detect → track → keyframes) on real footage from
//! `%CUTFRAME_TEST_MEDIA%\faces\` (outside the repository). Prints, per clip, the tracks, how
//! much of each track has a detection, and the analysis time. Skips when the variable is unset.
//!
//! `cargo test -p vision --release --test real_media -- --ignored --nocapture`

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use app_core::media::MediaPath;
use app_core::tracking::{ANALYSIS_STEP, KeyframeOptions, region_keyframes};
use app_core::{Clip, ClipFields, ClipSource, FrameRate, MediaAsset, Time, VisualProps};
use engine::media::analysis::analysis_frames;
use vision::{Face, FaceDetector, TrackerOptions, cap_tracks, iou, track_faces};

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

#[test]
#[ignore = "needs CUTFRAME_TEST_MEDIA; slow, run in release by hand"]
fn real_clips() {
    let Some(dir) = media_dir() else {
        eprintln!("skipped: CUTFRAME_TEST_MEDIA is not set");
        return;
    };
    // (clip, fewest tracks expected). 41813 is shot from above: its faces are seen for moments
    // only, mostly as the backs of heads, so no track there is acceptable.
    let clips = [
        ("42323-1080.mp4", 1),
        ("41813-1080.mp4", 0),
        ("23381-720.mp4", 2),
        ("315-720.mp4", 2),
    ];
    let mut detector = FaceDetector::new().unwrap();
    for (name, fewest) in clips {
        let path = dir.join(name);
        if !path.is_file() {
            eprintln!("{name}: missing, skipped");
            continue;
        }
        let asset = asset(&path);
        let duration = asset.info.duration.unwrap();
        let started = Instant::now();
        let mut detect = Duration::ZERO;
        let mut frames: Vec<(Time, Vec<Face>)> = Vec::new();
        let stats = analysis_frames(
            &path,
            &asset,
            Time::ZERO..duration,
            ANALYSIS_STEP,
            640,
            &|_| false,
            &AtomicBool::new(false),
            &mut |k, picture| {
                let t = Instant::now();
                let faces = detector
                    .detect(&picture.data, picture.width, picture.height)
                    .unwrap();
                detect += t.elapsed();
                frames.push((Time::from_flicks(k * ANALYSIS_STEP.flicks()), faces));
                ControlFlow::Continue(())
            },
        )
        .unwrap();
        let options = TrackerOptions::default();
        let tracks = track_faces(&frames, &options);
        let found = tracks.len();
        let (tracks, skipped) = cap_tracks(tracks, vision::MAX_TRACKS);
        let elapsed = started.elapsed();
        eprintln!(
            "{name}: {:.1} s, {} frames analysed in {:.1} s (decode {:.1} s, detect {:.1} s = {:.1} ms/frame), {found} tracks, {skipped} over the cap",
            duration.as_seconds_f64(),
            frames.len(),
            elapsed.as_secs_f64(),
            stats.decode_time.as_secs_f64(),
            detect.as_secs_f64(),
            detect.as_secs_f64() * 1000.0 / frames.len().max(1) as f64,
        );
        // The clip as a whole on the timeline at 30 fps.
        let clip = Clip::from(ClipFields {
            source: ClipSource::media_at(asset.id, Time::ZERO),
            visual: Some(VisualProps::default()),
            ..Clip::color("c", Time::ZERO, duration, app_core::Rgba8::BLACK).into()
        });
        for (i, track) in tracks.iter().enumerate() {
            // Coverage: track samples with a confident detection overlapping the tracked box.
            let hits = track
                .samples
                .iter()
                .filter(|s| {
                    let k = frames.partition_point(|f| f.0 < s.time);
                    let boxed = Face {
                        center: s.center,
                        size: s.size,
                        score: 1.0,
                    };
                    frames.get(k).is_some_and(|f| {
                        f.0 == s.time
                            && f.1.iter().any(|d| {
                                d.score >= options.min_score
                                    && iou(d.bounds(), boxed.bounds()) >= 0.3
                            })
                    })
                })
                .count();
            let (first, last) = track.span();
            let keys =
                region_keyframes(&clip, track, &KeyframeOptions::for_rate(FrameRate::FPS_30));
            eprintln!(
                "  track {i}: {:.2}..{:.2} s ({} samples, {:.0} % of the analysed frames), coverage {:.0} %, {} centre keys",
                first.as_seconds_f64(),
                last.as_seconds_f64(),
                track.samples.len(),
                100.0 * track.samples.len() as f64 / frames.len() as f64,
                100.0 * hits as f64 / track.samples.len() as f64,
                keys.map_or(0, |k| k.center.keyframes.len()),
            );
        }
        assert!(
            found >= fewest,
            "{name}: {found} tracks, expected at least {fewest}"
        );
    }
}
