import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { mockConvertFileSrc } from "@tauri-apps/api/mocks";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  type ExportCapabilities,
  type ExportCheck_Serialize,
  type ExportIssue,
  type ExportSettings_Deserialize,
  type ExportTarget_Deserialize,
  type IpcError,
  mockCommands,
  type MockCommandHandlers,
} from "@/bindings";
import { CutoutConsentDialog } from "@/features/cutout/CutoutConsentDialog";
import { applyCutoutStates, useCutoutStore } from "@/features/cutout/cutoutStore";
import { useRelinkStore } from "@/features/media-bin/relinkStore";
import { clip, projectState, S, track } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { describeError } from "@/ipc/errors";
import { jobResults } from "@/ipc/jobResults";
import { useAppStore } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { clearRange, setRangeEnd } from "@/stores/timelineViewStore";

import { coverSearchProgress, rememberCovers, useCoverSuggestionStore } from "./coverSearch";
import { ExportDialog } from "./ExportDialog";
import { type ExportJob, initialExportState, useExportStore } from "./exportStore";

const runningJob: ExportJob = {
  id: "video-1",
  stage: "exportEncoding",
  progress: 0.5,
  samples: [],
  encodingSince: null,
  cancelling: false,
};

/** The video settings of an export target (`undefined` for audio and stills). */
const videoOf = (target?: ExportTarget_Deserialize) =>
  target?.kind === "video" ? target.settings : undefined;

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("@tauri-apps/api/path", () => ({ videoDir: () => Promise.resolve("C:\\Users\\me\\Videos") }));

const noCaps: ExportCapabilities = { probed: false, encoders: [] };
const withHevc: ExportCapabilities = {
  probed: true,
  encoders: [
    { codec: "h264", encoder: "nvenc", hardware: true, available: true },
    { codec: "hevc", encoder: "nvenc", hardware: true, available: true },
  ],
};

function result(issues: ExportIssue[] = [], canStart = true): ExportCheck_Serialize {
  return {
    width: 1920,
    height: 1080,
    frameRate: { num: 30, den: 1 },
    duration: 10 * S,
    frames: 300,
    videoKbps: 12000,
    audioKbps: 384,
    sampleRate: 48000,
    estimatedBytes: "16128000",
    freeBytes: null,
    encoder: "nvenc",
    stillTime: null,
    issues,
    canStart,
  };
}

type Setup = {
  checks: ExportSettings_Deserialize[];
  starts: { settings: ExportSettings_Deserialize; overwrite: boolean }[];
};

function setup(handlers: Partial<MockCommandHandlers> = {}, check = result()): Setup {
  const calls: Setup = { checks: [], starts: [] };
  mockCommands({
    getExportCapabilities: () => noCaps,
    checkExport: ({ settings }) => {
      calls.checks.push(settings);
      return check;
    },
    startExport: ({ settings, overwrite }) => {
      calls.starts.push({ settings, overwrite });
      return "job-1";
    },
    ...handlers,
  });
  useExportStore.setState({ dialogOpen: true });
  render(<ExportDialog />);
  return calls;
}

/** Tauri rejects a failed command with the serialized `IpcError` itself, not an `Error`. */
function rejectWith(kind: IpcError["kind"], message: string): Promise<never> {
  // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- see above
  return Promise.reject({ kind, message });
}

const startButton = () => screen.getByRole("button", { name: t.export.start });
const lastPath = (calls: Setup) => calls.checks.at(-1)?.path;

beforeEach(() => {
  mockConvertFileSrc("windows");
  window.localStorage.clear();
  useProjectStore.setState({ state: projectState([]) });
});

afterEach(() => {
  useCutoutStore.setState(useCutoutStore.getInitialState(), true);
  useExportStore.setState(initialExportState);
  useAppStore.setState({ previewOccluders: 0 });
  useProjectStore.setState({ state: null });
  useRelinkStore.setState({ open: false, focus: null });
  vi.mocked(openDialog).mockReset();
  clearRange();
});

