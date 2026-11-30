import { describe, expect, it } from "vitest";

import { detectPlatform, isDeleteKey, isModDown, isZoomWheel } from "./platform";

const mods = (ctrlKey: boolean, metaKey: boolean) => ({ ctrlKey, metaKey });

describe("detectPlatform", () => {
  it("recognises macOS from WKWebView's navigator", () => {
    const userAgent =
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)";
    expect(detectPlatform({ platform: "MacIntel", userAgent })).toBe("mac");
    expect(detectPlatform({ platform: "", userAgent })).toBe("mac");
  });

  it("treats WebView2 on Windows as not macOS", () => {
    const userAgent =
      "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36 Edg/140.0.0.0";
    expect(detectPlatform({ platform: "Win32", userAgent })).toBe("other");
  });
});

describe("modifiers", () => {
  it("maps Mod to ⌘ on macOS and Ctrl (or the Windows key) elsewhere", () => {
    expect(isModDown(mods(false, true), true)).toBe(true);
    expect(isModDown(mods(true, false), true)).toBe(false);
    expect(isModDown(mods(true, false), false)).toBe(true);
    expect(isModDown(mods(false, true), false)).toBe(true);
    expect(isModDown(mods(false, false), false)).toBe(false);
  });

  it("zooms with Ctrl+wheel everywhere and ⌘+wheel on macOS only", () => {
    expect(isZoomWheel(mods(true, false), false)).toBe(true);
    expect(isZoomWheel(mods(false, true), false)).toBe(false);
    expect(isZoomWheel(mods(true, false), true)).toBe(true);
    expect(isZoomWheel(mods(false, true), true)).toBe(true);
  });

  it("treats Backspace as delete on macOS only", () => {
    expect(isDeleteKey("Delete", false)).toBe(true);
    expect(isDeleteKey("Backspace", false)).toBe(false);
    expect(isDeleteKey("Backspace", true)).toBe(true);
  });
});
