/**
 * The inspector's clip sections, in display order. Adding a section is one entry here; the shell
 * picks the sections the selection has in common (`visibleSections`).
 */
import { canCutOut } from "@/features/cutout/cutoutStore";
import { hasFraming } from "@/features/framing/framingStore";
import { t } from "@/i18n";

import { AdjustSection } from "./AdjustSection";
import { AudioEffectsSection } from "./AudioEffectsSection";
import { AudioSection } from "./AudioSection";
import { BeatsSection } from "./BeatsSection";
import { CutoutSection } from "./CutoutSection";
import { ChromaKeySection } from "./ChromaKeySection";
import { AnimationSection } from "./AnimationSection";
import { ClipSection } from "./ClipSection";
import { DurationSection } from "./DurationSection";
import { EffectsSection } from "./EffectsSection";
import { FilterSection } from "./FilterSection";
import { FramingSection } from "./FramingSection";
import { KeyframesSection } from "./KeyframesSection";
import { MaskSection } from "./MaskSection";
import { hasMotionEffects, MotionSection } from "./MotionSection";
import {
  hasAudio,
  hasLooks,
  hasStillDuration,
  hasVisual,
  type InspectorSection,
  isCaption,
  isRetimableItem,
  isShape,
  isText,
} from "./sections";
import { RetouchSection } from "./RetouchSection";
import { ShapeSection } from "./ShapeSection";
import { SpeechSection } from "./SpeechSection";
import { SpeedSection } from "./SpeedSection";
import { TextSection } from "./TextSection";
import {
  BackgroundSection,
  CaptionStyleSection,
  FontSection,
  GlowSection,
  GradientSection,
  HighlightSection,
  ParagraphSection,
  ShadowSection,
  StrokeSection,
} from "./TextStyleSections";
import { TransformSection } from "./TransformSection";

const tt = t.inspector.text;

export const SECTIONS: readonly InspectorSection[] = [
  // Titles (design `text.md` §2): the content edits one clip, the style every selected title.
  { id: "text", title: tt.title, applies: isText, single: true, Component: TextSection },
  // Captions (design `captions.md` §2): batch styling and presets, then the title sections.
  {
    id: "captionStyle",
    title: t.captions.inspector.title,
    applies: isCaption,
    Component: CaptionStyleSection,
  },
  { id: "font", title: tt.font.title, applies: isText, Component: FontSection },
  { id: "paragraph", title: tt.paragraph.title, applies: isText, Component: ParagraphSection },
  { id: "gradient", title: tt.gradient.title, applies: isText, Component: GradientSection },
  { id: "stroke", title: tt.stroke.title, applies: isText, Component: StrokeSection },
  { id: "shadow", title: tt.shadow.title, applies: isText, Component: ShadowSection },
  { id: "background", title: tt.background.title, applies: isText, Component: BackgroundSection },
  { id: "glow", title: tt.glow.title, applies: isText, Component: GlowSection },
  { id: "highlight", title: t.captions.highlight.title, applies: isCaption, Component: HighlightSection },
  // Text to speech (F3.09, design `speech-tools.md` §2).
  { id: "readAloud", title: t.inspector.readAloud.title, applies: isText, Component: SpeechSection },
  { id: "transform", title: t.inspector.transform.title, applies: hasVisual, Component: TransformSection },
  // Stabilise, auto reframe and scene cuts (F3.34, F3.40, F3.41, task 0770): clips of video files.
  { id: "framing", title: t.inspector.framing.title, applies: hasFraming, Component: FramingSection },
  // In/out/combo motion presets (F2.48-F2.52, task 0580): only clips that draw.
  {
    id: "animation",
    title: t.inspector.animation.title,
    applies: hasVisual,
    Component: AnimationSection,
  },
  // Looks (F2.28-F2.36, task 0540): clips that draw and adjustment clips (which show only these).
  { id: "filter", title: t.inspector.filter.title, applies: hasLooks, Component: FilterSection },
  { id: "adjust", title: t.inspector.adjust.title, applies: hasLooks, Component: AdjustSection },
  // The effect stack (F2.38-F2.43, task 0570): one clip's stack at a time, also on effect segments.
  {
    id: "effects",
    title: t.inspector.effects.title,
    applies: hasLooks,
    single: true,
    Component: EffectsSection,
  },
  // Background removal and object cutout (F4.01, F4.02, task 0930): clips of video and photo files.
  { id: "cutout", title: t.inspector.cutout.title, applies: canCutOut, Component: CutoutSection },
  // Face retouch and body reshape (F4.07, F4.08, task 1040): the same clips.
  { id: "retouch", title: t.inspector.retouch.title, applies: canCutOut, Component: RetouchSection },
  // Masks and chroma key (F2.64-F2.66, task 0560): clips that draw.
  { id: "mask", title: t.inspector.mask.title, applies: hasVisual, Component: MaskSection },
  { id: "chromaKey", title: t.inspector.chromaKey.title, applies: hasVisual, Component: ChromaKeySection },
  { id: "audio", title: t.inspector.audio.title, applies: hasAudio, Component: AudioSection },
  // Audio effects (F3.13-F3.19, task 0730).
  { id: "audioEffects", title: t.audioFx.title, applies: hasAudio, Component: AudioEffectsSection },
  // Beat detection and cutting to the beat (F3.20, F3.21, design `beats.md` §2): one music clip.
  { id: "beats", title: t.inspector.beats.title, applies: hasAudio, single: true, Component: BeatsSection },
  // Keyframe navigation, add / remove at the playhead and easing (task 0520) of one clip or group.
  {
    id: "keyframes",
    title: t.keyframes.title,
    applies: (item) => hasVisual(item) || hasAudio(item),
    oneGroup: true,
    Component: KeyframesSection,
  },
  { id: "speed", title: t.inspector.speed.title, applies: isRetimableItem, Component: SpeedSection },
  // Slow motion with new frames, motion blur, noise reduction (F3.35-F3.37, F3.42, task 0780).
  { id: "motion", title: t.inspector.motion.title, applies: hasMotionEffects, Component: MotionSection },
  {
    id: "duration",
    title: t.inspector.still.title,
    applies: hasStillDuration,
    single: true,
    Component: DurationSection,
  },
  { id: "clip", title: t.inspector.clipSection, applies: () => true, oneGroup: true, Component: ClipSection },
  // Shapes (F2.75, design `stickers-shapes.md` §6): kind, box, fill and stroke.
  { id: "shape", title: t.inspector.shape.title, applies: isShape, Component: ShapeSection },
];
