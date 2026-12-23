/**
 * Make proxy / Remove proxy of the media panel (design `performance.md` §4.5). Not undo steps:
 * proxies are cached files, not part of the project.
 */
import { commands, type MediaId, type ProxyState } from "@/bindings";
import { t } from "@/i18n";
import { reportJobFailure } from "@/ipc/jobFailure";
import { run } from "@/stores/appStore";

type States = Readonly<Record<MediaId, ProxyState>>;

/** The items of `selected` that can get a proxy and have none (or whose last try failed). */
export function proxyMakeable(states: States, selected: readonly MediaId[]): MediaId[] {
  return selected.filter((id) => states[id] === "none" || states[id] === "failed");
}

/** The items of `selected` with a proxy, or with one waiting or being made. */
export function proxyRemovable(states: States, selected: readonly MediaId[]): MediaId[] {
  return selected.filter((id) => ["ready", "queued", "generating"].includes(states[id] ?? ""));
}

/**
 * Starts proxy jobs for `ids`. Only these jobs report a failure as a toast: automatic ones fail
 * quietly, the user did not ask for them.
 */
export async function makeProxies(ids: readonly MediaId[]): Promise<void> {
  if (ids.length === 0) return;
  const jobs = await run(commands.generateProxies([...ids]));
  await Promise.all((jobs ?? []).map((id) => reportJobFailure(id, t.mediaBin.proxy.failed)));
}

export async function removeProxies(ids: readonly MediaId[]): Promise<void> {
  if (ids.length > 0) await run(commands.removeProxies([...ids]));
}
