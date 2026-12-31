use super::queue::{Backend, Direction, Queue};
use super::state::{Image, Stream, draw_range};
use super::*;
use crate::{Error, Receipt};
use std::{cell::Cell, rc::Rc};

mod transfers;

#[test]
fn rectangles_and_attachment_roles() {
    for w in 1..=3 {
        for h in 1..=3 {
            let size = [w, h];
            let mut atlas = Image::new(size, TextureKind::R8).unwrap();
            let mut log = state::Journal::default();
            assert!(!atlas.sample_ready());
            assert!(atlas.upload(Rect::full(size), (w * h) as usize).is_ok());
            if w * h > 1 {
                assert!(atlas.upload(Rect::full([1, 1]), 1).is_err());
            }
            log.write(&mut atlas.contents, 0);
            assert!(atlas.sample_ready());
            assert!(!atlas.blend_ready());
            let dims = [0, 1, 2, 3, 4, u32::MAX];
            for x in dims {
                for y in dims {
                    for width in dims {
                        for height in dims {
                            let rect = Rect {
                                x,
                                y,
                                width,
                                height,
                            };
                            let valid = width > 0
                                && height > 0
                                && x as u64 + width as u64 <= w as u64
                                && y as u64 + height as u64 <= h as u64;
                            let bytes = width.wrapping_mul(height) as usize;
                            assert_eq!(atlas.upload(rect, bytes).is_ok(), valid);
                            assert!(atlas.upload(rect, 0).is_err());
                        }
                    }
                }
            }
        }
    }
    for kind in [
        TextureKind::Color,
        TextureKind::Storage,
        TextureKind::Rgba8,
        TextureKind::R8,
    ] {
        let mut input = Image::new([2; 2], kind).unwrap();
        let mut target = Image::new([2; 2], TextureKind::Color).unwrap();
        assert!(input.target(LoadOp::Load).is_err());
        assert_eq!(
            input.target(LoadOp::Clear([0.; 4])).is_ok(),
            kind == TextureKind::Color
        );
        assert!(input.target(LoadOp::Clear([f32::NAN; 4])).is_err());
        let mut log = state::Journal::default();
        log.write(&mut target.contents, 0);
        for sampled in [true, false] {
            assert!(target.read_from(&target, sampled).is_err());
            assert!(target.read_from(&input, sampled).is_err());
        }
        log.write(&mut input.contents, 0);
        assert_eq!(input.blend_ready(), kind == TextureKind::Color);
        assert_eq!(
            target.read_from(&input, true).is_ok(),
            kind != TextureKind::Storage
        );
        assert_eq!(
            target.read_from(&input, false).is_ok(),
            kind == TextureKind::Storage
        );
        log.rollback(false);
        assert!(!target.blend_ready());
    }
}

