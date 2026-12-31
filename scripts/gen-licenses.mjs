#!/usr/bin/env node
// Generates the third-party licence notices shown in the About dialog (task 0140, F0.10).
//
//   pnpm gen:licenses        -> ui/src/generated/licenses.json (gitignored, rebuilt by pnpm dev/build/check)
//   pnpm gen:licenses --out=<file>   -> the same JSON written to <file> instead
//
// Sources (all local, no network beyond what `cargo metadata` needs to fetch crate sources once):
//   - Rust: `cargo metadata --filter-platform <target>` (x86_64-pc-windows-msvc, or on macOS
//     aarch64-apple-darwin, ADR-0010), walked from the `cutframe`
//     binary crate (src-tauri) over normal dependencies only. Dev-dependencies, build-dependencies
//     and proc-macro crates (with whatever only they pull in) are left out: they run at compile
//     time and are not linked into Cutframe.exe. Our own workspace crates are left out too. The
//     Rust standard library, which is linked in, gets one entry of its own.
//   - npm: `pnpm licenses list --json --prod` in ui/ (dependencies, not devDependencies: what Vite
//     bundles into the production build).
//   - FFmpeg: the entry of scripts/ffmpeg.json for this platform (windows-x64, or macos-arm64 on a
//     Mac), plus .ffmpeg/LICENSE.txt and .ffmpeg/NOTICE.txt when provisioned (pnpm setup:ffmpeg);
//     without them the notice is built from ffmpeg.json alone.
//   - Fonts: one entry per family folder in fonts/ (bundled as resources, ADR-0009), licence text
//     from the OFL.txt beside the font files, version from the `head` table of the first font file.
//   - Native (ADR-0011): whisper.cpp and ggml, C/C++ that whisper-rs-sys vendors and links statically
//     into Cutframe.exe, invisible to cargo metadata as packages of their own. Versions and licence
//     text come from the vendored sources in the cargo registry (whisper.cpp/CMakeLists.txt,
//     whisper.cpp/ggml/CMakeLists.txt, whisper.cpp/LICENSE).
//   - Model (ADR-0011): the OpenAI Whisper weights (MIT). Not shipped: the app downloads them on
//     first use from the Hugging Face commit pinned in crates/speech/src/lib.rs (MODEL_REPO_COMMIT),
//     credited all the same. Licence text: scripts/licenses/openai-whisper-LICENSE.txt.
//   - Model (ADR-0013): the YuNet face detector (MIT), embedded by crates/vision. Licence text:
//     crates/vision/models/LICENSE.
//   - Model (ADR-0017): the SigLIP 2 weights and their Gemma tokenizer (Apache-2.0). Not shipped: the
//     app downloads them on first use (src-tauri/src/content_search.rs). SPDX licence text.
//   - Model (ADR-0019): the upscaling network (CC BY 4.0), converted and embedded by crates/engine. Notice:
//     crates/engine/models/upscale/LICENSE.txt.
//   Licence texts come from each package's own LICENSE/COPYING/NOTICE files. A package that ships
//   none falls back to the canonical SPDX text in scripts/licenses/spdx/ (license-list-data v3.27.0).
//
// The script fails (exit 1) when a package has no licence expression, no licence text can be
// found, or a bundled npm package is GPL/AGPL/LGPL-only. Fix by adding an entry to OVERRIDES below
// (after checking the package's real licence), never by weakening the check.
//
// Output schema (schemaVersion 1), consumed by the About dialog:
//   {
//     schemaVersion: 1,
//     ffmpeg: { name, version, branch, variant, buildTag, license, sourceCode, buildScripts,
//               binaryUrl, sha256, dlls: string[], notice, sourceOffer, licenseTextIds: string[] },
//             (on macOS `dlls` lists the bundled dylibs, e.g. libavcodec.62.dylib)
//     packages: [{ ecosystem: "cargo" | "npm" | "rust" | "font" | "native" | "model", name, version, license (SPDX expression),
//                  repository: string | null, homepage: string | null, authors: string[],
//                  licenseTextIds: string[] }],      // sorted by ecosystem, name, version
//     licenseTexts: { [id]: { name, text } }        // deduplicated; id = sha-256 prefix
//   }

