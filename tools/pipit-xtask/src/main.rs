use anyhow::{Result, bail};
use pipit_xtask::{arch, repo};
use std::path::Path;

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut denied = vec![];
    let mut iter = args.iter().map(String::as_str);
    let task = iter.next();
    while let Some(arg) = iter.next() {
        match arg {
            "--forbid" => denied.push(
                iter.next()
                    .ok_or_else(|| anyhow::anyhow!("missing forbidden token"))?,
            ),
            _ => bail!("invalid argument {arg}"),
        }
    }
    let files = repo::engine_files()?;
    pipit_xtask::retirement::check(&files, true)?;
    match task {
        Some("publish-check") => arch::publish(&files, &denied)?,
        Some("debt") => repo::debt(&files)?,
        Some("closure") => {
            let root = Path::new(".");
            let graph = arch::metadata(root)?;
            arch::inventory(&graph, &files)?;
            arch::extensions::inventory(root, &graph, &files)?;
            pipit_xtask::closure::check(root, &denied)?;
            pipit_xtask::closure::extensions::check(root, &denied, &graph)?;
        }
        Some("arch") => {
            let root = Path::new(".");
            arch::check(
                &files,
                &arch::metadata(root)?,
                root,
                &denied,
                Default::default(),
            )?;
        }
        _ => bail!("expected arch, debt, closure or publish-check"),
    }
    println!("[PASS] engine {}", args[0]);
    Ok(())
}
