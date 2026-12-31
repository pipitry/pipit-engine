#![cfg(feature = "runtime")]
#![forbid(unsafe_code)]

use pipit_quickjs::{JsError, JsRuntime, SandboxLimits, Value};
use std::time::Duration;

fn limited() -> Result<JsRuntime, JsError> {
    JsRuntime::new(SandboxLimits {
        interrupt_polls: 8,
        timeout: None,
        ..Default::default()
    })
}

fn pending(vm: &mut JsRuntime, name: &str) {
    assert_eq!(vm.eval_module(name), Err(JsError::Pending(name.into())));
}

fn terminal(vm: &mut JsRuntime, name: &str, error: &JsError) {
    assert_eq!(&vm.eval_module(name).unwrap_err(), error);
    assert_eq!(&vm.prepare_export(name, "read").unwrap_err(), error);
    assert_eq!(&vm.call_export(name, "read", &[]).unwrap_err(), error);
}

#[test]
fn async_dependency_resumes_a_sync_parent_without_a_capability() -> Result<(), JsError> {
    let mut vm = limited()?;
    vm.mount_module("mod:dep", "await 0;")?;
    vm.mount_module("mod:entry", "import 'mod:dep'; while (true) {}")?;
    pending(&mut vm, "mod:entry");
    assert_eq!(vm.drain_jobs(8), Err(JsError::BudgetExceeded));
    terminal(&mut vm, "mod:entry", &JsError::BudgetExceeded);
    assert_eq!(vm.eval_script("after", "6*7")?, Value::Int(42));
    Ok(())
}

#[test]
fn swallowed_interrupt_stops_before_the_next_fifo_job() -> Result<(), JsError> {
    let mut vm = limited()?;
    vm.mount_module("mod:dep", "await 0;")?;
    vm.mount_module(
        "mod:entry",
        "import 'mod:dep'; Promise.resolve().then(()=>globalThis.later=1); while(true){}",
    )?;
    pending(&mut vm, "mod:entry");
    assert_eq!(vm.drain_jobs(8), Err(JsError::BudgetExceeded));
    assert_eq!(
        vm.eval_script("before", "globalThis.later")?,
        Value::Undefined
    );
    assert_eq!(vm.drain_jobs(8)?, 1);
    assert_eq!(vm.eval_script("after", "later")?, Value::Int(1));
    terminal(&mut vm, "mod:entry", &JsError::BudgetExceeded);
    Ok(())
}

#[test]
fn denied_import_cannot_mask_a_later_interrupt() -> Result<(), JsError> {
    for batch in [1, 8] {
        let mut vm = limited()?;
        vm.mount_module(
            "mod:entry",
            "void import('mod:missing'); await 0; while (true) {}",
        )?;
        pending(&mut vm, "mod:entry");
        if batch == 1 {
            assert_eq!(
                vm.drain_jobs(1),
                Err(JsError::ForbiddenImport("mod:missing".into()))
            );
            pending(&mut vm, "mod:entry");
        }
        assert_eq!(vm.drain_jobs(batch), Err(JsError::BudgetExceeded));
        terminal(&mut vm, "mod:entry", &JsError::BudgetExceeded);
        assert_eq!(vm.eval_script("after", "1")?, Value::Int(1));
    }
    Ok(())
}

#[test]
fn interruption_preserves_settled_promises_and_fails_every_waiter() -> Result<(), JsError> {
    let mut vm = limited()?;
    for (name, body) in [
        ("mod:ok", "await 0; export function read(){return 42}"),
        ("mod:no", "await 0; throw Error('original rejection')"),
        ("mod:idle", "await new Promise(()=>{})"),
        ("mod:loop", "await 0; await 0; while(true){}"),
    ] {
        vm.mount_module(name, body)?;
        pending(&mut vm, name);
    }
    // No eval_module refresh between settlement and the interrupt in this drain.
    assert_eq!(vm.drain_jobs(8), Err(JsError::BudgetExceeded));
    for name in ["mod:idle", "mod:loop"] {
        terminal(&mut vm, name, &JsError::BudgetExceeded);
    }
    assert_eq!(vm.call_export("mod:ok", "read", &[])?, Value::Int(42));
    assert!(
        matches!(vm.eval_module("mod:no"), Err(JsError::Exception { message, .. })
        if message.contains("original rejection"))
    );
    Ok(())
}

