import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type IpcError, mockCommands } from "@/bindings";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { useToastStore } from "@/stores/toastStore";

import { clearPreview, renderPreview } from "./cacheActions";
import { ClipContextMenu } from "./ClipContextMenu";

const fail = (jobId: string, kind: IpcError["kind"]) =>
  jobResults.finished({ jobId, result: { Err: { kind, message: "test" } } });
const toasts = () => useToastStore.getState().toasts.map(({ text, detail }) => ({ text, detail }));

beforeEach(() => {
  vi.spyOn(console, "error").mockImplementation(() => undefined);
});
afterEach(() => {
  vi.restoreAllMocks();
});

describe("renderPreview", () => {
  it("says once why the job failed, also when it was asked for twice", async () => {
    mockCommands({ renderPreviewCache: () => "render-1" });
    const first = renderPreview();
    // Resolves at once: the first call already waits for the job.
    await renderPreview();
    fail("render-1", "cacheFull");
    await first;
    expect(toasts()).toEqual([{ text: t.timeline.renderPreviewFailed, detail: t.errors.kinds.cacheFull }]);
  });

  it("stays quiet when an edit or the user cancelled it, and about automatic jobs", async () => {
    mockCommands({ renderPreviewCache: () => "render-2" });
    const done = renderPreview();
    fail("automatic", "diskFull");
    fail("render-2", "cancelled");
    await done;
    expect(toasts()).toEqual([]);
  });

  it("reports a rejected command", async () => {
    // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- an `IpcError`
    const reject = () => Promise.reject({ kind: "busy", message: "clearing" });
    mockCommands({ renderPreviewCache: reject, clearPreviewCache: reject });
    await renderPreview();
    await clearPreview();
    expect(toasts()[0]?.text).toBe(t.errors.kinds.busy);
  });
});

describe("the timeline menu", () => {
  it("runs both commands from an empty lane", async () => {
    const renderPreviewCache = vi.fn(() => "render-3");
    const clearPreviewCache = vi.fn(() => null);
    mockCommands({ renderPreviewCache, clearPreviewCache, setPreviewVisible: () => undefined });
    render(
      <ClipContextMenu
        hitAt={() => ({ kind: "lane", track: 0 })}
        keyframeAt={() => null}
        volumePointAt={() => null}
      >
        <div data-testid="lanes" />
      </ClipContextMenu>,
    );
    const pick = async (item: string, label: string) => {
      fireEvent.contextMenu(screen.getByTestId("lanes"));
      const entry = await screen.findByTestId(item);
      expect(entry).toHaveTextContent(label);
      fireEvent.click(entry);
    };
    await pick("timeline-render-preview", t.timeline.renderPreview);
    await waitFor(() => expect(renderPreviewCache).toHaveBeenCalledOnce());
    await pick("timeline-clear-preview", t.timeline.clearPreview);
    await waitFor(() => expect(clearPreviewCache).toHaveBeenCalledOnce());
  });
});
