//! Audio readers and the mixer on the committed FFmpeg fixtures (playback.md §6.3, §6.4, §12):
//! resampling, sample-accurate seeks (with `origin` and audio that starts after the video),
//! volume, split points without a seek and pre-seeked jump cuts.

use std::f64::consts::PI;
use std::path::{Path, PathBuf};

use app_core::media::MediaPath;
use app_core::model::{ClipId, ClipSource};
use app_core::{Animated, AudioProps, Clip, ClipFields, MediaAsset, MediaId, Project, Time};
use engine::audio::{AudioReader, AudioSources, mix_block, sample_offset};
use engine::media::{fingerprint, probe};

const SR: u32 = 48_000;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/media")
        .join(name)
}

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

fn clip(media: MediaId, start: Time, duration: Time, source_in: Time) -> Clip {
    Clip::from(ClipFields {
        color: None,
        markers: Vec::new(),
        id: ClipId::new(),
        name: "A".into(),
        start,
        duration,
        source: ClipSource::media_at(media, source_in),
        link: None,
        group: None,
        visual: None,
        audio: Some(AudioProps::default()),
        animations: app_core::effects::ClipAnimations::default(),
        effects: Vec::new(),
        transition: None,
    })
}

fn project(asset: MediaAsset, clips: Vec<Clip>) -> Project {
    let mut project = Project::new("audio");
    project.media.push(asset);
    project.tracks[1].clips = clips;
    project
}

/// `frames` frames read from `reader` (stereo interleaved).
fn read(reader: &mut AudioReader, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; 2 * frames];
    reader.read(&mut out).expect("read");
    out
}

fn left(stereo: &[f32]) -> Vec<f32> {
    stereo.iter().step_by(2).copied().collect()
}

fn max_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max)
}

/// 1 kHz at `amplitude`, sample `k` at 48 kHz from media time `start` (seconds).
fn sine(amplitude: f32, start: f64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|k| {
            let t = start + k as f64 / 48_000.0;
            amplitude * (2.0 * PI * 1000.0 * t).sin() as f32
        })
        .collect()
}

/// Mixes `frames` from `start` in blocks of `block`.
fn mix(project: &Project, sources: &mut AudioSources, start: Time, frames: usize) -> Vec<f32> {
    let mut out = Vec::new();
    let mut done = 0;
    while done < frames {
        let n = (frames - done).min(256);
        let mut buf = vec![0.0; 2 * n];
        mix_block(
            project,
            start + sample_offset(done as i64, SR),
            n,
            SR,
            sources,
            &mut buf,
            None,
        );
        out.extend(buf);
        done += n;
    }
    out
}

#[test]
fn a_48k_stereo_source_reads_exactly_and_seeks_sample_accurately() {
    let path = fixture("sine-1k-48k.flac");
    let asset = asset_at(&path);
    let stream = asset.info.audio[0].stream_index;
    let mut reader = AudioReader::open(&path, stream, asset.info.origin, SR).unwrap();
    let all = read(&mut reader, 40_000);
    assert!(max_diff(&left(&all), &sine(1.0, 0.0, 40_000)) < 1e-4);
    assert_eq!(reader.seeks(), 0);

    // Seek to an odd sample: the samples equal the continuous decode.
    for target in [12_345usize, 30_001, 7] {
        reader.seek(sample_offset(target as i64, SR)).unwrap();
        let after = read(&mut reader, 2_000);
        assert_eq!(
            &after[..],
            &all[2 * target..2 * (target + 2_000)],
            "seek to {target}"
        );
        assert_eq!(
            reader.position(),
            sample_offset((target + 2_000) as i64, SR)
        );
    }
    // Past the end: silence.
    reader.seek(Time::from_seconds(5)).unwrap();
    assert!(read(&mut reader, 100).iter().all(|&s| s == 0.0));
}