describe("ExportDialog", () => {
  it("hides the preview while open and checks the default settings", async () => {
    const calls = setup();
    await screen.findByRole("dialog");
    expect(useAppStore.getState().previewOccluders).toBe(1);
    await screen.findByText(/1920 × 1080 · 30 fps · H\.264 12 Mbps · AAC 384 kbps/);
    expect(calls.checks.at(-1)).toEqual({
      path: "C:\\Users\\me\\Videos\\Trip.mp4",
      target: {
        kind: "video",
        settings: {
          codec: "h264",
          resolution: "p1080",
          frameRate: null,
          quality: { kind: "recommended" },
          encoder: null,
        },
        range: null,
        cover: null,
      },
    });
    expect(screen.getByLabelText(t.export.preset)).toHaveProperty("value", "youtube1080");
    expect(startButton()).toHaveProperty("disabled", false);
  });

  it("starts in the remembered folder", async () => {
    window.localStorage.setItem("export.lastFolder.v1", "E:\\Exports");
    const calls = setup();
    await waitFor(() => expect(lastPath(calls)).toBe("E:\\Exports\\Trip.mp4"));
  });

  it("lists the issues with media names and keeps Export disabled while one blocks", async () => {
    setup({}, result([{ kind: "mediaOffline", media: "a" }, { kind: "lowDiskSpace" }], false));
    expect(await screen.findByText(t.export.issues.mediaOffline("a.file"))).toBeTruthy();
    expect(screen.getByText(t.export.issues.lowDiskSpace)).toBeTruthy();
    expect(startButton()).toHaveProperty("disabled", true);

    fireEvent.click(screen.getByRole("button", { name: t.export.relink }));
    expect(useExportStore.getState().dialogOpen).toBe(false);
    expect(useRelinkStore.getState()).toMatchObject({ open: true, focus: "a" });
  });

  it("prepares the cutouts of the whole project and checks again when they are ready (task 0930)", async () => {
    const state = projectState([track("main", "video", [clip("c1", { name: "Beach" })])]);
    useProjectStore.setState({ state });
    let ready = false;
    const starts: unknown[] = [];
    const notReady: ExportIssue[] = [
      { kind: "cutoutNotReady", clip: "c1" },
      { kind: "cutoutNotReady", clip: "inside" },
    ];
    setup({
      checkExport: () => (ready ? result() : result(notReady, false)),
      listCutoutModels: () => [],
      startCutout: (args) => (starts.push(args), "cutout-1"),
    });
    expect(await screen.findByText(t.export.issues.cutoutNotReady("Beach"))).toBeTruthy();
    expect(screen.getByText(t.export.issues.cutoutNotReady(null))).toBeTruthy();
    expect(startButton()).toHaveProperty("disabled", true);
    fireEvent.click(screen.getByTestId("export-prepare-cutouts"));
    expect(await screen.findByTestId("export-cutout-progress")).toBeTruthy();
    expect(starts).toEqual([{ clips: [], allowDownload: false }]);

    ready = true;
    await act(async () => {
      jobResults.finished({ jobId: "cutout-1", result: { Ok: null } });
      await Promise.resolve();
      applyCutoutStates({
        revision: 1,
        faces: [],
        clips: [{ clip: "c1", state: { kind: "ready", gaps: false } }],
      });
    });
    await waitFor(() => expect(startButton()).toHaveProperty("disabled", false));
    expect(screen.queryByTestId("export-prepare-cutouts")).toBeNull();
  });

  it("stays open below the question before a model download (task 0930)", async () => {
    render(<CutoutConsentDialog />);
    setup({
      checkExport: () => result([{ kind: "cutoutNotReady", clip: "inside" }], false),
      listCutoutModels: () => [{ model: "people", bytes: "1000", downloaded: false, partialBytes: null }],
    });
    fireEvent.click(await screen.findByTestId("export-prepare-cutouts"));
    const no = await screen.findByTestId("cutout-consent-cancel");
    fireEvent.pointerDown(no);
    fireEvent.click(no);
    await waitFor(() => expect(screen.queryByTestId("cutout-consent")).toBeNull());
    expect(useExportStore.getState().dialogOpen).toBe(true);
    expect(await screen.findByTestId("export-prepare-cutouts")).toBeTruthy();
  });

  it("starts the export, remembers the folder and closes", async () => {
    const calls = setup();
    await waitFor(() => expect(startButton()).toHaveProperty("disabled", false));
    fireEvent.click(startButton());
    await waitFor(() => expect(useExportStore.getState().dialogOpen).toBe(false));
    expect(calls.starts).toEqual([{ settings: calls.checks.at(-1), overwrite: false }]);
    expect(useExportStore.getState().job?.id).toBe("job-1");
    expect(window.localStorage.getItem("export.lastFolder.v1")).toBe("C:\\Users\\me\\Videos");
  });

  it("asks before replacing an existing file", async () => {
    const calls = setup({}, result([{ kind: "fileExists" }]));
    expect(await screen.findByText(t.export.issues.fileExists)).toBeTruthy();
    await waitFor(() => expect(startButton()).toHaveProperty("disabled", false));
    fireEvent.click(startButton());
    expect(screen.getByText(t.export.replaceQuestion("Trip.mp4"))).toBeTruthy();
    expect(calls.starts).toEqual([]);

    // Back returns to the form; Replace starts with overwrite.
    fireEvent.click(screen.getByRole("button", { name: t.export.back }));
    fireEvent.click(startButton());
    fireEvent.click(screen.getByRole("button", { name: t.export.replace }));
    await waitFor(() => expect(calls.starts).toEqual([{ settings: calls.checks.at(-1), overwrite: true }]));
  });

  it("asks when the file appeared after the check", async () => {
    let first = true;
    const calls = setup({
      startExport: ({ settings, overwrite }) => {
        calls.starts.push({ settings, overwrite });
        if (first) {
          first = false;
          return rejectWith("fileExists", "exists");
        }
        return "job-2";
      },
    });
    await waitFor(() => expect(startButton()).toHaveProperty("disabled", false));
    fireEvent.click(startButton());
    fireEvent.click(await screen.findByRole("button", { name: t.export.replace }));
    await waitFor(() => expect(useExportStore.getState().job?.id).toBe("job-2"));
    expect(calls.starts.map((s) => s.overwrite)).toEqual([false, true]);
  });

  it("shows a failed start in words", async () => {
    setup({
      startExport: () => rejectWith("busy", "an export runs"),
    });
    await waitFor(() => expect(startButton()).toHaveProperty("disabled", false));
    fireEvent.click(startButton());
    expect((await screen.findByRole("alert")).textContent).toBe(t.errors.kinds.busy);
    expect(useExportStore.getState().dialogOpen).toBe(true);
  });

  it("switches the preset label to Custom and checks the custom settings", async () => {
    const calls = setup();
    await screen.findByRole("dialog");
    fireEvent.click(screen.getByRole("button", { name: t.export.custom }));
    fireEvent.change(screen.getByLabelText(t.export.quality), { target: { value: "custom" } });
    fireEvent.change(screen.getByLabelText(t.export.customBitrate), { target: { value: "20" } });
    fireEvent.change(screen.getByLabelText(t.export.frameRate), { target: { value: "60/1" } });
    expect(screen.getByLabelText(t.export.preset)).toHaveProperty("value", "custom");
    await waitFor(() =>
      expect(videoOf(calls.checks.at(-1)?.target)).toMatchObject({
        frameRate: { num: 60, den: 1 },
        quality: { kind: "custom", kbps: 20000 },
      }),
    );

    // Picking a preset again resets the video fields.
    fireEvent.change(screen.getByLabelText(t.export.preset), { target: { value: "youtube4k" } });
    await waitFor(() =>
      expect(videoOf(calls.checks.at(-1)?.target)).toMatchObject({ resolution: "p2160", frameRate: null }),
    );
  });

  it("offers HEVC only once the probe found a hardware HEVC encoder", async () => {
    setup();
    await screen.findByRole("dialog");
    fireEvent.click(screen.getByRole("button", { name: t.export.custom }));
    const codec = screen.getByLabelText(t.export.codec);
    const hevc = within(codec).getByRole("option", { name: t.export.hevcUnavailable });
    expect(hevc).toHaveProperty("disabled", true);
    expect(screen.getByText(t.export.probing)).toBeTruthy();

    useExportStore.setState({ capabilities: withHevc });
    const enabled = await within(codec).findByRole("option", { name: t.export.codecs.hevc });
    expect(enabled).toHaveProperty("disabled", false);
    fireEvent.change(codec, { target: { value: "hevc" } });
    expect(screen.getByText(t.export.hevcHint)).toBeTruthy();
    const encoder = screen.getByLabelText(t.export.encoder);
    expect(within(encoder).getByRole("option", { name: t.export.encoders.nvenc })).toBeTruthy();
  });

  it("asks for a name and a folder before checking", async () => {
    const calls = setup();
    await waitFor(() => expect(calls.checks.length).toBeGreaterThan(0));
    fireEvent.change(screen.getByLabelText(t.export.fileName), { target: { value: " " } });
    expect(screen.getByText(t.export.formErrors.name)).toBeTruthy();
    expect(startButton()).toHaveProperty("disabled", true);
  });

  it("picks the folder with the native folder picker", async () => {
    vi.mocked(openDialog).mockResolvedValue("F:\\Out");
    const calls = setup();
    await screen.findByRole("dialog");
    fireEvent.click(screen.getByRole("button", { name: t.export.browse }));
    await waitFor(() => expect(lastPath(calls)).toBe("F:\\Out\\Trip.mp4"));
    expect(vi.mocked(openDialog)).toHaveBeenCalledWith(
      expect.objectContaining({ directory: true, multiple: false }),
    );
  });

  it("explains a custom bitrate Rust rejects", async () => {
    setup({
      checkExport: ({ settings }) => {
        if (videoOf(settings.target)?.quality.kind === "custom") {
          return rejectWith("invalidEdit", "kbps");
        }
        return result();
      },
    });
    await screen.findByRole("dialog");
    fireEvent.click(screen.getByRole("button", { name: t.export.custom }));
    fireEvent.change(screen.getByLabelText(t.export.quality), { target: { value: "custom" } });
    fireEvent.change(screen.getByLabelText(t.export.customBitrate), { target: { value: "900" } });
    expect(await screen.findByText(t.export.bitrateRange)).toBeTruthy();
    expect(startButton()).toHaveProperty("disabled", true);
  });
});

