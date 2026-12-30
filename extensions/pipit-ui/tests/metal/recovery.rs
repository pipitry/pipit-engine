//! The standalone Metal executable owns these two test-only SDL ABI shims.
//! Exercise the real Core transaction, journal rollback and device idle wait.
use super::{
    steady::{check_digits, send},
    *,
};
use std::{
    cell::Cell,
    ffi::{c_char, c_void},
    ptr,
    sync::OnceLock,
};

type Command = *mut c_void;
type Fence = *mut c_void;
unsafe extern "C" {
    fn SDL_SubmitGPUCommandBuffer(cmd: Command) -> bool;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

thread_local! {
    static LOSE_FENCE: Cell<bool> = const { Cell::new(false) };
    static FAIL_CANCEL: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn lose_next_fence() {
    LOSE_FENCE.set(true);
}

// RTLD_NEXT on Darwin skips the executable and finds the linked SDL3 dylib.
const NEXT: *mut c_void = ptr::without_provenance_mut(usize::MAX);

#[unsafe(export_name = "SDL_SubmitGPUCommandBufferAndAcquireFence")]
unsafe extern "C" fn submit(cmd: Command) -> Fence {
    if LOSE_FENCE.replace(false) {
        // SAFETY: submit the acquired command exactly once, genuinely without a fence.
        assert!(unsafe { SDL_SubmitGPUCommandBuffer(cmd) });
        return ptr::null_mut();
    }
    type Submit = unsafe extern "C" fn(Command) -> Fence;
    static REAL: OnceLock<Submit> = OnceLock::new();
    // SAFETY: exact SDL ABI, linked for the lifetime of the process.
    unsafe {
        let real = REAL.get_or_init(|| {
            let p = dlsym(NEXT, c"SDL_SubmitGPUCommandBufferAndAcquireFence".as_ptr());
            assert!(!p.is_null());
            std::mem::transmute::<*mut c_void, Submit>(p)
        });
        real(cmd)
    }
}

#[unsafe(export_name = "SDL_CancelGPUCommandBuffer")]
unsafe extern "C" fn cancel(cmd: Command) -> bool {
    type Cancel = unsafe extern "C" fn(Command) -> bool;
    static REAL: OnceLock<Cancel> = OnceLock::new();
    // SAFETY: same ABI and ownership as above; consume even on injected failure.
    unsafe {
        let real = REAL.get_or_init(|| {
            let p = dlsym(NEXT, c"SDL_CancelGPUCommandBuffer".as_ptr());
            assert!(!p.is_null());
            std::mem::transmute::<*mut c_void, Cancel>(p)
        });
        real(cmd) && !FAIL_CANCEL.replace(false)
    }
}

pub fn run(
    gpu: &mut GraphicsDevice<'_>,
    target: GpuTextureId,
    program: &Program<'_>,
    patch: &Program<'_>,
) -> Result<(), Error> {
    let (mut ui, id) = steady::counter();
    let mut submit = Submitter::new(gpu, program, patch, [6, 3], 4)?;
    let empty = gpu.gpu_texture(TARGET)?;
    ui.advance(0, surface(), &[]);
    let f = ui.prepare_frame().expect("first");
    assert_eq!(send(gpu, target, &mut submit, &f)?.atlas_bytes, 18);
    for (text, expected, cancel) in [("02", 72, false), ("03", 96, true)] {
        ui.set_fixed_text(id, Some(text));
        let f = ui.prepare_frame().expect("delta");
        assert_eq!(f.bytes().len(), 320);
        assert_eq!(f.uploads()[0].rect().width, 3);
        assert_eq!(f.uploads()[0].rect().height, 3);
        if cancel {
            FAIL_CANCEL.set(true);
            let bad = submit.submit(
                gpu,
                &f,
                empty,
                LoadOp::Load,
                |_| unreachable!(),
                |_, _| unreachable!(),
            );
            assert!(bad.is_err());
        } else {
            lose_next_fence();
            assert!(matches!(
                send(gpu, target, &mut submit, &f),
                Err(Error::Driver {
                    operation: "submit and acquire fence",
                    ..
                })
            ));
        }
        assert!(gpu.stats().recovery_required);
        println!("uncertain cancel={cancel}: recovery_required, delta 320/640 B + 9/18 B");
        gpu.recover()?;
        assert!(!gpu.stats().recovery_required);
        // A failed restore must not clear the reinitialization requirement.
        assert!(
            submit
                .submit(
                    gpu,
                    &f,
                    empty,
                    LoadOp::Load,
                    |_| unreachable!(),
                    |_, _| unreachable!()
                )
                .is_err()
        );
        assert!(!gpu.stats().recovery_required);
        let uploads = gpu.stats().uploads;
        let full = send(gpu, target, &mut submit, &f)?;
        assert_eq!(full.instance_bytes, 640);
        assert_eq!(full.atlas_rect, Some(Rect::full([6, 3])));
        assert_eq!(full.atlas_bytes, 18);
        assert_eq!(gpu.stats().uploads - uploads, 3);
        let clean = ui.prepare_frame().expect("static");
        assert!(!clean.dirty);
        assert_eq!(
            send(gpu, target, &mut submit, &clean)?,
            Transfers::default()
        );
        assert_eq!(gpu.stats().uploads - uploads, 3);
        println!("recovered: {full:?}, 3 uploads incl. full rows; static: 0");
        check_digits(gpu, target, expected)?;
    }
    ui.set_fixed_text(id, Some("04"));
    let mut f = ui.prepare_frame().expect("incremental after recovery");
    f.dirty = false;
    assert_eq!(send(gpu, target, &mut submit, &f)?.atlas_bytes, 9);
    check_digits(gpu, target, 120)?;
    gpu.release_texture(empty)?;
    submit.release(gpu)
}
