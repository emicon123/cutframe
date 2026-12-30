/** Shared by the tests of the *Auto* tab. */
import { mockConvertFileSrc } from "@tauri-apps/api/mocks";
import { act } from "@testing-library/react";
import { vi } from "vitest";

import type { IpcError } from "@/bindings";

/** Long enough for a few timer steps in a row: one takes up to 16 ms on Windows. */
export const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 60)));

export const fail = (kind: IpcError["kind"]): never => {
  // Rust's IpcError arrives as a plain object, not an Error.
  // eslint-disable-next-line @typescript-eslint/only-throw-error
  throw { kind, message: kind };
};

/** Frames as timers, and URLs for the pictures. */
export function stubBrowser(): void {
  mockConvertFileSrc("windows");
  vi.stubGlobal("requestAnimationFrame", (run: () => void) => setTimeout(run, 0));
  vi.stubGlobal("cancelAnimationFrame", (id: number) => clearTimeout(id));
}
