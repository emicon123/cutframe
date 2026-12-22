//! Scrubbing 4K HEVC with and without a proxy on real hardware (`docs/design/performance.md` §8).
//! Ignored by default: it needs a GPU with video decode and the test media outside the
//! repository (`CUTFRAME_TEST_MEDIA`, see AGENTS.md "Test media").
//!
//! ```text
//! CUTFRAME_GPU=integrated CUTFRAME_TEST_MEDIA=D:\cutframe-testmedia \
//!   cargo test --release -p engine --test proxy_scrub_hw -- --ignored --nocapture
//! ```
//!
//! For each clip: makes the proxy with the encoders of this machine (`CUTFRAME_ENCODERS`) and
//! prints its speed as a multiple of realtime, then does the same seeks on the original and on
//! the proxy with a preview pool: a paused `BestAvailable` lookup repeated on every
//! `FrameReady`, as the preview does, until the exact frame is there. Prints p50, p95 and the
//! maximum of the time to the first frame of the new position and to the exact frame. Decoding
//! only: compositing and presenting are not in the numbers.
//!
//! The seek positions are the same in every run. Proxies are kept in the target folder between
//! runs, by source, so a second run (the other adapter) only measures seeks;
//! `CUTFRAME_PROXY_FRESH=1` makes them again. `CUTFRAME_SCRUB_SEEKS` (default 60) is the number
//! of seeks per clip and file.

#![cfg(any(windows, target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use app_core::media::MediaPath;
use app_core::{MediaAsset, MediaId, Project, Time};
use arc_swap::ArcSwap;
use engine::export::encoders::{EncoderFilter, ProbeReport};
use engine::export::plan::VideoCodec;
use engine::media::derived::{DerivedKind, DerivedStore};
use engine::media::proxy::{Eligibility, ProxyObserver, eligibility, estimated_bytes, make_proxy};
use engine::media::readers::{PreviewSources, ReaderEvent, ReaderOptions, ReaderPool};
use engine::media::{fingerprint, probe};
use engine::render::{FetchPolicy, FrameLookup, FrameProvider, GpuContext, Pace};

const CLIPS: [&str; 2] = [
    "phone-iphone-4k-hevc-hlg-dv84-30s.mov",
    "phone-android-4k60-hevc-30s.mp4",
];

fn asset_at(path: &Path) -> MediaAsset {
    let probed = probe(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: fingerprint(path).expect("fingerprint"),
        info: probed.info,
    }
}

struct Quiet(AtomicBool);

impl ProxyObserver for Quiet {
    fn cancel_flag(&self) -> &AtomicBool {
        &self.0
    }
    fn progress(&self, _: f32) {}
}

/// Seek times over the clip: far apart, never in order, the same in every run.
fn positions(duration: Time, count: usize) -> Vec<Time> {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    (0..count)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            Time((state % duration.flicks() as u64) as i64)
        })
        .collect()
}

/// p50, p95 (nearest rank) and maximum, in milliseconds.
fn summary(mut times: Vec<Duration>) -> String {
    times.sort();
    let rank = |p: usize| times[(times.len() * p).div_ceil(100).max(1) - 1].as_secs_f64() * 1e3;
    format!(
        "p50 {:6.1}  p95 {:6.1}  max {:6.1} ms",
        rank(50),
        rank(95),
        rank(100)
    )
}

