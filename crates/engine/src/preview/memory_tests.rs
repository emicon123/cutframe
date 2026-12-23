//! The memory budgets applied by the render loop (performance.md §6.1): levels, limits, the
//! shell's callback and the wake of an idle preview on WARP, and, ignored, playback into a real
//! window on a hardware GPU while the pressure rises and falls:
//!
//! ```text
//! CUTFRAME_GPU=integrated CUTFRAME_TEST_MEDIA=D:\cutframe-testmedia \
//!   cargo test -p engine --release --lib preview::memory_tests -- --ignored --nocapture --test-threads 1
//! ```

use std::sync::atomic::AtomicUsize;

use super::*;

/// Readings of a budget of 1000 MB, of which the test says how many percent are used.
#[derive(Clone, Default)]
struct FakeVram {
    percent: Arc<AtomicU32>,
    reads: Arc<AtomicUsize>,
}

impl FakeVram {
    fn set(&self, percent: u32) {
        self.percent.store(percent, Ordering::Relaxed);
    }

    fn reader(&self) -> VramReader {
        let this = self.clone();
        Arc::new(move |_| {
            this.reads.fetch_add(1, Ordering::Relaxed);
            Some(MemoryReading {
                budget: 1000 << 20,
                used: u64::from(this.percent.load(Ordering::Relaxed)) * (10 << 20),
            })
        })
    }
}

fn setup(project: Project, vram: VramReader) -> (PreviewSetup, Receiver<Pressure>) {
    let (tx, rx) = unbounded();
    let setup = PreviewSetup {
        vram,
        on_memory_pressure: Box::new(move |pressure| {
            let _ = tx.send(pressure);
        }),
        ..PreviewSetup::new(Arc::new(ArcSwap::from_pointee(project)))
    };
    (setup, rx)
}

/// A render loop without its thread, and the messages sent to it.
pub(super) fn render_loop(
    setup: PreviewSetup,
    gpu: GpuContext,
    surface: Option<wgpu::Surface<'static>>,
    native: Option<NativeWindow>,
) -> (RenderLoop, Receiver<Message>) {
    let (tx, rx) = unbounded();
    let playback = PreviewHandle::new_playback(&setup, &tx);
    let shared = Shared::new(setup, tx, playback);
    (RenderLoop::new(Arc::new(gpu), surface, native, shared), rx)
}

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn pressure_shrinks_the_limits_and_restores_them() {
    let vram = FakeVram::default();
    let (setup, pressures) = setup(Project::new("Test"), vram.reader());
    let gpu = GpuContext::for_tests().expect("the test GPU");
    let (mut render, _messages) = render_loop(setup, gpu, None, None);
    render.render_offscreen(64, 36).expect("a frame");
    let base = render.memory.base;
    let applied = |render: &RenderLoop| {
        let scene = render.scene.as_ref().expect("a scene");
        (scene.compositor.config().budget, scene.readers.limits())
    };
    let of = |limits: Budgets| {
        let readers = (
            limits.max_readers,
            limits.max_hw_readers,
            limits.image_cache,
        );
        (limits.caches(), readers)
    };
    assert_eq!(applied(&render), of(base), "the limits of this machine");

    let mut now = Instant::now();
    render.check_memory(now);
    assert_eq!(render.memory.wake_after(now), None, "nothing to wait for");

    vram.set(90);
    render.check_memory(now + SECOND / 2);
    assert_eq!(render.memory.pressure, Pressure::Normal, "once a second");
    let mut step = |render: &mut RenderLoop, percent, expected| {
        vram.set(percent);
        now += SECOND;
        render.check_memory(now);
        assert_eq!(render.memory.pressure, expected);
        assert_eq!(applied(render), of(budget::degraded(base, expected)));
        render.render_offscreen(64, 36).expect("it still draws");
        now
    };
    let now = step(&mut render, 90, Pressure::Tight);
    assert_eq!(render.memory.wake_after(now), Some(SECOND));
    assert_eq!(render.drawn_quality(true), PreviewQuality::Full);

    step(&mut render, 99, Pressure::Critical);
    assert_eq!(render.drawn_quality(true), PreviewQuality::Half);
    assert_eq!(render.drawn_quality(false), PreviewQuality::Full, "paused");
    render.quality = PreviewQuality::Quarter;
    assert_eq!(render.drawn_quality(true), PreviewQuality::Quarter);
    render.quality = PreviewQuality::Full;

    step(&mut render, 99, Pressure::Critical);
    step(&mut render, 10, Pressure::Tight);
    let now = step(&mut render, 10, Pressure::Normal);
    assert_eq!(applied(&render), of(base), "everything is back");
    assert_eq!(render.drawn_quality(true), PreviewQuality::Full);
    assert_eq!(render.memory.wake_after(now), None);
    use Pressure::{Critical, Normal, Tight};
    let reported: Vec<_> = pressures.try_iter().collect();
    assert_eq!(reported, [Tight, Critical, Tight, Normal], "changes only");
}

