import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type FrameRateNotice, type IpcError, mockCommands, type ProjectSettings } from "@/bindings";
import { projectState } from "@/features/inspector/testProject";
import { Toaster } from "@/features/notifications/Toaster";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";
import { TOAST_DURATION_MS, useToastStore } from "@/stores/toastStore";

import { frameRateToasts, showFrameRateNotice } from "./frameRateNotice";

const fps = (num: number) => ({ num, den: 1 });
const state = projectState([]);
const notice: FrameRateNotice = {
  project: state.project.id,
  projectRate: fps(30),
  matched: false,
  footageRate: fps(25),
};

const sent: ProjectSettings[] = [];

beforeEach(() => {
  sent.length = 0;
  mockCommands({
    setProjectSettings: ({ settings }) => {
      sent.push(settings);
      return null;
    },
  });
  useToastStore.setState({ toasts: [] });
  useProjectStore.setState({ state });
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  useProjectStore.setState({ state: null });
  useToastStore.setState({ toasts: [] });
});

const show = () => {
  render(<Toaster />);
  act(() => showFrameRateNotice(notice));
};
const press = async (name: string) => {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
    await Promise.resolve();
  });
};

describe("frameRateToasts", () => {
  it("says which rate the project took", () => {
    expect(frameRateToasts({ ...notice, projectRate: fps(25), matched: true, footageRate: null })).toEqual([
      { tone: "info", text: t.frameRate.matched("25 fps") },
    ]);
  });

  it("offers the rate of footage that does not suit", () => {
    expect(frameRateToasts(notice)).toEqual([
      {
        tone: "info",
        text: t.frameRate.differs("25 fps", "30 fps"),
        detail: t.frameRate.differsDetail,
        action: { kind: "frameRate", project: notice.project, footage: fps(25), current: fps(30) },
      },
    ]);
  });

  it("gives both when several files were added", () => {
    const toasts = frameRateToasts({ ...notice, projectRate: fps(25), matched: true, footageRate: fps(24) });
    expect(toasts.map((toast) => toast.text)).toEqual([
      t.frameRate.matched("25 fps"),
      t.frameRate.differs("24 fps", "25 fps"),
    ]);
  });
});

describe("the notice", () => {
  it("Use changes only the frame rate and closes the toast", async () => {
    show();
    await press(t.frameRate.use("25 fps"));
    expect(sent).toEqual([{ ...state.project.settings, frameRate: fps(25) }]);
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("Keep only closes the toast", async () => {
    show();
    await press(t.frameRate.keep("30 fps"));
    expect(sent).toEqual([]);
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("Use does nothing once another project is open", async () => {
    show();
    act(() => useProjectStore.setState({ state: { ...state, project: { ...state.project, id: "other" } } }));
    await press(t.frameRate.use("25 fps"));
    expect(sent).toEqual([]);
  });

  it("a refused change is reported", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const refused: IpcError = { kind: "invalidEdit", message: "no" };
    mockCommands({
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- Tauri rejects with the IpcError
      setProjectSettings: () => Promise.reject(refused),
    });
    show();
    await press(t.frameRate.use("25 fps"));
    expect((await screen.findByRole("alert")).textContent).toContain(t.errors.kinds.invalidEdit);
  });

  it("stays long enough to choose", () => {
    vi.useFakeTimers();
    show();
    act(() => void vi.advanceTimersByTime(TOAST_DURATION_MS.info));
    expect(screen.getByRole("status")).toBeTruthy();
    act(() => void vi.advanceTimersByTime(TOAST_DURATION_MS.error - TOAST_DURATION_MS.info));
    expect(screen.queryByRole("status")).toBeNull();
  });
});
