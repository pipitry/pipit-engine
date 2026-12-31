//! Module evaluation is cached per entry, but interrupted dependencies can be
//! shared by many entries. A resource failure therefore closes the entire graph.
use super::{JsRuntime, ObjectRef, RuntimeError, Value, vm::PromiseState};
use crate::{JsError, engine};

pub(super) enum Evaluation {
    Waiting(ObjectRef),
    Ready(ObjectRef),
    Failed(JsError),
}

const MAX_CACHED_ERROR_BYTES: usize = 4096;

impl Evaluation {
    fn failed(mut error: JsError) -> Self {
        fn bound(field: &mut String) {
            if field.capacity() > MAX_CACHED_ERROR_BYTES {
                // truncate alone would retain the original allocation.
                *field = field[..field.floor_char_boundary(MAX_CACHED_ERROR_BYTES)].to_owned();
            }
        }
        match &mut error {
            JsError::Exception { message, stack } => {
                bound(message);
                bound(stack);
            }
            JsError::Syntax { module, message } => {
                bound(module);
                bound(message);
            }
            JsError::Host(message) => bound(message),
            _ => {}
        }
        Self::Failed(error)
    }

    fn result(&self, name: &str) -> Result<Value, JsError> {
        match self {
            Self::Waiting(_) => Err(JsError::Pending(name.into())),
            Self::Ready(ns) => Ok(Value::Object(ns.clone())),
            Self::Failed(error) => Err(error.clone()),
        }
    }
}

impl JsRuntime {
    /// Returns the live namespace. On top-level await, drain jobs then retry.
    /// Missing imports may be mounted and retried before evaluation starts.
    /// After a resource interruption, use a fresh realm for any new evaluation.
    pub fn eval_module(&mut self, name: &str) -> Result<Value, JsError> {
        if self.failed.get() {
            return Err(JsError::Host("discard failed realm".into()));
        }
        let state = match self.evaluations.get(name) {
            Some(Evaluation::Waiting(promise)) => self.module_state(name, promise),
            Some(cached) => return cached.result(name),
            None => {
                if let Some(error) = &self.module_eval_aborted {
                    return Err(error.clone());
                }
                if !self.loader.has(name) {
                    return Err(JsError::ForbiddenImport(name.into()));
                }
                match self.start_module(name) {
                    Ok(promise) => self.module_state(name, &promise),
                    // Oxide evicts incomplete static loads, so a later grant can unblock these.
                    Err(e @ (JsError::ForbiddenImport(_) | JsError::MissingModule(_))) => {
                        return Err(e);
                    }
                    Err(e) => Err(e),
                }
            }
        }
        .unwrap_or_else(Evaluation::failed);
        let result = state.result(name);
        self.evaluations.insert(name.into(), state);
        if let Err(error) = &result
            && self.aborts_evaluation(error)
        {
            self.settle_modules(Some(error.clone()));
        }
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

    // Snapshot and print only; no script, no new turn or budget reset during cleanup.
    fn module_state(&self, name: &str, promise: &ObjectRef) -> Result<Evaluation, JsError> {
        let state = self
            .context
            .promise_snapshot(promise)
            .map_err(|error| {
                if matches!(error, RuntimeError::Poisoned) {
                    self.failed.set(true);
                }
                engine::error(self.context.runtime(), name, error)
            })?
            .ok_or_else(|| JsError::Host("module promise".into()))?;
        match state.state() {
            PromiseState::Pending => Ok(Evaluation::Waiting(promise.clone())),
            PromiseState::Rejected => Err(self.rejection_error(name, state.result())),
            PromiseState::Fulfilled => self
                .namespaces
                .borrow_mut()
                .remove(name)
                .map(Evaluation::Ready)
                .ok_or_else(|| JsError::Host("missing namespace".into())),
        }
    }

    fn rejection_error(&self, name: &str, reason: &Value) -> JsError {
        engine::error(
            self.context.runtime(),
            name,
            RuntimeError::Exception(reason.clone()),
        )
    }

    // Unlike module_state, this probe must not consume fulfilled namespaces.
    fn has_resource_rejection(&self) -> Result<bool, RuntimeError> {
        for (name, state) in &self.evaluations {
            let Evaluation::Waiting(promise) = state else {
                continue;
            };
            if let Some(snapshot) = self.context.promise_snapshot(promise)?
                && snapshot.state() == PromiseState::Rejected
                && self.aborts_evaluation(&self.rejection_error(name, snapshot.result()))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Run at most max_jobs FIFO jobs sharing the host poll and time budgets.
    /// A resource interruption fails all still-pending evaluations: Oxide does
    /// not identify the owner of an aborted job.
    pub fn drain_jobs(&mut self, max_jobs: usize) -> Result<usize, JsError> {
        let result = self.turn("jobs", |cx| {
            let mut ran = 0;
            while ran < max_jobs && !self.services.expired() {
                if !cx.runtime().run_pending_job()?.executed() {
                    break;
                }
                ran += 1;
                // Oxide 0.6 may discard a reaction's error or report a heap/stack
                // fault only through an entry promise. Check before dispatching again.
                if self.services.expired()
                    || self.services.budget_interrupted()
                    || self.has_resource_rejection()?
                {
                    break;
                }
            }
            Ok(ran)
        });
        if matches!(result, Ok(0)) {
            return result;
        }
        let cause = result.as_ref().err().filter(|e| self.aborts_evaluation(e));
        match self.settle_modules(cause.cloned()) {
            Some(error) => Err(error),
            None => result,
        }
    }

    fn settle_modules(&mut self, mut cause: Option<JsError>) -> Option<JsError> {
        // A stack/heap failure can arrive as a rejected module promise rather
        // than a job error. Settle every completed promise before failing waiters.
        let mut states = std::mem::take(&mut self.evaluations);
        for (name, state) in &mut states {
            if self.failed.get() {
                break;
            }
            if let Evaluation::Waiting(promise) = state {
                *state = self.module_state(name, promise).unwrap_or_else(|error| {
                    if cause.is_none() && self.aborts_evaluation(&error) {
                        cause = Some(error.clone());
                    }
                    Evaluation::failed(error)
                });
            }
        }
        if let Some(error) = &cause {
            if self.module_eval_aborted.is_none() {
                self.loader.close(error.clone());
                self.module_eval_aborted = Some(error.clone());
            }
            for state in states.values_mut() {
                if matches!(state, Evaluation::Waiting(_)) {
                    *state = Evaluation::failed(error.clone());
                }
            }
        }
        self.evaluations = states;
        cause
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_diagnostics_release_oversized_allocations() {
        let huge = "界".repeat(MAX_CACHED_ERROR_BYTES);
        let mut short = String::with_capacity(huge.len());
        short.push_str("short");
        for error in [
            JsError::Host(short),
            JsError::Syntax {
                module: huge.clone(),
                message: huge.clone(),
            },
            JsError::Exception {
                message: huge.clone(),
                stack: huge,
            },
        ] {
            let Evaluation::Failed(cached) = Evaluation::failed(error) else {
                panic!("expected terminal state");
            };
            match cached {
                JsError::Host(text) => {
                    assert_eq!(text, "short");
                    assert!(text.capacity() <= MAX_CACHED_ERROR_BYTES);
                }
                JsError::Exception { message, stack }
                | JsError::Syntax {
                    module: stack,
                    message,
                } => {
                    for text in [message, stack] {
                        assert_eq!(text.len(), 4095);
                        assert!(text.capacity() <= MAX_CACHED_ERROR_BYTES);
                    }
                }
                _ => panic!("unexpected diagnostic"),
            }
        }
    }
}