fn scrub(gpu: &Arc<GpuContext>, asset: &MediaAsset, sources: PreviewSources, seeks: usize) {
    let proxied = !sources.proxies.is_empty();
    let (tx, rx) = std::sync::mpsc::channel();
    let mut pool = ReaderPool::for_preview(
        Some(Arc::clone(gpu)),
        ReaderOptions::default(),
        Arc::new(ArcSwap::from_pointee(sources)),
        move |event| {
            if event == ReaderEvent::FrameReady {
                tx.send(()).ok();
            } else {
                panic!("{event:?}");
            }
        },
    );
    let mut project = Project::new("scrub");
    project.media = vec![asset.clone()];
    pool.set_project(&project);
    let duration = asset.info.duration.expect("duration");
    let (mut first, mut exact) = (Vec::new(), Vec::new());
    let mut previous = None;
    // The first seek opens the reader and is not counted.
    for (n, t) in positions(duration, seeks + 1).into_iter().enumerate() {
        let started = Instant::now();
        let mut shown = None;
        loop {
            pool.begin_frame();
            let answer = pool.video(asset.id, t, Pace::NORMAL, FetchPolicy::BestAvailable);
            let (frame, done) = match answer {
                FrameLookup::Exact(frame) => (Some(frame.id()), true),
                FrameLookup::Stale(frame) => (Some(frame.id()), false),
                FrameLookup::Missing => (None, false),
                FrameLookup::Failed(kind) => panic!("{kind:?}"),
            };
            if shown.is_none() && frame.is_some() && (done || frame != previous) {
                shown = Some(started.elapsed());
            }
            if done {
                previous = frame;
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "stuck at {t:?}: {frame:?} after {} seeks",
                pool.seek_count(asset.id)
            );
            rx.recv_timeout(Duration::from_millis(100)).ok();
        }
        assert_eq!(pool.proxy_layers(), u32::from(proxied));
        if n > 0 {
            exact.push(started.elapsed());
            first.push(shown.expect("a frame was shown"));
        }
    }
    let what = if proxied { "proxy   " } else { "original" };
    println!(
        "  {what} ({:?}, {seeks} seeks)",
        pool.decode_path(asset.id).expect("a reader")
    );
    println!("    first frame  {}", summary(first));
    println!("    exact frame  {}", summary(exact));
}

#[test]
#[ignore = "needs a GPU with video decode and CUTFRAME_TEST_MEDIA"]
fn scrubbing_with_and_without_a_proxy() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .try_init()
        .ok();
    let Some(folder) = std::env::var_os("CUTFRAME_TEST_MEDIA").map(PathBuf::from) else {
        println!("skipped: CUTFRAME_TEST_MEDIA is not set");
        return;
    };
    let seeks = std::env::var("CUTFRAME_SCRUB_SEEKS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(60);
    let gpu = Arc::new(GpuContext::new().expect("a GPU"));
    println!("adapter: {}", gpu.adapter.get_info().name);
    let encoders = ProbeReport::run(&EncoderFilter::from_env()).candidates(VideoCodec::H264, None);
    println!(
        "encoders: {:?}",
        encoders.iter().map(|c| c.kind).collect::<Vec<_>>()
    );
    let store = DerivedStore::open(
        &Path::new(env!("CARGO_TARGET_TMPDIR")).join("scrub"),
        u64::MAX,
    )
    .expect("store");
    let fresh = std::env::var_os("CUTFRAME_PROXY_FRESH").is_some();

    for name in CLIPS {
        let asset = asset_at(&folder.join(name));
        assert_eq!(eligibility(&asset.info), Eligibility::Heavy);
        println!("{name}");
        let hash = asset.fingerprint.hash.clone();
        let cached = store.get(DerivedKind::Proxy, &hash).filter(|_| !fresh);
        let proxy = cached.unwrap_or_else(|| {
            let out = store.begin(DerivedKind::Proxy, &hash).expect("begin");
            let started = Instant::now();
            let observer = Quiet(AtomicBool::new(false));
            let file = make_proxy(&asset, &encoders, out, &observer).expect("a proxy");
            let elapsed = started.elapsed().as_secs_f64();
            let duration = asset.info.duration.expect("duration").as_seconds_f64();
            println!(
                "  proxy: {} frames in {elapsed:.1} s = {:.2}x realtime, {:.0} fps; {:.0} MB, \
                 estimate {:.0} MB",
                file.meta.frames,
                duration / elapsed,
                f64::from(file.meta.frames) / elapsed,
                file.meta.bytes as f64 / 1e6,
                estimated_bytes(&asset.info) as f64 / 1e6,
            );
            file
        });
        scrub(&gpu, &asset, PreviewSources::default(), seeks);
        let sources = PreviewSources {
            proxies: [(hash, proxy)].into(),
            segments: None,
        };
        scrub(&gpu, &asset, sources, seeks);
    }
}
