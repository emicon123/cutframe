// Tests for latest.json (scripts/latest-json.mjs): node --test scripts/latest-json.test.mjs
// Pure functions only: no network, no GitHub token.

import assert from "node:assert/strict";
import { test } from "node:test";

import { assetUrl, buildLatestJson, pickAssets, signatureProblem, validate } from "./latest-json.mjs";

const REPO = "owner/cutframe";
const TAG = "v0.3.0";

/** What `tauri signer sign` writes into a .sig file: base64 of a minisign signature file. */
const sig = (file) =>
  Buffer.from(
    "untrusted comment: signature from tauri secret key\n" +
      "RUTzpo0dPZOWbqbt2bMDlVa6nq6/lxDIbsMh0Ef9n2LJ1mi4V0/sCKPFFpiXUcPuX2qFfxKxPUrA3bCVZNlvh0fJ6hZXyGpxeQo=\n" +
      `trusted comment: timestamp:1764759600\tfile:${file}\n` +
      "4cR/lnZoowmM/ry4V5SURtQ6XuWkS0/UDwZ0ZbzWFkkbcPxkVHmY4Hz2AStMugEHrmrWbtVJRj0BAKzKTyjsBw==\n",
  ).toString("base64");

const NAMES = [
  "Cutframe_0.3.0_x64-setup.exe",
  "Cutframe_0.3.0_x64-setup.exe.sig",
  "Cutframe_0.3.0_aarch64.dmg",
  "Cutframe_0.3.0_aarch64.app.tar.gz",
  "Cutframe_0.3.0_aarch64.app.tar.gz.sig",
];
const SIGNATURES = {
  "Cutframe_0.3.0_x64-setup.exe.sig": `${sig("Cutframe_0.3.0_x64-setup.exe")}\n`,
  "Cutframe_0.3.0_aarch64.app.tar.gz.sig": sig("Cutframe.app.tar.gz"),
};
const build = (over = {}) =>
  buildLatestJson({
    repo: REPO,
    tag: TAG,
    notes: "Faster thumbnails",
    names: NAMES,
    signatures: SIGNATURES,
    date: new Date("2026-12-03T10:20:30.456Z"),
    ...over,
  });

test("latest.json lists both platforms with this tag's assets", () => {
  const latest = build();
  assert.equal(latest.version, "0.3.0");
  assert.equal(latest.notes, "Faster thumbnails");
  assert.equal(latest.pub_date, "2026-12-03T10:20:30Z");
  assert.deepEqual(Object.keys(latest.platforms), [
    "windows-x86_64",
    "windows-x86_64-nsis",
    "darwin-aarch64",
    "darwin-aarch64-app",
  ]);
  const base = `https://github.com/${REPO}/releases/download/${TAG}/`;
  assert.equal(latest.platforms["windows-x86_64"].url, `${base}Cutframe_0.3.0_x64-setup.exe`);
  assert.deepEqual(latest.platforms["windows-x86_64-nsis"], latest.platforms["windows-x86_64"]);
  assert.equal(latest.platforms["darwin-aarch64"].url, `${base}Cutframe_0.3.0_aarch64.app.tar.gz`);
  assert.deepEqual(latest.platforms["darwin-aarch64-app"], latest.platforms["darwin-aarch64"]);
  // The .sig file's trailing newline is not part of the signature.
  assert.equal(latest.platforms["windows-x86_64"].signature, sig("Cutframe_0.3.0_x64-setup.exe"));
  assert.deepEqual(validate(latest, { repo: REPO, tag: TAG }), []);
});

test("the .dmg is required but not part of latest.json", () => {
  assert.throws(() => pickAssets(NAMES.filter((n) => !n.endsWith(".dmg"))), /macosDmg: expected one asset, found none/);
  assert.ok(!JSON.stringify(build()).includes(".dmg"));
});

test("a missing or doubled updater asset fails the write", () => {
  for (const missing of NAMES) {
    assert.throws(() => pickAssets(NAMES.filter((n) => n !== missing)), /expected one asset, found none/, missing);
  }
  assert.throws(
    () => pickAssets([...NAMES, "Cutframe_0.2.0_x64-setup.exe"]),
    /windowsInstaller: expected one asset, found Cutframe_0.3.0_x64-setup.exe, Cutframe_0.2.0_x64-setup.exe/,
  );
  // latest.json itself, the plain .exe or an uploaded .app are ignored.
  assert.doesNotThrow(() => pickAssets([...NAMES, "latest.json", "cutframe.exe"]));
});

test("an empty signature fails the write", () => {
  assert.throws(
    () => build({ signatures: { ...SIGNATURES, "Cutframe_0.3.0_aarch64.app.tar.gz.sig": " \n" } }),
    /signature Cutframe_0.3.0_aarch64.app.tar.gz.sig is empty/,
  );
});

test("asset names are URL-encoded", () => {
  assert.equal(
    assetUrl(REPO, TAG, "Cut frame_0.3.0_x64-setup.exe"),
    `https://github.com/${REPO}/releases/download/${TAG}/Cut%20frame_0.3.0_x64-setup.exe`,
  );
});

test("signatures must be base64 minisign signatures", () => {
  assert.equal(signatureProblem(sig("a")), null);
  assert.equal(signatureProblem(""), "is empty");
  assert.equal(signatureProblem(undefined), "is empty");
  assert.equal(signatureProblem("not base64!"), "is not base64");
  assert.equal(signatureProblem(Buffer.from("hello").toString("base64")), "is not a minisign signature");
});

test("validate names every problem an installed copy would hit", () => {
  const good = build();
  const check = (mutate) => {
    const latest = structuredClone(good);
    mutate(latest);
    return validate(latest, { repo: REPO, tag: TAG }).join("\n");
  };
  assert.match(
    check((l) => delete l.platforms["darwin-aarch64"]),
    /platforms.darwin-aarch64 is missing/,
  );
  assert.match(
    check((l) => delete l.platforms["windows-x86_64-nsis"]),
    /platforms.windows-x86_64-nsis is missing/,
  );
  assert.match(
    check((l) => (l.platforms["darwin-aarch64"].signature = "")),
    /platforms.darwin-aarch64.signature is empty/,
  );
  assert.match(
    check((l) => (l.platforms["windows-x86_64"].url = l.platforms["windows-x86_64"].url.replace(TAG, "v0.2.0"))),
    /windows-x86_64.url .* is not an asset of owner\/cutframe v0.3.0/,
  );
  assert.match(
    check(
      (l) =>
        (l.platforms["windows-x86_64"].url = `https://api.github.com/repos/${REPO}/releases/assets/1`),
    ),
    /is not an asset of/,
  );
  assert.match(
    check((l) => (l.platforms["darwin-aarch64-app"].url = l.platforms["windows-x86_64"].url)),
    /darwin-aarch64-app.url .* does not end with .app.tar.gz/,
  );
  assert.match(
    check((l) => (l.platforms["windows-x86_64"].url = l.platforms["darwin-aarch64"].url)),
    /windows-x86_64.url .* does not end with -setup.exe/,
  );
  assert.match(
    check((l) => (l.version = "0.2.9")),
    /version is "0.2.9", expected "0.3.0"/,
  );
  assert.match(
    check((l) => (l.pub_date = "yesterday")),
    /pub_date "yesterday" is not an RFC 3339 date/,
  );
  assert.match(
    check((l) => delete l.platforms),
    /platforms is missing/,
  );
  assert.deepEqual(validate(null, { repo: REPO, tag: TAG }), ["latest.json is not an object"]);
});
