use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

struct Counter;

#[global_allocator]
static ALLOCATOR: Counter = Counter;

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: System receives the original layouts and pointers. Const TLS needs no
// heap, try_with tolerates teardown, and counting cannot overflow-panic. The
// default realloc and alloc_zeroed both route through alloc.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = CALLS.try_with(|count| count.set(count.get().wrapping_add(1)));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

pub fn allocations(work: impl FnOnce()) -> usize {
    let before = CALLS.get();
    work();
    CALLS.get().wrapping_sub(before)
}
