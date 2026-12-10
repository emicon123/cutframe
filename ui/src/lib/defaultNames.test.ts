import { describe, expect, it } from "vitest";

import { en } from "@/i18n/en";
import { pl } from "@/i18n/pl";

import { displayProjectName, displayTrackName } from "./defaultNames";

describe("default names", () => {
  it("translate the names Rust gives new projects and tracks", () => {
    expect(displayProjectName("Untitled project", pl)).toBe("Projekt bez nazwy");
    expect(displayTrackName("Video 1", pl)).toBe("Wideo 1");
    expect(displayTrackName("Captions 2", pl)).toBe("Napisy 2");
    expect(displayTrackName("Text", pl)).toBe("Tekst");
  });

  it("keep names the user typed", () => {
    expect(displayProjectName("Holiday", pl)).toBe("Holiday");
    expect(displayTrackName("Video intro", pl)).toBe("Video intro");
    expect(displayTrackName("My Video 1", pl)).toBe("My Video 1");
  });

  it("are unchanged in English", () => {
    expect(displayProjectName("Untitled project", en)).toBe("Untitled project");
    expect(displayTrackName("Audio 3", en)).toBe("Audio 3");
  });
});
