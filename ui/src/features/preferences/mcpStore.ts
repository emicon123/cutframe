/** The local AI connector (MCP) as Rust reports it, for the AI menu and Preferences → AI connector. */
import { create } from "zustand";

import { commands, events, type McpStatus } from "@/bindings";
import { logError } from "@/ipc/errors";

type McpStore = {
  /** `null` until the first `getMcpStatus`. */
  status: McpStatus | null;
};

export const useMcpStore = create<McpStore>()(() => ({ status: null }));

const setStatus = (status: McpStatus) => useMcpStore.setState({ status });

export async function refreshMcpStatus(): Promise<void> {
  setStatus(await commands.getMcpStatus());
}

/** Turns the connector on or off; rejects when it cannot start (the status then has the reason). */
export async function setMcpEnabled(enabled: boolean): Promise<void> {
  try {
    setStatus(await commands.setMcpEnabled(enabled));
  } catch (error) {
    await refreshMcpStatus().catch(logError);
    throw error;
  }
}

/** Follows the connector: startup failures and changes made elsewhere arrive as events. */
export function startMcpSync(): () => void {
  const subscription = events.mcpStatusChanged.listen((event) => setStatus(event.payload));
  subscription.catch(logError);
  void refreshMcpStatus().catch(logError);
  return () => {
    void subscription.then((stop) => stop()).catch(() => undefined);
  };
}
