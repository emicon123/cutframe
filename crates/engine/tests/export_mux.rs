//! Export audio and MP4 muxing (`engine::export::{audio, mux}`, export.md §4.5, §4.6, §11
//! "Container checks"): tiny exports of test projects through the same steps as the export loop
//! (offline render on WARP → NV12 pass → OpenH264, `mix_block` → AAC, interleaved MP4), then the
//! file is demuxed and decoded with FFmpeg:
//!
//! - `moov` before `mdat` (`+faststart`);
//! - one H.264 High video stream with `colr` nclx BT.709 / limited and the same in the bitstream
//!   VUI, `frames` packets with a constant `pts` step (CFR);
//! - one AAC-LC stereo stream at the project rate whose decoded length (after the edit list) is
//!   the plan's sample count within one AAC frame, and whose sine peaks at the clip volume;
//! - video and audio start together;
//! - silent timelines get an AAC track of silence;
//! - a cover (task 0650) is a third, attached-picture MJPEG stream and the `covr` atom; the A/V
//!   streams are unchanged and the engine's own probe still picks the H.264 stream.
//!
//! OpenH264 (`libopenh264`, in the pinned build) is the encoder because it runs everywhere,
//! including CI. The HEVC `hvc1` check needs a hardware encoder and is ignored by default on
//! Windows; on macOS the platform chain test exports H.264 and (with the media engine) HEVC
//! through VideoToolbox.
//! Output files go to the temp directory and are deleted; with `CUTFRAME_EXPORT_TEST_KEEP=<dir>`
//! a copy of each is kept in `<dir>` for a look with `ffprobe`.

// FFmpeg's C enums are `i32` in the Windows (MSVC) bindings and `u32` in the macOS ones.
#![allow(clippy::unnecessary_cast)]

use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_core::media::MediaPath;
use app_core::model::ClipId;
use app_core::{
    Animated, AudioProps, Clip, ClipFields, ClipSource, FLICKS_PER_SECOND, FrameRate, MediaAsset,
    MediaId, Project, Rgba8, Time,
};
use engine::export::audio::{AudioEncoder, AudioFeed};
use engine::export::mux::{MuxOptions, Muxer, StreamError, apply_color_tags, tag_frame};
use engine::export::nv12::{Nv12Frame, Nv12Pass, YuvLayout, alloc_video_frame};
use engine::export::plan::StillFormat;
use engine::export::still::encode_still;
use engine::media::{fingerprint, probe};
use engine::render::{GpuContext, OfflineOptions, OfflineRenderer, OutputFormat, RenderedFrame};
use rsmpeg::UnsafeDerefMut;
use rsmpeg::avcodec::{AVCodec, AVCodecContext, AVPacket};
use rsmpeg::avformat::AVFormatContextInput;
use rsmpeg::avutil::{AVDictionary, AVFrame};
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

fn warp() -> Arc<GpuContext> {
    Arc::new(GpuContext::for_tests().expect("the test GPU (WARP on Windows, Metal on macOS)"))
}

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

/// A file in the temp directory, deleted on drop.
struct TempFile(PathBuf);

impl TempFile {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "cutframe-export-test-{}-{name}.cutframe-partial.mp4",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        Self(path)
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let (Some(dir), Some(name)) = (
            std::env::var_os("CUTFRAME_EXPORT_TEST_KEEP"),
            self.0.file_name(),
        ) {
            let _ = std::fs::copy(&self.0, Path::new(&dir).join(name));
        }
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The plan's counts (export.md §4.1): `frames = ceil(D / F)`, `samples = floor(frames x F x
/// rate / FLICKS_PER_SECOND)`.
fn counts(project: &Project) -> (u32, u64) {
    let duration = project
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter())
        .map(Clip::end)
        .max()
        .unwrap_or(Time::ZERO);
    let frame = project.settings.frame_rate.frame_duration().flicks();
    let frames = duration.flicks().div_euclid(frame) + i64::from(duration.flicks() % frame != 0);
    let samples = i128::from(frames) * i128::from(frame) * i128::from(project.settings.sample_rate)
        / i128::from(FLICKS_PER_SECOND);
    (frames as u32, samples as u64)
}

