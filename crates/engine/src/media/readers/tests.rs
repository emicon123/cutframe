//! Pool and reader-thread tests on the committed fixtures (software decode, no GPU).

use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

use app_core::media::MediaPath;
use app_core::{MediaAsset, MediaId, Project};

use super::*;
use crate::render::frames::Pace;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/media")
        .join(name)
}

fn asset(name: &str) -> MediaAsset {
    let path = fixture(name);
    let probed = crate::media::probe(&path).expect("probe");
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: crate::media::fingerprint(&path).expect("fingerprint"),
        info: probed.info,
    }
}

fn pool_with(media: &[MediaAsset], options: ReaderOptions) -> (ReaderPool, Arc<AtomicUsize>) {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_test_writer()
        .try_init()
        .ok();
    let ready = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&ready);
    let mut pool = ReaderPool::new(None, options, move |event| {
        if event == ReaderEvent::FrameReady {
            counter.fetch_add(1, Ordering::SeqCst);
        }
    });
    let mut project = Project::new("test");
    project.media = media.to_vec();
    pool.set_project(&project);
    (pool, ready)
}

fn ms(ms: i64) -> Time {
    Time::from_flicks(ms * app_core::FLICKS_PER_SECOND / 1000)
}

fn exact(pool: &mut ReaderPool, media: MediaId, t: Time) -> crate::render::frames::FrameRef {
    match pool.video(media, t, Pace::NORMAL, FetchPolicy::Exact) {
        FrameLookup::Exact(frame) => frame,
        other => panic!("expected an exact frame at {t:?}, got {other:?}"),
    }
}

#[test]
fn progressive_scrub_publishes_the_keyframe_before_the_exact_frame() {
    // One GOP from frame 0: a seek to 0.8 s decodes forward from the keyframe at 0.
    let clip = asset("h264-aac.mp4");
    let (mut pool, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    pool.begin_frame();
    let frame = exact(&mut pool, clip.id, ms(800));
    let pts = frame.pts().expect("a video frame");
    assert!(pts <= ms(800) && pts > ms(700), "{pts:?}");
    let published = pool.readers[0].published();
    assert_eq!(
        published.first(),
        Some(&Time::ZERO),
        "the keyframe came first"
    );
    assert!(published.len() > 20, "every frame on the way was published");
    assert!(published.windows(2).all(|w| w[0] < w[1]));
    assert!(published.contains(&pts));
}

#[test]
fn frame_ready_is_sent_once_until_the_next_wait() {
    let clip = asset("h264-aac.mp4");
    let (mut pool, ready) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    pool.begin_frame();
    let first = pool.video(clip.id, ms(500), Pace::NORMAL, FetchPolicy::BestAvailable);
    assert!(
        !matches!(first, FrameLookup::Exact(_)),
        "nothing is decoded yet"
    );
    let start = Instant::now();
    while ready.load(Ordering::SeqCst) == 0 && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(5));
    }
    // The paused reader keeps decoding up to 2 frames ahead; that sends nothing more.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(ready.load(Ordering::SeqCst), 1, "coalesced");
    pool.begin_frame();
    let again = pool.video(clip.id, ms(500), Pace::NORMAL, FetchPolicy::BestAvailable);
    assert!(matches!(again, FrameLookup::Exact(_)), "{again:?}");
}

#[test]
fn readers_are_limited_shared_and_reassigned() {
    let a = asset("h264-aac.mp4");
    let b = asset("vp8.webm");
    let c = asset("mpeg4.m4v");
    let media = [a.clone(), b.clone(), c.clone()];
    let options = ReaderOptions {
        max_readers: 2,
        max_hw_readers: 0,
        ..ReaderOptions::default()
    };
    let (mut pool, _) = pool_with(&media, options);

    pool.begin_frame();
    exact(&mut pool, a.id, ms(100));
    // A second layer of the same frame at the same time shares the reader.
    exact(&mut pool, a.id, ms(100));
    assert_eq!(pool.reader_count(), 1);
    exact(&mut pool, b.id, ms(100));
    assert_eq!(pool.reader_count(), 2);
    // At the limit with every reader busy in this frame: no reader for C yet.
    assert!(matches!(
        pool.video(c.id, ms(100), Pace::NORMAL, FetchPolicy::BestAvailable),
        FrameLookup::Missing
    ));

    // Next frame: C takes the least recently used reader (A's).
    pool.begin_frame();
    exact(&mut pool, b.id, ms(133));
    exact(&mut pool, c.id, ms(100));
    assert_eq!(pool.reader_count(), 2);
    assert!(
        pool.decode_path(a.id).is_none(),
        "A's reader was reassigned"
    );
    assert_eq!(pool.decode_path(c.id), Some(DecodePath::Software));
}

