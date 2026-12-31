use pipit_mod::*;
use std::cell::Cell;

#[test]
fn transactional_dispatch_skips_disabled_before_clone() -> Result<()> {
    struct Counter<'a>(&'a Cell<usize>, usize);
    impl Clone for Counter<'_> {
        fn clone(&self) -> Self {
            self.0.set(self.0.get() + 1);
            Self(self.0, self.1)
        }
    }
    let mut hub = EventHub::default();
    let mut faults = FaultIsolator::default();
    for topic in ["", "  ", &"x".repeat(MAX_TOPIC_BYTES + 1)] {
        assert!(hub.subscribe(topic, "a", Priority::Low, ()).is_err());
    }
    for id in ["disabled", "error", "error", "panic", "cancel", "later"] {
        hub.subscribe("hit", id, Priority::Normal, ())?;
    }
    hub.subscribe("hit", "first", Priority::High, ())?;
    hub.subscribe("absent", "disabled", Priority::Normal, ())?;
    faults.disable("disabled", ModError::Quota);
    assert_eq!(hub.topics().collect::<Vec<_>>(), ["absent", "hit"]);
    assert_eq!(hub.bus("hit").unwrap().len(), 7);
    assert_eq!(hub.active_len("hit", &faults), 6);
    for topic in ["absent", "missing"] {
        assert!(!hub.has_active(topic, &faults));
        assert!(
            hub.dispatch_lazy::<()>(topic, &mut faults, || panic!(), |_, _, _| panic!())
                .is_none()
        );
        assert_eq!(
            hub.dispatch_readonly_lazy::<()>(topic, &mut faults, || panic!(), |_, _, _| panic!()),
            0
        );
    }
    let clones = Cell::new(0);
    let mut seen = Vec::new();
    let result = hub
        .dispatch_lazy(
            "hit",
            &mut faults,
            || Counter(&clones, 0),
            |id, _, trial| {
                seen.push((id.to_string(), trial.payload.1));
                trial.payload.1 += 1;
                if id != "first" {
                    trial.cancel();
                }
                match id {
                    "panic" => panic!(),
                    "error" => Err(ModError::Quota),
                    _ => Ok(()),
                }
            },
        )
        .unwrap();
    assert_eq!(clones.get(), 4);
    assert_eq!(
        seen,
        [
            ("first".into(), 0),
            ("error".into(), 1),
            ("panic".into(), 1),
            ("cancel".into(), 1)
        ]
    );
    assert!(result.cancelled());
    assert_eq!(result.payload.1, 2);
    assert_eq!(hub.active_len("hit", &faults), 3);
    assert!(faults.disabled("panic"));
    Ok(())
}

#[test]
fn host_clone_panic_escapes_and_cancelled_or_disabled_events_do_not_clone() {
    struct HostPayload;
    impl Clone for HostPayload {
        fn clone(&self) -> Self {
            panic!("host clone")
        }
    }
    let mut faults = FaultIsolator::default();
    let mut bus = EventBus::default();
    for id in ["a", "b"] {
        bus.subscribe(id, Priority::Normal, ());
    }
    let mut event = Event::new(HostPayload);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bus.dispatch(&mut event, &mut faults, |_, _, _| unreachable!());
    }));
    assert!(result.is_err());
    assert_eq!(faults.failures().count(), 0);
    event.cancel();
    bus.dispatch(&mut event, &mut faults, |_, _, _| unreachable!());
    assert_eq!(faults.failures().count(), 0);
    for id in ["a", "b"] {
        faults.disable(id, ModError::Quota);
    }
    bus.dispatch(
        &mut Event::new(HostPayload),
        &mut faults,
        |_, _, _| unreachable!(),
    );
}

#[test]
fn registration_limits_span_topics_and_flush_uses_current_observers() -> Result<()> {
    let mut hub = EventHub::default();
    let p = Priority::Normal;
    assert_eq!(hub.try_subscribe("x", "a", p, (), 0), Err(ModError::Quota));
    assert!(hub.try_subscribe("", "a", p, (), 1).is_err());
    hub.subscribe("x", "a", p, ())?;
    hub.try_subscribe("x", "a", p, (), 2)?;
    assert_eq!(hub.try_subscribe("y", "b", p, (), 2), Err(ModError::Quota));
    assert!(hub.bus("y").is_none());
    assert_eq!(hub.bus("x").unwrap().len(), 2);

    let mut batch = BatchEventBus::default();
    let mut faults = FaultIsolator::default();
    assert_eq!(batch.try_subscribe("early", p, (), 0), Err(ModError::Quota));
    batch.subscribe("early", p, ());
    assert!(batch.push_if_active(&faults, || 42)?);
    faults.disable("early", ModError::Quota);
    batch.try_subscribe("late", p, (), 2)?;
    assert_eq!(batch.try_subscribe("extra", p, (), 2), Err(ModError::Quota));
    assert_eq!(batch.observers().len(), 2);
    let mut seen = Vec::new();
    assert_eq!(
        batch.flush(&mut faults, |owner, _, items| {
            seen.push((owner.to_owned(), items.to_vec()));
            Ok(())
        }),
        1
    );
    assert_eq!(seen, [("late".to_owned(), vec![42])]);
    Ok(())
}

