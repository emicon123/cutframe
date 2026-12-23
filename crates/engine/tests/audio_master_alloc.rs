//! The master stage never allocates per block (audio-polish.md §8): `MasterBus::render` with the
//! limiter on and off and across re-primes (jumps in time), under a global allocator that counts
//! allocations of the calling thread.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use app_core::media::{AudioStreamInfo, Fingerprint, MediaInfo, MediaPath};
use app_core::model::{ClipId, ClipSource};
use app_core::{AudioProps, Clip, ClipFields, MediaAsset, MediaId, MediaKind, Project, Time};
use engine::audio::{
    CurveStage, MasterBus, MixLevels, PcmProvider, Voice, mix_block, sample_offset,
};

struct Counting;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static COUNT: Cell<u64> = const { Cell::new(0) };
}

fn note() {
    // `try_with`: the allocator also runs while thread locals are torn down.
    let _ = COUNTING.try_with(|counting| {
        if counting.get() {
            let _ = COUNT.try_with(|count| count.set(count.get() + 1));
        }
    });
}

// SAFETY: forwards every call to the system allocator unchanged; only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        // SAFETY: the caller's contract is passed on unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        note();
        // SAFETY: as above.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note();
        // SAFETY: as above.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note();
        // SAFETY: as above.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Runs `f` and returns the allocations it made on this thread.
fn allocations(f: impl FnOnce()) -> u64 {
    COUNT.with(|c| c.set(0));
    COUNTING.with(|c| c.set(true));
    f();
    COUNTING.with(|c| c.set(false));
    COUNT.with(|c| c.get())
}

const SR: u32 = 48_000;

/// Loud deterministic noise for every voice (the limiter works hard).
struct Noise(u64);

