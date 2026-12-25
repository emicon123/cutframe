import { Trash2 } from "lucide-react";
import { useEffect, useId, useState } from "react";

import { commands } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { t } from "@/i18n";
import { describeError, logError } from "@/ipc/errors";
import { formatDuration } from "@/lib/time";
import { useUiStore } from "@/stores/uiStore";

import { formatSavedAt } from "./recovery";
import { MAX_VERSION_NAME, type ProjectVersion, restoreVersion, versionLabel } from "./versions";

/** File → Project versions…: keep the project as it is now, or go back to an earlier state. */
export function VersionsDialog() {
  const open = useUiStore((s) => s.versionsOpen);
  const setOpen = useUiStore((s) => s.setVersionsOpen);
  usePreviewOccluder(open);

  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogContent className="sm:max-w-lg" closeLabel={t.versions.close} data-testid="versions-dialog">
        <DialogHeader>
          <DialogTitle>{t.versions.title}</DialogTitle>
          <DialogDescription>{t.versions.description}</DialogDescription>
        </DialogHeader>
        {/* The content unmounts on close, so the list is fetched again each time. */}
        <Versions onDone={() => setOpen(false)} />
      </DialogContent>
    </Dialog>
  );
}

function Versions({ onDone }: { onDone: () => void }) {
  /** `null` until the first answer. */
  const [versions, setVersions] = useState<ProjectVersion[] | null>(null);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const nameId = useId();

  const fail = (reason: unknown) => {
    logError(reason);
    setError(describeError(reason));
  };

  useEffect(() => {
    let current = true;
    commands.listProjectVersions().then(
      (list) => current && setVersions(list),
      (reason: unknown) => {
        if (!current) return;
        setVersions([]);
        fail(reason);
      },
    );
    return () => {
      current = false;
    };
  }, []);

  /** One action at a time; a failure is shown here and the list stays. */
  const step = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (reason) {
      fail(reason);
    } finally {
      setBusy(false);
    }
  };

  const keep = () =>
    step(async () => {
      const made = await commands.createProjectVersion(name.trim());
      setVersions((list) => [made, ...(list ?? [])]);
      setName("");
    });
  const restore = (version: ProjectVersion) =>
    step(async () => {
      await restoreVersion(version);
      onDone();
    });
  const remove = (version: ProjectVersion) =>
    step(async () => {
      await commands.deleteProjectVersion(version.id);
      setVersions((list) => (list ?? []).filter((each) => each.id !== version.id));
    });

  return (
    <div className="grid grid-cols-1 gap-4">
      <form
        className="grid gap-1.5"
        onSubmit={(event) => {
          event.preventDefault();
          if (name.trim()) void keep();
        }}
      >
        <label htmlFor={nameId} className="text-sm font-medium">
          {t.versions.name}
        </label>
        <div className="flex gap-2">
          <Input
            id={nameId}
            value={name}
            maxLength={MAX_VERSION_NAME}
            placeholder={t.versions.namePlaceholder}
            data-testid="version-name"
            onChange={(event) => setName(event.target.value)}
          />
          <Button type="submit" disabled={busy || !name.trim()} data-testid="keep-version">
            {t.versions.keep}
          </Button>
        </div>
      </form>
      {versions?.length === 0 && !error && (
        <p className="text-sm text-muted-foreground">{t.versions.empty}</p>
      )}
      {versions !== null && versions.length > 0 && (
        <ul aria-label={t.versions.list} className="grid max-h-80 grid-cols-1 gap-2 overflow-y-auto">
          {versions.map((version) => (
            <VersionRow
              key={version.id}
              version={version}
              disabled={busy}
              onRestore={() => void restore(version)}
              onDelete={() => void remove(version)}
            />
          ))}
        </ul>
      )}
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}

function VersionRow({
  version,
  disabled,
  onRestore,
  onDelete,
}: {
  version: ProjectVersion;
  disabled: boolean;
  onRestore: () => void;
  onDelete: () => void;
}) {
  // A deleted version is gone for good, so the first click only asks.
  const [asking, setAsking] = useState(false);
  const label = versionLabel(version);
  return (
    <li
      className="flex items-center gap-2 rounded-md border border-border p-3"
      data-testid="project-version"
      data-kind={version.kind}
    >
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm font-medium" title={label}>
          {label}
        </p>
        <p className="text-xs text-muted-foreground tabular-nums">
          {t.versions.details(formatSavedAt(version.createdAtMs), formatDuration(version.duration))}
        </p>
      </div>
      {asking ? (
        <>
          <Button variant="ghost" size="sm" onClick={() => setAsking(false)}>
            {t.versions.keepIt}
          </Button>
          <Button variant="destructive" size="sm" autoFocus disabled={disabled} onClick={onDelete}>
            {t.versions.delete}
          </Button>
        </>
      ) : (
        <>
          <Button
            variant="ghost"
            size="icon-sm"
            disabled={disabled}
            aria-label={t.versions.deleteItem(label)}
            onClick={() => setAsking(true)}
          >
            <Trash2 aria-hidden />
          </Button>
          <Button
            variant="secondary"
            size="sm"
            disabled={disabled}
            aria-label={t.versions.restoreItem(label)}
            data-testid="restore-version"
            onClick={onRestore}
          >
            {t.versions.restore}
          </Button>
        </>
      )}
    </li>
  );
}