/// Task 1002: an offline render never leaves a video out because every reader is busy.
#[test]
fn exact_lookups_go_over_the_reader_limit_and_fall_back_to_reopening() {
    let files = ["h264-aac.mp4", "vp8.webm", "mpeg4.m4v"];
    let media: Vec<MediaAsset> = (0..EXACT_READERS + 2)
        .map(|i| asset(files[i % files.len()]))
        .collect();
    let options = ReaderOptions {
        max_readers: 2,
        max_hw_readers: 0,
        ..ReaderOptions::default()
    };
    let (mut pool, _) = pool_with(&media, options);
    // Three videos in every frame: one reader each, kept from frame to frame.
    for t in [0, 40, 80] {
        pool.begin_frame();
        for asset in &media[..3] {
            exact(&mut pool, asset.id, ms(t));
        }
        assert_eq!(pool.reader_count(), 3);
    }
    let seeks = |pool: &ReaderPool| {
        media[..3]
            .iter()
            .map(|a| pool.seek_count(a.id))
            .sum::<u32>()
    };
    let before = seeks(&pool);
    // More than may be open at once: all are there, and the first ones keep their readers.
    for t in [120, 160] {
        pool.begin_frame();
        for asset in &media {
            exact(&mut pool, asset.id, ms(t));
        }
        assert_eq!(pool.reader_count(), EXACT_READERS);
    }
    assert_eq!(seeks(&pool), before, "the first readers decode on");
    // Back to one video: the readers over the limit close.
    pool.begin_frame();
    exact(&mut pool, media[0].id, ms(200));
    pool.begin_frame();
    assert_eq!(pool.reader_count(), 2);
}

#[test]
fn a_third_reversed_video_is_not_left_out_of_an_exact_frame() {
    let media = ["h264-aac.mp4", "vp8.webm", "mpeg4.m4v"].map(asset);
    let (mut pool, _) = pool_with(&media, ReaderOptions::default());
    pool.set_rate(1);
    let pace = Pace::Reverse {
        speed: app_core::Speed::NORMAL,
    };
    for t in [300, 260] {
        pool.begin_frame();
        for asset in &media {
            let found = pool.video(asset.id, ms(t), pace, FetchPolicy::Exact);
            assert!(matches!(found, FrameLookup::Exact(_)), "{found:?}");
        }
        assert_eq!(pool.reverse_readers(), MAX_REVERSE_READERS);
    }
}

#[test]
fn lower_limits_close_idle_readers_only() {
    let media = ["h264-aac.mp4", "vp8.webm", "mpeg4.m4v", "mjpeg.avi"].map(asset);
    let (mut pool, _) = pool_with(&media, ReaderOptions::default());
    let [a, b, c, d] = media.each_ref().map(|asset| asset.id);
    pool.begin_frame();
    exact(&mut pool, a, ms(0));
    exact(&mut pool, b, ms(0));
    pool.begin_frame();
    exact(&mut pool, b, ms(33));
    exact(&mut pool, c, ms(0));
    pool.prime(d, ms(0), (0, 0), Pace::NORMAL);
    let open = |pool: &ReaderPool| [a, b, c, d].map(|id| pool.decode_path(id).is_some());
    assert_eq!(open(&pool), [true; 4]);
    pool.set_limits(1, 1, 0);
    assert_eq!(
        open(&pool),
        [false, true, true, true],
        "only A is neither on screen nor about to be"
    );
    // The current frame still gets every layer, also those over the limit.
    pool.begin_frame();
    exact(&mut pool, b, ms(66));
    exact(&mut pool, c, ms(33));
    assert_eq!(open(&pool), [false, true, true, true]);
    // C and D start to be idle: they go one frame later.
    pool.begin_frame();
    exact(&mut pool, b, ms(100));
    exact(&mut pool, d, ms(0));
    pool.begin_frame();
    exact(&mut pool, b, ms(133));
    pool.begin_frame();
    assert_eq!(open(&pool), [false, true, false, false]);
}

