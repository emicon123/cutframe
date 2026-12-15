/**
 * Inspector → Chroma key (F2.66; design `compositing.md` §3, §4): on/off, the key colour (native
 * picker, hex field and a "Pick from preview" eyedropper), and intensity, edge softness and
 * spill removal (gestures with keyframe diamonds). The key is the first effect of the clip.
 */
import { Pipette } from "lucide-react";
import { useEffect, useSyncExternalStore } from "react";

import type { Rgba8 } from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  addChromaKey,
  packageParamSender,
  removeChromaKey,
  resetPackage,
} from "@/features/compositing/compositingActions";
import { armEyedropper, disarmEyedropper, eyedropperStore } from "@/features/compositing/eyedropper";
import { CHROMA_KEY_ID, instanceOf } from "@/features/compositing/mask";
import { t } from "@/i18n";

import { CheckField, ColorField } from "./fields";
import { PackageSlider } from "./packageFields";
import { anyLocked, type SectionProps, shared } from "./sections";

const tc = t.inspector.chromaKey;

/** The manifest default key (`effects/chroma-key/effect.json`). */
const DEFAULT_KEY: Rgba8 = "#00ff00ff";

const SLIDERS = [
  { id: "intensity", default: 0.35 },
  { id: "edge", default: 0.1 },
  { id: "spill", default: 0.5 },
] as const;

const PERCENT = { min: 0, max: 100, step: 1, factor: 100 };

const subscribe = (listener: () => void) => eyedropperStore.subscribe(listener);
const armedClips = () => eyedropperStore.getState().clips;

export function ChromaKeySection({ targets }: SectionProps) {
  const ids = targets.map((item) => item.clip.id);
  const key = ids.join();
  const disabled = anyLocked(targets);
  const instances = targets.flatMap((item) => instanceOf(item.clip, CHROMA_KEY_ID) ?? []);
  const on = instances.length === targets.length && instances.length > 0;
  const mixed = instances.length > 0 && !on;
  const color = shared(
    targets,
    (item) => {
      const value = instanceOf(item.clip, CHROMA_KEY_ID)?.params.key?.value;
      return typeof value === "string" ? value : DEFAULT_KEY;
    },
    DEFAULT_KEY,
  );
  const armed = useSyncExternalStore(subscribe, armedClips);
  const picking = armed !== null && armed.join() === key;
  // The picker belongs to this selection: another selection (or none) disarms it.
  useEffect(() => () => disarmEyedropper(), [key]);
  const sendKey = packageParamSender(ids, CHROMA_KEY_ID, "key");

  return (
    <>
      <CheckField
        label={tc.enable}
        checked={on}
        mixed={mixed}
        disabled={disabled}
        onChange={(checked) => (checked ? addChromaKey(ids) : removeChromaKey(ids))}
        testId="inspector-chroma-enable"
      />
      {on && (
        <>
          <div className="flex flex-col gap-1.5">
            <span className="text-xs text-muted-foreground">{tc.color}</span>
            <div className="flex items-center gap-1">
              <div className="flex-1">
                <ColorField
                  label={tc.color}
                  hexLabel={tc.colorHex}
                  color={color.value}
                  mixed={color.mixed}
                  disabled={disabled}
                  send={(value, phase) => sendKey(value, phase)}
                  testId="inspector-chroma-color"
                />
              </div>
              <Button
                size="icon-sm"
                variant={picking ? "secondary" : "outline"}
                aria-label={tc.pick}
                title={picking ? tc.picking : tc.pick}
                aria-pressed={picking}
                disabled={disabled}
                data-testid="inspector-chroma-pick"
                onClick={() => (picking ? disarmEyedropper() : armEyedropper(ids))}
              >
                <Pipette aria-hidden />
              </Button>
            </div>
            {picking && <p className="text-xs text-muted-foreground">{tc.picking}</p>}
          </div>
          {SLIDERS.map((param) => (
            <PackageSlider
              key={param.id}
              targets={targets}
              effect={CHROMA_KEY_ID}
              param={param}
              label={tc.params[param.id]}
              scale={PERCENT}
              unit={t.inspector.units.percent}
              disabled={disabled}
              testId={`inspector-chroma-${param.id}`}
            />
          ))}
          <div>
            <Button
              variant="outline"
              size="xs"
              disabled={disabled}
              data-testid="inspector-chroma-reset"
              onClick={() => resetPackage(ids, CHROMA_KEY_ID)}
            >
              {tc.reset}
            </Button>
          </div>
        </>
      )}
    </>
  );
}
