#!/usr/bin/env node
// `pnpm setup:ffmpeg`: provisions the pinned LGPL shared FFmpeg build (scripts/ffmpeg.json) into
// .ffmpeg/ on every supported platform.
//
//   Windows: runs scripts/fetch-ffmpeg.ps1 exactly as `pnpm setup:ffmpeg` always did
//            (powershell -NoProfile -ExecutionPolicy Bypass -File scripts/fetch-ffmpeg.ps1 [args]);
//            arguments are passed through (-Force, -NoUserEnv, -Dir <path>).
//   macOS:   the code below (ADR-0010; entry "macos-arm64" of scripts/ffmpeg.json, chosen by
//            process.arch): download, verify the SHA-256, unpack into .ffmpeg/, run the licence
//            check (scripts/check-ffmpeg-license.mjs), write .ffmpeg/env.sh. Options: --force,
//            --dir <path>.
//
// macOS layout after a successful run (the folder is gitignored):
//     .ffmpeg/bin/       ffmpeg, ffprobe (tools/tests; rpath @executable_path/../lib)
//     .ffmpeg/lib/       libavcodec.61.dylib ... libswscale.8.dylib (install names @rpath/<file>),
//                        the libavcodec.dylib ... dev symlinks the linker resolves, pkgconfig/
//     .ffmpeg/include/   libavcodec/ ... libswscale/ headers
//     .ffmpeg/LICENSE.txt  FFmpeg's LGPL text (+ GPLv3, which LGPLv3 supplements)
//     .ffmpeg/NOTICE.txt   version, source, configure line, statically linked libraries + archive SHA-256
//     .ffmpeg/BUILDINFO.txt  the build's own record (source commit, configure line, dependency pins)
//     .ffmpeg/env.sh     the environment below, for `source .ffmpeg/env.sh`
// src-tauri/tauri.macos.conf.json copies lib/<libs> into Cutframe.app/Contents/Frameworks and the
// two text files to Contents/Resources/licenses/ffmpeg/.
//
// ENVIRONMENT CONTRACT on macOS (the same rusty_ffmpeg variables as on Windows):
//   FFMPEG_DIR          <repo>/.ffmpeg            root of the provisioned build
//   FFMPEG_INCLUDE_DIR  <repo>/.ffmpeg/include    rusty_ffmpeg: headers for bindgen
//   FFMPEG_LIBS_DIR     <repo>/.ffmpeg/lib        rusty_ffmpeg: link search path (the .dylib symlinks)
//   FFMPEG_LINK_MODE    dynamic                   rusty_ffmpeg: link-lib=dylib=avcodec ...
//   PATH                += <repo>/.ffmpeg/bin     ffmpeg/ffprobe for tools and fixtures
// FFMPEG_PKG_CONFIG_PATH and FFMPEG_DLL_PATH are deliberately NOT set (FFMPEG_PKG_CONFIG_PATH would
// take precedence in rusty_ffmpeg and needs pkg-config). LIBCLANG_PATH is normally not needed:
// bindgen finds the Command Line Tools' libclang through xcode-select; set it only for another LLVM
// (bindgen 0.71 needs libclang 20 or older, e.g. Homebrew llvm@20: $(brew --prefix llvm@20)/lib).
// At run time the binaries find the dylibs through rpaths, not DYLD_* variables (System Integrity
// Protection strips those whenever /bin/sh runs, which pnpm does): src-tauri/build.rs and
// crates/engine/build.rs add <FFMPEG_LIBS_DIR or repo/.ffmpeg/lib> to debug builds and tests, and
// @executable_path/../Frameworks to the app.
//
// Where the variables go: GitHub Actions ($GITHUB_ENV, $GITHUB_PATH) when GITHUB_ACTIONS is set;
// otherwise .ffmpeg/env.sh, and the script prints the line to add to ~/.zshrc.

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { appendFileSync, createWriteStream, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { fileURLToPath } from "node:url";

import { checkDirectory, macosPlatform, readPin } from "./check-ffmpeg-license.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

function windows(args) {
  const script = join("scripts", "fetch-ffmpeg.ps1");
  const result = spawnSync("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script, ...args], {
    cwd: ROOT,
    stdio: "inherit",
  });
  if (result.error) throw result.error;
  return result.status ?? 1;
}

