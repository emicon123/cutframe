# Task 1250: Stylised shader looks (cartoon, comic, sketch)

**Tier:** 2 · **Agents:** `backend`, `frontend` · **Depends on:** `0570` (effects library), `0500` (effects-as-data design)
**Coordinate with:** `1040` (face retouch / body reshape), `1060` (AI style transfer), `1200` (short-form profiles)
**Spec:** `docs/feature-catalog.md` (`F2.115`; `F4.10` neural style transfer stays open), `docs/design/effects.md`, `effects/` manifests, ADR-0008, `AGENTS.md`

## Why

A cartoon/anime/comic style look is a staple of short-form trends, and the effects library has 19
packages but no stylised whole-picture looks. The effect system is data-only (`effect.json` +
`shader.wgsl`), so procedural cel-shading, halftone and pencil-sketch looks can ship locally with no
model, no download, no licence risk and identical preview/export. Neural style transfer/anime GAN
(F4.10) remains a separate model task, not a prerequisite.

## Features

- [ ] `F2.115` Stylised shader look effects: cartoon/cel-shading, comic halftone and pencil sketch
  as procedural effect packages with manifest parameters (keyframable where meaningful), library
  previews and golden frames.

## Scope

### Backend

- Add 3 effect packages under `effects/<id>/`:
  - `cartoon` (cel-shading: edge/ink strength, colour posterisation levels, smoothing and/or edge
    threshold, maybe line colour) — deterministic, no external textures;
  - `comic-halftone` (comic print look: halftone dots / screen pattern with dot size/frequency, ink
    and paper colours or intensity, contrast);
  - `pencil-sketch` (luminance/edge sketch on paper grain using the existing deterministic hash
    helpers, stroke/threshold/paper parameters).
  Use the existing effect pass/uniform conventions and parameter types; ensure WGSL stays in the
  shared render graph and preview/export parity holds. No new crate dependency unless justified.
- Manifest metadata: ids, categories (add a new localised `stylise` category only if needed),
  EN/PL names/descriptions/tags, `params` ranges/defaults, preview strips from the existing
  `effect_previews` generator (commit `preview.png`).
- Tests: golden frames per package and changed parameters, time/static checks as appropriate,
  catalog/manifest validation, performance sanity on 1080p30 (Iris Xe/WARP if available; report
  numbers, no frame-drop regression worse than existing heavy effects); run `pnpm check`.
- Update `docs/feature-catalog.md` F2.115 to `done` with evidence; note F4.10 remains model-based.

### Frontend

- Library Effects tab shows the packages with localised names/categories/tags and animated previews
  (mostly automatic from manifest; add category label/order and translations if `stylise` is new).
- Applying to a clip or as an effect segment, stacking/reordering, inspector params and keyframe
  diamonds work through the existing generic effect UI; verify with Vitest/component tests if any
  category/i18n mapping changes and extend `12-effects.spec.ts` if practical.
- PL/EN strings complete; no special UI needed beyond generic effects.

## Non-goals

- No neural style transfer, anime GAN, model download or cloud service (`F4.10` stays `?`).
- No face-aware cartoon (no landmarks; separate face retouch task `1040`), no licensed filter packs or LUTs.
- No new effect-system feature (masks/regions already exist; temporal stabilization/flicker
  suppression is out of scope unless the look flickers badly on phone footage — then document it).

## Done when

- `cartoon`, `comic-halftone` and `pencil-sketch` appear in the Library with previews, apply to
  clips and adjustment/effect segments, their parameters are editable/keyframable and preview =
  export in golden frames and an export check.
- Looks are visibly useful on real phone footage (manual check in `pnpm dev` on Windows, one
  portrait/shaky clip) and performance is measured/recorded.
- Tests/goldens/manifest validation pass; PL/EN complete; `pnpm check` passes; no new dependency
  without justification; catalog F2.115 updated with evidence and `AGENTS.md` architecture rules
  hold (effects are data, shared render graph, no paid/licensed assets).
