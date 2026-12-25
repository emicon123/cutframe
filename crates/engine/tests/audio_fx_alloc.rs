//! Running effects never allocates (pro-audio.md §4.1): a clip with the whole chain on a track with
//! a strip, ducked by another track, through `MasterBus::render`, under a global allocator that
//! counts allocations of the calling thread.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use app_core::audio_fx::NOISE_BANDS;
use app_core::media::{AudioStreamInfo, Fingerprint, MediaInfo, MediaPath};
use app_core::model::{ClipId, ClipSource, Track, TrackKind};
use app_core::{
    AudioFx, AudioProps, Clip, ClipFields, Compressor, DuckSettings, Ducking, Equalizer,
    MediaAsset, MediaId, MediaKind, Project, Time, TrackAudio, VoiceEffect, VoiceEffectKind,
};
use engine::audio::{FxRack, MasterBus, MixLevels, PcmProvider, Voice, sample_offset};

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
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const SR: u32 = 48_000;

/// Deterministic noise for every voice.
struct Noise {
    seed: u64,
    rack: Option<Box<FxRack>>,
}

impl PcmProvider for Noise {
    fn take_rack(&mut self) -> Option<Box<FxRack>> {
        self.rack.take()
    }

    fn put_rack(&mut self, rack: Box<FxRack>) {
        self.rack = Some(rack);
    }

    fn read(&mut self, _voice: &Voice<'_>, out: &mut [f32]) -> bool {
        for sample in out {
            self.seed = self
                .seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            *sample = (self.seed >> 40) as f32 / (1u64 << 23) as f32 - 1.0;
        }
        true
    }
}

fn clip(media: MediaId, fx: AudioFx) -> Clip {
    Clip::from(ClipFields {
        color: None,
        markers: Vec::new(),
        id: ClipId::new(),
        name: "A".into(),
        start: Time::ZERO,
        duration: Time::from_seconds(600),
        source: ClipSource::media_at(media, Time::ZERO),
        link: None,
        group: None,
        visual: None,
        audio: Some(AudioProps {
            fx,
            ..AudioProps::default()
        }),
        animations: app_core::effects::ClipAnimations::default(),
        effects: Vec::new(),
        transition: None,
    })
}

fn project(voice: VoiceEffectKind) -> Project {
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
    let equalizer = Equalizer {
        low_cut: 80.0,
        low: 3.0,
        low_mid: -2.0,
        mid: 1.0,
        high_mid: 2.0,
        high: 4.0,
    };
    let fx = AudioFx {
        denoise: 0.6,
        noise_profile: vec![-60.0; NOISE_BANDS],
        pitch: 3.0,
        enhance: 0.5,
        equalizer,
        compressor: Some(Compressor::default()),
        voice: Some(VoiceEffect {
            kind: voice,
            amount: 0.5,
        }),
    };
    let mut project = Project::new("alloc");
    project.tracks[1].clips = vec![clip(asset.id, fx)];
    let mut music = Track::new(TrackKind::Audio, "Audio 2");
    music.clips = vec![clip(asset.id, AudioFx::default())];
    music.audio = TrackAudio {
        pan: 0.3,
        equalizer,
        compressor: Some(Compressor::default()),
        ducking: Ducking::Duck(DuckSettings::default()),
    };
    project.tracks.push(music);
    project.media.push(asset);
    project
}

#[test]
fn running_effects_never_allocates() {
    for voice in [
        VoiceEffectKind::Robot,
        VoiceEffectKind::Telephone,
        VoiceEffectKind::Echo,
        VoiceEffectKind::Reverb,
        VoiceEffectKind::Monster,
    ] {
        let project = project(voice);
        let mut sources = Noise {
            seed: 1,
            rack: Some(Box::default()),
        };
        let mut bus = MasterBus::new(SR);
        let mut out = vec![0.0f32; 2 * 1_152];
        let mut levels = MixLevels::SILENT;
        // The first block builds the chains.
        bus.render(&project, Time::ZERO, 256, &mut sources, &mut out, None);
        COUNT.with(|c| c.set(0));
        COUNTING.with(|c| c.set(true));
        for block in 0..600i64 {
            // A jump every 200 blocks: the chains start anew and read ahead.
            let at = sample_offset(block % 200 * 256, SR);
            let levels = Some(&mut levels);
            bus.render(&project, at, 256, &mut sources, &mut out[..512], levels);
        }
        for block in 0..100i64 {
            let at = Time::from_seconds(100) + sample_offset(block * 1_152, SR);
            bus.render(&project, at, 1_152, &mut sources, &mut out, None);
        }
        COUNTING.with(|c| c.set(false));
        assert_eq!(COUNT.with(Cell::get), 0, "{voice:?}");
    }
}
