use super::*;
use State::*;
use std::collections::{HashSet, VecDeque};

const PCM: [Frame; BLOCK] = [[0.25, -0.5]; BLOCK];
const ZERO: [Frame; BLOCK] = [[0.; 2]; BLOCK];

#[test]
fn offsets_gain_pause_retirement_and_slot_identity() {
    for bad in [f32::NAN, -1., f32::INFINITY] {
        assert!(Volume::linear(bad).is_none());
    }
    let clip = [[1., 1.], [0.25, -0.5], [-0.75, 0.]];
    let mut mixer = Mixer::<2>::default();
    let play = |m: &mut Mixer<'_, 2>| m.play(&PCM, 0, Volume::UNITY, true);
    assert!(mixer.play(&clip, 3, Volume::UNITY, false).is_none());
    let a = mixer
        .play(&clip, 1, Volume::linear(2.).unwrap(), false)
        .unwrap();
    let b = play(&mut mixer).unwrap();
    assert!(play(&mut mixer).is_none());
    let mut out = PCM;
    assert_eq!(mixer.mix(&mut out), 2);
    assert_eq!(&out[..3], &[[0.5, -1.], [-1., 0.], [0.; 2]]);
    assert_eq!(mixer.position(a), None);
    assert_eq!(mixer.position(b), Some(0));
    let c = play(&mut mixer).unwrap();
    assert_ne!(c, a);
    assert_eq!(mixer.retire(a), None);
    for id in [b, c] {
        mixer.set_paused(id, false).unwrap();
    }
    mixer.set_volume(b, Volume::linear(0.5).unwrap()).unwrap();
    assert_eq!(mixer.mix(&mut out), BLOCK);
    assert_eq!(out, [[0.375, -0.75]; BLOCK]);
    assert_eq!(mixer.live(), 0);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Node {
    state: State,
    depth: usize,
    paused: bool,
    // Last successful flush has not been followed by a successful put.
    flushed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Call {
    Pause,
    Clear,
    Query,
    Put,
    Resume,
    Flush,
}
use Call::*;

struct Device {
    depth: usize,
    paused: bool,
    fault: Option<Call>,
    flushed: bool,
    wrote: usize,
}

impl Device {
    fn check(&self, call: Call) -> Result<(), Error> {
        if self.fault == Some(call) {
            Err(Error::RecoveryRequired)
        } else {
            Ok(())
        }
    }
}

impl Queue for Device {
    fn queued(&self) -> Result<usize, Error> {
        self.check(Query)?;
        Ok(self.depth)
    }

    fn put(&mut self, frames: &[Frame]) -> Result<(), Error> {
        assert!(self.depth <= LOW && (1..=BLOCK).contains(&frames.len()));
        assert!(frames.iter().any(|&f| f != [0.; 2]));
        self.check(Put)?;
        self.flushed = false;
        self.wrote += frames.len();
        self.depth += frames.len();
        Ok(())
    }

    fn pause(&mut self) -> Result<(), Error> {
        self.check(Pause)?;
        self.paused = true;
        Ok(())
    }

    fn clear(&mut self) -> Result<(), Error> {
        assert!(self.paused);
        self.check(Clear)?;
        self.depth = 0;
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Error> {
        assert!(!self.paused && !self.flushed);
        self.check(Flush)?;
        self.flushed = true;
        Ok(())
    }

    fn resume(&mut self) -> Result<(), Error> {
        assert!(self.paused && self.depth > 0);
        self.check(Resume)?;
        self.paused = false;
        Ok(())
    }
}

impl Node {
    fn pump(self, fault: Option<Call>) -> Pump<Device> {
        Pump {
            state: self.state,
            queue: Device {
                depth: self.depth,
                paused: self.paused,
                fault,
                flushed: self.flushed,
                wrote: 0,
            },
        }
    }

    fn tick(self, clip: &[Frame], fault: Option<Call>) -> Node {
        let mut pump = self.pump(fault);
        let mut mixer = Mixer::<1>::default();
        let id = mixer.play(clip, 0, Volume::UNITY, false);
        let result = pump.tick(&mut mixer);
        let next = snapshot(&pump);
        if result.is_err() {
            assert!(fault.is_some());
            assert_eq!(next.state, Discard);
            assert_eq!(next.flushed, self.flushed && pump.queue.wrote == 0);
            if matches!(fault, Some(Put | Resume)) {
                assert_eq!(mixer.position(id.unwrap()), Some(0));
            }
            return next;
        }
        let depth = if self.state == Discard { 0 } else { self.depth };
        let blocked = depth > LOW && id.is_some();
        let audible = clip.first().is_some_and(|&f| f != [0.; 2]);
        let added = if audible && !blocked { clip.len() } else { 0 };
        assert_eq!(result, Ok(added));
        assert_eq!(pump.queue.wrote, added);
        assert_eq!(mixer.live(), usize::from(blocked));
        let expected = if blocked {
            self.state
        } else if added > 0 {
            Stream
        } else if self.state == Stream || (self.state == Drain && depth > 0) {
            Drain
        } else {
            Idle
        };
        assert_eq!(
            next,
            Node {
                state: expected,
                depth: depth + added,
                paused: expected == Idle,
                flushed: added == 0 && (self.flushed || expected == Drain),
            }
        );
        next
    }
}

fn snapshot(pump: &Pump<Device>) -> Node {
    Node {
        state: pump.state,
        depth: pump.queue.depth,
        paused: pump.queue.paused,
        flushed: pump.queue.flushed,
    }
}

const INITIAL: Node = Node {
    state: Discard,
    depth: 0,
    paused: true,
    flushed: false,
};

#[test]
fn backpressure_keeps_the_flushed_tail_when_demand_disappears() {
    let mut pump = INITIAL.pump(None);
    let mut mixer = Mixer::<1>::default();
    let clip = [PCM[0]; HIGH];
    mixer.play(&clip, 0, Volume::UNITY, false).unwrap();
    for _ in 0..3 {
        assert_eq!(pump.tick(&mut mixer), Ok(BLOCK));
    }
    assert_eq!(mixer.live(), 0);
    assert_eq!(pump.tick(&mut mixer), Ok(0));
    let tail = snapshot(&pump);
    assert_eq!((tail.state, tail.depth, tail.flushed), (Drain, HIGH, true));
    for pause in [true, false] {
        let id = mixer.play(&PCM, 0, Volume::UNITY, false).unwrap();
        assert_eq!(pump.tick(&mut mixer), Ok(0));
        assert_eq!(mixer.position(id), Some(0));
        if pause {
            mixer.set_paused(id, true).unwrap();
        } else {
            mixer.retire(id).unwrap();
        }
        assert_eq!(pump.tick(&mut mixer), Ok(0));
        assert_eq!(snapshot(&pump), tail);
        if pause {
            mixer.retire(id).unwrap();
        }
    }
    assert_eq!(pump.queue.wrote, HIGH);
}

#[test]
fn finite_queue_closure_and_progress() {
    // Arbitrary schedules reduce to one-frame consumption, reset, demand
    // classes and one failed native operation per step. Endpoints represent
    // short/full writes; the controller branches on depth, not tail length.
    let mut seen = HashSet::new();
    let mut pending = VecDeque::from([INITIAL]);
    let mut edges = 0;
    while let Some(node) = pending.pop_front() {
        if !seen.insert(node) {
            continue;
        }
        assert!(node.depth <= HIGH);
        if node.state == Idle {
            assert!(node.paused && node.depth == 0);
        }
        if matches!(node.state, Stream | Drain) {
            assert!(!node.paused);
            assert_eq!(node.flushed, node.state == Drain);
        }
        let mut visit = |next: Node| {
            edges += 1;
            if !seen.contains(&next) {
                pending.push_back(next);
            }
        };
        if !node.paused && node.depth > 0 {
            visit(Node {
                depth: node.depth - 1,
                ..node
            });
        }
        for fault in [None, Some(Pause), Some(Clear)] {
            let mut pump = node.pump(fault);
            assert_eq!(pump.discard().is_ok(), fault.is_none());
            assert_eq!(pump.state(), Discard);
            visit(snapshot(&pump));
        }
        for clip in [&[][..], &ZERO, &PCM[..1], &PCM] {
            for fault in [
                None,
                Some(Query),
                Some(Pause),
                Some(Clear),
                Some(Put),
                Some(Resume),
                Some(Flush),
            ] {
                visit(node.tick(clip, fault));
            }
        }
        // Conditional liveness: faults stop, the device consumes its tail.
        let mut quiet = node.tick(&[], None);
        if !quiet.paused {
            quiet.depth = 0;
        }
        let idle = quiet.tick(&[], None);
        assert_eq!((idle.state, idle.depth), (Idle, 0));
        assert_eq!(idle.tick(&PCM, None).state, Stream);
        let mut demand = node.tick(&PCM, None);
        if demand.state == Drain {
            assert!(demand.depth > LOW);
            demand.depth = LOW;
            demand = demand.tick(&PCM, None);
        }
        assert_eq!(demand.state, Stream);
    }
    // Interior tail lengths cannot escape the closure either.
    for depth in 0..=HIGH {
        for state in [Drain, Stream] {
            assert!(seen.contains(&Node {
                state,
                depth,
                paused: false,
                flushed: state == Drain,
            }));
        }
    }
    assert_eq!((seen.len(), edges), (4616, 146168));
    println!("{} reachable queue states, {edges} transitions", seen.len());
}

#[test]
fn muted_paused_cancelled_and_faulted_writes() {
    let clip = [[0.25, -0.5]; HIGH + 1];
    let mut mixer = Mixer::<2>::default();
    let id = mixer.play(&clip, 0, Volume::MUTED, false).unwrap();
    let mut pump = INITIAL.pump(None);
    let tick = |p: &mut Pump<Device>, m: &mut Mixer<'_, 2>| p.tick(m).unwrap();
    assert_eq!(tick(&mut pump, &mut mixer), 0);
    assert_eq!(pump.state(), Idle);
    mixer.set_volume(id, Volume::UNITY).unwrap();
    for _ in 0..3 {
        assert_eq!(tick(&mut pump, &mut mixer), BLOCK);
    }
    assert_eq!(tick(&mut pump, &mut mixer), 0);
    assert_eq!(mixer.position(id), Some(HIGH));
    mixer.set_paused(id, true).unwrap();
    assert_eq!(tick(&mut pump, &mut mixer), 0);
    assert_eq!(pump.state(), Drain);
    pump.queue.depth = 1;
    mixer.set_paused(id, false).unwrap();
    assert_eq!(tick(&mut pump, &mut mixer), 1);
    assert_eq!(pump.state(), Stream);
    assert_eq!(mixer.live(), 0);
    mixer.play(&[[1., 1.]], 0, Volume::UNITY, false).unwrap();
    mixer.play(&[[-1., -1.]], 0, Volume::UNITY, false).unwrap();

    assert_eq!(tick(&mut pump, &mut mixer), 0);
    assert_eq!(mixer.live(), 0);
    pump.queue.depth = HIGH + 1;
    assert!(pump.tick(&mut mixer).is_err());
    assert_eq!(pump.state(), Discard);
    assert_eq!(tick(&mut pump, &mut mixer), 0);
    assert_eq!(
        snapshot(&pump),
        Node {
            state: Idle,
            flushed: true,
            ..INITIAL
        }
    );
}
