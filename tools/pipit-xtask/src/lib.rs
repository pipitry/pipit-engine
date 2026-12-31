//! Native workspace gates. The caller selects the driver, never a shell command string.
use anyhow::{Context, Result, bail, ensure};
use repo::Files;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

#[macro_export]
macro_rules! re {
    ($pat:expr) => {{
        static RE: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new($pat).unwrap());
        &*RE
    }};
}
pub mod arch;
pub mod closure;
mod graphics;
pub mod guards;
pub mod render;
pub mod repo;
pub mod retirement;
mod shader;
pub mod source;
pub fn line(text: &str, pos: usize) -> usize {
    text.as_bytes()[..pos]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}
/// Keep parsed Cargo output plain, including repeated nodes in `cargo tree`.
pub fn driver() -> Command {
    let mut cmd = Command::new(std::env::var_os("PIPIT_CARGO").unwrap_or_else(|| "cargo".into()));
    cmd.args(["--color", "never"])
        .env("CARGO_TERM_COLOR", "never");
    cmd
}
pub fn output(cmd: &mut Command) -> Result<String> {
    let result = cmd.output().with_context(|| format!("starting {cmd:?}"))?;
    ensure!(
        result.status.success(),
        "{cmd:?} failed ({}):\n{}{}",
        result.status,
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(String::from_utf8(result.stdout)?)
}
pub fn run(cmd: &mut Command) -> Result<()> {
    println!("[RUN] {cmd:?}");
    let status = cmd.status()?;
    ensure!(status.success(), "{cmd:?}: {status}");
    Ok(())
}

fn jobs(setting: Option<&str>, len: usize) -> usize {
    setting
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or_else(|| thread::available_parallelism().map_or(4, usize::from))
        .clamp(1, 8)
        .min(len)
}

/// Run independent read-only checks. PIPIT_XTASK_JOBS overrides the CPU count
/// (1..=8); missing, invalid or zero values use the default.
pub fn parallel_each<T: Sync>(items: &[T], check: impl Fn(&T) -> Result<()> + Sync) -> Result<()> {
    let setting = std::env::var("PIPIT_XTASK_JOBS").ok();
    run_batch(items, setting.as_deref(), check)
}

fn run_batch<T: Sync>(
    items: &[T],
    setting: Option<&str>,
    check: impl Fn(&T) -> Result<()> + Sync,
) -> Result<()> {
    let next = AtomicUsize::new(0);
    let results: Vec<_> = items.iter().map(|_| OnceLock::new()).collect();
    // The counter only assigns unique indices. The scope joins every worker
    // (and propagates panics) before we read any results.
    thread::scope(|scope| {
        for _ in 0..jobs(setting, items.len()) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    results[i].get_or_init(|| check(item));
                }
            });
        }
    });
    let mut first = Ok(());
    for (i, slot) in results.into_iter().enumerate() {
        let result = slot
            .into_inner()
            .with_context(|| format!("missing check result at index {i}"))?;
        if let Err(error) = result {
            if first.is_ok() {
                first = Err(error);
            } else {
                eprintln!("additional failure at index {i}: {error:#}");
            }
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn empty_and_singleton() {
        parallel_each::<()>(&[], |_| panic!("no work")).unwrap();
        let seen = AtomicUsize::new(0);
        parallel_each(&[42], |&n| {
            seen.fetch_add(n, Ordering::Relaxed);
            Ok(())
        })
        .unwrap();
        assert_eq!(seen.into_inner(), 42);
    }

    #[test]
    fn job_override_is_bounded() {
        let default = jobs(None, 100);
        assert!((1..=8).contains(&default));
        for value in ["", "0", "-1", "abc", "999999999999999999999999"] {
            assert_eq!(jobs(Some(value), 100), default);
        }
        assert_eq!(jobs(Some("1"), 10), 1);
        assert_eq!(jobs(Some("100"), 10), 8);
        assert_eq!(jobs(Some("7"), 2), 2);
        assert_eq!(jobs(None, 0), 0);
    }

    #[test]
    fn workers_share_all_items_once() {
        let seen = [const { AtomicUsize::new(0) }; 24];
        let active = AtomicUsize::new(0);
        let barrier = Barrier::new(3);
        run_batch(&seen, Some("3"), |count| {
            assert!(active.fetch_add(1, Ordering::Relaxed) < 3);
            barrier.wait();
            count.fetch_add(1, Ordering::Relaxed);
            active.fetch_sub(1, Ordering::Relaxed);
            Ok(())
        })
        .unwrap();
        assert!(seen.into_iter().all(|n| n.into_inner() == 1));
    }

    #[test]
    fn first_failure_follows_input_not_completion() {
        let barrier = Barrier::new(2);
        // Worker 1 cannot finish until worker 2 has stored its error
        // and claimed the sentinel. No timing assumptions about either worker.
        let error = run_batch(&[0, 1, 2, 3], Some("2"), |&i| {
            if i == 1 || i == 3 {
                barrier.wait();
            }
            if i == 1 || i == 2 {
                bail!("failure {i}")
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "failure 1");
    }

    #[test]
    fn worker_panic_fails_batch() {
        let outcome =
            std::panic::catch_unwind(|| run_batch(&[0, 1], Some("2"), |_| panic!("worker panic")));
        assert!(outcome.is_err());
    }
}
