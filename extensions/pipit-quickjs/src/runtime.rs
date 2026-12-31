//! Single-threaded runtime. Each instance owns a distinct heap and realm.
mod host;
#[cfg(feature = "serde")]
mod json;
mod loader;
mod transfer;

use crate::{Bundle, JsError, SandboxLimits, bundle, engine};
use quickjs_oxide::engine::api::core as vm;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, sync::Mutex};
use vm::{Context, FunctionOptions, ObjectRef, PromiseState, Runtime, RuntimeConfig, RuntimeError};

pub use host::{LogEntry, LogLevel, PipitHost};
pub use loader::VirtualModuleLoader;
pub use vm::{HostFunction, JsResult, JsString, NativeErrorKind, Scope, TypedArrayKind, Value};

/// Oxide has exactly one realm per runtime. Create a separate instance per trust domain.
pub type JsRealm = JsRuntime;

/// A snapshot of a function binding, valid only in its originating realm.
/// Re-prepare after replacing the global or live module export.
#[derive(Clone, Debug)]
pub struct PreparedCall {
    realm_id: u64,
    function: vm::CallableRef,
}

fn next_realm_id() -> Result<u64, JsError> {
    static NEXT: Mutex<u64> = Mutex::new(0);
    let mut next = NEXT
        .lock()
        .map_err(|_| JsError::Host("realm id unavailable".into()))?;
    *next = next
        .checked_add(1)
        .ok_or_else(|| JsError::Host("realm id exhaustion".into()))?;
    Ok(*next)
}

enum Evaluation {
    Waiting(ObjectRef),
    Ready(ObjectRef),
    Failed(JsError),
}

pub struct JsRuntime {
    realm_id: u64,
    context: Context,
    services: host::Services,
    loader: VirtualModuleLoader,
    namespaces: Rc<RefCell<BTreeMap<String, ObjectRef>>>,
    evaluations: BTreeMap<String, Evaluation>,
    failed: std::cell::Cell<bool>,
    #[cfg(feature = "serde")]
    json: json::Json,
    #[cfg(feature = "serde")]
    transfer_depth: u32,
}