/// `libopenh264` as the export opens it (export.md §4.4 `Full` option set, colour tags).
fn openh264(size: (u32, u32), rate: FrameRate) -> AVCodecContext {
    let codec = AVCodec::find_encoder_by_name(c"libopenh264").expect("libopenh264 in the build");
    let mut context = AVCodecContext::new(&codec);
    context.set_width(size.0 as i32);
    context.set_height(size.1 as i32);
    context.set_pix_fmt(ffi::AV_PIX_FMT_YUV420P);
    let (num, den) = (rate.num() as i32, rate.den() as i32);
    context.set_time_base(ffi::AVRational { num: den, den: num });
    context.set_framerate(ffi::AVRational { num, den });
    context.set_bit_rate(2_000_000);
    context.set_gop_size(((num + den / 2) / den / 2).max(1));
    context.set_max_b_frames(0);
    context.set_flags(context.flags | ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32);
    apply_color_tags(&mut context);
    let options = AVDictionary::new(c"rc_mode", c"bitrate", 0)
        .set(c"profile", c"high", 0)
        .set(c"coder", c"cabac", 0)
        .set(c"allow_skip_frames", c"0", 0);
    context.open(Some(options)).expect("open libopenh264");
    context
}

fn drain_video(context: &mut AVCodecContext, muxer: &mut Muxer) {
    loop {
        match context.receive_packet() {
            Ok(packet) => muxer.write_video(packet).expect("write video"),
            Err(RsmpegError::EncoderDrainError | RsmpegError::EncoderFlushedError) => return,
            Err(err) => panic!("receive_packet: {err}"),
        }
    }
}

/// Exports `project` to `path` the way the export loop does (export.md §4.2): render frame `n`,
/// NV12 pass into the ring, copy every ready slot into the encoder frame (`pts = k`), send,
/// mux, then audio up to `(k + 1) x F`; finally drain, flush both encoders and write the trailer.
fn export(
    gpu: &Arc<GpuContext>,
    project: &Arc<Project>,
    mut video: AVCodecContext,
    layout: YuvLayout,
    path: &Path,
    cover: Option<&[u8]>,
) {
    let size = (project.settings.width, project.settings.height);
    let rate = project.settings.frame_rate;
    let (frames, samples) = counts(project);
    let mut renderer = OfflineRenderer::new(Arc::clone(gpu), OfflineOptions::default());
    let mut pass = Nv12Pass::new(Arc::clone(gpu), size);
    let mut audio = AudioEncoder::new(
        Arc::clone(project),
        project.settings.sample_rate,
        Time::ZERO,
        samples,
    )
    .unwrap();
    let mut muxer = Muxer::create_with(path, &video, audio.context(), MuxOptions::default(), cover)
        .expect("create the muxer");
    let mut picture = alloc_video_frame(size, layout).unwrap();
    tag_frame(&mut picture);

    let mut hand_over = |frame: Nv12Frame<'_>,
                         video: &mut AVCodecContext,
                         audio: &mut AudioEncoder,
                         muxer: &mut Muxer| {
        let k = frame.index();
        frame.copy_to_avframe(&mut picture).unwrap();
        drop(frame);
        picture.set_pts(k as i64);
        video.send_frame(Some(&picture)).expect("send_frame");
        drain_video(video, muxer);
        audio
            .encode_until(Time::from_frames(k as i64 + 1, rate), &mut |packet| {
                muxer.write_audio(packet)
            })
            .unwrap();
    };
    for n in 0..frames {
        let canvas =
            match renderer.render_frame(project, i64::from(n), size, OutputFormat::GpuCanvas) {
                Ok(RenderedFrame::Gpu(view)) => view,
                other => panic!("frame {n}: {other:?}"),
            };
        if pass.is_full() {
            let frame = pass.next_ready(true).unwrap().unwrap();
            hand_over(frame, &mut video, &mut audio, &mut muxer);
        }
        pass.submit(canvas, u64::from(n)).unwrap();
        while let Some(frame) = pass.next_ready(false).unwrap() {
            hand_over(frame, &mut video, &mut audio, &mut muxer);
        }
    }
    while let Some(frame) = pass.next_ready(true).unwrap() {
        hand_over(frame, &mut video, &mut audio, &mut muxer);
    }
    video.send_frame(None).expect("flush video");
    drain_video(&mut video, &mut muxer);
    audio
        .finish(&mut |packet| muxer.write_audio(packet))
        .unwrap();
    assert_eq!(audio.encoded_samples(), samples);
    assert_eq!(muxer.video_packets(), u64::from(frames));
    assert_eq!(muxer.finish().unwrap(), path);
}