function sha256(file) {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

function isProvisioned(dir, pin) {
  const marker = join(dir, ".sha256");
  if (!existsSync(marker) || readFileSync(marker, "utf8").trim() !== pin.sha256) return false;
  return [...pin.libs.map((l) => join("lib", l)), join("include", "libavutil", "avutil.h"), "LICENSE.txt", "NOTICE.txt"].every((f) =>
    existsSync(join(dir, f)),
  );
}

async function download(url, file) {
  console.log(`Downloading ${url}`);
  const response = await fetch(url, { redirect: "follow" });
  if (!response.ok || !response.body) throw new Error(`download failed: HTTP ${response.status} for ${url}`);
  await pipeline(Readable.fromWeb(response.body), createWriteStream(file));
}

async function install(dir, pin) {
  const temp = process.env.RUNNER_TEMP || tmpdir();
  const archive = join(temp, pin.archive);
  const staging = `${dir}.tmp`;

  // A cached archive with the right hash is reused; anything else is downloaded again.
  if (!existsSync(archive) || sha256(archive) !== pin.sha256) await download(pin.url, archive);
  const actual = sha256(archive);
  if (actual !== pin.sha256) {
    rmSync(archive, { force: true });
    throw new Error(`SHA-256 mismatch for ${pin.archive}: expected ${pin.sha256}, got ${actual}. Refusing to use it.`);
  }
  console.log(`SHA-256 verified: ${actual}`);

  rmSync(staging, { recursive: true, force: true });
  mkdirSync(staging, { recursive: true });
  // bsdtar (macOS) reads .tar.xz natively and keeps the dylib symlinks.
  const tar = spawnSync("tar", ["-xJf", archive, "-C", staging], { stdio: "inherit" });
  if (tar.status !== 0) throw new Error(`tar failed to unpack ${archive}`);

  // The archive holds one top-level folder named after the archive.
  const top = readdirSync(staging, { withFileTypes: true }).filter((e) => e.isDirectory());
  if (top.length !== 1) throw new Error(`Unexpected archive layout: ${top.length} top-level folders in ${pin.archive}`);
  const src = join(staging, top[0].name);

  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  for (const item of ["bin", "lib", "include", "LICENSE.txt", "NOTICE.txt", "BUILDINFO.txt"]) {
    if (!existsSync(join(src, item))) throw new Error(`Archive is missing ${item}`);
    renameSync(join(src, item), join(dir, item));
  }
  rmSync(staging, { recursive: true, force: true });
  rmSync(archive, { force: true });

  // The build writes the notice; only the archive itself can add where it was downloaded from.
  const notice = readFileSync(join(dir, "NOTICE.txt"), "utf8").trimEnd();
  writeFileSync(join(dir, "NOTICE.txt"), `${notice}\n\nBinary archive\n  URL:                  ${pin.url}\n  Archive SHA-256:      ${pin.sha256}\n`);
}

async function macos(args) {
  const force = args.includes("--force");
  const d = args.indexOf("--dir");
  const dir = resolve(d >= 0 && args[d + 1] ? args[d + 1] : join(ROOT, ".ffmpeg"));
  const platform = macosPlatform();
  if (platform !== "macos-arm64") {
    console.error(`Cutframe supports Apple Silicon Macs only (ADR-0010); this Mac is ${process.arch}.`);
    return 1;
  }
  const pin = readPin(platform);
  if (!/^[0-9a-f]{64}$/.test(pin.sha256)) {
    console.error(
      `scripts/ffmpeg.json "${platform}" has no SHA-256 yet ("${pin.sha256}"): run .github/workflows/ffmpeg-macos.yml ` +
        `(gh workflow run ffmpeg-macos.yml) and fill in buildTag, archive, url and sha256 from its job summary.`,
    );
    return 1;
  }

  if (force || !isProvisioned(dir, pin)) await install(dir, pin);
  else console.log(`FFmpeg ${pin.version} already provisioned in ${dir}`);

  // Licence gate: runs every time, also on an existing folder.
  const { problems, libraries } = checkDirectory(join(dir, "lib"), pin.libs);
  for (const lib of libraries) console.log(`  ${lib.name.padEnd(28)} ${lib.licences.join(", ") || "?"}`);
  if (problems.length > 0) {
    for (const p of problems) console.error(`ERROR: ${p}`);
    rmSync(dir, { recursive: true, force: true });
    console.error(`The FFmpeg build in scripts/ffmpeg.json failed the licence check; ${dir} was removed.`);
    return 1;
  }
  console.log(`FFmpeg licence check passed: ${libraries.length} LGPL libraries in ${join(dir, "lib")}`);
  // The marker is written only after the hash and the licence check passed.
  writeFileSync(join(dir, ".sha256"), pin.sha256);

  const bin = join(dir, "bin");
  const vars = {
    FFMPEG_DIR: dir,
    FFMPEG_INCLUDE_DIR: join(dir, "include"),
    FFMPEG_LIBS_DIR: join(dir, "lib"),
    FFMPEG_LINK_MODE: "dynamic",
    // whisper.cpp (crate speech, ADR-0011) gets clang optimisation flags: .cargo/config.toml's
    // [env] holds MSVC ones for Windows and never overrides a variable that is already set.
    CMAKE_C_FLAGS_RELEASE: "-O3 -DNDEBUG",
    CMAKE_CXX_FLAGS_RELEASE: "-O3 -DNDEBUG",
    CMAKE_C_FLAGS_RELWITHDEBINFO: "-O2 -g -DNDEBUG",
    CMAKE_CXX_FLAGS_RELWITHDEBINFO: "-O2 -g -DNDEBUG",
  };
  const quote = (v) => `'${v.replaceAll("'", `'\\''`)}'`;
  writeFileSync(
    join(dir, "env.sh"),
    `# Generated by scripts/setup-ffmpeg.mjs: the environment the Rust build (rsmpeg / rusty_ffmpeg) needs.\n` +
      Object.entries(vars)
        .map(([k, v]) => `export ${k}=${quote(v)}\n`)
        .join("") +
      `case ":$PATH:" in *:${quote(bin)}:*) ;; *) export PATH=${quote(bin)}:"$PATH" ;; esac\n`,
  );
  if (process.env.GITHUB_ACTIONS === "true") {
    appendFileSync(process.env.GITHUB_ENV, Object.entries(vars).map(([k, v]) => `${k}=${v}\n`).join(""));
    appendFileSync(process.env.GITHUB_PATH, `${bin}\n`);
  }

  console.log(`\nFFmpeg ${pin.version} (${pin.variant}) ready in ${dir}`);
  for (const [k, v] of Object.entries(vars)) console.log(`  ${k.padEnd(19)}= ${v}`);
  console.log(`  PATH              += ${bin}`);
  if (process.env.GITHUB_ACTIONS !== "true") {
    console.log(`\nLoad it into this shell (and add the line to ~/.zshrc for new terminals):\n  source ${quote(join(dir, "env.sh"))}`);
  }
  return 0;
}

const args = process.argv.slice(2);
let code;
if (process.platform === "win32") code = windows(args);
else if (process.platform === "darwin") {
  try {
    code = await macos(args);
  } catch (error) {
    console.error(`pnpm setup:ffmpeg failed: ${error.message}`);
    code = 1;
  }
}
else {
  console.error(`pnpm setup:ffmpeg supports Windows and macOS only, not ${process.platform} (CLAUDE.md, ADR-0010).`);
  code = 1;
}
process.exit(code);
