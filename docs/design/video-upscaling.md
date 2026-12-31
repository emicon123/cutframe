# Design: video upscaling

- **Status:** Built (task 0980). Numbers marked *estimate* are calculated
- **Date:** 2026-12-30
- **Feature:** F4.05
- **Builds on:** `object-removal.md` (generated pixels as project media), `performance.md` §4.2 (short-GOP copies),
  `render-graph.md` §5 (source convert).
- **Decision record:** ADR-0019 (model, runtime, storage, spike).

## 1. Goal

A low-resolution clip looks cleaner and sharper than its plain enlargement, the same in preview and export. The original can
be shown again at any time.

**Non-goals:** 4x; photos, animated stickers, video with transparency, RGB, HDR or more than 8 bits; sources over 1920 pixels
on the long side; deinterlacing; restoring faces; a strength slider; work without a hardware GPU.

## 2. User flow

1. *Inspector → Effects → Upscale* (or *Upscale…* in the clip menu, which brings the section into view) shows the new size
   (`1280 x 720 → 2560 x 1440`), the disk space needed (*estimate*) and a note that it can take many times the clip's length.
2. *Upscale* starts the job. It shows its progress and can be cancelled; editing goes on. While something plays, is edited or
   exported the job waits.
3. When it is done the clip shows the enhanced picture (one undo step) and a toast says so.
4. The eye switches between original and enhanced; the preview's *Compare* shows the original too, without other looks.
5. *Remove* takes the enhanced version of this video out of the project, for all its clips.
6. If the clip is made longer than the part worked on (1 s is spare on both sides), the section says so and offers a new run.

No remaining time is shown before a run. During one it is calculated from the progress so far, from 5 % on, not while waiting.

## 3. Overview

```mermaid
sequenceDiagram
  participant UI
  participant IPC as src-tauri
  participant Job as upscale job
  participant GPU as engine::upscale
  UI->>IPC: startUpscale(clip)
  IPC-->>UI: JobId
  loop every source frame in the range
    Job->>Job: checkpoint, decode
    Job->>GPU: convert, network in tiles, NV12
    GPU-->>Job: planes
    Job->>Job: H.264, source timestamps
    Job-->>UI: job-progress
  end
  Job->>IPC: ApplyUpscale (one undo step)
  IPC-->>UI: project-changed, job-finished
```

## 4. Engine: `crates/engine/src/upscale`

### 4.1 Weights

`UpscaleModel::from_bytes`: our own small format (header with the feature and layer counts, then the 16-bit values in layer order);
sizes are checked. `include_bytes!` of the committed file, SHA-256 checked by a test. The converter is an ignored test or
example that reads the safetensors header and refuses unknown names or shapes.

Until the file is there, and in all tests after that, `UpscaleModel::synthetic(features, layers, seed)` supplies small weights.
`upscale::reference` is a plain CPU implementation, the definition the shader is held to.

### 4.2 Network on the GPU

- Per frame: the existing `ConvertPass` gives R'G'B' in stored orientation and size; the network runs on it, clamped to 0..1;
  `Nv12Pass` gives the planes for the encoder.
- **Receptive field: 18 pixels** (18 convolutions of 3 x 3). Tiles of at most 512 x 512 input pixels overlap by 18 on inner
  sides, which are cut off. At the picture's edge the convolutions pad with zeros, as in training. Tiles then have no seams.
- Two buffers for the intermediate values, 128 bytes per input pixel each: 34 MB each per tile, under the 128 MB binding size
  of wgpu's downlevel limits. Everything together is expected under 200 MB (*estimate*).
- **Short submissions:** one layer of one tile at a time, split into bands when it takes longer than 20 ms. At most three are in
  flight, so that the GPU has work while the next is recorded. Cancel is checked between them.
- `conv` computes 16 outputs of 4 neighbouring pixels per invocation. Values are rounded to the nearest 16-bit float before
  packing, because `pack2x16float` cuts off on D3D12.
- `GpuContext::new()` picks the adapter as elsewhere (`CUTFRAME_GPU`, `WGPU_FORCE_FALLBACK_ADAPTER`) and creates another wgpu
  device, so queue and allocations are the job's own. The D3D12 device underneath is shared with the preview (ADR-0019, risks).
  `info().software` ends the job `unavailable`; tests pass their own context.
- A lost device fails the job. It never retries on software.

### 4.3 File

- `make_proxy`'s encoder half (`Attempt`: open, send, drain, pending timestamps, mux) moves into a shared writer; proxies keep
  their behaviour. The next H.264 candidate starts from the first frame, as with proxies.
- H.264 High, 8-bit 4:2:0, no B-frames, a keyframe every 10 frames, MP4, no audio. Time 0 is the first frame's `start`; every
  frame keeps the source's timestamp, so variable frame rates work.
