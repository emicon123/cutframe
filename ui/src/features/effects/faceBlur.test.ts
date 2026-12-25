import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type EffectInfo_Serialize, mockCommands } from "@/bindings";
import { clip, media, track, visual } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { pl } from "@/i18n/pl";
import { useToastStore } from "@/stores/toastStore";

import {
  canBlurFaces,
  disabledReason,
  type FaceBlurJob,
  faceBlurProgress,
  finishFaceBlur,
  foundToast,
  rememberFaceBlurReport,
  rememberFacesFound,
  reportToast,
  startFaceBlur,
  startFindFaces,
  strengthRange,
  useFaceBlurStore,
} from "./faceBlur";

const tf = t.inspector.faceBlur;
const JOB: FaceBlurJob = { id: "job-1", action: "blur", clip: "c", progress: null, cancelling: false };

const item = (
  overrides: { locked?: boolean; kind?: "video" | "audio" | "image"; offline?: boolean } = {},
) => {
  const file = media("v", overrides.kind ?? "video");
  if (overrides.offline) file.status = "offline";
  return {
    clip: clip("c", { visual: overrides.kind === "audio" ? null : visual() }),
    track: track("t", "video", [], overrides.locked ?? false),
    media: file,
  };
};

const toasts = () =>
  useToastStore.getState().toasts.map(({ tone, text, detail }) => ({ tone, text, detail }));
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  useFaceBlurStore.setState({ job: null, mode: "blur", strength: null });
});

afterEach(() => {
  vi.restoreAllMocks();
  useFaceBlurStore.setState({ job: null, mode: "blur", strength: null });
});

describe("face blur texts", () => {
  it("counts the blurred faces in English and Polish", () => {
    expect(tf.blurred(1)).toBe("Blurred 1 face");
    expect(tf.blurred(3)).toBe("Blurred 3 faces");
    const pf = pl.inspector.faceBlur;
    expect(pf.blurred(1)).toBe("Rozmyto 1 twarz");
    expect(pf.blurred(3)).toBe("Rozmyto 3 twarze");
    expect(pf.blurred(5)).toBe("Rozmyto 5 twarzy");
    expect(pf.blurred(22)).toBe("Rozmyto 22 twarze");
    expect(pf.skipped(2)).toContain("Pominięto jeszcze 2 twarze");
  });

  it("turns a report into a toast, with the skipped faces as detail", () => {
    const report = { jobId: "j", clip: "c", effects: ["e1", "e2"], skipped: 0 };
    expect(reportToast(report)).toEqual({ tone: "success", text: tf.blurred(2), detail: undefined });
    expect(reportToast({ ...report, skipped: 3 })).toEqual({
      tone: "success",
      text: tf.blurred(2),
      detail: tf.skipped(3),
    });
    expect(reportToast({ ...report, effects: [] })).toEqual({ tone: "info", text: tf.noFaces });
  });
});

describe("face blur availability", () => {
  it("is offered for clips with a video or image picture only", () => {
    expect(canBlurFaces(item())).toBe(true);
    expect(canBlurFaces(item({ kind: "image" }))).toBe(true);
    expect(canBlurFaces(item({ kind: "audio" }))).toBe(false);
    expect(canBlurFaces({ ...item(), media: null })).toBe(false);
  });

  it("explains why it cannot start", () => {
    expect(disabledReason(item(), null)).toBeNull();
    expect(disabledReason(item(), JOB)).toBe(tf.running);
    expect(disabledReason(item({ locked: true }), null)).toBe(t.errors.kinds.trackLocked);
    expect(disabledReason(item({ offline: true }), null)).toBe(tf.offline);
  });

  it("takes the strength range from the catalog, with the manifest's as fallback", () => {
    expect(strengthRange(null)).toEqual({ min: 0.005, max: 0.15, step: 0.001, default: 0.04 });
    const info = {
      id: "privacy-blur",
      params: [
        {
          id: "strength",
          name: { en: "Strength" },
          spec: { type: "float", min: 0.01, max: 0.2, step: 0.01 },
          default: 0.05,
          animatable: true,
          ui: "slider",
          unit: "fraction",
        },
      ],
    } as unknown as EffectInfo_Serialize;
    expect(strengthRange([info])).toEqual({ min: 0.01, max: 0.2, step: 0.01, default: 0.05 });
  });
});

