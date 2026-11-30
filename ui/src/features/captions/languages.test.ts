import { describe, expect, it } from "vitest";

import {
  AUTO_LANGUAGE,
  initialLanguage,
  languageName,
  languageOptions,
  languageSetting,
  rememberLanguage,
} from "./languages";

const memory = (value: string | null = null) => {
  let stored = value;
  return {
    getItem: () => stored,
    setItem: (_key: string, next: string) => {
      stored = next;
    },
  };
};

describe("languages", () => {
  it("names languages in the UI locale with a capital letter", () => {
    expect(languageName("pl", "pl")).toBe("Polski");
    expect(languageName("pl", "en")).toBe("Polish");
    expect(languageName("de", "en")).toBe("German");
  });

  it("lists the UI locale's language first", () => {
    expect(languageOptions("pl")[0]).toEqual({ code: "pl", name: "Polski" });
    expect(languageOptions("en")[0]?.code).toBe("en");
  });

  it("starts with the last used language, else the UI locale's", () => {
    expect(initialLanguage("pl", memory())).toBe("pl");
    expect(initialLanguage("en", memory("de"))).toBe("de");
    expect(initialLanguage("en", memory(AUTO_LANGUAGE))).toBe(AUTO_LANGUAGE);
    expect(initialLanguage("en", memory("klingon"))).toBe("en");
    expect(initialLanguage("xx", memory())).toBe(AUTO_LANGUAGE);
  });

  it("survives blocked storage", () => {
    const blocked = {
      getItem: () => {
        throw new Error("blocked");
      },
      setItem: () => {
        throw new Error("blocked");
      },
    };
    expect(initialLanguage("pl", blocked)).toBe("pl");
    expect(() => rememberLanguage("de", blocked)).not.toThrow();
  });

  it("remembers the choice", () => {
    const storage = memory();
    rememberLanguage("uk", storage);
    expect(initialLanguage("pl", storage)).toBe("uk");
  });

  it("sends null for automatic detection", () => {
    expect(languageSetting(AUTO_LANGUAGE)).toBeNull();
    expect(languageSetting("pl")).toBe("pl");
  });
});
