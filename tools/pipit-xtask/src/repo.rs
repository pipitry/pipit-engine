//! Read one coherent input set. In hook mode neither paths nor contents come from the checkout.
use crate::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::Stdio;

pub type Files = BTreeMap<String, String>;

pub fn git(args: &[&str]) -> Result<String> {
    output(Command::new("git").args(args))
}

pub fn text(bytes: Vec<u8>, path: &str) -> Result<String> {
    ensure!(!bytes.contains(&0), "binary source: {path}");
    String::from_utf8(bytes).with_context(|| format!("non-UTF8 text: {path}"))
}

// Audit tracked and unignored inputs, never Cargo outputs or local secrets.
pub fn engine_files() -> Result<Files> {
    files(false, text)
}

fn cargo_input(name: &str) -> bool {
    name.ends_with(".rs")
        || name.ends_with("Cargo.toml")
        || matches!(
            name,
            ".cargo/config" | ".cargo/config.toml" | "Cargo.lock" | "rust-toolchain.toml"
        )
}
pub fn files(staged: bool, decode: fn(Vec<u8>, &str) -> Result<String>) -> Result<Files> {
    let mut files = Files::new();
    if !staged {
        for path in
            git(&["ls-files", "-cz", "--others", "--exclude-standard"])?.split_terminator('\0')
        {
            if !Path::new(path).try_exists()? {
                continue;
            }
            ensure!(
                fs::symlink_metadata(path)?.is_file(),
                "not a regular file: {path}"
            );
            files.insert(path.into(), decode(fs::read(path)?, path)?);
        }
    } else {
        let entries = git(&["ls-files", "--stage", "-z"])?;
        let mut oids = Vec::new();
        let mut paths = Vec::new();
        for item in entries.split_terminator('\0') {
            let (info, path) = item.split_once('\t').context("invalid index entry")?;
            ensure!(
                info.starts_with("100") && info.ends_with(" 0"),
                "non-file or unresolved index path: {path}"
            );
            writeln!(
                oids,
                "{}",
                info.split_whitespace().nth(1).context("missing blob")?
            )?;
            paths.push(path);
        }
        let mut child = Command::new("git")
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut input = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || input.write_all(&oids));
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        for path in paths {
            let mut line = String::new();
            reader.read_line(&mut line)?;
            let (_, size) = line
                .trim()
                .split_once(" blob ")
                .with_context(|| format!("missing index blob: {path}"))?;
            let mut bytes = vec![0; size.parse::<usize>()? + 1];
            reader.read_exact(&mut bytes)?;
            ensure!(bytes.pop() == Some(b'\n'), "bad batch framing");
            files.insert(path.into(), decode(bytes, path)?);
        }
        writer
            .join()
            .map_err(|_| anyhow::anyhow!("git input thread failed"))??;
        ensure!(child.wait()?.success(), "git cat-file failed");
    }
    ensure!(files.contains_key("Cargo.toml"), "run from workspace root");
    Ok(files)
}

// Cargo must also see the staged manifests and target set, including additions/deletions.
// No checkout filters, LFS smudge, compiler invocation or build directory in the snapshot.
pub struct Snapshot(pub PathBuf);
impl Snapshot {
    pub fn new(files: &Files) -> Result<Self> {
        let path = std::env::temp_dir().join(format!("pipit-index-{}", std::process::id()));
        fs::create_dir(&path)?;
        let snapshot = Self(path);
        for (name, src) in files {
            if cargo_input(name) {
                let dest = snapshot.0.join(name);
                fs::create_dir_all(dest.parent().context("snapshot directory")?)?;
                fs::write(dest, src)?;
            }
        }
        Ok(snapshot)
    }
}
impl Drop for Snapshot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn engine(path: &str) -> bool {
    path.strip_prefix("crates/")
        .is_some_and(|p| p.starts_with("pipit/") || p.starts_with("pipit-"))
}

