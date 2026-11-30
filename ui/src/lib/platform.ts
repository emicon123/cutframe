/**
 * The platform the UI runs on, for the few places where macOS conventions differ from Windows:
 * the shortcut modifier (⌘ instead of Ctrl), shortcut labels (glyphs) and the ⌫ key.
 *
 * Detected once, synchronously, from the WebView's `navigator` (WebView2 on Windows, WKWebView on
 * macOS), so modules that build labels at load time see the right value. ADR-0010 names Tauri's
 * `platform()`, but that needs the `os` plugin and is async; the WebView's own report is enough
 * here because only "macOS or not" matters.
 */
export type Platform = "mac" | "other";

type NavigatorLike = Pick<Navigator, "platform" | "userAgent">;

export function detectPlatform(nav: NavigatorLike): Platform {
  // `navigator.platform` is "MacIntel" on Apple Silicon too; WKWebView has no `userAgentData`.
  const mac = /^Mac/i.test(nav.platform) || /Macintosh|Mac OS X/i.test(nav.userAgent);
  return mac ? "mac" : "other";
}

let current: Platform = typeof navigator === "undefined" ? "other" : detectPlatform(navigator);

export function isMac(): boolean {
  return current === "mac";
}

/** Overrides the detected platform. Tests only: production code never switches platforms. */
export function setPlatform(platform: Platform): void {
  current = platform;
}

type ModifierInput = Pick<KeyboardEvent, "ctrlKey" | "metaKey">;

/**
 * The shortcut modifier ("Mod") is down: ⌘ on macOS, Ctrl elsewhere. Windows also accepts the
 * Windows key, as it always has (most Win+ combinations never reach the page anyway).
 */
export function isModDown(input: ModifierInput, mac = isMac()): boolean {
  return mac ? input.metaKey : input.ctrlKey || input.metaKey;
}

/**
 * A wheel event that zooms (timeline, preview). Ctrl+wheel everywhere; on macOS ⌘+wheel too,
 * the modifier the shortcut labels show there.
 */
export function isZoomWheel(input: ModifierInput, mac = isMac()): boolean {
  return input.ctrlKey || (mac && input.metaKey);
}

/**
 * `KeyboardEvent.key` is a delete key. Mac keyboards label Backspace "delete" (⌫) and have no
 * forward Delete key without fn, so on macOS Backspace deletes too.
 */
export function isDeleteKey(key: string, mac = isMac()): boolean {
  return key === "Delete" || (mac && key === "Backspace");
}
