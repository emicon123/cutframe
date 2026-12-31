# 1340 — "Kosmos, calm" editor theme

**Area:** `ui/` only (frontend agent). No IPC, model, render-graph or project-file change.
**Design reference:** the owner's design canvas, artboard "Edytor – Kosmos, ciszej"
(https://claude.ai/artifact/9Khn1ythCwx7J2sdJNaaBX#artboard-KosmosCalm, private to the owner).
Everything needed is restated below, so the task does not depend on opening it.

## Goal

A more modern look, taken from the logo (split "glass" frame, warm/cool halves) and a
psychedelic album-cover mood (deep cosmic navy, gold filaments, cyan glow, sacred geometry),
toned down for long editing sessions. **The layout and every interaction stay as they are**
(media panel left, preview centre, inspector right, timeline bottom, the same controls in the
same places), so nobody has to relearn the editor. This is a reskin, not a redesign of flows.

Principles:

1. Only three things glow: the Export button, the Play button and the playhead.
2. Large surfaces use the *muted* gold and cyan; the bright gold gradient is for those two
   buttons only. The video picture must stay the most saturated thing on screen.
3. The background is still. No twinkling, no idle animation.
4. Text contrast is at least 4.5:1 everywhere (the darkest grey for text is `#8c9ac4` on the
   panel colour). Keep today's text sizes; do not go below them.
5. Icons stay SVG (lucide), never Unicode glyphs.

## Tokens (`ui/src/index.css`; convert to `oklch` to match the file)

| Token | Value | Use |
|---|---|---|
| app ground | radial gradient `#101c50` (centre, 50% 38%) → `#08103a` 35% → `#04061a` 75% | editor root behind panels |
| `--panel` / `--card` | `rgba(9,14,38,0.84)` ≈ `#0a0f28` | panels, cards |
| `--timeline` | `rgba(6,10,32,0.86)` | timeline panel |
| `--popover` | `#0e1534` | menus, popovers, dialogs |
| `--border` | `rgba(140,170,230,0.12)` | panel borders, dividers |
| `--input` / field bg | `rgba(140,170,230,0.05)`, border `rgba(140,170,230,0.12)` | inputs, selects |
| `--foreground` | `#eaf0ff` | primary text |
| secondary text | `#c8d2f0` | menu items, labels |
| `--muted-foreground` | `#9aa7d0` (section labels), `#8c9ac4` minimum | hints, durations |
| `--primary` (muted gold) | `#d9a04e`; text on dark `#ecc283` / `#f0cf98` | selection, active tab, focus ring |
| primary soft bg | `rgba(217,160,78,0.12)` + inset 1px `rgba(217,160,78,0.35)` | active tab / segment |
| cyan accent | `#67bfd4`; text `#a9dfeb`; soft bg `rgba(103,191,212,0.12)` + inset 1px `0.28` | toggles (snapping, ripple), filter pills, "saved" dot, zoom slider |
| hero gradient | `linear-gradient(115deg,#ffe29a,#ffb43d 45%,#ff8fb8 85%)`, text `#1a0b24`, glow `0 0 22px rgba(255,180,61,0.45)` | **only** Export and Play |
| `--playhead` | line 1.5px `linear-gradient(180deg,#ffc35a,#67bfd4)`, glow `0 0 8px rgba(255,195,90,0.55)` | playhead |
| `--clip-text` | bg `rgba(217,160,78,0.16)`, border `0.45`, label `#f0d3a3` | text clips |
| `--clip-video` | `#1a2a66` / filmstrip divider `#13204f`, border `rgba(120,150,220,0.35)`, label `#dbe5ff` | video clips |
| `--clip-audio` | bg `rgba(103,191,212,0.10)`, border `0.35`, waveform `#67bfd4`, label `#bfe6ef` | audio clips |
| `--clip-caption` | bg `rgba(170,120,200,0.14)`, border `rgba(180,140,210,0.38)`, label `#e4d6f0` | captions (muted violet) |
| `--clip-transition` | bg `rgba(103,191,212,0.14)`, border `0.4` | transitions |
| `--clip-selected` | border 1.5px `#d9a04e` + `0 0 14px rgba(217,160,78,0.3)` | selected clip (single gold frame, no rainbow) |
| `--radius` | panels 14px, controls 8–10px, clips 7–9px | |

Keep `--clip-adjustment`, `--clip-compound`, `--snap-line`, `--cache-*`, `--limiter`,
`--destructive`, `--warning`, `--success` working; re-tune them into the palette (muted,
same lightness family) but keep them distinguishable from each other and from the clips above.
`--preview-bg` stays near black: the native wgpu preview letterboxes in black and the picture
area must not change colour around it.

## Layout chrome

- Panels become floating cards: 8px outer padding round the editor, 8px gaps between
  panels, 14px radius, 1px border. The resize handles live in those 8px gaps (invisible at
  rest, a thin `--border`-coloured line on hover/drag); resizing and collapsing behave exactly
  as today.
- Default panel sizes: media bin about 20%, inspector about 19% (≈320 px and ≈300 px at a
  1600 px window), so the preview gets wider. Existing saved layouts in `localStorage` are
  kept; only the defaults change.
- Left panel tabs (Multimedia, Biblioteka, Napisy, Auto): 52px buttons, icon above label;
  active = primary soft bg + gold text, no glow.
- Inspector tabs and segmented controls: same active style.
- Top bar: logo mark (the split frame from `ui/public/logo.svg`, small), "Cutframe" /
  project name, a cyan dot + "saved" state, menus, undo/redo; Export on the right with the hero
  gradient.
- Preview: thin `--border` frame and a soft dark drop shadow round the picture box, no
  coloured glow. Transport: timecode in a monospace font, current time in `#ecc283`, total in
  muted; Play is a 40px round hero-gradient button.
- Timeline: playhead as above, with a 14px gold downward triangle cap and, at the bottom, thin
  "roots" (small inline SVG: two curves cyan to the left, two gold to the right, ~120×30 px,
  80% opacity). Clip colours per the token table.
- Status bar: unchanged content, muted text, cyan dot for the GPU state.

## Background

- Static ambient gradient on the editor root (table above), plus a cyan horizon glow at the
  bottom: `radial-gradient(ellipse at 50% 100%, rgba(103,191,212,0.18), rgba(103,191,212,0.04) 45%, transparent 70%)`.
- A sacred-geometry SVG behind the panels, centred at 50% / 38%, 1200 px, opacity ~0.32:
  concentric circles (r 560, 530 dotted gold, 500, 440 dashed gold, 400 violet), a
  seven-circle "flower" of r 150, and two overlapping triangles; strokes in `#67bfd4`,
  `#d9a04e`, `#8b6bff` at 0.16–0.35 stroke opacity. It is still; it may rotate very slowly
  (240 s per turn) **only while the preview is playing**, and never under
  `prefers-reduced-motion: reduce`. `pointer-events: none`, `aria-hidden`.
- Eight small static bokeh dots (3–5 px, gold/cyan, opacity 0.35). No animation.
- No `backdrop-filter` on panels (WebView2 repaint cost); panels are simply 84% opaque.

## Fonts

Geist for the UI and Geist Mono for timecodes and numeric fields, bundled through
`@fontsource-variable/geist` and `@fontsource-variable/geist-mono` (OFL, offline; never load
fonts from the network). Polish diacritics must render. If either package is a problem, keep
Inter Variable and say so.

## Out of scope

Light theme, new features, changed copy, Rust changes, any change to the native preview.

## Done when

- [ ] Tokens and chrome as above across the editor, home screen, dialogs, menus, popovers,
      toasts and preferences (they use the tokens, so most follow automatically; check them).
- [ ] No `data-testid` renamed or removed (or the e2e specs updated in the same commit).
- [ ] Any new UI string has its Polish translation in `ui/src/i18n/pl.ts`.
- [ ] Contrast spot-checked: muted text, labels on clips, text on the hero gradient.
- [ ] `pnpm check` passes; `pnpm e2e` passes; screenshots of the editor with real media
      from `%CUTFRAME_TEST_MEDIA%` reviewed.
- [ ] `docs/architecture/08-ui-architecture.md` theme section updated.
