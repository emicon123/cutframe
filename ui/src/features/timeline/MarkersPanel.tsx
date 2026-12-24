/**
 * The markers panel (F2.88, F2.89): the project's timeline markers and the selected clip's markers,
 * each row jumping, renaming, recolouring or deleting. Adding uses the playhead, and for a clip
 * marker the offset of the playhead inside the clip under it. Every edit is one undoable command.
 */
import { ChevronLeft, ChevronRight, Flag, Plus, Trash2, X } from "lucide-react";
import { type ReactNode, useState } from "react";
import { useStore } from "zustand";

import type { ClipId, ClipView, FrameRate, Marker, MarkerTarget, TrackView } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { t } from "@/i18n";
import { MARKER_COLORS, nextPaletteColor } from "@/lib/colors";
import { formatTimecode } from "@/lib/time";
import { playheadStore, seekTo } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore } from "@/stores/selectionStore";
import { useUiStore } from "@/stores/uiStore";

import { addClipMarker, addTimelineMarker, removeMarker, updateMarker } from "./editActions";
import { nextMarkerTime } from "./markers";

/** The clip under the playhead on an unlocked track: the selected one first, else the first. */
export function clipUnderPlayhead(
  tracks: readonly TrackView[],
  selected: readonly ClipId[],
  time: number,
): { clip: ClipView; track: TrackView } | null {
  let fallback: { clip: ClipView; track: TrackView } | null = null;
  for (const track of tracks) {
    if (track.locked) continue;
    for (const clip of track.clips) {
      if (clip.start > time || time >= clip.start + clip.duration) continue;
      if (selected.includes(clip.id)) return { clip, track };
      fallback ??= { clip, track };
    }
  }
  return fallback;
}

export function MarkersPanel() {
  const project = useProjectStore((s) => s.state?.project);
  const close = useUiStore((s) => s.setMarkersPanelOpen);
  const selected = useStore(selectionStore, (s) => s.clips);
  const [editing, setEditing] = useState<string | null>(null);

  if (!project) return null;
  const { frameRate } = project.settings;
  const clip = clipUnderPlayhead(project.tracks, selected, playheadStore.getState().time);
  const clipId = clip?.clip.id ?? null;
  const clipTarget: MarkerTarget | null = clipId ? { kind: "clip", clip: clipId } : null;
  const clipMarkers = clip?.clip.markers ?? [];
  const clipStart = clip?.clip.start ?? 0;
  const clipName = clip?.clip.name ?? "";
  const projectTarget: MarkerTarget = { kind: "project" };
  const times = project.markers.map((marker) => marker.time);

  const jump = (direction: 1 | -1) => {
    const next = nextMarkerTime(times, playheadStore.getState().time, direction);
    if (next !== null) seekTo(next, "exact");
  };

  return (
    <div className="flex max-h-40 shrink-0 flex-col border-b bg-panel" aria-label={t.timeline.markers.title}>
      <div className="flex h-8 shrink-0 items-center gap-1 border-b px-2">
        <Flag className="size-3.5 text-muted-foreground" aria-hidden />
        <h3 className="text-xs font-semibold">{t.timeline.markers.title}</h3>
        <PanelButton label={t.timeline.markers.previous} onClick={() => jump(-1)}>
          <ChevronLeft className="size-3.5" aria-hidden />
        </PanelButton>
        <PanelButton label={t.timeline.markers.next} onClick={() => jump(1)}>
          <ChevronRight className="size-3.5" aria-hidden />
        </PanelButton>
        <div className="mx-1 h-4 w-px bg-border" aria-hidden />
        <PanelButton label={t.timeline.markers.addProject} onClick={() => void addTimelineMarker()}>
          <Plus className="size-3.5" aria-hidden />
          <Flag className="size-3.5" aria-hidden />
        </PanelButton>
        {clipId && (
          <PanelButton
            label={t.timeline.markers.addClip}
            onClick={() => {
              const at = Math.max(0, playheadStore.getState().time - clipStart);
              void addClipMarker(clipId, at);
            }}
          >
            <Plus className="size-3.5" aria-hidden />
            <Flag className="size-3.5 text-muted-foreground" aria-hidden />
          </PanelButton>
        )}
        <div className="ml-auto">
          <PanelButton label={t.timeline.markers.close} onClick={() => close(false)}>
            <X className="size-3.5" aria-hidden />
          </PanelButton>
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto py-1">
        {project.markers.length === 0 && clipMarkers.length === 0 ? (
          <p className="px-3 py-2 text-xs text-muted-foreground">{t.timeline.markers.empty}</p>
        ) : (
          <>
            {project.markers.length > 0 && (
              <MarkerGroup title={t.timeline.markers.project}>
                {project.markers.map((marker) => (
                  <MarkerRow
                    key={`${marker.id}:${marker.label}`}
                    marker={marker}
                    target={projectTarget}
                    time={marker.time}
                    frameRate={frameRate}
                    editing={editing === marker.id}
                    onEdit={setEditing}
                  />
                ))}
              </MarkerGroup>
            )}
            {clipTarget && clipMarkers.length > 0 && (
              <MarkerGroup title={t.timeline.markers.clip(clipName)}>
                {clipMarkers.map((marker) => (
                  <MarkerRow
                    key={`${marker.id}:${marker.label}`}
                    marker={marker}
                    target={clipTarget}
                    time={clipStart + marker.time}
                    frameRate={frameRate}
                    editing={editing === marker.id}
                    onEdit={setEditing}
                  />
                ))}
              </MarkerGroup>
            )}
          </>
        )}
      </div>
    </div>
  );
}

