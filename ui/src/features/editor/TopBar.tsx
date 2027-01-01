import { Download, Redo2, Undo2 } from "lucide-react";

import { Logo } from "@/components/Logo";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { ExportProgress } from "@/features/export/ExportProgress";
import { JobsMenu } from "@/features/jobs/JobsMenu";
import { t } from "@/i18n";
import { displayProjectName } from "@/lib/defaultNames";
import { useProjectStore } from "@/stores/projectStore";

import {
  type ActionContext,
  type ActionId,
  actionTooltip,
  getAction,
  isEnabled,
  useActionContext,
} from "./actions";
import { MainMenu } from "./MainMenu";

/** Opens the export dialog; disabled on an empty timeline. */
function ExportButton({ ctx }: { ctx: ActionContext }) {
  const action = getAction("export");
  const disabled = !isEnabled(action, ctx);
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        {/* The span keeps the tooltip working while the button is disabled. */}
        <span tabIndex={disabled ? 0 : -1}>
          <Button
            size="sm"
            disabled={disabled}
            onClick={action.run}
            data-testid="action-export"
            className="rounded-lg hero px-4 font-semibold hover:brightness-105 disabled:shadow-none"
          >
            <Download className="size-4" aria-hidden />
            {t.topBar.export}
          </Button>
        </span>
      </TooltipTrigger>
      <TooltipContent>{actionTooltip(action, ctx)}</TooltipContent>
    </Tooltip>
  );
}

export function TopBar() {
  const name = useProjectStore((s) => s.state?.project.name);
  const dirty = useProjectStore((s) => s.state?.dirty ?? false);
  const ctx = useActionContext();

  return (
    <header className="flex h-12 shrink-0 items-center gap-2 panel-card bg-panel px-3">
      <Logo />
      <span className="font-semibold">{t.app.name}</span>
      <span className="text-muted-foreground">/</span>
      <span className="truncate">{name === undefined ? name : displayProjectName(name)}</span>
      {/* The saved state: a cyan dot once saved, a hollow one with unsaved changes (the window
          title marks them with "*" for assistive technology). */}
      {name !== undefined && (
        <span
          aria-hidden
          className={
            dirty
              ? "size-2 shrink-0 rounded-full border border-muted-foreground"
              : "size-2 shrink-0 rounded-full bg-cyan"
          }
        />
      )}

      <div className="ml-4">
        <MainMenu />
      </div>
      <div className="flex items-center gap-0.5">
        <ActionButton id="undo" ctx={ctx}>
          <Undo2 className="size-4" aria-hidden />
        </ActionButton>
        <ActionButton id="redo" ctx={ctx}>
          <Redo2 className="size-4" aria-hidden />
        </ActionButton>
      </div>

      <div className="ml-auto flex items-center gap-3">
        <ExportProgress />
        <JobsMenu />
        <ExportButton ctx={ctx} />
      </div>
    </header>
  );
}

/** Icon button for a registered action; its tooltip shows the label and shortcut. */
function ActionButton({
  id,
  ctx,
  children,
}: {
  id: ActionId;
  ctx: ActionContext;
  children: React.ReactNode;
}) {
  const action = getAction(id);
  const disabled = !isEnabled(action, ctx);
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        {/* The span keeps the tooltip working while the button is disabled. */}
        <span tabIndex={disabled ? 0 : -1}>
          <Button
            variant="ghost"
            size="icon"
            aria-label={action.label}
            data-testid={`action-${id}`}
            disabled={disabled}
            onClick={action.run}
          >
            {children}
          </Button>
        </span>
      </TooltipTrigger>
      <TooltipContent>{actionTooltip(action, ctx)}</TooltipContent>
    </Tooltip>
  );
}
