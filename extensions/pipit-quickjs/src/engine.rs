//! Shared compiler boundary. No text scanning and no evaluation of input during discovery.
use crate::{JsError, names};
use quickjs_oxide::engine::api::core::{
    Host, ModuleImportAttributes, ModuleLoader, ModuleScope, ModuleSource, Runtime, RuntimeConfig,
    RuntimeError, Value,
};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

pub(crate) fn error(vm: &Runtime, name: &str, err: RuntimeError) -> JsError {
    match err {
        RuntimeError::OutOfMemory => JsError::MemoryLimit,
        RuntimeError::Interrupted => JsError::BudgetExceeded,
        RuntimeError::Compile(e) => JsError::Syntax {
            module: name.into(),
            message: e.to_string(),
        },
        RuntimeError::Exception(value) => {
            // Unlike JS coercion, print_value runs no getters, traps or user functions.
            let text = vm.print_value(&value).unwrap_or_default();
            let (message, stack) = text.split_once('\n').unwrap_or((&text, ""));
            match message {
                "InternalError: stack overflow" | "SyntaxError: stack overflow" => {
                    JsError::StackOverflow
                }
                "InternalError: out of memory" => JsError::MemoryLimit,
                m if m.starts_with("SyntaxError:") => JsError::Syntax {
                    module: name.into(),
                    message: text,
                },
                _ => JsError::Exception {
                    message: message.into(),
                    stack: stack.into(),
                },
            }
        }
        other => JsError::Host(other.to_string()),
    }
}

#[derive(Default)]
struct Scan {
    requests: BTreeSet<String>,
    failure: Option<JsError>,
    stopped: bool,
}
struct Probe(Rc<RefCell<Scan>>);

impl ModuleLoader for Probe {
    fn normalize(
        &mut self,
        _: &mut ModuleScope<'_>,
        from: &str,
        request: &str,
        _: &ModuleImportAttributes,
    ) -> Result<String, Value> {
        let mut scan = self.0.borrow_mut();
        if from == ":scan" {
            if request == ":stop" {
                scan.stopped = true;
                return Err(Value::Undefined);
            }
            return Ok(request.into());
        }
        if let Err(e) = names::resolve(from, request) {
            scan.failure = Some(e);
            return Err(Value::Undefined);
        }
        scan.requests.insert(request.into());
        if scan.requests.len() > 256 {
            scan.failure = Some(JsError::InvalidBundle("too many imports".into()));
            return Err(Value::Undefined);
        }
        // Only direct edges are needed; never load another source here.
        Ok(":stub".into())
    }
    fn load(
        &mut self,
        _: &mut ModuleScope<'_>,
        name: &str,
        _: &ModuleImportAttributes,
    ) -> Result<ModuleSource, Value> {
        if name != ":stub" {
            return Err(Value::Undefined);
        }
        Ok(ModuleSource::Synthetic {
            exports: Vec::new(),
        })
    }
}

struct CompilerHost;
impl Host for CompilerHost {
    fn interrupt(&mut self) -> bool {
        true
    }
    fn read_file(&mut self, _: &str) -> Option<String> {
        None
    }
}

/// 0.6 exposes the compiler's decoded requests only to ModuleLoader. The fixed
/// root's second import always fails **during loading**, before linking or
/// executing any module body. A fresh VM keeps each probe's cache independent.
pub(crate) fn requests(name: &str, source: &str) -> Result<BTreeSet<String>, JsError> {
    if !names::local(name) {
        return Err(JsError::ForbiddenImport(name.into()));
    }
    let mut config = RuntimeConfig::default();
    config.options.heap.max_bytes = 64 << 20;
    let vm =
        Runtime::try_with_host_config(CompilerHost, config).map_err(|_| JsError::MemoryLimit)?;
    let scan = Rc::new(RefCell::new(Scan::default()));
    let context = vm.context();
    let report = |e| error(&vm, name, e);
    vm.set_module_loader(Probe(scan.clone())).map_err(report)?;
    context
        .compile_module_with_filename(source, name)
        .map_err(report)?;
    let root = context
        .compile_module_with_filename(&format!("import '{name}'; import ':stop';"), ":scan")
        .map_err(report)?;
    let result = context.execute_module(&root);
    let mut scan = scan.borrow_mut();
    if let Some(e) = scan.failure.take() {
        return Err(e);
    }
    if !scan.stopped {
        return Err(result
            .err()
            .map_or_else(|| JsError::InvalidBundle("compiler probe".into()), report));
    }
    Ok(std::mem::take(&mut scan.requests))
}
