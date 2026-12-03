import { isDeleteKey, isMac, isModDown } from "@/lib/platform";

import {
  type Action,
  type ActionContext,
  ACTIONS,
  currentActionContext,
  isEnabled,
  type KeyBinding,
} from "./actions";

export type KeyInput = Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey"> & {
  /** The physical key, for bindings with a `code` (⌥ changes `key` on macOS). */
  code?: string;
};

/**
 * `mod` is Ctrl on Windows and ⌘ on macOS (`lib/platform.ts`). On macOS ⌃ never matches: ⌃-keys
 * are text-editing keys there and ⌃⌘F belongs to the native menu (full screen). macOS also maps
 * Backspace (the ⌫ "delete" key) to `Delete` bindings. A binding with `alt` requires Alt; one
 * without it never matches while Alt is held (Alt bypasses snapping while dragging). A binding
 * with a `code` also matches that physical key, whatever character it types.
 */
export function matchesBinding(input: KeyInput, binding: KeyBinding, mac = isMac()): boolean {
  if (mac && input.ctrlKey) return false;
  const key = isDeleteKey(input.key, mac) ? "Delete" : input.key;
  const sameKey =
    binding.key.toLowerCase() === key.toLowerCase() ||
    (binding.code !== undefined && input.code === binding.code);
  return (
    sameKey &&
    Boolean(binding.mod) === isModDown(input, mac) &&
    Boolean(binding.alt) === input.altKey &&
    (binding.shift === "any" || Boolean(binding.shift) === input.shiftKey)
  );
}

/**
 * The registered action whose shortcut matches `input`. A binding with a `when` condition
 * matches only with a `ctx` in which it holds.
 */
export function findShortcut(
  input: KeyInput,
  actions: readonly Action[] = ACTIONS,
  ctx?: ActionContext,
): Action | undefined {
  return actions.find((a) =>
    a.shortcuts?.some(
      (binding) =>
        matchesBinding(input, binding) && (!binding.when || (ctx !== undefined && binding.when(ctx))),
    ),
  );
}

/** Shortcuts are ignored while the user types. */
export function isTextEntry(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target.isContentEditable || target.tagName === "INPUT" || target.tagName === "TEXTAREA";
}

/**
 * Shortcuts are ignored inside an open menu or dialog (focus is trapped there), so Ctrl+Z or
 * Ctrl+N cannot change the project behind a modal prompt.
 */
export function isInOverlay(target: EventTarget | null): boolean {
  return (
    target instanceof Element &&
    target.closest('[role="dialog"], [role="alertdialog"], [role="menu"]') !== null
  );
}

/**
 * Whether `target` is inside a panel with its own keyboard handling (`data-shortcut-scope`, e.g.
 * the media bin). Timeline-scoped shortcuts are ignored there, so the keys follow focus.
 */
export function isInLocalScope(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest("[data-shortcut-scope]") !== null;
}

/**
 * Runs the action of a matching shortcut. Disabled actions only block the WebView default. An
 * event something else already handled (`defaultPrevented`) is left alone.
 *
 * macOS: the native menu (src-tauri) has Undo, Redo, Cut, Copy, Paste and Select All items on
 * ⌘Z, ⇧⌘Z, ⌘X, ⌘C, ⌘V and ⌘A. WKWebView gives the keydown to the page first and passes it to the
 * menu only when the page did not `preventDefault()` it. So `preventDefault()` here is also what
 * keeps the menu item from firing a second time: an editor shortcut that runs (or is matched but
 * disabled) consumes the key, while one that is ignored in a text field leaves it alone, and the
 * menu item then does the native text undo, copy, paste or select-all in that field. ⌘Q, ⌘W,
 * ⌘H, ⌥⌘H, ⌘M and ⌃⌘F are not bound here at all: the native menu owns them.
 */
export function handleShortcut(event: KeyboardEvent, actions: readonly Action[] = ACTIONS): void {
  // Already handled, e.g. Escape cancelling a drag (ipc/gesture.ts): it must not also deselect.
  if (event.defaultPrevented) return;
  const ctx = currentActionContext();
  const action = findShortcut(event, actions, ctx);
  if (!action) return;
  const ignored =
    isTextEntry(event.target) ||
    isInOverlay(event.target) ||
    (action.scope === "timeline" && isInLocalScope(event.target));
  if (ignored && !action.blockDefault) return;
  event.preventDefault();
  if (!ignored && isEnabled(action, ctx)) action.run();
}

export function installShortcuts(): () => void {
  const onKeyDown = (event: KeyboardEvent) => handleShortcut(event);
  window.addEventListener("keydown", onKeyDown);
  return () => window.removeEventListener("keydown", onKeyDown);
}