import { createHash } from "node:crypto";
import { execSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const SPDX_DIR = join(ROOT, "scripts", "licenses", "spdx");
// `node scripts/gen-licenses.mjs --out=<file>` writes elsewhere (e.g. a scratch file to inspect).
const OUT_ARG = process.argv.find((a) => a.startsWith("--out="));
const OUT = OUT_ARG ? resolve(OUT_ARG.slice("--out=".length)) : join(ROOT, "ui", "src", "generated", "licenses.json");
// The notices describe what ships on the platform this runs on: release builds run on that platform.
const MACOS = process.platform === "darwin";
const TARGET = MACOS ? "aarch64-apple-darwin" : "x86_64-pc-windows-msvc";
const FFMPEG_PLATFORM = MACOS ? "macos-arm64" : "windows-x64";

// Manual licence data for packages whose metadata is missing or wrong. Key: "<ecosystem>:<name>".
// Each entry must cite where the licence was verified.
const OVERRIDES = {};

const COPYLEFT = /^(A|L)?GPL-/;
const LICENSE_FILE = /^(licen[cs]e|copying|copyright|notice|unlicense)([-._].*)?$/i;

function run(cmd, cwd) {
  return execSync(cmd, { cwd, encoding: "utf8", maxBuffer: 512 * 1024 * 1024, stdio: ["ignore", "pipe", "inherit"] });
}

// --- licence texts --------------------------------------------------------------------------------

const texts = new Map(); // id -> { name, text }

function addText(name, raw) {
  const text = raw.replace(/^﻿/, "").replace(/\r\n?/g, "\n").trim();
  if (!text) return null;
  const key = text.replace(/\s+/g, " ").toLowerCase();
  const id = createHash("sha256").update(key).digest("hex").slice(0, 16);
  if (!texts.has(id)) texts.set(id, { name, text });
  return id;
}

const spdxCache = new Map();
function spdxText(id) {
  if (!spdxCache.has(id)) {
    const file = join(SPDX_DIR, `${id}.txt`);
    spdxCache.set(id, existsSync(file) ? addText(id, readFileSync(file, "utf8")) : null);
  }
  return spdxCache.get(id);
}

function licenseFilesIn(dir) {
  if (!dir || !existsSync(dir)) return [];
  return readdirSync(dir)
    .filter((f) => LICENSE_FILE.test(f) && statSync(join(dir, f)).isFile())
    .sort()
    .map((f) => addText(f, readFileSync(join(dir, f), "utf8")))
    .filter(Boolean);
}

/** SPDX ids in an expression, e.g. "(MIT OR Apache-2.0) AND Unicode-3.0" -> [MIT, Apache-2.0, Unicode-3.0]. */
function spdxIds(expr) {
  return expr
    .replace(/[()]/g, " ")
    .split(/\s+(?:OR|AND|WITH)\s+|\s+/)
    .map((s) => s.trim().replace(/\+$/, ""))
    .filter(Boolean);
}

/** Old crates write "MIT/Apache-2.0"; SPDX says "MIT OR Apache-2.0". */
function normalizeExpr(expr) {
  return expr.trim().replace(/\s*\/\s*/g, " OR ");
}

const problems = [];

function finish(pkg, dir, extraFiles = []) {
  const override = OVERRIDES[`${pkg.ecosystem}:${pkg.name}`];
  if (override) Object.assign(pkg, override);
  if (!pkg.license || /^(unknown|unlicensed|see licen[cs]e)/i.test(pkg.license)) {
    problems.push(`${pkg.ecosystem}:${pkg.name}@${pkg.version}: no SPDX licence expression ("${pkg.license}")`);
  }
  const ids = new Set([...extraFiles, ...licenseFilesIn(dir)]);
  if (ids.size === 0 && pkg.license) {
    for (const spdx of spdxIds(pkg.license)) {
      const id = spdxText(spdx);
      if (id) ids.add(id);
    }
  }
  if (ids.size === 0) problems.push(`${pkg.ecosystem}:${pkg.name}@${pkg.version}: no licence text found (${pkg.license})`);
  pkg.licenseTextIds = [...ids];
  return pkg;
}

// --- Rust crates ----------------------------------------------------------------------------------

const linkedCrates = new Map(); // crate name -> cargo metadata package, filled by cargoPackages()

function cargoPackages() {
  const meta = JSON.parse(run(`cargo metadata --format-version 1 --locked --filter-platform ${TARGET}`, ROOT));
  const byId = new Map(meta.packages.map((p) => [p.id, p]));
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const members = new Set(meta.workspace_members);
  const rootId = meta.workspace_members.find((id) => byId.get(id).manifest_path.replace(/\\/g, "/").endsWith("src-tauri/Cargo.toml"));
  if (!rootId) throw new Error("cargo metadata: src-tauri (cutframe) not found among the workspace members");

  const seen = new Set([rootId]);
  const queue = [rootId];
  const out = [];
  while (queue.length) {
    const id = queue.shift();
    for (const dep of nodes.get(id)?.deps ?? []) {
      if (seen.has(dep.pkg)) continue;
      if (!dep.dep_kinds.some((k) => k.kind === null)) continue; // dev/build only
      const p = byId.get(dep.pkg);
      if (p.targets.some((t) => t.kind.includes("proc-macro"))) continue; // compile time only
      seen.add(dep.pkg);
      queue.push(dep.pkg);
      if (members.has(dep.pkg) || p.source === null) continue; // our own crates
      linkedCrates.set(p.name, p);
      const dir = dirname(p.manifest_path);
      const extra = p.license_file ? [addText(p.license_file, readFileSync(join(dir, p.license_file), "utf8"))] : [];
      out.push(
        finish(
          {
            ecosystem: "cargo",
            name: p.name,
            version: p.version,
            license: p.license ? normalizeExpr(p.license) : null,
            repository: p.repository ?? null,
            homepage: p.homepage ?? null,
            authors: p.authors ?? [],
          },
          dir,
          extra.filter(Boolean),
        ),
      );
    }
  }
  return out;
}

function rustStd() {
  const version = run("rustc --version", ROOT).trim().split(/\s+/)[1] ?? "unknown";
  return finish(
    {
      ecosystem: "rust",
      name: "Rust standard library",
      version,
      license: "MIT OR Apache-2.0",
      repository: "https://github.com/rust-lang/rust",
      homepage: "https://www.rust-lang.org",
      authors: ["The Rust Project Developers"],
    },
    null,
  );
}

// --- npm packages ---------------------------------------------------------------------------------

function repoUrl(repo) {
  const url = typeof repo === "string" ? repo : repo?.url;
  if (!url) return null;
  if (/^[\w.-]+\/[\w.-]+$/.test(url)) return `https://github.com/${url}`; // "owner/name" shorthand
  return url.replace(/^git\+/, "").replace(/^git:\/\//, "https://").replace(/^ssh:\/\/git@/, "https://").replace(/\.git$/, "");
}

/** True when some OR alternative of the expression contains no copyleft licence. */
function hasPermissiveChoice(expr) {
  return expr
    .replace(/[()]/g, " ")
    .split(/\s+OR\s+/)
    .some((alt) => !spdxIds(alt).some((id) => COPYLEFT.test(id)));
}

function npmPackages() {
  const list = JSON.parse(run("pnpm licenses list --json --prod", join(ROOT, "ui")));
  const out = [];
  for (const entries of Object.values(list)) {
    for (const e of entries) {
      e.versions.forEach((version, i) => {
        const dir = e.paths[i];
        const pj = dir && existsSync(join(dir, "package.json")) ? JSON.parse(readFileSync(join(dir, "package.json"), "utf8")) : {};
        const author = typeof pj.author === "string" ? pj.author : pj.author?.name;
        const pkg = finish(
          {
            ecosystem: "npm",
            name: e.name,
            version,
            license: typeof e.license === "string" && e.license !== "Unknown" ? normalizeExpr(e.license) : null,
            repository: repoUrl(pj.repository),
            homepage: e.homepage ?? pj.homepage ?? null,
            authors: author ? [author] : [],
          },
          dir,
        );
        if (pkg.license && !hasPermissiveChoice(pkg.license)) {
          problems.push(`npm:${pkg.name}@${version}: copyleft licence ${pkg.license} in the UI bundle`);
        }
        out.push(pkg);
      });
    }
  }
  return out;
}

// --- FFmpeg ---------------------------------------------------------------------------------------

function ffmpeg() {
  const pin = JSON.parse(readFileSync(join(ROOT, "scripts", "ffmpeg.json"), "utf8"))[FFMPEG_PLATFORM];
  const libs = MACOS ? pin.libs : pin.dlls;
  const dir = join(ROOT, ".ffmpeg");
  const noticeFile = join(dir, "NOTICE.txt");
  const licenseFile = join(dir, "LICENSE.txt");
  // Same wording as scripts/fetch-ffmpeg.ps1 (Windows) or .github/workflows/ffmpeg-macos.yml (macOS)
  // writes into NOTICE.txt, minus the configure line, which only the provisioned libraries can tell.
  const notice = existsSync(noticeFile)
    ? readFileSync(noticeFile, "utf8").replace(/\r\n?/g, "\n").trim()
    : `Cutframe uses the FFmpeg libraries (libavcodec, libavdevice, libavfilter, libavformat, libavutil,
libswresample, libswscale), version ${pin.version} (release branch ${pin.branch}), licensed under the
GNU Lesser General Public License version 3 or later (LGPL-3.0-or-later). FFmpeg is a trademark of
Fabrice Bellard, originator of the FFmpeg project. Cutframe is not affiliated with the FFmpeg project.

${
      MACOS
        ? `The libraries are built from unmodified FFmpeg source, dynamically linked, and installed as separate
dylib files in Cutframe.app/Contents/Frameworks (${libs.join(", ")}).
libavcodec contains dav1d (BSD-2-Clause), LAME (LGPL-2.0-or-later) and OpenH264 (BSD-2-Clause),
linked statically; their licence texts are in NOTICE.txt of the build.`
        : `The libraries are unmodified builds, dynamically linked, and installed as separate DLL files next to
Cutframe.exe (${libs.join(", ")}).`
    }
You may replace them with your own build of the same FFmpeg release branch.

Corresponding source code
  FFmpeg source:        ${pin.sourceCode}
  Build scripts:        ${pin.buildScripts}
  Binary archive:       ${pin.url}
  Archive SHA-256:      ${pin.sha256}`;
  const licenseTextIds = [spdxText("LGPL-3.0-or-later")];
  if (existsSync(licenseFile)) licenseTextIds.push(addText("FFmpeg LICENSE.txt", readFileSync(licenseFile, "utf8")));
  return {
    name: "FFmpeg",
    version: pin.version,
    branch: pin.branch,
    variant: pin.variant,
    buildTag: pin.buildTag,
    license: pin.license,
    sourceCode: pin.sourceCode,
    buildScripts: pin.buildScripts,
    binaryUrl: pin.url,
    sha256: pin.sha256,
    dlls: libs,
    notice,
    sourceOffer:
      `The complete corresponding source code of the FFmpeg libraries shipped with this copy of Cutframe ` +
      `(FFmpeg ${pin.version}, built by the scripts at ${pin.buildScripts}) is available at ${pin.sourceCode}. ` +
      `For at least three years after this release, the distributor of this copy of Cutframe will also provide ` +
      `that source on request, for no more than the cost of physically performing the transfer.`,
    licenseTextIds: [...new Set(licenseTextIds.filter(Boolean))],
  };
}

// --- bundled fonts (fonts/<Family>/*.ttf + OFL.txt) ----------------------------------------------

/** fontRevision (16.16 fixed) of the `head` table, e.g. "2.015". */
function fontRevision(file) {
  const b = readFileSync(file);
  for (let i = 0, n = b.readUInt16BE(4); i < n; i++) {
    const rec = 12 + i * 16;
    if (b.toString("latin1", rec, rec + 4) === "head") return (b.readInt32BE(b.readUInt32BE(rec + 8) + 4) / 65536).toFixed(3);
  }
  return "unknown";
}

function fontPackages() {
  const dir = join(ROOT, "fonts");
  if (!existsSync(dir)) return [];
  return readdirSync(dir)
    .filter((f) => statSync(join(dir, f)).isDirectory())
    .sort()
    .map((family) => {
      const files = readdirSync(join(dir, family)).filter((f) => /\.(ttf|otf)$/i.test(f)).sort();
      return finish(
        {
          ecosystem: "font",
          name: family.replace(/([a-z])([A-Z])/g, "$1 $2"), // "NotoSans" -> "Noto Sans"
          version: files.length ? fontRevision(join(dir, family, files[0])) : "unknown",
          license: "OFL-1.1",
          repository: null,
          homepage: null,
          authors: [],
        },
        join(dir, family),
        // OFL.txt carries the family's copyright line, so it is used instead of the SPDX text.
        existsSync(join(dir, family, "OFL.txt"))
          ? [addText(`${family} OFL.txt`, readFileSync(join(dir, family, "OFL.txt"), "utf8"))].filter(Boolean)
          : [],
      );
    });
}

// --- whisper.cpp / ggml (vendored by whisper-rs-sys) and the Whisper model weights ---------------

/** The match of `re` in `file`; records a problem when there is none. */
function grab(file, re, what) {
  const m = existsSync(file) ? readFileSync(file, "utf8").match(re) : null;
  if (!m) problems.push(`${what}: not found in ${file} (did the whisper-rs-sys layout change?)`);
  return m;
}

function nativePackages() {
  const sys = linkedCrates.get("whisper-rs-sys");
  if (!sys) return [];
  const root = join(dirname(sys.manifest_path), "whisper.cpp");
  const licenseFile = join(root, "LICENSE");
  const license = existsSync(licenseFile) ? [addText("whisper.cpp LICENSE", readFileSync(licenseFile, "utf8"))].filter(Boolean) : [];
  if (license.length === 0) problems.push(`whisper.cpp: no LICENSE in ${root}`);
  const whisper = grab(join(root, "CMakeLists.txt"), /project\("whisper\.cpp" VERSION ([\d.]+)\)/, "whisper.cpp version");
  const ggml = grab(
    join(root, "ggml", "CMakeLists.txt"),
    /GGML_VERSION_MAJOR (\d+)\)[\s\S]*?GGML_VERSION_MINOR (\d+)\)[\s\S]*?GGML_VERSION_PATCH (\d+)\)/,
    "ggml version",
  );
  const entry = (name, version, repository) =>
    // ggml's vendored copy ships no LICENSE of its own; whisper.cpp's (MIT, "The ggml authors") covers it.
    finish({ ecosystem: "native", name, version, license: "MIT", repository, homepage: null, authors: ["The ggml authors"] }, null, license);
  return [
    entry("whisper.cpp", whisper ? whisper[1] : "unknown", "https://github.com/ggml-org/whisper.cpp"),
    entry("ggml", ggml ? ggml.slice(1, 4).join(".") : "unknown", "https://github.com/ggml-org/ggml"),
  ];
}

