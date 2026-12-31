/** One button per AI program that keeps its MCP servers in a file (design `mcp-server.md` §11). */
import { useEffect, useState } from "react";

import { type AiClient, type AiClientState, commands } from "@/bindings";
import { Button } from "@/components/ui/button";
import { t } from "@/i18n";
import { describeError, logError } from "@/ipc/errors";

import { setMcpEnabled, useMcpStore } from "./mcpStore";

type Failure = { client: AiClient | null; text: string };

export function AiClients() {
  const status = useMcpStore((s) => s.status);
  const [clients, setClients] = useState<AiClientState[]>([]);
  const [busy, setBusy] = useState(false);
  /** Connected by a click just now: its next step is shown. */
  const [done, setDone] = useState<AiClient | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const m = t.preferences.integrations.programs;

  useEffect(() => {
    let current = true;
    commands
      .getAiClients()
      .then((next) => {
        if (current) setClients(next);
      })
      .catch((error: unknown) => {
        logError(error);
        if (current) setFailure({ client: null, text: describeError(error) });
      });
    return () => {
      current = false;
    };
  }, []);

  const connect = async (client: AiClient) => {
    setBusy(true);
    setDone(null);
    setFailure(null);
    try {
      if (!useMcpStore.getState().status?.listening) await setMcpEnabled(true);
      const next = await commands.connectAiClient(client);
      setClients((all) => all.map((state) => (state.client === client ? next : state)));
      setDone(client);
    } catch (error) {
      logError(error);
      setFailure({ client, text: describeError(error) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <section
      aria-label={m.title}
      className="grid gap-3 rounded-md border border-primary/50 p-3"
      data-testid="preferences-mcp-programs"
    >
      <h3 className="font-medium">{m.title}</h3>
      <p className="text-muted-foreground">{m.description}</p>
      <ul className="grid gap-2">
        {clients.map(({ client, connected, detected, configPath }) => (
          <li key={client} className="grid gap-1" data-testid={`preferences-mcp-program-${client}`}>
            <div className="flex items-center justify-between gap-2">
              <span>
                <span className="font-medium">{m.names[client]}</span>
                {!detected && <span className="ml-2 text-xs text-muted-foreground">{m.notDetected}</span>}
              </span>
              {connected ? (
                <span className="font-medium text-emerald-600 dark:text-emerald-400">{m.connected}</span>
              ) : (
                <Button
                  type="button"
                  size="sm"
                  variant={detected ? "default" : "outline"}
                  aria-label={m.connectTo(m.names[client])}
                  disabled={busy || status === null}
                  data-testid={`preferences-mcp-connect-${client}`}
                  onClick={() => void connect(client)}
                >
                  {m.connect}
                </Button>
              )}
            </div>
            {done === client && (
              <p role="status" className="text-xs text-muted-foreground">
                {m.next[client]}
              </p>
            )}
            {failure?.client === client && (
              <p role="alert" className="text-xs break-words text-destructive select-text">
                {failure.text} ({configPath})
              </p>
            )}
          </li>
        ))}
      </ul>
      {failure?.client === null && (
        <p role="alert" className="text-destructive">
          {failure.text}
        </p>
      )}
      <p className="text-xs text-muted-foreground">{m.webHint}</p>
    </section>
  );
}
