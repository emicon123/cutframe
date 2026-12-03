# Task 0450: Hardware decode with VideoToolbox

**Tier:** 2 · **Agents:** `backend` · **Depends on:** `0430` (zero-copy step: `0440`)
**Spec:** ADR-0010 (task 0410), render-graph design §5.4 (`docs/design/`), `crates/engine/src/media/d3d12.rs`

## Why

Phone footage is often 4K HEVC 10-bit HDR; CPU decode on macOS will not hold real-time playback.
Windows decodes with D3D12VA into wgpu's device (`media::d3d12`, `GpuFrame`); macOS needs the
VideoToolbox equivalent.

## Scope

- **backend, step 1 (copy back):** open decoders with `AV_HWDEVICE_TYPE_VIDEOTOOLBOX`, download
  frames with `av_hwframe_transfer_data` (NV12 / P010) into the existing CPU frame path, with the
  same fallback rules as Windows (min extent, unsupported codec/profile, device errors → software).
  Covers H.264, HEVC Main/Main10, and whatever else VideoToolbox decodes on the target Macs.
- **backend, step 2 (zero copy), only if step 1 misses the playback budget on the test Mac:** `media/videotoolbox.rs`: `CVPixelBuffer` → `IOSurface` →
  `MTLTexture` (per plane) imported into wgpu through `wgpu-hal` Metal, a `GpuFrame` variant next to
  the D3D12 one, used by the compositor and the HDR tone mapping (`media/tonemap.rs`) without a CPU
  round trip. Keep the reader queue depth and frame lifetimes as on Windows.
- **backend:** extend `tests/readers_hardware.rs` / `tests/playback_hw.rs` to macOS (skipped without
  hardware); colour parity against the CPU path (`render/convert_parity.rs`) for SDR and HDR.
- **backend:** F0.13 capability detection reports VideoToolbox decode in Preferences → Performance.

## Done when

- 4K HEVC 10-bit HDR phone clips are measured on the friend's Mac when available (fps,
  dropped frames, CPU load; target: real time), first with step 1, then
  with step 2 if it was needed; mark "not manually tested" if no Mac is available
- colour matches the CPU path within the existing parity tolerance (tests)
- Windows D3D12 decode unchanged; `pnpm check` passes on Windows; macOS tests pass on the runner

## Status (2026-12-03)

- **Step 1 (copy back): done** (2026-12-03). macOS CI run 47060684542 green: VideoToolbox opens on the
  CI VM (`h264_videotoolbox`, `hevc_videotoolbox` reported); `pnpm check`, bindings and the D3D12
  zero-copy test pass on Windows.
  `crates/engine/src/media/videotoolbox.rs` (device, decoder, `get_format`, capability query),
  the macOS branches in `media/readers/{mod,worker,decode_path}.rs`, the shared
  `media::decode::download_hw_frame` (also used by D3D12VA), and `engine::media::video_acceleration`
  behind `GpuInfoView.videoAcceleration` (Preferences → Performance lists the codecs
  `VTIsHardwareDecodeSupported` reports plus the VideoToolbox encoders of our FFmpeg; Windows
  still reports `null`). Fallbacks as on Windows: below 256 px, not 4:2:0 8/10-bit, no
  VideoToolbox hwaccel for the codec, a session that does not open (H.264 without a hardware
  decoder) or a mid-stream error → software, remembered per media and logged once;
  `CUTFRAME_HWDECODE=off` applies; pools without a GPU decode in software.
- **Tests:** `tests/readers_videotoolbox.rs` (macOS, runs in CI) exports a 640 x 360 H.264 clip
  with OpenH264 (plus HEVC when the VideoToolbox encoder opens, which it does not on the CI VM)
  and compares every looked-up frame with software decode: luma within 2/255; chroma mean ≤ 1/255
  and max ≤ 32/255, because the CI VM's paravirtual decoder was bit-exact in luma but not in chroma
  (mean 0.54/255, max 27/255); when VideoToolbox cannot
  open a session it logs why and checks the software fallback instead. `CUTFRAME_HW_CLIPS` adds
  clips on a real Mac (HDR parity: 4K HEVC Main 10 HLG phone clips). `tests/playback_hw.rs` now
  also builds on macOS (ignored, manual).
- **Step 2 (zero copy): deferred** per ADR-0010 decision 5: only if copy-back misses the playback
  budget on the friend's Mac.
- **Not manually tested:** the 4K HEVC 10-bit HDR measurements on a real Mac (fps, dropped
  frames, CPU load) and HDR colour parity with real phone clips.
