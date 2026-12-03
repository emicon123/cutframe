#!/usr/bin/env node
// latest.json for tauri-plugin-updater (docs/updates.md, ADR-0010 decision 9): written once per
// release by .github/workflows/release.yml, after the Windows and the macOS job uploaded their
// assets to the draft release, and checked before the release is published.
//
//   node scripts/latest-json.mjs write <out.json> --repo <owner/name> --tag <vX.Y.Z> --release-id <id>
//       reads the draft release's assets through the GitHub REST API (GH_TOKEN), downloads the two
//       updater signatures and writes latest.json. Release notes come from the NOTES environment
//       variable. Fails unless the release has exactly one of each: *-setup.exe, *-setup.exe.sig,
//       *.app.tar.gz, *.app.tar.gz.sig and *.dmg.
//   node scripts/latest-json.mjs validate <latest.json> --repo <owner/name> --tag <vX.Y.Z>
//       fails unless the file is one that installed copies on both platforms accept (validate()).
//
// The updater looks up `{os}-{arch}-{installer}` first, then `{os}-{arch}` (tauri-plugin-updater
// 2.x, Update::get_urls): Windows NSIS builds ask for windows-x86_64-nsis, macOS app bundles for
// darwin-aarch64-app. Both spellings are written, so every build finds its entry.
// Tests: node --test scripts/latest-json.test.mjs (pnpm test:scripts).

import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

/** Platform keys and the asset each one installs, by suffix of the release asset name. */
export const PLATFORMS = {
  "windows-x86_64": "-setup.exe",
  "windows-x86_64-nsis": "-setup.exe",
  "darwin-aarch64": ".app.tar.gz",
  "darwin-aarch64-app": ".app.tar.gz",
};

/** The release assets latest.json needs, plus the .dmg people install from by hand. */
const REQUIRED = {
  windowsInstaller: (n) => n.endsWith("-setup.exe"),
  windowsSignature: (n) => n.endsWith("-setup.exe.sig"),
  macosUpdate: (n) => n.endsWith(".app.tar.gz"),
  macosSignature: (n) => n.endsWith(".app.tar.gz.sig"),
  macosDmg: (n) => n.endsWith(".dmg"),
};

/** The download URL of a release asset: github.com, not api.github.com (no rate limit). */
export function assetUrl(repo, tag, name) {
  return `https://github.com/${repo}/releases/download/${tag}/${encodeURIComponent(name)}`;
}

/** Picks the release assets latest.json needs; throws unless each one is there exactly once. */
export function pickAssets(names) {
  const picked = {};
  const problems = [];
  for (const [role, matches] of Object.entries(REQUIRED)) {
    const found = names.filter(matches);
    if (found.length === 1) picked[role] = found[0];
    else problems.push(`${role}: expected one asset, found ${found.length ? found.join(", ") : "none"}`);
  }
  if (problems.length) throw new Error(`release assets: ${problems.join("; ")} (assets: ${names.join(", ")})`);
  return picked;
}

/** RFC 3339 without milliseconds, as the Windows-only workflow wrote it. */
function rfc3339(date) {
  return date.toISOString().replace(/\.\d{3}Z$/, "Z");
}

/**
 * Builds latest.json from the release's asset names and the contents of the two `.sig` files.
 * `signatures` maps the signature asset names to their text.
 */
export function buildLatestJson({ repo, tag, notes, names, signatures, date = new Date() }) {
  const assets = pickAssets(names);
  const signatureOf = (name) => {
    const text = signatures[name];
    if (typeof text !== "string" || !text.trim()) throw new Error(`signature ${name} is empty or was not read`);
    return text.trim();
  };
  const windows = {
    signature: signatureOf(assets.windowsSignature),
    url: assetUrl(repo, tag, assets.windowsInstaller),
  };
  const macos = {
    signature: signatureOf(assets.macosSignature),
    url: assetUrl(repo, tag, assets.macosUpdate),
  };
  return {
    version: tag.replace(/^v/, ""),
    notes,
    pub_date: rfc3339(date),
    platforms: {
      "windows-x86_64": windows,
      "windows-x86_64-nsis": windows,
      "darwin-aarch64": macos,
      "darwin-aarch64-app": macos,
    },
  };
}

/** A Tauri updater signature: base64 of a minisign signature file (comment, signature, ...). */
export function signatureProblem(signature) {
  if (typeof signature !== "string" || !signature.trim()) return "is empty";
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(signature.trim())) return "is not base64";
  const text = Buffer.from(signature.trim(), "base64").toString("utf8");
  if (!text.startsWith("untrusted comment:")) return "is not a minisign signature";
  return null;
}

