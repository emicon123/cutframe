import { CircleAlert } from "lucide-react";
import type { FallbackProps } from "react-error-boundary";

import { Button } from "@/components/ui/button";
import { t } from "@/i18n";

/**
 * Last-resort screen for a render error no component handler caught (`react-error-boundary` in
 * `main.tsx`). Nothing else from the app is mounted, so it uses only the translation table, the
 * Button and the error text; reloading the WebView is the reset that cannot loop.
 */
export function CrashScreen({ error, onReload = reloadWindow }: FallbackProps & { onReload?: () => void }) {
  return (
    <main
      role="alert"
      className="flex h-screen flex-col items-center justify-center gap-4 bg-background p-8 text-center text-foreground"
    >
      <CircleAlert className="size-8 text-destructive" aria-hidden />
      <h1 className="text-lg font-semibold">{t.crash.title}</h1>
      <p className="max-w-md text-sm text-muted-foreground">{t.crash.message}</p>
      <section className="grid w-full max-w-xl gap-1 text-left">
        <h2 className="text-xs font-medium text-muted-foreground">{t.crash.details}</h2>
        <pre className="max-h-40 overflow-auto rounded-md border bg-muted p-3 text-xs whitespace-pre-wrap">
          {errorMessage(error)}
        </pre>
      </section>
      <Button onClick={onReload}>{t.crash.reload}</Button>
    </main>
  );
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? `${error.name}: ${error.message}` : String(error);
}

function reloadWindow(): void {
  window.location.reload();
}
