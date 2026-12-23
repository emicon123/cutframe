//! What a full undo history holds in memory on a long timeline (design `performance.md` §5). A
//! counting allocator needs a test binary of its own. The numbers:
//!
//! `cargo test -p app-core --features test-support --test history_memory -- --nocapture`

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use app_core::command::{Edge, TrimClip};
use app_core::document::DEFAULT_HISTORY_LIMIT;
use app_core::testing::long_project::{CLIPS, MANY_CLIPS, long_project};
use app_core::{Document, Time};

/// Counts the bytes in use.
struct Counting;

static IN_USE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: forwards every call to the system allocator unchanged; only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        IN_USE.fetch_add(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller's contract is passed on unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: as above.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The most a history of [`DEFAULT_HISTORY_LIMIT`] trims may hold, per clip of the project:
/// twice what it does. Each entry keeps 16 bytes per clip and the clips it changed.
const LIMIT_PER_CLIP: usize = 20_000;

/// The only test of this binary: another one running next to it would be counted too.
#[test]
fn a_full_history_of_trims_stays_small() {
    for count in [CLIPS, MANY_CLIPS] {
        let project = long_project(count);
        let frame = project.settings.frame_rate.frame_duration();
        let main: Vec<_> = project
            .main()
            .expect("a main track")
            .clips
            .iter()
            .map(|c| c.id)
            .collect();
        let before = IN_USE.load(Ordering::Relaxed);
        let mut doc = Document::new(project);
        for n in 0..DEFAULT_HISTORY_LIMIT {
            // Around the middle of the magnetic track: every later clip moves.
            let id = main[main.len() * 2 / 5 + n % (main.len() / 5)];
            let (_, clip) = doc.project().clip(id).expect("the clip is still there");
            let end = clip.end() - Time(frame.flicks() * 2);
            doc.execute(Box::new(TrimClip::new(id, Edge::End, end, true)))
                .expect("the trim is valid");
        }
        assert_eq!(doc.history_len(), DEFAULT_HISTORY_LIMIT);
        let held = IN_USE.load(Ordering::Relaxed) - before;
        println!(
            "{count} clips, {DEFAULT_HISTORY_LIMIT} trims: {:.1} MB",
            held as f64 / 1e6
        );
        assert!(
            held <= LIMIT_PER_CLIP * count,
            "{count} clips: the history holds {held} bytes"
        );
    }
}
