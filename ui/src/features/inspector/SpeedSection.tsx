/**
 * Inspector → Speed (F1.79–F1.81): constant speed on a logarithmic slider (0.1×–100×) with a
 * number field and presets, or a speed curve (F2.95) with presets and a graph; then preserve pitch,
 * reverse, and the duration the speed results in.
 */
import { useState } from "react";

import {
  type ClipSource,
  commands,
  type CurvePoint,
  type EditPhase,
  type Speed,
  SPEED_CURVE_PRESETS,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { MAX_SOUNDING_SPEED, NORMAL_SPEED, speedFactorText } from "@/features/timeline/retime";
import { t } from "@/i18n";
import { beginGesture } from "@/ipc/gesture";
import { formatTimecode } from "@/lib/time";
import { run } from "@/stores/appStore";

import { CheckField, SliderField } from "./fields";
import { anyLocked, hasAudio, type SectionProps, shared } from "./sections";
import { averageSpeed, flatCurve, sameCurve, speedCurvePath } from "./speedCurve";
import { SpeedCurveEditor } from "./SpeedCurveEditor";
import {
  formatSpeed,
  parseSpeed,
  SPEED_PRESETS,
  SPEED_SLIDER_MAX,
  sliderToSpeed,
  speedToSlider,
} from "./values";

export function SpeedSection({ targets, project }: SectionProps) {
  // `setClipSpeed` and `setClipReverse` expand links in Rust; the selection holds them anyway.
  const ids = targets.map((item) => item.clip.id);
  const disabled = anyLocked(targets);
  // Preserve pitch is an audio property, so it goes to the clips that play sound.
  const sounding = targets.filter(hasAudio);

  const speed = shared(targets, (item) => sourceSpeed(item.clip.source), NORMAL_SPEED);
  const reverse = shared(
    targets,
    (item) => item.clip.source.kind === "media" && item.clip.source.reverse,
    false,
  );
  const pitch = shared(sounding, (item) => item.clip.audio?.preservePitch ?? true, true);
  const duration = shared(targets, (item) => item.clip.duration, 0);

  // The curve shown is the first one; an edit gives it to every clip.
  const curved = targets.find((item) => item.clip.speedCurve != null);
  const [curveOpen, setCurveOpen] = useState(false);
  const tab = curved || curveOpen ? "curve" : "constant";
  const shownClip = (curved ?? targets[0])?.clip;
  const points = shownClip?.speedCurve?.points ?? flatCurve(speed.value);
  const mixedCurve = curved
    ? targets.some((item) => !sameCurve(item.clip.speedCurve?.points ?? [], points))
    : speed.mixed;

  const fastest = Math.max(
    ...targets.map((item) =>
      Math.max(sourceSpeed(item.clip.source), ...(item.clip.speedCurve?.points ?? []).map((p) => p.speed)),
    ),
  );
  const muted = sounding.length > 0 && fastest > MAX_SOUNDING_SPEED;

  const sendSpeed = (next: Speed, phase: EditPhase) => commands.setClipSpeed(ids, next, phase);
  const sendCurve = (next: CurvePoint[], phase: EditPhase) =>
    commands.setSpeedCurve(ids, { kind: "custom", points: next }, phase);

  const selectTab = (next: string) => {
    setCurveOpen(next === "curve");
    // Back to constant removes the curve, at the speed that keeps the clip's length.
    if (next === "constant" && curved) void beginGesture(sendSpeed).commit(averageSpeed(curved.clip));
  };

  return (
    <>
      {/* Manual: moving along the tabs with the arrow keys must not remove a curve. */}
      <Tabs value={tab} onValueChange={selectTab} activationMode="manual">
        <TabsList aria-label={t.inspector.speed.mode} className="h-7 w-full">
          <TabsTrigger
            value="constant"
            disabled={disabled}
            className="text-xs"
            data-testid="speed-tab-constant"
          >
            {t.inspector.speed.constant}
          </TabsTrigger>
          <TabsTrigger value="curve" disabled={disabled} className="text-xs" data-testid="speed-tab-curve">
            {t.inspector.speed.curve.title}
          </TabsTrigger>
        </TabsList>
        <TabsContent value="constant" className="flex flex-col gap-3">
          <SliderField
            label={t.inspector.speed.speed}
            value={speed.value}
            mixed={speed.mixed}
            disabled={disabled}
            min={0}
            max={SPEED_SLIDER_MAX}
            toSlider={speedToSlider}
            fromSlider={sliderToSpeed}
            format={formatSpeed}
            parse={parseSpeed}
            unit={t.inspector.units.factor}
            send={sendSpeed}
          />
          <div role="group" aria-label={t.inspector.speed.presets} className="flex gap-1">
            {SPEED_PRESETS.map((preset) => {
              const factor = speedFactorText(preset);
              const active = !speed.mixed && speed.value === preset;
              return (
                <Button
                  key={preset}
                  size="xs"
                  variant={active ? "secondary" : "outline"}
                  className="flex-1 tabular-nums"
                  aria-label={t.inspector.speed.presetLabel(factor)}
                  aria-pressed={active}
                  disabled={disabled}
                  // A preset is a single commit, one history entry.
                  onClick={() => void beginGesture(sendSpeed).commit(preset)}
                >
                  {t.inspector.speed.preset(factor)}
                </Button>
              );
            })}
          </div>
        </TabsContent>
        <TabsContent value="curve" className="flex flex-col gap-3">
          <div role="group" aria-label={t.inspector.speed.curve.presets} className="grid grid-cols-3 gap-1">
            {SPEED_CURVE_PRESETS.map(({ preset, points: shape }) => {
              const active = curved !== undefined && !mixedCurve && sameCurve(points, shape);
              return (
                <Button
                  key={preset}
                  size="xs"
                  variant={active ? "secondary" : "outline"}
                  className="h-auto flex-col gap-1 py-1.5"
                  aria-pressed={active}
                  disabled={disabled}
                  data-testid={`speed-curve-preset-${preset}`}
                  onClick={() =>
                    void beginGesture((_: null, phase) =>
                      commands.setSpeedCurve(ids, { kind: "preset", preset }, phase),
                    ).commit(null)
                  }
                >
                  <CurvePreview points={shape} />
                  {t.inspector.speed.curve.names[preset]}
                </Button>
              );
            })}
          </div>
          {shownClip && (
            <SpeedCurveEditor points={points} clip={shownClip} disabled={disabled} send={sendCurve} />
          )}
          {mixedCurve && (
            <p className="text-xs text-muted-foreground" data-testid="speed-curve-mixed">
              {t.inspector.speed.curve.mixed}
            </p>
          )}
        </TabsContent>
      </Tabs>
      <CheckField
        label={t.inspector.speed.preservePitch}
        checked={pitch.value}
        mixed={pitch.mixed}
        disabled={disabled || sounding.length === 0}
        onChange={(value) =>
          void run(
            commands.setClipProperty(
              sounding.map((item) => item.clip.id),
              { property: "preservePitch", value },
              null,
              "commit",
            ),
          )
        }
      />
      <CheckField
        label={t.inspector.speed.reverse}
        checked={reverse.value}
        mixed={reverse.mixed}
        disabled={disabled}
        onChange={(value) => void run(commands.setClipReverse(ids, value))}
      />
      <dl className="grid grid-cols-[auto_1fr] gap-x-4">
        <dt className="text-muted-foreground">{t.inspector.speed.duration}</dt>
        <dd className="text-right tabular-nums" data-testid="speed-duration">
          {duration.mixed ? t.inspector.mixed : formatTimecode(duration.value, project.settings.frameRate)}
        </dd>
      </dl>
      {muted && (
        <p className="text-xs text-muted-foreground">
          {curved ? t.inspector.speed.curve.mutedAbove : t.inspector.speed.mutedAbove}
        </p>
      )}
    </>
  );
}

const PREVIEW = { width: 48, height: 20 };

/** A preset's shape on its button. */
function CurvePreview({ points }: { points: readonly CurvePoint[] }) {
  return (
    <svg
      aria-hidden
      viewBox={`-1 -1 ${PREVIEW.width + 2} ${PREVIEW.height + 2}`}
      className="h-5 w-12 fill-none stroke-primary"
    >
      <path d={speedCurvePath(points, PREVIEW.width, PREVIEW.height)} strokeWidth={1.5} />
    </svg>
  );
}

function sourceSpeed(source: ClipSource): Speed {
  return source.kind === "media" ? source.speed : NORMAL_SPEED;
}