#[test]
fn a_new_device_keeps_the_pressure_and_a_lost_preview_ends_it() {
    let vram = FakeVram::default();
    let (setup, pressures) = setup(Project::new("Test"), vram.reader());
    let gpu = GpuContext::for_tests().expect("the test GPU");
    let (mut render, _messages) = render_loop(setup, gpu, None, None);
    vram.set(99);
    render.check_memory(Instant::now());
    assert_eq!(pressures.try_recv(), Ok(Pressure::Critical));
    render.recover();
    if !render.gave_up() {
        assert_eq!(render.memory.pressure, Pressure::Critical);
        assert!(render.memory.limits.half_quality);
        assert!(pressures.is_empty());
        while !render.gave_up() {
            render.recover();
        }
    }
    let last = pressures.try_iter().last();
    assert_eq!(last, Some(Pressure::Normal), "the shell's jobs go on");
    render.check_memory(Instant::now() + SECOND * 5);
    assert_eq!(render.memory.pressure, Pressure::Normal, "no more readings");
}

/// The shell holds jobs under pressure, so a paused preview must notice that it ended.
#[test]
fn an_idle_preview_notices_the_end_of_the_pressure() {
    let vram = FakeVram::default();
    let (setup, pressures) = setup(Project::new("Test"), vram.reader());
    let Ok(preview) = PreviewHandle::spawn(setup) else {
        eprintln!("skipping GPU test");
        return;
    };
    let next = || pressures.recv_timeout(Duration::from_secs(20));
    vram.set(96);
    preview.request_redraw();
    assert_eq!(next(), Ok(Pressure::Critical));
    vram.set(20);
    assert_eq!(next(), Ok(Pressure::Tight), "no message woke it");
    assert_eq!(next(), Ok(Pressure::Normal));
    let reads = vram.reads.load(Ordering::Relaxed);
    thread::sleep(SECOND * 3 / 2);
    assert_eq!(vram.reads.load(Ordering::Relaxed), reads, "idle again");
    assert_eq!(preview.presented_frames(), 0);
}

#[cfg(windows)]
pub(super) mod hardware {
    use std::num::NonZeroIsize;
    use std::path::PathBuf;

