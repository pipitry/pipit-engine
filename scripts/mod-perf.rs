//! Paired, single-thread release driver. Built by mod-perf.py (no Cargo edges).
#![forbid(unsafe_code)]
use new_mod::{BatchEventBus, EventHub};
use new_quickjs::{JsRuntime, PreparedCall};
use serde_json::{Value, json};
use std::{cell::Cell, hint::black_box, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const TOPICS: [&str; 3] = ["pre", "hit", "post"];
const HANDLER: &str = "function handle(key, e) { e.damage += (e.id & 7) + key.length; return e }";
const OBSERVE: &str = "function observe(key, e) {
    if (!Array.isArray(e)) return e.damage;
    let sum = 0; for (const item of e) sum += item.damage; return sum;
}";

fn payload(i: usize) -> Value {
    json!({"id":i,"damage": 7})
}

fn check_payload(value: &Value, id: usize) {
    // All 24 listeners receive their own owner name (mod-0 through mod-23).
    let damage = 7 + 24 * (id & 7) + 10 * 5 + 14 * 6;
    assert_eq!(value.as_object().map(|m| m.len()), Some(2));
    assert_eq!(value["id"], id);
    assert_eq!(value["damage"], damage);
}

fn timed(run: &mut impl FnMut() -> Result<usize>) -> Result<(u128, usize)> {
    let start = Instant::now();
    let result = black_box(run()?);
    Ok((start.elapsed().as_nanos(), result))
}

fn paired(
    name: &str,
    samples: usize,
    mut old: impl FnMut() -> Result<usize>,
    mut new: impl FnMut() -> Result<usize>,
) -> Result<()> {
    let reverse = std::env::args().nth(1).is_some_and(|s| s == "BA");
    let mut rows = Vec::with_capacity(samples);
    for i in 0..samples + 12 {
        let (a, b) = if (i % 2 == 0) ^ reverse {
            (timed(&mut old)?, timed(&mut new)?)
        } else {
            let b = timed(&mut new)?;
            (timed(&mut old)?, b)
        };
        assert_eq!(a.1, b.1, "{name}: output mismatch");
        if i >= 12 {
            rows.push((a.0, b.0));
        }
    }
    for (a, b) in rows {
        println!("{name},{a},{b}");
    }
    Ok(())
}

fn callbacks(compare_guard: bool) -> Result<()> {
    let mut buses = TOPICS.map(|_| old_mod::EventBus::default());
    let mut hub = EventHub::default();
    let mut before = Vec::new();
    let mut after: Vec<(JsRuntime, PreparedCall)> = Vec::new();
    for index in 0..24 {
        let owner = format!("mod-{index}");
        if !compare_guard {
            let mut a = old_quickjs::JsRuntime::new(Default::default())?;
            a.eval_script("callback", HANDLER)?;
            before.push(a);
        }
        let mut b = JsRuntime::new(Default::default())?;
        b.eval_script("callback", HANDLER)?;
        let call = b.prepare_global("handle")?;
        after.push((b, call));
        for (bus, topic) in buses.iter_mut().zip(TOPICS) {
            bus.subscribe(&owner, old_mod::Priority::Normal, index);
            hub.subscribe(topic, &owner, new_mod::Priority::Normal, index)?;
        }
    }
    let mut reference = Vec::new();
    for _ in 0..if compare_guard { 24 } else { 0 } {
        let mut b = JsRuntime::new(Default::default())?;
        b.eval_script("callback", HANDLER)?;
        let call = b.prepare_global("handle")?;
        reference.push((b, call));
    }
    let mut reference_faults = new_mod::FaultIsolator::default();
    let mut old_faults = old_mod::FaultIsolator::default();
    let mut new_faults = new_mod::FaultIsolator::default();
    paired(
        if compare_guard {
            "event-read-4608"
        } else {
            "callbacks-4608"
        },
        1000,
        || {
            let mut calls = 0;
            for i in 0..64 {
                if compare_guard {
                    for topic in TOPICS {
                        let mut event = new_mod::Event::new(payload(i));
                        hub.dispatch(
                            topic,
                            &mut event,
                            &mut reference_faults,
                            |key, &index, trial| {
                                let (vm, call) = &mut reference[index];
                                trial.payload =
                                    vm.call_prepared_with_key_json(call, key, &trial.payload)?;
                                calls += 1;
                                Ok(())
                            },
                        );
                        check_payload(&event.payload, i);
                        black_box(event);
                    }
                    continue;
                }
                for bus in &buses {
                    let mut event = old_mod::Event::new(payload(i));
                    bus.dispatch(&mut event, &mut old_faults, |key, &index, trial| {
                        let vm = &mut before[index];
                        let args = [vm.to_js(&key)?, vm.to_js(&trial.payload)?];
                        let result = vm.call_global("handle", &args)?;
                        trial.payload = vm.from_js(&result)?;
                        calls += 1;
                        Ok(())
                    });
                    check_payload(&event.payload, i);
                    black_box(event);
                }
            }
            assert_eq!(calls, 4608, "{:?} {:?}", old_faults, reference_faults);
            Ok(calls)
        },
        || {
            let mut calls = 0;
            for i in 0..64 {
                for topic in TOPICS {
                    let mut event = new_mod::Event::new(payload(i));
                    hub.dispatch(topic, &mut event, &mut new_faults, |key, &index, trial| {
                        let (vm, call) = &mut after[index];
                        trial.payload = vm.call_prepared_event_json(call, key, &trial.payload)?;
                        calls += 1;
                        Ok(())
                    });
                    check_payload(&event.payload, i);
                    black_box(event);
                }
            }
            assert_eq!(calls, 4608, "{:?}", new_faults);
            Ok(calls)
        },
    )
}