pub const MINIMUM: &[&str] = &[
    concat!("oh", "os"),
    concat!("hm", "os"),
    concat!("ha", "rmony"),
    concat!("oh", "audio"),
    concat!("ar", "kts"),
    concat!("鸿", "蒙"),
    concat!("be", "vy-addressables"),
    concat!("oh", "_audio"),
    concat!("oh", "_audiorenderer"),
    concat!("oh", "_audiostreambuilder"),
    concat!("oh", "_nativexcomponent"),
    concat!("hv", "igorfile"),
    concat!("oh_", "resourcemanager"),
    concat!("oh_", "native_xcomponent"),
    concat!("oh_", "nativewindow_"),
    concat!("oh_", "nativewindow_nativeobjectreference"),
    concat!("oh_", "log_"),
    concat!("oh_", "log_error"),
    concat!("oh-", "package.json5"),
];
pub fn engine_path(path: &str) -> bool {
    engine(path)
        || path.starts_with("tools/pipit-xtask/")
        || path.starts_with("tools/pipit-shaderc/")
}
pub fn debt(files: &Files) -> Result<()> {
    scan(files, &MINIMUM.join("\n"), "", "", true)?;
    let root = Path::new(".");
    let roots = arch::target_roots(&arch::metadata(root)?, root, Files::new())?;
    let live = guards::Production::new(files, &roots);
    let sizes = guards::sizes(&live.code);
    ensure!(sizes.is_empty(), "source budgets exceeded: {sizes:?}");
    // Existing invariant sites are a decreasing multiset, not a per-file allowance.
    let mut budget = BTreeMap::new();
    for row in include_str!("../workspace/invariants.txt").lines() {
        let (count, rest) = row.split_once(" | ").context("missing count")?;
        let (reason, site) = rest.split_once(" | ").context("missing invariant")?;
        ensure!(
            !reason.trim().is_empty() && budget.insert(site, count.parse::<usize>()?).is_none(),
            "invalid invariant: {row}"
        );
    }
    for (path, src) in live.code {
        let projection = source::live_source(&files[&path]);
        let lines = projection.lines().collect::<Vec<_>>();
        for m in re!(r"\.\s*(?:unwrap|expect)\s*\(").find_iter(&src) {
            let code = lines
                .get(line(&src, m.start()) - 1)
                .context("source line")?;
            let key = format!("{path} | {}", code.trim());
            let remaining = budget
                .get_mut(key.as_str())
                .with_context(|| format!("unexplained unwrap or expect: {key}"))?;
            *remaining = remaining
                .checked_sub(1)
                .with_context(|| format!("extra panic site: {key}"))?;
        }
    }
    for (key, n) in budget {
        ensure!(n == 0, "retire stale invariant: {key}");
    }
    Ok(())
}
fn shell_interpreter(src: &str) -> Result<bool> {
    let Some(line) = src.strip_prefix("#!").and_then(|s| s.lines().next()) else {
        return Ok(false);
    };
    let line = line.trim_start();
    let Some(program) = line.split_whitespace().next() else {
        return Ok(false);
    };
    let mut name = program.rsplit('/').next().unwrap();
    if matches!(name, "env" | "busybox") {
        // Split quoted operands, never execute a shebang. env -S has its own
        // expansion/escape language; don't guess the command in those cases.
        let tail = line[program.len()..].trim_start();
        ensure!(
            !tail.contains(['$', '\\']),
            "ambiguous interpreter expansion"
        );
        let tail = tail
            .strip_prefix("--split-string=")
            .or_else(|| {
                tail.strip_prefix("--split-string")
                    .filter(|s| s.starts_with(char::is_whitespace))
            })
            .or_else(|| tail.strip_prefix("-S"))
            .unwrap_or(tail);
        let words = shlex::split(tail).context("malformed interpreter quoting")?;
        let mut args = words.iter().map(String::as_str);
        while matches!(name, "env" | "busybox") {
            let command = if name == "env" {
                env_command(&mut args)?
            } else {
                args.next().context("missing applet")?
            };
            name = command.rsplit('/').next().unwrap();
            ensure!(
                !name.is_empty() && !name.starts_with('-'),
                "unknown interpreter"
            );
        }
        return Ok(is_shell(name));
    }
    Ok(is_shell(name))
}
fn env_command<'a>(args: &mut impl Iterator<Item = &'a str>) -> Result<&'a str> {
    let mut options = true;
    loop {
        let word = args.next().context("missing interpreter")?;
        if options && word.starts_with('-') {
            match word {
                "--" => options = false,
                "-" | "-i" | "-v" | "-0" | "--ignore-environment" | "--debug" | "--null" => {}
                "-u" | "--unset" | "-C" | "--chdir" | "-P" | "-a" | "--argv0" => {
                    args.next().context("missing env option operand")?;
                }
                _ if ["--unset=", "--chdir=", "--argv0=", "-u", "-C", "-P", "-a"]
                    .iter()
                    .any(|p| word.starts_with(p)) => {}
                _ => bail!("unrecognized env option: {word}"),
            }
        } else if word.contains('=') {
            options = false;
        } else {
            return Ok(word);
        }
    }
}
fn is_shell(name: &str) -> bool {
    matches!(
        name,
        "sh" | "bash" | "zsh" | "ksh" | "fish" | "dash" | "ash" | "csh" | "tcsh"
    )
}
pub fn scan(
    files: &Files,
    policy: &str,
    shell: &str,
    policy_path: &str,
    engine_only: bool,
) -> Result<()> {
    ensure!(!policy.trim().is_empty(), "missing debt rules");
    let banned = policy
        .lines()
        .map(|term| {
            term.split('-')
                .map(regex::escape)
                .collect::<Vec<_>>()
                .join("[-_]")
        })
        .collect::<Vec<_>>()
        .join("|");
    let pattern = regex::RegexBuilder::new(&banned)
        .case_insensitive(true)
        .build()?;
    let scripts: BTreeSet<_> = shell.lines().collect();
    for (path, src) in files {
        if engine_only && !engine_path(path) && !path.starts_with("extensions/") {
            continue;
        }
        let lower = path.to_lowercase();
        ensure!(
            !lower.ends_with(".ets") && !pattern.is_match(path),
            "retired path: {path}"
        );
        let is_shell = matches!(
            lower.rsplit_once('.').map(|(_, ext)| ext),
            Some("sh" | "bash" | "zsh" | "ksh" | "fish")
        ) || Path::new(path).extension().is_none()
            && shell_interpreter(src).with_context(|| format!("uncertain shebang: {path}"))?;
        ensure!(
            !is_shell || scripts.contains(path.as_str()),
            "new shell script: {path}; use pipit-xtask"
        );
        ensure!(
            !lower.split('/').take(2).eq(["scripts", "checks"])
                && !re!(r"(^|/)(?:check[-_]|validate).*\.(py|mjs)$").is_match(&lower),
            "retired check script: {path}"
        );
        if path != policy_path
            && let Some(m) = pattern.find(src)
        {
            bail!(
                "{path}:{}: retired identifier {}",
                line(src, m.start()),
                m.as_str()
            );
        }
    }
    Ok(())
}
