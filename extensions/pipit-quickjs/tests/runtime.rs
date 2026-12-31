#![cfg(feature = "runtime")]
#![forbid(unsafe_code)]
use pipit_quickjs::*;
use std::{cell::Cell, rc::Rc, time::Duration};

fn vm() -> JsRuntime {
    JsRuntime::new(Default::default()).unwrap()
}
fn text(value: Value) -> String {
    match value {
        Value::String(s) => s.to_utf8_lossy(),
        _ => panic!("{value:?}"),
    }
}

#[test]
fn modern_js_jobs_and_globals() {
    let mut vm = vm();
    let value = vm
        .eval_script(
            "modern.js",
            "class T { #x=2; read(){return this.#x} } [1,2,3].toReversed().at(0) + new T()?.read()",
        )
        .unwrap();
    assert_eq!(value, Value::Int(5));
    vm.eval_script(
        "jobs.js",
        "let n=0; function count(){return n}; Promise.resolve().then(()=>n++).then(()=>n++)",
    )
    .unwrap();
    assert_eq!(vm.drain_jobs(0), Ok(0));
    assert_eq!(vm.drain_jobs(1), Ok(1));
    assert_eq!(vm.call_global("count", &[]), Ok(Value::Int(1)));
    assert_eq!(vm.drain_jobs(9), Ok(1));
    assert_eq!(vm.call_global("count", &[]), Ok(Value::Int(2)));
}

#[test]
fn closure_synthetic_module_and_top_level_await() {
    let mut vm = vm();
    let count = Rc::new(Cell::new(0));
    let state = count.clone();
    vm.register_fn("add", move |_: &mut Scope<'_>, a: i32, b: i32| {
        state.set(state.get() + 1);
        Ok(a.wrapping_add(b))
    })
    .unwrap();
    let twice = vm
        .function("double", |scope: &mut Scope<'_>| {
            let arg = scope.arg(0);
            Ok(Value::number(2.0 * scope.to_number(&arg)?))
        })
        .unwrap();
    vm.register_host_module("pipit:core", vec![("double".into(), twice)])
        .unwrap();
    vm.mount_module("mod:main", "import {double} from 'pipit:core'; const n=await Promise.resolve(2); export function tick(x){return add(double(x),n)}").unwrap();
    assert!(matches!(
        vm.eval_module("mod:main"),
        Err(JsError::Pending(_))
    ));
    assert!(vm.drain_jobs(10).unwrap() > 0);
    assert_eq!(
        vm.call_export("mod:main", "tick", &[Value::Int(20)]),
        Ok(Value::Int(42))
    );
    assert_eq!(count.get(), 1);
    assert!(vm.mount_module("mod:main", "").is_err());
    assert!(vm.mount_module("pipit:core", "").is_err());
}