describe("ExportDialog targets", () => {
  /** What Rust answers per target (export.md §10.2). */
  const perTarget = (settings: ExportSettings_Deserialize): ExportCheck_Serialize => {
    switch (settings.target.kind) {
      case "audio":
        return {
          ...result(),
          width: 0,
          height: 0,
          frames: 0,
          videoKbps: 0,
          audioKbps: settings.target.format === "mp3" ? 320 : 1536,
          estimatedBytes: "1920000",
          encoder: null,
        };
      case "still":
        return {
          ...result(),
          duration: 0,
          frames: 1,
          videoKbps: 0,
          audioKbps: 0,
          estimatedBytes: "6220800",
          encoder: null,
          // The start of the frame that contains the playhead.
          stillTime: 2 * S,
        };
      case "video":
        return result();
    }
  };

  function setupTargets(): Setup {
    const calls: Setup = { checks: [], starts: [] };
    mockCommands({
      getExportCapabilities: () => noCaps,
      checkExport: ({ settings }) => {
        calls.checks.push(settings);
        return perTarget(settings);
      },
      startExport: ({ settings, overwrite }) => {
        calls.starts.push({ settings, overwrite });
        return settings.target.kind === "still" ? "still-1" : "job-1";
      },
    });
    useExportStore.setState({ dialogOpen: true });
    render(<ExportDialog />);
    return calls;
  }

  const openTarget = async (name: string) => fireEvent.mouseDown(await screen.findByRole("tab", { name }));

  afterEach(() => {
    playheadStore.setState({ time: 0 });
  });

  it("exports the audio only in the chosen format, without the video fields", async () => {
    const calls = setupTargets();
    await openTarget(t.export.targets.audio);
    expect(screen.queryByLabelText(t.export.preset)).toBeNull();
    expect(screen.queryByRole("button", { name: t.export.custom })).toBeNull();
    expect(screen.getByText(".wav")).toBeTruthy();
    await waitFor(() =>
      expect(calls.checks.at(-1)).toEqual({
        path: "C:\\Users\\me\\Videos\\Trip.wav",
        target: { kind: "audio", format: "wav", range: null },
      }),
    );
    expect(await screen.findByText("0:10 · WAV · 1.5 Mbps · about 1.8 MB")).toBeTruthy();

    fireEvent.change(screen.getByLabelText(t.export.format), { target: { value: "aac" } });
    await waitFor(() => expect(lastPath(calls)).toBe("C:\\Users\\me\\Videos\\Trip.m4a"));
    expect(screen.getByText(".m4a")).toBeTruthy();
  });

  it("exports the frame at the playhead with its timecode and no size estimate", async () => {
    playheadStore.setState({ time: 2 * S + 100 });
    const calls = setupTargets();
    await openTarget(t.export.targets.still);
    expect(screen.getByText(t.export.frameAtPlayhead("00:00:02:00"))).toBeTruthy();
    await waitFor(() =>
      expect(calls.checks.at(-1)).toEqual({
        path: "C:\\Users\\me\\Videos\\Trip.png",
        target: { kind: "still", format: "png", time: 2 * S + 100 },
      }),
    );
    expect(
      await screen.findByText(`${t.export.summary.frameAt("00:00:02:00")} · 1920 × 1080 · PNG`),
    ).toBeTruthy();

    fireEvent.change(screen.getByLabelText(t.export.format), { target: { value: "jpeg" } });
    await waitFor(() => expect(lastPath(calls)).toBe("C:\\Users\\me\\Videos\\Trip.jpg"));
  });

  it("swaps a typed extension when the target changes", async () => {
    const calls = setupTargets();
    fireEvent.change(await screen.findByLabelText(t.export.fileName), { target: { value: "Trip.mp4" } });
    await openTarget(t.export.targets.audio);
    expect(screen.getByLabelText(t.export.fileName)).toHaveProperty("value", "Trip.wav");
    await waitFor(() => expect(lastPath(calls)).toBe("C:\\Users\\me\\Videos\\Trip.wav"));
  });

  it("starts a still beside a running export, routed by its job id", async () => {
    useExportStore.setState({ job: runningJob });
    const calls = setupTargets();
    // A running video or audio export holds the slot: the dialog opens on the frame.
    const tab = await screen.findByRole("tab", { name: t.export.targets.still });
    expect(tab.getAttribute("aria-selected")).toBe("true");
    await waitFor(() => expect(startButton()).toHaveProperty("disabled", false));
    fireEvent.click(startButton());
    await waitFor(() => expect(useExportStore.getState().dialogOpen).toBe(false));
    expect(calls.starts.map((s) => s.settings.target.kind)).toEqual(["still"]);
    expect(useExportStore.getState()).toMatchObject({ job: { id: "video-1" }, stills: ["still-1"] });
  });

  it("blocks video and audio while an export runs", async () => {
    useExportStore.setState({ job: runningJob });
    setupTargets();
    for (const target of [t.export.targets.video, t.export.targets.audio]) {
      await openTarget(target);
      expect(await screen.findByText(t.export.slotBusy)).toBeTruthy();
      expect(startButton()).toHaveProperty("disabled", true);
    }
    await openTarget(t.export.targets.still);
    expect(screen.queryByText(t.export.slotBusy)).toBeNull();
  });
});