- Matrix, range and stored orientation are the source's (`Nv12Pass::with_colors`; the export's path and output do not change). A
  source without a matrix tag gets the one its frames are read with written into the file, because the usual guess goes by
  the height, and that doubles.
- **Bitrate:** 40 Mb/s at 1080p30, times the pixels and the frame rate to the power 0.75, within 10 to 150 Mb/s:

| Source, 30 fps | Output | Mb/s | Per minute (*estimate*) |
|---|---|---|---|
| 640 x 360 | 1280 x 720 | 18 | 133 MB |
| 960 x 540 | 1920 x 1080 | 40 | 300 MB |
| 1280 x 720 | 2560 x 1440 | 71 | 533 MB |
| 1920 x 1080 | 3840 x 2160 | 150 | 1.1 GB |

### 4.4 Detail filter

The network works on every frame by itself, so its detail flickers, and it changes the colours a little. `detail.rs` and
`shaders/upscale_detail.wgsl` run after it (`reference::Detail` is the definition). For frame `t`:

1. `smooth` is the input enlarged with a cubic filter (`a = -0.6`).
2. `d = network - smooth`, without its low-frequency part: the mean of `network - input` over cells of 16 x 16 input pixels, read
   bilinearly. That is the colour correction of S9.
3. `D(t) = mix(d, D(t-1), keep)`. `keep` is 0.9 where the *input* did not change, and falls to 0 (smoothstep) as the mean change of the 5 x 5
   input pixels around a place goes from 1/255 to 6/255.
4. `out = smooth + 0.7 * D(t)`, clamped to 0..1.

There is no memory at the first frame, after `restart()` (a new encoder starts over) and at a cut: when more than half of the 16 x 16 cells
change by more than 12/255. No motion search: moving places get the detail of their own frame only, so nothing trails behind an edge.
The parameters were tuned on two clips and confirmed on four others (ADR-0019, second round).

## 5. Model, storage and job

```rust
pub struct Upscale {                          // Project.upscales, schema 28, at most 64
    pub id: UpscaleId,
    pub media: MediaId, pub source_hash: String,   // for other content the picture is wrong
    pub enhanced: MediaId,                         // project media, a video
    pub start: Time, pub end: Time,                // media time; the file's 0 is `start`
    pub picture: (u32, u32), pub output: (u32, u32), // stored pixels
}
VisualProps.upscale: Option<UpscaleId>        // may name nothing; omitted from JSON when none
```

`check()`: `start < end`, both sizes not 0, `output` is twice `picture` and at most 3840. Validation as for removals: unique ids and
files, both media are videos of the project and not the same. A record belongs to the media, so trims, splits, speed changes and copies keep it.

`Project::is_patch` also answers yes for `enhanced`. That one change hides it from the media panel, MCP, content search and automatic
proxies, as patches. `media_in` adds it for clips that show it, so both export checks see a missing file.

**Migration 27 → 28** only changes the version. New fixture `project-v28.json` with an upscaled clip.

### 5.1 Commands

| Command | Label | Effect |
|---|---|---|
| `ApplyUpscale { clip, upscale, enhanced }` | `upscale` | Stores record and file, shows it on the clip |
| `ShowUpscale { clip, upscale, on }` | `upscale` / `showOriginal` | Switches a clip; no new run. Any clip of the video can use a stored one |
| `RemoveUpscales { media }` | `removeUpscale` | Takes all records of the video and their files' entries out of the project. Clips keep an id that names nothing, so they show the original. `TrackLocked` if a clip on a locked track shows one |

`RemoveMedia` takes the records and `enhanced` media along and refuses `enhanced` on its own, as for patches. Undo restores all.
Files are never deleted by an edit: undo, saved versions and other project files may need them.

### 5.2 Job (`src-tauri/src/upscale.rs`)

- `JobSlot` (`busy`), `start_long`, new `JobKind::Upscale` and `JobStage::Upscaling`, own below-normal thread, `yields: true`
  like the cutout. `checkpoint` before every frame.
- Range: what the clip uses plus 1 s on both sides, at most **5 minutes** (provisional until S3).
- Folder: `Locations::patches_dir()`, name `<video> upscaled.mp4`. Clearing the preview cache does not touch it.
- Before the start: file online, no transparency, 8-bit SDR; `free_space` at least 1.5 times the expected size (the encoder's peak
  rate) plus 1 GB, else `diskFull`.
- Cancel, failure or a full disk deletes the partial file and leaves the project as it was. After a crash the file stays, as with patches.
- Before the edit the clip's media and hash are checked again (`stale`); `edit_timeline_when_idle`.

## 6. Rendering

