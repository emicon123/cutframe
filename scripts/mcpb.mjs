#!/usr/bin/env node
// Claude Desktop extension (MCP Bundle, `.mcpb`) for Cutframe's local MCP server (task 1020,
// docs/design/mcp-server.md §10). The bundle carries `cutframe-mcp.exe` (built from crates/mcp):
// a self-contained stdio server that talks to the running Cutframe GUI over the local bridge,
// with no runtime or configuration to install.
//
//   node scripts/mcpb.mjs check [--manifest <file>]
//       Fails unless packaging/mcpb/manifest.json is a valid Cutframe extension manifest whose
//       version matches the workspace version in Cargo.toml (release tag = Cargo version = bundle).
//   node scripts/mcpb.mjs pack --platform windows-x64|macos-arm64 --binary <file> [--out <file.mcpb>]
//       Stages manifest.json + icon.png + server/<binary>, runs the `mcpb` CLI (validate + pack),
//       checks the binary's MCP handshake and version, and writes `<out>.sha256` next to it.
//
// Tests: node --test scripts/mcpb.test.mjs (pnpm test:scripts).

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(join(dirname(fileURLToPath(import.meta.url)), ".."));
const MANIFEST_DIR = join(ROOT, "packaging", "mcpb");
const MANIFEST_PATH = join(MANIFEST_DIR, "manifest.json");
const MCPB_CLI = join(ROOT, "node_modules", "@anthropic-ai", "mcpb", "dist", "cli", "cli.js");

/** The release bundles built from one manifest; each gets its own platform binary name. */
export const PLATFORMS = {
  "windows-x64": { os: "win32", binaryName: "cutframe-mcp.exe", magic: ["4d5a"] },
  "macos-arm64": { os: "darwin", binaryName: "cutframe-mcp", magic: ["cffaedfe", "cafebabe"] },
};

/** The workspace version in Cargo.toml, the single source for tags, installers and the bundle. */
export function workspaceVersion(cargoToml) {
  const match = /^\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m.exec(cargoToml);
  if (!match) throw new Error("Cargo.toml has no [workspace.package] version");
  return match[1];
}

/** `cutframe-<version>-<platform>.mcpb`, the asset name attached to the GitHub release. */
export function artifactName(version, platform) {
  if (!PLATFORMS[platform]) throw new Error(`unknown platform '${platform}'`);
  return `cutframe-${version}-${platform}.mcpb`;
}

/** The manifest with the entry point and compatibility of one platform's bundle. */
export function manifestForPlatform(base, platform) {
  const spec = PLATFORMS[platform];
  if (!spec) throw new Error(`unknown platform '${platform}'`);
  const manifest = structuredClone(base);
  manifest.compatibility = { ...manifest.compatibility, platforms: [spec.os] };
  manifest.server = {
    ...manifest.server,
    entry_point: `server/${spec.binaryName}`,
    mcp_config: { ...manifest.server.mcp_config, command: `\${__dirname}/server/${spec.binaryName}` },
  };
  return manifest;
}

