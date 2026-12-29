import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type MetadataPatch_Deserialize as MetadataPatch, type MetadataView, mockCommands } from "@/bindings";
import { S } from "@/features/inspector/testProject";
import { t } from "@/i18n";

import { VideoDetails } from "./VideoDetails";

const td = t.export.details;
const none: MetadataView = {
  title: "",
  description: "",
  hashtags: [],
  chapters: [],
  uploadText: "",
  issues: [],
};
const written: MetadataView = {
  title: "Tatry",
  description: "Dwa dni.",
  hashtags: ["góry"],
  chapters: [{ start: 0, timestamp: "00:00", title: "Start" }],
  uploadText: "Dwa dni.\n\n00:00 Start\n\n#góry",
  issues: ["tooFewChapters"],
};

const field = (label: string) => screen.getByLabelText<HTMLInputElement | HTMLTextAreaElement>(label);
const type = (label: string, value: string) => fireEvent.change(field(label), { target: { value } });

let patches: MetadataPatch[];
const writeText = vi.fn<(text: string) => Promise<void>>();
const write = vi.fn<(items: { data: Record<string, Promise<Blob>> }[]) => Promise<void>>();

beforeEach(() => {
  patches = [];
  writeText.mockReset().mockResolvedValue();
  write.mockReset().mockResolvedValue();
  Object.defineProperty(navigator, "clipboard", { value: { writeText, write }, configurable: true });
  vi.stubGlobal(
    "ClipboardItem",
    class {
      constructor(readonly data: Record<string, Promise<Blob>>) {}
    },
  );
  mockCommands({
    setProjectMetadata: ({ patch }) => {
      patches.push(patch);
      return { ...written, uploadText: "saved text" };
    },
  });
});

afterEach(() => vi.unstubAllGlobals());

describe("VideoDetails", () => {
  it("is folded while empty and opens when an AI client writes the texts", () => {
    const { rerender } = render(<VideoDetails details={none} partOnly={false} />);
    expect(screen.queryByLabelText(td.title)).toBeNull();
    rerender(<VideoDetails details={written} partOnly={false} />);
    expect(field(td.title).value).toBe("Tatry");
    expect(field(td.chapters).value).toBe("00:00 Start");
    expect(field(td.hashtags).value).toBe("#góry");
    expect(screen.getByText(td.issues.tooFewChapters)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: td.section }));
    expect(screen.queryByLabelText(td.title)).toBeNull();
  });

  it("saves a field once, when it is left, and nothing when it did not change", async () => {
    render(<VideoDetails details={written} partOnly={false} />);
    type(td.title, "Ta");
    type(td.title, "Tatry zimą");
    expect(patches).toEqual([]);
    fireEvent.blur(field(td.title));
    fireEvent.blur(field(td.title));
    type(td.description, "x");
    type(td.description, "Dwa dni.");
    fireEvent.blur(field(td.description));
    type(td.hashtags, "#góry, śnieg");
    fireEvent.keyDown(field(td.hashtags), { key: "Enter" });
    await waitFor(() => expect(patches).toEqual([{ title: "Tatry zimą" }, { hashtags: ["góry", "śnieg"] }]));
  });

  it("explains a chapter line it cannot read and keeps it", async () => {
    render(<VideoDetails details={written} partOnly />);
    expect(screen.getByText(td.chaptersRange)).toBeTruthy();
    type(td.chapters, "00:00 Start\nSzlak");
    fireEvent.blur(field(td.chapters));
    expect(screen.getByRole("alert").textContent).toBe(td.badChapterLine(2));
    expect(field(td.chapters).value).toBe("00:00 Start\nSzlak");
    expect(patches).toEqual([]);
    type(td.chapters, "00:00 Start\n00:10 Szlak");
    expect(screen.queryByRole("alert")).toBeNull();
    fireEvent.blur(field(td.chapters));
    await waitFor(() =>
      expect(patches).toEqual([
        {
          chapters: [
            { start: 0, title: "Start" },
            { start: 10 * S, title: "Szlak" },
          ],
        },
      ]),
    );
  });

  it("saves what was typed when the dialog closes", async () => {
    const { unmount } = render(<VideoDetails details={written} partOnly={false} />);
    type(td.title, "Nowy");
    unmount();
    await waitFor(() => expect(patches).toEqual([{ title: "Nowy" }]));
  });

  it("copies the texts, with an edit that is still being saved", async () => {
    render(<VideoDetails details={written} partOnly={false} />);
    const copy = (name: string) =>
      act(async () => {
        fireEvent.click(screen.getByRole("button", { name }));
        await Promise.resolve();
      });
    await copy(td.copyTitle);
    expect(writeText).toHaveBeenLastCalledWith("Tatry");
    await copy(td.copyDescription);
    expect(writeText).toHaveBeenLastCalledWith(written.uploadText);
    type(td.description, "Nowy opis");
    fireEvent.blur(field(td.description));
    // In the click itself, before the save has answered.
    fireEvent.click(screen.getByRole("button", { name: td.copyDescription }));
    expect(write).toHaveBeenCalledOnce();
    const blob = await write.mock.calls[0]?.[0][0]?.data["text/plain"];
    expect(blob?.size).toBe("saved text".length);
  });
});
