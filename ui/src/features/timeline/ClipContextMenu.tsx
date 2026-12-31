/**
 * The right-click menu of the timeline lanes (F1.56): the clip actions of the registry for the
 * clip under the pointer (selected first, with its linked and grouped clips), or paste and select all on an
 * empty lane, with the render cache commands (task 0700). Replace media opens a picker of compatible media from the media panel (F1.51). On a
 * keyframe diamond of a selected clip (F2.58, F2.59): the easing presets and delete. On a point of a
 * clip's volume line (F2.80): Delete point.
 */
import {
  AudioLines,
  Eraser,
  Pencil,
  Scissors,
  Sparkles,
  UserRoundSearch,
  Volume2,
  WandSparkles,
} from "lucide-react";
import { useStore } from "zustand";
import { type MouseEvent, type ReactNode, useState } from "react";

import { type ClipId, commands, type Time } from "@/bindings";

import {
  ContextMenu,
  ContextMenuCheckboxItem,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuShortcut,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import {
  type ActionId,
  actionLabel,
  getAction,
  isEnabled,
  shortcutLabel,
  useActionContext,
} from "@/features/editor/actions";
import { hasAudio, hasCommon, inspectorItems, isText } from "@/features/inspector/sections";
import { applySplitLayout } from "@/features/compositing/compositingActions";
import { showHighlights } from "@/features/auto/openAuto";
import { openPanel } from "@/features/editor/layout";
import {
  autoReframe,
  canAnalyse,
  framingDisabledReason,
  splitAtScenes,
  useFramingStore,
} from "@/features/framing/framingStore";
import { EASING_PRESETS, easingKind, sharedEasing } from "@/features/keyframes/easing";
import {
  deleteSelectedKeyframes,
  selectedAnimClips,
  selectedKeyframeRefs,
  setEasing,
} from "@/features/keyframes/keyframeActions";
import { easingsOf, keyframeRef, type KeyMark, sameMark } from "@/features/keyframes/keyframes";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { canTrackObjects } from "@/features/tracking/objectTracking";
import { canUpscale } from "@/features/upscale/upscale";
import { t } from "@/i18n";
import { run } from "@/stores/appStore";
import { keyframeSelectionStore, setKeyframeSelection } from "@/stores/keyframeSelectionStore";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore, setSelection } from "@/stores/selectionStore";
import { useUiStore } from "@/stores/uiStore";

import { clearPreview, renderPreview } from "./cacheActions";
import type { Hit } from "./hitTest";
import { contextMenuItems, type MenuEntry, type MenuTarget, splitLayoutsFor } from "./menus";
import { pressSelection } from "./selection";

const NO_MODIFIERS = { ctrl: false, shift: false };

type Target =
  | MenuTarget
  | { kind: "keyframes" }
  /** A volume keyframe point: its clip and clip-local time. */
  | { kind: "volumePoint"; clip: ClipId; time: Time; locked: boolean };

