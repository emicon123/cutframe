import { afterEach, describe, expect, it, vi } from "vitest";

import { type IpcError, mockCommands } from "@/bindings";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { useToastStore } from "@/stores/toastStore";

import { makeProxies, proxyMakeable, proxyRemovable } from "./proxyActions";

afterEach(() => {
  vi.restoreAllMocks();
  useToastStore.setState({ toasts: [] });
});

const fail = (jobId: string, kind: IpcError["kind"]) =>
  jobResults.finished({ jobId, result: { Err: { kind, message: "test" } } });

const toasts = () => useToastStore.getState().toasts.map(({ text, detail }) => ({ text, detail }));

describe("proxy picks", () => {
  const states = {
    a: "none",
    b: "failed",
    c: "queued",
    d: "generating",
    e: "ready",
    f: "notEligible",
  } as const;
  const all = ["a", "b", "c", "d", "e", "f", "unknown"];

  it("picks what each action applies to", () => {
    expect(proxyMakeable(states, all)).toEqual(["a", "b"]);
    expect(proxyRemovable(states, all)).toEqual(["c", "d", "e"]);
  });
});

describe("makeProxies", () => {
  it("says why a job the user started failed, but not that one was cancelled", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    mockCommands({ generateProxies: () => ["user-1", "user-2"] });
    const done = makeProxies(["a", "b"]);
    fail("user-1", "cancelled");
    fail("user-2", "diskFull");
    await done;
    expect(toasts()).toEqual([{ text: t.mediaBin.proxy.failed, detail: t.errors.kinds.diskFull }]);
  });

  it("stays quiet about automatic jobs", async () => {
    mockCommands({ generateProxies: () => [] });
    await makeProxies(["a"]);
    fail("automatic", "diskFull");
    await Promise.resolve();
    expect(toasts()).toEqual([]);
  });

  it("reports a rejected command", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    mockCommands({
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- an `IpcError`
      generateProxies: () => Promise.reject({ kind: "busy", message: "clearing" }),
    });
    await makeProxies(["a"]);
    expect(toasts()[0]?.text).toBe(t.errors.kinds.busy);
  });
});