#[test]
fn images_over_the_budget_go_unless_they_are_on_screen() {
    let media = ["image.png", "image.bmp", "image.tiff"].map(asset);
    let [a, b, c] = media.each_ref().map(|asset| asset.id);
    let (mut pool, _) = pool_with(&media, ReaderOptions::default());
    let show = |pool: &mut ReaderPool, ids: &[MediaId]| {
        pool.begin_frame();
        for &id in ids {
            let found = pool.image(id, FetchPolicy::Exact);
            assert!(matches!(found, FrameLookup::Exact(_)), "{found:?}");
        }
    };
    show(&mut pool, &[a, b, c]);
    let all = pool.images.bytes();
    show(&mut pool, &[a, b]);
    show(&mut pool, &[a, b]);
    pool.set_limits(8, 4, 1);
    let shown = pool.images.bytes();
    assert!(shown > 1 && shown < all, "C went, A and B are on screen");
    // Both stay without being decoded again.
    for _ in 0..3 {
        pool.begin_frame();
        for id in [a, b] {
            let found = pool.image(id, FetchPolicy::BestAvailable);
            assert!(matches!(found, FrameLookup::Exact(_)), "{found:?}");
        }
    }
    show(&mut pool, &[a]);
    show(&mut pool, &[a]);
    pool.set_limits(8, 4, 1);
    assert!(pool.images.bytes() < shown, "B went too");
}