impl JsRuntime {
    pub fn new(limits: SandboxLimits) -> Result<Self, JsError> {
        Self::with_host(PipitHost {
            limits,
            ..PipitHost::default()
        })
    }
    pub fn with_host(host: PipitHost) -> Result<Self, JsError> {
        let mut config = RuntimeConfig::default();
        config.options.heap.max_bytes = host.limits.memory_bytes;
        config.options.stack_limit = host.limits.stack_registers;
        config.options.native_depth_limit = host.limits.native_depth;
        #[cfg(feature = "serde")]
        let transfer_depth = host.limits.native_depth.clamp(1, 64);
        let services = host::Services::new(host);
        let runtime =
            Runtime::try_with_host_config(services.clone(), config).map_err(|e| match e {
                RuntimeError::OutOfMemory => JsError::MemoryLimit,
                _ => JsError::Host(e.to_string()),
            })?;
        let context = runtime.context();
        let loader = VirtualModuleLoader::default();
        let report = |e| engine::error(&runtime, "init", e);
        runtime.set_can_block(false).map_err(report)?;
        runtime.set_module_loader(loader.clone()).map_err(report)?;
        services.console(&context).map_err(report)?;
        let namespaces = Rc::new(RefCell::new(BTreeMap::new()));
        let output = namespaces.clone();
        let capture = context
            .new_function(
                FunctionOptions::new("capture"),
                move |scope: &mut Scope<'_>| {
                    if let (Value::String(name), Value::Object(namespace)) =
                        (scope.arg(0), scope.arg(1))
                    {
                        output.borrow_mut().insert(name.to_utf8_lossy(), namespace);
                    }
                    Ok(Value::Undefined)
                },
            )
            .map_err(report)?;
        context
            .define_module(
                ":capture",
                vec![("capture".into(), Value::Object(capture.into_object()))],
            )
            .map_err(report)?;
        Ok(Self {
            #[cfg(feature = "serde")]
            json: json::Json::new(&context).map_err(report)?,
            realm_id: next_realm_id()?,
            #[cfg(feature = "serde")]
            transfer_depth,
            context,
            services,
            loader,
            namespaces,
            evaluations: BTreeMap::new(),
            failed: std::cell::Cell::new(false),
        })
    }

    // A host turn shares interrupt_polls and timeout across potentially many
    // Oxide API entries. Oxide's own safepoint countdown is entry-local.
    fn turn<T>(
        &self,
        name: &str,
        body: impl FnOnce(&Context) -> JsResult<T>,
    ) -> Result<T, JsError> {
        if self.failed.get() {
            return Err(JsError::Host("discard failed realm".into()));
        }
        self.services.begin()?;
        // A host closure can unwind. Never enter that runtime again: the
        // engine explicitly marks a callback panic as poisoning the realm.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(&self.context)))
            .map_err(|_| {
                self.failed.set(true);
                JsError::Host("engine or host callback panicked; discard realm".into())
            })?;
        if matches!(result, Err(RuntimeError::Poisoned)) {
            self.failed.set(true);
        }
        let denied = self.loader.take_denied();
        if self.services.expired() {
            return Err(JsError::Timeout);
        }
        if let Some(e) = denied {
            return Err(e);
        }
        result.map_err(|e| engine::error(self.context.runtime(), name, e))
    }

    pub fn set_virtual_time_ms(&mut self, time: i64) {
        self.services.set_clock(time);
    }
    pub fn take_logs(&mut self) -> Vec<LogEntry> {
        self.services.take_logs()
    }

    pub fn eval_script(&mut self, name: &str, source: &str) -> Result<Value, JsError> {
        if name.starts_with(':') {
            return Err(JsError::ForbiddenImport(name.into()));
        }
        if source.len() > bundle::MAX_BYTES {
            return Err(JsError::MemoryLimit);
        }
        let options = vm::EvalOptions::new(name).transient();
        self.turn(name, |cx| cx.eval_with_options(source, &options))
    }
    pub fn load_bundle(&mut self, bundle: &Bundle) -> Result<(), JsError> {
        self.loader.bundle(bundle)
    }
    pub fn modules(&self) -> &VirtualModuleLoader {
        &self.loader
    }
    /// Explicitly grant a read-only virtual source. No replacement after mounting.
    pub fn mount_module(&mut self, name: &str, source: &str) -> Result<(), JsError> {
        self.loader.mount(name, source)
    }
    pub fn register_host_module(
        &mut self,
        name: &str,
        exports: Vec<(String, Value)>,
    ) -> Result<(), JsError> {
        self.loader.vacant(name)?;
        self.turn(name, |cx| cx.define_module(name, exports))?;
        self.loader.add_native(name);
        Ok(())
    }
    /// Create a function value for a synthetic module without also exposing it globally.
    pub fn function<A>(
        &mut self,
        name: &str,
        callback: impl HostFunction<A>,
    ) -> Result<Value, JsError> {
        self.turn(name, |cx| {
            cx.new_function(FunctionOptions::new(name), callback)
                .map(|f| Value::Object(f.into_object()))
        })
    }
    pub fn register_fn<A>(
        &mut self,
        name: &str,
        callback: impl HostFunction<A>,
    ) -> Result<(), JsError> {
        self.turn(name, |cx| {
            cx.define_function(&cx.global_object()?, name, 0, callback)
                .map(|_| ())
        })
    }

    /// Returns the live namespace. On top-level await, drain jobs then retry.
    /// Missing imports may be mounted and retried before evaluation starts.
    /// An interrupted evaluation is terminal: rebuild the graph in a new realm.
    pub fn eval_module(&mut self, name: &str) -> Result<Value, JsError> {
        if self.failed.get() {
            return Err(JsError::Host("discard failed realm".into()));
        }
        let state = match self.evaluations.get(name) {
            Some(Evaluation::Ready(namespace)) => return Ok(Value::Object(namespace.clone())),
            Some(Evaluation::Failed(error)) => return Err(error.clone()),
            Some(Evaluation::Waiting(promise)) => self.module_state(name, promise),
            None => {
                if !self.loader.has(name) {
                    return Err(JsError::ForbiddenImport(name.into()));
                }
                match self.start_module(name) {
                    Ok(promise) => self.module_state(name, &promise),
                    // Static load precedes evaluation. Oxide evicts incomplete
                    // load records, so a later grant can safely unblock these.
                    Err(e @ (JsError::ForbiddenImport(_) | JsError::MissingModule(_))) => {
                        return Err(e);
                    }
                    Err(e) => Err(e),
                }
            }
        }
        .unwrap_or_else(Evaluation::Failed);
        let result = match &state {
            Evaluation::Waiting(_) => Err(JsError::Pending(name.into())),
            Evaluation::Ready(ns) => Ok(Value::Object(ns.clone())),
            Evaluation::Failed(error) => Err(error.clone()),
        };
        self.evaluations.insert(name.into(), state);
        result
    }

    fn start_module(&self, name: &str) -> Result<ObjectRef, JsError> {
        // Only validated ASCII module names can enter these string literals.
        let source = format!(
            "import {{capture}} from ':capture'; import * as ns from '{name}'; capture('{name}', ns);"
        );
        let promise = self.turn(name, |cx| {
            let module = cx.compile_module_with_filename(&source, &format!(":entry:{name}"))?;
            cx.execute_module(&module)
        })?;
        match promise {
            Value::Object(promise) => Ok(promise),
            _ => Err(JsError::Host("module promise".into())),
        }
    }

    fn module_state(&self, name: &str, promise: &ObjectRef) -> Result<Evaluation, JsError> {
        let state = self
            .turn(name, |cx| cx.promise_snapshot(promise))?
            .ok_or_else(|| JsError::Host("module promise".into()))?;
        match state.state() {
            PromiseState::Pending => Ok(Evaluation::Waiting(promise.clone())),
            PromiseState::Rejected => Err(engine::error(
                self.context.runtime(),
                name,
                RuntimeError::Exception(state.result().clone()),
            )),
            PromiseState::Fulfilled => self
                .namespaces
                .borrow_mut()
                .remove(name)
                .map(Evaluation::Ready)
                .ok_or_else(|| JsError::Host("missing namespace".into())),
        }
    }
    pub fn prepare_global(&self, name: &str) -> Result<PreparedCall, JsError> {
        let function = self.turn(name, |cx| callable(cx, &cx.global_object()?, name))?;
        Ok(PreparedCall {
            realm_id: self.realm_id,
            function,
        })
    }

    pub fn prepare_export(&mut self, module: &str, export: &str) -> Result<PreparedCall, JsError> {
        let Value::Object(ns) = self.eval_module(module)? else {
            return Err(JsError::MissingModule(module.into()));
        };
        let function = self.turn(module, |cx| callable(cx, &ns, export))?;
        Ok(PreparedCall {
            realm_id: self.realm_id,
            function,
        })
    }

    fn check_call(&self, call: &PreparedCall) -> Result<(), JsError> {
        if call.realm_id != self.realm_id || !call.function.belongs_to(self.context.runtime()) {
            return Err(JsError::Host(
                "prepared call belongs to another realm".into(),
            ));
        }
        Ok(())
    }

    pub fn call_prepared(&mut self, call: &PreparedCall, args: &[Value]) -> Result<Value, JsError> {
        self.check_call(call)?;
        self.turn("prepared", |cx| {
            cx.call(&call.function, Value::Undefined, args)
        })
    }

    /// A host primitive, not a VM entry. Charged to the VM when passed in.
    pub fn string_value(&self, text: &str) -> Result<Value, JsError> {
        JsString::try_from_utf8(text)
            .map(Value::String)
            .map_err(|e| engine::error(self.context.runtime(), "string", e.into()))
    }

    pub fn call_global(&mut self, name: &str, args: &[Value]) -> Result<Value, JsError> {
        self.turn(name, |cx| call(cx, &cx.global_object()?, name, args))
    }
    pub fn call_export(
        &mut self,
        module: &str,
        export: &str,
        args: &[Value],
    ) -> Result<Value, JsError> {
        let Value::Object(ns) = self.eval_module(module)? else {
            return Err(JsError::MissingModule(module.into()));
        };
        self.turn(module, |cx| call(cx, &ns, export, args))
    }
    /// Run at most max_jobs FIFO jobs, sharing the host interrupt_polls and
    /// timeout budget. Oxide does not identify the owner of an aborted job:
    /// after a resource interruption, all still-pending evaluations fail closed.
    pub fn drain_jobs(&mut self, max_jobs: usize) -> Result<usize, JsError> {
        let result = self.turn("jobs", |cx| {
            let mut ran = 0;
            while ran < max_jobs
                && !self.services.expired()
                && cx.runtime().run_pending_job()?.executed()
            {
                ran += 1;
            }
            Ok(ran)
        });
        if let Err(
            error @ (JsError::BudgetExceeded
            | JsError::Timeout
            | JsError::MemoryLimit
            | JsError::StackOverflow),
        ) = &result
        {
            for state in self.evaluations.values_mut() {
                if let Evaluation::Waiting(promise) = state {
                    // Snapshot only; no JS. Preserve already settled promises
                    // (including ordinary rejection) for the next eval_module.
                    match self.context.promise_snapshot(promise) {
                        Ok(Some(snapshot)) if snapshot.state() != PromiseState::Pending => continue,
                        Err(RuntimeError::Poisoned) => self.failed.set(true),
                        _ => {}
                    }
                    *state = Evaluation::Failed(error.clone());
                }
            }
        }
        result
    }
}

fn callable(cx: &Context, target: &ObjectRef, name: &str) -> JsResult<vm::CallableRef> {
    let key = cx.runtime().intern_property_key(name)?;
    let value = cx.get_property(target, &key)?;
    if let Value::Object(object) = value
        && let Some(f) = cx.as_callable(&object)?
    {
        return Ok(f);
    }
    Err(cx.throw_error(NativeErrorKind::Type, "not callable"))
}
fn call(cx: &Context, target: &ObjectRef, name: &str, args: &[Value]) -> JsResult<Value> {
    cx.call(&callable(cx, target, name)?, Value::Undefined, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poisoned_turn_invalidates_even_ready_namespaces() -> Result<(), JsError> {
        let mut vm = JsRuntime::new(Default::default())?;
        vm.mount_module("mod:ready", "export const x=1")?;
        vm.eval_module("mod:ready")?;
        assert!(
            vm.turn::<()>("poison", |_| Err(RuntimeError::Poisoned))
                .is_err()
        );
        assert!(matches!(vm.eval_module("mod:ready"), Err(JsError::Host(_))));
        assert!(matches!(vm.eval_script("next", "1"), Err(JsError::Host(_))));
        Ok(())
    }
}