/// Top-level MP4 box types in file order.
fn top_level_boxes(path: &Path) -> Vec<String> {
    let bytes = std::fs::read(path).unwrap();
    let mut boxes = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= bytes.len() {
        let size = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as u64;
        let kind = String::from_utf8_lossy(&bytes[pos + 4..pos + 8]).into_owned();
        let size = match size {
            0 => (bytes.len() - pos) as u64,
            1 => u64::from_be_bytes(bytes[pos + 8..pos + 16].try_into().unwrap()),
            size => size,
        };
        boxes.push(kind);
        pos += size as usize;
    }
    boxes
}

#[derive(Debug)]
struct StreamFacts {
    codec_id: ffi::AVCodecID,
    codec_tag: u32,
    profile: i32,
    colour: [u32; 5],
    sample_rate: i32,
    channels: i32,
    time_base: ffi::AVRational,
    disposition: i32,
    width: i32,
    height: i32,
    start: f64,
    duration: f64,
    pts: Vec<i64>,
}

fn seconds(ticks: i64, tb: ffi::AVRational) -> f64 {
    ticks as f64 * f64::from(tb.num) / f64::from(tb.den)
}

/// The facts of every stream of `path`, plus the packets read for each.
fn demux(path: &Path) -> Vec<StreamFacts> {
    let name = CString::new(path.to_str().unwrap()).unwrap();
    let mut input = AVFormatContextInput::open(&name).expect("open the export");
    let mut facts: Vec<StreamFacts> = input
        .streams()
        .iter()
        .map(|stream| {
            let par = stream.codecpar();
            StreamFacts {
                codec_id: par.codec_id,
                codec_tag: par.codec_tag,
                profile: par.profile,
                colour: [
                    par.color_primaries as u32,
                    par.color_trc as u32,
                    par.color_space as u32,
                    par.color_range as u32,
                    par.chroma_location as u32,
                ],
                sample_rate: par.sample_rate,
                channels: par.ch_layout.nb_channels,
                time_base: stream.time_base,
                disposition: stream.disposition,
                width: par.width,
                height: par.height,
                start: seconds(stream.start_time, stream.time_base),
                duration: seconds(stream.duration, stream.time_base),
                pts: Vec::new(),
            }
        })
        .collect();
    while let Some(packet) = input.read_packet().unwrap() {
        facts[packet.stream_index as usize].pts.push(packet.pts);
    }
    facts
}

/// Decodes stream `index` of `path` with the colour fields of the container cleared, so the
/// decoder's frames carry what the bitstream says. Returns the decoded frames.
fn decode(path: &Path, index: usize) -> Vec<AVFrame> {
    let name = CString::new(path.to_str().unwrap()).unwrap();
    let mut input = AVFormatContextInput::open(&name).unwrap();
    let mut decoder = {
        let stream = &input.streams()[index];
        let par = stream.codecpar();
        let codec = AVCodec::find_decoder(par.codec_id).expect("a decoder");
        let mut decoder = AVCodecContext::new(&codec);
        decoder.apply_codecpar(&par).unwrap();
        decoder.set_pkt_timebase(stream.time_base);
        decoder
    };
    {
        // SAFETY: plain field writes on a valid, unopened codec context.
        let raw = unsafe { decoder.deref_mut() };
        raw.color_primaries = ffi::AVCOL_PRI_UNSPECIFIED;
        raw.color_trc = ffi::AVCOL_TRC_UNSPECIFIED;
        raw.colorspace = ffi::AVCOL_SPC_UNSPECIFIED;
        raw.color_range = ffi::AVCOL_RANGE_UNSPECIFIED;
    }
    decoder.open(None).unwrap();
    let mut frames = Vec::new();
    let mut receive = |decoder: &mut AVCodecContext| loop {
        match decoder.receive_frame() {
            Ok(frame) => frames.push(frame),
            Err(RsmpegError::DecoderDrainError | RsmpegError::DecoderFlushedError) => break,
            Err(err) => panic!("decode: {err}"),
        }
    };
    while let Some(packet) = input.read_packet().unwrap() {
        if packet.stream_index as usize == index {
            decoder.send_packet(Some(&packet)).unwrap();
            receive(&mut decoder);
        }
    }
    decoder.send_packet(None).unwrap();
    receive(&mut decoder);
    frames
}

