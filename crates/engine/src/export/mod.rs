//! Export (`docs/design/export.md`): the pure export plan, the output-file rules, encoder
//! candidates and the session probe, the NV12 hand-off, audio and the muxer; audio-only and
//! still-frame exports (task 0400).
//!
//! - [`plan`]: output size, frame rate, frame and sample counts, bitrate and size estimate (pure);
//!   the audio-only and still plans.
//! - [`output`]: output path rules, the partial file name and the overwrite check (§5.2).
//! - [`encoders`]: the encoder candidate table, option sets, test-encode probe and
//!   `CUTFRAME_ENCODERS` (§4.4).
//! - [`nv12`]: the canvas to BT.709 limited NV12 on the GPU, the staging ring and the copy into
//!   encoder frames (§4.3).
//! - [`audio`]: AAC-LC (and for audio-only exports MP3 and PCM) from the shared `mix_block` at
//!   the project rate (§4.5).
//! - [`mux`]: the MP4 muxer with `+faststart`, colour tags and `hvc1` (§4.6); WAV, MP3 and M4A
//!   for audio-only exports.
//! - [`cover`]: the cover of a video export (task 0650): a rendered frame or an image file as
//!   the embedded JPEG and the home screen's copy.
//! - [`run`]: the export loop: render, NV12, encode, mux, encoder fallback, cancel, throttle,
//!   disk floor, partial file and rename, the error taxonomy (§4.2, §5); the audio-only loop.
//! - [`still`]: one frame rendered to RGBA8 and encoded as PNG or JPEG.

pub mod audio;
pub mod cover;
pub mod encoders;
pub mod mux;
pub mod nv12;
pub mod output;
pub mod plan;
pub mod run;
pub mod still;
