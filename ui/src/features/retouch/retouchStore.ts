/**
 * Face retouch and body reshape in the UI (F4.07, F4.08, task 1040; design `face-retouch.md` §6):
 * the packages of the Retouch section, the makeup presets, whether the faces of each clip were
 * found (a mirror of Rust's `CutoutStates.faces`) and the one running search. UI state only: every
 * setting is part of the clip's effect stack.
 */
import { create } from "zustand";

import type {
  ClipId,
  CutoutState,
  CutoutStates,
  EffectInstanceView_Serialize,
  JobId,
  JobProgress_Deserialize,
} from "@/bindings";

/** The packages that read the faces (`effects/<id>`), at most one of each per clip. */
export const FACE_EFFECTS = [
  "skin-smooth",
  "teeth-whiten",
  "eye-brighten",
  "makeup",
  "face-reshape",
] as const;
export type FaceEffect = (typeof FACE_EFFECTS)[number];

export const BODY_ID = "body-reshape";
export const MAKEUP_ID = "makeup" satisfies FaceEffect;

export type RetouchEffect = FaceEffect | typeof BODY_ID;

// ── Makeup presets ────────────────────────────────────────────────────────────────────────────

export const MAKEUP_PRESETS = {
  natural: {
    lipColour: "#b8434eff",
    lips: 0.45,
    blushColour: "#e0777aff",
    blush: 0.3,
    shadowColour: "#8a5a4eff",
    shadow: 0.3,
    liner: 0,
  },
  fresh: {
    lipColour: "#e0695fff",
    lips: 0.5,
    blushColour: "#f0887cff",
    blush: 0.55,
    shadowColour: "#c99a86ff",
    shadow: 0.2,
    liner: 0,
  },
  classic: {
    lipColour: "#b8182bff",
    lips: 0.85,
    blushColour: "#d9787bff",
    blush: 0.2,
    shadowColour: "#a67f6eff",
    shadow: 0.3,
    liner: 0.8,
  },
  evening: {
    lipColour: "#7d1f35ff",
    lips: 0.75,
    blushColour: "#c0606cff",
    blush: 0.35,
    shadowColour: "#4a3440ff",
    shadow: 0.7,
    liner: 0.7,
  },
} as const;
export type MakeupPreset = keyof typeof MAKEUP_PRESETS;
export const MAKEUP_PRESET_IDS = Object.keys(MAKEUP_PRESETS) as MakeupPreset[];

/** The preset whose values `instance` has exactly, or `null`; an untouched one is "natural". */
export function makeupPresetOf(instance: Pick<EffectInstanceView_Serialize, "params">): MakeupPreset | null {
  const same = (preset: MakeupPreset) =>
    Object.entries(MAKEUP_PRESETS[preset]).every(([id, value]) => {
      const stored = instance.params[id]?.value ?? MAKEUP_PRESETS.natural[id as "lips"];
      return typeof value === "number" && typeof stored === "number"
        ? Math.abs(stored - value) < 1e-4
        : stored === value;
    });
  return MAKEUP_PRESET_IDS.find(same) ?? null;
}

// ── Faces ─────────────────────────────────────────────────────────────────────────────────────

export type FaceJob = {
  id: JobId;
  /** 0..=1, `null` until the first `job-progress`. */
  progress: number | null;
  cancelling: boolean;
};

type FaceStore = {
  /** Of the applied states; `null` before the first ones. */
  revision: number | null;
  /** Every clip with an enabled effect that reads its faces. */
  states: ReadonlyMap<ClipId, CutoutState>;
  job: FaceJob | null;
};

export const useFaceStore = create<FaceStore>()(() => ({ revision: null, states: new Map(), job: null }));

/** Takes over the states from Rust, unless newer (or the same) ones were applied before. */
export function applyFaceStates({ revision, faces }: CutoutStates): void {
  const applied = useFaceStore.getState().revision;
  if (applied !== null && revision <= applied) return;
  useFaceStore.setState({ revision, states: new Map(faces.map(({ clip, state }) => [clip, state])) });
}

/** Progress of the running search (other jobs are ignored). */
export function faceProgress({ jobId, progress }: JobProgress_Deserialize): void {
  const { job } = useFaceStore.getState();
  if (job?.id === jobId) useFaceStore.setState({ job: { ...job, progress: progress ?? null } });
}