function MarkerGroup({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="flex flex-col">
      <span className="px-3 pt-1 text-2xs font-semibold tracking-wide text-muted-foreground uppercase">
        {title}
      </span>
      {children}
    </div>
  );
}

/** One marker: a colour swatch that cycles the palette, the label, the time and delete. */
function MarkerRow({
  marker,
  target,
  time,
  frameRate,
  editing,
  onEdit,
}: {
  marker: Marker;
  target: MarkerTarget;
  /** Absolute timeline time: the marker's own time, or a clip marker's start + offset. */
  time: number;
  frameRate: FrameRate;
  editing: boolean;
  onEdit: (id: string | null) => void;
}) {
  const [draft, setDraft] = useState(marker.label);
  const commit = () => {
    const label = draft.trim();
    if (label !== marker.label) void updateMarker(target, marker.id, null, label, null);
    else setDraft(marker.label);
    onEdit(null);
  };
  const name = marker.label || formatTimecode(time, frameRate);
  return (
    <div className="group flex h-7 items-center gap-1.5 px-2 [contain-intrinsic-size:auto_1.75rem] [content-visibility:auto] hover:bg-accent/60">
      <button
        type="button"
        aria-label={t.timeline.markers.color}
        title={t.timeline.markers.color}
        className="size-3 shrink-0 rounded-full border border-black/20"
        style={{ backgroundColor: marker.color }}
        onClick={() =>
          void updateMarker(target, marker.id, null, null, nextPaletteColor(MARKER_COLORS, marker.color))
        }
      />
      <button
        type="button"
        title={t.timeline.markers.jump(formatTimecode(time, frameRate))}
        className="shrink-0 rounded-sm px-1 font-mono text-xs text-muted-foreground tabular-nums hover:text-foreground"
        onClick={() => seekTo(time, "exact")}
      >
        {formatTimecode(time, frameRate)}
      </button>
      {editing ? (
        <Input
          autoFocus
          value={draft}
          aria-label={t.timeline.markers.label}
          className="h-6 flex-1 text-xs"
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
            if (e.key === "Escape") {
              setDraft(marker.label);
              onEdit(null);
            }
          }}
        />
      ) : (
        <button
          type="button"
          className="min-w-0 flex-1 truncate text-left text-xs"
          title={t.timeline.markers.label}
          onClick={() => onEdit(marker.id)}
        >
          {name}
        </button>
      )}
      <Button
        variant="ghost"
        size="icon-xs"
        className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
        aria-label={t.timeline.markers.remove(name)}
        title={t.timeline.markers.remove(name)}
        onClick={() => void removeMarker(target, marker.id)}
      >
        <Trash2 className="size-3.5" aria-hidden />
      </Button>
    </div>
  );
}

function PanelButton({
  label,
  onClick,
  children,
}: {
  label: string;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button variant="ghost" size="icon-xs" aria-label={label} onClick={onClick}>
          {children}
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}
