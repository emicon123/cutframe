# Design: auto enhance and cover suggestions

- **Status:** Implemented (task 0950)
- **Date:** 2026-12-29
- **Features:** F4.04 (auto enhance), F4.21 (smart cover suggestion)
- **Builds on:** `effects.md` §C (auto adjust), `export-extended.md` §3.3 (cover), `face-tracking.md` §5 (YuNet).

## 1. Decisions

- **Heuristics only.** Both features are classical statistics plus the face detector that ships already (ADR-0013). No new
  model, download or licence, so no ADR.
- **One button, not two.** F2.32 had a one-frame auto adjust. Auto enhance replaces its analysis behind the same command
  (`autoAdjust`) and the same button, now called *Auto enhance*.
- **No project change.** The result of auto enhance is ordinary values of the `adjust` package. A suggested cover is a
  time that goes into the export's existing `ExportCover::Frame`. The project schema stays as it is.

## 2. Auto enhance

**Frames** (`engine::render::sample_clip`): the clip alone, without its looks and transform, 256 px wide. One frame per
second, at most 5, spread evenly and away from the ends; one for photos and freeze frames. HDR is tone mapped already.
Frames that are nearly black (95th luma percentile below 0.06: fades) are left out unless all are.

**Faces:** YuNet on the same frames. Skin inside a face box is not measured as a colour cast. Without the detector the
analysis goes on without faces.

**Analysis** (`app_core::adjust::auto`, pure): all pixels of all frames together, each step measured on the result of the
steps before it (`adjust::basic` and the helpers of `adjust::grade` compute what the shader computes; the golden test
`adjust_cpu_oracle` holds them together).

| Step | Parameter | Rule | Limit |
|---|---|---|---|
| 1 | `temperature`, `tint` | Grey world over mid-tones outside faces, weighted by how neutral a pixel is after correction (3 rounds). 85 % of it is taken out, less when few pixels are near-neutral | ±0.3 |
| 2 | `exposure` | Median luma 75 % of the way up to 0.42 (50 % of the way down). The 99th percentile of the brightest channel stays below 0.97 | -0.25..0.5 |
| 3 | `blacks`, `whites` | 0.5 % luma to black, 99.5 % of the brightest channel to white | ±0.8 |
| 4 | `contrast` | Added when the 10-90 % luma range is under 0.5 | 0..0.25 |
| 5 | `brightness` | A mid-tone gamma for what exposure could not do (a bright window behind the subject). Black and white stay | 0..0.4 |
| 6 | `vibrance` | Added when the mean chroma is under 0.22; never on black and white | 0..0.25, with faces 0.12 |

A face's own brightness is no target: people's skin differs, and a rule for it would make somebody look wrong.

**Edit:** unchanged from F2.32: one `autoAdjust` history entry for all listed clips. The user's other adjust values stay;
the eight above are replaced, so pressing it again gives the same result.

## 3. Cover suggestions

**Flow:** export dialog, *Cover: Frame*, *Suggest frames*. The search shows its progress; up to three pictures appear,
best first; *Use* puts the time into the cover. Closing the dialog cancels the search. When every frame is black, empty or
blurred, the dialog says so instead of offering a bad one.

**Job** `coverSuggestion` (`src-tauri/src/cover_suggestion.rs`), stage `choosingCover`:

1. **Frames:** 2 per second of the exported range, at most 60, spread evenly. Frames inside a transition are left out.
2. **Render:** `OfflineRenderer` at 640 px, so titles, looks and crops are what the export shows. A frame whose media is
   offline is passed over; if that is every frame, the job fails with `unavailable`.
3. **Measure** (`vision::cover::look`):
   - *Sharpness:* twice the variance of the luma's second differences, along the axis that has less of it, in the best
     face, else in the sharp tiles of a 6 x 6 grid (a blurred background is fine). For an even picture that is the usual
     Laplacian variance; the smaller axis also catches motion blur, which leaves the detail across the motion.
   - *Blurred:* that variance is under 1.2 % of the area's contrast. The ratio does not depend on the exposure.
   - *Black:* 90 % of the pixels are darker than 24 of 255. *Empty:* luma varies less than 5.
   - *Face:* size (full marks from 35 % of the height), wholly inside, near the middle, detector score.
   - *Light:* median near 0.45, wide range, little burnt out. *Colour:* Hasler and Süsstrunk's colourfulness.
4. **Choose** (`vision::cover::choose`): `0.4 sharpness + 0.35 face + 0.15 light + 0.1 colour`. Sharpness is relative to
   the sharp frames of the video (faces and whole frames apart); under 12 % of it a frame counts as blurred. The three lie a
   quarter of the range apart, closer only when there are not enough good frames.

**IPC:** `suggestCovers(range: ExportRange | null) -> JobId`; `cover-suggestion-report { jobId, covers: { time, hasFace }[] }`
just before `job-finished`. A new search cancels the one before.

**Pictures:** 480 px JPEGs in memory, of the last search only, at `media://cover-suggestion/<jobId>/<index>`. They are not
written to the preview cache: it is keyed by media, and these show the timeline.

## 4. Tests

- `app-core`: dark, flat, backlit, bright, tinted, black-and-white and fading inputs; skin keeps its hue; limits.
- `vision`: scoring and spacing on made-up frames; the committed photo of three faces against blurred, shaken and dark
  copies of it, with the real detector.
- `src-tauri`: the job on a real render (photo between black clips, offline media, a new search, transitions); the route.
- Vitest: the export dialog. E2E: `34-enhance-cover`.

## 5. Limits

- Not tried on real phone footage or measured on the owner's PC.
- One correction for the whole clip. A clip that goes from indoors to outdoors gets the middle of both.
- Closed eyes and odd expressions are not recognised; that would need a landmark model. Three choices are the answer.