#[test]
fn two_layers_of_one_media_at_different_times_get_two_readers() {
    let clip = asset("h264-aac.mp4");
    let (mut pool, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    let frame = Time::from_flicks(app_core::FLICKS_PER_SECOND / 30);
    for n in 0..5 {
        pool.begin_frame();
        let step = Time::from_flicks(frame.flicks() * n);
        exact(&mut pool, clip.id, ms(100) + step);
        exact(&mut pool, clip.id, ms(600) + step);
    }
    assert_eq!(pool.reader_count(), 2, "one reader per layer, no ping-pong");
}

#[test]
fn idle_readers_close_after_five_seconds() {
    let clip = asset("h264-aac.mp4");
    let (mut pool, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    pool.begin_frame();
    exact(&mut pool, clip.id, ms(100));
    assert_eq!(pool.reader_count(), 1);
    pool.begin_frame();
    assert_eq!(pool.reader_count(), 1, "used a moment ago");
    pool.readers[0].last_used -= IDLE_CLOSE;
    pool.begin_frame();
    assert_eq!(pool.reader_count(), 0);
}

#[test]
fn relinked_media_get_a_new_reader_and_new_frame_ids() {
    let mut clip = asset("h264-aac.mp4");
    let (mut pool, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    pool.begin_frame();
    let before = exact(&mut pool, clip.id, ms(100)).id();
    clip.path = MediaPath::absolute(fixture("mpeg4.m4v").to_string_lossy());
    let mut project = Project::new("relinked");
    project.media = vec![clip.clone()];
    pool.set_project(&project);
    assert_eq!(pool.reader_count(), 0, "the old file's reader closed");
    pool.begin_frame();
    let after = exact(&mut pool, clip.id, ms(100)).id();
    assert_eq!(after.media, before.media);
    assert_ne!(after.source, before.source);
}

#[test]
fn offline_media_maps_to_the_offline_placeholder() {
    let kind = |kind| placeholder_for(&MediaError::new(kind, "x"));
    assert_eq!(kind(MediaErrorKind::FileNotFound), PlaceholderKind::Offline);
    assert_eq!(kind(MediaErrorKind::AccessDenied), PlaceholderKind::Offline);
    assert_eq!(
        kind(MediaErrorKind::UnsupportedPath),
        PlaceholderKind::Offline
    );
    assert_eq!(kind(MediaErrorKind::Damaged), PlaceholderKind::DecodeError);
    assert_eq!(
        kind(MediaErrorKind::UnsupportedCodec),
        PlaceholderKind::DecodeError
    );
}

/// A project whose main track plays `clip` as (timeline start, duration, source in) in ms.
fn edit(media: &MediaAsset, clips: &[(i64, i64, i64)]) -> Project {
    let mut project = Project::new("edit");
    project.media = vec![media.clone()];
    let main = project.main_index().expect("main track");
    for &(start, duration, source_in) in clips {
        project.tracks[main]
            .clips
            .push(app_core::Clip::from(app_core::ClipFields {
                source: app_core::ClipSource::media_at(media.id, ms(source_in)),
                ..app_core::Clip::color("V", ms(start), ms(duration), app_core::Rgba8::BLACK).into()
            }));
    }
    project
}

/// Plays `project` frame by frame like the render thread: the lookups of the frame's plan,
/// then the scheduler's lookahead primes readers. `policy` for the lookups; `pace` between
/// frames. Returns the lookups of each frame.
fn play(
    pool: &mut ReaderPool,
    project: &Project,
    frames: std::ops::Range<i64>,
    policy: FetchPolicy,
    pace: Duration,
) -> Vec<FrameLookup> {
    let catalog = app_core::effects::EffectCatalog::default();
    play_with(pool, project, frames, policy, pace, &catalog)
}

/// [`play`] with plans built against `catalog` (transitions need their package).
fn play_with(
    pool: &mut ReaderPool,
    project: &Project,
    frames: std::ops::Range<i64>,
    policy: FetchPolicy,
    pace: Duration,
    catalog: &app_core::effects::EffectCatalog,
) -> Vec<FrameLookup> {
    use crate::playback::{Rate, scheduler};
    use crate::render::{LayerContent, NoText, build_plan_with};
    pool.set_project(project);
    pool.set_rate(1);
    let rate = project.settings.frame_rate;
    let mut needs = Vec::new();
    let mut lookups = Vec::new();
    for n in frames {
        let t = Time::from_frames(n, rate);
        let plan = build_plan_with(project, t, (64, 64), &mut NoText, catalog);
        pool.begin_frame();
        for layer in &plan.layers {
            if let LayerContent::Video {
                media,
                sample_time,
                pace,
                ..
            } = &layer.content
            {
                lookups.push(pool.video(*media, *sample_time, *pace, policy));
            }
        }
        scheduler::lookahead(
            project,
            t,
            Rate::FORWARD,
            false,
            scheduler::LOOKAHEAD,
            &mut needs,
        );
        for need in &needs {
            pool.prime(need.media, need.sample_time, need.neighbours, need.pace);
        }
        std::thread::sleep(pace);
    }
    lookups
}

#[test]
fn a_split_point_plays_without_a_seek() {
    let clip = asset("h264-aac.mp4");
    // Split at 400 ms: the second half continues the source.
    let project = edit(&clip, &[(0, 400, 100), (400, 500, 500)]);
    let (mut pool, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    let lookups = play(
        &mut pool,
        &project,
        0..27,
        FetchPolicy::Exact,
        Duration::ZERO,
    );
    assert_eq!(lookups.len(), 27);
    assert_eq!(pool.reader_count(), 1, "one reader across the split");
    assert_eq!(pool.seek_count(clip.id), 1, "only the first frame seeks");
}

#[test]
fn a_jump_cut_is_primed_before_it_starts() {
    let clip = asset("h264-aac.mp4");
    // A backwards jump cut at 300 ms: source 500..800 ms, then 0..300 ms.
    let project = edit(&clip, &[(0, 300, 500), (300, 300, 0)]);
    let (mut pool, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    // The frames before the cut, at about real time.
    play(
        &mut pool,
        &project,
        0..9,
        FetchPolicy::Exact,
        Duration::from_millis(30),
    );
    assert_eq!(pool.reader_count(), 2, "a second reader for the jump cut");
    let before = pool.seek_count(clip.id);
    assert_eq!(before, 2, "the first frame and the primed reader");
    // The first frame after the cut is ready at once, without waiting.
    let after = play(
        &mut pool,
        &project,
        9..12,
        FetchPolicy::BestAvailable,
        Duration::ZERO,
    );
    for lookup in &after {
        assert!(matches!(lookup, FrameLookup::Exact(_)), "{lookup:?}");
    }
    assert_eq!(pool.seek_count(clip.id), before, "no seek at the cut");
}

#[test]
fn a_transition_is_primed_before_its_window_and_plays_without_waiting() {
    use app_core::effects::{EffectCatalog, EffectRef, PackageSource};
    let clip = asset("h264-aac.mp4");
    // Source 100..500 ms, then a jump to source 600..1000 ms, with a 200 ms transition on the
    // cut at 400 ms: the window [300, 500) ms draws both clips, the right one from source 500 ms.
    let mut project = edit(&clip, &[(0, 400, 100), (400, 400, 600)]);
    let main = project.main_index().expect("main track");
    project.tracks[main].clips[0].transition = Some(app_core::Transition {
        effect: EffectRef {
            id: "dissolve".parse().unwrap(),
            version: 1,
        },
        duration: ms(200),
        params: Default::default(),
    });
    project.validate().expect("valid");
    let mut package = PackageSource::new(
        "dissolve",
        r#"{"id":"dissolve","version":1,"kind":"transition","category":"basic",
        "name":{"en":"Dissolve"},"transition":{"defaultDurationMs":500}}"#,
    );
    package.shader =
        Some("fn fx_main(uv: vec2<f32>) -> vec4<f32> { return vec4<f32>(0.0); }".into());
    let (catalog, errors) = EffectCatalog::from_packages(vec![package]);
    assert!(errors.is_empty(), "{errors:?}");
    let (mut pool, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    // The frames before the window (frame 9 is 300 ms), at about real time.
    play_with(
        &mut pool,
        &project,
        0..9,
        FetchPolicy::Exact,
        Duration::from_millis(30),
        &catalog,
    );
    assert_eq!(pool.reader_count(), 2, "the right clip's reader is primed");
    let before = pool.seek_count(clip.id);
    // Through the window and past it: every frame of both sides is ready without waiting.
    let lookups = play_with(
        &mut pool,
        &project,
        9..18,
        FetchPolicy::BestAvailable,
        Duration::from_millis(30),
        &catalog,
    );
    // Frames 9..15 draw two layers, 15..18 one.
    assert_eq!(lookups.len(), 6 * 2 + 3);
    for lookup in &lookups {
        assert!(matches!(lookup, FrameLookup::Exact(_)), "{lookup:?}");
    }
    assert_eq!(pool.seek_count(clip.id), before, "no seek in the window");
}

#[test]
fn a_slow_reader_catches_up() {
    let clip = asset("h264-aac.mp4");
    let project = edit(&clip, &[(0, 1000, 0)]);
    let (mut pool, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    pool.decode_delay = Duration::from_millis(30);
    pool.set_project(&project);
    pool.set_rate(1);
    let frame = app_core::FLICKS_PER_SECOND / 30;
    let mut discarded = false;
    // Playback runs six times as fast as the reader decodes: the playhead follows the frames
    // that the reader published, not the wall clock, so a busy machine slows both down alike.
    // The reader falls behind, discards non-reference frames, then jumps ahead.
    let start = Instant::now();
    let mut playhead = 0;
    while pool.catch_up_count(clip.id) == 0 {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "jumped ahead when far behind (playhead at frame {playhead})"
        );
        pool.begin_frame();
        let t = Time::from_flicks(frame * playhead + frame / 2);
        pool.video(clip.id, t, Pace::NORMAL, FetchPolicy::BestAvailable);
        discarded |= pool.readers[0].discard() == queue::Discard::NonRef;
        std::thread::sleep(Duration::from_millis(5));
        if let Some(newest) = pool.readers[0].published().last() {
            // At most the 28th of the clip's 30 frames.
            playhead = (6 * (newest.flicks() / frame + 1)).min(27);
        }
    }
    assert!(
        discarded,
        "non-reference frames were discarded while behind"
    );
    assert_eq!(pool.reader_count(), 1);
}

#[test]
fn keyframes_only_decodes_only_keyframes() {
    let clip = asset("h264-aac.mp4");
    let (mut pool, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    // Shuttle at 4x (`Exact` lookups would decode every frame).
    pool.set_rate(4);
    // The fixture has one keyframe at 0: every later time holds it.
    let start = Instant::now();
    let frame = loop {
        pool.begin_frame();
        match pool.video(clip.id, ms(500), Pace::NORMAL, FetchPolicy::BestAvailable) {
            FrameLookup::Exact(frame) => break frame,
            other => assert!(start.elapsed() < Duration::from_secs(10), "{other:?}"),
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(frame.pts(), Some(Time::ZERO));
    assert_eq!(pool.readers[0].published(), vec![Time::ZERO]);
}

// ---- GOP-reverse mode (`clip-speed-audio.md` §5.2) ------------------------------------------

const REVERSE: Pace = Pace::Reverse {
    speed: app_core::Speed::NORMAL,
};

const HALF_SOURCE_FRAME: Time = Time::from_flicks(app_core::FLICKS_PER_SECOND / 60);

/// Media time of the centre of frame `n` of a 30 fps source.
fn centre(n: i64) -> Time {
    Time::from_flicks(n * app_core::FLICKS_PER_SECOND / 30) + HALF_SOURCE_FRAME
}

fn lookup(pool: &mut ReaderPool, media: MediaId, t: Time, pace: Pace) -> FrameLookup {
    pool.begin_frame();
    pool.video(media, t, pace, FetchPolicy::Exact)
}

fn pts_of(lookup: &FrameLookup) -> Time {
    match lookup {
        FrameLookup::Exact(frame) => frame.pts().expect("a video frame"),
        other => panic!("expected an exact frame, got {other:?}"),
    }
}

#[test]
fn reverse_mode_with_a_tiny_window_returns_the_frames_of_forward_decoding() {
    // Keyframes at 0, 12, 21, 30, 39, 48, 57; room for 3 frames per window, so every GOP is
    // decoded several times over.
    let clip = asset("numbered-gop.mp4");
    let (mut forward, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    let (mut reverse, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    reverse.set_rate(1);
    let frame_bytes = match lookup(&mut forward, clip.id, centre(0), Pace::NORMAL) {
        FrameLookup::Exact(frame) => frame.data().cpu_bytes(),
        other => panic!("{other:?}"),
    };
    reverse.window_bytes = 3 * frame_bytes;
    let mut max_bytes = 0;
    for n in (0..60).rev() {
        let expected = pts_of(&lookup(&mut forward, clip.id, centre(n), Pace::NORMAL));
        let got = pts_of(&lookup(&mut reverse, clip.id, centre(n), REVERSE));
        assert_eq!(got, expected, "frame {n}");
        assert_eq!(got, centre(n) - HALF_SOURCE_FRAME, "frame {n}");
        max_bytes = max_bytes.max(reverse.readers[0].window_bytes());
    }
    assert_eq!(reverse.reader_count(), 1);
    assert_eq!(reverse.reverse_readers(), 1);
    assert!(
        max_bytes <= 2 * 3 * frame_bytes,
        "two windows at most: {max_bytes} bytes"
    );
    // 60 frames in windows of 3: about 20 windows, each its own seek.
    let seeks = reverse.seek_count(clip.id);
    assert!((20..=24).contains(&seeks), "{seeks} seeks");
    // Each window decoded forward from its keyframe: frames below the window were decoded
    // again (more frames published than shown).
    assert!(reverse.readers[0].published().len() > 60);
}

#[test]
fn reverse_playback_crosses_gop_boundaries_without_waiting() {
    let clip = asset("numbered-gop.mp4");
    let (mut pool, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    pool.set_rate(1);
    // The first frame waits for its window; the next earlier windows are prepared meanwhile.
    assert_eq!(
        pts_of(&lookup(&mut pool, clip.id, centre(59), REVERSE)),
        centre(59) - HALF_SOURCE_FRAME
    );
    let mut late = Vec::new();
    for n in (0..59).rev() {
        std::thread::sleep(Duration::from_millis(15));
        pool.begin_frame();
        match pool.video(clip.id, centre(n), REVERSE, FetchPolicy::BestAvailable) {
            FrameLookup::Exact(frame) => {
                assert_eq!(
                    frame.pts(),
                    Some(centre(n) - HALF_SOURCE_FRAME),
                    "frame {n}"
                );
            }
            _ => late.push(n),
        }
    }
    assert!(late.is_empty(), "frames not ready in time: {late:?}");
    // One seek per GOP (7) and two looks below the first frame (they land on it twice).
    let seeks = pool.seek_count(clip.id);
    assert!(seeks <= 9, "{seeks} seeks");
}

/// `project` with its main-track clips reversed at `speed` percent.
fn reversed(mut project: Project, speed: u16) -> Project {
    let main = project.main_index().expect("main track");
    for clip in &mut project.tracks[main].clips {
        if let app_core::ClipSource::Media {
            speed: clip_speed,
            reverse,
            ..
        } = &mut clip.source
        {
            *clip_speed = app_core::Speed::new(speed).expect("speed");
            *reverse = true;
        }
    }
    project
}

#[test]
fn a_split_reversed_clip_plays_on_one_reverse_reader() {
    let clip = asset("numbered-gop.mp4");
    // Source 100..1900 ms reversed, whole and split at 900 ms (the halves as a split makes
    // them: the left half shows the top of the range).
    let whole = reversed(edit(&clip, &[(0, 1800, 100)]), 100);
    let split = reversed(edit(&clip, &[(0, 900, 1000), (900, 900, 100)]), 100);
    let mut seeks = Vec::new();
    let mut shown = Vec::new();
    for project in [&whole, &split] {
        let (mut pool, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
        let lookups = play(
            &mut pool,
            project,
            0..54,
            FetchPolicy::Exact,
            Duration::ZERO,
        );
        assert_eq!(pool.reader_count(), 1, "one reader across the split");
        assert_eq!(pool.reverse_readers(), 1);
        seeks.push(pool.seek_count(clip.id));
        shown.push(lookups.iter().map(pts_of).collect::<Vec<_>>());
    }
    assert_eq!(shown[0], shown[1], "the same frames");
    assert!(shown[0].windows(2).all(|w| w[0] > w[1]), "downwards");
    // Window seeks depend a little on timing (how far the next window is prepared when the
    // lookup arrives), so two separate runs can differ by one window seek under load (seen as
    // [7, 8] in a full `cargo test --workspace`). The split itself adds none: the one-reader and
    // same-frames checks above are the real guarantee; this only catches a seek per split.
    assert!(
        seeks[1] <= seeks[0] + 1,
        "the split costs no seek: {seeks:?}"
    );
}

#[test]
fn reverse_readers_are_bound_by_direction_and_limited_to_two() {
    let a = asset("numbered-gop.mp4");
    let b = asset("h264-aac.mp4");
    let c = asset("mpeg4.m4v");
    let (mut pool, _) = pool_with(&[a.clone(), b.clone(), c.clone()], ReaderOptions::default());
    pool.set_rate(1);
    pool.begin_frame();
    pts_of(&pool.video(a.id, ms(500), Pace::NORMAL, FetchPolicy::Exact));
    pts_of(&pool.video(a.id, ms(500), REVERSE, FetchPolicy::Exact));
    assert_eq!(
        pool.reader_count(),
        2,
        "a forward and a reverse reader of one media"
    );
    pts_of(&pool.video(b.id, ms(500), REVERSE, FetchPolicy::Exact));
    assert_eq!(pool.reverse_readers(), 2);
    // A third reversed media in the next frame takes the least recently used reverse reader.
    pool.begin_frame();
    pts_of(&pool.video(b.id, ms(466), REVERSE, FetchPolicy::Exact));
    pts_of(&pool.video(c.id, ms(300), REVERSE, FetchPolicy::Exact));
    assert_eq!(pool.reverse_readers(), 2);
    assert_eq!(pool.reader_count(), 3);
    assert!(
        pool.readers.iter().all(|r| !r.reverse || r.media() != a.id),
        "the reverse reader of A was reassigned"
    );
}

#[test]
fn the_effective_rate_switches_to_keyframes_only_above_4x() {
    let clip = asset("numbered-gop.mp4");
    let (mut pool, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
    let at = |speed: u16| Pace::Forward {
        speed: app_core::Speed::new(speed).unwrap(),
    };
    let best = FetchPolicy::BestAvailable;
    let steering = |pool: &ReaderPool, pace| pool.steering(best, pace).1;
    pool.set_rate(1);
    assert!(!steering(&pool, at(400)).keyframes_only, "4x: every frame");
    assert!(steering(&pool, at(400)).catch_up);
    assert!(steering(&pool, at(401)).keyframes_only);
    pool.set_rate(2);
    assert!(steering(&pool, at(200)).catch_up, "2x of 2x");
    assert!(steering(&pool, at(250)).keyframes_only, "5x");
    assert!(
        !pool
            .steering(FetchPolicy::Exact, at(10_000))
            .1
            .keyframes_only,
        "export is exact"
    );
    pool.set_rate(4);
    assert!(
        steering(&pool, at(50)).keyframes_only,
        "the shuttle rule stays"
    );
    pool.set_rate(0);
    assert!(!steering(&pool, at(10_000)).keyframes_only, "paused");
    pool.set_rate(1);
    assert_eq!(
        steering(&pool, Pace::Still).mode,
        Mode::Paused,
        "a freeze frame decodes nothing ahead"
    );
    assert!(pool.steering(best, REVERSE).0, "a reverse reader");
    assert!(!pool.steering(best, REVERSE).1.catch_up);
    // Reverse transport over a reversed clip: the source moves forward.
    pool.set_rate(-1);
    let (reverse, steering_back) = pool.steering(best, REVERSE);
    assert!(!reverse);
    assert_eq!(steering_back.mode, Mode::Playing);
    let (reverse, scrub) = pool.steering(best, Pace::NORMAL);
    assert!(!reverse);
    assert_eq!(
        scrub.mode,
        Mode::Paused,
        "J over a forward clip stays a timed scrub"
    );
}

/// The source frames next to the one shown (`retime-image-processing.md` §4): the right ones after
/// seeks, forwards, backwards and at both ends of the stream, in both kinds of reader.
#[test]
fn a_span_has_the_frames_next_to_the_one_shown() {
    let clip = asset("numbered-gop.mp4");
    let frame = Time(app_core::FLICKS_PER_SECOND / 30);
    let at = |n: i64| Time(frame.flicks() * n + frame.flicks() / 2);
    let number = |found: &crate::render::frames::FrameRef| {
        let pts = found.pts().expect("a video frame");
        (pts.flicks() + frame.flicks() / 2) / frame.flicks()
    };
    let last = 59;
    let forward: Vec<i64> = (0..=last).collect();
    let backward: Vec<i64> = (0..=last).rev().collect();
    // Across keyframes (0, 12, 21, 30, 39, 48, 57), with repeats and small steps both ways.
    let jumps = vec![
        30, 30, 29, 12, 11, 59, 0, 1, 47, 48, 49, 48, 21, 58, 20, 0, 59,
    ];
    let reversed = Pace::Reverse {
        speed: app_core::Speed::NORMAL,
    };
    for pace in [Pace::NORMAL, reversed, Pace::Still] {
        for (before, after) in [(0, 1), (1, 1), (1, 2), (2, 2)] {
            for order in [&forward, &backward, &jumps] {
                let (mut pool, _) =
                    pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
                for &n in order {
                    pool.begin_frame();
                    let span =
                        pool.video_span(clip.id, at(n), (before, after), pace, FetchPolicy::Exact);
                    let case = format!("frame {n} of {pace:?} with {before} + {after}");
                    let FrameLookup::Exact(shown) = &span.frame else {
                        panic!("{case}: {:?}", span.frame);
                    };
                    assert_eq!(number(shown), n, "{case}");
                    assert!(span.complete, "{case}");
                    let first = (n - i64::from(before)).max(0);
                    let end = (n + i64::from(after)).min(last);
                    let numbers = |refs: &[crate::render::frames::FrameRef]| -> Vec<i64> {
                        refs.iter().map(number).collect()
                    };
                    let want: Vec<i64> = (first..n).collect();
                    assert_eq!(numbers(&span.before), want, "before {case}");
                    let want: Vec<i64> = (n + 1..=end).collect();
                    assert_eq!(numbers(&span.after), want, "after {case}");
                }
            }
        }
    }
}

/// The preview gets the frame at once and is told when its neighbours are there too.
#[test]
fn a_span_completes_later_when_nobody_waits() {
    let clip = asset("numbered-gop.mp4");
    let reversed = Pace::Reverse {
        speed: app_core::Speed::NORMAL,
    };
    for pace in [Pace::NORMAL, reversed, Pace::Still] {
        for time in [0, 400, 401, 1000, 1990] {
            let (mut pool, _) = pool_with(std::slice::from_ref(&clip), ReaderOptions::default());
            let start = Instant::now();
            loop {
                pool.begin_frame();
                let policy = FetchPolicy::BestAvailable;
                let span = pool.video_span(clip.id, ms(time), (1, 2), pace, policy);
                if matches!(span.frame, FrameLookup::Exact(_)) && span.complete {
                    assert_eq!(span.before.len(), usize::from(time > 0));
                    assert_eq!(span.after.len(), if time > 1900 { 0 } else { 2 });
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(10),
                    "{pace:?} at {time} ms: {span:?}"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}