impl PcmProvider for Noise {
    fn read(&mut self, _voice: &Voice<'_>, out: &mut [f32]) -> bool {
        for sample in out {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            *sample = ((self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.0) * 3.0;
        }
        true
    }
}

fn project() -> Project {
    let asset = MediaAsset {
        id: MediaId::new(),
        kind: MediaKind::Audio,
        path: MediaPath::absolute("C:/does/not/exist.wav"),
        fingerprint: Fingerprint {
            size: 0,
            modified: 0,
            hash: "0".repeat(32),
        },
        info: MediaInfo {
            container: "wav".into(),
            origin: Time::ZERO,
            duration: Some(Time::from_seconds(600)),
            video: None,
            audio: vec![AudioStreamInfo {
                stream_index: 0,
                codec: "pcm_s16le".into(),
                sample_rate: SR,
                channels: 2,
            }],
            animated: false,
        },
    };
    let clip = Clip::from(ClipFields {
        color: None,
        markers: Vec::new(),
        id: ClipId::new(),
        name: "A".into(),
        start: Time::ZERO,
        duration: Time::from_seconds(600),
        source: ClipSource::media_at(asset.id, Time::ZERO),
        link: None,
        group: None,
        visual: None,
        audio: Some(AudioProps {
            channels: app_core::ChannelMode::Mono,
            ..AudioProps::default()
        }),
        animations: app_core::effects::ClipAnimations::default(),
        effects: Vec::new(),
        transition: None,
    });
    let mut project = Project::new("alloc");
    project.media.push(asset);
    project.tracks[1].clips = vec![clip];
    project
}

#[test]
fn master_bus_render_never_allocates() {
    let mut project = project();
    let mut sources = Noise(1);
    let mut bus = MasterBus::new(SR);
    let mut out = vec![0.0f32; 2 * 1_152];
    let mut levels = MixLevels::SILENT;
    let mut render_all = |project: &Project, bus: &mut MasterBus| {
        for block in 0..2_000i64 {
            // A jump every 300 blocks: the bus resets and primes.
            let index = block % 300;
            let at = sample_offset(index * 256, SR);
            bus.render(
                project,
                at,
                256,
                &mut sources,
                &mut out[..512],
                Some(&mut levels),
            );
        }
        // Export-sized blocks (larger than one mix chunk).
        for block in 0..200i64 {
            let at = Time::from_seconds(100) + sample_offset(block * 1_152, SR);
            bus.render(project, at, 1_152, &mut sources, &mut out, None);
        }
    };
    let on = allocations(|| render_all(&project, &mut bus));
    assert_eq!(on, 0, "limiter on");
    project.master_limiter = false;
    let off = allocations(|| render_all(&project, &mut bus));
    assert_eq!(off, 0, "limiter off");
}

/// [`Noise`] through the stage of the voice's speed curve, as `AudioSources` runs it.
struct Curved {
    stage: CurveStage,
    noise: Noise,
    restarts: u32,
}

impl PcmProvider for Curved {
    fn read(&mut self, voice: &Voice<'_>, out: &mut [f32]) -> bool {
        let curve = voice.curve.expect("a curved clip");
        if !self.stage.continues(&curve, Time::ZERO) {
            self.stage.restart(&curve);
            self.restarts += 1;
        }
        let noise = &mut self.noise;
        self.stage
            .take(out, &mut |chunk| {
                noise.read(voice, chunk);
                Ok(())
            })
            .is_ok()
    }
}

/// `mix_block` with a curved clip: no allocation in the mixer or in the stage, not even when it
/// starts over after a jump.
#[test]
fn mixing_a_speed_curve_never_allocates() {
    for preserve_pitch in [true, false] {
        for reverse in [false, true] {
            let mut project = project();
            let clip = &mut project.tracks[1].clips[0];
            clip.audio.as_mut().unwrap().preserve_pitch = preserve_pitch;
            clip.duration = Time::from_seconds(20);
            if let ClipSource::Media {
                curve, reverse: r, ..
            } = &mut clip.source
            {
                let points = app_core::SpeedCurvePreset::Bullet.points();
                *curve = app_core::SpeedCurve::build(&points, Time::from_seconds(20));
                *r = reverse;
            }
            let voice = engine::audio::CurveVoice::of(clip, Time::ZERO).unwrap();
            let mut sources = Curved {
                stage: CurveStage::new(&voice, SR),
                noise: Noise(3),
                restarts: 0,
            };
            let mut out = vec![0.0f32; 2 * 1_152];
            let count = allocations(|| {
                for block in 0..2_000i64 {
                    // A jump of 1 s every 500 blocks.
                    let at = sample_offset(block * 256 + block / 500 * 48_000, SR);
                    mix_block(&project, at, 256, SR, &mut sources, &mut out[..512], None);
                }
                for block in 0..100i64 {
                    let at = sample_offset(block * 1_152, SR);
                    mix_block(&project, at, 1_152, SR, &mut sources, &mut out, None);
                }
            });
            assert_eq!(count, 0, "pitch {preserve_pitch} reverse {reverse}");
            assert_eq!(sources.restarts, 4);
        }
    }
}

/// The live meter on the feeder: `add` (with its 100 ms readings) and `live` never allocate in
/// `ebur128`'s histogram mode (audio-polish.md §5.2.1, the design's must-check).
#[test]
fn loudness_meter_add_and_live_never_allocate() {
    let mut meter = engine::audio::LoudnessMeter::new(SR);
    let mut sources = Noise(2);
    let mut block = vec![0.0f32; 2 * 256];
    let project = project();
    let mut bus = MasterBus::new(SR);
    // Warm up past the 3 s short-term window and the first gating blocks.
    for i in 0..600i64 {
        bus.render(
            &project,
            sample_offset(i * 256, SR),
            256,
            &mut sources,
            &mut block,
            None,
        );
        meter.add(&block);
    }
    let mut readings = 0;
    let count = allocations(|| {
        for i in 600..20_000i64 {
            bus.render(
                &project,
                sample_offset(i * 256, SR),
                256,
                &mut sources,
                &mut block,
                None,
            );
            if meter.add(&block) {
                let live = meter.live();
                readings += usize::from(live.integrated.is_some());
            }
        }
        meter.reset();
        meter.add(&block);
    });
    assert_eq!(count, 0);
    assert!(readings > 1_000);
}