The record becomes `LayerContent::Video.upscale: Option<UpscalePlan { media, start, end, scale }>`, `None` with `bypass_looks`.

- **Lookup:** the part of `patches_for` that finds the frames of another file for the shown frames is shared. The timestamps still
  come from the source, so it stays decoded.
- **Convert:** `Target` gets `base: Option<FrameRef>`. With it `encode` draws that frame with the source's `ConvertParams`, instead of the
  source frame; then `encode_patch` draws removals as today. No shader change.
- **Size:** `convert_size` is capped at the original's `display_size`. With a `base` the cap is that size times `scale`, else the
  extra pixels would be lost. The layer's placement still uses the original's size.
- **Removals on top:** `PatchRect` is in fractions of the picture, so nothing changes. Their pixels come from the original and are softer than
  the rest; they are not upscaled.
- **Keys:** the base frame's id goes into `CacheKey` and into the `LayerKey`s. The rendered-segment key gets the plan and the file's
  content through `segments.rs`, and its cost one more video (a large one over 1080p).
- **Playback:** the scheduler primes `enhanced` with the source. While its frame is not ready, the preview shows the source frame and
  counts the layer as stale. (Patches skip the layer instead, so that the object never flashes up.)
- **Frame effects:** neighbours come from the same file through `video_span`. Outside the worked-on range a neighbour is the plain source
  frame, of another size; the retimer reads by fractions and draws at the shown frame's size.
- **Masks, tracks, mattes, stabilisation** use source time and fractions, so they fit unchanged.
- **Proxy mode:** the source comes from its proxy, `enhanced` at full size, since it has no proxy. Up to 4K H.264 is decoded besides
  the source; a clip takes two of the preview's four hardware readers.
- **Missing or damaged file:** the preview shows the original; an export is refused (`mediaOffline`) or fails with the decode error,
  until the file is relinked or the clip shows the original.
- **Export:** `Exact` waits for the frame. Same plan and passes as the preview.

## 7. IPC and UI

```rust
fn start_upscale(clip: ClipId) -> Result<JobId, IpcError>;
fn show_upscale(clip: ClipId, upscale: UpscaleId, shown: bool) -> Result<(), IpcError>;
fn remove_upscales(media: MediaId) -> Result<(), IpcError>;
```

No new event: `job-progress`, `job-finished` and `project-changed` are enough. Immediate errors: `busy`, `invalidEdit`, `trackLocked`,
`unavailable` (offline, not eligible, too long), `diskFull`. Job results: `cancelled`, `stale`, `unavailable` (no hardware GPU, no encoder,
decode), `io`, `diskFull`, `trackLocked`, `internal`.

- `MediaView.upscale: Option<UpscaleOffer { width, height, bytesPerMinute }>`: upright output size; `None` when not eligible.
- `ClipView.upscale: Option<ClipUpscaleView { id, shown, complete }>`: the one shown, else the newest that fits and touches the clip's range.

UI (`features/upscale/upscale.ts`, `features/inspector/UpscaleSection.tsx`) follows `objectRemoval.ts` and `RemovalSection.tsx`. Test ids:
`upscale-section`, `upscale-button`, `upscale-progress`, `upscale-toggle`, `upscale-remove`, `timeline-upscale`.

| Key (`inspector.upscale`) | English | Polish |
|---|---|---|
| `title` | Upscale | Zwiększanie rozdzielczości |
| `button` | Upscale | Zwiększ rozdzielczość |
| `size` | {from} → {to} | {from} → {to} |
| `hint` | Makes a sharper copy on this computer. This can take many times the clip's length and about {size} of disk space. | Tworzy ostrzejszą kopię na tym komputerze. Może to trwać wielokrotnie dłużej niż klip i zająć około {size} na dysku. |
| `running` / `left` | Upscaling… / About {time} left | Zwiększanie rozdzielczości… / Zostało około {time} |
| `enhanced` / `original` | Enhanced / Original | Ulepszony / Oryginał |
| `showOriginal` / `showEnhanced` | Show the original / Show the enhanced picture | Pokaż oryginał / Pokaż ulepszony obraz |
| `remove` | Remove the enhanced version | Usuń ulepszoną wersję |
| `removeHint` | For all clips of this video. The file stays in the project's "patches" folder. | Dla wszystkich klipów z tego filmu. Plik zostaje w folderze „patches” projektu. |
| `incomplete` | The clip now shows more than was upscaled. Upscale again. | Klip pokazuje teraz więcej, niż ulepszono. Zwiększ rozdzielczość ponownie. |
| `done` / `failed` | The clip is upscaled / Could not upscale the clip | Rozdzielczość klipu zwiększona / Nie udało się zwiększyć rozdzielczości klipu |
| `unavailable` | This needs a graphics card, a video of up to 1920 pixels without HDR or transparency, and at most 5 minutes. | Potrzebna jest karta graficzna oraz film do 1920 pikseli bez HDR i przezroczystości, najwyżej 5 minut. |
| `edit.upscale` (menu) | Upscale… | Zwiększ rozdzielczość… |

