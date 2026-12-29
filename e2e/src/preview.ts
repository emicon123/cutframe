/**
 * Preview readback (design `e2e-testing.md` §3): the native preview is a child window outside the
 * webview, so specs read its content from the `/preview/frame` route of the media protocol, which
 * renders the current frame offscreen through the same render graph (ADR-0005). The body is the
 * width and height as little-endian u32, then tightly packed RGBA8 rows; `503` while the preview
 * is not ready.
 *
 * Frames are written as PNG (no dependency: zlib + CRC-32 here) into `results/preview/` and
 * attached to the test. `compareFrames` uses the tolerance of `crates/engine/tests/golden.rs`.
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { deflateSync } from "node:zlib";

import { expect, type Page, type TestInfo } from "@playwright/test";

import { RESULTS_DIR } from "./paths.ts";

export type Frame = { width: number; height: number; rgba: Buffer };

/** Fetches one preview frame of at most `width` x `height` from the page (retries while `503`). */
export async function readPreview(page: Page, width = 320, height = 180, timeoutMs = 15_000): Promise<Frame> {
  let last = "";
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const result = await page.evaluate(
      async ({ w, h }) => {
        const response = await fetch(`http://media.localhost/preview/frame?w=${w}&h=${h}`, {
          cache: "no-store",
        });
        if (!response.ok) return { status: response.status, text: await response.text(), base64: null };
        const bytes = new Uint8Array(await response.arrayBuffer());
        let binary = "";
        for (let i = 0; i < bytes.length; i += 0x8000) {
          binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
        }
        return { status: response.status, text: "", base64: btoa(binary) };
      },
      { w: width, h: height },
    );
    if (result.base64 !== null) {
      const body = Buffer.from(result.base64, "base64");
      const frame = { width: body.readUInt32LE(0), height: body.readUInt32LE(4), rgba: body.subarray(8) };
      if (frame.rgba.length !== frame.width * frame.height * 4) {
        throw new Error(`preview frame ${frame.width}x${frame.height} has ${frame.rgba.length} bytes`);
      }
      return frame;
    }
    last = `${result.status} ${result.text}`;
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  throw new Error(`no preview frame within ${timeoutMs} ms (last answer: ${last})`);
}

/**
 * Reads preview frames until `drawn` holds, for the first read after a clip lands on the timeline:
 * the route answers as soon as the preview is ready, which can be before the decoder has delivered
 * the clip's frame, so that first answer may still be black. Returns the last frame read when
 * `drawn` never holds within `timeoutMs`, so the spec's own assertion reports what it saw.
 */
export async function readDrawnPreview(
  page: Page,
  drawn: (frame: Frame) => boolean = (frame) => litShare(frame) > 0,
  timeoutMs = 10_000,
): Promise<Frame> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const frame = await readPreview(page);
    if (drawn(frame) || Date.now() > deadline) return frame;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

/** The paused preview once a seek or a source change has landed: three reads
 * half a second apart show the same, lit picture. The first two come right after each other and can
 * both still show the frame from before. */
export async function settledPreview(page: Page, lit = 0.1): Promise<Frame> {
  let last = await readPreview(page);
  let same = 0;
  await expect
    .poll(
      async () => {
        const next = await readPreview(page);
        same = litShare(next) > lit && compareFrames(last, next).max === 0 ? same + 1 : 0;
        last = next;
        return same >= 2;
      },
      { message: "a settled preview", intervals: [500], timeout: 20_000 },
    )
    .toBe(true);
  return last;
}

// --- PNG ------------------------------------------------------------------------------------------

const CRC_TABLE = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});

function crc32(data: Buffer): number {
  let c = 0xffffffff;
  for (const byte of data) c = (CRC_TABLE[(c ^ byte) & 0xff] ?? 0) ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function chunk(type: string, data: Buffer): Buffer {
  const head = Buffer.alloc(8);
  head.writeUInt32BE(data.length, 0);
  head.write(type, 4, "ascii");
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), data])), 0);
  return Buffer.concat([head, data, crc]);
}