export function ClipContextMenu({
  hitAt,
  keyframeAt,
  volumePointAt,
  children,
}: {
  /** What is under the client point, `null` outside the lanes. */
  hitAt: (clientX: number, clientY: number) => Hit | null;
  /** The keyframe diamond under the client point, if any. */
  keyframeAt: (clientX: number, clientY: number) => KeyMark | null;
  /** The volume keyframe point under the client point, if any. */
  volumePointAt: (clientX: number, clientY: number) => { clip: ClipId; key: Time; locked: boolean } | null;
  children: ReactNode;
}) {
  const [target, setTarget] = useState<Target>({ kind: "lane" });
  const [menuOpen, setMenuOpen] = useState(false);
  usePreviewOccluder(menuOpen);

  const onContextMenu = (event: MouseEvent) => {
    const point = volumePointAt(event.clientX, event.clientY);
    if (point) {
      setTarget({ kind: "volumePoint", clip: point.clip, time: point.key, locked: point.locked });
      return;
    }
    const mark = keyframeAt(event.clientX, event.clientY);
    if (mark) {
      // An unselected diamond is selected first; a selected one keeps the diamond selection.
      const marks = keyframeSelectionStore.getState().marks;
      if (!marks.some((m) => sameMark(m, mark))) setKeyframeSelection([{ clip: mark.clip, time: mark.time }]);
      setTarget({ kind: "keyframes" });
      return;
    }
    const hit = hitAt(event.clientX, event.clientY);
    if (!hit || hit.kind === "ruler") {
      // No menu on the ruler, and never the WebView's own menu.
      event.preventDefault();
      return;
    }
    if (hit.kind === "clip") {
      const tracks = useProjectStore.getState().state?.project.tracks ?? [];
      // An unselected clip is selected first (with its companions); a selected one keeps the selection.
      setSelection(pressSelection(tracks, selectionStore.getState().clips, hit.clip.id, NO_MODIFIERS));
      setTarget({ kind: "clip", clip: hit.clip.id });
    } else {
      setTarget({ kind: "lane" });
    }
  };

  return (
    <ContextMenu onOpenChange={setMenuOpen}>
      <ContextMenuTrigger asChild onContextMenu={onContextMenu}>
        {children}
      </ContextMenuTrigger>
      <ContextMenuContent className="min-w-56">
        {target.kind === "keyframes" ? (
          <KeyframeItems />
        ) : target.kind === "volumePoint" ? (
          <ContextMenuItem
            variant="destructive"
            disabled={target.locked}
            data-testid="volume-point-delete"
            onSelect={() =>
              void run(commands.removeKeyframes([keyframeRef(target.clip, "volume", target.time)]))
            }
          >
            {t.timeline.deleteVolumePoint}
          </ContextMenuItem>
        ) : (
          contextMenuItems(target.kind).map((entry, index) => (
            <MenuItem key={entry === "-" ? `sep-${index}` : entry} entry={entry} />
          ))
        )}
      </ContextMenuContent>
    </ContextMenu>
  );
}

/** The selected diamonds' easing presets, the custom curve (in the inspector) and delete. */
function KeyframeItems() {
  const ctx = useActionContext();
  const refs = selectedKeyframeRefs();
  const easing = sharedEasing(easingsOf(selectedAnimClips(), refs));
  const kind = easing === null ? null : easingKind(easing);
  const remove = getAction("delete-keyframes");
  const disabled = refs.length === 0;
  return (
    <>
      {EASING_PRESETS.map((preset) => (
        <ContextMenuCheckboxItem
          key={preset}
          checked={kind === preset}
          disabled={disabled}
          onSelect={() => setEasing(refs, preset)}
        >
          {t.keyframes.easing.names[preset]}
        </ContextMenuCheckboxItem>
      ))}
      <ContextMenuCheckboxItem
        checked={kind === "custom"}
        disabled={disabled}
        onSelect={() => openPanel("inspector")}
      >
        {t.keyframes.easing.editCurve}
      </ContextMenuCheckboxItem>
      <ContextMenuSeparator />
      <ContextMenuItem
        variant="destructive"
        disabled={!isEnabled(remove, ctx)}
        onSelect={deleteSelectedKeyframes}
      >
        {actionLabel(remove, ctx)}
        <ContextMenuShortcut>{shortcutLabel(remove)}</ContextMenuShortcut>
      </ContextMenuItem>
    </>
  );
}

function MenuItem({ entry }: { entry: MenuEntry }) {
  if (entry === "-") return <ContextMenuSeparator />;
  if (entry === "rename-clip") return <RenameClipItem />;
  if (entry === "read-aloud") return <ReadAloudItem />;
  if (entry === "beats") return <BeatsItem />;
  if (entry === "auto-reframe") return <AutoReframeItem />;
  if (entry === "scene-cuts") return <SceneCutsItem />;
  if (entry === "auto-highlights") return <AutoHighlightsItem />;
  if (entry === "remove-object") return <RemoveObjectItem />;
  if (entry === "upscale") return <UpscaleItem />;
  if (entry === "split-screen") return <SplitScreenItems />;
  if (entry === "render-preview")
    return (
      <ContextMenuItem data-testid="timeline-render-preview" onSelect={() => void renderPreview()}>
        {t.timeline.renderPreview}
      </ContextMenuItem>
    );
  if (entry === "clear-preview")
    return (
      <ContextMenuItem data-testid="timeline-clear-preview" onSelect={() => void clearPreview()}>
        {t.timeline.clearPreview}
      </ContextMenuItem>
    );
  return <ActionItem id={entry} />;
}

