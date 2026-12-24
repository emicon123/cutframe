/** Test fixture: captions with word timings. */
import type { CaptionWord } from "@/bindings";
import { textSource } from "@/features/text/testStyle";

const bytes = (text: string) => new TextEncoder().encode(text).length;

/** A caption clip whose `parts` are words `[text, start, end]` (clip-local) and plain text between. */
export function karaokeCaption(id: string, start: number, parts: (string | [string, number, number])[]) {
  let content = "";
  const words: CaptionWord[] = [];
  for (const part of parts) {
    const text = typeof part === "string" ? part : part[0];
    if (typeof part !== "string")
      words.push({
        start: part[1],
        end: part[2],
        byteStart: bytes(content),
        byteEnd: bytes(content) + bytes(text),
      });
    content += text;
  }
  return { id, start, source: { ...textSource(content), words } };
}
