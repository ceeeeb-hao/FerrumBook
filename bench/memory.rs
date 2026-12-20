//! Separate, single-threaded accounting binary only. Never linked into timed runs.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Meter;
#[global_allocator]
static METER: Meter = Meter;
static CALLS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);

pub fn counters() -> (usize, usize, usize) {
    (CALLS.load(Relaxed), BYTES.load(Relaxed), LIVE.load(Relaxed))
}

// SAFETY: delegate every allocation and its unchanged pointer/layout to
// System. The counters cannot allocate or unwind. GlobalAlloc's defaults
// implement realloc via allocate/copy/free, charged as one fresh request.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller supplied a valid nonzero layout.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            CALLS.fetch_add(1, Relaxed);
            BYTES.fetch_add(layout.size(), Relaxed);
            LIVE.fetch_add(layout.size(), Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        // SAFETY: this is the allocation and layout returned by System.
        unsafe { System.dealloc(p, layout) }
    }
}
