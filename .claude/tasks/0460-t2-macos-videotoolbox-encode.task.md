# Task 0460: Export with VideoToolbox encoders

**Tier:** 2 · **Agents:** `backend`, `frontend` · **Depends on:** `0430`
**Spec:** ADR-0010 (task 0410), `docs/design/export.md`, ADR-0001 amendment "encoder chain"

## Why

The LGPL build has no x264/x265. On Windows the encoder chain is NVENC → QSV → AMF → Media
Foundation (→ opt-in OpenH264); none of these exist on macOS. VideoToolbox provides hardware
H.264/HEVC (and a software fallback) in every Mac.

## Scope

- **backend:** `export/encoders.rs`: a `VideoToolbox` encoder kind (`h264_videotoolbox`,
  `hevc_videotoolbox`) first in the macOS chain, the Windows chain unchanged; probe it the same way
  (open a tiny test encode); `allow_sw` / `require_sw` mapped to the hardware/software variants, with the
  software variant as the fallback; OpenH264 stays opt-in through `CUTFRAME_ENCODERS` (ADR-0010 decision 6);
  rate control and quality presets mapped to `-b:v`/`-q:v`; HEVC Main10 with HDR10/HLG colour
  tagging when the export is HDR; `hvc1` tag for MP4 so QuickTime and Photos play the file.
- **backend:** the export input format (NV12 / P010 from `export/nv12.rs`), or `CVPixelBuffer`
  input from the GPU if that saves a copy (optional).
- **backend:** encoder tests (`export/encoders/tests.rs`, `tests/export_mux.rs`) run on macOS.
- **frontend:** the export dialog shows the VideoToolbox encoder name; Polish strings.

## Done when

- a 4K HEVC and a 1080p H.264 export on the friend's Mac play in QuickTime and upload to
  YouTube, the 1080p one faster than real time (manual; mark "not manually tested" if no Mac is
  available)
- encoder selection and fallback are covered by tests on both platforms
- `pnpm check` passes on Windows; macOS tests pass on the runner