/** Encodes an RGBA8 frame as PNG (8-bit RGBA, no filtering). */
export function encodePng(frame: Frame): Buffer {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(frame.width, 0);
  ihdr.writeUInt32BE(frame.height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  const stride = frame.width * 4;
  const raw = Buffer.alloc((stride + 1) * frame.height);
  for (let y = 0; y < frame.height; y++) {
    frame.rgba.copy(raw, y * (stride + 1) + 1, y * stride, (y + 1) * stride);
  }
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(raw)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

/** Writes `frame` to `results/preview/<name>.png` and attaches it to the test. */
export async function savePreview(testInfo: TestInfo, name: string, frame: Frame): Promise<string> {
  const dir = join(RESULTS_DIR, "preview");
  mkdirSync(dir, { recursive: true });
  const path = join(dir, `${name}.png`);
  writeFileSync(path, encodePng(frame));
  await testInfo.attach(`preview ${name}`, { path, contentType: "image/png" });
  return path;
}

// --- comparing ------------------------------------------------------------------------------------

/** Largest per-channel difference of a matching frame (golden.rs `MAX_DIFF`). */
export const MAX_DIFF = 2;
/** Share of pixels allowed to differ by more than 1/255 (golden.rs `MAX_OFF_BY_MORE_THAN_ONE`). */
export const MAX_OFF_BY_MORE_THAN_ONE = 0.001;

export type Diff = { max: number; offByMoreThanOne: number; pixels: number; matches: boolean };

/** The golden-frame metric of `crates/engine/tests/golden.rs`; frames of different sizes never match. */
export function compareFrames(reference: Frame, actual: Frame): Diff {
  const pixels = reference.width * reference.height;
  if (reference.width !== actual.width || reference.height !== actual.height) {
    return { max: 255, offByMoreThanOne: pixels, pixels, matches: false };
  }
  let max = 0;
  let off = 0;
  for (let i = 0; i < reference.rgba.length; i += 4) {
    let worst = 0;
    for (let c = 0; c < 4; c++) {
      worst = Math.max(worst, Math.abs((reference.rgba[i + c] ?? 0) - (actual.rgba[i + c] ?? 0)));
    }
    max = Math.max(max, worst);
    if (worst > 1) off++;
  }
  return {
    max,
    offByMoreThanOne: off,
    pixels,
    matches: max <= MAX_DIFF && off <= pixels * MAX_OFF_BY_MORE_THAN_ONE,
  };
}

export function expectFramesMatch(reference: Frame, actual: Frame): void {
  const diff = compareFrames(reference, actual);
  expect(
    diff,
    `frames differ: max ${diff.max}, ${diff.offByMoreThanOne}/${diff.pixels} pixels off by > 1`,
  ).toMatchObject({
    matches: true,
  });
}

/** PSNR in dB over the colour channels; `Infinity` for equal frames. */
export function psnr(reference: Frame, actual: Frame): number {
  if (reference.width !== actual.width || reference.height !== actual.height) {
    throw new Error("psnr: the frames have different sizes");
  }
  let sum = 0;
  for (let i = 0; i < reference.rgba.length; i += 4) {
    for (let c = 0; c < 3; c++) sum += ((reference.rgba[i + c] ?? 0) - (actual.rgba[i + c] ?? 0)) ** 2;
  }
  const mse = sum / (reference.width * reference.height * 3);
  return 10 * Math.log10(255 ** 2 / mse);
}

/**
 * The largest difference between the mean colours of the same block of two frames (16 x 9 blocks).
 * For pictures that went through a lossy copy: sharp edges may differ, but not the picture.
 */
export function worstBlockDifference(a: Frame, b: Frame): number {
  let worst = 0;
  for (let y = 0; y < 9; y++) {
    for (let x = 0; x < 16; x++) {
      const [p, q] = [a, b].map((f) => meanColor(f, x / 16, y / 9, (x + 1) / 16, (y + 1) / 9)) as [Rgb, Rgb];
      worst = Math.max(worst, Math.abs(p.r - q.r), Math.abs(p.g - q.g), Math.abs(p.b - q.b));
    }
  }
  return worst;
}

// --- simple measurements --------------------------------------------------------------------------

export type Rgb = { r: number; g: number; b: number };

/** Mean colour of a rectangle given as fractions (0..1) of the frame. */
export function meanColor(frame: Frame, x0: number, y0: number, x1: number, y1: number): Rgb {
  const [left, right] = [Math.floor(x0 * frame.width), Math.ceil(x1 * frame.width)];
  const [top, bottom] = [Math.floor(y0 * frame.height), Math.ceil(y1 * frame.height)];
  let r = 0;
  let g = 0;
  let b = 0;
  let n = 0;
  for (let y = top; y < bottom; y++) {
    for (let x = left; x < right; x++) {
      const i = (y * frame.width + x) * 4;
      r += frame.rgba[i] ?? 0;
      g += frame.rgba[i + 1] ?? 0;
      b += frame.rgba[i + 2] ?? 0;
      n++;
    }
  }
  return n === 0 ? { r: 0, g: 0, b: 0 } : { r: r / n, g: g / n, b: b / n };
}

/** Share of pixels in the rectangle (fractions of the frame) that are not near-black. */
export function litShare(frame: Frame, x0 = 0, y0 = 0, x1 = 1, y1 = 1, threshold = 24): number {
  let lit = 0;
  let n = 0;
  for (let y = Math.floor(y0 * frame.height); y < Math.ceil(y1 * frame.height); y++) {
    for (let x = Math.floor(x0 * frame.width); x < Math.ceil(x1 * frame.width); x++) {
      const i = (y * frame.width + x) * 4;
      if (Math.max(frame.rgba[i] ?? 0, frame.rgba[i + 1] ?? 0, frame.rgba[i + 2] ?? 0) > threshold) lit++;
      n++;
    }
  }
  return n === 0 ? 0 : lit / n;
}

/** Mean colour of the pixels that are not near-black (`litShare`'s threshold). */
export function meanLitColor(frame: Frame, threshold = 24): Rgb {
  let r = 0;
  let g = 0;
  let b = 0;
  let n = 0;
  for (let i = 0; i < frame.rgba.length; i += 4) {
    const [pr, pg, pb] = [frame.rgba[i] ?? 0, frame.rgba[i + 1] ?? 0, frame.rgba[i + 2] ?? 0];
    if (Math.max(pr, pg, pb) <= threshold) continue;
    r += pr;
    g += pg;
    b += pb;
    n++;
  }
  return n === 0 ? { r: 0, g: 0, b: 0 } : { r: r / n, g: g / n, b: b / n };
}