#[test]
fn shared_graph_requires_a_new_realm_on_entry_or_resume() -> Result<(), JsError> {
    for prefix in ["", "await 0;"] {
        let mut vm = limited()?;
        vm.mount_module("mod:ready", "export const read=()=>42")?;
        let ns = vm.eval_module("mod:ready")?;
        vm.mount_module("mod:idle", "await new Promise(()=>{})")?;
        pending(&mut vm, "mod:idle");
        vm.mount_module(
            "mod:shared",
            &format!("{prefix} while(true){{}} export const x=1"),
        )?;
        for name in ["mod:entry_a", "mod:entry_b"] {
            vm.mount_module(name, "import 'mod:shared'; export const read=()=>1")?;
        }
        if prefix.is_empty() {
            assert_eq!(vm.eval_module("mod:entry_a"), Err(JsError::BudgetExceeded));
        } else {
            pending(&mut vm, "mod:entry_a");
            assert_eq!(vm.drain_jobs(8), Err(JsError::BudgetExceeded));
        }
        for name in ["mod:entry_a", "mod:idle", "mod:shared", "mod:entry_b"] {
            terminal(&mut vm, name, &JsError::BudgetExceeded);
        }
        vm.mount_module("mod:fresh", "globalThis.ran=1")?;
        terminal(&mut vm, "mod:fresh", &JsError::BudgetExceeded);
        vm.eval_script("dynamic", "void import('mod:fresh')")?;
        assert_eq!(vm.drain_jobs(8), Err(JsError::BudgetExceeded));
        assert_eq!(vm.eval_module("mod:ready")?, ns);
        assert_eq!(vm.call_export("mod:ready", "read", &[])?, Value::Int(42));
        assert_eq!(
            vm.eval_script("script", "globalThis.ran")?,
            Value::Undefined
        );
    }
    Ok(())
}

#[test]
fn deadline_stops_a_resumed_module_even_after_a_denied_import() -> Result<(), JsError> {
    let mut vm = JsRuntime::new(SandboxLimits {
        timeout: Some(Duration::from_millis(100)),
        interrupt_polls: u32::MAX,
        ..Default::default()
    })?;
    vm.mount_module(
        "mod:entry",
        "void import('mod:missing'); await 0; while(true){}",
    )?;
    pending(&mut vm, "mod:entry");
    assert_eq!(vm.drain_jobs(8), Err(JsError::Timeout));
    terminal(&mut vm, "mod:entry", &JsError::Timeout);
    vm.mount_module("mod:other", "export const read=()=>1")?;
    terminal(&mut vm, "mod:other", &JsError::Timeout);
    Ok(())
}

#[test]
fn memory_and_stack_failures_are_terminal_module_errors() -> Result<(), JsError> {
    for (body, error) in [
        ("new ArrayBuffer(8*1024*1024)", JsError::MemoryLimit),
        (
            "function dive(){return dive()+1} dive()",
            JsError::StackOverflow,
        ),
    ] {
        for prefix in ["", "await 0;", "void import('mod:missing'); await 0;"] {
            let mut vm = JsRuntime::new(SandboxLimits {
                memory_bytes: 4 << 20,
                stack_registers: 512,
                ..Default::default()
            })?;
            vm.mount_module("mod:entry", &format!("{prefix} {body}"))?;
            if !prefix.is_empty() {
                pending(&mut vm, "mod:entry");
                // Oxide delivers these limits via a rejected evaluation promise.
                assert_eq!(vm.drain_jobs(8), Err(error.clone()));
            }
            terminal(&mut vm, "mod:entry", &error);
            vm.mount_module("mod:new", "export const x=1")?;
            terminal(&mut vm, "mod:new", &error);
        }
    }
    Ok(())
}

