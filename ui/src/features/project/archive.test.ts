import { describe, expect, it } from "vitest";

import { t } from "@/i18n";

import { archiveToast } from "./archive";

const report = (missing: string[]) => ({ jobId: "j", path: "D:\\Trip\\Trip.cutframe", missing });

describe("archiveToast", () => {
  it("offers the folder of a finished archive", () => {
    expect(archiveToast(report([]), null)).toEqual({
      tone: "success",
      text: t.archive.done,
      action: { kind: "exportedFile", path: "D:\\Trip\\Trip.cutframe", revealOnly: true },
    });
  });

  it("names the files that were not found, a few of many", () => {
    expect(archiveToast(report(["a.mp4"]), null)).toMatchObject({
      tone: "error",
      text: t.archive.incomplete(1),
      detail: "a.mp4",
    });
    expect(archiveToast(report(["a", "b", "c", "d"]), null)?.detail).toBe("a, b, c…");
  });

  it("says nothing after a cancel and why after a failure", () => {
    expect(archiveToast(undefined, { kind: "cancelled", message: "" })).toBeNull();
    expect(archiveToast(undefined, { kind: "diskFull", message: "" })).toMatchObject({
      tone: "error",
      text: t.archive.failed,
      detail: t.errors.kinds.diskFull,
    });
  });
});