describe("face blur job", () => {
  it("starts with the remembered mode and strength and follows progress of its own job", async () => {
    const calls: unknown[] = [];
    mockCommands({ startFaceBlur: (args) => (calls.push(args), "job-1") });
    useFaceBlurStore.setState({ mode: "mosaic", strength: 0.1 });
    await startFaceBlur("c", 0.04);
    expect(calls).toEqual([{ request: { clip: "c", mode: "mosaic", strength: 0.1 } }]);
    expect(useFaceBlurStore.getState().job).toEqual(JOB);
    faceBlurProgress({ jobId: "other", stage: "probing", progress: 0.9 });
    faceBlurProgress({ jobId: "job-1", stage: "detectingFaces", progress: 0.42 });
    expect(useFaceBlurStore.getState().job?.progress).toBe(0.42);
  });

  it("shows an immediate failure as a toast and starts nothing", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    mockCommands({
      // Tauri rejects a failed command with the serialized `IpcError` itself, not an `Error`.
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- see above
      startFaceBlur: () => Promise.reject({ kind: "busy", message: "busy" }),
    });
    await startFaceBlur("c", 0.04);
    await settle();
    expect(useFaceBlurStore.getState().job).toBeNull();
    expect(toasts()).toEqual([{ tone: "error", text: tf.failed, detail: tf.running }]);
  });

  it("toasts the report at the end and clears the job", () => {
    useFaceBlurStore.setState({ job: JOB });
    rememberFaceBlurReport({ jobId: "job-1", clip: "c", effects: ["e1"], skipped: 0 });
    finishFaceBlur("job-1", null);
    expect(useFaceBlurStore.getState().job).toBeNull();
    expect(toasts()).toEqual([{ tone: "success", text: tf.blurred(1), detail: undefined }]);
  });

  it("finds faces to choose from, and warns when somebody can be listed twice (task 0775)", async () => {
    const calls: unknown[] = [];
    mockCommands({ startFindFaces: (args) => (calls.push(args), "job-1") });
    await startFindFaces("c");
    expect(calls).toEqual([{ clip: "c" }]);
    expect(useFaceBlurStore.getState().job).toEqual({ ...JOB, action: "find" });
    const report = { jobId: "job-1", clip: "c", faces: ["f1", "f2"], added: 2, skipped: 0, meetings: 1 };
    rememberFacesFound(report);
    finishFaceBlur("job-1", null);
    expect(toasts()).toEqual([{ tone: "success", text: tf.found(2), detail: tf.meetings }]);
    expect(foundToast({ ...report, meetings: 0 }).detail).toBeUndefined();
    expect(foundToast({ ...report, skipped: 3 }).detail).toBe(`${tf.meetings} ${tf.leftOut(3)}`);
    expect(foundToast({ ...report, faces: [] })).toEqual({ tone: "info", text: tf.noFaces });
    expect(pl.inspector.faceBlur.found(5)).toBe("Znaleziono 5 twarzy");
  });

  it("says nothing after a cancel and shows other failures", () => {
    useFaceBlurStore.setState({ job: JOB });
    finishFaceBlur("job-1", { kind: "cancelled", message: "" });
    expect(useFaceBlurStore.getState().job).toBeNull();
    expect(toasts()).toEqual([]);
    finishFaceBlur("job-2", { kind: "io", message: "x" });
    expect(toasts()).toEqual([{ tone: "error", text: tf.failed, detail: t.errors.kinds.io }]);
  });
});
