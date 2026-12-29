//! A counting allocator for memory profiles (the `memprof` feature only; never in a release build): the live heap bytes,
//! their peak and the allocations, and marks a program sets at its phases (`mark`), so a profile names what holds the
//! memory. A binary turns it on with `#[global_allocator] static A: taclang::memprof::Counting = taclang::memprof::Counting;`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static MARKS: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());

/// The system allocator, counted.
pub struct Counting;

fn grow(n: usize) {
    let now = LIVE.fetch_add(n, Ordering::Relaxed) + n;
    PEAK.fetch_max(now, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            grow(l.size());
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = System.alloc_zeroed(l);
        if !p.is_null() {
            grow(l.size());
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l);
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        ALLOCS.fetch_sub(1, Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = System.realloc(p, l, n);
        if !q.is_null() {
            if n >= l.size() {
                grow(n - l.size());
            } else {
                LIVE.fetch_sub(l.size() - n, Ordering::Relaxed);
            }
        }
        q
    }
}

/// The live heap bytes now.
pub fn live() -> usize {
    LIVE.load(Ordering::Relaxed)
}

/// The most live heap bytes so far.
pub fn peak() -> usize {
    PEAK.load(Ordering::Relaxed)
}

/// The live allocations now.
pub fn allocs() -> usize {
    ALLOCS.load(Ordering::Relaxed)
}

/// Notes the live bytes under a label.
pub fn mark(label: impl Into<String>) {
    let label = label.into();
    let n = live();
    if let Ok(mut m) = MARKS.lock() {
        m.push((label, n));
    }
}

/// The marks so far (label, live bytes), taken out.
pub fn take_marks() -> Vec<(String, usize)> {
    MARKS
        .lock()
        .map(|mut m| std::mem::take(&mut *m))
        .unwrap_or_default()
}