/// Left-channel samples of decoded `fltp` audio frames.
fn left_samples(frames: &[AVFrame]) -> Vec<f32> {
    let mut out = Vec::new();
    for frame in frames {
        assert_eq!(frame.format, ffi::AV_SAMPLE_FMT_FLTP);
        // SAFETY: a decoded `fltp` frame holds `nb_samples` `f32`s in `data[0]`.
        let plane = unsafe {
            std::slice::from_raw_parts(frame.data[0].cast::<f32>(), frame.nb_samples as usize)
        };
        out.extend_from_slice(plane);
    }
    out
}

const BT709_LIMITED_LEFT: [u32; 5] = [
    ffi::AVCOL_PRI_BT709 as u32,
    ffi::AVCOL_TRC_BT709 as u32,
    ffi::AVCOL_SPC_BT709 as u32,
    ffi::AVCOL_RANGE_MPEG as u32,
    ffi::AVCHROMA_LOC_LEFT as u32,
];

/// A 160 x 90, 30 fps project of 1 s: two colour clips, and the 1 kHz sine at volume 0.5 for
/// the whole second.
fn sine_project() -> Project {
    let sine = asset_at(&fixture("sine-1k-48k.flac"));
    let mut project = Project::new("export");
    project.settings.width = 160;
    project.settings.height = 90;
    project.settings.frame_rate = FrameRate::FPS_30;
    let half = Time(FLICKS_PER_SECOND / 2);
    project.tracks[0].clips = vec![
        Clip::color("Red", Time::ZERO, half, Rgba8::rgb(0xc0, 0x20, 0x20)),
        Clip::color("Blue", half, half, Rgba8::rgb(0x20, 0x40, 0xc0)),
    ];
    project.tracks[1].clips = vec![Clip::from(ClipFields {
        color: None,
        markers: Vec::new(),
        id: ClipId::new(),
        name: "Sine".into(),
        start: Time::ZERO,
        duration: Time(FLICKS_PER_SECOND),
        source: ClipSource::media_at(sine.id, Time::ZERO),
        link: None,
        group: None,
        visual: None,
        audio: Some(AudioProps {
            volume: Animated::constant(0.5),
            ..AudioProps::default()
        }),
        animations: app_core::effects::ClipAnimations::default(),
        effects: Vec::new(),
        transition: None,
    })];
    project.media.push(sine);
    project.validate().expect("a valid project");
    project
}

