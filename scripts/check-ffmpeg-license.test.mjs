// Tests for the macOS FFmpeg licence gate: node --test scripts/check-ffmpeg-license.test.mjs
// They build fake dylibs that embed the same strings a real FFmpeg library does, so they run on any
// platform (also on Windows and in the cloud container) without an FFmpeg build.

import assert from "node:assert/strict";
import { mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { checkDirectory, configureProblems, embeddedInfo, readPin } from "./check-ffmpeg-license.mjs";

const LIBS = [
  "libavcodec.61.dylib",
  "libavdevice.61.dylib",
  "libavfilter.10.dylib",
  "libavformat.61.dylib",
  "libavutil.59.dylib",
  "libswresample.5.dylib",
  "libswscale.8.dylib",
];
const LGPL_CONFIGURE =
  "--prefix=/tmp/out --install-name-dir=@rpath --enable-shared --disable-static --enable-version3 " +
  "--disable-autodetect --enable-pthreads --enable-videotoolbox --enable-audiotoolbox --enable-libdav1d " +
  "--enable-libmp3lame --enable-libopenh264";
const SYMLINKS = process.platform !== "win32";
const GPL_CONFIGURE = `${LGPL_CONFIGURE} --enable-gpl --enable-libx264`;

/** Bytes shaped like a Mach-O dylib: binary noise around NUL-terminated C strings. */
function fakeLibrary(name, licence, configure) {
  const lib = name.match(/^lib([a-z]+)/)[1];
  return Buffer.concat([
    Buffer.from([0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0x00, 0x00, 0x01, 0x00]),
    Buffer.from(`lib${lib} license: ${licence}\0`, "latin1"),
    Buffer.from([0x00, 0x7f, 0x80, 0xff, 0x00]),
    Buffer.from(`${configure}\0`, "latin1"),
    Buffer.from([0x00, 0x01, 0x02]),
  ]);
}

function makeDir({ licence = "LGPL version 3 or later", configure = LGPL_CONFIGURE, omit = [], extra = [] } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "ffmpeg-licence-"));
  for (const name of LIBS.filter((n) => !omit.includes(n))) {
    // Real file under the full version name, install name and dev name as symlinks, as `make install` does.
    const full = name.replace(/\.dylib$/, ".100.100.dylib");
    // Windows needs Developer Mode for symlinks, so there the install name is the real file.
    if (SYMLINKS) {
      writeFileSync(join(dir, full), fakeLibrary(name, licence, configure));
      symlinkSync(full, join(dir, name));
      symlinkSync(full, join(dir, name.replace(/\.\d+\.dylib$/, ".dylib")));
    } else {
      writeFileSync(join(dir, name), fakeLibrary(name, licence, configure));
    }
  }
  for (const [name, bytes] of extra) writeFileSync(join(dir, name), bytes);
  return dir;
}

function withDir(options, fn) {
  const dir = makeDir(options);
  try {
    fn(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("an LGPL build passes", () => {
  withDir({}, (dir) => {
    const { problems, libraries } = checkDirectory(dir, LIBS);
    assert.deepEqual(problems, []);
    assert.equal(libraries.length, LIBS.length, "symlinks are not counted twice");
    assert.ok(libraries.every((l) => l.licences[0] === "LGPL version 3 or later"));
  });
});

test("a GPL configure line fails", () => {
  withDir({ configure: GPL_CONFIGURE }, (dir) => {
    const { problems } = checkDirectory(dir, LIBS);
    assert.ok(problems.some((p) => p.endsWith("configured with --enable-gpl")), problems.join("\n"));
    assert.ok(problems.some((p) => p.endsWith("configured with --enable-libx264")), problems.join("\n"));
  });
});

test("a nonfree configure line fails", () => {
  assert.deepEqual(configureProblems(`${LGPL_CONFIGURE} --enable-nonfree`), ["configured with --enable-nonfree"]);
});

test("a GPL licence string fails", () => {
  withDir({ licence: "GPL version 3 or later" }, (dir) => {
    const { problems } = checkDirectory(dir, LIBS);
    assert.equal(problems.filter((p) => p.includes("expected LGPL")).length, LIBS.length);
  });
});

test("a missing pinned library fails", () => {
  withDir({ omit: ["libswscale.8.dylib"] }, (dir) => {
    assert.deepEqual(checkDirectory(dir, LIBS).problems, ["missing libswscale.8.dylib"]);
  });
});

test("libpostproc and GPL encoder libraries are forbidden", () => {
  const gpl = fakeLibrary("libpostproc.58.dylib", "GPL version 2 or later", GPL_CONFIGURE);
  withDir({ extra: [["libpostproc.58.dylib", gpl], ["libx264.164.dylib", Buffer.from("x")]] }, (dir) => {
    const { problems } = checkDirectory(dir, LIBS);
    assert.ok(problems.includes("forbidden (GPL-only or nonfree) library present: libpostproc.58.dylib"));
    assert.ok(problems.includes("forbidden (GPL-only or nonfree) library present: libx264.164.dylib"));
    assert.ok(problems.includes("libpostproc.58.dylib: configured with --enable-gpl"));
  });
});

test("a library without embedded strings fails", () => {
  withDir({ omit: ["libavutil.59.dylib"], extra: [["libavutil.59.dylib", Buffer.from([0, 1, 2, 3])]] }, (dir) => {
    const { problems } = checkDirectory(dir, LIBS);
    assert.ok(problems.includes("libavutil.59.dylib: no embedded licence string found"));
    assert.ok(problems.includes("libavutil.59.dylib: no embedded configure line found"));
  });
});

test("a missing directory fails", () => {
  assert.equal(checkDirectory(join(tmpdir(), "does-not-exist-ffmpeg-licence")).problems.length, 1);
});

test("embeddedInfo stops strings at NUL", () => {
  const info = embeddedInfo(fakeLibrary("libavutil.59.dylib", "LGPL version 3 or later", LGPL_CONFIGURE));
  assert.deepEqual(info, { licences: ["LGPL version 3 or later"], configure: LGPL_CONFIGURE });
});

test("the pinned macOS library list matches the Windows DLL list", () => {
  const stem = (n) => n.replace(/^lib/, "").replace(/\.dylib$|\.dll$/, "").replace(/[.-]/, "-");
  assert.deepEqual(readPin("macos-arm64").libs.map(stem), readPin("windows-x64").dlls.map(stem));
});
