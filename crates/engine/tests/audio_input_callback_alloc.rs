//! The input callback never allocates (design `audio-basics.md` §5.5.1, CLAUDE.md rule 4):
//! `InputCallback` runs 10,000 device buffers under a global allocator that counts allocations of
//! the calling thread, with a full ring (lost frames), 1 and 2 device channels, every channel
//! mode, and f32, i16, i32 and u16 samples.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use engine::audio::record::{InputCallback, InputChannel, input_ring};

struct Counting;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static COUNT: Cell<u64> = const { Cell::new(0) };
}

fn note() {
    // `try_with`: the allocator also runs while thread locals are torn down.
    let _ = COUNTING.try_with(|counting| {
        if counting.get() {
            let _ = COUNT.try_with(|count| count.set(count.get() + 1));
        }
    });
}

// SAFETY: forwards every call to the system allocator unchanged; only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        // SAFETY: the caller's contract is passed on unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        note();
        // SAFETY: as above.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note();
        // SAFETY: as above.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note();
        // SAFETY: as above.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Runs `f` and returns the allocations it made on this thread.
fn allocations(f: impl FnOnce()) -> u64 {
    COUNT.with(|c| c.set(0));
    COUNTING.with(|c| c.set(true));
    f();
    COUNTING.with(|c| c.set(false));
    COUNT.with(|c| c.get())
}

const SR: u32 = 48_000;

#[test]
fn the_input_callback_never_allocates() {
    for channels in [1usize, 2] {
        for channel in [InputChannel::Mix, InputChannel::First, InputChannel::Second] {
            let (producer, mut consumer) = input_ring();
            let mut callback = InputCallback::new(producer, channel, channels, SR);
            let f32s = vec![0.25f32; 441 * channels];
            let i16s = vec![1_000i16; 1_100 * channels];
            let i32s = vec![-5i32; 480 * channels];
            let u16s = vec![40_000u16; 64 * channels];
            let mut capture = 0u64;
            let count = allocations(|| {
                for call in 0..10_000u64 {
                    capture += 10_000_000;
                    match call % 4 {
                        0 => callback.process_at(&f32s, capture),
                        1 => callback.process_at(&i16s, capture),
                        2 => callback.process_at(&i32s, capture),
                        _ => callback.process_at(&u16s, capture),
                    }
                    // The writer drains only now and then: the ring fills up and frames are lost.
                    if call % 3_000 == 2_999 {
                        while consumer.pop().is_ok() {}
                    }
                }
            });
            assert_eq!(count, 0, "{channels} channels, {channel:?}");
        }
    }
}
