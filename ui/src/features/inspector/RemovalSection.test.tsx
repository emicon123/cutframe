import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type ClipView_Serialize, type MediaView_Serialize, mockCommands } from "@/bindings";
import { rememberRemovalReport, removalProgress, useRemovalStore } from "@/features/removal/objectRemoval";
import { useTrackingStore } from "@/features/tracking/objectTracking";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { useToastStore } from "@/stores/toastStore";
import { useUiStore } from "@/stores/uiStore";

import { RemovalSection } from "./RemovalSection";
import { clip, track, visual } from "./testProject";

const tr = t.inspector.removal;
const video = { id: "v", kind: "video", status: "online" } as unknown as MediaView_Serialize;
const regions = [
  { id: "r1", media: "v", kind: "object", number: 1, name: null, start: 0, end: 9 },
  { id: "r2", media: "v", kind: "object", number: 2, name: "Bin", start: 0, end: 9 },
  { id: "r3", media: "v", kind: "object", number: 3, name: "Elsewhere", start: 0, end: 9 },
] as const;
const removal = { id: "x1", region: "r1", number: 1, name: null, shown: true, complete: true };

let calls: unknown[];
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const toasts = () => useToastStore.getState().toasts;
const report = (madeUp: number) =>
  rememberRemovalReport({ jobId: "job-1", clip: "a", removal: "x1", madeUp });

function show(overrides: Partial<ClipView_Serialize> = {}, media = video, locked = false) {
  const each = clip("a", { visual: visual(), trackedRegions: ["r1", "r2"], ...overrides });
  const item = { clip: each, track: { ...track("main", "video", [each]), locked }, media };
  return render(<RemovalSection item={item} regions={regions} />);
}

beforeEach(() => {
  calls = [];
  mockCommands({
    startObjectRemoval: (args) => (calls.push(["start", args]), "job-1"),
    showObjectRemoval: (args) => (calls.push(["show", args]), null),
    cancelJob: (args) => (calls.push(["cancel", args]), null),
  });
});

afterEach(() => {
  useRemovalStore.setState(useRemovalStore.getInitialState(), true);
  useTrackingStore.setState(useTrackingStore.getInitialState(), true);
  useToastStore.setState({ toasts: [] });
  useUiStore.setState({ removalRequested: false });
});

describe("RemovalSection (F4.03)", () => {
  it("asks for a tracked object first, and is not there for a photo", () => {
    const { unmount } = show({ trackedRegions: [] });
    expect(screen.getByTestId("removal-hint").textContent).toBe(tr.trackFirst);
    expect(screen.queryByTestId("removal-button")).toBeNull();
    unmount();
    show({}, { ...video, kind: "image" });
    expect(screen.queryByTestId("removal-section")).toBeNull();
  });

  it("offers the clip's own objects, starting with the one selected in the list", () => {
    show();
    const select = screen.getByLabelText<HTMLSelectElement>(tr.object);
    expect([...select.options].map((option) => option.text)).toEqual(["Object 1", "Bin"]);
    expect(select.value).toBe("r2");
    act(() => useTrackingStore.setState({ selected: { clip: "a", region: "r1" } }));
    expect(select.value).toBe("r1");
    fireEvent.change(select, { target: { value: "r2" } });
    expect(select.value).toBe("r2");
  });

  it("removes the object, shows the progress and says when it is done", async () => {
    show();
    fireEvent.change(screen.getByLabelText(tr.area), { target: { value: "wide" } });
    fireEvent.click(screen.getByTestId("removal-button"));
    await settle();
    expect(calls).toEqual([["start", { request: { clip: "a", region: "r2", margin: 0.25 } }]]);
    act(() => removalProgress({ jobId: "job-1", stage: "removingObject", progress: 0.5 }));
    expect(screen.getByTestId("removal-progress").getAttribute("aria-valuenow")).toBe("50");
    report(0.02);
    jobResults.finished({ jobId: "job-1", result: { Ok: null } });
    await settle();
    expect(toasts()).toMatchObject([{ tone: "success", text: tr.done }]);
    expect(screen.getByTestId("removal-button")).toBeEnabled();
  });

  it("tells how much of the background was made up", async () => {
    show();
    fireEvent.click(screen.getByTestId("removal-button"));
    await settle();
    report(0.6);
    jobResults.finished({ jobId: "job-1", result: { Ok: null } });
    await settle();
    expect(toasts()).toMatchObject([{ tone: "info", text: tr.done, detail: tr.madeUp(60) }]);
  });

  it("cancels without a toast and can start again", async () => {
    show();
    fireEvent.click(screen.getByTestId("removal-button"));
    await settle();
    fireEvent.click(screen.getByTestId("removal-progress-cancel"));
    await settle();
    expect(calls.at(-1)).toEqual(["cancel", { id: "job-1" }]);
    jobResults.finished({ jobId: "job-1", result: { Err: { kind: "cancelled", message: "" } } });
    await settle();
    expect(toasts()).toEqual([]);
    expect(screen.getByTestId("removal-button")).toBeEnabled();
  });

  it("explains a start that fails and a clip that changed meanwhile", async () => {
    mockCommands({
      startObjectRemoval: () => Promise.reject(Object.assign(new Error(), { kind: "unavailable" })),
    });
    show();
    fireEvent.click(screen.getByTestId("removal-button"));
    await settle();
    expect(toasts()).toMatchObject([{ tone: "error", text: tr.failed, detail: tr.unavailable }]);
    useToastStore.setState({ toasts: [] });
    mockCommands({ startObjectRemoval: () => "job-1" });
    fireEvent.click(screen.getByTestId("removal-button"));
    await settle();
    jobResults.finished({ jobId: "job-1", result: { Err: { kind: "stale", message: "" } } });
    await settle();
    expect(toasts()).toMatchObject([{ text: tr.failed, detail: t.inspector.framing.clipChanged }]);
  });

  it("cannot start on a locked track, offline, or while another clip's object is removed", () => {
    const { unmount } = show({ removals: [removal] }, video, true);
    expect(screen.getByTestId("removal-hint").textContent).toBe(t.errors.kinds.trackLocked);
    expect(screen.getByTestId("removed-object-toggle")).toBeDisabled();
    unmount();
    const offline = show({}, { ...video, status: "offline" });
    expect(screen.getByTestId("removal-button")).toBeDisabled();
    offline.unmount();
    useRemovalStore.setState({ job: { id: "y", clip: "b", progress: null, cancelling: false } });
    show();
    expect(screen.getByTestId("removal-hint").textContent).toBe(tr.busy);
  });

  it("shows a removed object again and hides it, without a run", async () => {
    show({
      removals: [
        { ...removal, complete: false },
        { ...removal, id: "x2", region: "r2", number: 2, name: "Bin", shown: false },
      ],
    });
    expect(screen.getByTestId("removed-object-incomplete").textContent).toBe(tr.incomplete);
    fireEvent.click(screen.getByRole("button", { name: tr.restore("Object 1") }));
    fireEvent.click(screen.getByRole("button", { name: tr.hide("Bin") }));
    await settle();
    expect(calls).toEqual([
      ["show", { clip: "a", removal: "x1", shown: false }],
      ["show", { clip: "a", removal: "x2", shown: true }],
    ]);
  });

  it("comes into view when the clip menu asks for it", () => {
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = scrolled;
    useUiStore.setState({ removalRequested: true });
    show();
    expect(scrolled).toHaveBeenCalledOnce();
    expect(useUiStore.getState().removalRequested).toBe(false);
  });
});