/**
 * Every reason why installed copies of this release would not accept `latest`: an empty list
 * means both platforms find their entry, with a signature and a URL of this tag's asset.
 */
export function validate(latest, { repo, tag }) {
  const problems = [];
  if (latest === null || typeof latest !== "object") return ["latest.json is not an object"];
  const version = tag.replace(/^v/, "");
  if (latest.version !== version) problems.push(`version is ${JSON.stringify(latest.version)}, expected "${version}"`);
  if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$/.test(String(latest.version)))
    problems.push(`version ${JSON.stringify(latest.version)} is not semver`);
  if (typeof latest.notes !== "string") problems.push("notes is not a string");
  if (typeof latest.pub_date !== "string" || Number.isNaN(Date.parse(latest.pub_date)))
    problems.push(`pub_date ${JSON.stringify(latest.pub_date)} is not an RFC 3339 date`);
  const platforms = latest.platforms;
  if (platforms === null || typeof platforms !== "object") return [...problems, "platforms is missing"];
  const prefix = `https://github.com/${repo}/releases/download/${tag}/`;
  for (const [key, suffix] of Object.entries(PLATFORMS)) {
    const entry = platforms[key];
    if (!entry || typeof entry !== "object") {
      problems.push(`platforms.${key} is missing`);
      continue;
    }
    const url = String(entry.url ?? "");
    if (!url.startsWith(prefix)) problems.push(`platforms.${key}.url ${url} is not an asset of ${repo} ${tag}`);
    else if (!decodeURIComponent(url.slice(prefix.length)).endsWith(suffix))
      problems.push(`platforms.${key}.url ${url} does not end with ${suffix}`);
    else if (url.slice(prefix.length).includes("/")) problems.push(`platforms.${key}.url ${url} has a sub-path`);
    const sig = signatureProblem(entry.signature);
    if (sig) problems.push(`platforms.${key}.signature ${sig}`);
  }
  return problems;
}

function options(args) {
  const out = { positional: [] };
  for (let i = 0; i < args.length; i++) {
    if (args[i].startsWith("--")) out[args[i].slice(2)] = args[++i];
    else out.positional.push(args[i]);
  }
  return out;
}

async function github(path, token, accept = "application/vnd.github+json") {
  const response = await fetch(`https://api.github.com${path}`, {
    headers: { Authorization: `Bearer ${token}`, Accept: accept, "X-GitHub-Api-Version": "2022-11-28" },
  });
  if (!response.ok) throw new Error(`GET ${path}: HTTP ${response.status}`);
  return accept === "application/octet-stream" ? response.text() : response.json();
}

async function write(out, { repo, tag, "release-id": releaseId }) {
  const token = process.env.GH_TOKEN;
  if (!token || !repo || !tag || !releaseId) throw new Error("write needs GH_TOKEN, --repo, --tag and --release-id");
  const assets = await github(`/repos/${repo}/releases/${releaseId}/assets?per_page=100`, token);
  const names = assets.map((a) => a.name);
  const picked = pickAssets(names);
  const signatures = {};
  for (const name of [picked.windowsSignature, picked.macosSignature]) {
    const id = assets.find((a) => a.name === name).id;
    signatures[name] = await github(`/repos/${repo}/releases/assets/${id}`, token, "application/octet-stream");
  }
  const latest = buildLatestJson({ repo, tag, notes: process.env.NOTES ?? `Cutframe ${tag}`, names, signatures });
  writeFileSync(out, `${JSON.stringify(latest, null, 2)}\n`);
  console.log(readFileSync(out, "utf8"));
}

export async function main(args) {
  const [command, file] = args;
  const opts = options(args.slice(2));
  try {
    if (command === "write" && file) {
      await write(file, opts);
    } else if (command === "validate" && file && opts.repo && opts.tag) {
      const problems = validate(JSON.parse(readFileSync(file, "utf8")), opts);
      if (problems.length) {
        for (const p of problems) console.error(`::error title=latest.json::${p}`);
        return 1;
      }
      console.log(`latest.json OK: ${Object.keys(PLATFORMS).join(", ")} point at ${opts.repo} ${opts.tag}`);
    } else {
      console.error("usage: latest-json.mjs write <out> --repo <r> --tag <t> --release-id <id>");
      console.error("       latest-json.mjs validate <file> --repo <r> --tag <t>");
      return 2;
    }
    return 0;
  } catch (error) {
    console.error(`::error title=latest.json::${error.message}`);
    return 1;
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) process.exitCode = await main(process.argv.slice(2));
