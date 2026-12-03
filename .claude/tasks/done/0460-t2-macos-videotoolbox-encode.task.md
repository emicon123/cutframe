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

## Status (2026-12-03)

Done, **not manually tested**.

- [x] `EncoderKind::VideoToolbox` (media engine, `allow_sw=0`) and `VideoToolboxSoftware`
  (`require_sw=1`, H.264 only); macOS chain H.264 VideoToolbox → VideoToolbox software → OpenH264
  (opt-in), HEVC VideoToolbox only; Windows chain unchanged; `hvc1` already set by the muxer
- [x] no B-frames with VideoToolbox: with frame reordering FFmpeg 7.1 emits pts < dts packets that
  the MP4 muxer rejects (found on macOS CI)
- [x] tests on the macOS CI VM: VideoToolbox H.264 probes and a real MP4 export through the platform
  chain plays back (ci.yml run 46510397836); selection/fallback tests on both platforms
- [x] export dialog shows "Apple VideoToolbox" (pl: "Apple VideoToolbox" / "(programowy)")
- Not done (design non-goal, export.md §1): HEVC Main10 / HDR10 / HLG export
- [ ] 4K HEVC and 1080p H.264 exports in QuickTime / YouTube, faster than real time: not manually
  tested