/** Every reason the committed manifest is not a valid Cutframe bundle; empty when it is. */
export function manifestProblems(manifest, version, manifestDir = MANIFEST_DIR) {
  const problems = [];
  if (manifest.manifest_version !== "0.3")
    problems.push(`manifest_version is ${JSON.stringify(manifest.manifest_version)}, expected "0.3"`);
  if (manifest.name !== "cutframe") problems.push(`name is ${JSON.stringify(manifest.name)}, expected "cutframe"`);
  if (manifest.display_name !== "Cutframe")
    problems.push(`display_name is ${JSON.stringify(manifest.display_name)}, expected "Cutframe"`);
  if (manifest.version !== version)
    problems.push(`version is ${JSON.stringify(manifest.version)}, expected workspace version "${version}"`);
  if (typeof manifest.description !== "string" || !manifest.description.trim())
    problems.push("description is empty");
  if (manifest.license !== "GPL-3.0-or-later")
    problems.push(`license is ${JSON.stringify(manifest.license)}, expected "GPL-3.0-or-later"`);
  if (typeof manifest.author?.name !== "string" || !manifest.author.name.trim())
    problems.push("author.name is missing");
  if (manifest.tools_generated !== true)
    problems.push("tools_generated must be true: the tool list comes from the server, not the manifest");
  const server = manifest.server ?? {};
  if (server.type !== "binary") problems.push(`server.type is ${JSON.stringify(server.type)}, expected "binary"`);
  const expectedEntry = manifestForPlatform(manifest, "windows-x64").server;
  if (server.entry_point !== expectedEntry.entry_point)
    problems.push(`server.entry_point is ${JSON.stringify(server.entry_point)}, expected "${expectedEntry.entry_point}"`);
  if (server.mcp_config?.command !== expectedEntry.mcp_config.command)
    problems.push(
      `server.mcp_config.command is ${JSON.stringify(server.mcp_config?.command)}, expected "${expectedEntry.mcp_config.command}"`,
    );
  if (!Array.isArray(server.mcp_config?.args)) problems.push("server.mcp_config.args is not an array");
  if (server.mcp_config?.env === null || typeof server.mcp_config?.env !== "object")
    problems.push("server.mcp_config.env is not an object");
  if (!manifest.compatibility?.platforms?.includes("win32"))
    problems.push('compatibility.platforms does not list "win32"');
  if (manifest.icon !== "icon.png") {
    problems.push(`icon is ${JSON.stringify(manifest.icon)}, expected "icon.png"`);
  } else {
    const iconPath = join(manifestDir, manifest.icon);
    const png = existsSync(iconPath) ? readFileSync(iconPath) : null;
    if (!png) problems.push(`icon file ${iconPath} is missing`);
    else if (!png.subarray(0, 8).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])))
      problems.push(`icon file ${iconPath} is not a PNG`);
  }
  return problems;
}

/** Null when the file header is executable code for `platform`, else the reason it is not. */
export function binaryProblem(platform, headerBytes) {
  const spec = PLATFORMS[platform];
  if (!spec) return `unknown platform '${platform}'`;
  const hex = Buffer.from(headerBytes).subarray(0, 4).toString("hex");
  if (spec.magic.some((magic) => hex.startsWith(magic))) return null;
  return `${platform} binary must start with one of ${spec.magic.join(", ")}, found ${hex || "an empty file"}`;
}

/**
 * Runs the `initialize` + `tools/list` MCP exchange in memory and checks the reply comes from a
 * Cutframe MCP server of `version` that lists tools. Returns the problems (empty when fine).
 */
export function handshakeProblems(stdout, version) {
  const replies = new Map();
  for (const line of stdout.split(/\r?\n/)) {
    if (!line.trim()) continue;
    try {
      const message = JSON.parse(line);
      if (message.id !== undefined) replies.set(message.id, message);
    } catch {
      return [`non-JSON line on stdout: ${line.slice(0, 80)}`];
    }
  }
  const problems = [];
  const init = replies.get(1)?.result;
  if (!init) problems.push("initialize got no result");
  else if (init.serverInfo?.version !== version)
    problems.push(`serverInfo.version is ${JSON.stringify(init.serverInfo?.version)}, expected "${version}"`);
  const tools = replies.get(2)?.result?.tools;
  if (!Array.isArray(tools) || tools.length === 0) problems.push("tools/list returned no tools");
  return problems;
}

function handshakeInput() {
  return [
    JSON.stringify({
      jsonrpc: "2.0",
      id: 1,
      method: "initialize",
      params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "cutframe-pack", version: "1" } },
    }),
    JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }),
    JSON.stringify({ jsonrpc: "2.0", id: 2, method: "tools/list" }),
    "",
  ].join("\n");
}

function runMcpb(args) {
  if (!existsSync(MCPB_CLI)) {
    throw new Error(`the mcpb CLI is missing; run pnpm install (looked for ${MCPB_CLI})`);
  }
  const result = spawnSync(process.execPath, [MCPB_CLI, ...args], { stdio: "inherit" });
  if (result.status !== 0) throw new Error(`mcpb ${args[0]} failed (exit ${result.status ?? result.signal})`);
}