describe("ExportDialog range, cover and presets", () => {
  /** The last checked target. */
  const lastTarget = (calls: Setup) => calls.checks.at(-1)?.target;

  afterEach(() => {
    playheadStore.setState({ time: 0 });
  });

  it("exports a custom range from the playhead to the end, set and typed as timecodes", async () => {
    playheadStore.setState({ time: 2 * S });
    const calls = setup();
    await screen.findByRole("dialog");
    expect(screen.getByLabelText(t.export.range)).toHaveProperty("value", "whole");
    fireEvent.change(screen.getByLabelText(t.export.range), { target: { value: "custom" } });
    expect(screen.getByLabelText(t.export.rangeStart)).toHaveProperty("value", "00:00:02:00");
    expect(screen.getByLabelText(t.export.rangeEnd)).toHaveProperty("value", "00:00:10:00");
    await waitFor(() => expect(lastTarget(calls)).toMatchObject({ range: { start: 2 * S, end: 10 * S } }));

    fireEvent.change(screen.getByLabelText(t.export.rangeEnd), { target: { value: "00:00:05:15" } });
    await waitFor(() => expect(lastTarget(calls)).toMatchObject({ range: { start: 2 * S, end: 5.5 * S } }));

    // Unreadable text keeps the last good value and shows it again on blur.
    const end = screen.getByLabelText(t.export.rangeEnd);
    fireEvent.change(end, { target: { value: "5:99" } });
    expect(end.getAttribute("aria-invalid")).toBe("true");
    fireEvent.blur(end);
    expect(end).toHaveProperty("value", "00:00:05:15");

    playheadStore.setState({ time: 3 * S });
    fireEvent.click(screen.getByRole("button", { name: t.export.setStartFromPlayhead }));
    await waitFor(() => expect(lastTarget(calls)).toMatchObject({ range: { start: 3 * S, end: 5.5 * S } }));

    fireEvent.change(screen.getByLabelText(t.export.range), { target: { value: "whole" } });
    await waitFor(() => expect(lastTarget(calls)).toMatchObject({ range: null }));
  });

  it("opens on the timeline's in/out marks and offers them only when there are marks", async () => {
    setRangeEnd("in", 2 * S);
    setRangeEnd("out", 7 * S);
    const calls = setup();
    await screen.findByRole("dialog");
    expect(screen.getByLabelText(t.export.range)).toHaveProperty("value", "inOut");
    expect(screen.getByLabelText(t.export.rangeStart)).toHaveProperty("value", "00:00:02:00");
    expect(screen.getByLabelText(t.export.rangeEnd)).toHaveProperty("value", "00:00:07:00");
    await waitFor(() => expect(lastTarget(calls)).toMatchObject({ range: { start: 2 * S, end: 7 * S } }));
    fireEvent.change(screen.getByLabelText(t.export.range), { target: { value: "whole" } });
    await waitFor(() => expect(lastTarget(calls)).toMatchObject({ range: null }));
    fireEvent.change(screen.getByLabelText(t.export.range), { target: { value: "inOut" } });
    await waitFor(() => expect(lastTarget(calls)).toMatchObject({ range: { start: 2 * S, end: 7 * S } }));
  });

  it("has no in/out choice without marks", async () => {
    setup();
    await screen.findByRole("dialog");
    const options = [...screen.getByLabelText<HTMLSelectElement>(t.export.range).options].map((o) => o.value);
    expect(options).toEqual(["whole", "custom"]);
  });

  it("shows invalidRange from Rust as a blocking issue", async () => {
    setup({}, result([{ kind: "invalidRange" }], false));
    expect(await screen.findByText(t.export.issues.invalidRange)).toBeTruthy();
    expect(startButton()).toHaveProperty("disabled", true);
  });

  it("offers the range for audio but no cover, and neither for a still", async () => {
    const calls = setup();
    await screen.findByRole("dialog");
    fireEvent.mouseDown(screen.getByRole("tab", { name: t.export.targets.audio }));
    fireEvent.change(await screen.findByLabelText(t.export.range), { target: { value: "custom" } });
    expect(screen.queryByLabelText(t.export.cover)).toBeNull();
    await waitFor(() =>
      expect(lastTarget(calls)).toEqual({ kind: "audio", format: "wav", range: { start: 0, end: 10 * S } }),
    );
    fireEvent.mouseDown(screen.getByRole("tab", { name: t.export.targets.still }));
    await waitFor(() => expect(screen.queryByLabelText(t.export.range)).toBeNull());
    expect(screen.queryByLabelText(t.export.cover)).toBeNull();
  });

  it("embeds the frame at the playhead as the cover, with the YouTube hint", async () => {
    playheadStore.setState({ time: 4 * S });
    const calls = setup();
    await screen.findByRole("dialog");
    expect(screen.queryByText(t.export.coverHint)).toBeNull();
    fireEvent.change(screen.getByLabelText(t.export.cover), { target: { value: "frame" } });
    expect(screen.getByText(t.export.coverHint)).toBeTruthy();
    expect(screen.getByLabelText(t.export.coverTime)).toHaveProperty("value", "00:00:04:00");
    await waitFor(() => expect(lastTarget(calls)).toMatchObject({ cover: { kind: "frame", time: 4 * S } }));

    playheadStore.setState({ time: 6 * S });
    fireEvent.click(screen.getByRole("button", { name: t.export.setCoverFromPlayhead }));
    await waitFor(() => expect(lastTarget(calls)).toMatchObject({ cover: { kind: "frame", time: 6 * S } }));
  });

  /** Opens the dialog with a frame cover and presses "Suggest frames". */
  async function suggest(calls: Setup) {
    await screen.findByRole("dialog");
    fireEvent.change(screen.getByLabelText(t.export.cover), { target: { value: "frame" } });
    fireEvent.click(screen.getByRole("button", { name: t.export.coverSuggestions.suggest }));
    return calls;
  }

  it("suggests frames of the exported range and uses the clicked one", async () => {
    const ranges: unknown[] = [];
    setRangeEnd("in", 2 * S);
    setRangeEnd("out", 7 * S);
    const calls = await suggest(setup({ suggestCovers: ({ range }) => (ranges.push(range), "search-1") }));
    await waitFor(() => expect(ranges).toEqual([{ start: 2 * S, end: 7 * S }]));
    const button = screen.getByRole("button", { name: t.export.coverSuggestions.suggest });
    expect(button).toHaveProperty("disabled", true);
    act(() => coverSearchProgress({ jobId: "search-1", stage: "choosingCover", progress: 0.4 }));
    expect(screen.getByText(t.export.coverSuggestions.searching(40))).toBeTruthy();

    rememberCovers({
      jobId: "search-1",
      covers: [
        { time: 5 * S, hasFace: true },
        { time: 3 * S, hasFace: false },
      ],
    });
    act(() => jobResults.finished({ jobId: "search-1", result: { Ok: null } }));
    const second = await screen.findByRole("button", {
      name: t.export.coverSuggestions.useFrame("00:00:03:00"),
    });
    expect(screen.getAllByTestId("export-cover-suggestion")).toHaveLength(2);
    expect(second.querySelector("img")?.getAttribute("src")).toContain("cover-suggestion/search-1/1");
    expect(button).toHaveProperty("disabled", false);
    expect(second.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(second);
    expect(second.getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByLabelText(t.export.coverTime)).toHaveProperty("value", "00:00:03:00");
    await waitFor(() => expect(lastTarget(calls)).toMatchObject({ cover: { kind: "frame", time: 3 * S } }));
  });

  it("says when no frame is good enough, and why a search failed", async () => {
    let job = 0;
    await suggest(setup({ suggestCovers: () => `none-${++job}` }));
    await waitFor(() => expect(useCoverSuggestionStore.getState().search?.id).toBe("none-1"));
    rememberCovers({ jobId: "none-1", covers: [] });
    act(() => jobResults.finished({ jobId: "none-1", result: { Ok: null } }));
    expect(await screen.findByText(t.export.coverSuggestions.none)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: t.export.coverSuggestions.suggest }));
    await waitFor(() => expect(useCoverSuggestionStore.getState().search?.id).toBe("none-2"));
    const error: IpcError = { kind: "unavailable", message: "media offline" };
    act(() => jobResults.finished({ jobId: "none-2", result: { Err: error } }));
    expect((await screen.findByRole("alert")).textContent).toBe(
      t.export.coverSuggestions.failed(describeError(error)),
    );
  });

  it("stops the search when the dialog closes", async () => {
    const cancelled: string[] = [];
    await suggest(
      setup({ suggestCovers: () => "search-9", cancelJob: ({ id }) => (cancelled.push(id), null) }),
    );
    await waitFor(() => expect(useCoverSuggestionStore.getState().search?.id).toBe("search-9"));
    act(() => useExportStore.setState({ dialogOpen: false }));
    await waitFor(() => expect(cancelled).toEqual(["search-9"]));
    expect(useCoverSuggestionStore.getState()).toMatchObject({ search: null, found: null });
  });

  it("asks for a cover image and sends the chosen file", async () => {
    vi.mocked(openDialog).mockResolvedValue("D:\\Covers\\thumb.png");
    const calls = setup();
    await screen.findByRole("dialog");
    fireEvent.change(screen.getByLabelText(t.export.cover), { target: { value: "image" } });
    expect(screen.getByText(t.export.formErrors.cover)).toBeTruthy();
    expect(screen.getByText(t.export.noCoverImage)).toBeTruthy();
    expect(startButton()).toHaveProperty("disabled", true);

    fireEvent.click(screen.getByRole("button", { name: t.export.chooseCover }));
    expect(await screen.findByText("thumb.png")).toBeTruthy();
    await waitFor(() =>
      expect(lastTarget(calls)).toMatchObject({ cover: { kind: "image", path: "D:\\Covers\\thumb.png" } }),
    );
    expect(vi.mocked(openDialog)).toHaveBeenCalledWith(
      expect.objectContaining({
        multiple: false,
        directory: false,
        filters: [expect.objectContaining({ extensions: ["jpg", "jpeg", "png", "webp", "bmp"] })],
      }),
    );
  });

  it("shows coverMissing from Rust as a blocking issue", async () => {
    setup({}, result([{ kind: "coverMissing" }], false));
    expect(await screen.findByText(t.export.issues.coverMissing)).toBeTruthy();
    expect(startButton()).toHaveProperty("disabled", true);
  });

  it("defaults to the Square preset on a square canvas", async () => {
    const state = projectState([]);
    const settings = { ...state.project.settings, width: 1080, height: 1080 };
    useProjectStore.setState({ state: { ...state, project: { ...state.project, settings } } });
    setup();
    await screen.findByRole("dialog");
    expect(screen.getByLabelText(t.export.preset)).toHaveProperty("value", "square");
  });

  it("saves the video fields as a preset, replaces it by name after asking and deletes it", async () => {
    const calls = setup();
    await screen.findByRole("dialog");
    fireEvent.click(screen.getByRole("button", { name: t.export.custom }));
    fireEvent.change(screen.getByLabelText(t.export.frameRate), { target: { value: "60/1" } });
    const select = screen.getByLabelText<HTMLSelectElement>(t.export.preset);
    expect(select.value).toBe("custom");

    fireEvent.click(screen.getByRole("button", { name: t.export.savePreset }));
    fireEvent.change(screen.getByLabelText(t.export.presetName), { target: { value: "  " } });
    fireEvent.click(screen.getByRole("button", { name: t.export.savePresetConfirm }));
    expect(screen.getByText(t.export.presetNameInvalid)).toBeTruthy();
    fireEvent.change(screen.getByLabelText(t.export.presetName), { target: { value: " Vlog 60 " } });
    fireEvent.click(screen.getByRole("button", { name: t.export.savePresetConfirm }));

    const saved = within(select).getByRole<HTMLOptionElement>("option", { name: "Vlog 60" });
    expect(select.value).toBe(saved.value);
    const stored = JSON.parse(window.localStorage.getItem("export.userPresets.v1") ?? "[]") as unknown;
    expect(stored).toMatchObject([{ name: "Vlog 60", choice: { frameRate: { num: 60, den: 1 } } }]);

    // Another preset, then the saved one again restores its fields.
    fireEvent.change(select, { target: { value: "youtube4k" } });
    fireEvent.change(select, { target: { value: saved.value } });
    await waitFor(() =>
      expect(videoOf(calls.checks.at(-1)?.target)).toMatchObject({
        resolution: "p1080",
        frameRate: { num: 60, den: 1 },
      }),
    );

    // The same name in another case: asks, then replaces.
    fireEvent.change(screen.getByLabelText(t.export.quality), { target: { value: "high" } });
    fireEvent.click(screen.getByRole("button", { name: t.export.savePreset }));
    fireEvent.change(screen.getByLabelText(t.export.presetName), { target: { value: "VLOG 60" } });
    fireEvent.click(screen.getByRole("button", { name: t.export.savePresetConfirm }));
    expect(screen.getByText(t.export.replacePresetQuestion("Vlog 60"))).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: t.export.replacePreset }));
    expect(within(select).getByRole("option", { name: "VLOG 60" })).toBeTruthy();
    expect(within(select).queryByRole("option", { name: "Vlog 60" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: t.export.deletePresetLabel("VLOG 60") }));
    expect(within(select).queryByRole("option", { name: "VLOG 60" })).toBeNull();
    expect(window.localStorage.getItem("export.userPresets.v1")).toBe("[]");
    expect(select.value).toBe("custom");
  });

  it("lists presets saved earlier and drops unreadable ones", async () => {
    const choice = { codec: "h264", resolution: "p2160", frameRate: null, quality: "high", encoder: null };
    window.localStorage.setItem(
      "export.userPresets.v1",
      JSON.stringify([
        { id: "a", name: "Old", choice: { ...choice, codec: "av1" }, customMbps: null },
        { id: "b", name: "Archive", choice, customMbps: null },
      ]),
    );
    setup();
    await screen.findByRole("dialog");
    const select = screen.getByLabelText(t.export.preset);
    expect(within(select).getByRole("option", { name: "Archive" })).toBeTruthy();
    expect(within(select).queryByRole("option", { name: "Old" })).toBeNull();
  });
});