## 8. Speed

Work per frame: 138 GMAC at 640 x 360, 553 at 1280 x 720, 1,246 at 1920 x 1080. The whole job, runs of 9 to 25 frames (ADR-0019, S3 and S4):

| Source | RTX 3070 Ti Laptop, cool | Iris Xe | Seconds of work per second at 30 fps |
|---|---|---|---|
| 640 x 360 | 7.10 frames/s | 1.84 | 4 / 16 |
| 1280 x 720 | 1.69 frames/s | 0.52 | 18 / 58 |

Hot, the laptop's RTX fell to 1.1 to 2.2 frames/s at 640 x 360 (14 to 27 s per second). A 5 minute 720p30 clip takes 1.5 hours on the cool RTX (*estimate*).

Playback of one 1440p upscaled clip in a 1080p30 project must drop no frames on the Iris Xe. Not measured yet.

## 9. Limits

- The detail filter steadies still areas only; in moving ones each frame is worked on by itself.
- Unreadable small print becomes invented strokes. Faces get sharper eyelids, hair and skin lines than were filmed.
- A thin laptop slows down from heat: see ADR-0019, S3.
- Heavy compression, interlaced video and film grain may give false detail.
- The clip's preview thumbnails show the original.

## 10. Tests

| Where | What |
|---|---|
| app-core | Commands with undo and redo, locked tracks, `check`, validation, `RemoveMedia`, `media_in`, `is_patch`, v27 and v28 fixtures; the removal property tests extended |
| engine, WARP, synthetic weights | GPU against CPU reference; **one tile against many tiles, equal over the whole picture**; picture edges; odd-shaped small pictures; cancel between submissions; model bytes that are cut off or have wrong counts |
| engine, file | Timestamps of a VFR source, matrix and range (BT.601, full range), rotation, `Nv12Pass` default unchanged; proxy tests unchanged |
| engine, golden | `an_upscaled_clip_uses_the_larger_picture`: a hand-made file with detail the source lacks; also with a removal on top, sped up, `bypass_looks`, outside the range, missing file |
| engine, scheduler and segments | `enhanced` is primed; key changes with the file |
| src-tauri | The job with a synthetic model on WARP: result, cancel (no file, project unchanged), retry, `stale`, disk full, refused sources, no hardware GPU |
| real model, ignored | S2 to S10, `cargo test -p engine --release -- --ignored upscale` |
| Vitest | `UpscaleSection.test.tsx`: each state, disabled reasons, size and time text |
| E2E | `39-upscale`: run, compare, toggle, undo, remove, export. The e2e build uses a synthetic model and may use WARP. The real model is a manual check with `phone-1080p-h264-sdr-30s.mp4` made smaller, and real footage |

## 11. Steps

Backend. Steps 1 to 6 need no model file.

1. `crates/engine/src/upscale/{mod,model,reference,gpu}.rs`, `shaders/upscale.wgsl`: format, synthetic weights, reference, GPU, tiles. Spike S1.
2. **After the owner's consent:** converter, both files, S2 to S10; fill in ADR-0019 and pick one. Commit
   `crates/engine/models/upscale/` and the entry in `scripts/gen-licenses.mjs`. If S3, S7 or S8 fails, stop and go back to the architect.
3. `media/proxy.rs` → shared short-GOP writer; `export/nv12.rs` with matrix and range; `media/upscaled.rs`: range in, file out.
4. `app-core`: `upscale.rs`, `command/upscale.rs`, `props.rs`, `command/properties.rs`, `model.rs`, `validate.rs`, `command.rs`, `serialization.rs`, fixture.
5. `render/plan.rs`, `compositor.rs`, `segments.rs`, `timing.rs`, `playback/scheduler.rs`, `playback/source.rs`; golden test.
6. `src-tauri`: `jobs.rs`, `upscale.rs`, `ipc/{commands,types}.rs`, `lib.rs`; `pnpm bindings`.

Frontend, after step 6:

7. `features/upscale/upscale.ts`, `UpscaleSection.tsx` in `EffectsSection.tsx`, `ClipContextMenu.tsx`, `uiStore.ts`, `App.tsx`, history labels, `en.ts`, `pl.ts`, Vitest.
8. `e2e/specs/39-upscale.spec.ts`.

Last: `docs/architecture/` 02, 05, 06, 07 and 08, F4.05 in `docs/feature-catalog.md` with the measured time, `pnpm check`, `pnpm e2e`, and the
macOS CI job (new engine code, new shader).