#[test]
fn a_44k_mono_source_is_resampled_in_phase_on_both_channels() {
    let path = fixture("sine-1k-44k-mono.flac");
    let asset = asset_at(&path);
    let mut reader = AudioReader::open(&path, 0, asset.info.origin, SR).unwrap();
    let all = read(&mut reader, 40_000);
    let (l, r): (Vec<f32>, Vec<f32>) = all.chunks(2).map(|f| (f[0], f[1])).unzip();
    assert_eq!(l, r, "mono plays on both channels");
    // In phase with the timeline from the first sample: the resampler adds no delay.
    let error = max_diff(&l[..39_000], &sine(0.5, 0.0, 39_000));
    assert!(error < 0.01, "resampled sine off by {error}");
    assert!(
        l.iter().fold(0.0f32, |m, s| m.max(s.abs())) < 0.51,
        "mono at full level, not -3 dB"
    );

    // A seek lands in phase too.
    reader.seek(sample_offset(24_000, SR)).unwrap();
    let after = left(&read(&mut reader, 4_000));
    let error = max_diff(&after, &sine(0.5, 0.5, 4_000));
    assert!(error < 0.01, "after a seek: off by {error}");
}

#[test]
fn origin_and_late_audio_are_honoured_on_the_vfr_fixture() {
    let path = fixture("vfr-audio-offset.ts");
    let asset = asset_at(&path);
    assert!(asset.info.origin > Time::ZERO, "MPEG-TS starts at 1.4 s");
    let audio = asset.info.audio[0].clone();
    let mut reader = AudioReader::open(&path, audio.stream_index, asset.info.origin, SR).unwrap();
    let all = left(&read(&mut reader, 48_000));
    // The audio starts about 0.25 s after the video: silence before.
    let onset = all.iter().position(|s| s.abs() > 0.05).expect("sound");
    assert!((11_000..12_500).contains(&onset), "onset at sample {onset}");
    assert!(all[..onset - 200].iter().all(|s| s.abs() < 1e-3));

    // Sample-accurate seeks after the onset match the continuous decode (MP2, decoded with
    // preroll), and seeks before it give the silence first.
    for target in [20_017usize, 30_000, 5_000] {
        reader.seek(sample_offset(target as i64, SR)).unwrap();
        let after = left(&read(&mut reader, 4_000));
        let error = max_diff(&after, &all[target..target + 4_000]);
        assert!(error < 2e-3, "seek to {target}: off by {error}");
    }
}

#[test]
fn volume_half_peaks_at_half() {
    let asset = asset_at(&fixture("sine-1k-48k.flac"));
    let mut c = clip(
        asset.id,
        Time::ZERO,
        Time(app_core::FLICKS_PER_SECOND / 2),
        Time::ZERO,
    );
    c.audio.as_mut().unwrap().volume = Animated::constant(0.5);
    let project = project(asset, vec![c]);
    let mut sources = AudioSources::new();
    let out = mix(&project, &mut sources, Time::ZERO, 24_000);
    let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!((peak - 0.5).abs() < 1e-3, "peak {peak}");
    assert!(max_diff(&left(&out), &sine(0.5, 0.0, 24_000)) < 1e-4);
}

#[test]
fn a_split_point_plays_without_a_seek() {
    let asset = asset_at(&fixture("sine-1k-48k.flac"));
    let id = asset.id;
    let half = Time(app_core::FLICKS_PER_SECOND / 2);
    let split = vec![
        clip(id, Time::ZERO, half, Time::ZERO),
        clip(id, half, half, half),
    ];
    let whole = vec![clip(id, Time::ZERO, Time::from_seconds(1), Time::ZERO)];
    let mut sources = AudioSources::new();
    let a = mix(
        &project(asset.clone(), split),
        &mut sources,
        Time::ZERO,
        47_000,
    );
    assert_eq!(sources.seeks(), 0, "the reader continued across the split");
    assert_eq!(sources.reader_count(), 1);
    let b = mix(
        &project(asset, whole),
        &mut AudioSources::new(),
        Time::ZERO,
        47_000,
    );
    assert_eq!(a, b, "the split is inaudible");
}

#[test]
fn a_jump_cut_is_primed_before_it_starts() {
    let asset = asset_at(&fixture("sine-1k-48k.flac"));
    let id = asset.id;
    let half = Time(app_core::FLICKS_PER_SECOND / 2);
    let tenth = Time(app_core::FLICKS_PER_SECOND / 10);
    let project = project(
        asset,
        vec![
            clip(id, Time::ZERO, half, Time::ZERO),
            clip(id, half, half - tenth, tenth),
        ],
    );
    let mut sources = AudioSources::new();
    // Up to the cut, pre-seeking every 100 ms as the feeder does.
    let mut out = Vec::new();
    for step in 0..5 {
        let start = Time(app_core::FLICKS_PER_SECOND / 10 * step);
        sources.prefetch(
            &project,
            start,
            Time(app_core::FLICKS_PER_SECOND * 3 / 2),
            SR,
        );
        out.extend(mix(&project, &mut sources, start, 4_800));
    }
    let seeks = sources.seeks();
    assert_eq!(seeks, 1, "one pre-seek for the jump cut");
    out.extend(mix(&project, &mut sources, half, 4_800));
    assert_eq!(sources.seeks(), seeks, "no seek when the cut plays");
    assert_eq!(sources.reader_count(), 2, "A/B readers");
    let after_cut = left(&out[2 * 24_000..]);
    assert!(max_diff(&after_cut, &sine(1.0, 0.1, 4_800)) < 1e-4);
}

