//! VideoToolbox hardware video decode on macOS, step 1: copy-back (ADR-0010 decision 5,
//! render-graph.md §5.4, task 0450). All VideoToolbox and FFmpeg hwcontext interop of the engine
//! on macOS lives here.
//!
//! One hardware reader works like this:
//! 1. [`HwDevice::new`] creates one FFmpeg `AVHWDeviceContext` of type
//!    `AV_HWDEVICE_TYPE_VIDEOTOOLBOX` per reader pool, shared by its readers (VideoToolbox has no
//!    device handle to share with wgpu; the context only carries FFmpeg's state).
//! 2. [`open_hw_decoder`] opens a decoder for a stream with that device. Its `get_format` picks
//!    `AV_PIX_FMT_VIDEOTOOLBOX` when the stream is 4:2:0 at 8 or 10 bits; FFmpeg then creates the
//!    `VTDecompressionSession`. When VideoToolbox cannot decode the stream (no decoder for the
//!    codec or profile, H.264 without a hardware decoder, a session error) the format is dropped
//!    and decoding fails or gives (damaged) software frames; the reader reopens the stream in
//!    software, like the D3D12VA path on Windows.
//! 3. On the decode thread, [`crate::media::decode::download_hw_frame`] copies each
//!    `CVPixelBuffer` to CPU memory (`NV12` or `P010`), which the existing CPU frame path reads
//!    natively (`media::frame`).
//!
//! Zero copy (`CVPixelBuffer` → `IOSurface` → `MTLTexture` → wgpu) is step 2 of task 0450, built
//! only if this path misses the playback budget on a real Mac.
//!
//! FFmpeg 7.1's VideoToolbox hwaccel asks for a hardware decoder for H.264 (and the older codecs)
//! but allows Apple's software decoder for HEVC (`EnableHardwareAcceleratedVideoDecoder`). On a
//! Mac without a hardware decoder (a virtual machine) H.264 therefore falls back to our software
//! decode, while HEVC may still decode through VideoToolbox.

use std::ffi::CStr;
use std::ptr::{self, NonNull};

use rsmpeg::avcodec::{AVCodec, AVCodecContext};
use rsmpeg::avutil::AVFrame;
use rsmpeg::ffi;

use super::error::{MediaError, MediaErrorKind};
use super::input::{error_string, map_error};
use super::probe::{codec_name, par};

/// Decoded frames a reader queues ahead (render-graph.md §6), as on Windows.
pub(crate) const READER_QUEUE_DEPTH: usize = 6;

/// Pictures narrower or lower than this are never opened in hardware: the same rule as D3D12VA
/// (`media::d3d12::MIN_HW_EXTENT`). Small pictures decode in software in no time, and the
/// committed test fixtures (64 x 64) keep exercising the software path on every platform.
pub(crate) const MIN_HW_EXTENT: i32 = 256;

/// Why hardware decode is not available.
#[derive(Debug, thiserror::Error)]
pub(crate) enum HwError {
    #[error("{0} failed: {1}")]
    Ffmpeg(&'static str, String),
}

// ---- Device ---------------------------------------------------------------------------------

/// An FFmpeg VideoToolbox device context, shared by the readers of one pool.
pub(crate) struct HwDevice {
    /// One reference to the `AVHWDeviceContext`; decoders take their own.
    device_ref: NonNull<ffi::AVBufferRef>,
}

// SAFETY: the context is reference counted with atomic counts and holds no state of its own
// (`AVVTDeviceContext` is empty); every decoder creates its own `VTDecompressionSession`.
unsafe impl Send for HwDevice {}
// SAFETY: as above; `&HwDevice` only hands out new references (`av_buffer_ref`).
unsafe impl Sync for HwDevice {}

impl std::fmt::Debug for HwDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HwDevice").finish_non_exhaustive()
    }
}

