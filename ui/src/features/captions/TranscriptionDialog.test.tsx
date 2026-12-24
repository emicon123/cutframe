import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { mockCommands, type SpeechModelInfo_Serialize } from "@/bindings";
import { projectState, track } from "@/features/inspector/testProject";
import { formatBytes } from "@/features/preferences/preferences";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";
import { useToastStore } from "@/stores/toastStore";
import { useUiStore } from "@/stores/uiStore";

import { finishTranscription, rememberReport, transcriptionProgress } from "./captionActions";
import { openTranscriptionDialog, useCaptionStore } from "./captionStore";
import { presetStyle } from "./presets";
import { TranscriptionDialog } from "./TranscriptionDialog";

const tt = t.captions.transcription;
let calls: [string, unknown][];
let startResult: () => string;

const MODELS: SpeechModelInfo_Serialize[] = [
  { model: "accurate", bytes: "601882624", downloaded: false, partialBytes: null },
  { model: "fast", bytes: "276824064", downloaded: true, partialBytes: null },
];

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);

async function open(fresh = true) {
  useProjectStore.setState({ state: projectState([track("main", "video", [])]) });
  if (fresh) openTranscriptionDialog();
  render(<TranscriptionDialog />);
  await settle();
}

function pickModel(model: "accurate" | "fast") {
  fireEvent.change(screen.getByLabelText(tt.model), { target: { value: model } });
}

beforeEach(() => {
  calls = [];
  startResult = () => "job-1";
  mockCommands({
    listSpeechModels: () => MODELS,
    startTranscription: (args) => {
      calls.push(["startTranscription", args]);
      return startResult();
    },
    cancelJob: (args) => (calls.push(["cancelJob", args]), null),
    deleteSpeechModel: (args) => (calls.push(["deleteSpeechModel", args]), null),
    setPreviewVisible: () => undefined,
  });
});

afterEach(() => {
  useCaptionStore.setState({ dialogOpen: false, job: null, track: null });
  useProjectStore.setState({ state: null });
  useUiStore.setState({ leftTab: "media" });
});

