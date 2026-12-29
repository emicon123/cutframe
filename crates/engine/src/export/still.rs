//! Still-frame export (task 0400, export.md §12 "0400"): one project frame rendered by the
//! [`OfflineRenderer`] (exact source frames, `OutputFormat::Rgba8`, the canvas size, the same
//! pixels as the preview at full quality) and encoded with FFmpeg into a PNG or JPEG file.
//!
//! - **PNG:** FFmpeg's `png` encoder, RGB24 (the render is opaque), Paeth prediction. Lossless.
//! - **JPEG:** FFmpeg's `mjpeg` encoder, `yuvj444p` (no chroma subsampling), full-range BT.601
//!   Y'CbCr as JFIF expects, fixed quantiser scale [`JPEG_QSCALE`] = 1 (`qmin = qmax = 1`).
//!   FFmpeg's MJPEG tables are the MPEG-1 intra matrix x qscale / 8: at qscale 1 the steps are
//!   1-3 at low and about 10 at the highest frequencies, which matches libjpeg's quality 95
//!   (its Annex K tables x 0.1) within one step; qscale 2 would be about quality 90.
//! - **Files** (export.md §5.2): written to `<stem>.cutframe-partial.<ext>` and renamed over the
//!   target; the partial file is deleted on cancel and failure.
//! - **Stages:** `Preparing` (partial file, disk floor, renderer), `Encoding` (total 1: render
//!   and encode), `Finalizing` (write and rename).
//!
//! Threading: [`run_still_export`] runs on a job pool worker (a short job, not the dedicated
//! export thread) with its own renderer and readers on the shared device (ADR-0004 §6).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use app_core::Project;
use rsmpeg::UnsafeDerefMut;
use rsmpeg::avcodec::{AVCodec, AVCodecContext};
use rsmpeg::avutil::{AVDictionary, AVFrame};
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

use super::mux::StreamError;
use super::output::{free_space, partial_path};
use super::plan::{StillFormat, StillPlan};
use super::run::{
    DiskCheck, ExportError, ExportErrorKind, ExportFailure, ExportObserver, ExportStage,
    ExportSummary, finish_file, remove_partial, render_failure, stream_failure,
};
use crate::render::{GpuContext, OfflineOptions, OfflineRenderer, OutputFormat, RenderedFrame};

/// The fixed MJPEG quantiser scale of JPEG stills: about libjpeg quality 95 (module docs).
pub const JPEG_QSCALE: i32 = 1;

/// A still-frame export, everything decided before it starts.
#[derive(Debug, Clone)]
pub struct StillExportRequest {
    /// The snapshot taken at start.
    pub project: Arc<Project>,
    pub plan: StillPlan,
    /// The fonts titles are drawn with: the preview's library, so the still matches it.
    pub fonts: crate::text::FontLibraryHandle,
    /// The effect packages clip animations resolve against.
    pub catalog: Arc<app_core::effects::EffectCatalog>,
    /// The project's parsed LUTs: the preview's store, so the still matches it.
    pub luts: crate::render::LutStore,
    /// The mattes of cutouts: the preview's store. The still fails when one is missing.
    pub mattes: crate::media::mattes::MatteStore,
    /// The final path, validated (`output::validate_output_path`).
    pub output: PathBuf,
    /// Replace an existing file at `output`.
    pub overwrite: bool,
}

/// Renders and writes the still of `req` on the calling thread. Blocks until it is done, failed
/// or cancelled.
pub fn run_still_export(
    gpu: Arc<GpuContext>,
    req: StillExportRequest,
    obs: &dyn ExportObserver,
) -> Result<ExportSummary, ExportError> {
    let started = Instant::now();
    obs.stage(ExportStage::Preparing);
    let partial = partial_path(&req.output);
    remove_partial(&partial)?;
    DiskCheck::for_output(&req.output, &free_space).check()?;
    if obs.cancelled() {
        return Err(ExportError::Cancelled);
    }
    let bytes = render_and_encode(gpu, &req, obs)?;

    obs.stage(ExportStage::Finalizing);
    if obs.cancelled() {
        return Err(ExportError::Cancelled);
    }
    if let Err(err) = std::fs::write(&partial, &bytes) {
        if let Err(cleanup) = remove_partial(&partial) {
            tracing::warn!(%cleanup, "cannot delete the partial export file");
        }
        let kind = if err.kind() == std::io::ErrorKind::StorageFull {
            ExportErrorKind::DiskFull
        } else {
            ExportErrorKind::WriteFailed
        };
        return Err(ExportFailure::new(kind, format!("write {}: {err}", partial.display())).into());
    }
    let bytes = finish_file(&req.output, req.overwrite, &partial)?;
    let summary = ExportSummary {
        path: req.output.clone(),
        bytes,
        encoder: None,
        options: None,
        frames: 1,
        elapsed: started.elapsed(),
        home_cover: None,
        loudness: None,
    };
    tracing::info!(
        format = ?req.plan.format,
        frame = req.plan.frame,
        elapsed_ms = summary.elapsed.as_millis(),
        bytes,
        "still export finished"
    );
    Ok(summary)
}