impl HwDevice {
    /// Creates the VideoToolbox device context. It only fails when FFmpeg was built without
    /// VideoToolbox; whether a stream decodes is decided per decoder.
    pub(crate) fn new() -> Result<Self, HwError> {
        let mut device_ref: *mut ffi::AVBufferRef = ptr::null_mut();
        // SAFETY: a valid out pointer; no device name, options or flags.
        let ret = unsafe {
            ffi::av_hwdevice_ctx_create(
                &mut device_ref,
                ffi::AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
                ptr::null(),
                ptr::null_mut(),
                0,
            )
        };
        if ret < 0 {
            return Err(HwError::Ffmpeg("av_hwdevice_ctx_create", error_string(ret)));
        }
        let device_ref = NonNull::new(device_ref)
            .ok_or_else(|| HwError::Ffmpeg("av_hwdevice_ctx_create", "no device context".into()))?;
        tracing::info!(
            decoders = ?hardware_decoders(),
            "VideoToolbox decode ready (frames are copied back to the CPU)"
        );
        Ok(Self { device_ref })
    }

    fn as_ptr(&self) -> *mut ffi::AVBufferRef {
        self.device_ref.as_ptr()
    }
}

impl Drop for HwDevice {
    fn drop(&mut self) {
        let mut raw = self.device_ref.as_ptr();
        // SAFETY: releases the one reference this value owns.
        unsafe { ffi::av_buffer_unref(&mut raw) };
    }
}

// ---- Decoder --------------------------------------------------------------------------------

/// Whether `codec` can decode into VideoToolbox frames on a device context.
fn has_videotoolbox_config(codec: *const ffi::AVCodec) -> bool {
    (0..)
        .map_while(|index| {
            // SAFETY: `codec` is a registered codec; NULL ends the list.
            let config = unsafe { ffi::avcodec_get_hw_config(codec, index) };
            // SAFETY: a non-NULL entry is a static description.
            (!config.is_null()).then(|| unsafe { &*config })
        })
        .any(|config| {
            // `From` on both sides: bindgen types the flag `u32` here and `i32` on Windows.
            config.pix_fmt == ffi::AV_PIX_FMT_VIDEOTOOLBOX
                && i64::from(config.methods)
                    & i64::from(ffi::AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX)
                    != 0
        })
}

/// The first registered decoder for `id` that supports VideoToolbox. `AVCodec::find_decoder` may
/// return a library decoder without hwaccels, so all are scanned.
fn videotoolbox_decoder(id: ffi::AVCodecID) -> Option<rsmpeg::avcodec::AVCodecRef<'static>> {
    let mut state = ptr::null_mut();
    loop {
        // SAFETY: iterates the static codec list with its opaque state.
        let codec = unsafe { ffi::av_codec_iterate(&mut state) };
        if codec.is_null() {
            return None;
        }
        // SAFETY: a static codec description.
        let (codec_id, name) = unsafe { ((*codec).id, (*codec).name) };
        // SAFETY: as above.
        if codec_id != id || unsafe { ffi::av_codec_is_decoder(codec) } == 0 {
            continue;
        }
        if has_videotoolbox_config(codec) {
            // SAFETY: a codec name is a static NUL-terminated string.
            return AVCodec::find_decoder_by_name(unsafe { CStr::from_ptr(name) });
        }
    }
}

/// Whether frames of software format `format` come back from VideoToolbox as `NV12` or `P010`:
/// 4:2:0 YUV at 8 to 10 bits without alpha. `AV_PIX_FMT_NONE` (not known yet) passes; the
/// decoder's `get_format` checks again. 4:2:2, 4:4:4, 12-bit and alpha streams decode in
/// software (the same profiles D3D12VA leaves to software).
fn copy_back_format(format: ffi::AVPixelFormat) -> bool {
    if format == ffi::AV_PIX_FMT_NONE {
        return true;
    }
    // SAFETY: returns NULL or a static descriptor.
    let Some(desc) = (unsafe { ffi::av_pix_fmt_desc_get(format).as_ref() }) else {
        return false;
    };
    let excluded = u64::from(
        ffi::AV_PIX_FMT_FLAG_ALPHA
            | ffi::AV_PIX_FMT_FLAG_RGB
            | ffi::AV_PIX_FMT_FLAG_PAL
            | ffi::AV_PIX_FMT_FLAG_HWACCEL,
    );
    desc.flags & excluded == 0
        && desc.nb_components == 3
        && desc.log2_chroma_w == 1
        && desc.log2_chroma_h == 1
        && desc.comp[0].depth <= 10
}