function modelPackages() {
  return [...whisperModel(), ...yunetModel(), ...faceMeshModel(), ...siglipModel(), ...cutoutModels(), ...upscaleModel()];
}

// ADR-0013: the YuNet face detector (MIT), embedded in Cutframe.exe by crates/vision. Version is
// the model file's date tag; licence text is the upstream LICENSE committed beside it.
function yunetModel() {
  if (!linkedCrates.has("tract-onnx")) return [];
  const text = join(ROOT, "crates", "vision", "models", "LICENSE");
  if (!existsSync(text)) problems.push(`YuNet: no LICENSE in crates/vision/models`);
  return [
    finish(
      {
        ecosystem: "model",
        name: "YuNet face detection model (OpenCV Zoo)",
        version: "2026may",
        license: "MIT",
        repository: "https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet",
        homepage: "https://github.com/ShiqiYu/libfacedetection",
        authors: ["Shiqi Yu", "Wei Wu", "Hanyang Peng"],
      },
      null,
      existsSync(text) ? [addText("YuNet LICENSE", readFileSync(text, "utf8"))].filter(Boolean) : [],
    ),
  ];
}

// ADR-0020: the face landmark model, embedded in Cutframe.exe by crates/vision. Apache-2.0 section 4(b) asks to
// say that the file was changed: converted from TensorFlow Lite to ONNX.
function faceMeshModel() {
  if (!linkedCrates.has("tract-onnx")) return [];
  const text = join(ROOT, "crates", "vision", "models", "LICENSE-face-landmarks.txt");
  if (!existsSync(text)) problems.push("face landmarks: no LICENSE-face-landmarks.txt in crates/vision/models");
  return [
    finish(
      {
        ecosystem: "model",
        name: "MediaPipe Face Mesh V2 landmark model (converted to ONNX)",
        version: "float16/1",
        license: "Apache-2.0",
        repository: "https://github.com/google-ai-edge/mediapipe",
        homepage: "https://ai.google.dev/edge/mediapipe/solutions/vision/face_landmarker",
        authors: ["Geng Yan", "Ivan Grishchenko", "Google"],
      },
      null,
      existsSync(text) ? [addText("Face landmarks LICENSE", readFileSync(text, "utf8"))].filter(Boolean) : [],
    ),
  ];
}

