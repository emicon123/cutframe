import { afterEach, describe, expect, it } from "vitest";

import { type AudioSyncReport, mockCommands } from "@/bindings";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { FLICKS_PER_SECOND } from "@/lib/time";
import { useToastStore } from "@/stores/toastStore";

import { canSyncAudio, finishSync, rememberSyncReport, syncByAudio, syncToast } from "./audioSync";

const ts = t.edit.audioSync;
const audio = {} as never;
type Clip = Parameters<typeof canSyncAudio>[0]["tracks"][number]["clips"][number];
const clip = (id: string, extra: Partial<Clip> = {}): Clip => ({ id, link: null, audio, ...extra });
const track = (id: string, clips: Clip[], locked = false) => ({ id, clips, locked });
const project = (...tracks: ReturnType<typeof track>[]) => ({ mainTrack: "main", tracks });
const report = (extra: Partial<AudioSyncReport> = {}): AudioSyncReport => ({
  jobId: "j",
  synced: ["mic"],
  unmatched: [],
  trimmed: 0,
  drift: 0,
  ...extra,
});
const toasts = () => useToastStore.getState().toasts;

afterEach(() => useToastStore.setState({ toasts: [] }));

describe("canSyncAudio (F3.58)", () => {
  it("needs two clips with sound, one of which can move", () => {
    const p = project(
      track("top", [clip("title", { audio: null })]),
      track("main", [clip("a"), clip("b")]),
      track("sound", [clip("mic")]),
    );
    expect(canSyncAudio(p, ["a", "mic"])).toBe(true);
    expect(canSyncAudio(p, ["mic"])).toBe(false);
    expect(canSyncAudio(p, ["a", "title"])).toBe(false);
    // Both are on the main track, where neither can move.
    expect(canSyncAudio(p, ["a", "b"])).toBe(false);
  });

  it("takes linked clips as one and leaves locked ones", () => {
    const linked = [
      track("main", [clip("a", { link: "l", audio: null })]),
      track("s1", [clip("own", { link: "l" })]),
    ];
    expect(canSyncAudio(project(...linked), ["a", "own"])).toBe(false);
    expect(canSyncAudio(project(...linked, track("s2", [clip("mic")])), ["a", "own", "mic"])).toBe(true);
    expect(canSyncAudio(project(...linked, track("s2", [clip("mic")], true)), ["a", "own", "mic"])).toBe(
      false,
    );
  });
});

describe("the result", () => {
  it("names what was synced, cut, left and how far the clocks drift", () => {
    expect(syncToast(report())).toEqual({ tone: "success", text: ts.synced(1), detail: undefined });
    expect(syncToast(report({ trimmed: 1 }))).toMatchObject({ tone: "success", detail: ts.trimmed });
    expect(syncToast(report({ unmatched: ["x"] }))).toMatchObject({ tone: "info", detail: ts.unmatched(1) });
    const drift = FLICKS_PER_SECOND / 20;
    expect(syncToast(report({ drift }))).toMatchObject({ tone: "info", detail: ts.drift(50) });
    expect(syncToast(report({ drift: drift / 5 }))).toMatchObject({ tone: "success" });
    expect(syncToast(report({ synced: [], unmatched: ["mic"] }))).toMatchObject({ text: ts.none });
  });

  it("is one toast after the job, none after a cancel", async () => {
    let asked: unknown;
    mockCommands({ startAudioSync: (args) => ((asked = args), "j") });
    await syncByAudio(["a", "mic"]);
    expect(asked).toEqual({ clips: ["a", "mic"] });
    rememberSyncReport(report());
    jobResults.finished({ jobId: "j", result: { Ok: null } });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(toasts()).toMatchObject([{ text: ts.synced(1) }]);

    finishSync("j", { kind: "cancelled", message: "" });
    expect(toasts()).toHaveLength(1);
    finishSync("j", { kind: "stale", message: "" });
    expect(toasts().at(-1)).toMatchObject({ detail: ts.clipChanged });
  });
});
