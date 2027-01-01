# Task 1360: Standard themes — light, dark and "same as Windows"

**Tier:** 2 · **Agents:** `frontend`, then `backend` for the window colours · **Depends on:** `1340` and the theme choice (`1ad18b6`), both done
**Spec:** `docs/design/preferences.md` (§6), `docs/architecture/08-ui-architecture.md` (Themes), `docs/feature-catalog.md` (`F0.04`), `AGENTS.md`

## Why

Preferences → General → Theme offers two looks, both dark and both with a character of their own: *Kosmos*
(default) and *Classic (violet)*. The owner also wants the standard choices of other programs (2027-01-01):
a light one, a plain dark one and one that follows the system.

## Features

- [ ] `F0.04` Light and Dark themes, and a System choice that follows the OS

## Scope

### The choice

- The Theme list becomes: *System*, *Light*, *Dark*, *Kosmos*, *Classic (violet)*. Like today it acts at
  once, without Save, and is kept in `localStorage` (`ui.theme.v1`; stored `kosmos` and `classic` stay valid).
- *System* uses Light or Dark from `prefers-color-scheme` and follows a change of the OS setting while the
  app runs, without a restart. Keep the choice (`system`) apart from the theme in effect (`light`): `<html>`
  and the canvas get the one in effect.
- Kosmos stays the default, for new and existing users.

### Light and Dark

- Two new token sets in `index.css`. Neutral greys with one calm accent, flat panels; no backdrop geometry,
  ground gradient, glows or sparks. Dark is a neutral grey, clearly different from Classic.
- "Flat" is asked for by name today: `[data-theme="classic"]` rules in `index.css`, `theme === "classic"` in
  `Backdrop.tsx` and `Logo.tsx`. Make it a property of the theme that the three flat ones share, not a list of
  names repeated in each place.
- The picture stays on near black (`--preview-bg`) in every theme, so that the surround does not change how
  colours are judged and it matches the native preview's letterbox.

### What assumes a dark ground

Light is the first light theme, so look for everything that assumes dark:

- `class="dark"` in `ui/index.html`, `color-scheme: dark` in `index.css` and the `dark:` variants (shadcn
  components in `components/ui/`, `AiClients.tsx`, `PreferencesDialog.tsx`): set them from the theme in effect.
  Native selects, scrollbars and date or number controls follow `color-scheme`.
- Fixed colours in `CurvesGroup.tsx`, `FaceList.tsx`, `MarkersPanel.tsx`, `ClipSection.tsx`,
  `CoverSuggestions.tsx` and `AdjustSection.tsx`: keep those that show a real colour (a clip, a marker, a
  colour channel), turn the rest into tokens.
- The timeline canvas: clip fills and labels, waveforms, volume line and its dark halo, badges, snap line,
  selection, cache strip and ruler must be readable on light tracks and over filmstrips.
- Logo, thumbnails with alpha, text style and effect tiles, toasts, scrims, the crop and mask overlays.

### The window

- The OS title bar and the window background (`backgroundColor` `#0d0d12` in `tauri.conf.json`) follow the
  theme in effect: a light title bar with Light, dark with the other three. With *System*, leave the title
  bar to the OS.
- No dark flash when the app starts in Light, and no white flash in the others. Rust cannot read
  `localStorage`, so check first whether the page can do it early enough; move the preference to the Rust
  settings only if it cannot, and then update `preferences.md` §6.
- Setting the window theme must not feed back into `prefers-color-scheme` in WebView2: switching from Dark
  to System has to show the real OS setting. Same behaviour on macOS, through the same Tauri calls.

## Non-goals

- A theme editor, own accent colours, themes from files, a schedule by time of day.
- A high-contrast theme: accessibility for other audiences is outside the scope in `AGENTS.md`. Light and
  Dark still keep the contrast rule below.
- Changing the look of Kosmos or Classic, or the app and installer icon.

## Done when

- all five choices switch at once, survive a restart, and Kosmos and Classic look the same as before
- with *System*, changing the Windows app mode changes the running app, canvas timeline and title bar included
- text on panels, menus and clips has at least 4.5:1 in Light and Dark, checked by a test over the tokens
- screenshots of the home screen, the editor with a full timeline, preferences, export, a context menu and a
  toast were looked at in Light and Dark, and playback was watched in both
- Vitest covers the store (stored values, unknown value, OS change) and the canvas re-read; the theme test in
  `e2e/specs/08-preferences-locale.spec.ts` also covers Light and System (`page.emulateMedia`)
- new strings in `en.ts` and `pl.ts`; `preferences.md`, `08-ui-architecture.md` and the `F0.04` row updated;
  `pnpm check` and `pnpm e2e` pass
- the macOS part is checked by the manual macOS CI job if Rust code changed, otherwise marked "not manually
  tested"