function whisperModel() {
  if (!linkedCrates.has("whisper-rs")) return [];
  const lib = join(ROOT, "crates", "speech", "src", "lib.rs");
  const commit = grab(lib, /MODEL_REPO_COMMIT: &str = "([0-9a-f]{40})"/, "speech::MODEL_REPO_COMMIT");
  const text = join(ROOT, "scripts", "licenses", "openai-whisper-LICENSE.txt");
  return [
    finish(
      {
        ecosystem: "model",
        name: "OpenAI Whisper model weights (downloaded on first use)",
        version: commit ? commit[1].slice(0, 7) : "unknown", // the pinned Hugging Face commit
        license: "MIT",
        repository: "https://github.com/openai/whisper",
        homepage: "https://huggingface.co/ggerganov/whisper.cpp",
        authors: ["OpenAI"],
      },
      null,
      existsSync(text) ? [addText("OpenAI Whisper LICENSE", readFileSync(text, "utf8"))].filter(Boolean) : [],
    ),
  ];
}

// ADR-0017: the search model. Downloaded on first use, credited all the same.
function siglipModel() {
  if (!linkedCrates.has("tract-onnx")) return [];
  return [
    finish(
      {
        ecosystem: "model",
        name: "SigLIP 2 model weights and tokenizer (downloaded on first use)",
        version: "base-patch32-256",
        license: "Apache-2.0",
        repository: "https://github.com/google-research/big_vision",
        homepage: "https://huggingface.co/google/siglip2-base-patch32-256",
        authors: ["Google"],
      },
      null,
      [],
    ),
  ];
}

