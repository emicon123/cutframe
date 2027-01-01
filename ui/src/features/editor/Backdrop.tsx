/**
 * The still backdrop behind the editor's floating panels (task 1340): a sacred-geometry figure
 * centred at 50% / 38% and a few bokeh dots. Decoration only: no pointer input, hidden from
 * assistive technology. The figure turns very slowly only while the preview plays (and never with
 * reduced motion, see `.geometry-backdrop` in `index.css`); nothing else ever moves.
 */
import { useStore } from "zustand";

import { playheadStore } from "@/stores/playheadStore";
import { useThemeStore } from "@/stores/themeStore";

/** Distance of the six outer "flower" circles from the centre, and their radius. */
const PETAL = 150;
/** Radius the two overlapping triangles are inscribed in. */
const TRIANGLE = 400;

const PETALS = Array.from({ length: 6 }, (_, i) => {
  const angle = (i * Math.PI) / 3;
  return { cx: PETAL * Math.cos(angle), cy: PETAL * Math.sin(angle) };
});

function triangle(startDeg: number): string {
  return [0, 120, 240]
    .map((step) => {
      const angle = ((startDeg + step) * Math.PI) / 180;
      return `${(TRIANGLE * Math.cos(angle)).toFixed(1)},${(TRIANGLE * Math.sin(angle)).toFixed(1)}`;
    })
    .join(" ");
}

const TRIANGLE_UP = triangle(-90);
const TRIANGLE_DOWN = triangle(90);

/** Static bokeh dots: position in % of the editor, size in px and colour. */
const DOTS = [
  { left: 8, top: 14, size: 4, gold: true },
  { left: 23, top: 72, size: 3, gold: false },
  { left: 37, top: 9, size: 5, gold: false },
  { left: 52, top: 88, size: 3, gold: true },
  { left: 64, top: 21, size: 4, gold: true },
  { left: 78, top: 64, size: 5, gold: false },
  { left: 89, top: 11, size: 3, gold: false },
  { left: 95, top: 47, size: 4, gold: true },
] as const;

export function Backdrop() {
  // Re-renders only when playback starts or stops, never per tick.
  const playing = useStore(playheadStore, (s) => s.state === "playing");
  const classic = useThemeStore((s) => s.theme === "classic");
  // The classic theme has flat panels edge to edge and nothing behind them.
  if (classic) return null;
  return (
    <div className="pointer-events-none absolute inset-0 -z-10 overflow-hidden" aria-hidden>
      <svg
        className="geometry-backdrop absolute top-[38%] left-1/2 size-[1200px] opacity-32"
        data-playing={playing || undefined}
        viewBox="-600 -600 1200 1200"
        fill="none"
        strokeWidth={1}
      >
        <circle r={560} className="stroke-(--geometry-cyan)" strokeOpacity={0.2} />
        <circle
          r={530}
          className="stroke-(--geometry-gold)"
          strokeOpacity={0.35}
          strokeDasharray="1 9"
          strokeLinecap="round"
          strokeWidth={2}
        />
        <circle r={500} className="stroke-(--geometry-cyan)" strokeOpacity={0.16} />
        <circle r={440} className="stroke-(--geometry-gold)" strokeOpacity={0.28} strokeDasharray="8 10" />
        <circle r={400} className="stroke-(--geometry-violet)" strokeOpacity={0.3} />
        <g className="stroke-(--geometry-cyan)" strokeOpacity={0.22}>
          <circle r={PETAL} />
          {PETALS.map(({ cx, cy }) => (
            <circle key={`${cx},${cy}`} cx={cx} cy={cy} r={PETAL} />
          ))}
        </g>
        <polygon points={TRIANGLE_UP} className="stroke-(--geometry-gold)" strokeOpacity={0.24} />
        <polygon points={TRIANGLE_DOWN} className="stroke-(--geometry-cyan)" strokeOpacity={0.2} />
      </svg>
      {DOTS.map((dot) => (
        <span
          key={`${dot.left},${dot.top}`}
          className={
            dot.gold
              ? "absolute rounded-full bg-(--geometry-gold) opacity-35"
              : "absolute rounded-full bg-(--geometry-cyan) opacity-35"
          }
          style={{ left: `${dot.left}%`, top: `${dot.top}%`, width: dot.size, height: dot.size }}
        />
      ))}
    </div>
  );
}
