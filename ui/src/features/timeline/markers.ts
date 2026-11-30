/**
 * Marker lookup for the markers panel (F2.88, F2.89): jumping to the previous or next marker
 * from the playhead. Pure, so the rule is tested without a project.
 */

/**
 * The nearest marker strictly before (`direction` -1) or after (+1) `from`, or `null` when there
 * is none on that side. A marker exactly at `from` is skipped, so pressing "next" twice moves on.
 */
export function nextMarkerTime(times: readonly number[], from: number, direction: 1 | -1): number | null {
  let best: number | null = null;
  for (const time of times) {
    if (direction > 0 ? time <= from : time >= from) continue;
    if (best === null || (direction > 0 ? time < best : time > best)) best = time;
  }
  return best;
}
