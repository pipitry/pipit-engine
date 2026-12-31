use super::vm::{
    ModuleImportAttributes, ModuleLoader, ModuleScope, ModuleSource, NativeErrorKind, Value,
};
use crate::{Bundle, JsError, bundle, engine, names};
use std::{
    cell::{OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

/// Mounts are append-only and scoped to one runtime. No filesystem fallback.
#[derive(Default, Clone)]
pub struct VirtualModuleLoader {
    sources: Rc<RefCell<BTreeMap<String, String>>>,
    native: Rc<RefCell<BTreeSet<String>>>,
    denied: Rc<RefCell<Option<JsError>>>,
    closed: Rc<OnceCell<JsError>>,
}

impl VirtualModuleLoader {
    /// Whether this realm has granted the exact source or native module name.
    pub fn has(&self, name: &str) -> bool {
        self.sources.borrow().contains_key(name) || self.native.borrow().contains(name)
    }
    fn room(&self, count: usize, bytes: usize) -> Result<(), JsError> {
        let mounted: usize = self.sources.borrow().values().map(String::len).sum();
        if bytes > bundle::MAX_BYTES - mounted {
            return Err(JsError::MemoryLimit);
        }
        if self.sources.borrow().len() + self.native.borrow().len() + count > bundle::MAX_MODULES {
            return Err(JsError::InvalidBundle("module limit".into()));
        }
        Ok(())
    }
    pub(super) fn vacant(&self, name: &str) -> Result<(), JsError> {
        if !names::virtual_name(name) || self.has(name) {
            return Err(JsError::ForbiddenImport(name.into()));
        }
        self.room(1, 0)
    }
    pub(super) fn add_native(&self, name: &str) {
        self.native.borrow_mut().insert(name.into());
    }
    pub(super) fn mount(&self, name: &str, source: &str) -> Result<(), JsError> {
        self.vacant(name)?;
        self.room(1, source.len())?;
        self.sources.borrow_mut().insert(name.into(), source.into());
        Ok(())
    }
    pub(super) fn bundle(&self, bundle: &Bundle) -> Result<(), JsError> {
        let records = &bundle.manifest().modules;
        self.room(
            records.len(),
            records.values().map(|v| v.source.len()).sum(),
        )?;
        bundle.verify()?;
        // Validate atomically. A checksum is not a signature or a trusted import declaration.
        for (name, record) in records {
            if self.has(name) || engine::requests(name, &record.source)? != record.dependencies {
                return Err(JsError::InvalidBundle(format!(
                    "conflicting module or requests: {name}"
                )));
            }
            for request in &record.dependencies {
                if names::virtual_name(request) && !self.has(request) {
                    return Err(JsError::ForbiddenImport(request.clone()));
                }
            }
        }
        self.sources
            .borrow_mut()
            .extend(records.iter().map(|(k, v)| (k.clone(), v.source.clone())));
        Ok(())
    }
    pub(super) fn close(&self, error: JsError) {
        self.closed.get_or_init(|| error);
    }
    pub(super) fn take_denied(&self) -> Option<JsError> {
        self.denied.take()
    }
    fn reject(&self, scope: &mut ModuleScope<'_>, reason: JsError) -> Value {
        let message = reason.to_string();
        self.denied.replace(Some(reason));
        scope
            .new_native_error(NativeErrorKind::Reference, &message)
            .unwrap_or(Value::Undefined)
    }
}

impl ModuleLoader for VirtualModuleLoader {
    fn normalize(
        &mut self,
        scope: &mut ModuleScope<'_>,
        from: &str,
        request: &str,
        _: &ModuleImportAttributes,
    ) -> Result<String, Value> {
        // Dynamic imports bypass eval_module. Stop them before Oxide consults
        // its own module cache, which may still hold half-evaluated records.
        if let Some(error) = self.closed.get() {
            return Err(self.reject(scope, error.clone()));
        }
        // Only an engine-generated wrapper can reference the private namespace sink.
        if let Some(entry) = from.strip_prefix(":entry:")
            && (request == ":capture" || request == entry)
        {
            return Ok(request.into());
        }
        let target = names::resolve(from, request).map_err(|e| self.reject(scope, e))?;
        if !self.has(&target) {
            let reason = if names::virtual_name(&target) {
                JsError::ForbiddenImport(target)
            } else {
                JsError::MissingModule(target)
            };
            return Err(self.reject(scope, reason));
        }
        Ok(target)
    }
    fn load(
        &mut self,
        scope: &mut ModuleScope<'_>,
        name: &str,
        _: &ModuleImportAttributes,
    ) -> Result<ModuleSource, Value> {
        self.sources
            .borrow()
            .get(name)
            .map(|text| ModuleSource::source(text.as_bytes()))
            .ok_or_else(|| self.reject(scope, JsError::MissingModule(name.into())))
    }
}