// ADR-0018: the cutout models. Downloaded on first use, credited all the same. Licences read upstream:
// LICENSE of both repositories, and the model cards of the ONNX exports (Xenova/modnet,
// Xenova/slimsam-77-uniform) at the pinned commits.
function cutoutModels() {
  if (!linkedCrates.has("tract-onnx")) return [];
  const model = (name, version, repository, homepage, authors) =>
    finish({ ecosystem: "model", name, version, license: "Apache-2.0", repository, homepage, authors }, null, []);
  return [
    model(
      "MODNet model weights (downloaded on first use)",
      "fa2fa54",
      "https://github.com/ZHKKKe/MODNet",
      "https://huggingface.co/Xenova/modnet",
      ["Zhanghan Ke", "Jiayu Sun", "Kaican Li", "Qiong Yan", "Rynson W.H. Lau"],
    ),
    model(
      "SlimSAM-77-uniform model weights (downloaded on first use)",
      "5850ab4",
      "https://github.com/czg1225/SlimSAM",
      "https://huggingface.co/Xenova/slimsam-77-uniform",
      ["Zigeng Chen", "Gongfan Fang", "Xinyin Ma", "Xinchao Wang"],
    ),
  ];
}

// ADR-0019: the upscaling model, embedded in Cutframe.exe by crates/engine. CC BY 4.0 asks for the author,
// the source, the licence and the change that was made; the notice beside the model has all four.
function upscaleModel() {
  const text = join(ROOT, "crates", "engine", "models", "upscale", "LICENSE.txt");
  if (!existsSync(text)) problems.push("upscaling model: no LICENSE.txt in crates/engine/models/upscale");
  return [
    finish(
      {
        ecosystem: "model",
        name: "2xNomosUni_compact_multijpg_ldl upscaling model (converted to 16-bit floats)",
        version: "65a50da", // the Hugging Face commit
        license: "CC-BY-4.0",
        repository: "https://huggingface.co/Phips/2xNomosUni_compact_multijpg_ldl",
        homepage: null,
        authors: ["Philip Hofmann"],
      },
      null,
      existsSync(text) ? [addText("2xNomosUni_compact_multijpg_ldl notice", readFileSync(text, "utf8"))].filter(Boolean) : [],
    ),
  ];
}

