use super::*;
use pipit_ui::UiRuntime;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    hint::black_box,
};

#[global_allocator]
static ALLOCATOR: Counter = Counter;
struct Counter;
thread_local! { static CALLS:Cell<usize>=const {Cell::new(0)}; }
// SAFETY: forwards every operation to System with exactly the supplied layout.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = CALLS.try_with(|v| v.set(v.get().saturating_add(1)));
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

pub(super) fn send(
    gpu: &mut GraphicsDevice<'_>,
    target: GpuTextureId,
    submit: &mut Submitter<'_>,
    f: &UiFrame<'_>,
) -> Result<Transfers, Error> {
    Ok(submit
        .submit(
            gpu,
            f,
            target,
            CLEAR,
            |_| unreachable!(),
            |_, _| unreachable!(),
        )?
        .1)
}

pub(super) fn counter() -> (UiRuntime<Stamp>, pipit_ui::dom::NodeId) {
    let mut doc = Document::new();
    doc.add_css(
        "counter",
        "span {font-size:4px; width:20px; height:8px; color:white;}",
    )
    .expect("CSS");
    let id = doc.create_element(doc.root(), "span");
    doc.set_text(id, "01");
    // Exactly two 3x3 residents. The first stays pinned; changing the second
    // forces one eviction per update, with an unaligned nine-byte R8 patch.
    let ui = UiRuntime::new(doc, Stamp::default(), [6, 3]).expect("counter");
    (ui, id)
}

pub fn run(
    gpu: &mut GraphicsDevice<'_>,
    target: GpuTextureId,
    program: &Program<'_>,
    patch: &Program<'_>,
) -> Result<(), Error> {
    let (mut ui, id) = counter();
    let mut submit = Submitter::new(gpu, program, patch, [6, 3], 4)?;
    let digits = ["01", "02", "03", "04", "05", "06", "07", "08", "09"];
    for (i, text) in digits.iter().enumerate() {
        ui.set_fixed_text(id, Some(text));
        ui.advance(i as u64, surface(), &[]);
        let f = ui.prepare_frame().expect("counter frame");
        let t = send(gpu, target, &mut submit, &f)?;
        assert_eq!(t.atlas_bytes, if i == 0 { 18 } else { 9 });
        assert_eq!(send(gpu, target, &mut submit, &f)?, Transfers::default());
    }
    let before = CALLS.get();
    black_box(vec![42; black_box(64)]);
    let positive = CALLS.get() - before;
    assert!(positive > 0);
    let stats = gpu.stats();
    let before = CALLS.get();
    for i in 0..300 {
        assert!(!ui.advance(100 + i, surface(), &[]).needs_redraw);
        let f = ui.prepare_frame().expect("static frame");
        assert_eq!(send(gpu, target, &mut submit, &f)?, Transfers::default());
    }
    let idle = CALLS.get() - before;
    assert_eq!(idle, 0);
    assert_eq!(gpu.stats().uploads - stats.uploads, 0);
    assert_eq!(gpu.stats().submitted - stats.submitted, 300);
    println!("static x300: {idle} allocations, 0 instance + 0 atlas bytes, control {positive}");
    let stats = gpu.stats();
    let before = CALLS.get();
    for i in 0..300 {
        assert!(ui.set_fixed_text(id, Some(digits[i % digits.len()])));
        ui.advance(400 + i as u64, surface(), &[]);
        let f = ui.prepare_frame().expect("HUD frame");
        let t = send(gpu, target, &mut submit, &f)?;
        assert_eq!(t.instance_bytes, 320);
        assert_eq!(
            t.atlas_rect,
            Some(Rect {
                x: 3,
                y: 0,
                width: 3,
                height: 3
            })
        );
        assert_eq!(t.atlas_bytes, 9);
    }
    let updates = CALLS.get() - before;
    assert_eq!(updates, 0);
    assert_eq!(gpu.stats().uploads - stats.uploads, 600);
    println!(
        "evicting HUD x300: {updates} allocations, 320 instance + 9 R8 bytes/frame (12 B packed)"
    );
    check_digits(gpu, target, 96)?;
    // Drop an upload, then present the next clean frame to the same renderer.
    for (text, redraw, expected) in [("08", false, 216), ("07", true, 192)] {
        ui.set_fixed_text(id, Some(text));
        assert!(ui.prepare_frame().expect("skipped").dirty);
        let mut f = ui.prepare_frame().expect("resync");
        assert!(!f.dirty && f.uploads().is_empty());
        f.dirty = redraw; // A host redraw request cannot resurrect the missed patch.
        assert_eq!(send(gpu, target, &mut submit, &f)?.atlas_bytes, 18);
        check_digits(gpu, target, expected)?;
    }
    submit.release(gpu)
}

pub(super) fn check_digits(
    gpu: &mut GraphicsDevice<'_>,
    target: GpuTextureId,
    second: u8,
) -> Result<(), Error> {
    compare(gpu, target, "HUD pinned + replaced cell", 1, |x, y| {
        if x >= 16 || y >= 8 {
            return BLACK;
        }
        let value = if x < 8 { 24 } else { second };
        [value, value, value, 255]
    })
}
