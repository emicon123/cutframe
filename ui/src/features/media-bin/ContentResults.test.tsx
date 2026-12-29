import { mockConvertFileSrc, mockWindows } from "@tauri-apps/api/mocks";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  type ContentMatch,
  type ContentQuery,
  type ContentSearchStatus_Serialize,
  type IpcError,
  type MediaView_Serialize,
  mockCommands,
} from "@/bindings";
import { formatBytes } from "@/features/preferences/preferences";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { FLICKS_PER_SECOND } from "@/lib/time";
import { useAppStore } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";
import { useToastStore } from "@/stores/toastStore";
import { useUiStore } from "@/stores/uiStore";

import {
  contentIndexChanged,
  contentJobProgress,
  mediaSignature,
  resetContentSearch,
  shouldStartIndexing,
  useContentSearchStore,
} from "./contentSearch";
import { MediaBin } from "./MediaBin";

const tc = t.mediaBin.content;
const seconds = (n: number) => n * FLICKS_PER_SECOND;

const ride = {
  id: "ride",
  kind: "video",
  fileName: "ride.mp4",
  path: "C:\\ride.mp4",
  duration: seconds(40),
  displayWidth: 1920,
  displayHeight: 1080,
  status: "online",
  patch: false,
  usedBy: 0,
  hdr: null,
  previewVersion: "0123456789abcdef",
  filmstrip: { interval: FLICKS_PER_SECOND, frames: 40, framesPerTile: 32, frameWidth: 171 },
} as unknown as MediaView_Serialize;
const photo = {
  ...ride,
  id: "photo",
  kind: "image",
  fileName: "beach.jpg",
  duration: null,
  filmstrip: null,
} as MediaView_Serialize;
const song = { ...photo, id: "song", kind: "audio", fileName: "song.mp3" } as MediaView_Serialize;

const ready: ContentSearchStatus_Serialize = {
  modelBytes: "758000000",
  modelBytesOnDisk: "758000000",
  downloaded: true,
  searchable: 2,
  pending: 0,
  skipped: 0,
  job: null,
};
const bicycle: ContentMatch = { media: "ride", start: seconds(33), end: seconds(37), best: seconds(35) };
const beach: ContentMatch = { media: "photo", start: 0, end: 0, best: 0 };

let status: ContentSearchStatus_Serialize;
let matches: ContentMatch[];
let queries: ContentQuery[];
let calls: string[];

const setMedia = (media: MediaView_Serialize[]) =>
  useProjectStore.setState({ state: { revision: 1, project: { media } } as unknown as ProjectState });
/** Lets the mocked commands answer and `ms` pass. */
const settle = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));
const finish = (error: IpcError | null) =>
  act(async () => {
    jobResults.finished({ jobId: "job-1", result: error ? { Err: error } : { Ok: null } });
    await vi.advanceTimersByTimeAsync(0);
  });
const box = () => screen.getByRole("searchbox");
const type = async (text: string) => {
  fireEvent.change(box(), { target: { value: text } });
  await settle(400);
};

async function openContentMode() {
  const view = render(<MediaBin />);
  fireEvent.click(screen.getByTestId("media-search-content"));
  await settle();
  return view;
}

beforeEach(() => {
  vi.useFakeTimers();
  mockWindows("main");
  mockConvertFileSrc("windows");
  vi.stubGlobal("fetch", () => new Promise(() => undefined));
  status = ready;
  matches = [bicycle, beach];
  queries = [];
  calls = [];
  setMedia([ride, photo, song]);
  mockCommands({
    getContentSearchStatus: () => status,
    startContentIndexing: ({ allowDownload }) => (calls.push(`start ${allowDownload}`), "job-1"),
    searchContent: ({ query }) => (queries.push(query), matches),
    deleteContentModels: () => (calls.push("delete"), null),
    cancelJob: ({ id }) => (calls.push(`cancel ${id}`), null),
    setPlaybackTarget: ({ target }) => (calls.push(`target ${JSON.stringify(target)}`), 1),
    seek: ({ time, mode }) => (calls.push(`seek ${time} ${mode}`), 2),
  });
});

afterEach(() => {
  resetContentSearch();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  useUiStore.setState({ mediaSearch: "name" });
  useProjectStore.setState({ state: null });
  useToastStore.setState({ toasts: [] });
  useAppStore.setState({ previewOccluders: 0 });
  playheadStore.setState({ source: null });
});

