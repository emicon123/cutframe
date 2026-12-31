/** A category chip or kind tab of the Library panel. */
import type { ReactNode } from "react";

import { cn } from "@/lib/utils";

export function Chip({
  active,
  onClick,
  children,
  tab = false,
  testId,
}: {
  active: boolean;
  onClick: () => void;
  children: ReactNode;
  /** Inside a tablist: the chip is a tab rather than a toggle button. */
  tab?: boolean;
  testId?: string;
}) {
  return (
    <button
      type="button"
      role={tab ? "tab" : undefined}
      aria-selected={tab ? active : undefined}
      aria-pressed={tab ? undefined : active}
      data-testid={testId}
      className={cn(
        "shrink-0 rounded-md px-1.5 py-0.5 text-2xs font-semibold focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
        // Kind tabs use the gold active style, category filter pills the cyan toggle (task 1340).
        active ? (tab ? "active-soft" : "toggle-on") : "text-muted-foreground hover:text-foreground",
      )}
      onClick={onClick}
    >
      {children}
    </button>
  );
}
