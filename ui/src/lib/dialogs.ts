/**
 * The one place the UI calls `@tauri-apps/plugin-dialog` (ESLint forbids importing it elsewhere).
 * In an e2e build (`VITE_E2E=1`, design `e2e-testing.md` §4) every call first takes the next
 * queued answer from `window.__cutframeE2E.dialogs`, so specs never meet a native dialog; with
 * the queue empty it falls back to the native dialog. In normal builds the queue code is dead and
 * these are plain pass-throughs.
 */
import {
  ask,
  type ConfirmDialogOptions,
  confirm,
  message,
  type MessageDialogOptions,
  type MessageDialogResult,
  open,
  type OpenDialogOptions,
  type OpenDialogReturn,
  save,
  type SaveDialogOptions,
} from "@tauri-apps/plugin-dialog";

/** A queued answer: what the user "picked" in the next dialog of that kind. */
export type DialogAnswer =
  /** A path, several paths (`multiple`), or `null` for Cancel. */
  | { kind: "open"; value: string | string[] | null }
  | { kind: "save"; value: string | null }
  | { kind: "ask"; value: boolean }
  | { kind: "confirm"; value: boolean }
  | { kind: "message"; value: MessageDialogResult };

export type DialogKind = DialogAnswer["kind"];

type AnswerValue = { [A in DialogAnswer as A["kind"]]: A["value"] };

/** A dialog the UI asked for in an e2e build, answered from the queue or not. */
export type DialogRequest = { kind: DialogKind; options: unknown; answered: boolean };

const queue: DialogAnswer[] = [];
const requests: DialogRequest[] = [];

/** The e2e answer queue (`window.__cutframeE2E.dialogs`). Inert outside e2e builds. */
export const dialogQueue = {
  push(...answers: DialogAnswer[]): void {
    queue.push(...answers);
  },
  clear(): void {
    queue.length = 0;
    requests.length = 0;
  },
  /** The answers not taken yet, in order. */
  pending(): DialogAnswer[] {
    return queue.map((answer) => ({ ...answer }));
  },
  /** Every dialog asked for since the last `clear()`, oldest first. */
  requests(): DialogRequest[] {
    return requests.map((request) => ({ ...request }));
  },
};

/**
 * Takes the head of the queue for a `kind` dialog in an e2e build. `undefined`: not an e2e build
 * or the queue is empty (open the native dialog). A head of another kind is a spec error and
 * throws, so the run fails where the flows diverged instead of hanging on a native dialog.
 */
function take<K extends DialogKind>(kind: K, options: unknown): AnswerValue[K] | undefined {
  // Inline, so a normal build folds this to `return undefined` and drops the rest; read per call,
  // so tests can stub the variable.
  if (import.meta.env.VITE_E2E !== "1") return undefined;
  const head = queue[0];
  requests.push({ kind, options, answered: head !== undefined });
  if (head === undefined) return undefined;
  if (head.kind !== kind) {
    throw new Error(`e2e dialog queue: a "${kind}" dialog opened, but the next answer is for "${head.kind}"`);
  }
  queue.shift();
  return head.value as AnswerValue[K];
}

/** A queued open answer in the shape the options ask for (one path or a list). */
function openShape(value: string | string[] | null, multiple: boolean): string | string[] | null {
  if (value === null) return null;
  if (multiple) return Array.isArray(value) ? value : [value];
  return Array.isArray(value) ? (value[0] ?? null) : value;
}

export async function openDialog<T extends OpenDialogOptions>(options?: T): Promise<OpenDialogReturn<T>> {
  const queued = take("open", options);
  if (queued !== undefined) return openShape(queued, options?.multiple === true) as OpenDialogReturn<T>;
  return open(options);
}

export async function saveDialog(options?: SaveDialogOptions): Promise<string | null> {
  const queued = take("save", options);
  return queued !== undefined ? queued : save(options);
}

export async function askDialog(text: string, options?: string | ConfirmDialogOptions): Promise<boolean> {
  const queued = take("ask", { text, options });
  return queued !== undefined ? queued : ask(text, options);
}

export async function confirmDialog(text: string, options?: string | ConfirmDialogOptions): Promise<boolean> {
  const queued = take("confirm", { text, options });
  return queued !== undefined ? queued : confirm(text, options);
}

export async function messageDialog(
  text: string,
  options?: string | MessageDialogOptions,
): Promise<MessageDialogResult> {
  const queued = take("message", { text, options });
  return queued !== undefined ? queued : message(text, options);
}

/**
 * For file dialogs Rust opens itself (`importMediaDialog`): the paths of a queued open answer in
 * an e2e build, `[]` for a queued Cancel, `undefined` when Rust should open its dialog.
 */
export function takeQueuedPaths(options?: unknown): string[] | undefined {
  const queued = take("open", options);
  if (queued === undefined) return undefined;
  return queued === null ? [] : Array.isArray(queued) ? queued : [queued];
}