function commandCheck(args) {
  const manifestArg = args.indexOf("--manifest");
  const manifestPath = manifestArg >= 0 ? resolve(args[manifestArg + 1]) : MANIFEST_PATH;
  const version = workspaceVersion(readFileSync(join(ROOT, "Cargo.toml"), "utf8"));
  const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
  const problems = manifestProblems(manifest, version, dirname(manifestPath));
  if (problems.length) {
    console.error(`${manifestPath} is not a valid Cutframe extension manifest:\n  - ${problems.join("\n  - ")}`);
    process.exit(1);
  }
  console.log(`MCPB manifest OK: ${manifest.name} ${manifest.version} (${platformsOf(manifest).join(", ")})`);
}

function platformsOf(manifest) {
  return manifest.compatibility?.platforms ?? [];
}

function commandPack(args) {
  const options = {};
  for (let i = 0; i < args.length; i += 2) {
    const key = args[i];
    if (!["--platform", "--binary", "--out"].includes(key) || args[i + 1] === undefined) {
      throw new Error(`usage: node scripts/mcpb.mjs pack --platform <windows-x64|macos-arm64> --binary <file> [--out <file.mcpb>]`);
    }
    options[key.slice(2)] = args[i + 1];
  }
  const platform = options.platform;
  if (!platform) throw new Error("--platform is required (windows-x64 or macos-arm64)");
  if (!options.binary) throw new Error("--binary is required");
  const spec = PLATFORMS[platform];
  if (!spec) throw new Error(`unknown platform '${platform}'`);

  const version = workspaceVersion(readFileSync(join(ROOT, "Cargo.toml"), "utf8"));
  const base = JSON.parse(readFileSync(MANIFEST_PATH, "utf8"));
  const problems = manifestProblems(base, version);
  if (problems.length) throw new Error(`packaging/mcpb/manifest.json is invalid: ${problems.join("; ")}`);

  const binary = resolve(options.binary);
  if (!existsSync(binary) || !statSync(binary).isFile()) throw new Error(`binary not found: ${binary}`);
  const magicProblem = binaryProblem(platform, readFileSync(binary).subarray(0, 4));
  if (magicProblem) throw new Error(`${binary}: ${magicProblem}`);

  // The binary must be the MCP server of this exact workspace version and answer the handshake.
  const smoke = spawnSync(binary, [], {
    input: handshakeInput(),
    encoding: "utf8",
    timeout: 20_000,
    windowsHide: true,
  });
  if (smoke.error) throw new Error(`cannot run ${binary}: ${smoke.error.message}`);
  const handshake = handshakeProblems(smoke.stdout ?? "", version);
  if (handshake.length)
    throw new Error(`${binary} failed the MCP handshake: ${handshake.join("; ")} (stderr: ${(smoke.stderr ?? "").trim()})`);

  const stage = join(ROOT, "target", "mcpb", platform);
  rmSync(stage, { recursive: true, force: true });
  mkdirSync(join(stage, "server"), { recursive: true });
  const manifest = manifestForPlatform(base, platform);
  writeFileSync(join(stage, "manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
  copyFileSync(join(MANIFEST_DIR, manifest.icon), join(stage, manifest.icon));
  const stagedBinary = join(stage, "server", spec.binaryName);
  copyFileSync(binary, stagedBinary);
  if (platform === "macos-arm64") chmodSync(stagedBinary, 0o755);

  const out = resolve(options.out ?? join(ROOT, "target", "release", "bundle", "mcpb", artifactName(version, platform)));
  mkdirSync(dirname(out), { recursive: true });
  rmSync(out, { force: true });
  runMcpb(["validate", join(stage, "manifest.json")]);
  runMcpb(["pack", stage, out]);

  const bytes = readFileSync(out);
  if (bytes.length === 0) throw new Error(`mcpb pack wrote an empty archive: ${out}`);
  const sha = createHash("sha256").update(bytes).digest("hex");
  writeFileSync(`${out}.sha256`, `${sha}  ${basename(out)}\n`);
  console.log(`Packed ${out} (${bytes.length} bytes)\nSHA-256 ${sha}`);
}

function main() {
  const [command = "", ...rest] = process.argv.slice(2);
  try {
    if (command === "check") commandCheck(rest);
    else if (command === "pack") commandPack(rest);
    else {
      console.error("usage: node scripts/mcpb.mjs <check|pack> [options] (see the header of this file)");
      process.exit(2);
    }
  } catch (error) {
    console.error(`mcpb: ${error instanceof Error ? error.message : String(error)}`);
    process.exit(1);
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
