use super::vm::{Context, Host, JsResult, Monotonic, Scope, Stream, Value};
use crate::{JsError, SandboxLimits};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    time::Instant,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Log,
    Warn,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub level: LogLevel,
    pub virtual_time_ms: i64,
    pub message: String,
}

/// Configuration is copied into a fresh, single-threaded realm on creation.
#[derive(Clone, Debug)]
pub struct PipitHost {
    pub virtual_time_ms: i64,
    pub seed: u64,
    pub limits: SandboxLimits,
}
impl Default for PipitHost {
    fn default() -> Self {
        Self {
            virtual_time_ms: 0,
            seed: 1,
            limits: SandboxLimits::default(),
        }
    }
}

#[derive(Clone)]
pub(super) struct Services(Rc<State>);
struct State {
    clock: Cell<i64>,
    seed: u64,
    limits: SandboxLimits,
    remaining: Cell<u32>,
    budget_interrupted: Cell<bool>,
    started: Cell<Option<Instant>>,
    logs: RefCell<VecDeque<LogEntry>>,
}

impl Services {
    pub fn new(host: PipitHost) -> Self {
        Self(Rc::new(State {
            clock: Cell::new(host.virtual_time_ms),
            seed: host.seed,
            limits: host.limits,
            remaining: Cell::new(0),
            budget_interrupted: Cell::new(false),
            started: Cell::new(None),
            logs: RefCell::default(),
        }))
    }
    pub fn set_clock(&self, time: i64) {
        self.0.clock.set(time);
    }
    pub fn begin(&self) -> Result<(), JsError> {
        let limits = &self.0.limits;
        self.0.budget_interrupted.set(false);
        self.0.remaining.set(limits.interrupt_polls);
        self.0.started.set(limits.timeout.map(|_| Instant::now()));
        if self.expired() {
            return Err(JsError::Timeout);
        }
        if limits.interrupt_polls == 0 {
            return Err(JsError::BudgetExceeded);
        }
        Ok(())
    }
    pub fn budget_interrupted(&self) -> bool {
        self.0.budget_interrupted.get()
    }
    pub fn expired(&self) -> bool {
        self.0
            .started
            .get()
            .zip(self.0.limits.timeout)
            .is_some_and(|(start, limit)| start.elapsed() >= limit)
    }
    pub fn take_logs(&self) -> Vec<LogEntry> {
        self.0.logs.borrow_mut().drain(..).collect()
    }
    fn log(&self, level: LogLevel, message: String) {
        let cap = self.0.limits.log_entries;
        if cap == 0 {
            return;
        }
        let mut logs = self.0.logs.borrow_mut();
        if logs.len() == cap {
            logs.pop_front();
        }
        logs.push_back(LogEntry {
            level,
            virtual_time_ms: self.0.clock.get(),
            message,
        });
    }
    pub fn console(&self, context: &Context) -> JsResult<()> {
        let console = context.new_object()?;
        for (name, level) in [
            ("log", LogLevel::Log),
            ("warn", LogLevel::Warn),
            ("error", LogLevel::Error),
        ] {
            let host = self.clone();
            context.define_function(&console, name, 0, move |scope: &mut Scope<'_>| {
                let mut message = String::new();
                for i in 0..scope.argc().min(32) {
                    if i > 0 {
                        message.push(' ');
                    }
                    let value = scope.arg(i);
                    let text = match value {
                        Value::String(s) => s.to_utf8_lossy(),
                        _ => scope.print_value(&value)?,
                    };
                    let available = 4096 - message.len();
                    message.push_str(&text[..text.floor_char_boundary(available)]);
                    if message.len() >= 4095 {
                        break;
                    }
                }
                host.log(level, message);
                Ok(Value::Undefined)
            })?;
        }
        let key = context.runtime().intern_property_key("console")?;
        context.set_property(&context.global_object()?, &key, Value::Object(console))?;
        Ok(())
    }
}

// The upstream Host defaults include real clocks, disk reads and thread sleep.
impl Host for Services {
    fn now_ms(&mut self) -> f64 {
        self.0.clock.get() as f64
    }
    fn performance_now_ms(&mut self) -> f64 {
        self.now_ms()
    }
    fn random_seed(&mut self) -> u64 {
        self.0.seed
    }
    fn monotonic(&mut self) -> Monotonic {
        Monotonic::NONE
    }
    fn read_file(&mut self, _: &str) -> Option<String> {
        None
    }
    fn sleep_ms(&mut self, _: f64) {}
    fn write(&mut self, _: Stream, _: &[u8]) {}
    fn interrupt(&mut self) -> bool {
        let remaining = self.0.remaining.get();
        self.0.remaining.set(remaining.saturating_sub(1));
        // A capability-less reaction can discard the VM's interrupted result.
        if remaining <= 1 {
            self.0.budget_interrupted.set(true);
            return true;
        }
        self.expired()
    }
}