#[test]
fn offline_media_is_a_silent_voice() {
    let mut asset = asset_at(&fixture("sine-1k-48k.flac"));
    asset.path = MediaPath::absolute("C:/no/such/folder/sine.flac");
    let c = clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
    let project = project(asset, vec![c]);
    let mut sources = AudioSources::new();
    let out = mix(&project, &mut sources, Time::ZERO, 2_048);
    assert!(out.iter().all(|&s| s == 0.0));
    assert_eq!(sources.reader_count(), 0);
}

/// The speech mix (design `captions.md` §9): a 48 kHz stereo 1 kHz tone comes out at 16 kHz mono
/// with the right length and frequency; a muted track is silent; cancel stops it.
#[test]
fn the_speech_mix_is_16k_mono() {
    use std::sync::atomic::AtomicBool;

    use engine::speech::{Cancelled, SPEECH_SAMPLE_RATE, mix_speech_audio};

    let asset = asset_at(&fixture("sine-1k-48k.flac"));
    let id = asset.id;
    let length = Time(app_core::FLICKS_PER_SECOND / 2);
    let mut project = project(asset, vec![clip(id, Time::ZERO, length, Time::ZERO)]);
    let mut calls = 0;
    let samples = mix_speech_audio(&project, &AtomicBool::new(false), &mut |done, total| {
        calls += 1;
        assert!(done <= total);
    })
    .unwrap();
    assert_eq!(samples.len(), (SPEECH_SAMPLE_RATE / 2) as usize);
    assert!(calls >= 7, "{calls} progress calls");
    // 1 kHz over 0.5 s: about 1000 zero crossings (two per period), away from the edges.
    let middle = &samples[800..7200];
    let crossings = middle
        .windows(2)
        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
        .count();
    assert!((790..=810).contains(&crossings), "{crossings} crossings");
    let peak = middle.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(peak > 0.9, "peak {peak}");

    project.tracks[1].muted = true;
    let muted = mix_speech_audio(&project, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
    assert!(muted.iter().all(|&s| s == 0.0));
    assert_eq!(
        mix_speech_audio(&project, &AtomicBool::new(true), &mut |_, _| {}),
        Err(Cancelled)
    );
}

/// The blocks of the speech mix put together are the whole mix, and the envelope (design
/// `speech-tools.md` §4.2) of tone, silence, quieter tone has their levels, 10 ms per value.
#[test]
fn the_speech_envelope_shows_tones_and_the_silence_between() {
    use std::sync::atomic::AtomicBool;

    use app_core::silence::ENVELOPE_FLOOR_DB;
    use engine::speech::{Cancelled, mix_speech_audio, speech_blocks, speech_envelope};

    let ms = |n: i64| Time(n * app_core::FLICKS_PER_SECOND / 1000);
    let asset = asset_at(&fixture("sine-1k-48k.flac"));
    let id = asset.id;
    let mut quiet = clip(id, ms(600), ms(305), Time::ZERO);
    quiet.audio.as_mut().unwrap().volume = app_core::Animated::constant(0.1);
    let project = project(
        asset,
        vec![clip(id, Time::ZERO, ms(300), Time::ZERO), quiet],
    );
    let go = AtomicBool::new(false);

    let mut blocks = Vec::new();
    speech_blocks(&project, &go, &mut |_, _| {}, &mut |b| {
        blocks.push(b.to_vec())
    })
    .unwrap();
    assert!(blocks.len() > 1);
    let whole = mix_speech_audio(&project, &go, &mut |_, _| {}).unwrap();
    assert_eq!(blocks.concat(), whole);

    let envelope = speech_envelope(&project, &go, &mut |_, _| {}).unwrap();
    assert_eq!(envelope.len(), 91, "the last window is half full");
    let loud = envelope[15];
    // Away from the edges, where the resampler rings.
    for (i, &level) in envelope.iter().enumerate() {
        match i {
            2..=27 => assert!((level - loud).abs() < 0.5, "{i}: {level}"),
            32..=57 => assert_eq!(level, ENVELOPE_FLOOR_DB, "{i}"),
            62..=87 => assert!((level - (loud - 20.0)).abs() < 0.5, "{i}: {level}"),
            _ => {}
        }
    }
    assert!(
        (-4.0..0.0).contains(&loud),
        "a full-scale sine is -3 dBFS: {loud}"
    );
    let stop = AtomicBool::new(true);
    assert_eq!(
        speech_envelope(&project, &stop, &mut |_, _| {}),
        Err(Cancelled)
    );
}

/// Export parity for the mixer gains (audio-basics.md §9): export, audio-only export and
/// playback all mix with `mix_block`, so a real source through it shows the gain path: a track at
/// 50 %, the clip panned hard left and the master at 50 % give a quarter on the left and silence
/// on the right, RMS within 0.1 dB.
#[test]
fn track_volume_pan_and_master_volume_scale_a_real_source() {
    let path = fixture("sine-1k-48k.flac");
    let asset = asset_at(&path);
    let id = asset.id;
    let mut panned = clip(id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
    panned.audio.as_mut().unwrap().pan = -1.0;
    let mut project = project(asset, vec![panned]);
    project.tracks[1].volume = 0.5;
    project.master_volume = 0.5;
    let mut sources = AudioSources::new();
    let out = mix(&project, &mut sources, Time::ZERO, 24_000);
    let rms = |samples: Vec<f32>| {
        (samples.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / samples.len() as f64).sqrt()
    };
    let right: Vec<f32> = out.iter().skip(1).step_by(2).copied().collect();
    assert!(right.iter().all(|&s| s == 0.0), "panned hard left");
    let got = rms(left(&out));
    let want = rms(sine(0.25, 0.0, 24_000));
    let db = 20.0 * (got / want).log10();
    assert!(db.abs() < 0.1, "{got} vs {want} ({db} dB)");
}

/// Extract audio (audio-basics.md §5.4): the WAV equals the playback reader's output sample for
/// sample (16-bit quantised), and its length is the media duration at the stream rate.
#[test]
fn extracted_audio_equals_the_reader_output() {
    let path = fixture("sine-1k-44k-mono.flac");
    let asset = asset_at(&path);
    let stream = &asset.info.audio[0];
    let rate = stream.sample_rate;
    let duration = asset.info.duration.expect("duration");
    let dir = std::env::temp_dir().join(format!("cutframe-extract-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("sine audio.wav");
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut last = (0, 0);
    let frames = engine::audio::wav::extract_wav(
        engine::audio::wav::StreamSource {
            path: &path,
            stream_index: stream.stream_index,
            origin: asset.info.origin,
            sample_rate: rate,
        },
        duration,
        &target,
        &cancel,
        &mut |done, total| last = (done, total),
    )
    .unwrap();
    assert_eq!(frames as i64, engine::audio::samples_before(duration, rate));
    assert_eq!(last, (frames, frames));

    let mut reader =
        AudioReader::open(&path, stream.stream_index, asset.info.origin, rate).unwrap();
    let expected: Vec<i16> = read(&mut reader, frames as usize)
        .into_iter()
        .map(engine::audio::wav::quantise)
        .collect();
    let wav = hound::WavReader::open(&target).unwrap();
    assert_eq!(wav.spec().channels, 2);
    assert_eq!(wav.spec().sample_rate, rate);
    let written: Vec<i16> = wav.into_samples().map(Result::unwrap).collect();
    assert_eq!(written.len(), expected.len());
    assert!(written == expected, "sample for sample");

    // Cancel deletes the partial file.
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let cancelled = dir.join("cancelled.wav");
    let result = engine::audio::wav::extract_wav(
        engine::audio::wav::StreamSource {
            path: &path,
            stream_index: stream.stream_index,
            origin: asset.info.origin,
            sample_rate: rate,
        },
        duration,
        &cancelled,
        &cancel,
        &mut |_, _| {},
    );
    assert!(matches!(
        result,
        Err(engine::audio::wav::ExtractError::Cancelled)
    ));
    assert!(!cancelled.exists());
}
