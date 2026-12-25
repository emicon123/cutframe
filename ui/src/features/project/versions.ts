import { commands, type ProjectVersion } from "@/bindings";
import { t } from "@/i18n";
import { showToast } from "@/stores/toastStore";

/** Saved versions of the open project (F3.59, design `versions-archive.md` §3). */
export type { ProjectVersion };

/** Longest version name, in characters (`versions.rs`). */
export const MAX_VERSION_NAME = 100;

/** The user's name of a version, or what the app calls one it kept itself. */
export function versionLabel(version: Pick<ProjectVersion, "kind" | "name">): string {
  return version.kind === "manual" ? version.name : t.versions.kinds[version.kind];
}

/** Goes back to `version`: one undo step, so it needs no question. A failure rejects. */
export async function restoreVersion(version: ProjectVersion): Promise<void> {
  await commands.restoreProjectVersion(version.id);
  showToast({
    tone: "success",
    text: t.versions.restored(versionLabel(version)),
    detail: t.versions.undoHint,
  });
}