#[test]
fn an_openh264_export_is_a_faststart_cfr_mp4_with_tagged_colour_and_aac_audio() {
    let gpu = warp();
    let project = Arc::new(sine_project());
    let (frames, samples) = counts(&project);
    assert_eq!((frames, samples), (30, 48_000));
    let file = TempFile::new("openh264");
    let size = (project.settings.width, project.settings.height);
    export(
        &gpu,
        &project,
        openh264(size, project.settings.frame_rate),
        YuvLayout::Yuv420p,
        &file.0,
        None,
    );

    let boxes = top_level_boxes(&file.0);
    println!("boxes: {boxes:?}");
    let moov = boxes.iter().position(|b| b == "moov").expect("moov");
    let mdat = boxes.iter().position(|b| b == "mdat").expect("mdat");
    assert!(moov < mdat, "faststart: moov before mdat, got {boxes:?}");

    let streams = demux(&file.0);
    assert_eq!(streams.len(), 2, "{streams:?}");
    let (video, audio) = (&streams[0], &streams[1]);
    println!("video: {video:?}");
    println!(
        "audio: codec {} profile {} {} Hz {} ch, start {:.6} s, duration {:.6} s, {} packets",
        audio.codec_id,
        audio.profile,
        audio.sample_rate,
        audio.channels,
        audio.start,
        audio.duration,
        audio.pts.len()
    );

    // Video: H.264 High, colr nclx BT.709 limited, CFR, `frames` frames.
    assert_eq!(video.codec_id, ffi::AV_CODEC_ID_H264);
    assert_eq!(
        video.profile,
        ffi::AV_PROFILE_H264_HIGH as i32,
        "H.264 High"
    );
    assert_eq!(
        video.colour[..4],
        BT709_LIMITED_LEFT[..4],
        "container colour tags"
    );
    assert_eq!(video.pts.len(), frames as usize, "one packet per frame");
    let mut pts = video.pts.clone();
    pts.sort_unstable();
    let step = pts[1] - pts[0];
    assert!(
        step > 0 && pts.windows(2).all(|w| w[1] - w[0] == step),
        "CFR: {pts:?}"
    );
    let frame_s = 1.0 / 30.0;
    assert!((seconds(step, video.time_base) - frame_s).abs() < 1e-6);
    assert!(
        (video.duration - 1.0).abs() < 1e-6,
        "video lasts {} s",
        video.duration
    );

    // The bitstream VUI says the same as the container.
    let decoded = decode(&file.0, 0);
    assert_eq!(decoded.len(), frames as usize);
    let first = &decoded[0];
    assert_eq!(
        [
            first.color_primaries as u32,
            first.color_trc as u32,
            first.colorspace as u32,
            first.color_range as u32,
        ],
        BT709_LIMITED_LEFT[..4],
        "VUI colour"
    );

    // Audio: AAC-LC stereo at the project rate, as long as the video within one AAC frame,
    // starting with it.
    assert_eq!(audio.codec_id, ffi::AV_CODEC_ID_AAC);
    assert_eq!(audio.profile, ffi::AV_PROFILE_AAC_LOW as i32);
    assert_eq!((audio.sample_rate, audio.channels), (48_000, 2));
    let aac_frame_s = 1024.0 / 48_000.0;
    assert!(
        (audio.duration - video.duration).abs() <= aac_frame_s,
        "audio {} s, video {} s",
        audio.duration,
        video.duration
    );
    assert!(
        (audio.start - video.start).abs() < frame_s,
        "A/V start {} vs {}",
        audio.start,
        video.start
    );
    let pcm = left_samples(&decode(&file.0, 1));
    println!("decoded audio: {} samples (plan {samples})", pcm.len());
    assert!(
        pcm.len() as u64 >= samples && pcm.len() as u64 <= samples + 1024,
        "{} decoded samples",
        pcm.len()
    );
    let peak = pcm[2_000..46_000]
        .iter()
        .fold(0.0f32, |m, s| m.max(s.abs()));
    println!("sine peak {peak}");
    assert!((peak - 0.5).abs() <= 0.02, "peak {peak}");
}

#[test]
fn a_silent_timeline_at_44_1_khz_still_gets_an_aac_track_of_exact_length() {
    let gpu = warp();
    let mut project = Project::new("silent");
    project.settings.width = 64;
    project.settings.height = 36;
    project.settings.frame_rate = FrameRate::FPS_25;
    project.settings.sample_rate = 44_100;
    // 1.01 s: 26 frames at 25 fps, so the audio ends with the last frame at 1.04 s.
    project.tracks[0].clips = vec![Clip::color(
        "Grey",
        Time::ZERO,
        Time(FLICKS_PER_SECOND * 101 / 100),
        Rgba8::rgb(0x80, 0x80, 0x80),
    )];
    project.validate().expect("a valid project");
    let project = Arc::new(project);
    let (frames, samples) = counts(&project);
    assert_eq!((frames, samples), (26, 45_864));
    let file = TempFile::new("silent");
    export(
        &gpu,
        &project,
        openh264((64, 36), FrameRate::FPS_25),
        YuvLayout::Yuv420p,
        &file.0,
        None,
    );
    let streams = demux(&file.0);
    assert_eq!(streams.len(), 2);
    let (video, audio) = (&streams[0], &streams[1]);
    assert_eq!(video.pts.len(), 26);
    assert_eq!(
        (audio.codec_id, audio.sample_rate),
        (ffi::AV_CODEC_ID_AAC, 44_100)
    );
    assert!((audio.duration - video.duration).abs() <= 1024.0 / 44_100.0);
    let pcm = left_samples(&decode(&file.0, 1));
    println!(
        "silent: {} decoded samples (plan {samples}), video {} s, audio {} s",
        pcm.len(),
        video.duration,
        audio.duration
    );
    assert!(pcm.len() as u64 >= samples && pcm.len() as u64 <= samples + 1024);
    assert!(pcm.iter().all(|s| s.abs() < 1e-4), "silence");
}