/**
 * Split screen (F2.69): the layouts for the number of selected clips that draw (2-4), bottom
 * track first; one disabled hint otherwise.
 */
function SplitScreenItems() {
  const selected = useStore(selectionStore, (s) => s.clips);
  const tracks = useProjectStore((s) => s.state?.project.tracks ?? []);
  const wanted = new Set(selected);
  const clips = tracks.flatMap((track) =>
    track.clips.filter((clip) => wanted.has(clip.id) && clip.visual != null).map((clip) => clip.id),
  );
  const layouts = splitLayoutsFor(clips.length);
  const locked = tracks.some((track) => track.locked && track.clips.some((clip) => wanted.has(clip.id)));
  if (layouts.length === 0) return <ContextMenuItem disabled>{t.edit.splitScreen.hint}</ContextMenuItem>;
  return layouts.map((layout) => (
    <ContextMenuItem
      key={layout}
      disabled={locked}
      data-testid={`split-screen-${layout}`}
      onSelect={() => applySplitLayout(clips, layout)}
    >
      {t.edit.splitScreen.layout(t.edit.splitScreen.layouts[layout])}
    </ContextMenuItem>
  ));
}

/** "Rename clip" (F2.92) opens the Inspector and focuses its clip name field. */
function RenameClipItem() {
  return (
    <ContextMenuItem
      onSelect={() => {
        openPanel("inspector");
        useUiStore.getState().requestClipRename();
      }}
    >
      <Pencil aria-hidden />
      {t.edit.renameClip}
    </ContextMenuItem>
  );
}

/** "Beats…" (F3.20) shows its Inspector section; only for one selected clip with sound. */
function BeatsItem() {
  const selected = useStore(selectionStore, (s) => s.clips);
  const project = useProjectStore((s) => s.state?.project ?? null);
  if (!project) return null;
  const items = inspectorItems(project, selected);
  if (!hasCommon(items, hasAudio) || items.filter(hasAudio).length !== 1) return null;
  return (
    <ContextMenuItem
      data-testid="timeline-beats"
      onSelect={() => {
        openPanel("inspector");
        useUiStore.getState().setBeatsRequested(true);
      }}
    >
      <AudioLines aria-hidden />
      {t.edit.beats}
    </ContextMenuItem>
  );
}

/** The selected clips of video files, or none when something else that draws is selected too. */
function useSelectedVideos() {
  const selected = useStore(selectionStore, (s) => s.clips);
  const project = useProjectStore((s) => s.state?.project ?? null);
  const items = project ? inspectorItems(project, selected) : [];
  return hasCommon(items, canAnalyse) ? items.filter(canAnalyse) : [];
}

/** "Auto reframe" (F3.40) of the selected video clips, around the main face of each. */
function AutoReframeItem() {
  const videos = useSelectedVideos();
  const job = useFramingStore((s) => s.reframe);
  if (videos.length === 0) return null;
  return (
    <ContextMenuItem
      disabled={framingDisabledReason(videos, job) !== null}
      data-testid="timeline-auto-reframe"
      onSelect={() =>
        void autoReframe(
          videos.map((item) => item.clip.id),
          null,
        )
      }
    >
      <UserRoundSearch aria-hidden />
      {t.edit.autoReframe}
    </ContextMenuItem>
  );
}