describe("Content search in the media panel (F4.22)", () => {
  it("is a mode of the search box; the search by name stays as it was", async () => {
    await openContentMode();
    expect(box()).toHaveProperty("placeholder", tc.placeholder);
    expect(screen.getByText(tc.hint)).toBeTruthy();
    expect(screen.queryByRole("listbox")).toBeNull();
    fireEvent.click(screen.getByTestId("media-search-content"));
    expect(box()).toHaveProperty("placeholder", t.mediaBin.searchPlaceholder);
    expect(screen.getAllByRole("option")).toHaveLength(3);
    expect(queries).toEqual([]);
  });

  it("finds moments by a description, once typing pauses", async () => {
    await openContentMode();
    fireEvent.change(box(), { target: { value: "bic" } });
    await settle(100);
    await type(" rower ");
    expect(queries).toEqual([{ kind: "text", text: "rower" }]);
    const rows = screen.getAllByTestId("content-match");
    expect(rows.map((row) => row.textContent)).toEqual([
      `ride.mp4${tc.range("0:33", "0:37")}`,
      `beach.jpg${t.mediaBin.kinds.image}`,
    ]);
    // The picture of the best moment: frame 35 is in the second tile.
    expect(screen.getByTestId("content-frame").style.backgroundImage).toContain("filmstrip/ride?tile=1");
  });

  it("opens a moment in the preview, at the picture that fits best", async () => {
    await openContentMode();
    await type("bicycle");
    fireEvent.click(screen.getAllByTestId("content-match")[0] as HTMLElement);
    await settle();
    expect(calls).toEqual(['target {"kind":"media","media":"ride"}', `seek ${seconds(35)} exact`]);
    expect(playheadStore.getState().source).toMatchObject({ media: "ride", time: seconds(35) });
  });

  it("finds pictures like a found one until something is typed", async () => {
    await openContentMode();
    await type("bicycle");
    fireEvent.click(screen.getByRole("button", { name: tc.findSimilarTo("ride.mp4", "0:33") }));
    await settle();
    expect(queries.at(-1)).toEqual({ kind: "picture", media: "ride", time: seconds(35) });
    expect(box()).toHaveProperty("value", "");
    expect(screen.getByText(tc.similarTo("ride.mp4", "0:35"))).toBeTruthy();
    await type("beach");
    expect(queries.at(-1)).toEqual({ kind: "text", text: "beach" });
    expect(screen.queryByText(tc.similarTo("ride.mp4", "0:35"))).toBeNull();
    await type("");
    expect(screen.getByText(tc.hint)).toBeTruthy();
  });

  it("says when nothing fits", async () => {
    matches = [];
    await openContentMode();
    await type("volcano");
    expect(screen.getByText(tc.none)).toBeTruthy();
  });

  it("asks before it downloads the model, and shows the download", async () => {
    status = { ...ready, downloaded: false, modelBytesOnDisk: "0", searchable: 0, pending: 2 };
    await openContentMode();
    expect(calls).toEqual([]);
    expect(screen.getByText(tc.offer(formatBytes(ready.modelBytes)))).toBeTruthy();
    fireEvent.click(screen.getByTestId("content-download"));
    await settle();
    expect(calls).toEqual(["start true"]);
    act(() => contentJobProgress({ jobId: "job-1", stage: "downloadingModel", progress: 0.25 } as never));
    expect(screen.getByRole("progressbar", { name: tc.downloading }).getAttribute("aria-valuenow")).toBe(
      "25",
    );
    status = { ...ready, searchable: 0, pending: 2, job: "job-1" };
    act(() => contentJobProgress({ jobId: "job-1", stage: "indexingContent", progress: 0 } as never));
    await settle();
    expect(screen.getByRole("progressbar", { name: tc.indexing(0, 2) })).toBeTruthy();
  });

  it("looks through new media by itself and takes them into the results", async () => {
    status = { ...ready, searchable: 1, pending: 1 };
    matches = [];
    await openContentMode();
    expect(calls).toEqual(["start false"]);
    await type("bicycle");
    expect(screen.getByText(tc.noneYet)).toBeTruthy();
    status = { ...ready, job: "job-1" };
    matches = [bicycle];
    act(() => contentIndexChanged());
    await settle(3400);
    expect(screen.getAllByTestId("content-match")).toHaveLength(1);
    status = ready;
    await finish(null);
    expect(screen.getByTestId("content-status").textContent).toBe(tc.ready(2));
    expect(calls).toEqual(["start false"]);
  });

  it("stays stopped after a cancel until the user continues or adds media", async () => {
    status = { ...ready, searchable: 1, pending: 1 };
    await openContentMode();
    fireEvent.click(screen.getByRole("button", { name: tc.stop }));
    await finish({ kind: "cancelled", message: "" });
    expect(calls).toEqual(["start false", "cancel job-1"]);
    expect(useToastStore.getState().toasts).toEqual([]);
    expect(screen.getByTestId("content-status").textContent).toBe(tc.stopped(1, 2));
    fireEvent.click(screen.getByRole("button", { name: tc.resume }));
    await settle();
    await finish({ kind: "io", message: "disk" });
    expect(useToastStore.getState().toasts.map((toast) => toast.text)).toEqual([tc.failed]);
    act(() => setMedia([ride, photo, { ...photo, id: "new" }]));
    await settle();
    expect(calls).toEqual(["start false", "cancel job-1", "start false", "start false"]);
  });

  it("deletes the model from the menu", async () => {
    await openContentMode();
    fireEvent.keyDown(screen.getByRole("button", { name: tc.more }), { key: "Enter" });
    status = { ...ready, downloaded: false, modelBytesOnDisk: "0" };
    fireEvent.click(screen.getByRole("menuitem"));
    await settle();
    expect(calls).toEqual(["delete"]);
    expect(screen.getByTestId("content-download")).toBeTruthy();
  });
});

describe("content search state", () => {
  it("is started by itself once per set of media", () => {
    const signature = mediaSignature([ride, photo]);
    const waiting = { status: { ...ready, pending: 1 }, job: null, startedFor: null };
    expect(shouldStartIndexing(waiting, signature)).toBe(true);
    expect(shouldStartIndexing({ ...waiting, startedFor: signature }, signature)).toBe(false);
    expect(shouldStartIndexing({ ...waiting, status: ready }, signature)).toBe(false);
    expect(
      shouldStartIndexing({ ...waiting, status: { ...ready, pending: 1, downloaded: false } }, signature),
    ).toBe(false);
    expect(mediaSignature([ride, photo, song])).toBe(signature);
    expect(mediaSignature([{ ...ride, status: "offline" }, photo])).not.toBe(signature);
  });

  it("ignores the progress of other jobs", () => {
    contentJobProgress({ jobId: "other", stage: "probing", progress: 0.5 } as never);
    expect(useContentSearchStore.getState().job).toBeNull();
  });
});
