use super::*;
use app_core::tracking::ANALYSIS_STEP;

fn face(x: f32, y: f32, size: f32) -> Face {
    Face {
        center: Vec2 { x, y },
        size: Vec2 {
            x: size,
            y: size * 1.3,
        },
        score: 0.9,
    }
}

/// `count` analysis frames; `at(k)` gives the faces of frame `k`.
fn frames(count: i64, at: impl Fn(i64) -> Vec<Face>) -> Vec<(Time, Vec<Face>)> {
    (0..count)
        .map(|k| (Time::from_flicks(k * ANALYSIS_STEP.flicks()), at(k)))
        .collect()
}

#[test]
fn one_moving_face_is_one_track_with_a_sample_per_frame() {
    let input = frames(30, |k| vec![face(0.1 + 0.02 * k as f32, 0.5, 0.1)]);
    let tracks = track_faces(&input, &TrackerOptions::default());
    assert_eq!(tracks.len(), 1);
    let track = &tracks[0];
    assert!(track.check());
    assert_eq!(track.samples.len(), 30);
    assert_eq!(track.span(), (Time::ZERO, input[29].0));
    // Linear motion survives smoothing.
    assert!((track.samples[15].center.x - 0.4).abs() < 1e-5);
}

#[test]
fn two_crossing_faces_keep_their_identity() {
    // A moves right along y 0.4, B moves left along y 0.6; they cross at frame 20.
    let input = frames(40, |k| {
        let e = k as f32 / 39.0;
        vec![face(0.1 + 0.8 * e, 0.4, 0.1), face(0.9 - 0.8 * e, 0.6, 0.1)]
    });
    let tracks = track_faces(&input, &TrackerOptions::default());
    assert_eq!(tracks.len(), 2);
    for track in &tracks {
        assert_eq!(track.samples.len(), 40);
        let ys: Vec<f32> = track.samples.iter().map(|s| s.center.y).collect();
        let y = ys[0];
        assert!(ys.iter().all(|v| (v - y).abs() < 1e-5), "{ys:?}");
    }
}

#[test]
fn a_short_miss_is_bridged_and_a_long_one_splits() {
    // Missing for frames 10..17 (0.5 s): one track with the gap filled.
    let input = frames(40, |k| {
        if (10..17).contains(&k) {
            vec![]
        } else {
            vec![face(0.1 + 0.02 * k as f32, 0.5, 0.1)]
        }
    });
    let tracks = track_faces(&input, &TrackerOptions::default());
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].samples.len(), 40);
    assert!((tracks[0].samples[13].center.x - 0.36).abs() < 1e-4);

    // Missing for 1.5 s (frames 10..33): two tracks.
    let input = frames(50, |k| {
        if (10..33).contains(&k) {
            vec![]
        } else {
            vec![face(0.5, 0.5, 0.1)]
        }
    });
    let tracks = track_faces(&input, &TrackerOptions::default());
    assert_eq!(tracks.len(), 2);
    assert!(tracks.iter().all(RegionTrack::check));
    assert!(tracks[0].span().1 < tracks[1].span().0);
}

#[test]
fn short_false_positives_and_weak_detections_are_dropped() {
    let input = frames(30, |k| {
        let mut faces = vec![face(0.3, 0.5, 0.1)];
        if k == 5 || k == 6 {
            faces.push(face(0.8, 0.2, 0.05));
        }
        let mut weak = face(0.6, 0.8, 0.1);
        weak.score = 0.4;
        faces.push(weak);
        faces
    });
    let tracks = track_faces(&input, &TrackerOptions::default());
    assert_eq!(tracks.len(), 1);
    assert!((tracks[0].samples[0].center.x - 0.3).abs() < 1e-6);
}