/// Whether `needle` occurs in `haystack`.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn a_cover_is_an_attached_picture_and_the_covr_atom_and_leaves_a_v_unchanged() {
    let gpu = warp();
    let project = Arc::new(sine_project());
    let (frames, samples) = counts(&project);
    let size = (project.settings.width, project.settings.height);
    // A 96 x 54 green cover, encoded like a JPEG still.
    let rgba = [0x20u8, 0xa0, 0x40, 0xff].repeat(96 * 54);
    let jpeg = encode_still(&rgba, (96, 54), StillFormat::Jpeg).expect("a JPEG");
    let file = TempFile::new("cover");
    export(
        &gpu,
        &project,
        openh264(size, project.settings.frame_rate),
        YuvLayout::Yuv420p,
        &file.0,
        Some(&jpeg),
    );

    let boxes = top_level_boxes(&file.0);
    println!("boxes: {boxes:?}");
    assert!(
        boxes.iter().position(|b| b == "moov") < boxes.iter().position(|b| b == "mdat"),
        "faststart keeps moov first: {boxes:?}"
    );
    let bytes = std::fs::read(&file.0).unwrap();
    assert!(contains(&bytes, b"covr"), "the iTunes covr atom");
    assert!(contains(&bytes, &jpeg), "the JPEG bytes are in the file");

    let streams = demux(&file.0);
    assert_eq!(streams.len(), 3, "{streams:?}");
    let (video, audio, cover) = (&streams[0], &streams[1], &streams[2]);
    println!("cover stream: {cover:?}");
    assert_eq!(video.codec_id, ffi::AV_CODEC_ID_H264);
    assert_eq!(video.pts.len(), frames as usize, "one packet per frame");
    assert!(
        (video.duration - 1.0).abs() < 1e-6,
        "video {} s",
        video.duration
    );
    assert_eq!(audio.codec_id, ffi::AV_CODEC_ID_AAC);
    assert!((audio.duration - video.duration).abs() <= 1024.0 / 48_000.0);
    assert_eq!(cover.codec_id, ffi::AV_CODEC_ID_MJPEG);
    assert_ne!(
        cover.disposition & ffi::AV_DISPOSITION_ATTACHED_PIC as i32,
        0,
        "attached picture"
    );
    assert_eq!((cover.width, cover.height), (96, 54));
    assert_eq!(cover.pts.len(), 1, "one cover packet");

    // Both A/V streams still decode in full.
    assert_eq!(decode(&file.0, 0).len(), frames as usize);
    let pcm = left_samples(&decode(&file.0, 1));
    assert!(pcm.len() as u64 >= samples && pcm.len() as u64 <= samples + 1024);
    // The cover decodes to its picture.
    let pictures = decode(&file.0, 2);
    assert_eq!(pictures.len(), 1);
    assert_eq!((pictures[0].width, pictures[0].height), (96, 54));

    // Import of the exported file picks the H.264 stream, not the cover.
    let probed = probe(&file.0).expect("probe the export");
    let picked = probed.info.video.expect("a video stream");
    assert_eq!(picked.stream_index, 0);
    assert_eq!((picked.width, picked.height), size);
}

#[test]
fn a_missing_folder_is_a_write_error() {
    let project = Arc::new(sine_project());
    let video = openh264((160, 90), FrameRate::FPS_30);
    let audio = AudioEncoder::new(Arc::clone(&project), 48_000, Time::ZERO, 48_000).unwrap();
    let path = std::env::temp_dir()
        .join("cutframe-export-test-no-such-folder")
        .join("out.mp4");
    match Muxer::create(&path, &video, audio.context()) {
        Err(StreamError::WriteFailed(detail)) => println!("{detail}"),
        other => panic!("{other:?}"),
    }
}

