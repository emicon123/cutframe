import { commands, events } from "@/bindings";
import { useAppStore } from "@/stores/appStore";
import { applyRenderCache } from "@/stores/renderCacheStore";

/**
 * Keeps the render cache store in step with Rust. It subscribes first and only then fetches the
 * view, so no change is missed in between. Views of one project revision carry no order of their
 * own, so the answer is dropped once an event has arrived: the event is at least as new, or one
 * that is follows it. Returns a cleanup function.
 */
export function startRenderCacheSync(): () => void {
  let disposed = false;
  let received = false;
  const subscription = events.renderCacheChanged.listen((e) => {
    received = true;
    applyRenderCache(e.payload);
  });
  void subscription
    .then(async () => {
      if (disposed) return;
      const view = await commands.getRenderCache();
      if (!received) applyRenderCache(view);
    })
    .catch(useAppStore.getState().reportError);
  return () => {
    disposed = true;
    void subscription.then((stop) => stop()).catch(() => undefined);
  };
}
