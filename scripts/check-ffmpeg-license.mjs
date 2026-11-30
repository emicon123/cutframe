#!/usr/bin/env node
// FFmpeg licence gate for macOS: the port of scripts/check-ffmpeg-license.ps1 (same rules) for the
// dylibs of the macOS build (ADR-0010). cargo-deny cannot see FFmpeg, so this is the check for
// CLAUDE.md rule 7 (FFmpeg is LGPL only, dynamically linked, no GPL components).
//
//   node scripts/check-ffmpeg-license.mjs <dir> [--platform macos-arm64]
//
// <dir> holds the FFmpeg dylibs (.ffmpeg/lib, or Cutframe.app/Contents/Frameworks). It reads the
// files directly, so it needs no ffmpeg binary. Every FFmpeg library embeds two strings, checked in
// every library file found:
//   - "lib<name> license: <licence>"  (what avutil_license() etc. return): must start with "LGPL"
//   - the `configure` command line    (what avutil_configuration() returns): must not contain
//     --enable-gpl, --enable-nonfree or a GPL-only/nonfree external library (libx264, ...)
// It also fails if a GPL-only library (libpostproc) or an x264/x265/xvid/fdk-aac library is present,
// and if any library listed for the platform in scripts/ffmpeg.json ("libs") is missing.
//
// Used by scripts/setup-ffmpeg.mjs (pnpm setup:ffmpeg on macOS) and by
// .github/workflows/ffmpeg-macos.yml on the freshly built archive. Tests:
// node --test scripts/check-ffmpeg-license.test.mjs

import { existsSync, lstatSync, readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/** The same list as scripts/check-ffmpeg-license.ps1. */
export const FORBIDDEN_FLAGS = [
  "--enable-gpl",
  "--enable-nonfree",
  "--enable-libx264",
  "--enable-libx265",
  "--enable-libxvid",
  "--enable-libfdk-aac",
  "--enable-libvidstab",
  "--enable-librubberband",
  "--enable-frei0r",
  "--enable-libdavs2",
  "--enable-libxavs2",
  "--enable-avisynth",
];

/** File names of GPL-only or nonfree libraries that must never be present. */
const FORBIDDEN_FILES = [/^libpostproc[.-]/, /x264/, /x265/, /xvid/, /fdk[-_]aac/];

/** An FFmpeg library file: libavcodec.61.dylib, libavcodec.61.19.100.dylib, libpostproc.58.dylib ... */
const LIBRARY = /^lib(av|sw|postproc)[a-z]*(\.\d+)+\.dylib$/;

/** Problems with one configure line (empty when it is LGPL-clean). */
export function configureProblems(configure) {
  const flags = configure.split(/\s+/);
  return FORBIDDEN_FLAGS.filter((flag) => flags.includes(flag)).map((flag) => `configured with ${flag}`);
}

/** The embedded licence strings and configure line of one library's bytes. */
export function embeddedInfo(bytes) {
  const text = Buffer.from(bytes).toString("latin1"); // 1:1 byte to char, so binary data is safe to search
  const licences = [...new Set([...text.matchAll(/lib[a-z]+ license: ([ -~]+)/g)].map((m) => m[1]))];
  const configure = text.match(/--prefix=[ -~]+/)?.[0] ?? null;
  return { licences, configure };
}

/**
 * Checks a directory of FFmpeg dylibs. Returns { problems: string[], libraries: [{ name, licences }] }.
 * `pinnedLibs` are the file names that must be present (scripts/ffmpeg.json "libs").
 */
export function checkDirectory(dir, pinnedLibs = []) {
  const problems = [];
  const libraries = [];
  if (!existsSync(dir) || !statSync(dir).isDirectory()) {
    return { problems: [`FFmpeg library directory not found: ${dir}`], libraries };
  }
  const names = readdirSync(dir).sort();

  // 1. Every pinned library is present (the loader needs all of them).
  for (const name of pinnedLibs) {
    if (!names.includes(name)) problems.push(`missing ${name}`);
  }

  // 2. No GPL-only or nonfree libraries at all (symlinks included: a name alone is enough).
  for (const name of names) {
    if (FORBIDDEN_FILES.some((re) => re.test(name))) problems.push(`forbidden (GPL-only or nonfree) library present: ${name}`);
  }

  // 3. Every FFmpeg library file reports an LGPL licence and an LGPL configure line. Symlinks
  // (libavcodec.dylib -> libavcodec.61.dylib) are skipped so each library is read once.
  const files = names.filter((name) => LIBRARY.test(name) && !lstatSync(join(dir, name)).isSymbolicLink());
  if (files.length === 0) problems.push(`no FFmpeg libraries found in ${dir}`);
  for (const name of files) {
    const { licences, configure } = embeddedInfo(readFileSync(join(dir, name)));
    if (licences.length === 0) problems.push(`${name}: no embedded licence string found`);
    for (const licence of licences) {
      if (!/^LGPL/.test(licence)) problems.push(`${name}: licence is '${licence}', expected LGPL`);
    }
    if (configure === null) problems.push(`${name}: no embedded configure line found`);
    else problems.push(...configureProblems(configure).map((p) => `${name}: ${p}`));
    libraries.push({ name, licences });
  }
  return { problems, libraries };
}

/** The pinned entry for a platform key (macos-arm64, ...) from scripts/ffmpeg.json. */
export function readPin(platform, file = join(ROOT, "scripts", "ffmpeg.json")) {
  const pins = JSON.parse(readFileSync(file, "utf8"));
  const pin = pins[platform];
  if (!pin) throw new Error(`scripts/ffmpeg.json has no "${platform}" entry`);
  return pin;
}

/** The macOS platform key of this machine. */
export function macosPlatform(arch = process.arch) {
  return `macos-${arch === "arm64" ? "arm64" : "x64"}`;
}

function main(argv) {
  const args = [...argv];
  let platform = macosPlatform();
  const i = args.indexOf("--platform");
  if (i >= 0) [, platform] = args.splice(i, 2);
  const dir = args[0];
  if (!dir) {
    console.error("usage: node scripts/check-ffmpeg-license.mjs <dir> [--platform macos-arm64]");
    return 2;
  }
  const { problems, libraries } = checkDirectory(dir, readPin(platform).libs ?? []);
  for (const lib of libraries) console.log(`  ${lib.name.padEnd(28)} ${lib.licences.join(", ") || "?"}`);
  if (problems.length > 0) {
    const ci = process.env.GITHUB_ACTIONS === "true";
    for (const p of problems) console.error(ci ? `::error title=FFmpeg licence check::${p}` : `ERROR: ${p}`);
    console.error(
      `FFmpeg licence check FAILED for ${dir} (${problems.length} problem(s)). Only the pinned LGPL shared build is allowed (CLAUDE.md rule 7).`,
    );
    return 1;
  }
  console.log(`FFmpeg licence check passed: ${libraries.length} LGPL libraries in ${dir}`);
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) process.exit(main(process.argv.slice(2)));