/// Opens a decoder for `stream` that decodes through VideoToolbox. Fails when no decoder for the
/// codec supports VideoToolbox, the picture is smaller than [`MIN_HW_EXTENT`] or its format
/// would not come back as `NV12`/`P010`; the reader then decodes in software. A stream that
/// VideoToolbox cannot decode (unsupported profile, no hardware decoder for H.264, a session
/// error) opens, but its first frame is an error or, with several slices per picture, a damaged
/// software frame (see [`get_format`]); on either the reader reopens it in software.
pub(crate) fn open_hw_decoder(
    stream: &ffi::AVStream,
    device: &HwDevice,
) -> Result<AVCodecContext, MediaError> {
    let id = par(stream).codec_id;
    let (width, height) = (par(stream).width, par(stream).height);
    if width < MIN_HW_EXTENT || height < MIN_HW_EXTENT {
        return Err(MediaError::new(
            MediaErrorKind::UnsupportedCodec,
            format!("{width}x{height} is below the hardware decode minimum"),
        ));
    }
    if super::probe::has_alpha_layer(stream) {
        return Err(MediaError::new(
            MediaErrorKind::UnsupportedCodec,
            "the hardware decoder would drop the alpha layer",
        ));
    }
    if !copy_back_format(par(stream).format) {
        return Err(MediaError::new(
            MediaErrorKind::UnsupportedCodec,
            format!(
                "pixel format {} is not decoded with VideoToolbox",
                par(stream).format
            ),
        ));
    }
    let codec = videotoolbox_decoder(id).ok_or_else(|| {
        MediaError::new(
            MediaErrorKind::UnsupportedCodec,
            format!("no VideoToolbox decoder for {}", codec_name(id)),
        )
    })?;
    let mut ctx = AVCodecContext::new(&codec);
    // SAFETY: `ctx` is a fresh decoder context and `codecpar` belongs to an opened stream.
    let ret = unsafe { ffi::avcodec_parameters_to_context(ctx.as_mut_ptr(), stream.codecpar) };
    if ret < 0 {
        return Err(map_error(ret, "decoder parameters"));
    }
    ctx.set_pkt_timebase(stream.time_base);
    // SAFETY: plain fields set before `avcodec_open2`; `hw_device_ctx` takes a reference of its
    // own, which the context releases when it is freed.
    unsafe {
        let raw = ctx.as_mut_ptr();
        (*raw).hw_device_ctx = ffi::av_buffer_ref(device.as_ptr());
        if (*raw).hw_device_ctx.is_null() {
            return Err(MediaError::new(MediaErrorKind::Damaged, "out of memory"));
        }
        (*raw).get_format = Some(get_format);
        // VideoToolbox does the work; frame threads would only add latency and buffers.
        (*raw).thread_count = 1;
    }
    ctx.open(None).map_err(|err| {
        MediaError::new(
            MediaErrorKind::UnsupportedCodec,
            format!(
                "cannot open the {} VideoToolbox decoder: {err}",
                codec_name(id)
            ),
        )
    })?;
    Ok(ctx)
}

/// FFmpeg's format negotiation: VideoToolbox frames when offered for a 4:2:0 8/10-bit stream,
/// else `AV_PIX_FMT_NONE`, so the reader reopens the stream with a proper (multi-threaded)
/// software decoder, as on Windows. FFmpeg calls this again without VideoToolbox in the list when
/// the hwaccel (the `VTDecompressionSession`) fails to initialise.
///
/// `AV_PIX_FMT_NONE` does not always fail the decode: in H.264 with several slices per picture it
/// loses only the first slice, and FFmpeg decodes the others in software and returns the damaged
/// frame without an error. The reader therefore treats any frame that is not [`is_hw_frame`] as a
/// hardware failure.
unsafe extern "C" fn get_format(
    ctx: *mut ffi::AVCodecContext,
    formats: *const ffi::AVPixelFormat,
) -> ffi::AVPixelFormat {
    // SAFETY: `ctx` is the decoder being negotiated.
    let sw_format = unsafe { (*ctx).sw_pix_fmt };
    for index in 0.. {
        // SAFETY: FFmpeg passes a list terminated by `AV_PIX_FMT_NONE`.
        let format = unsafe { *formats.add(index) };
        if format == ffi::AV_PIX_FMT_NONE {
            break;
        }
        if format == ffi::AV_PIX_FMT_VIDEOTOOLBOX {
            if copy_back_format(sw_format) {
                return format;
            }
            tracing::debug!(
                sw_format,
                "VideoToolbox frames would not be NV12/P010; the reader decodes in software"
            );
            return ffi::AV_PIX_FMT_NONE;
        }
    }
    tracing::debug!(
        "VideoToolbox not offered (or its session failed) for this stream; the reader decodes in software"
    );
    ffi::AV_PIX_FMT_NONE
}