fn pending_pair(first: &str) -> Result<JsRuntime, JsError> {
    let mut vm = JsRuntime::new(SandboxLimits {
        memory_bytes: 4 << 20,
        stack_registers: 512,
        ..Default::default()
    })?;
    vm.mount_module("mod:a", &format!("await 0; {first}"))?;
    vm.mount_module(
        "mod:b",
        "await 0; await 0; globalThis.later = 1; export const read = () => 42;",
    )?;
    pending(&mut vm, "mod:a");
    pending(&mut vm, "mod:b");
    Ok(vm)
}

fn assert_fifo_failure(first: &str, error: JsError) -> Result<(), JsError> {
    for batch in [1, 8] {
        let mut vm = pending_pair(first)?;
        // A's rejection reaches its entry before B resumes its second await.
        let mut result = Ok(0);
        for _ in 0..(8 / batch) {
            result = vm.drain_jobs(batch);
            if result != Ok(batch) {
                break;
            }
        }
        assert_eq!(result, Err(error.clone()), "batch {batch}");
        assert_eq!(
            vm.eval_script("probe", "globalThis.later")?,
            Value::Undefined,
            "batch {batch}"
        );
        terminal(&mut vm, "mod:a", &error);
        terminal(&mut vm, "mod:b", &error);
    }
    Ok(())
}

#[test]
fn memory_rejection_stops_other_waiters_in_any_batch() -> Result<(), JsError> {
    assert_fifo_failure("new ArrayBuffer(8 * 1024 * 1024);", JsError::MemoryLimit)
}

#[test]
fn stack_rejection_stops_other_waiters_in_any_batch() -> Result<(), JsError> {
    assert_fifo_failure(
        "function dive() { return dive() + 1; } dive();",
        JsError::StackOverflow,
    )
}

#[test]
fn ordinary_rejection_keeps_draining_and_allows_new_entries() -> Result<(), JsError> {
    let mut vm = pending_pair("throw new Error('normal');")?;
    vm.drain_jobs(8)?;
    assert!(
        matches!(vm.eval_module("mod:a"), Err(JsError::Exception { message, .. })
        if message.contains("normal"))
    );
    assert_eq!(vm.eval_script("probe", "globalThis.later")?, Value::Int(1));
    assert_eq!(vm.call_export("mod:b", "read", &[])?, Value::Int(42));
    vm.mount_module("mod:new", "export const read = () => 7;")?;
    assert_eq!(vm.call_export("mod:new", "read", &[])?, Value::Int(7));
    Ok(())
}

#[test]
fn cached_rejection_bounds_utf8_message_and_stack() -> Result<(), JsError> {
    let mut vm = JsRuntime::new(Default::default())?;
    // Literal strings are flat: Oxide's diagnostic printer skips rope properties.
    let source = format!(
        "await 0; const e=Error('首{}'); e.stack='{}'; throw e",
        "😀".repeat(8000),
        "界".repeat(8000)
    );
    vm.mount_module("mod:large", &source)?;
    pending(&mut vm, "mod:large");
    vm.drain_jobs(8)?;
    let first = vm.eval_module("mod:large").unwrap_err();
    let JsError::Exception { message, stack } = &first else {
        panic!("expected rejected evaluation");
    };
    assert!(message.contains("首😀"));
    assert!(stack.starts_with('界'));
    for field in [message, stack] {
        assert!(
            (4093..=4096).contains(&field.len()),
            "length {}",
            field.len()
        );
    }
    terminal(&mut vm, "mod:large", &first);
    vm.mount_module("mod:next", "export const read=()=>42")?;
    assert_eq!(vm.call_export("mod:next", "read", &[])?, Value::Int(42));
    Ok(())
}