// --- main -----------------------------------------------------------------------------------------

const ffmpegEntry = ffmpeg();
const order = { rust: 0, cargo: 1, native: 2, npm: 3, font: 4, model: 5 };
const cargo = cargoPackages(); // first: fills linkedCrates for nativePackages() and modelPackages()
const packages = [rustStd(), ...cargo, ...nativePackages(), ...npmPackages(), ...fontPackages(), ...modelPackages()].sort(
  (a, b) => order[a.ecosystem] - order[b.ecosystem] || a.name.localeCompare(b.name, "en") || a.version.localeCompare(b.version, "en"),
);

if (problems.length) {
  console.error(`gen-licenses: ${problems.length} problem(s):\n  ${problems.join("\n  ")}`);
  process.exit(1);
}

const used = new Set([...ffmpegEntry.licenseTextIds, ...packages.flatMap((p) => p.licenseTextIds)]);
const licenseTexts = Object.fromEntries([...texts].filter(([id]) => used.has(id)).sort(([a], [b]) => a.localeCompare(b)));

mkdirSync(dirname(OUT), { recursive: true });
writeFileSync(OUT, `${JSON.stringify({ schemaVersion: 1, ffmpeg: ffmpegEntry, packages, licenseTexts })}\n`);

const count = (eco) => packages.filter((p) => p.ecosystem === eco).length;
console.log(
  `gen-licenses: ${count("cargo")} crates, ${count("native")} native libraries, ${count("npm")} npm packages, ${count("font")} fonts, ` +
    `${count("model")} model weights, Rust std, FFmpeg ${ffmpegEntry.version}; ` +
    `${Object.keys(licenseTexts).length} distinct licence texts -> ${relative(ROOT, OUT)} ` +
    `(${Math.round(statSync(OUT).size / 1024)} KiB)`,
);
