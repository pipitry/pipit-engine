//! Fault injection at the driver boundary. No shader or device emulation.
use super::*;
use Event::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Allocate,
    Upload(usize),
    Acquire,
    Encode(usize),
    Cancel,
    Submit,
    Query,
    Wait,
    Read(usize),
    Idle,
    ReleaseSet(usize),
    ReleaseFence,
    Destroy,
}

#[derive(Default)]
struct Trace {
    events: RefCell<Vec<Event>>,
    fail: Cell<Option<Event>>,
    cancel_fails: Cell<bool>,
    signalled: Cell<bool>,
}

impl Trace {
    fn record(&self, event: Event) {
        self.events.borrow_mut().push(event);
    }

    fn step(&self, event: Event) -> Result<(), Error> {
        self.record(event);
        if self.fail.get() == Some(event) {
            self.fail.set(None);
            Err(Error::Driver {
                operation: "injected",
                detail: format!("{event:?}"),
            })
        } else {
            Ok(())
        }
    }

    fn take(&self) -> Vec<Event> {
        self.events.take()
    }
}

struct Probe {
    trace: Rc<Trace>,
    next: Cell<usize>,
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.trace.record(Destroy);
    }
}

struct Tracked(Rc<Trace>, Event);

impl Drop for Tracked {
    fn drop(&mut self) {
        self.0.record(self.1);
    }
}

struct Set {
    id: usize,
    len: usize,
    _handle: Tracked,
}

struct Command;

impl Driver for Probe {
    type Buffers = Set;
    type Command = Command;
    type Fence = Tracked;

    fn allocate(&self, bytes: u32) -> Result<Set, Error> {
        assert_eq!(bytes, 256);
        self.trace.step(Allocate)?;
        let id = self.next.get();
        self.next.set(id + 1);
        Ok(Set {
            id,
            len: 0,
            _handle: Tracked(self.trace.clone(), ReleaseSet(id)),
        })
    }

    fn upload(&self, buffers: &mut Set, input: &[Element]) -> Result<(), Error> {
        buffers.len = input.len();
        self.trace.step(Upload(buffers.id))
    }

    fn acquire(&self) -> Result<Command, Error> {
        self.trace.step(Acquire)?;
        Ok(Command)
    }

    fn encode(&self, _: &mut Command, set: &mut Set, bytes: u32, groups: u32) -> Result<(), Error> {
        assert_eq!(bytes as usize, set.len * 16);
        assert_eq!(groups * 128, bytes);
        self.trace.step(Encode(set.id))
    }

    fn cancel(&self, _: Command) -> bool {
        self.trace.record(Cancel);
        !self.trace.cancel_fails.get()
    }

    fn submit(&self, _: Command) -> Result<Tracked, Error> {
        self.trace.step(Submit)?;
        Ok(Tracked(self.trace.clone(), ReleaseFence))
    }

    fn ready(&self, _: &Tracked) -> bool {
        self.trace.record(Query);
        self.trace.signalled.get()
    }

    fn wait(&self, _: &Tracked) -> Result<(), Error> {
        self.trace.step(Wait)
    }

    fn read(&self, buffers: &mut Set, output: &mut [Element]) -> Result<(), Error> {
        assert_eq!(output.len(), buffers.len);
        self.trace.step(Read(buffers.id))
    }

    fn idle(&self) -> Result<(), Error> {
        self.trace.step(Idle)
    }
}

const INPUT: [Element; 16] = [[1.0; 4]; 16];

fn setup(depth: usize) -> (FrameRing<Probe>, Rc<Trace>) {
    let trace = Rc::<Trace>::default();
    let driver = Probe {
        trace: trace.clone(),
        next: Cell::new(0),
    };
    (
        FrameRing::new(driver, Limits::new(depth, 16, 8).unwrap()),
        trace,
    )
}

#[test]
fn capacity_and_dispatch_are_checked_before_allocating() {
    for invalid in [
        Limits::new(0, 8, 8),
        Limits::new(9, 8, 8),
        Limits::new(1, 0, 1),
        Limits::new(1, 8, 0),
        Limits::new(1, 129, 129),
        Limits::new(1, 9, 8),
        Limits::new(1, 65536, 1),
        Limits::new(1, usize::MAX, 128),
    ] {
        assert!(matches!(invalid, Err(Error::InvalidLimits)));
    }
    assert!(Limits::new(8, 65536, 128).is_ok());
    assert!(Limits::new(1, 65535, 1).is_ok());
    let (mut ring, trace) = setup(1);
    for len in [1, 7, 9, 15, 24] {
        assert_eq!(
            ring.submit(&vec![[0.; 4]; len]),
            Err(Error::InvalidDispatch)
        );
    }
    assert_eq!(ring.submit(&[]), Ok(Receipt::Idle));
    assert_eq!(ring.read(true), Ok(None));
    ring.recover().unwrap();
    assert_eq!(ring.stats(), Stats::default());
    drop(ring);
    assert_eq!(trace.take(), [Destroy]);
}

#[test]
fn dropping_an_unsubmitted_recording_cancels_once_and_recycles() {
    let (mut ring, trace) = setup(1);
    drop(ring.begin(&INPUT).unwrap());
    assert_eq!(trace.take(), [Allocate, Upload(0), Acquire, Cancel]);
    drop(ring.begin(&INPUT[..8]).unwrap());
    assert_eq!(ring.stats().reused_sets, 1);
    drop(ring);
    assert_eq!(
        trace.take(),
        [Upload(0), Acquire, Cancel, ReleaseSet(0), Destroy]
    );
}