/// A hardware HEVC encoder that opens at `size` with NV12 input, if the machine has one.
fn hardware_hevc(size: (u32, u32)) -> Option<(&'static str, AVCodecContext)> {
    for name in [c"hevc_nvenc", c"hevc_qsv", c"hevc_amf", c"hevc_mf"] {
        let Some(codec) = AVCodec::find_encoder_by_name(name) else {
            continue;
        };
        let mut context = AVCodecContext::new(&codec);
        context.set_width(size.0 as i32);
        context.set_height(size.1 as i32);
        context.set_pix_fmt(ffi::AV_PIX_FMT_NV12);
        context.set_time_base(ffi::AVRational { num: 1, den: 30 });
        context.set_framerate(ffi::AVRational { num: 30, den: 1 });
        context.set_bit_rate(4_000_000);
        context.set_gop_size(15);
        context.set_max_b_frames(0);
        context.set_flags(context.flags | ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32);
        apply_color_tags(&mut context);
        let options = (name == c"hevc_mf").then(|| AVDictionary::new(c"hw_encoding", c"1", 0));
        match context.open(options) {
            Ok(_) => return Some((name.to_str().unwrap(), context)),
            Err(err) => println!("{name:?} does not open: {err}"),
        }
    }
    None
}

#[test]
#[ignore = "needs a hardware HEVC encoder (NVENC, Quick Sync, AMF or a Media Foundation MFT)"]
fn a_hardware_hevc_export_is_tagged_hvc1() {
    let gpu = warp();
    let mut project = sine_project();
    project.settings.width = 640;
    project.settings.height = 360;
    let project = Arc::new(project);
    let Some((name, video)) = hardware_hevc((640, 360)) else {
        println!("no hardware HEVC encoder on this machine");
        return;
    };
    println!("HEVC encoder: {name}");
    let file = TempFile::new("hevc");
    export(&gpu, &project, video, YuvLayout::Nv12, &file.0, None);
    let streams = demux(&file.0);
    let video = &streams[0];
    assert_eq!(video.codec_id, ffi::AV_CODEC_ID_HEVC);
    assert_eq!(
        video.codec_tag,
        u32::from_le_bytes(*b"hvc1"),
        "hvc1, not hev1"
    );
    assert_eq!(video.colour[..4], BT709_LIMITED_LEFT[..4]);
    let boxes = top_level_boxes(&file.0);
    assert!(
        boxes.iter().position(|b| b == "moov") < boxes.iter().position(|b| b == "mdat"),
        "{boxes:?}"
    );
}

/// The platform's own encoder chain (`ProbeReport` with the app's filter, export.md §4.4), as the
/// export picks it: on macOS VideoToolbox, on the media engine or (H.264, where a CI VM has none)
/// Apple's software encoder. H.264 must work on every Mac; HEVC needs the media engine and is
/// skipped with a logged reason without it. Both files must be valid MP4s with BT.709 colour
/// tags, one packet per frame and, for HEVC, the `hvc1` tag QuickTime and Photos need.
#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "macOS chain (VideoToolbox); on Windows it would probe this PC's GPU encoders"
)]
fn the_platform_encoder_chain_exports_playable_mp4s() {
    use engine::export::encoders::{EncoderFilter, EncoderSettings, ProbeReport, open_encoder};
    use engine::export::plan::VideoCodec;

    let gpu = warp();
    let mut project = sine_project();
    project.settings.width = 640;
    project.settings.height = 360;
    let project = Arc::new(project);
    let (frames, _) = counts(&project);
    let report = ProbeReport::run(&EncoderFilter::app_default());
    for (codec, codec_id) in [
        (VideoCodec::H264, ffi::AV_CODEC_ID_H264),
        (VideoCodec::Hevc, ffi::AV_CODEC_ID_HEVC),
    ] {
        let Some(candidate) = report.candidates(codec, None).first().copied() else {
            let reasons: Vec<_> = report.entries.iter().filter(|e| e.codec == codec).collect();
            assert!(
                codec == VideoCodec::Hevc || !cfg!(target_os = "macos"),
                "no {codec:?} encoder on this Mac: {reasons:?}"
            );
            println!("skipped {codec:?}: no encoder on this machine: {reasons:?}");
            continue;
        };
        println!("{codec:?}: {:?}", candidate.kind);
        let settings = EncoderSettings {
            width: 640,
            height: 360,
            frame_rate: project.settings.frame_rate,
            video_kbps: 2_000,
            gop: 15,
            ..EncoderSettings::PROBE
        };
        let encoder = open_encoder(candidate, &settings)
            .unwrap_or_else(|err| panic!("{:?} at 640 x 360: {err}", candidate.kind));
        let layout = YuvLayout::from_pixel_format(encoder.pixel_format).expect("NV12 or I420");
        let file = TempFile::new(&format!("platform-{codec:?}"));
        export(&gpu, &project, encoder.context, layout, &file.0, None);
        let streams = demux(&file.0);
        let video = &streams[0];
        assert_eq!(video.codec_id, codec_id);
        if codec == VideoCodec::Hevc {
            assert_eq!(
                video.codec_tag,
                u32::from_le_bytes(*b"hvc1"),
                "hvc1, not hev1"
            );
        }
        assert_eq!(video.colour[..4], BT709_LIMITED_LEFT[..4]);
        assert_eq!(video.pts.len(), frames as usize, "one packet per frame");
        assert_eq!(
            decode(&file.0, 0).len(),
            frames as usize,
            "every frame decodes"
        );
        let boxes = top_level_boxes(&file.0);
        assert!(
            boxes.iter().position(|b| b == "moov") < boxes.iter().position(|b| b == "mdat"),
            "{boxes:?}"
        );
    }
}

