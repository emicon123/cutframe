/**
 * Where the e2e build, its inputs and its outputs live (design `e2e-testing.md`, task 0490).
 *
 * The e2e build has its own cargo target folder (`target/e2e/`) and its own Vite output
 * (`target/e2e/ui/`), so it never replaces the `pnpm dev` binary (`target/debug/`), the release
 * build (`target/release/`) or `ui/dist/`.
 */
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

export const E2E_DIR = dirname(dirname(fileURLToPath(import.meta.url)));
export const ROOT = dirname(E2E_DIR);

/** Cargo target folder of the e2e build (`CARGO_TARGET_DIR`). */
export const TARGET_DIR = join(ROOT, "target", "e2e");
/** The `VITE_E2E=1` UI build that the e2e binary embeds. */
export const UI_DIST = join(TARGET_DIR, "ui");
/** Debug profile: compiles in a fraction of the release time; `profile.dev` keeps decoding fast. */
export const APP_EXE = join(TARGET_DIR, "debug", process.platform === "win32" ? "cutframe.exe" : "cutframe");

/** Test results, screenshots, preview readbacks and app logs (git-ignored). */
export const RESULTS_DIR = join(E2E_DIR, "results");
/** The running app of a `pnpm e2e` run: pid, port, folders (see `app.ts`). */
export const APP_STATE_FILE = join(RESULTS_DIR, "app.json");
/** The app of a `pnpm e2e:app` session, for `pnpm e2e:app --stop`. */
export const INTERACTIVE_STATE_FILE = join(RESULTS_DIR, "e2e-app.json");

export const FFMPEG_BIN = join(ROOT, ".ffmpeg", "bin");
export const FFPROBE = join(FFMPEG_BIN, process.platform === "win32" ? "ffprobe.exe" : "ffprobe");
export const FFMPEG = join(FFMPEG_BIN, process.platform === "win32" ? "ffmpeg.exe" : "ffmpeg");

/** Generated, licence-clean media (`crates/engine/tests/fixtures/media/README.md`). */
export const FIXTURES_DIR = join(ROOT, "crates", "engine", "tests", "fixtures", "media");

export const fixture = (name: string): string => join(FIXTURES_DIR, name);