fn no_listeners() -> Result<()> {
    let bus = old_mod::EventBus::<()>::default();
    let hub = EventHub::<()>::default();
    let mut a = old_mod::FaultIsolator::default();
    let mut b = new_mod::FaultIsolator::default();
    paired(
        "empty-512",
        1000,
        || {
            for i in 0..512 {
                let mut event = old_mod::Event::new(payload(i));
                black_box(&bus).dispatch(&mut event, &mut a, |_, _, _| unreachable!());
                black_box(event);
            }
            Ok(0)
        },
        || {
            for i in 0..512 {
                let event = black_box(&hub).dispatch_lazy(
                    "hit",
                    &mut b,
                    || payload(i),
                    |_, _, _| unreachable!(),
                );
                assert!(black_box(event).is_none());
            }
            Ok(0)
        },
    )
}

struct Counted<'a>(&'a Cell<usize>, Value);
impl Clone for Counted<'_> {
    fn clone(&self) -> Self {
        self.0.set(self.0.get() + 1);
        Self(self.0, self.1.clone())
    }
}
fn disabled() -> Result<()> {
    let mut a = old_mod::FaultIsolator::default();
    let mut b = new_mod::FaultIsolator::default();
    let mut old = old_mod::EventBus::default();
    let mut new = new_mod::EventBus::default();
    for i in 0..24 {
        let id = format!("mod-{i}");
        a.disable(&id, old_mod::ModError::Quota);
        b.disable(&id, new_mod::ModError::Quota);
        old.subscribe(&id, old_mod::Priority::Normal, ());
        new.subscribe(&id, new_mod::Priority::Normal, ());
    }
    let clones = Cell::new(0);
    let mut before = old_mod::Event::new(Counted(&clones, payload(0)));
    let mut after = new_mod::Event::new(Counted(&clones, payload(0)));
    for _ in 0..192 {
        old.dispatch(&mut before, &mut a, |_, _, _| unreachable!());
    }
    assert_eq!(clones.replace(0), 4608);
    for _ in 0..192 {
        new.dispatch(&mut after, &mut b, |_, _, _| unreachable!());
    }
    assert_eq!(clones.get(), 0);

    // Measure plain payloads, not the clone instrumentation above.
    let mut before = old_mod::Event::new(payload(0));
    let mut after = new_mod::Event::new(payload(0));
    paired(
        "disabled-4608",
        1000,
        || {
            for _ in 0..192 {
                old.dispatch(black_box(&mut before), &mut a, |_, _, _| unreachable!());
            }
            Ok(0)
        },
        || {
            for _ in 0..192 {
                new.dispatch(black_box(&mut after), &mut b, |_, _, _| unreachable!());
            }
            Ok(0)
        },
    )
}

fn observations() -> Result<()> {
    let mut old = old_quickjs::JsRuntime::new(Default::default())?;
    let mut new = JsRuntime::new(Default::default())?;
    old.eval_script("readonly", OBSERVE)?;
    new.eval_script("readonly", OBSERVE)?;
    let mut a = old_mod::FaultIsolator::default();
    let mut b = new_mod::FaultIsolator::default();
    let mut bus = old_mod::EventBus::default();
    bus.subscribe("read", old_mod::Priority::Normal, ());
    let mut batch = BatchEventBus::default();
    batch.subscribe(
        "read",
        new_mod::Priority::Normal,
        new.prepare_global("observe")?,
    );
    paired(
        "readonly-64",
        1000,
        || {
            let mut sum = 0;
            for i in 0..64 {
                let mut event = old_mod::Event::new(payload(i));
                bus.dispatch(&mut event, &mut a, |key, _, event| {
                    let args = [old.to_js(&key)?, old.to_js(&event.payload)?];
                    let value = old.call_global("observe", &args)?;
                    sum += old.from_js::<usize>(&value)?;
                    Ok(())
                });
            }
            assert_eq!(sum, 448);
            Ok(sum)
        },
        || {
            for i in 0..64 {
                batch.push_if_active(&b, || payload(i))?;
            }
            let mut sum = 0;
            let n = batch.flush(&mut b, |key, call, items| {
                // Charge the extra copy needed to build a JSON array from a borrowed slice.
                sum = new.call_prepared_with_key_json(call, key, &Value::Array(items.to_vec()))?;
                Ok(())
            });
            assert_eq!(n, 1, "{:?}", b);
            Ok(sum)
        },
    )
}

fn service(name: &str, s: Value) -> Result<()> {
    let old = old_mod::ServicePayload::new(s.clone(), vec![]);
    let new = new_mod::ServicePayload::new(s, vec![]);
    paired(
        name,
        5000,
        || {
            black_box(&old).validate()?;
            Ok(1)
        },
        || {
            black_box(&new).validate()?;
            Ok(1)
        },
    )
}

fn main() -> Result<()> {
    callbacks(false)?;
    callbacks(true)?;
    no_listeners()?;
    disabled()?;
    observations()?;
    for kib in [16, 128] {
        service(
            &format!("service-{kib}KiB"),
            Value::String("x".repeat(1024 * kib - 2)),
        )?;
    }
    let entries: Vec<_> = (0..128)
        .map(|i| {
            json!({
                "id": i, "name": "击中🎮", "active": i % 2 == 0,
                "tags": ["line\nbreak", "\"quote\"", "path\\file", null],
                "position": [i, 1.25, -2],
            })
        })
        .collect();
    service(
        "service-mixed-128",
        json!({"topic":"事件", "entries": entries}),
    )
}