#[test]
fn failed_setup_or_encode_restores_capacity_without_phantom_fences() {
    let (mut ring, trace) = setup(1);
    for (fail, expected) in [
        (Allocate, vec![Allocate]),
        (Upload(0), vec![Allocate, Upload(0)]),
        (Acquire, vec![Upload(0), Acquire]),
        (Encode(0), vec![Upload(0), Acquire, Encode(0), Cancel]),
    ] {
        trace.fail.set(Some(fail));
        assert!(ring.submit(&INPUT).is_err());
        assert_eq!(trace.take(), expected);
        assert_eq!(ring.stats().outstanding, 0);
        assert!(!ring.stats().recovery_required);
    }
    assert_eq!(ring.stats().submitted, 0);
    assert_eq!(ring.submit(&INPUT), Ok(Receipt::OffscreenSubmitted));
    assert_eq!(ring.stats().reused_sets, 3);
}

#[test]
fn consumed_command_without_fence_is_quarantined_until_confirmed_idle() {
    for (fault, terminal) in [(Submit, Submit), (Encode(0), Cancel)] {
        let (mut ring, trace) = setup(1);
        trace.fail.set(Some(fault));
        trace.cancel_fails.set(true);
        assert!(ring.submit(&INPUT).is_err());
        assert_eq!(
            trace.take(),
            [Allocate, Upload(0), Acquire, Encode(0), terminal]
        );
        assert!(ring.stats().recovery_required);
        assert_eq!(ring.submit(&INPUT), Err(Error::RecoveryRequired));
        trace.fail.set(Some(Idle));
        assert!(ring.recover().is_err());
        assert_eq!(ring.submit(&INPUT), Err(Error::RecoveryRequired));
        assert_eq!(ring.stats().reused_sets, 0);
        ring.recover().unwrap();
        assert_eq!(trace.take(), [Idle, Idle]);
        assert_eq!(ring.submit(&INPUT[..8]), Ok(Receipt::OffscreenSubmitted));
        assert_eq!(ring.stats().reused_sets, 1);
        assert_eq!(ring.stats().submitted, 1);
    }
}

#[test]
fn recovery_does_not_lose_earlier_unread_results() {
    let (mut ring, trace) = setup(2);
    assert!(ring.submit(&INPUT).is_ok());
    trace.fail.set(Some(Submit));
    assert!(ring.submit(&INPUT[..8]).is_err());
    trace.take();
    ring.recover().unwrap();
    assert!(ring.submit(&INPUT[..8]).is_ok());
    assert_eq!(ring.read(true).unwrap().unwrap().len(), 16);
    assert_eq!(
        trace.take(),
        [
            Idle,
            Upload(1),
            Acquire,
            Encode(1),
            Submit,
            Wait,
            Read(0),
            ReleaseFence
        ]
    );
}

#[test]
fn wait_and_map_failures_preserve_the_fence_and_block_reuse() {
    let (mut ring, trace) = setup(1);
    assert!(ring.submit(&INPUT).is_ok());
    trace.take();
    assert_eq!(ring.read(false), Ok(None));
    for failed in [Wait, Read(0)] {
        trace.fail.set(Some(failed));
        assert!(ring.read(true).is_err());
        assert_eq!(ring.stats().outstanding, 1);
        assert_eq!(ring.submit(&INPUT), Err(Error::Full));
    }
    assert_eq!(trace.take(), [Query, Wait, Wait, Read(0)]);
    trace.signalled.set(true);
    assert!(ring.read(false).unwrap().is_some());
    assert!(ring.read(true).unwrap().is_none());
    drop(ring);
    assert_eq!(
        trace.take(),
        [Query, Read(0), ReleaseFence, ReleaseSet(0), Destroy]
    );
}

#[test]
fn two_in_flight_recycle_only_the_completed_prefix_in_fifo_order() {
    let (mut ring, trace) = setup(2);
    for len in [8, 16] {
        assert!(ring.submit(&INPUT[..len]).is_ok());
    }
    trace.take();
    trace.signalled.set(true);
    assert_eq!(ring.submit(&INPUT), Err(Error::Full));
    assert_eq!(ring.submit(&[]), Ok(Receipt::Idle));
    assert_eq!(ring.read(false).unwrap().unwrap().len(), 8);
    assert!(ring.submit(&INPUT).is_ok());
    assert_eq!(
        trace.take(),
        [
            Query,
            Read(0),
            ReleaseFence,
            Upload(0),
            Acquire,
            Encode(0),
            Submit
        ]
    );
    for id in [1, 0] {
        assert_eq!(ring.read(true).unwrap().unwrap().len(), 16);
        assert_eq!(trace.take(), [Wait, Read(id), ReleaseFence]);
    }
    assert_eq!(
        ring.stats(),
        Stats {
            allocated_sets: 2,
            reused_sets: 1,
            submitted: 3,
            ..Stats::default()
        }
    );
}

#[test]
fn teardown_waits_before_releasing_handles_and_destroys_device_last() {
    for idle_failure in [None, Some(Idle)] {
        let (mut ring, trace) = setup(2);
        assert!(ring.submit(&INPUT).is_ok());
        trace.fail.set(Some(Submit));
        assert!(ring.submit(&INPUT).is_err());
        trace.take();
        trace.fail.set(idle_failure);
        drop(ring);
        // On device loss release means surrendering the handles to SDL for
        // deferred destruction, never reading, reusing or cancelling them.
        assert_eq!(
            trace.take(),
            [Idle, ReleaseFence, ReleaseSet(0), ReleaseSet(1), Destroy]
        );
    }
}