/// Renders the plan's frame and returns the encoded file.
fn render_and_encode(
    gpu: Arc<GpuContext>,
    req: &StillExportRequest,
    obs: &dyn ExportObserver,
) -> Result<Vec<u8>, ExportError> {
    let plan = req.plan;
    let size = (plan.width, plan.height);
    let mut renderer = OfflineRenderer::new(gpu, OfflineOptions::default());
    renderer.set_fonts(req.fonts.clone());
    renderer.set_catalog(Arc::clone(&req.catalog));
    renderer.set_luts(req.luts.clone());
    renderer.set_mattes(req.mattes.clone());
    obs.stage(ExportStage::Encoding);
    obs.set_total(1);
    let rgba = match renderer.render_frame(&req.project, plan.frame, size, OutputFormat::Rgba8) {
        Ok(RenderedFrame::Rgba8(rgba)) => rgba,
        Ok(RenderedFrame::Gpu(_)) => {
            return Err(ExportFailure::new(
                ExportErrorKind::Internal,
                "the renderer returned a GPU canvas",
            )
            .into());
        }
        Err(err) => return Err(render_failure(err).into()),
    };
    let bytes = encode_still(rgba, size, plan.format).map_err(stream_failure)?;
    obs.frame_done();
    Ok(bytes)
}

/// Encodes tight, opaque RGBA8 rows of `size` as a PNG or JPEG file with FFmpeg.
pub fn encode_still(
    rgba: &[u8],
    size: (u32, u32),
    format: StillFormat,
) -> Result<Vec<u8>, StreamError> {
    let (w, h) = (size.0 as usize, size.1 as usize);
    if w == 0 || h == 0 || rgba.len() != w * h * 4 {
        return Err(StreamError::Internal(format!(
            "{} RGBA bytes for {}x{}",
            rgba.len(),
            size.0,
            size.1
        )));
    }
    let (name, pixel_format) = match format {
        StillFormat::Png => (c"png", ffi::AV_PIX_FMT_RGB24),
        StillFormat::Jpeg => (c"mjpeg", ffi::AV_PIX_FMT_YUVJ444P),
    };
    let codec = AVCodec::find_encoder_by_name(name).ok_or_else(|| {
        StreamError::Encoder(format!("FFmpeg has no {} encoder", name.to_string_lossy()))
    })?;
    let width = i32::try_from(size.0).map_err(|_| StreamError::Internal("width".into()))?;
    let height = i32::try_from(size.1).map_err(|_| StreamError::Internal("height".into()))?;
    let mut context = AVCodecContext::new(&codec);
    context.set_width(width);
    context.set_height(height);
    context.set_pix_fmt(pixel_format);
    context.set_time_base(ffi::AVRational { num: 1, den: 1 });
    let options = match format {
        StillFormat::Png => Some(AVDictionary::new(c"pred", c"paeth", 0)),
        StillFormat::Jpeg => {
            context.set_flags(context.flags | ffi::AV_CODEC_FLAG_QSCALE as i32);
            // SAFETY: plain field writes on a valid, unopened codec context.
            let raw = unsafe { context.deref_mut() };
            raw.global_quality = JPEG_QSCALE * ffi::FF_QP2LAMBDA as i32;
            raw.qmin = JPEG_QSCALE;
            raw.qmax = JPEG_QSCALE;
            raw.color_range = ffi::AVCOL_RANGE_JPEG;
            raw.colorspace = ffi::AVCOL_SPC_BT470BG;
            None
        }
    };
    let encoder_error = |what: &str, err: RsmpegError| {
        StreamError::Encoder(format!("{} {what}: {err}", name.to_string_lossy()))
    };
    context
        .open(options)
        .map_err(|err| encoder_error("open", err))?;

    let mut frame = AVFrame::new();
    frame.set_format(pixel_format);
    frame.set_width(width);
    frame.set_height(height);
    frame
        .alloc_buffer()
        .map_err(|err| StreamError::Internal(format!("still frame: {err}")))?;
    fill_frame(&mut frame, rgba, (w, h), format)?;
    if format == StillFormat::Jpeg {
        // SAFETY: plain field writes on a valid, exclusively borrowed frame.
        let raw = unsafe { frame.deref_mut() };
        raw.color_range = ffi::AVCOL_RANGE_JPEG;
        raw.colorspace = ffi::AVCOL_SPC_BT470BG;
    }
    frame.set_pts(0);
    context
        .send_frame(Some(&frame))
        .map_err(|err| encoder_error("send_frame", err))?;
    context
        .send_frame(None)
        .map_err(|err| encoder_error("flush", err))?;
    let mut bytes = Vec::new();
    loop {
        match context.receive_packet() {
            Ok(packet) => {
                let len = usize::try_from(packet.size).unwrap_or(0);
                if !packet.data.is_null() && len > 0 {
                    // SAFETY: a received packet owns `size` bytes at `data`.
                    bytes
                        .extend_from_slice(unsafe { std::slice::from_raw_parts(packet.data, len) });
                }
            }
            Err(RsmpegError::EncoderFlushedError) => break,
            Err(err) => return Err(encoder_error("receive_packet", err)),
        }
    }
    if bytes.is_empty() {
        return Err(StreamError::Encoder(format!(
            "{} returned no packet",
            name.to_string_lossy()
        )));
    }
    Ok(bytes)
}

