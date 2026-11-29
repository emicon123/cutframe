/**
 * The inspector's clip sections, in display order. Adding a section is one entry here; the shell
 * picks the sections the selection has in common (`visibleSections`).
 */
import { t } from "@/i18n";

import { AudioSection } from "./AudioSection";
import { DurationSection } from "./DurationSection";
import { hasAudio, hasStillDuration, hasVisual, type InspectorSection, isRetimableItem } from "./sections";
import { SpeedSection } from "./SpeedSection";
import { TransformSection } from "./TransformSection";

export const SECTIONS: readonly InspectorSection[] = [
  { id: "transform", title: t.inspector.transform.title, applies: hasVisual, Component: TransformSection },
  { id: "audio", title: t.inspector.audio.title, applies: hasAudio, Component: AudioSection },
  { id: "speed", title: t.inspector.speed.title, applies: isRetimableItem, Component: SpeedSection },
  {
    id: "duration",
    title: t.inspector.still.title,
    applies: hasStillDuration,
    single: true,
    Component: DurationSection,
  },
];