/// One packet as the muxer would get it: the video frame after which it came (`u32::MAX` for
/// the finish), `pts`, `dts`, duration and bytes.
type Written = (u32, i64, i64, i64, Vec<u8>);

fn record(after: u32, log: &mut Vec<Written>) -> impl FnMut(AVPacket) -> Result<(), StreamError> {
    move |packet| {
        // SAFETY: a packet the encoder returned holds `size` bytes at `data`.
        let bytes = unsafe { std::slice::from_raw_parts(packet.data, packet.size as usize) };
        log.push((
            after,
            packet.pts,
            packet.dts,
            packet.duration,
            bytes.to_vec(),
        ));
        Ok(())
    }
}

/// The export's audio thread (`AudioEncoder::run_ahead` read through an `AudioFeed`, export.md
/// §4.2) hands the muxer exactly the packets, in the same order and after the same video frames,
/// as encoding on the muxer's thread with `encode_until` and `finish`; and a feed dropped
/// halfway (cancel) stops the audio thread.
#[test]
fn the_audio_thread_hands_the_muxer_the_same_packets_as_encoding_in_line() {
    let project = Arc::new(sine_project());
    let rate = project.settings.frame_rate;
    let sample_rate = project.settings.sample_rate;
    let (frames, samples) = counts(&project);
    let open =
        || AudioEncoder::new(Arc::clone(&project), sample_rate, Time::ZERO, samples).unwrap();

    let mut inline = Vec::new();
    let mut audio = open();
    for k in 0..frames {
        let until = Time::from_frames(i64::from(k) + 1, rate);
        audio
            .encode_until(until, &mut record(k, &mut inline))
            .unwrap();
    }
    audio.finish(&mut record(u32::MAX, &mut inline)).unwrap();

    let mut threaded = Vec::new();
    let (tx, rx) = crossbeam_channel::bounded(4);
    let audio = open();
    let worker = std::thread::spawn(move || audio.run_ahead(&tx));
    let mut feed = AudioFeed::new(rx, sample_rate, samples);
    for k in 0..frames {
        let until = Time::from_frames(i64::from(k) + 1, rate);
        feed.write_until(until, &mut record(k, &mut threaded))
            .unwrap();
    }
    feed.write_rest(&mut record(u32::MAX, &mut threaded))
        .unwrap();
    worker.join().expect("the audio thread");
    assert!(inline.len() > 40, "{} packets", inline.len());
    assert!(
        inline.iter().any(|p| p.0 == u32::MAX),
        "some packets come at the finish"
    );
    assert!(
        inline.iter().any(|p| p.0 < frames),
        "some packets come with frames"
    );
    assert!(inline == threaded, "the threaded feed differs");

    // Cancel: the feed goes away after a few frames; the audio thread ends.
    let (tx, rx) = crossbeam_channel::bounded(4);
    let audio = open();
    let worker = std::thread::spawn(move || audio.run_ahead(&tx));
    let mut feed = AudioFeed::new(rx, sample_rate, samples);
    feed.write_until(Time::from_frames(3, rate), &mut |_| Ok(()))
        .unwrap();
    drop(feed);
    worker
        .join()
        .expect("the audio thread stops when the feed is gone");
}