/// Copies `rgba` into the encoder frame: RGB24 for PNG, full-range BT.601 Y'CbCr 4:4:4 planes
/// for JPEG.
fn fill_frame(
    frame: &mut AVFrame,
    rgba: &[u8],
    (w, h): (usize, usize),
    format: StillFormat,
) -> Result<(), StreamError> {
    let planes = match format {
        StillFormat::Png => 1,
        StillFormat::Jpeg => 3,
    };
    let row_bytes = match format {
        StillFormat::Png => w * 3,
        StillFormat::Jpeg => w,
    };
    let mut strides = [0usize; 3];
    for (p, stride) in strides.iter_mut().enumerate().take(planes) {
        let linesize = usize::try_from(frame.linesize[p])
            .map_err(|_| StreamError::Internal(format!("plane {p} has a negative stride")))?;
        if frame.data[p].is_null() || linesize < row_bytes {
            return Err(StreamError::Internal(format!("plane {p} is not allocated")));
        }
        *stride = linesize;
    }
    let data = frame.data;
    let rows = rgba.chunks_exact(w * 4);
    for (y, row) in rows.enumerate() {
        let pixels = row.as_chunks::<4>().0;
        // SAFETY: `av_frame_get_buffer` allocated `h` rows of `linesize[p] >= row_bytes` bytes
        // for each used plane (checked above), `y < h`, and the planes do not overlap.
        let plane_row = |p: usize| unsafe {
            std::slice::from_raw_parts_mut(data[p].add(y * strides[p]), row_bytes)
        };
        match format {
            StillFormat::Png => {
                let out = plane_row(0);
                for (rgb, px) in out.as_chunks_mut::<3>().0.iter_mut().zip(pixels) {
                    *rgb = [px[0], px[1], px[2]];
                }
            }
            StillFormat::Jpeg => {
                let (luma, cb, cr) = (plane_row(0), plane_row(1), plane_row(2));
                for (x, px) in pixels.iter().enumerate() {
                    [luma[x], cb[x], cr[x]] = rgb_to_ycbcr601_full([px[0], px[1], px[2]]);
                }
            }
        }
    }
    debug_assert_eq!(rgba.len() / (w * 4), h);
    Ok(())
}

/// JFIF's Y'CbCr: full-range BT.601, rounded to nearest.
pub fn rgb_to_ycbcr601_full([r, g, b]: [u8; 3]) -> [u8; 3] {
    let (r, g, b) = (f32::from(r), f32::from(g), f32::from(b));
    let code = |v: f32| (v + 0.5).floor().clamp(0.0, 255.0) as u8;
    [
        code(0.299 * r + 0.587 * g + 0.114 * b),
        code(128.0 - 0.168_736 * r - 0.331_264 * g + 0.5 * b),
        code(128.0 + 0.5 * r - 0.418_688 * g - 0.081_312 * b),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jfif_colours_are_full_range_bt601() {
        assert_eq!(rgb_to_ycbcr601_full([0, 0, 0]), [0, 128, 128]);
        assert_eq!(rgb_to_ycbcr601_full([255, 255, 255]), [255, 128, 128]);
        assert_eq!(rgb_to_ycbcr601_full([128, 128, 128]), [128, 128, 128]);
        assert_eq!(rgb_to_ycbcr601_full([255, 0, 0]), [76, 85, 255]);
    }

    #[test]
    fn a_wrong_buffer_size_is_refused() {
        assert!(matches!(
            encode_still(&[0; 12], (2, 2), StillFormat::Png),
            Err(StreamError::Internal(_))
        ));
    }
}