    use app_core::media::MediaPath;
    use app_core::{Clip, ClipFields, ClipSource, FrameRate, MediaAsset, Rgba8, Track, TrackKind};
    use raw_window_handle::Win32WindowHandle;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    };
    use windows::core::w;

    use super::*;

    const SIZE: (u32, u32) = (960, 540);

    /// A small window that does not take the focus. Used on the thread that made it.
    pub(in crate::preview) struct TestWindow(HWND);

    impl TestWindow {
        pub(in crate::preview) fn new(size: (u32, u32)) -> Self {
            // SAFETY: a system window class, no parent, menu, instance or data.
            let window = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                    w!("STATIC"),
                    w!("engine test"),
                    WS_POPUP | WS_VISIBLE,
                    20,
                    20,
                    size.0 as i32,
                    size.1 as i32,
                    None,
                    None,
                    None,
                    None,
                )
            };
            Self(window.expect("a window"))
        }

        pub(in crate::preview) fn native(&self) -> NativeWindow {
            let window = NonZeroIsize::new(self.0.0 as isize).expect("a handle");
            NativeWindow::Window {
                window: RawWindowHandle::Win32(Win32WindowHandle::new(window)),
                display: Some(RawDisplayHandle::Windows(
                    raw_window_handle::WindowsDisplayHandle::new(),
                )),
            }
        }

        pub(in crate::preview) fn pump(&self) {
            let mut message = MSG::default();
            // SAFETY: a writable message, dispatched to windows of this thread.
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            // SAFETY: made by this thread and destroyed once.
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    /// Three 4K HEVC clips at once for 12 s. The middle layer goes at 5 s and another part of it
    /// comes back at 8 s.
    fn project() -> Option<Project> {
        let folder = PathBuf::from(std::env::var_os("CUTFRAME_TEST_MEDIA")?);
        let assets: Vec<MediaAsset> = [
            "phone-iphone-4k-hevc-hlg-dv84-30s.mov",
            "phone-android-4k-hevc-hdr10-pq-20s.mp4",
            "phone-android-4k60-hevc-30s.mp4",
        ]
        .iter()
        .map(|name| {
            let path = folder.join(name);
            let probed = crate::media::probe(&path).expect("probe");
            MediaAsset {
                id: MediaId::new(),
                kind: probed.kind,
                path: MediaPath::absolute(path.to_string_lossy()),
                fingerprint: crate::media::fingerprint(&path).expect("fingerprint"),
                info: probed.info,
            }
        })
        .collect();
        let clip = |asset: usize, start: i64, length: i64, from: i64, opacity: f32| {
            let mut clip = Clip::from(ClipFields {
                source: ClipSource::media_at(assets[asset].id, Time::from_seconds(from)),
                ..Clip::color(
                    "V",
                    Time::from_seconds(start),
                    Time::from_seconds(length),
                    Rgba8::BLACK,
                )
                .into()
            });
            clip.visual.get_or_insert_default().opacity.value = opacity;
            clip
        };
        let mut project = Project::new("Pressure");
        project.settings.width = 1920;
        project.settings.height = 1080;
        project.settings.frame_rate = FrameRate::FPS_30;
        project.tracks[0].clips = vec![clip(0, 0, 12, 0, 1.0)];
        for clips in [
            vec![clip(1, 0, 5, 0, 0.5), clip(1, 8, 4, 12, 0.5)],
            vec![clip(2, 0, 12, 0, 0.5)],
        ] {
            let mut track = Track::new(TrackKind::Video, "Overlay");
            track.clips = clips;
            project.tracks.insert(0, track);
        }
        project.media = assets;
        project.validate().expect("valid");
        Some(project)
    }

    /// What one second of playback showed.
    #[derive(Debug, Default)]
    struct Second {
        presents: u32,
        max_gap: Duration,
        canvas: (u32, u32),
        source_mb: u64,
        hw_readers: usize,
        readers: usize,
        real_used_mb: u64,
        dropped: u32,
        pressure: Pressure,
    }

    #[test]
    #[ignore = "hardware GPU, CUTFRAME_TEST_MEDIA; opens a window for 15 s; use --release"]
    fn playback_goes_on_while_the_pressure_rises_and_falls() {
        let Some(project) = project() else {
            eprintln!("CUTFRAME_TEST_MEDIA is not set");
            return;
        };
        tracing_subscriber::fmt()
            .with_env_filter("engine::preview=debug")
            .with_test_writer()
            .try_init()
            .ok();
        let window = TestWindow::new(SIZE);
        let vram = FakeVram::default();
        vram.set(50);
        let (setup, pressures) = setup(project, vram.reader());
        let (gpu, surface) = create_gpu(Some(&window.native()), AdapterMode::Auto).expect("a GPU");
        assert!(surface.is_some(), "the GPU presents to the window");
        let (mut render, messages) = render_loop(setup, gpu, surface, Some(window.native()));
        render.handle(Message::Resize {
            width: SIZE.0,
            height: SIZE.1,
        });
        render.handle(Message::SetVisible(true));
        let playback = Arc::clone(&render.shared.playback);
        let transport = Arc::clone(&render.shared.transport);
        // Decoders open before the play start, as in a preview that was paused here.
        for _ in 0..100 {
            window.pump();
            render.draw_window(Time::ZERO, false);
            thread::sleep(Duration::from_millis(10));
        }
        playback.toggle();

        let mut seconds: Vec<Second> = Vec::new();
        let mut last_present = Instant::now();
        while transport.is_playing() {
            window.pump();
            for message in messages.try_iter() {
                render.handle(message);
            }
            let at = transport.shown().as_seconds_f64();
            vram.set(match at {
                t if t < 2.0 => 50,
                t if t < 4.0 => 90,
                t if t < 9.0 => 97,
                _ => 50,
            });
            render.check_memory(Instant::now());
            let before = render.shared.presented.load(Ordering::Relaxed);
            if let Some(delay) = render.play_step() {
                thread::sleep(delay);
            }
            let second = at as usize;
            if seconds.len() <= second {
                seconds.resize_with(second + 1, Second::default);
            }
            let now = &mut seconds[second];
            if render.shared.presented.load(Ordering::Relaxed) > before {
                now.presents += 1;
                now.max_gap = now.max_gap.max(last_present.elapsed());
                last_present = Instant::now();
            }
            let scene = render.scene.as_ref().expect("a scene");
            now.canvas = render.canvas.as_ref().expect("a canvas").size;
            now.source_mb = scene.compositor.source_bytes() >> 20;
            now.hw_readers = scene.readers.hw_reader_count();
            now.readers = scene.readers.reader_count();
            now.pressure = render.memory.pressure;
            now.dropped = playback.status().dropped_frames;
        }
        for (n, second) in seconds.iter_mut().enumerate() {
            second.real_used_mb = budget::read_vram(&render.gpu).map_or(0, |v| v.used >> 20);
            eprintln!("{n:2} s: {second:?}");
        }

        use Pressure::{Critical, Normal, Tight};
        let changes: Vec<_> = pressures.try_iter().collect();
        assert_eq!(changes, [Tight, Critical, Tight, Normal]);
        // A level is applied at most a second after its reading: look at settled seconds.
        assert_eq!(seconds[1].canvas, SIZE);
        assert_eq!(seconds[1].hw_readers, 3);
        assert_eq!(seconds[3].pressure, Tight);
        assert_eq!(seconds[3].canvas, SIZE, "full quality");
        let critical = &seconds[6];
        assert_eq!(critical.pressure, Critical);
        assert_eq!(critical.canvas, (SIZE.0 / 2, SIZE.1 / 2), "half quality");
        assert_eq!(
            critical.hw_readers, 2,
            "the layer that ended gave its decoder"
        );
        assert_eq!(seconds[8].hw_readers, 2, "a new layer decodes in software");
        assert_eq!(seconds[8].readers, 3);
        let end = seconds.last().expect("seconds");
        assert_eq!((end.pressure, end.canvas), (Normal, SIZE), "recovered");
        for (n, second) in seconds.iter().enumerate() {
            assert!(second.presents >= 15, "it kept playing in second {n}");
        }
        for (second, limit) in [(3, Tight), (6, Critical), (11, Normal)] {
            let limits = budget::degraded(render.memory.base, limit);
            assert!(seconds[second].source_mb <= limits.source_cache >> 20);
        }
    }

    /// The whole thread with real readings: run it with `CUTFRAME_VRAM_BUDGET_MB=<n>`.
    #[test]
    #[ignore = "hardware GPU, CUTFRAME_TEST_MEDIA; opens a window for 6 s; use --release"]
    fn playback_with_the_budget_of_the_environment() {
        let Some(project) = project() else {
            eprintln!("CUTFRAME_TEST_MEDIA is not set");
            return;
        };
        tracing_subscriber::fmt()
            .with_env_filter("engine::preview=debug")
            .with_test_writer()
            .try_init()
            .ok();
        let window = TestWindow::new(SIZE);
        let (setup, pressures) = setup(project, Arc::new(budget::read_vram));
        let preview = PreviewHandle::spawn_inner(setup, Some(window.native())).expect("a preview");
        preview.resize(SIZE.0, SIZE.1);
        preview.set_visible(true);
        let run = |for_: Duration| {
            let start = Instant::now();
            while start.elapsed() < for_ {
                window.pump();
                thread::sleep(Duration::from_millis(10));
            }
        };
        run(SECOND);
        preview.playback().toggle();
        run(SECOND * 3);
        let before = preview.presented_frames();
        run(SECOND * 3);
        let presented = preview.presented_frames() - before;
        eprintln!(
            "pressure changes: {:?}; {presented} presents in the last 3 s",
            pressures.try_iter().collect::<Vec<_>>()
        );
        assert!(presented > 45, "it plays");
    }
}
