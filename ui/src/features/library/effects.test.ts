import { mockConvertFileSrc } from "@tauri-apps/api/mocks";
import { describe, expect, it } from "vitest";

import type { EffectInfo_Serialize, EffectKind } from "@/bindings";

import {
  animationSlotFor,
  beginLibraryDrag,
  categoriesOf,
  effectPreviewUrl,
  kindsOf,
  LIBRARY_MIME,
  localized,
  readLibraryDrag,
  visibleEffects,
  withFavorite,
} from "./effects";

type Effect = EffectInfo_Serialize;

function effect(
  id: string,
  kind: EffectKind,
  category: string,
  name: Record<string, string>,
  tags: Record<string, string[]> = {},
): Effect {
  return {
    id,
    version: 1,
    kind,
    category,
    name,
    description: null,
    tags,
    params: [],
    preview: null,
    defaultDuration: null,
    looping: false,
    textOnly: false,
    matte: false,
    faces: false,
    slots: [],
    hidden: false,
  };
}

const WARM = effect(
  "warm-film",
  "filter",
  "warm",
  { en: "Warm film", pl: "Ciepły film" },
  { en: ["soft", "vintage"], pl: ["miękki"] },
);
const BLUR = effect(
  "gaussian-blur",
  "effect",
  "blur",
  { en: "Blur", pl: "Rozmycie" },
  { en: ["soft", "defocus"] },
);
const VINTAGE = effect("old-tv", "filter", "vintage", { en: "Old TV" }, { en: ["retro"] });

const FILTER = {
  kind: "filter" as const,
  category: null,
  query: "",
  favorites: [],
  favouritesOnly: false,
  locale: "en" as const,
};

describe("localized", () => {
  it("uses the locale, then English, then the first text", () => {
    expect(localized({ en: "Warm film", pl: "Ciepły film" }, "pl")).toBe("Ciepły film");
    expect(localized({ en: "Warm film" }, "pl")).toBe("Warm film");
    expect(localized({ de: "Warmer Film" }, "pl")).toBe("Warmer Film");
    expect(localized({}, "en")).toBe("");
  });
});

describe("kindsOf", () => {
  it("lists the kinds in tab order, only the ones with a package", () => {
    expect(kindsOf([BLUR, WARM, VINTAGE])).toEqual(["filter", "effect"]);
    expect(kindsOf([])).toEqual([]);
    expect(kindsOf([effect("fade", "animation", "fade", { en: "Fade" })])).toEqual(["animation"]);
  });
});

describe("categoriesOf", () => {
  it("uses the design order, then an unknown key alphabetically", () => {
    const newer = effect("hologram", "effect", "zzz-hologram", { en: "Hologram" });
    expect(categoriesOf([BLUR, WARM, VINTAGE], "filter")).toEqual(["warm", "vintage"]);
    expect(categoriesOf([BLUR, newer], "effect")).toEqual(["blur", "zzz-hologram"]);
    expect(categoriesOf([WARM], "effect")).toEqual([]);
  });
});

describe("visibleEffects", () => {
  it("keeps only the tab's kind and the chosen category", () => {
    expect(visibleEffects([WARM, BLUR, VINTAGE], FILTER)).toEqual([WARM, VINTAGE]);
    expect(visibleEffects([WARM, BLUR, VINTAGE], { ...FILTER, category: "vintage" })).toEqual([VINTAGE]);
  });

  it("searches the localized name and tags, case-insensitively, with every term", () => {
    expect(visibleEffects([WARM, BLUR, VINTAGE], { ...FILTER, query: "CIEPŁY", locale: "pl" })).toEqual([
      WARM,
    ]);
    expect(visibleEffects([WARM, BLUR, VINTAGE], { ...FILTER, query: "  old   tv " })).toEqual([VINTAGE]);
    // No Polish tags: the English ones are searched too (design §7).
    expect(visibleEffects([BLUR], { ...FILTER, kind: "effect", query: "defocus", locale: "pl" })).toEqual([
      BLUR,
    ]);
    expect(visibleEffects([WARM, BLUR, VINTAGE], { ...FILTER, query: "warm blur" })).toEqual([]);
  });

  it("shows favourites only when asked", () => {
    const filter = { ...FILTER, favouritesOnly: true, favorites: ["old-tv"] };
    expect(visibleEffects([WARM, BLUR, VINTAGE], filter)).toEqual([VINTAGE]);
    expect(visibleEffects([WARM, BLUR, VINTAGE], { ...filter, favouritesOnly: false })).toEqual([
      WARM,
      VINTAGE,
    ]);
  });

  it("combines search, category and favourites", () => {
    const filter = {
      ...FILTER,
      category: "warm",
      query: "film",
      favouritesOnly: true,
      favorites: ["warm-film"],
    };
    expect(visibleEffects([WARM, BLUR, VINTAGE], filter)).toEqual([WARM]);
  });
});

describe("withFavorite", () => {
  it("adds at the end and removes in place", () => {
    expect(withFavorite([], "warm-film")).toEqual(["warm-film"]);
    expect(withFavorite(["a", "b"], "c")).toEqual(["a", "b", "c"]);
    expect(withFavorite(["a", "b", "c"], "b")).toEqual(["a", "c"]);
  });
});

describe("library drag", () => {
  function transfer() {
    const data = new Map<string, string>();
    return {
      effectAllowed: "none",
      setData: (type: string, value: string) => void data.set(type, value),
      getData: (type: string) => data.get(type) ?? "",
    };
  }

  it("puts a typed payload on the drag", () => {
    const data = transfer();
    beginLibraryDrag(data as unknown as DataTransfer, WARM);
    expect(data.effectAllowed).toBe("copy");
    expect(JSON.parse(data.getData(LIBRARY_MIME))).toEqual({
      kind: "filter",
      effectId: "warm-film",
    });
    expect(readLibraryDrag(data)).toEqual({ kind: "filter", effectId: "warm-film" });
  });

  it("ignores other applications' drags", () => {
    const data = transfer();
    data.setData("text/plain", "hello");
    expect(readLibraryDrag(data)).toBeNull();
    data.setData(LIBRARY_MIME, "not json");
    expect(readLibraryDrag(data)).toBeNull();
    data.setData(LIBRARY_MIME, JSON.stringify({ kind: "sticker", effectId: "x" }));
    expect(readLibraryDrag(data)).toBeNull();
    data.setData(LIBRARY_MIME, JSON.stringify({ kind: "effect" }));
    expect(readLibraryDrag(data)).toBeNull();
  });
});

describe("effectPreviewUrl", () => {
  it("builds the immutable media route with the package version", () => {
    mockConvertFileSrc("windows");
    expect(effectPreviewUrl("warm-film", { frames: 8, version: "2" })).toBe(
      "http://media.localhost/effect/warm-film/preview?v=2",
    );
  });
});

describe("animationSlotFor", () => {
  it("is the animation package's first slot, null for the other kinds", () => {
    expect(animationSlotFor({ kind: "animation", slots: ["out"] })).toBe("out");
    expect(animationSlotFor({ kind: "animation", slots: ["combo"] })).toBe("combo");
    expect(animationSlotFor({ kind: "animation", slots: [] })).toBeNull();
    expect(animationSlotFor({ kind: "filter", slots: ["in"] })).toBeNull();
    expect(animationSlotFor({ kind: "effect", slots: [] })).toBeNull();
  });
});
