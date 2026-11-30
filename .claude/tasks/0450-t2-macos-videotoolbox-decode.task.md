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