/// Whether `decoder` (from [`open_hw_decoder`]) has negotiated VideoToolbox frames. `false`
/// after a decode error or a software frame means VideoToolbox cannot decode this stream.
pub(crate) fn hw_active(decoder: &AVCodecContext) -> bool {
    !decoder.hw_frames_ctx.is_null()
}

/// Whether `frame` is a VideoToolbox frame (a `CVPixelBuffer`).
pub(crate) fn is_hw_frame(frame: &AVFrame) -> bool {
    frame.format == ffi::AV_PIX_FMT_VIDEOTOOLBOX && !frame.data[3].is_null()
}

// ---- Capabilities (F0.13) -------------------------------------------------------------------

/// `CMVideoCodecType`, a four-character code.
type CmVideoCodecType = u32;

#[link(name = "VideoToolbox", kind = "framework")]
unsafe extern "C" {
    /// `VTIsHardwareDecodeSupported` (macOS 10.13+): whether the system has a hardware decoder
    /// for `codec_type`.
    fn VTIsHardwareDecodeSupported(codec_type: CmVideoCodecType) -> u8;
}

const fn four_cc(code: &[u8; 4]) -> CmVideoCodecType {
    u32::from_be_bytes(*code)
}

/// The FFmpeg hwaccel names (as in `h264_videotoolbox`) of the codecs this Mac decodes in
/// hardware and our FFmpeg can hand to VideoToolbox, for Preferences → Performance.
pub(crate) fn hardware_decoders() -> Vec<String> {
    [
        (ffi::AV_CODEC_ID_H264, four_cc(b"avc1"), "h264"),
        (ffi::AV_CODEC_ID_HEVC, four_cc(b"hvc1"), "hevc"),
        (ffi::AV_CODEC_ID_VP9, four_cc(b"vp09"), "vp9"),
    ]
    .into_iter()
    .filter(|&(id, code, _)| {
        // SAFETY: a plain query without preconditions.
        let hardware = unsafe { VTIsHardwareDecodeSupported(code) } != 0;
        hardware && videotoolbox_decoder(id).is_some()
    })
    .map(|(_, _, name)| format!("{name}_videotoolbox"))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_420_at_8_or_10_bits_is_copied_back() {
        for ok in [
            ffi::AV_PIX_FMT_NONE,
            ffi::AV_PIX_FMT_YUV420P,
            ffi::AV_PIX_FMT_YUVJ420P,
            ffi::AV_PIX_FMT_YUV420P10LE,
            ffi::AV_PIX_FMT_NV12,
            ffi::AV_PIX_FMT_P010LE,
        ] {
            assert!(copy_back_format(ok), "{ok}");
        }
        for software in [
            ffi::AV_PIX_FMT_YUV422P10LE,
            ffi::AV_PIX_FMT_YUV444P,
            ffi::AV_PIX_FMT_YUV420P12LE,
            ffi::AV_PIX_FMT_YUVA420P,
            ffi::AV_PIX_FMT_RGB24,
            ffi::AV_PIX_FMT_GRAY8,
            ffi::AV_PIX_FMT_VIDEOTOOLBOX,
        ] {
            assert!(!copy_back_format(software), "{software}");
        }
    }

    #[test]
    fn the_device_opens_and_small_streams_stay_in_software() {
        let device = HwDevice::new().expect("FFmpeg is built with VideoToolbox");
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/media/h264-aac.mp4");
        let input = crate::media::input::Input::open(&fixture, &cancel).expect("fixture");
        let stream = input
            .streams()
            .iter()
            .copied()
            .find(|s| par(s).codec_type == ffi::AVMEDIA_TYPE_VIDEO)
            .expect("a video stream");
        let err = open_hw_decoder(stream, &device)
            .err()
            .expect("64 x 64 is below the minimum");
        assert_eq!(err.kind, MediaErrorKind::UnsupportedCodec);
        eprintln!("hardware decoders: {:?}", hardware_decoders());
    }
}