describe("TranscriptionDialog (F3.01)", () => {
  it("shows each model's size and whether it is downloaded", async () => {
    await open();
    const options = screen.getAllByRole("option").map((option) => option.textContent);
    expect(options).toContain(tt.modelOption(tt.models.accurate, formatBytes("601882624"), tt.notDownloaded));
    expect(options).toContain(tt.modelOption(tt.models.fast, formatBytes("276824064"), tt.downloaded));
  });

  it("asks before downloading a missing model, then starts with the download allowed", async () => {
    await open();
    fireEvent.change(screen.getByLabelText(tt.language), { target: { value: "pl" } });
    fireEvent.click(screen.getByRole("button", { name: tt.start }));
    expect(screen.getByText(tt.consent(formatBytes("601882624")))).toBeTruthy();
    expect(sent("startTranscription")).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: tt.downloadAndStart }));
    await settle();
    expect(sent("startTranscription")).toEqual([
      {
        settings: {
          model: "accurate",
          language: "pl",
          style: presetStyle("clean"),
          positionY: 0.38,
          maxChars: 32,
          allowDownload: true,
          keepFillers: false,
        },
      },
    ]);
    expect(useCaptionStore.getState().job?.id).toBe("job-1");
  });

  it("starts at once with a downloaded model, without the download allowed", async () => {
    await open();
    pickModel("fast");
    fireEvent.change(screen.getByLabelText(tt.language), { target: { value: "auto" } });
    fireEvent.click(screen.getByRole("button", { name: tt.start }));
    await settle();
    expect(sent("startTranscription")).toMatchObject([
      { settings: { model: "fast", language: null, allowDownload: false } },
    ]);
  });

  it("keeps filler words only when asked, and only in Polish and English", async () => {
    const sentKeep = () =>
      sent("startTranscription").map((args) => (args as { settings: { keepFillers: boolean } }).settings);
    openTranscriptionDialog({ keepFillers: true });
    await open(false);
    pickModel("fast");
    const box = screen.getByLabelText<HTMLInputElement>(tt.keepFillers);
    fireEvent.change(screen.getByLabelText(tt.language), { target: { value: "de" } });
    expect(box.checked).toBe(false);
    expect(box.disabled).toBe(true);
    expect(screen.getByText(tt.keepFillersLanguages)).toBeTruthy();
    fireEvent.change(screen.getByLabelText(tt.language), { target: { value: "pl" } });
    expect(box.checked).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: tt.start }));
    await settle();
    expect(sentKeep()).toMatchObject([{ keepFillers: true }]);
  });

  it("starts without filler words from every other entry point", async () => {
    openTranscriptionDialog({ keepFillers: true });
    openTranscriptionDialog();
    await open(false);
    expect(screen.getByLabelText<HTMLInputElement>(tt.keepFillers).checked).toBe(false);
  });

  it("explains a busy transcription", async () => {
    startResult = () => {
      // Rust's IpcError arrives as a plain object, not an Error.
      // eslint-disable-next-line @typescript-eslint/only-throw-error
      throw { kind: "busy", message: "a transcription runs" };
    };
    await open();
    pickModel("fast");
    fireEvent.click(screen.getByRole("button", { name: tt.start }));
    await settle();
    expect(screen.getByRole("alert").textContent).toBe(tt.busy);
    expect(useCaptionStore.getState().job).toBeNull();
  });

  it("deletes a downloaded model", async () => {
    await open();
    pickModel("fast");
    fireEvent.click(screen.getByRole("button", { name: tt.deleteModelLabel(tt.models.fast) }));
    await settle();
    expect(sent("deleteSpeechModel")).toEqual([{ model: "fast" }]);
  });

  it("shows the running job's stage and progress, and cancels it", async () => {
    useCaptionStore.setState({ job: { id: "job-1", stage: null, progress: null, cancelling: false } });
    await open();
    act(() => transcriptionProgress({ jobId: "job-1", stage: "transcribing", progress: 0.25 }));
    act(() => transcriptionProgress({ jobId: "other", stage: "probing", progress: 0.9 }));
    expect(screen.getByText(t.mediaBin.job.stages.transcribing)).toBeTruthy();
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("25");
    fireEvent.click(screen.getByRole("button", { name: tt.cancelJob }));
    await settle();
    expect(sent("cancelJob")).toEqual([{ id: "job-1" }]);
    expect(screen.getByRole("button", { name: tt.cancelling }).hasAttribute("disabled")).toBe(true);
  });
});

describe("finishTranscription", () => {
  const toasts = () => useToastStore.getState().toasts.map((toast) => toast.text);

  it("reports the added captions and opens the captions panel on the new track", () => {
    useCaptionStore.setState({
      dialogOpen: true,
      job: { id: "j", stage: null, progress: null, cancelling: false },
    });
    rememberReport({ jobId: "j", track: "cap", captions: 12, language: "pl" });
    finishTranscription("j", null);
    expect(toasts()).toEqual([tt.done(12)]);
    expect(useCaptionStore.getState()).toMatchObject({ job: null, dialogOpen: false, track: "cap" });
    expect(useUiStore.getState().leftTab).toBe("captions");
  });

  it("says when nothing was recognised", () => {
    rememberReport({ jobId: "j", track: null, captions: 0, language: "pl" });
    finishTranscription("j", null);
    expect(toasts()).toEqual([tt.nothing]);
  });

  it("translates a failure and stays quiet on a cancel", () => {
    finishTranscription("j", { kind: "cancelled", message: "cancelled" });
    expect(toasts()).toEqual([]);
    finishTranscription("k", { kind: "network", message: "timeout" });
    expect(useToastStore.getState().toasts[0]).toMatchObject({
      text: tt.failed,
      detail: t.errors.kinds.network,
    });
  });
});
