/**
 * Calls `onChange` after `window.devicePixelRatio` changes, e.g. when the window moves to a
 * display with another scale factor. WKWebView (macOS) fires no `resize` event then, because the
 * window's size in points stays the same; WebView2 (Windows) does. Returns the cleanup. Does
 * nothing where `matchMedia` is missing (jsdom).
 */
export function watchDevicePixelRatio(onChange: () => void): () => void {
  if (typeof window.matchMedia !== "function") return () => {};
  let query: MediaQueryList | null = null;
  const listen = () => {
    query = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
    query.addEventListener("change", changed, { once: true });
  };
  const changed = () => {
    listen();
    onChange();
  };
  listen();
  return () => query?.removeEventListener("change", changed);
}
