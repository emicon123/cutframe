import { describe, expect, it } from "vitest";

import { type ExtractableMedia, extractableMedia } from "./extractAudio";

const sound = {
  codec: "aac",
  sampleRate: 48000,
  channels: 2,
  streams: 1,
} as unknown as ExtractableMedia["audio"];
const media: ExtractableMedia[] = [
  { id: "clip", kind: "video", audio: sound, status: "online" },
  { id: "mute", kind: "video", audio: null, status: "online" },
  { id: "song", kind: "audio", audio: sound, status: "online" },
  { id: "gone", kind: "video", audio: sound, status: "offline" },
  { id: "clip2", kind: "video", audio: sound, status: "online" },
];

describe("extractableMedia", () => {
  it("keeps the selected online videos with sound, in selection order", () => {
    expect(extractableMedia(media, ["clip2", "mute", "song", "gone", "clip", "unknown"])).toEqual([
      "clip2",
      "clip",
    ]);
  });

  it("is empty when nothing selected has sound to extract", () => {
    expect(extractableMedia(media, [])).toEqual([]);
    expect(extractableMedia(media, ["song", "mute"])).toEqual([]);
  });
});
