# 06 — Media pipeline

> **Audience:** `backend` (engine + shell) and `frontend`. What happens to a file from the moment it
> is dropped on the window until a poster, filmstrip and waveform appear in the media panel, and how
> a project survives a moved, renamed or edited media file.

---

## 1. The path of one file

```mermaid
flowchart LR
  drop["Drop / Import dialog"] --> walk["import: expand folders, dedupe, cap"]
  walk --> probe["engine: probe + fingerprint on a job worker"]
  probe --> asset["MediaAsset"]
  asset --> cmd["AddMedia command"]
  cmd --> state["project-changed"]
  state --> prefetch["background: posters, waveforms, filmstrips"]
  prefetch --> cache["cache: media/v1/<hash>/"]
  ui["UI <img src=media://…>"] --> proto["media:// handler"]
  proto --> cache
  proto -->|"miss"| prefetch
```

Two rules shape all of it:

- **Binary data never crosses JSON IPC** (ADR-0003 §9). Thumbnails, filmstrips and waveforms are
  fetched by URL from the `media://` protocol; JSON carries only ids, sizes and layout numbers.
- **The cache is keyed by content, not by path.** A fingerprint hash names the folder, so moving a
  file keeps its previews and an edited file never shows a stale picture.

## 2. Import

`src-tauri/src/import.rs` starts a job (`JobStage::Probing`, `Priority::Interactive`) and returns a
`JobId` at once.

**Plan (first task).** Input paths are normalised; a folder is walked recursively, a file is taken as
it is.

- The walk keeps files whose extension is in `MEDIA_EXTENSIONS` (`crates/engine/src/media/mod.rs:39`:
  mp4, mov, m4v, mkv, webm, avi, mpg, mpeg, mts, m2ts, 3gp, mp3, wav, m4a, aac, flac, ogg, opus, jpg,
  jpeg, png, webp, bmp, tif, tiff, gif, apng, heic, heif). A file named explicitly is tried whatever its
  extension.
- More than `MAX_IMPORT_FILES = 2000` media files in **one folder** fails that folder with
  `tooManyFiles`; nothing from it is imported. Other inputs still import.
- Symlinked folders are not followed, so there are no loops.
- Paths are deduplicated case-insensitively (`path_key`), keeping the input order; a non-UTF-8 path
  becomes a `failed` entry with `unsupportedPath`.

**Per-file tasks.** One task per file probes it on the pool. Each task reports `progress`
(`stepDone / total`) and the whole job reports per-file results in input order.

**Finish.** The last task to finish builds one `AddMedia` command with every successfully probed
asset, applied through `JobHost::edit` (which waits for an open gesture). Duplicates are resolved by
fingerprint: a file whose content is already in the project, or earlier in the same import, is
`alreadyImported` and not added twice. Then `media-job-report` is emitted, then `job-finished`.

Cancellation: `cancel_job` sets a flag checked between files and inside a slow probe (FFmpeg can
block on a cloud-only file); a cancelled import reports `cancelled` and **no** `media-job-report`.

## 3. Probing

`engine::media::probe` reads the container with FFmpeg and decodes the first frame of every selected
stream (a packet budget guards a corrupt file). A WebP whose `VP8X`/`ANIM`/`ANMF` chunks mark an
animation bypasses FFmpeg and is probed by `image-webp` (ADR-0012, design `stickers-shapes.md` §5).
The result is `Probed { kind, info }`:

| Question | Rule |
|---|---|
| Kind | a video stream with a duration → `Video`; audio streams only → `Audio`; one decoded picture and no duration → `Image` (stills from FFmpeg's image demuxers; animated GIF, APNG and WebP are video, `MediaInfo::animated`) |
| Video stream | not an attached picture (cover art), default disposition first, then the largest picture |
| Audio streams | **every** stream with a decoder, default first, then file order |
| Origin | media time zero = the earliest start of the used streams, else the container start, else 0. Media time `t` is container time `t + origin` for every stream |
| Duration | from stream/container durations; when the container states none (browser WebM, some MKV) the probe seeks to the end; a bad tail in a container that promised data is `damaged`, in one that did not is a truncated recording whose good packets still play |
| Rotation | display matrix; mirroring is ignored and logged; EXIF orientation for JPEG |
| HDR | one rule in `hdr_transfer()` ([02](02-domain-model.md) §7); Dolby Vision profile 5 is imported and badged, not processed |
| Display size | `VideoStreamInfo::display_size()` — pixel aspect applied, even, axes swapped for quarter turns |

A file that no demuxer recognises, or that has no usable stream, fails as `unsupportedFormat`; a
stream this build cannot decode is `unsupportedCodec`; a truncated/corrupt file is `damaged`.

## 4. Fingerprint

`engine::media::fingerprint` (`crates/engine/src/media/fingerprint.rs`):

```
hash = BLAKE3( size as LE u64 ‖ first min(1 MiB, size) ‖ last min(1 MiB, size) )[..16]  // 32 hex
```

It reads at most 2 MiB. `modified` is the file's mtime in Unix milliseconds, a hint only. This is
the cache key, the duplicate test at import and the relink match ([§10](#10-relink)). A change in
the middle of a large file is deliberately not seen by the hash; the size and mtime catch most edits,
and the media check re-hashes when they differ.

## 5. Preview products

One `MediaAsset` has up to three kinds of product, all generated by `engine::media::previews`:

| Product | For | Shape | Constants |
|---|---|---|---|
| `Poster` | video, image | JPEG, upright, long side `POSTER_LONG_SIDE = 320` | poster time `min(1 s, duration/2)`; 0 for images |
| `FilmstripTile(n)` | video | JPEG strip of up to 32 frames side by side, each `frameWidth × 96`, upright and centre-cropped | `FILMSTRIP_FRAME_HEIGHT = 96`, `FILMSTRIP_FRAMES_PER_TILE = 32`, `FILMSTRIP_MAX_FRAMES = 1200`, frame width clamped to 54..=171 |
| `Waveform` | video with audio, audio | binary `CFWF` | `WAVEFORM_BUCKETS_PER_SECOND = 100` |

**Filmstrip layout** is a model value, not pixels (`FilmstripLayout::of`): one frame per second up to
20 minutes, otherwise `duration / 1200` rounded up to a whole millisecond, at most 1200 frames. The
UI draws `layout.frames` tiles of `layout.frameWidth × 96` and requests tile `n` over `media://`.

**Waveform body** (little endian): `"CFWF"`, `u16` version (1), `u16` channels (1, the mix-down),
`u32` buckets per second, `u32` bucket count, then `count × (i8 min, i8 max)` scaled to ±127. The UI
parses it once per media item and draws min/max bars; it never asks Rust to compute peaks per frame.

`MediaView.filmstrip` tells the UI how many tiles exist and how wide each frame is; a `FilmstripTile`
request for a tile past the end is a `404`.

### 5.1 The decode layer

Every product is generated in the calling job worker, in software, with its own FFmpeg contexts; it
stops soon after the job's cancel flag is set.

- `engine::media::decode` opens a decoder for a stream and defines the timing rule shared with the
  render graph's readers: nothing locates frames by index; a frame carries its own timestamp and the
  frame for media time `t` is the last one with `pts <= t` (sample and hold). Variable-frame-rate
  phone footage therefore stays in sync.
- `engine::media::reader::VideoReader` decodes forward from wherever it last seeked, drops at most
  `MAX_SKIPPED_TO_KEY = 600` frames while looking for a keyframe after a seek, and calls a stream
  damaged after `MAX_BAD_PACKETS = 64` undecodable packets in a row. It is `pub(crate)`; the preview
  generators use it directly and the render graph's reader threads (`engine::media::readers`,
  [07](07-preview-and-render.md) §9) build on it.
- `engine::media::still` decodes HEIF tile grids and `engine::media::heif` reads the `irot`/`imir`
  rotation of the grid, so a portrait phone photo comes out upright.
- `engine::media::tonemap` maps HDR thumbnails to SDR on the CPU with the render graph's operator
  from `engine::color` (BT.2390 EETF to 203-nit SDR white, BT.2020 → BT.709, BT.1886 encode), so
  posters and the preview agree.
- `JOB_DECODER_THREADS = 2` per decoder in import and preview jobs, so several probes on the pool do
  not oversubscribe a small machine.

## 5b. Analysis frames (face blur, task 0765)

`engine::media::analysis::analysis_frames(path, asset, range, grid, long_side, skip, cancel, visit)`
decodes a video's frames in software in the calling job thread (its own `VideoReader`, not the
preview's readers) and hands `visit(k, &RgbImage)` the picture shown at media time `k * grid` for
every grid index inside `range` that `skip` does not exclude: upright, long side `long_side`,
through `frame_to_rgb` (HDR tone-mapped like filmstrips). It seeks once and decodes forward,
seeking again only across a skipped stretch longer than 2 s; sources below the grid rate repeat
frames (sample-and-hold). Images give one call at index 0 (`upright_picture`, never upscaled).
The face blur job uses a 1/15 s grid (`app_core::tracking::ANALYSIS_STEP`) and long side 640
(1280 for photos and freeze frames), and caches raw detections per asset as `faces-v1.json`
(`Product::Faces`: `{ detector, grid, longSide, frames: { "<k>": [[cx, cy, w, h, score], ...] } }`,
ignored when any of the first three differ).

Pictures of found faces (task 0775): `media://face/<region id>?v=<previewVersion>` answers with a
96 x 96 JPEG of the middle of the region's track, made on demand by `previews::face_image` and cached
as a product keyed by the crop and time (`Product::Face`).

`analysis_frames_backward(path, asset, range, grid, long_side, chunk, cancel, convert, visit)`
(object tracking, task 0766) visits the same grid newest first: it cuts grid-aligned chunks of
`chunk` (2 s) from the end of `range`, decodes each forward with `analysis_frames`, keeps the
converted pictures (`convert`, grey for the tracker) and visits them in reverse. When a seek lands
on a frame after the target (containers that seek by decode time with B-frames), `analysis_frames`
seeks again 0.5, 1, 2 and 4 s earlier. The object tracking job uses long side 960 and a grid of
`n x d` (`d` the exact source frame duration, else 1/30 s; `n` so a timeline second has about 30
steps), and keeps no cache. `vision::region` is the tracker: zero-mean NCC template matching on a
grey pyramid with constant-velocity prediction, an anchor template against drift, subpixel peaks
and a predicted five-scale size estimate; levels and templates follow the size of the box, so an
object may come closer until it outgrows the picture (task 0776). `finish_region_track` merges both directions, fills misses,
smooths and thins.

`sampled_frames(path, asset, points, interval, size, cancel, visit)` (search by content, task 0960) visits one picture per
step of `interval`, squeezed to `size`: a key frame within half a step is taken without decoding further. A photo is one point.

`media::patch::stored_frames` (object removal, task 0940) hands out the same frames in full size, as they are stored.
`media::upscaled::make_upscaled` (task 0980, ADR-0019) makes each of them twice as large on the job's own GPU device (`engine::upscale`: the
network in tiles, then a detail filter over time) and writes an H.264 file with `media::short_gop::ShortGopWriter`, which proxies use too:
a keyframe every 10 frames, no B-frames, the source's timestamps, matrix and range.
`source_frames(path, asset, range, long_side, cancel, visit)` (scene cuts, stabilisation, reframe, task 0770)
visits every frame shown inside `range` once, with its real time span (`SourceFrame { time, until,
picture }`): variable frame rates come out right, nothing is repeated or skipped. `vision::SceneDetector`
finds hard cuts (colour difference and histogram against the frames around it, flashes ignored);
`vision::MotionEstimator` follows up to 200 corners with pyramidal Lucas-Kanade and fits the similarity most of
them share (RANSAC), about 7 ms a frame at long side 640. The reframe job reads and fills the face cache
above: grid point `k` belongs to the frame with `time <= k * grid < until`.

The highlights and the auto edit (task 0970, `src-tauri/src/moments.rs`) use both: `sampled_frames` every 0.5 to 2 s at long
side 640, each picture measured like a cover (`vision::cover::{look, rate}`), then `source_frames` with a `SceneDetector` only
where neighbours differ (`vision::Glance`) and at the ends of the range. The `Footage` stays in memory for the session, by
content hash and range.

## 6. The cache

`engine::media::cache::PreviewCache`, at `<cache root>/media/v1/`:

```
media/v1/<first 2 hex>/<hash>/poster.jpg
                            filmstrip-0000.jpg, filmstrip-0001.jpg, …
                            waveform.bin
                            face-….jpg (pictures of found faces, task 0775)
                            faces-v1.json (face blur detections, never served by media://)
                            used          (mtime = last use, for LRU)
```

- `<hash>` must be 32 lowercase hex characters (`valid_hash`), so a crafted hash cannot escape the
  folder. The two-hex shard keeps folders per directory manageable.
- `put` writes a unique temporary file and renames it, so a crash leaves either the old file or the
  new one. `get` touches `used` at most once per session.
- The cap is `DEFAULT_CACHE_CAP = 2 GiB`. `evict()` deletes whole asset folders, least recently used
  first, until the total is under the cap. It runs at start-up and at the end of a prefetch job.
- `remove_old_versions()` deletes sibling folders named like a cache version (`v0`, `v2`, …) but
  nothing else.
- The **cache root** is `<cacheDir or app cache dir>/cutframe-cache` (preferences, [04](04-persistence-and-lifecycle.md)
  §8). Changing it opens a new cache for the next request and leaves the old folder as it is; Clear
  cache deletes only inside `cutframe-cache`.

### 6.1 Derived video files (task 0700, design `performance.md` §4.1, §4.2)

`engine::media::derived::DerivedStore`, at `<cache root>/video/v1/`, holds files that only the preview
reads: `proxies/<source hash>.mp4` and `render/<segment hash>.mp4`; and the mattes of cutouts,
`mattes/<hash>.mat` (§6.3), which exports read too. Each has a `.json` sidecar.

- The sidecar is the commit marker: the video is written as `<hash>.mp4.tmp`, renamed, then the
  sidecar is written. `get` serves a file only if the sidecar parses, has the current version and
  names the video's exact length; it deletes anything else. Dropping a `PartialFile` deletes it.
- One size limit for all kinds (default 20 GB), least recently used first by the sidecar's
  modification time; pinned files stay (`set_pinned(kind, hashes)`, one set per kind). `make_room` runs before a job: `CacheFull` if only pinned
  files are left, `DiskFull` if less than 2 GiB would stay free.
- `engine::media::proxy`: `eligibility` (heavy: more than 1920 x 1088 pixels, or HEVC, AV1 or VP9
  above 60 fps) and `make_proxy`: software decode, `swscale` to at most 1920 pixels on the long side
  with the source's matrix, range and orientation, H.264 with a keyframe every 10 frames and no
  B-frames, every source frame at its own timestamp, no audio. It uses the export's encoder
  candidates and muxer (§11).

### 6.2 Proxies in the shell (`src-tauri/src/derived.rs`)

`Derived` owns the store. One function, `sync`, compares the open project, the media statuses, the
preferences and the store, and then

1. cancels jobs nobody needs (media gone, offline or changed; automatic proxies turned off),
2. pins the usable files, then publishes them to the preview (`PreviewSources`),
3. starts automatic jobs,
4. sends `proxy-states-changed` if a state changed.

It runs on a worker after every change of the project's media (import, remove, relink, undo, open),
of a media status or of the preferences, and at the end of each proxy job. It reads the disk, so
never on the main thread. Jobs, files and states are keyed by the content hash.

- **Automatic** proxies need `useProxies` and `autoProxies`; heavy, online media only, what the
  timeline uses (also inside compounds) first, and no file larger than a quarter of the limit. Not
  made: what the user cancelled or removed, or what failed, this session. `diskFull` stops them for
  the session, `cacheFull` until the limit is raised or media arrives.
- **The job** (derived lane) checks that the original is still there with the same content, waits for
  the encoder probe, makes room, encodes and checks the original again. It holds no lock while it
  encodes. The new file is published before `job-finished`.
- **Offline and changed media** has no proxy in the preview, so it looks offline. The file stays for a
  relink to the same content.
- **Deleting** (remove, a file the preview reported as unreadable, Clear cache) publishes sources
  without the file first, then retries for up to 2 s until the preview closed it.
- **Clear cache** also cancels the jobs first; changing the folder does the same without deleting.
  Both keep automatic proxies off until the next import or open. A lower limit evicts at once, except
  what the preview reads. The cache size in Preferences counts the whole cache root, video included.
- Without a preview engine there is no `Derived`, and no proxies.

### 6.3 Mattes (task 0930, design `local-cutout.md` §4)

`engine::media::mattes`. A matte is one byte per pixel: how much it belongs to the person or the
object. They are made in chunks of 4 s of media time, one file each. §6.4 is the job that
makes them.

- **Names.** `MatteKey` = BLAKE3 of the format version, the media's content hash, the model and, for an object,
  its track and marks. `file_hash(key, step, chunk)` names a file. So undo, a copy of the clip and a moved
  file find the old mattes again. `step` is every n-th source frame, so that mattes change at least 30 times per
  second of timeline.
- **`needed(project, clip, catalog)`** is the only answer to which chunks a clip reads: its source range plus the
  handles of transitions and the history of trails. The job, the pins and the export check all use it.
- **`Chunk`** (`mattes/chunk.rs`): a header, a table (time, offset, length, flags `CUT` and `EMPTY`) and one raw
  deflate block per matte, so any one decodes alone. `parse` checks the header and the table, `decode`
  the block; neither panics on damaged data.
- **`MatteStore`** (`mattes/store.rs`), a cheap clone for the preview, exports and the render cache. It knows from
  memory which files exist (`attach`, `refresh`, `commit`), keeps up to 64 MB of chunks and 32 decoded
  mattes, least recently used first, and raises `generation` when what exists changes. `Exact` reads the
  file in the call; `BestAvailable` answers `Loading`, asks the `matte-loader` thread and wakes the preview when it
  is there. The neighbour chunk is loaded early. A file that is gone or damaged is forgotten, deleted and
  `Missing`; what is in memory stays usable when its file is evicted.
- **The shell** has one `MatteStore` (`AppState.mattes`). `Derived` attaches the open cache folder to it, at the
  start, after Clear cache and when the folder moves, and calls `refresh` after anything else evicted files.

### 6.4 The cutout job (`src-tauri/src/cutout.rs`, ADR-0018)

`Cutouts` compares `needed` of every clip of the whole project with the store, on a worker, after every edit, media
status change, eviction and at most once a second during a job. It pins the files of all needed mattes and sends
`cutout-states-changed` if a state changed. The render cache starts over when mattes came or went, but only once
at the end of a job.

- **The job** has its own lane, one at a time (`busy`), and waits at every frame while something plays, is recorded
  or exported, and shortly after edits. It takes the clip nearest to the playhead, there the missing chunk nearest
  to the frame shown, and makes up to 4 neighbours in one run; then it looks again.
- **One run**: the scene cuts from small pictures, then the frames with a margin on both sides, so that a chunk comes
  out the same wherever a run began. People: every second frame goes through MODNet on up to 6 threads and
  `MatteFilter` fills and steadies the rest. Objects: `ObjectMattes` with SlimSAM, 2 keyframes per second. A photo
  has one matte. Only one of the models is loaded at a time, and none after the job.
- **A finished chunk is stored at once** and stays when the job is cancelled or fails. Before each one the file is
  checked (`media_status::check`): if it changed or is gone the job ends `unavailable` and stores nothing more. A
  chunk that was evicted meanwhile is made once more.
- Another project, Clear cache and quitting cancel the job.
- **Exports** are refused (`cutoutNotReady`) while a visible clip in the exported part lacks a matte; one that
  disappears later fails the export (`cutoutMissing`).
- **Models** come from `ModelStore` in `<app data>/models/cutout`, after consent. Tests and the e2e build use
  `cutout::fake` and need no download. `a_real_film_loses_its_background` (ignored) runs the real ones on a film.
- **Faces** (task 1040, ADR-0020, design `face-retouch.md` §3, §4): the points that retouch effects read are made by the same
  code as a job of their own (`Kind::Faces`, job kind `faceAnalysis`, its own slot). `vision::FaceScanner` runs the embedded
  landmark model on every frame; a table of points per frame (`app_core::faces`) is stored as if it were a
  matte (`MatteSource::faces`). Exports are refused with `facesNotReady`.

## 7. `media://`

`src-tauri/src/protocol.rs`. All routes are `GET` and by **id**, never by path:

| Route | Body | For |
|---|---|---|
| `/poster/<mediaId>?v=<version>` | `image/jpeg` | video, image |
| `/filmstrip/<mediaId>?tile=<n>&v=<version>` | `image/jpeg` | video |
| `/waveform/<mediaId>?v=<version>` | `application/octet-stream` (`CFWF`) | audio, video with audio |
| `/cover/<hash>` | `image/jpeg` | recent-project cover ([04](04-persistence-and-lifecycle.md) §7) |
| `/effect/<id>/preview?v=<version>` | `image/png` | effect package preview strip (task 0530) |
| `/preview/frame?w=<px>&h=<px>` | `application/octet-stream` (8-byte header + RGBA8) | legacy `frames` preview mode ([07](07-preview-and-render.md)) |

```mermaid
sequenceDiagram
  participant Web as WebView
  participant H as media handler (2 threads)
  participant S as project snapshot
  participant P as Previews
  participant W as job pool
  Web->>H: GET /poster/<id>?v=…
  H->>S: find asset by id
  alt unknown id, stale v, product the kind lacks
    H-->>Web: 404
  else cached
    H-->>Web: 200 + bytes (immutable)
  else miss
    H->>P: attach(waiter); first waiter → produce on the pool
    P->>W: generate (interactive)
    W-->>P: bytes
    P-->>H: answer every waiter
    H-->>Web: 200 / 500 / 503
  end
```

- The request queue holds `QUEUE_CAPACITY = 256`; when it is full the answer is `503` at once.
  `HANDLER_THREADS = 2` parse routes and serve cache hits. **No handler thread ever waits for a
  generation**: the responder is handed to `Previews` and called from a pool worker.
- `v` must equal `preview_version(asset)`, otherwise `404`. That makes a `200` genuinely immutable
  and lets it carry `Cache-Control: max-age=31536000, immutable`.
- `preview_version` = first 16 hex of the content hash + `-` + 8 hex FNV-1a of the normalised path.
  Content alone would be wrong: after a relink to the same content at a new place the UI must fetch
  again, because its earlier requests may have failed while the file was offline. The cache itself
  is still keyed by content only.
- Status codes: `200`, `400` (malformed id/tile, missing `v`, bad cover hash), `404` (unknown id,
  stale `v`, a product the kind does not have, a tile out of range), `503` (queue full, file
  unreachable with nothing cached), `500` (generation failed, remembered for the session).
- `/cover-suggestion/<jobId>/<index>` (task 0950) answers from the JPEGs that the last cover search
  keeps in memory, `404` once another one has finished.
- `/effect/<id>/preview` is a route that does not touch the project: `src-tauri` reads the
  bundled `effects/` folder once at start-up into an immutable `app_core::effects::EffectCatalog`
  (`src-tauri/src/effects.rs`, [05](05-ipc-contract.md) §4) and the handler answers from it. A
  package version different from `v` or a package without `preview.png` is `404`; nothing is
  generated on demand (the strips are committed with the packages, design `effects.md` §9.2).

`ui/src/ipc/media.ts` builds the URLs with `convertFileSrc("", "media")`, which knows whether the
platform serves `http://media.localhost/` or `media://localhost/`, and appends `?v=` from
`previewVersion`.

## 8. Sharing, failures and the prefetch job

`src-tauri/src/previews.rs`:

- `attach(key, waiter)` returns `true` for the first waiter; that caller runs `produce` on a pool
  worker. Every later waiter for the same `(hash, product)` gets the same outcome. Two `<img>` tags
  for one poster therefore generate it once.
- A failure other than "file not reachable" (`damaged`, `unsupportedCodec`, a panicking generator)
  is remembered for the session and answered `500` without retrying, so the UI does not loop.
  `fileNotFound`, `accessDenied` and a cancelled generation are `503` and retried next time.
- A generator that finds the file gone calls the `on_missing` observer, which marks the asset
  `offline` at runtime ([§9](#9-media-status)).
- **Prefetch** (`start_prefetch`, stage `generatingPreviews`, `Priority::Background`) runs after an
  import and after an open: all posters, then all waveforms, then all filmstrip tiles that are not
  cached and have not failed. Ids that left the project meanwhile are skipped. The cache is evicted
  at the end.

## 9. Media status

`src-tauri/src/media_status.rs`. Status is **session state**, not model and not file:

| Status | Meaning |
|---|---|
| `online` | reachable and (as far as known) unchanged |
| `offline` | missing, not a file, or the drive/share is unreachable |
| `changed` | the file at the path has other content than when imported or relinked |

- A status belongs to a `(path, content hash)` pair, not to an asset id, so undoing a relink brings
  the old status back with no bookkeeping, and a relink to a new path starts `online`.
- Opening or restoring a project clears all statuses and starts a `checkingMedia` job. The check is
  cheap: `metadata`; missing → `offline`; size or mtime differ → re-hash; same hash → `online`,
  different → `changed`; an unreadable-but-present file stays `online` (unknown is not "changed").
- One status update is applied at the end of the job, bumping `revision` once if anything changed.
- At runtime a preview generator finding the file gone reports `offline` immediately.
- A `changed` or `offline` asset shows a badge in the media panel and the timeline; the fix is relink
  ([§10](#10-relink)) or remove.

## 10. Relink

`src-tauri/src/relink.rs`, stage `probing` for one file and `searchingFolder` for a folder:

**One file** (`relink_media(id, path, allowMismatch)`):

1. probe the file; a different **kind** (a video where an audio asset was) is `kindMismatch` and
   changes nothing;
2. same content hash → relink, keep `info`, mark `online`;
3. different content without `allowMismatch` → `fingerprintMismatch`, nothing changed; the UI asks
   and retries with `allowMismatch = true`, which also replaces `info` with the new probe;
4. the result must validate as a `MediaAsset` (`damaged` otherwise), then one `RelinkMedia` history
   entry is applied once no gesture is open. An asset removed or relinked elsewhere while the probe
   ran is skipped.

**A folder** (`relink_media_folder(folder)`) fixes every missing asset at once:

- files are grouped by size, so only size-matching candidates are ever hashed;
- a candidate whose fingerprint matches is the file; same file name wins over other candidates,
  otherwise path order;
- assets with no match are reported `notFound`; nothing is guessed.

Both report `media-job-report` (one `MediaFileResult` per file, or per missing asset for a folder)
and then `job-finished`; relinking is one undo step.

### 10.1 LUT files (task 0540)

Imported `.cube` LUTs are project references like media (`Project.luts`, `MediaPath` with the
relative form written on save and tried first on open, `media_paths.rs`). `src-tauri/src/luts.rs`
reads and parses them off the main thread (`app_core::lut::parse_cube`; at most 64 MB) when a
project opens or is restored, on `import_lut` and on `relink_lut`, into the session's `LutStore`
that the preview and every export share. A file that is missing or does not parse is left out:
the `adjust` instance renders without it and `LutView.missing` is true; it never fails the load.
`import_lut` reuses a project LUT with the same file (`path_key`); `relink_lut` parses the new
file first, then records an undoable `SetLutPath`. Errors: `fileNotFound`, `io`, `invalidLut`.

## 11. Export encoders

`engine::export` is the export pipeline (tasks 0390 and 0400, [export design](../design/export.md)):
`plan` (pure: output size, frame rate, frame and sample counts in flicks, YouTube bitrate table,
size estimate; the audio-only and still plans), `output` (path rules, the
`<stem>.cutframe-partial.<ext>` name, the overwrite and lock check, free space), `encoders`,
`nv12` (the canvas to BT.709 limited NV12 on the GPU and the 3-slot staging ring), `audio` (AAC-LC,
MP3 or 16-bit PCM from the shared `mix_block`), `mux` (MP4, `+faststart`, colour tags, `hvc1`;
WAV, MP3 and M4A for audio only), `run` (the loop, below, and the audio-only loop, §11.2) and
`still` (§11.3). Encoders:

- **Candidates**, best first, per platform (`candidates`, `cfg`): **Windows** H.264 NVENC, Quick
  Sync, AMF, Media Foundation hardware MFT, Microsoft's Media Foundation software encoder,
  OpenH264; HEVC the first four. **macOS** (ADR-0010 decision 6) H.264 `VideoToolbox`
  (`h264_videotoolbox`, `allow_sw=0`: media engine only), `VideoToolboxSoftware` (the same
  encoder with `require_sw=1`: Apple's software encoder, the fallback where there is no media
  engine, e.g. CI VMs), OpenH264; HEVC `VideoToolbox` only (`hevc_videotoolbox`, Main 8-bit,
  `hvc1` from the muxer). VideoToolbox takes bitrate (`AverageBitRate`) and `maxrate`
  (`DataRateLimits`) from the generic fields, no B-frames (with reordering FFmpeg 7.1's VideoToolbox packets failed the MP4 muxer's pts >= dts check). OpenH264 is
  opt-in (`EncoderKind::is_opt_in`): `EncoderFilter::from_env` leaves it out unless
  `CUTFRAME_ENCODERS` names it (export.md F28), so the app never picks it on its own. Each has a `Full`
  and, where it differs, a `Safe` option set (no B-frames, no multipass, faster preset). Private
  options are set one by one with `av_opt_set` on the unopened context, so an unknown name or value
  is an error; a test sets every one against the linked build. Frames go in as system-memory NV12
  (YUV 4:2:0 planar for OpenH264).
- **Probe**: `ProbeReport::run` initialises COM (multithreaded) and test-encodes each allowed
  candidate at 1280 x 720, 30 fps, 4 Mbps: 8 grey frames, flush, at least one packet. `Full` first,
  then `Safe`. `CUTFRAME_ENCODERS=<keys>` limits the candidates (excluded ones are not tried).
  On the reference laptop (RTX 3070 Ti + Iris Xe) all candidates except AMF pass, in about 2.6 s;
  the Media Foundation hardware MFT found is NVIDIA's.
- **Session cache**: `src-tauri/src/export/probe.rs` runs the probe once per session as a
  dedicated job (`probingEncoders`) on the first `getExportCapabilities` (or `checkExport`),
  caches it in `AppState` and emits `export-capabilities-changed` ([05](05-ipc-contract.md) §4.6).

### 11.1 The export loop (`engine::export::run`)

```mermaid
flowchart LR
  snap["Arc Project snapshot (export rate applied)"] --> render["OfflineRenderer: Exact, GpuCanvas"]
  render --> nv12["Nv12Pass: luma + chroma passes, copy into staging slot n mod 3"]
  nv12 -->|"map_async, oldest first"| copy["copy into a pooled AVFrame (NV12 or I420)"]
  copy -->|"channel, 6 frames"| enc["export-encoder thread: video encoder, pts = n"]
  enc -->|"packets"| mux["Muxer: partial MP4"]
  mix["export-audio thread: AudioEncoder::run_ahead, mix_block + AAC"] -->|"bounded channel"| feed["AudioFeed: blocks up to (k + 1) x F"]
  feed --> mux
  mux -->|"trailer, faststart, rename"| file["target .mp4"]
```

`run_export(gpu, ExportRequest, &dyn ExportObserver)` runs on the dedicated below-normal `export`
thread (`src-tauri/src/export/mod.rs` starts it and implements the observer over the job context):

- **Preparing:** every media file the exported range reaches (`Project::media_in`) must exist (`mediaOffline { media }`), a stale
  partial file of the same target is deleted, free space must be at least 64 MiB, then the
  `OfflineRenderer` (4 readers, up to 8 while a frame shows more videos, 2 hardware, below normal), and per encoder attempt the video
  encoder, the AAC encoder and the muxer on the partial file.
- **Encoding**, frame by frame in order: cancel check, the playback throttle (a frame starts at
  most every 50 ms while `TransportShared::is_playing`), `render_frame`, the NV12 pass into a free
  slot, then every mapped slot is copied into a pooled encoder frame and sent to the encoder
  thread, which sends it to the encoder (EAGAIN drains), muxes its packets, and muxes the audio
  packets up to the frame's end. Free space is re-checked every 2 s.
- **Threads** (pipelined export, export.md §4.2): per encoder attempt a `std::thread::scope` runs
  the `export-encoder` worker (opens the video encoder with its own `ComGuard`, the AAC encoder
  and the muxer; encodes, muxes, writes the trailer; counts `frame_done`) and the `export-audio`
  worker (the AAC encoder moved there: `AudioEncoder::run_ahead` mixes and encodes ahead into a
  bounded channel of block marks and packets; the encoder thread's `AudioFeed` gives the muxer the
  same packets in the same order as `encode_until`/`finish`, so the file is byte-identical). The
  export thread keeps the GPU, the render loop, the read-back and the CPU copy; 6 pooled
  `AVFrame`s circulate between it and the encoder thread. Workers take on the export thread's
  priority; a closed channel tells either side the other stopped, and both are joined (a panic
  becomes `internal`) before the partial file is deleted or renamed.
- **Fallback** (export.md §4.4): an encoder that fails to open, or fails before the first video
  packet was muxed, is closed with the muxer, the partial file is deleted, and the next candidate
  starts again from frame 0 (progress does not go back). After the first packet an encoder error
  is `encoderFailed`; an explicitly chosen encoder never falls back.
- **Finalizing:** drain the ring, flush both encoders, `av_write_trailer` (the faststart rewrite),
  then `rename` over the target, retried for 2 s. Without `overwrite` a target that appeared
  meanwhile is not replaced; then (and when the rename fails) the finished file stays under the
  partial name (`writeFailed` with `keptPath`). Every other failure and the cancel delete it.
- **Errors** map to `ExportErrorKind` (render errors to `mediaOffline`/`decodeFailed`/`gpu`,
  `ENOSPC` and the floor to `diskFull`, other output errors to `writeFailed`).
- **Range** (task 0650, export-extended.md §3): `plan_video_export(project, settings, range)`
  gives `first_frame = floor(start / F)` and `frames = ceil(min(end, D) / F) - first_frame` on the
  export grid; file frame `k` renders timeline frame `first_frame + k` with `pts = k`, and the
  `AudioEncoder` mixes from `origin = plan.start()` (`origin + sample_offset(i x block)`), so the
  whole-timeline export (origin 0) is unchanged. The media check stays timeline-wide.
- **Cover** (task 0650, `engine::export::cover`): with `ExportRequest.cover`, `make_cover` runs
  once in Preparing, before the first encoder candidate: a `Frame` is rendered by the export's
  `OfflineRenderer` (`Rgba8`, output aspect, long side at most 1920, never upscaled), an `Image`
  is decoded upright by `media::previews::upright_picture` (rotation applied, long side at most
  1920; any failure is `coverFailed`). Both become a JPEG with the still settings and a home copy
  at `POSTER_LONG_SIDE` (`ExportSummary.home_cover`). `Muxer::create_with(.., cover)` adds a third
  stream after video and audio (MJPEG, `AV_DISPOSITION_ATTACHED_PIC`), writes its one packet right
  after the header and sets `max_interleave_delta` to 1 s; FFmpeg's `mp4` muxer stores it as
  the iTunes `covr` atom (`moov/udta/meta/ilst`), `+faststart` keeps `moov` first, and the
  import probe skips the attached picture when it picks the video stream.
- **Timing log:** one `info` line per export (`export finished`: frames, elapsed, fps, encoder,
  option set, restarts, ms per frame for render, read-back wait, CPU copy, encoder wait (render
  thread waiting for a pooled frame), encode + mux, frame wait (encoder thread idle), audio wait
  (encoder thread waiting for audio packets), audio (audio thread busy), throttle, and `cover_ms`
  for the whole cover). The stages overlap, so the figures do not add up to the elapsed time.
- **Test seams** (`run_export_with`, `ExportHooks`): a video-encoder opener (fake failing
  encoders), a free-space query, and a byte limit after which the muxer's custom I/O returns
  `ENOSPC` (`MuxOptions::write_limit`, faststart off).

Measured on the reference laptop (release, 60 s, export.md §10 status): 1080p30 with a 1080p
H.264 main track, image overlay and music at 4.7x real time (QSV, iGPU render), 5.2x (NVENC, iGPU
render), 3.0x (OpenH264) and 4.4x (Media Foundation software); a 4K30 HLG HEVC source to 4K H.264
at 2.0x (NVENC) and 1.6x (QSV, iGPU); playback of 60 s 1080p30 on the iGPU while a 1080p export
runs: 0 dropped frames. Pipelined (2026-12-15, 30 s, NVENC, export.md §10.3): 4K HLG 50.1 to
about 52 frames/s, 1080p 133 to about 146 frames/s; with NVENC at `p4` (from `p5`): 4K 70 frames/s,
1080p 172 frames/s. NVENC's own rate and the render stalls at cuts are now the limit.

### 11.2 Audio-only export (`run_audio_export`, task 0400)

The same job, stages, files, cancel, disk floor and sleep prevention as §11.1, without the GPU,
the probe or the renderer, on the dedicated `export` thread (one video or audio export at a
time):

- **Plan:** `plan_audio_export` covers the timeline to the sample (`samples_before(duration)` at
  the project rate, so the last partly covered sample is included), or a range (task 0650) from
  `first_sample = floor(start x rate)` to `samples_before(min(end, D))`, mixed from
  `plan.start()`; WAV size is exact (44-byte
  header + 4 bytes per stereo sample), MP3 and AAC are CBR x 1.02.
- **Encode:** `AudioEncoder::with_codec` mixes block by block with `mix_block` (block = the
  encoder's frame: 1024 for AAC, 1152 for MP3, 1024 for PCM) and encodes stereo at the project
  rate: `pcm_s16le` in `wav`; `libmp3lame` 320 kbps CBR in `mp3` (the Xing/LAME header carries the
  encoder delay and padding, so decoders return the exact length); native `aac` AAC-LC 256 kbps in
  `ipod` (`.m4a`) with `+faststart` (the priming delay is the edit list). Progress: blocks done /
  blocks. Measured on the 0.9 s sine test: WAV and MP3 decode to the exact sample count, M4A within
  one AAC frame (the end padding is not trimmed by FFmpeg's decoder).

### 11.3 Still frame (`engine::export::still`, task 0400)

`run_still_export` renders one frame (`plan_still_export`: the frame that contains the requested
time, clamped to `0..=last frame` like the preview's playhead) with its own `OfflineRenderer`
(`Exact`, `OutputFormat::Rgba8`, the canvas size) and encodes it with FFmpeg: `png` from RGB24
(Paeth prediction) or `mjpeg` from full-range BT.601 `yuvj444p` (JFIF) at a fixed quantiser scale
of 1 (`qmin = qmax = 1`), about libjpeg quality 95. The packet is written to the partial file and
renamed over the target. It is a short job on the pool (`exportPreparing` → `exportEncoding`
with total 1 → `exportFinalizing`) that does not take the export slot, so it may run while a
video or audio export runs. The PNG of a golden scene equals its golden reference within the
golden tolerance (`tests/golden.rs`); a JPEG of the alpha-over-colour scene is 47.7 dB PSNR
against the render.

Finished exports of every target are registered in `src-tauri/src/export/files.rs`
(`ExportedFiles`) for `revealExportedFile` / `openExportedFile` ([05](05-ipc-contract.md) §4.6).

## 12. What is not here yet

The pipeline above is the **implemented** import/preview/relink path. Decode-on-demand for the
preview (reader threads, D3D12VA hardware decode) is part of the render graph and described in
[07](07-preview-and-render.md) §9; the `/preview/frame` route serves its composited frame. Playback
and audio output are described in [07](07-preview-and-render.md); the export loop is §11.1, and
`MediaInfo` is the only decode result stored in the project.

## Links

- [media-import design](../design/media-import.md): import, probing, previews, relink in full
- [ADR-0003 — IPC conventions](../adr/0003-ipc-conventions.md) §9: binary data outside JSON
- [02 — Domain model](02-domain-model.md) §7: `MediaAsset`, `MediaInfo`, `FilmstripLayout`
- [04 — Persistence and lifecycle](04-persistence-and-lifecycle.md): cache folder, recent covers
- [05 — IPC contract](05-ipc-contract.md): media commands, job events
- [diagrams/050 — Media import](diagrams/050-media-import.md),
  [diagrams/060 — media:// request](diagrams/060-media-protocol.md)