/** "Split at scene cuts" (F3.41); only for one selected video clip. */
function SceneCutsItem() {
  const videos = useSelectedVideos();
  const job = useFramingStore((s) => s.sceneCuts);
  const [video] = videos;
  if (!video || videos.length !== 1) return null;
  return (
    <ContextMenuItem
      disabled={framingDisabledReason(videos, job) !== null}
      data-testid="timeline-scene-cuts"
      onSelect={() => void splitAtScenes(video.clip.id)}
    >
      <Scissors aria-hidden />
      {t.edit.sceneCuts}
    </ContextMenuItem>
  );
}

/** "Auto highlights…" (F4.12) shows the *Auto* tab for the clip; only for one selected video clip. */
function AutoHighlightsItem() {
  const [video, ...others] = useSelectedVideos();
  if (!video || others.length > 0) return null;
  return (
    <ContextMenuItem onSelect={() => showHighlights(video.clip.id)} data-testid="context-auto-highlights">
      <Sparkles aria-hidden />
      {t.auto.menu.highlights}
    </ContextMenuItem>
  );
}

/** "Remove object…" (F4.03) shows its Inspector section; only for one selected video clip. */
function RemoveObjectItem() {
  const selected = useStore(selectionStore, (s) => s.clips);
  const project = useProjectStore((s) => s.state?.project ?? null);
  const videos = project ? inspectorItems(project, selected).filter(canTrackObjects) : [];
  if (videos.length !== 1) return null;
  return (
    <ContextMenuItem
      data-testid="timeline-remove-object"
      onSelect={() => {
        openPanel("inspector");
        useUiStore.getState().setRemovalRequested(true);
      }}
    >
      <Eraser aria-hidden />
      {t.edit.removeObject}
    </ContextMenuItem>
  );
}

/** "Upscale…" (F4.05) shows its Inspector section; only for one selected video clip. */
function UpscaleItem() {
  const selected = useStore(selectionStore, (s) => s.clips);
  const project = useProjectStore((s) => s.state?.project ?? null);
  const videos = project ? inspectorItems(project, selected).filter(canUpscale) : [];
  if (videos.length !== 1) return null;
  return (
    <ContextMenuItem
      data-testid="timeline-upscale"
      onSelect={() => {
        openPanel("inspector");
        useUiStore.getState().setUpscaleRequested(true);
      }}
    >
      <WandSparkles aria-hidden />
      {t.edit.upscale}
    </ContextMenuItem>
  );
}

/** "Read aloud…" (F3.09) shows its Inspector section; only while the selection has that section. */
function ReadAloudItem() {
  const selected = useStore(selectionStore, (s) => s.clips);
  const project = useProjectStore((s) => s.state?.project ?? null);
  if (!project || !hasCommon(inspectorItems(project, selected), isText)) return null;
  return (
    <ContextMenuItem
      data-testid="timeline-read-aloud"
      onSelect={() => {
        openPanel("inspector");
        useUiStore.getState().setReadAloudRequested(true);
      }}
    >
      <Volume2 aria-hidden />
      {t.edit.readAloud}
    </ContextMenuItem>
  );
}

/** A registered action: the same label, shortcut and enabled state as in the Edit menu. */
function ActionItem({ id }: { id: ActionId }) {
  const ctx = useActionContext();
  const action = getAction(id);
  const shortcut = shortcutLabel(action);
  const checked = action.checked?.(ctx);
  if (checked !== undefined)
    return (
      <ContextMenuCheckboxItem checked={checked} disabled={!isEnabled(action, ctx)} onSelect={action.run}>
        {actionLabel(action, ctx)}
        {shortcut && <ContextMenuShortcut>{shortcut}</ContextMenuShortcut>}
      </ContextMenuCheckboxItem>
    );
  return (
    <ContextMenuItem
      disabled={!isEnabled(action, ctx)}
      variant={id === "delete" || id === "ripple-delete" ? "destructive" : "default"}
      onSelect={action.run}
    >
      {actionLabel(action, ctx)}
      {shortcut && <ContextMenuShortcut>{shortcut}</ContextMenuShortcut>}
    </ContextMenuItem>
  );
}