#[test]
fn readonly_is_shared_and_profiled_failures_do_not_escape() -> Result<()> {
    struct Unique;
    let payload = Unique;
    let mut faults = FaultIsolator::default();
    let mut profiler = ModProfiler::default();
    let mut hub = EventHub::default();
    for id in ["panic", "error", "ok"] {
        hub.subscribe("tick", id, Priority::Low, ())?;
    }
    let n = hub.dispatch_readonly_profiled(
        "tick",
        &payload,
        &mut faults,
        &mut profiler,
        |id, _, item| {
            assert!(std::ptr::eq(&payload, item));
            match id {
                "panic" => panic!(),
                "error" => Err(ModError::Quota),
                _ => Ok(()),
            }
        },
    );
    assert_eq!(n, 1);
    assert_eq!(
        hub.dispatch_readonly("tick", &payload, &mut faults, |_, _, _| Ok(())),
        1
    );
    let mut event = Event::new(0);
    hub.dispatch_profiled("tick", &mut event, &mut faults, &mut profiler, |_, _, e| {
        e.payload += 1;
        Ok(())
    });
    assert_eq!(event.payload, 1);
    for id in ["panic", "error"] {
        assert_eq!(profiler.owner_summary(id).unwrap().faults, 1);
        assert_eq!(profiler.owner_summary(id).unwrap().calls, 1);
    }
    assert_eq!(profiler.owner_summary("ok").unwrap().calls, 2);
    Ok(())
}

#[test]
fn batch_quota_chunk_order_faults_and_storage_reuse() -> Result<()> {
    struct Item(usize);
    let mut faults = FaultIsolator::default();
    for max_items in [0, MAX_BATCH_ITEMS + 1] {
        assert!(BatchEventBus::<Item, ()>::new(BatchConfig { max_items }).is_err());
    }
    let mut batch = BatchEventBus::new(BatchConfig { max_items: 5 })?;
    assert!(!batch.push_if_active(&faults, || panic!())?);
    assert_eq!(batch.flush(&mut faults, |_, _, _| panic!()), 0);
    batch.subscribe("b", Priority::Low, ());
    for id in ["panic", "error", "a"] {
        batch.subscribe(id, Priority::High, ());
    }
    for i in 0..5 {
        assert!(batch.push_if_active(&faults, || Item(i))?);
    }
    assert_eq!(
        batch.push_if_active(&faults, || panic!()),
        Err(ModError::Quota)
    );
    assert!(
        batch
            .flush_chunked(0, &mut faults, |_, _, _| panic!())
            .is_err()
    );
    assert_eq!(batch.len(), 5);
    let capacity = batch.capacity();
    let mut calls = Vec::new();
    assert_eq!(
        batch.flush_chunked(2, &mut faults, |id, _, items| {
            calls.push((id.to_string(), items[0].0, items.len()));
            match id {
                "panic" => panic!(),
                "error" => Err(ModError::Quota),
                _ => Ok(()),
            }
        })?,
        6
    );
    assert_eq!(
        calls,
        [
            ("panic".into(), 0, 2),
            ("error".into(), 0, 2),
            ("a".into(), 0, 2),
            ("b".into(), 0, 2),
            ("a".into(), 2, 2),
            ("b".into(), 2, 2),
            ("a".into(), 4, 1),
            ("b".into(), 4, 1)
        ]
    );
    assert!(batch.is_empty());
    assert_eq!(batch.capacity(), capacity);
    let mut profiler = ModProfiler::default();
    for i in 0..3 {
        batch.push_if_active(&faults, || Item(i))?;
    }
    assert_eq!(
        batch.flush_profiled("log", &mut faults, &mut profiler, |_, _, _| Ok(())),
        2
    );
    assert_eq!(profiler.owner_summary("a").unwrap().batch_items, 3);
    batch.push_if_active(&faults, || Item(5))?;
    for id in ["a", "b"] {
        faults.disable(id, ModError::Quota);
    }
    assert_eq!(batch.flush(&mut faults, |_, _, _| panic!()), 0);
    assert!(!batch.push_if_active(&faults, || panic!())?);
    assert!(batch.is_empty());
    Ok(())
}

#[test]
fn bounded_profiler_uses_nearest_rank_and_lifetime_totals() -> Result<()> {
    let config = ProfilerConfig {
        window_size: 100,
        max_series: 2,
        frame_budget_ns: Some(95),
    };
    for bad in [
        ProfilerConfig {
            window_size: 0,
            ..config
        },
        ProfilerConfig {
            max_series: usize::MAX,
            ..config
        },
        ProfilerConfig {
            frame_budget_ns: Some(u64::MAX),
            ..config
        },
    ] {
        assert!(ModProfiler::new(bad).is_err());
    }
    let mut p = ModProfiler::new(config)?;
    p.record_tick(1000);
    for i in (1..=100).rev() {
        p.record_tick(i);
    }
    let tick = p.tick_summary();
    assert_eq!(
        (tick.samples, tick.calls, tick.over_budget, tick.total_ns),
        (100, 101, 6, 6050)
    );
    assert_eq!(
        (tick.p50_ns, tick.p95_ns, tick.p99_ns, tick.max_ns),
        (50, 95, 99, 1000)
    );
    assert!(!p.record_call("a", &"x".repeat(193), 0, false, 0));
    assert!(p.record_call("a", "x", 1, true, 2));
    assert!(p.record_call("a", "y", 2, false, 4));
    assert!(!p.record_call("b", "y", 4, false, 1));
    assert!(p.record_call("a", "y", u64::MAX, false, 1));
    assert_eq!(p.dropped(), 2);
    let owner = p.owner_summary("a").unwrap();
    assert_eq!(
        (owner.total_ns, owner.faults, owner.calls, owner.batch_items),
        (u64::MAX, 1, 3, 7)
    );
    assert_eq!(
        p.top_offenders(1),
        [("a", "y", p.series_summary("a", "y").unwrap())]
    );
    p.reset();
    assert_eq!(p.tick_summary(), LatencyStats::default());
    assert_eq!(p.dropped(), 0);
    assert!(p.top_offenders(1).is_empty());
    Ok(())
}
