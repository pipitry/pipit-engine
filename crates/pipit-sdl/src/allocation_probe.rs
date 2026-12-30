//! Opt-in integration-test instrumentation. No allocator is installed in the library.
#[doc(hidden)]
#[macro_export]
macro_rules! allocation_probe {
    () => {
        // Producer-thread Rust heap traffic only. SDL and its audio thread are outside the probe.
        use std::alloc::{GlobalAlloc, Layout, System};
        use std::cell::Cell;
        use std::hint::black_box;

        thread_local! { static ALLOCS: Cell<usize> = const { Cell::new(0) }; }

        struct Counter;
        #[global_allocator]
        static COUNTER: Counter = Counter;

        // SAFETY: preserve every allocation contract by delegating unchanged to System.
        unsafe impl GlobalAlloc for Counter {
            unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
                ALLOCS.set(ALLOCS.get() + 1);
                unsafe { System.alloc(layout) }
            }

            unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
                unsafe { System.dealloc(ptr, layout) }
            }
        }

        pub fn check(label: &str, run: impl FnOnce()) {
            ALLOCS.set(0);
            black_box(Box::new(black_box(1_u64)));
            let control = ALLOCS.replace(0);
            run();
            let steady = ALLOCS.get();
            println!("{label}: allocations={steady}, control={control}");
            assert!(control > 0);
            assert_eq!(steady, 0);
        }
    };
}
