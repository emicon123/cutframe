import { commands, events } from "@/bindings";
import { useAppStore } from "@/stores/appStore";
import { useProxyStore } from "@/stores/proxyStore";

/**
 * Keeps the proxy store in step with Rust. It subscribes first and only then fetches the states,
 * so no change is missed in between; the store drops whichever is older. The number of proxy
 * layers has no getter: it is 0 until its first event. Returns a cleanup function.
 */
export function startProxySync(): () => void {
  let disposed = false;
  const { applyStates, setLayers } = useProxyStore.getState();
  const { reportError } = useAppStore.getState();
  const subscriptions = [
    events.proxyStatesChanged.listen((e) => applyStates(e.payload)),
    events.proxyLayersChanged.listen((e) => setLayers(e.payload)),
  ];
  void Promise.all(subscriptions)
    .then(async () => {
      if (disposed) return;
      applyStates(await commands.getProxyStates());
    })
    .catch(reportError);
  return () => {
    disposed = true;
    for (const subscription of subscriptions) {
      void subscription.then((stop) => stop()).catch(() => undefined);
    }
  };
}
