use super::*;

const MIB: u32 = 1 << 20;

fn tiered(baseline: u32, max: u32) -> (Queue<Recorder>, Rc<Trace>) {
    let trace = Rc::<Trace>::default();
    (
        Queue::new(Recorder(trace.clone()), baseline, max).unwrap(),
        trace,
    )
}

fn submit(q: &mut Queue<Recorder>, bytes: u32) -> Result<Receipt, Error> {
    let mut tx = q.begin()?;
    tx.step(|tx| {
        tx.upload(bytes, |_, _, start| {
            assert_eq!(start, 0);
            Ok(())
        })
    })?;
    tx.submit()
}

#[test]
fn bounds_apply_before_allocation_and_include_padding_across_segments() {
    for (base, max) in [(0, 1), (512, 511), (1, (1 << 30) + 1), (1, u32::MAX)] {
        assert!(Queue::new(Recorder::default(), base, max).is_err());
    }
    let (mut q, t) = tiered(8 * MIB, 64 * MIB);
    for n in [0, 64 * MIB + 1, u32::MAX] {
        assert!(submit(&mut q, n).is_err());
    }
    assert_eq!(t.acquired.get(), 0);
    assert_eq!(t.allocation.get(), None);
    assert_eq!(submit(&mut q, 64 * MIB), Ok(Receipt::OffscreenSubmitted));
    assert_eq!(t.allocation.get(), Some((64 * MIB, Direction::Upload)));
    assert_eq!(q.stats().allocated_sets, 0);
    for n in [64 * MIB - 511, u32::MAX] {
        let mut tx = q.begin().unwrap();
        assert!(
            tx.step(|tx| {
                tx.upload(1, |_, _, _| Ok(()))?;
                tx.upload(n, |_, _, _| panic!("must not encode"))
            })
            .is_err()
        );
        assert!(tx.submit().is_err());
    }
    assert_eq!(q.stats().submitted, 1);
    assert_eq!(q.stats().transient_sets, 1);
    assert_eq!(q.stats().uploads, 1);
}

#[cfg(feature = "gpu")]
#[test]
fn padding_preserves_unaligned_baseline_and_last_legal_slice() {
    let (q, _) = tiered(1028, 2057);
    assert_eq!(q.padded_upload(1), Ok(4));
    assert_eq!(q.padded_upload(513), Ok(516));
    assert_eq!(q.padded_upload(1024), Ok(1024));
    assert_eq!(q.padded_upload(1029), Ok(1033));
    assert_eq!(q.padded_upload(2057), Ok(2057));
    assert!(q.padded_upload(u32::MAX).is_err());
}

#[cfg(feature = "gpu")]
#[test]
fn one_fence_owns_baseline_and_all_non_overlapping_spills() {
    let (mut q, t) = tiered(1024, 3 * MIB);
    let mut tx = q.begin().unwrap();
    for (bytes, offset, live) in [
        (1, 0, 3),
        (512, 512, 3),
        (5, 0, 5),
        (8, 512, 5),
        (MIB, 0, 7),
    ] {
        tx.upload(bytes, |_, _, local| {
            assert_eq!((local, t.live.get()), (offset, live));
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(tx.submit(), Ok(Receipt::OffscreenSubmitted));
    assert_eq!(q.stats().transient_sets, 2);
    assert_eq!(q.poll(false, |_, _| false), Ok(0));
    t.fault.set(Fault::Wait);
    assert_eq!(q.poll(true, |_, _| true), Err(FAULT));
    assert_eq!(t.live.get(), 7);
    assert_eq!(q.stats().released_transient_sets, 0);
    assert_eq!(q.poll(false, |_, _| true), Ok(1));
    assert_eq!(t.live.get(), 2);
    assert_eq!(q.stats().released_transient_sets, 2);
    t.fault.set(Fault::Allocate);
    assert_eq!(submit(&mut q, 1024), Ok(Receipt::OffscreenSubmitted));
    assert_eq!(q.stats().reused_sets, 1);
    drop(q);
    assert_eq!(t.live.get(), 0);
}

#[test]
fn full_fifo_retires_only_oldest_and_steady_frames_never_allocate() {
    let (mut q, t) = tiered(8 * MIB, 64 * MIB);
    let _ = submit(&mut q, 27 * MIB + 24000).unwrap();
    assert_eq!(t.allocation.get(), Some((28 * MIB, Direction::Upload)));
    let _ = submit(&mut q, 9 * MIB).unwrap();
    assert_eq!(q.stats().allocated_sets, 0);
    for n in 1..=2 {
        let _ = submit(&mut q, 8 * MIB).unwrap();
        assert_eq!(q.stats().released_transient_sets, n);
        assert_eq!(t.allocation.get(), Some((8 * MIB, Direction::Upload)));
    }
    t.fault.set(Fault::Allocate);
    for _ in 0..900 {
        let _ = submit(&mut q, 4 * MIB + 32768).unwrap();
    }
    assert_eq!(q.stats().allocated_sets, 2);
    assert_eq!(q.stats().reused_sets, 900);
    assert_eq!(q.stats().transient_sets, 2);
    assert_eq!(t.live.get(), 6);
}

#[test]
fn mixed_failure_rolls_back_or_quarantines_every_segment_until_idle() {
    for fault in [Fault::Allocate, Fault::Encode, Fault::Cancel, Fault::Submit] {
        let (mut q, t) = tiered(512, 1024);
        let mut image = Image::new([1, 1], TextureKind::Color).unwrap();
        let mut tx = q.begin().unwrap();
        let result = tx.step(|tx| {
            tx.upload(4, |_, _, _| Ok(()))?;
            tx.journal().write(&mut image.contents, 0);
            t.fault.set(fault);
            tx.upload(512, |_, _, _| t.check(Fault::Encode))?;
            t.check(Fault::Cancel)
        });
        assert_eq!(result.is_ok(), fault == Fault::Submit);
        assert!(tx.submit().is_err());
        assert!(!image.sample_ready());
        assert_eq!(q.stats().uploads, 0);
        let spills = u64::from(fault != Fault::Allocate);
        assert_eq!(q.stats().transient_sets, spills);
        if matches!(fault, Fault::Cancel | Fault::Submit) {
            assert!(matches!(q.begin(), Err(Error::RecoveryRequired)));
            t.fault.set(Fault::Idle);
            assert_eq!(q.recover(), Err(FAULT));
            assert_eq!(q.stats().released_transient_sets, 0);
            assert_eq!(t.live.get(), 4);
            t.fault.set(Fault::None);
            q.recover().unwrap();
        }
        assert_eq!(t.live.get(), 2);
        assert_eq!(q.stats().released_transient_sets, spills);
        t.fault.set(Fault::Allocate);
        let _ = submit(&mut q, 512).unwrap();
        assert_eq!(q.stats().reused_sets, 1);
        drop(q);
        assert_eq!(t.live.get(), 0);
    }
}

#[test]
fn dedicated_readback_lives_through_mapping_even_on_error() {
    let (mut q, t) = tiered(512, 1031);
    for result in [Err(FAULT), Ok(())] {
        let read = q.download(
            1031,
            |_, _| Ok(()),
            |_| {
                assert_eq!(t.live.get(), 3);
                result
            },
        );
        assert_eq!(read.is_ok(), q.stats().downloads == 2);
        assert_eq!(t.allocation.get(), Some((1031, Direction::Download)));
        assert_eq!(t.live.get(), 0);
    }
    assert_eq!(q.stats().download_maps, 1);
    assert_eq!(q.stats().allocated_sets, 0);
    assert_eq!(q.stats().released_transient_sets, 2);
}