#[test]
fn uncatchable_interrupt_recovery_jobs_and_timeout() {
    let mut vm = JsRuntime::new(SandboxLimits {
        interrupt_polls: 4,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        vm.eval_script("loop", "try { while(true){} } catch(e) { 1 }"),
        Err(JsError::BudgetExceeded)
    );
    assert_eq!(vm.eval_script("next", "21*2"), Ok(Value::Int(42)));
    vm.eval_script("job", "Promise.resolve().then(()=>{while(true){}})")
        .unwrap();
    assert_eq!(vm.drain_jobs(1), Err(JsError::BudgetExceeded));
    let mut timed = JsRuntime::new(SandboxLimits {
        timeout: Some(Duration::from_millis(2)),
        interrupt_polls: u32::MAX,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        timed.eval_script("loop", "while(true){}"),
        Err(JsError::Timeout)
    );
}

#[test]
fn interrupted_module_is_terminal_on_entry_and_resume() -> Result<(), JsError> {
    for prefix in ["", "await 0;"] {
        let mut vm = JsRuntime::new(SandboxLimits {
            interrupt_polls: 8,
            ..Default::default()
        })?;
        vm.eval_script("setup", "globalThis.runs=0")?;
        vm.mount_module(
            "mod:dep",
            &format!("++runs; {prefix} while(true){{}} export function read(){{return 1}}"),
        )?;
        vm.mount_module("mod:entry", "export {read} from './dep'")?;
        let entry = "mod:entry";
        if prefix.is_empty() {
            assert_eq!(vm.eval_module(entry), Err(JsError::BudgetExceeded));
        } else {
            assert_eq!(vm.eval_module(entry), Err(JsError::Pending(entry.into())));
            assert_eq!(vm.drain_jobs(8), Err(JsError::BudgetExceeded));
        }
        for _ in 0..2 {
            assert_eq!(vm.eval_module(entry), Err(JsError::BudgetExceeded));
            assert_eq!(
                vm.call_export(entry, "read", &[]),
                Err(JsError::BudgetExceeded)
            );
            assert_eq!(
                vm.prepare_export(entry, "read").unwrap_err(),
                JsError::BudgetExceeded
            );
        }
        assert_eq!(vm.eval_script("after", "runs")?, Value::Int(1));
    }
    Ok(())
}

#[test]
fn repeated_partial_drains_settle_success_and_rejection_once() -> Result<(), JsError> {
    let mut vm = vm();
    vm.mount_module(
        "mod:ok",
        "globalThis.calls=1; await 1; await 2; ++calls; export function read(){return calls}",
    )?;
    for _ in 0..2 {
        assert_eq!(
            vm.eval_module("mod:ok"),
            Err(JsError::Pending("mod:ok".into()))
        );
        assert_eq!(vm.drain_jobs(1)?, 1);
    }
    vm.drain_jobs(10)?;
    assert_eq!(vm.call_export("mod:ok", "read", &[])?, Value::Int(2));
    vm.mount_module("mod:no", "await Promise.reject(Error('TLA rejected'))")?;
    assert!(matches!(vm.eval_module("mod:no"), Err(JsError::Pending(_))));
    vm.drain_jobs(10)?;
    for _ in 0..2 {
        assert!(
            matches!(vm.eval_module("mod:no"), Err(JsError::Exception { message, .. }) if message.contains("TLA rejected"))
        );
    }
    Ok(())
}

#[test]
fn mounting_a_missing_static_dependency_can_unblock_loading() -> Result<(), JsError> {
    let mut vm = vm();
    vm.mount_module("mod:entry", "export {read} from './late'")?;
    assert_eq!(
        vm.eval_module("mod:entry"),
        Err(JsError::ForbiddenImport("mod:late".into()))
    );
    vm.mount_module("mod:late", "export function read(){return 42}")?;
    assert_eq!(vm.call_export("mod:entry", "read", &[])?, Value::Int(42));
    Ok(())
}

#[test]
fn reserved_heap_and_stack_caps_are_fallible() {
    assert!(matches!(
        JsRuntime::new(SandboxLimits {
            memory_bytes: 64,
            ..Default::default()
        }),
        Err(JsError::MemoryLimit)
    ));
    let mut vm = JsRuntime::new(SandboxLimits {
        memory_bytes: 4 << 20,
        stack_registers: 512,
        native_depth: 4,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        vm.eval_script("recursion", "function dive(){return dive()+1} dive()"),
        Err(JsError::StackOverflow)
    );
    assert_eq!(
        vm.eval_script("native", "function nest(){[0].map(nest)} nest()"),
        Err(JsError::StackOverflow)
    );
    assert_eq!(
        vm.eval_script(
            "memory",
            "const chunks=[]; for(;;) chunks.push(new Array(1024).fill(0))"
        ),
        Err(JsError::MemoryLimit)
    );
}

#[test]
fn budgets_cover_exports_module_bodies_and_binary_allocations() {
    let mut vm = JsRuntime::new(SandboxLimits {
        memory_bytes: 4 << 20,
        interrupt_polls: 8,
        ..Default::default()
    })
    .unwrap();
    vm.mount_module("mod:tick", "export function frame(){while(true){}}")
        .unwrap();
    assert_eq!(
        vm.call_export("mod:tick", "frame", &[]),
        Err(JsError::BudgetExceeded)
    );
    vm.mount_module("mod:loop", "while(true){}").unwrap();
    assert_eq!(vm.eval_module("mod:loop"), Err(JsError::BudgetExceeded));
    assert_eq!(
        vm.eval_script("buffer", "new ArrayBuffer(8 * 1024 * 1024)"),
        Err(JsError::MemoryLimit)
    );
}

#[test]
fn js_exception_stack_and_syntax() {
    let mut vm = vm();
    let error = vm
        .eval_script("site.js", "function f(){throw new Error('no')} f()")
        .unwrap_err();
    assert!(
        matches!(error, JsError::Exception {ref message, ref stack} if message.contains("no") && stack.contains("site.js") && stack.contains("at f")),
        "{error:?}"
    );
    assert!(
        matches!(vm.eval_script("bad.js", "let = ;"), Err(JsError::Syntax { module, .. }) if module == "bad.js")
    );
    vm.mount_module("mod:throws", "throw Error('from module')")
        .unwrap();
    assert!(
        matches!(vm.eval_module("mod:throws"), Err(JsError::Exception { message, .. }) if message.contains("from module"))
    );
}

#[test]
fn virtual_siblings_and_callback_failure_are_realm_local() {
    let mut rt = vm();
    rt.mount_module("mod:lib", "export function read(){return 42}")
        .unwrap();
    rt.mount_module("mod:main", "export {read} from './lib'")
        .unwrap();
    assert!(rt.modules().has("mod:lib"));
    assert_eq!(rt.call_export("mod:main", "read", &[]), Ok(Value::Int(42)));
    rt.register_fn("broken", |_: &mut Scope<'_>| -> JsResult<Value> {
        panic!("host")
    })
    .unwrap();
    assert!(matches!(
        rt.eval_script("panic", "broken()"),
        Err(JsError::Host(_))
    ));
    assert!(matches!(
        rt.eval_script("after", "1"),
        Err(JsError::Host(_))
    ));
    assert_eq!(vm().eval_script("other", "1"), Ok(Value::Int(1)));
}

#[test]
fn sandbox_has_no_ambient_authority() {
    let mut vm = vm();
    let globals = vm.eval_script("check", "[typeof fetch, typeof read, typeof load, typeof process, typeof require, typeof Deno].join(',')").unwrap();
    assert_eq!(text(globals), ["undefined"; 6].join(","));
    for (i, name) in [
        "../../etc/passwd",
        "file:/etc/passwd",
        "node:fs",
        "pipit:no",
        "mod:../foo",
        ":capture",
    ]
    .into_iter()
    .enumerate()
    {
        let module = format!("mod:test{i}");
        vm.mount_module(&module, &format!("import '{name}'"))
            .unwrap();
        assert!(
            matches!(vm.eval_module(&module), Err(JsError::ForbiddenImport(_))),
            "{name}"
        );
    }
    let result = vm.eval_script("async", "import('file:/etc/passwd')");
    assert!(
        matches!(result, Err(JsError::ForbiddenImport(_)))
            || matches!(vm.drain_jobs(4), Err(JsError::ForbiddenImport(_)))
    );
}

#[test]
fn independent_clocks_seeds_and_bounded_logs() {
    let fresh = |seed| {
        JsRuntime::with_host(PipitHost {
            virtual_time_ms: 123,
            seed,
            limits: SandboxLimits {
                log_entries: 2,
                ..Default::default()
            },
        })
        .unwrap()
    };
    let mut a = fresh(45);
    let mut b = fresh(45);
    let mut c = fresh(46);
    for _ in 0..8 {
        let next = |runtime: &mut JsRuntime| runtime.eval_script("rng", "Math.random()").unwrap();
        let x = next(&mut a);
        assert_eq!(x, next(&mut b));
        assert_ne!(x, next(&mut c));
    }
    a.set_virtual_time_ms(789);
    assert_eq!(a.eval_script("clock", "Date.now()"), Ok(Value::Int(789)));
    assert_eq!(b.eval_script("clock", "Date.now()"), Ok(Value::Int(123)));
    a.eval_script("log", "globalThis.secret=42; console.log(1); console.warn('warn',2); console.error('树'.repeat(5000))").unwrap();
    let logs = a.take_logs();
    assert_eq!(logs.len(), 2);
    assert_eq!(logs[0].message, "warn 2");
    assert_eq!(logs[0].level, LogLevel::Warn);
    assert_eq!(logs[1].level, LogLevel::Error);
    assert_eq!(logs[1].virtual_time_ms, 789);
    assert!(logs[1].message.len() <= 4096);
    assert!(a.take_logs().is_empty() && b.take_logs().is_empty());
    assert_eq!(
        b.eval_script("secret", "globalThis.secret"),
        Ok(Value::Undefined)
    );
}

#[test]
fn array_buffer_float32_subview_and_copy_on_write() {
    let mut vm = vm();
    vm.eval_script("buffers", "function change(b){new Uint8Array(b)[1]=42} function sub(v){v[1]*=2;return v.subarray(1,3)}").unwrap();
    static DATA: &[u8] = &[1, 2, 3];
    for buffer in [
        vm.static_buffer(DATA).unwrap(),
        vm.array_buffer(DATA).unwrap(),
    ] {
        vm.call_global("change", std::slice::from_ref(&buffer))
            .unwrap();
        assert_eq!(vm.with_bytes(&buffer, |b| b.to_vec()).unwrap(), [1, 42, 3]);
        assert_eq!(DATA[1], 2);
    }
    let array = vm.float32_array(&[0., 1.5, -2.25, 4.]).unwrap();
    let sub = vm.call_global("sub", &[array]).unwrap();
    assert_eq!(vm.read_f32(&sub).unwrap(), [3., -2.25]);
}

#[cfg(feature = "serde")]
#[test]
fn serde_objects_round_trip_even_when_globals_replaced() {
    #[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
    struct Event {
        name: String,
        id: i32,
    }
    let mut vm = vm();
    vm.eval_script("json", "JSON=null; function tick(e){e.id++; return e}")
        .unwrap();
    let mut event = Event {
        name: "中文".into(),
        id: 41,
    };
    let value = vm.to_js(&event).unwrap();
    let result = vm.call_global("tick", &[value]).unwrap();
    event.id += 1;
    assert_eq!(vm.from_js::<Event>(&result).unwrap(), event);
}