#[test]
fn a_face_that_flickers_more_than_it_shows_is_dropped() {
    // Two seconds; the steady face is always there, the poster face only on every `n`th frame.
    let flicker = |n: i64| {
        frames(30, move |k| {
            let mut faces = vec![face(0.3, 0.5, 0.1)];
            if k % n == 0 {
                faces.push(face(0.8, 0.3, 0.08));
            }
            faces
        })
    };
    let options = TrackerOptions::default();
    assert_eq!(options.min_detection_ratio, MIN_DETECTION_RATIO);
    // Every third frame: 10 of 28 frames (36 %) are detections, the rest gap fill: dropped.
    let tracks = track_faces(&flicker(3), &options);
    assert_eq!(tracks.len(), 1);
    assert!((tracks[0].samples[0].center.x - 0.3).abs() < 1e-6);
    // Every second frame: 15 of 29 (52 %): kept, gaps filled.
    let tracks = track_faces(&flicker(2), &options);
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[1].samples.len(), 29);
    // A still is never thinned by the ratio (one frame, one detection).
    let still = frames(1, |_| vec![face(0.5, 0.5, 0.1)]);
    assert_eq!(track_faces(&still, &TrackerOptions::still()).len(), 1);
}

#[test]
fn jitter_is_smoothed() {
    let jitter = |k: i64| if k % 2 == 0 { 0.01 } else { -0.01 };
    let input = frames(30, |k| vec![face(0.5 + jitter(k), 0.5, 0.1 + jitter(k))]);
    let tracks = track_faces(&input, &TrackerOptions::default());
    assert_eq!(tracks.len(), 1);
    let variance = |values: &[f32]| {
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / values.len() as f32
    };
    let raw: Vec<f32> = (0..30).map(|k| 0.5 + jitter(k)).collect();
    let smoothed: Vec<f32> = tracks[0].samples.iter().map(|s| s.center.x).collect();
    assert!(variance(&smoothed) < variance(&raw) / 4.0);
    let sizes: Vec<f32> = tracks[0].samples.iter().map(|s| s.size.x).collect();
    assert!(variance(&sizes[4..26]) < variance(&raw) / 20.0);
}

#[test]
fn order_is_by_first_appearance_then_size_and_deterministic() {
    let input = frames(20, |k| {
        let mut faces = vec![face(0.2, 0.5, 0.05), face(0.6, 0.5, 0.2)];
        if k >= 5 {
            faces.push(face(0.9, 0.2, 0.1));
        }
        faces
    });
    let tracks = track_faces(&input, &TrackerOptions::default());
    assert_eq!(tracks.len(), 3);
    let xs: Vec<f32> = tracks.iter().map(|t| t.samples[0].center.x).collect();
    assert_eq!(xs, vec![0.6, 0.2, 0.9]);
    assert_eq!(track_faces(&input, &TrackerOptions::default()), tracks);
}

#[test]
fn a_still_gives_one_track_per_face() {
    let input = vec![(Time::ZERO, vec![face(0.2, 0.5, 0.1), face(0.7, 0.5, 0.1)])];
    assert!(track_faces(&input, &TrackerOptions::default()).is_empty());
    let tracks = track_faces(&input, &TrackerOptions::still());
    assert_eq!(tracks.len(), 2);
    assert!(tracks.iter().all(|t| t.samples.len() == 1 && t.check()));
}

#[test]
fn cap_keeps_the_largest_longest_tracks_in_order() {
    let input = frames(20, |_| {
        (0..10)
            .map(|i| face(0.05 + 0.1 * i as f32, 0.5, 0.01 + 0.005 * i as f32))
            .collect()
    });
    let tracks = track_faces(&input, &TrackerOptions::default());
    assert_eq!(tracks.len(), 10);
    let (kept, skipped) = cap_tracks(tracks, MAX_TRACKS);
    assert_eq!((kept.len(), skipped), (8, 2));
    // The two smallest (leftmost) faces are the ones skipped; the rest keep their order.
    let mut xs: Vec<f32> = kept.iter().map(|t| t.samples[0].center.x).collect();
    let sorted = {
        let mut s = xs.clone();
        s.sort_by(|a, b| b.total_cmp(a));
        s
    };
    assert_eq!(xs, sorted, "largest first, as track_faces ordered them");
    xs.sort_by(f32::total_cmp);
    assert!(xs[0] > 0.2);
    let (all, none) = cap_tracks(kept.clone(), MAX_TRACKS);
    assert_eq!((all, none), (kept, 0));
}
