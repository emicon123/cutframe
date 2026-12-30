// Tests for the Claude Desktop extension bundle (scripts/mcpb.mjs): node --test scripts/mcpb.test.mjs
// Pure functions plus one check that the committed manifest matches Cargo.toml; no build needed.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import {
  artifactName,
  binaryProblem,
  handshakeProblems,
  manifestForPlatform,
  manifestProblems,
  workspaceVersion,
} from "./mcpb.mjs";

const ROOT = resolveRoot();
const CARGO = readFileSync(join(ROOT, "Cargo.toml"), "utf8");
const VERSION = workspaceVersion(CARGO);
const MANIFEST = JSON.parse(readFileSync(join(ROOT, "packaging", "mcpb", "manifest.json"), "utf8"));
const MANIFEST_DIR = join(ROOT, "packaging", "mcpb");

function resolveRoot() {
  return join(dirname(fileURLToPath(import.meta.url)), "..");
}

test("the workspace version is read from Cargo.toml", () => {
  assert.match(VERSION, /^\d+\.\d+\.\d+/);
  const sample = '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "1.2.3"\n\n[dependencies]\nversion = "9.9.9"\n';
  assert.equal(workspaceVersion(sample), "1.2.3");
  assert.throws(() => workspaceVersion("[package]\nversion = \"1.0.0\"\n"), /no \[workspace\.package\] version/);
});

test("the committed manifest is valid and its version matches the workspace", () => {
  assert.match(VERSION, /^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/);
  assert.deepEqual(manifestProblems(MANIFEST, VERSION, MANIFEST_DIR), []);
  // A version bump of Cargo.toml without the manifest fails here and in `pnpm mcpb:check`.
  assert.deepEqual(manifestProblems(MANIFEST, "99.0.0", MANIFEST_DIR), [
    `version is ${JSON.stringify(MANIFEST.version)}, expected workspace version "99.0.0"`,
  ]);
});

test("the manifest must describe the self-contained binary server", () => {
  const broken = structuredClone(MANIFEST);
  broken.server.type = "node";
  broken.server.entry_point = "server/other.exe";
  broken.server.mcp_config.command = "node";
  broken.tools_generated = false;
  broken.license = "MIT";
  broken.icon = "missing.png";
  broken.compatibility.platforms = ["darwin"];
  const problems = manifestProblems(broken, VERSION, MANIFEST_DIR).join("\n");
  assert.match(problems, /server\.type is "node", expected "binary"/);
  assert.match(problems, /server\.entry_point is "server\/other\.exe"/);
  assert.match(problems, /server\.mcp_config\.command is "node"/);
  assert.match(problems, /tools_generated must be true/);
  assert.match(problems, /license is "MIT"/);
  assert.match(problems, /icon is "missing\.png", expected "icon\.png"/);
  assert.match(problems, /compatibility\.platforms does not list "win32"/);
});

test("each platform bundle gets its own entry point and binary name", () => {
  const windows = manifestForPlatform(MANIFEST, "windows-x64");
  assert.deepEqual(windows.compatibility.platforms, ["win32"]);
  assert.equal(windows.server.entry_point, "server/cutframe-mcp.exe");
  assert.equal(windows.server.mcp_config.command, "${__dirname}/server/cutframe-mcp.exe");

  const mac = manifestForPlatform(MANIFEST, "macos-arm64");
  assert.deepEqual(mac.compatibility.platforms, ["darwin"]);
  assert.equal(mac.server.entry_point, "server/cutframe-mcp");
  assert.equal(mac.server.mcp_config.command, "${__dirname}/server/cutframe-mcp");
  // The committed object stays untouched (the Windows manifest is the one checked in).
  assert.equal(MANIFEST.server.entry_point, "server/cutframe-mcp.exe");

  assert.equal(artifactName("0.11.11", "windows-x64"), "cutframe-0.11.11-windows-x64.mcpb");
  assert.equal(artifactName("1.0.0", "macos-arm64"), "cutframe-1.0.0-macos-arm64.mcpb");
  assert.throws(() => artifactName("1.0.0", "linux-x64"), /unknown platform/);
});

test("a binary must match the platform it is packed for", () => {
  const exe = Buffer.from([0x4d, 0x5a, 0x90, 0x00]);
  const macho = Buffer.from([0xcf, 0xfa, 0xed, 0xfe]);
  const universal = Buffer.from([0xca, 0xfe, 0xba, 0xbe]);
  assert.equal(binaryProblem("windows-x64", exe), null);
  assert.match(binaryProblem("windows-x64", macho), /windows-x64 binary must start with one of 4d5a, found cffaedfe/);
  assert.equal(binaryProblem("macos-arm64", macho), null);
  assert.equal(binaryProblem("macos-arm64", universal), null);
  assert.match(binaryProblem("macos-arm64", exe), /macos-arm64 binary must start with one of cffaedfe, cafebabe/);
});

test("the handshake checks the server version and a non-empty tool list", () => {
  const reply = (initVersion, tools) =>
    [
      JSON.stringify({ jsonrpc: "2.0", id: 1, result: { serverInfo: { name: "cutframe-mcp", version: initVersion } } }),
      JSON.stringify({ jsonrpc: "2.0", id: 2, result: { tools } }),
      "",
    ].join("\n");
  assert.deepEqual(handshakeProblems(reply(VERSION, [{ name: "get_project_summary" }]), VERSION), []);
  assert.deepEqual(handshakeProblems(reply("0.0.1", [{ name: "get_project_summary" }]), VERSION), [
    'serverInfo.version is "0.0.1", expected "' + VERSION + '"',
  ]);
  assert.deepEqual(handshakeProblems(reply(VERSION, []), VERSION), ["tools/list returned no tools"]);
  assert.deepEqual(handshakeProblems("Cutframe is not reachable\n", VERSION), [
    "non-JSON line on stdout: Cutframe is not reachable",
  ]);
});
