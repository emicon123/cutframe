# Task 0776: Keep tracking an object that comes closer

**Tier:** 3 (bug fix) · **Agents:** `backend` · **Depends on:** nothing (0766 is done)
**Spec:** `docs/design/region-tracking.md` §5.5

## Why

Reported by the user on 2026-12-25: an excavator far away is tracked and blurred well, then it drives
up, gets bigger and bigger, and the tracking breaks.

## Cause

Reproduced on generated 960 x 540 clips (an object growing 5 to 13 times). The box fell behind the
object (59 % of its size at the end of a 10x approach in 5 s, 49 % for 8x in 3 s), so a blur covered
only its middle, and a step took up to 1.4 s. Causes: at most 2 % growth per frame, templates and
pyramid levels fixed by the small first box, no matching of a box that sticks out of the picture,
and weak far matches accepted while the object is hidden.

## Scope

- **backend:** `crates/vision/src/region.rs` (levels and templates follow the box, predicted scale
  search, matching at the picture edge, stricter far matches), `region_keyframes` in `app-core` for
  boxes larger than the picture. No change to IPC, the project schema or the UI.
- Out of scope: finding an object again after a long loss; what a blur does after a loss (it stays
  at the last box, by design).

## Done when

- [x] an object that comes 8 times closer, drives away or outgrows the picture is followed within
      10-12 % of its size (`vision` tests that fail on the old tracker)
- [x] a step stays within the 3 ms budget while the box grows (`region_timing_of_a_growing_object`)
- [x] the older tracker tests pass unchanged
- [ ] not manually tested on real phone footage