#[test]
fn buffer_bounds_and_index_metadata_roll_back() {
    let mut stream = Stream::new(BufferKind::Index32, 12).unwrap();
    let indices = [1_u32, 2, 5].map(u32::to_ne_bytes);
    assert!(stream.upload(0, &indices[0]).is_err());
    let max = stream.upload(0, indices.as_flattened()).unwrap();
    let mut log = state::Journal::default();
    log.write(&mut stream.contents, max);
    log.commit();
    assert_eq!(draw_range(3, 2, 0, Some(&stream)), Ok(6));
    assert!(stream.upload(4, &indices[1]).is_err());
    assert!(stream.check(BufferKind::Storage, 16).is_err());
    assert!(draw_range(3, 1, 1, Some(&stream)).is_err());
    assert!(draw_range(2, 1, u32::MAX, None).is_err());
    assert!(draw_range(1, 0, 0, None).is_err());
    log.write(&mut stream.contents, 9);
    log.write(&mut stream.contents, 10);
    log.rollback(false);
    assert_eq!(stream.contents.value(), Ok(5));
    let s = Stream::new(BufferKind::Storage, 32).unwrap();
    assert!(s.upload(4, &[0; 16]).is_err());
    assert!(s.upload(0, &[0; 32]).is_ok());
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Fault {
    #[default]
    None,
    Allocate,
    Acquire,
    Encode,
    Cancel,
    Submit,
    Wait,
    Idle,
}

#[derive(Default)]
struct Trace {
    live: Cell<i32>,
    allocation: Cell<Option<(u32, Direction)>>,
    acquired: Cell<u32>,
    cancelled: Cell<u32>,
    submitted: Cell<u32>,
    fault: Cell<Fault>,
}
struct Handle(Rc<Trace>);
impl Drop for Handle {
    fn drop(&mut self) {
        self.0.live.set(self.0.live.get() - 1);
    }
}
const FAULT: Error = Error::Graphics("injected");
impl Trace {
    fn check(&self, fault: Fault) -> Result<(), Error> {
        if fault == self.fault.get() {
            Err(FAULT)
        } else {
            Ok(())
        }
    }
    fn handle(self: &Rc<Self>) -> Handle {
        self.live.set(self.live.get() + 1);
        Handle(self.clone())
    }
}
#[derive(Clone, Default)]
struct Recorder(Rc<Trace>);
impl std::ops::Deref for Recorder {
    type Target = Rc<Trace>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Backend for Recorder {
    type Command = Handle;
    type Fence = Handle;
    type Set = [Handle; 2];
    fn allocate(&self, bytes: u32, direction: Direction) -> Result<Self::Set, Error> {
        self.allocation.set(Some((bytes, direction)));
        let first = self.handle();
        self.check(Fault::Allocate)?;
        Ok([first, self.handle()])
    }
    fn command(&self) -> Result<Handle, Error> {
        self.check(Fault::Acquire)?;
        self.acquired.set(self.acquired.get() + 1);
        Ok(self.handle())
    }
    fn cancel(&self, _: Handle) -> bool {
        self.cancelled.set(self.cancelled.get() + 1);
        self.check(Fault::Cancel).is_ok()
    }
    fn submit(&self, _: Handle) -> Result<Handle, Error> {
        self.submitted.set(self.submitted.get() + 1);
        self.check(Fault::Submit)?;
        Ok(self.handle())
    }
    fn wait(&self, _: &Handle) -> Result<(), Error> {
        self.check(Fault::Wait)
    }
    fn idle(&self) -> Result<(), Error> {
        self.check(Fault::Idle)
    }
}

fn setup(bytes: u32) -> (Queue<Recorder>, Rc<Trace>) {
    let trace = Rc::<Trace>::default();
    (
        Queue::new(Recorder(trace.clone()), bytes, bytes).unwrap(),
        trace,
    )
}

fn record(q: &mut Queue<Recorder>, img: &mut Image, fault: Fault) -> Result<Receipt, Error> {
    let trace = q.backend.clone();
    trace.fault.set(fault);
    let mut tx = q.begin()?;
    tx.step(|tx| {
        for expected in [0, 512] {
            tx.upload(4, |_, _, offset| {
                assert_eq!(offset, expected);
                Ok(())
            })?;
            tx.journal().write(&mut img.contents, 0);
        }
        trace.check(Fault::Encode)
    })?;
    if fault == Fault::Cancel {
        return Err(FAULT);
    }
    tx.submit()
}

#[test]
fn bounded_traces_release_every_handle_and_retry_after_faults() {
    use Fault::*;
    let faults = [None, Acquire, Allocate, Encode, Cancel, Submit, Wait];
    for a in faults {
        for b in faults {
            for c in faults {
                let (mut q, trace) = setup(516);
                let mut img = Image::new([1, 1], TextureKind::Color).unwrap();
                for fault in [a, b, c, None] {
                    let before = q.stats();
                    let initialized = img.sample_ready();
                    let result = record(&mut q, &mut img, fault);
                    let after = q.stats();
                    let accepted = u64::from(result.is_ok());
                    assert_eq!(after.submitted, before.submitted + accepted);
                    assert_eq!(after.uploads, before.uploads + accepted * 2);
                    assert_eq!(
                        trace.acquired.get(),
                        trace.cancelled.get() + trace.submitted.get()
                    );
                    assert!(after.allocated_sets <= 2);
                    if after.recovery_required {
                        assert!(!img.sample_ready());
                        assert!(matches!(q.begin(), Err(Error::RecoveryRequired)));
                        trace.fault.set(Idle);
                        assert_eq!(q.recover(), Err(FAULT));
                        trace.fault.set(None);
                        q.recover().unwrap();
                    } else {
                        assert_eq!(img.sample_ready(), initialized || result.is_ok());
                    }
                }
                assert!(img.blend_ready());
                drop(q);
                assert_eq!(trace.live.get(), 0);
            }
        }
    }
}

#[test]
fn capacity_error_and_ignored_error_abort_the_whole_frame() {
    let (mut q, trace) = setup(512);
    let mut tx = q.begin().unwrap();
    assert!(
        tx.step(|tx| {
            tx.upload(4, |_, _, _| Ok(()))?;
            tx.upload(4, |_, _, _| panic!("out of capacity"))
        })
        .is_err()
    );
    assert!(tx.submit().is_err());
    assert_eq!(trace.cancelled.get(), 1);
    assert_eq!(q.stats().uploads, 0);
    for fault in [Fault::Wait, Fault::None] {
        trace.fault.set(fault);
        let result = q.download(4, |_, _| Ok(()), |_| Ok(()));
        assert_eq!(result.is_ok(), fault == Fault::None);
    }
    assert_eq!(q.stats().reused_sets, 1);
    drop(q);
    assert_eq!(trace.live.get(), 0);
}

#[test]
fn finish_present_only_submits_work_or_a_drawable() {
    for work in [true, false] {
        for result in [Some(true), Some(false), None] {
            let (mut q, trace) = setup(16);
            let mut tx = q.begin().unwrap();
            if work {
                tx.upload(4, |_, _, _| Ok(())).unwrap();
            }
            assert_eq!(
                tx.finish_present(true, |_| result.ok_or(FAULT)),
                Ok(result.ok_or(FAULT))
            );
            let submitted = work || result == Some(true);
            assert_eq!(
                q.stats().submitted,
                u64::from(submitted),
                "{work} {result:?}"
            );
            assert_eq!(q.stats().uploads, u64::from(work));
            assert_eq!(trace.acquired.get(), 1);
            assert_eq!(trace.submitted.get(), u32::from(submitted));
            assert_eq!(trace.cancelled.get(), u32::from(!submitted));
            drop(q);
            assert_eq!(trace.live.get(), 0);
        }
    }
}

#[test]
fn only_acquired_and_submitted_surfaces_are_presented() {
    for dirty in [false, true] {
        for visible in [false, true] {
            for acquired in [false, true] {
                let (mut q, trace) = setup(16);
                let expected = if !dirty {
                    PresentOutcome::Idle
                } else if !visible || !acquired {
                    PresentOutcome::SwapchainUnavailable
                } else {
                    PresentOutcome::Presented
                };
                assert_eq!(q.present(dirty, visible, |_| Ok(acquired)), Ok(expected));
                assert_eq!(
                    trace.cancelled.get(),
                    u32::from(dirty && visible && !acquired)
                );
                assert_eq!(q.stats().submitted, u64::from(dirty && visible && acquired));
                trace.fault.set(Fault::Submit);
                assert_eq!(q.present(true, true, |_| Ok(true)), Err(FAULT));
                assert_eq!(
                    trace.acquired.get(),
                    trace.submitted.get() + trace.cancelled.get()
                );
                assert!(q.stats().recovery_required);
                drop(q);
                assert_eq!(trace.live.get(), 0);
            }
        }
    }
}

#[test]
fn unavailable_swapchain_reports_failed_cancellation_once() {
    let (mut q, trace) = setup(16);
    trace.fault.set(Fault::Cancel);
    assert_eq!(
        q.present(true, true, |_| Ok(false)),
        Err(Error::RecoveryRequired)
    );
    assert_eq!(trace.cancelled.get(), 1);
    assert_eq!(trace.submitted.get(), 0);
    assert!(q.stats().recovery_required);
    assert!(matches!(q.begin(), Err(Error::RecoveryRequired)));
    trace.fault.set(Fault::None);
    q.recover().unwrap();
    assert!(!q.stats().recovery_required);
    assert_eq!(
        q.present(true, true, |_| Ok(true)),
        Ok(PresentOutcome::Presented)
    );
    assert_eq!(trace.cancelled.get(), 1);
    assert_eq!(q.stats().submitted, 1);
    drop(q);
    assert_eq!(trace.live.get(), 0);
}

#[test]
fn unwinding_and_failed_swapchain_acquisition_release_once() {
    let (mut q, trace) = setup(512);
    let mut image = Image::new([1, 1], TextureKind::Color).unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut tx = q.begin().unwrap();
        tx.upload(4, |_, _, _| Ok(())).unwrap();
        tx.journal().write(&mut image.contents, 0);
        panic!("interrupted pass");
    }));
    assert!(result.is_err() && !image.blend_ready());
    assert_eq!(trace.cancelled.get(), 1);
    assert_eq!(q.present(true, true, |_| Err(FAULT)), Err(FAULT));
    assert_eq!(trace.cancelled.get(), 2);
    assert_eq!(trace.submitted.get(), 0);
    assert_eq!(q.begin().unwrap().submit(), Ok(Receipt::Idle));
    assert_eq!(
        record(&mut q, &mut image, Fault::None),
        Err(Error::Graphics("frame transfer capacity exceeded"))
    );
    assert_eq!(q.stats().reused_sets, 1);
    drop(q);
    assert_eq!(trace.live.get(), 0);
}
