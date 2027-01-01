/**
 * The notices about footage whose frame rate does not suit the project (F0.18a, design
 * `project-lifecycle.md` §12). Rust decides when to send one; here it becomes toasts.
 */
import { commands, type FrameRateNotice } from "@/bindings";
import { t } from "@/i18n";
import { formatFrameRate } from "@/lib/time";
import { useAppStore } from "@/stores/appStore";
import { useProjectStore } from "@/stores/projectStore";
import { showToast, type ToastAction, type ToastInput } from "@/stores/toastStore";

export type FrameRateChoice = Extract<ToastAction, { kind: "frameRate" }>;

/** What to show for a notice: the rate the project took, other footage that does not suit it, or both. */
export function frameRateToasts({
  project,
  projectRate,
  matched,
  footageRate,
}: FrameRateNotice): ToastInput[] {
  const current = formatFrameRate(projectRate);
  const toasts: ToastInput[] = [];
  if (matched) toasts.push({ tone: "info", text: t.frameRate.matched(current) });
  if (footageRate) {
    toasts.push({
      tone: "info",
      text: t.frameRate.differs(formatFrameRate(footageRate), current),
      detail: t.frameRate.differsDetail,
      action: { kind: "frameRate", project, footage: footageRate, current: projectRate },
    });
  }
  return toasts;
}

export function showFrameRateNotice(notice: FrameRateNotice): void {
  for (const toast of frameRateToasts(notice)) showToast(toast);
}

/** *Use 25 fps*: one undoable settings change. Nothing when another project is open by now. */
export async function takeFootageRate({ project, footage }: FrameRateChoice): Promise<void> {
  const open = useProjectStore.getState().state?.project;
  if (open?.id !== project) return;
  try {
    await commands.setProjectSettings({ ...open.settings, frameRate: footage });
  } catch (error) {
    useAppStore.getState().reportError(error);
  }
}
