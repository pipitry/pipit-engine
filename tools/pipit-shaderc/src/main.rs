//! Offline only. Never invoke a compiler from the renderer or a build script.
#![forbid(unsafe_code)]

mod abi;
mod cross;
mod reflect;
mod wgsl;

use pipit_pshd::{Format, MAX_BYTES, Shader, Stage, encode};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{self, Command},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "pipit-shaderc compile <vertex|fragment|compute> <entry> <input.slang> <output.pshd> [--msl] [--dxil] [--wgsl] [--validate-metal]
pipit-shaderc check <input.pshd> [--validate-metal]
SPIR-V is always included. --msl emits source; --validate-metal also requires the macOS Metal compiler.";

fn mode(stage: Stage) -> &'static str {
    match stage {
        Stage::Vertex => "vert",
        Stage::Fragment => "frag",
        Stage::Compute => "comp",
    }
}

fn run(cmd: &mut Command) -> Result<Vec<u8>> {
    let tool = cmd.get_program().to_string_lossy().into_owned();
    let output = cmd
        .output()
        .map_err(|e| format!("cannot run {tool}: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "{tool} failed ({}): {}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout)
        )
        .into());
    }
    if !output.stderr.is_empty() {
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
    }
    Ok(output.stdout)
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(parent: &Path) -> Result<Self> {
        let dir = parent
            .canonicalize()?
            .join(format!(".pipit-shaderc-{}", process::id()));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(err) = fs::remove_dir_all(&self.0) {
            eprintln!("failed to remove scratch directory: {err}");
        }
    }
}

#[derive(Default)]
struct Targets {
    msl: bool,
    dxil: bool,
    wgsl: bool,
    validate_metal: bool,
}

impl Targets {
    fn parse(flags: &[String]) -> Result<Self> {
        let mut opts = Self::default();
        for flag in flags {
            match flag.as_str() {
                "--msl" if !opts.msl => opts.msl = true,
                "--dxil" if !opts.dxil => opts.dxil = true,
                "--wgsl" if !opts.wgsl => opts.wgsl = true,
                "--validate-metal" if !opts.validate_metal => opts.validate_metal = true,
                _ => return Err(format!("unknown or duplicate option: {flag}").into()),
            }
        }
        Ok(opts)
    }

    fn package(&self, dir: &Path, stage: Stage, entry: &str) -> Result<Vec<u8>> {
        let path = dir.join("shader.spv");
        run(Command::new("spirv-val")
            .args(["--target-env", "vulkan1.1"])
            .arg(&path))?;
        let json = run(Command::new("spirv-cross").arg(&path).arg("--reflect"))?;
        let layout = reflect::layout(&json, stage, entry)?;
        let spirv = read(&path)?;
        let mut codes = vec![(Format::SpirV, spirv.as_slice())];
        let msl;
        let dxil;
        if self.msl {
            msl = cross::msl(dir, &spirv, &layout, entry, self.validate_metal)?;
            codes.push((Format::Msl, &msl));
        } else if self.validate_metal {
            return Err("--validate-metal requires an MSL payload".into());
        }
        if self.dxil {
            dxil = cross::dxil(dir, &path, &layout, entry)?;
            codes.push((Format::Dxil, &dxil));
        }
        let wgsl;
        if self.wgsl {
            wgsl = wgsl::compile(dir, &spirv, &layout, entry, &json)?;
            codes.push((Format::Wgsl, wgsl.as_bytes()));
        }
        Ok(encode(entry, &layout, &codes)?)
    }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    if fs::metadata(path)?.len() > MAX_BYTES as u64 {
        return Err("shader file too large".into());
    }
    Ok(fs::read(path)?)
}

fn compile(
    stage: &str,
    entry: &str,
    input: &Path,
    output: &Path,
    targets: &Targets,
) -> Result<Vec<u8>> {
    let kind = match stage {
        "vertex" => Stage::Vertex,
        "fragment" => Stage::Fragment,
        "compute" => Stage::Compute,
        _ => return Err(USAGE.into()),
    };
    if input.extension().is_none_or(|e| e != "slang")
        || output.extension().is_none_or(|e| e != "pshd")
    {
        return Err("expected a .slang input and .pshd output".into());
    }
    if entry.is_empty() || entry.starts_with('-') || entry.starts_with('@') {
        return Err("invalid entry".into());
    }
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // Same filesystem as the destination. Never unlink or truncate an old file.
    let scratch = Scratch::new(parent)?;
    let dir = &scratch.0;
    run(Command::new("slangc")
        .arg(input.canonicalize()?)
        .args([
            "-stage",
            stage,
            "-entry",
            entry,
            "-target",
            "spirv",
            "-profile",
            "spirv_1_3",
            "-fvk-use-entrypoint-name",
            "-line-directive-mode",
            "none",
            "-o",
        ])
        .arg(dir.join("shader.spv")))?;
    let bytes = targets.package(dir, kind, entry)?;
    let pending = dir.join("shader.pshd");
    let mut file = fs::File::create_new(&pending)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(pending, output)?;
    Ok(bytes)
}

fn check(input: &Path, targets: &mut Targets) -> Result<Vec<u8>> {
    if targets.msl || targets.dxil || targets.wgsl {
        return Err(USAGE.into());
    }
    let bytes = read(input)?;
    let shader = Shader::from_bytes(&bytes)?;
    let spirv = shader.select(shader.entry(), shader.layout(), &[Format::SpirV])?;
    let scratch = Scratch::new(&env::temp_dir())?;
    fs::write(scratch.0.join("shader.spv"), spirv.code)?;
    targets.msl = shader.payloads().iter().any(|p| p.format == Format::Msl);
    targets.dxil = shader.payloads().iter().any(|p| p.format == Format::Dxil);
    targets.wgsl = shader.payloads().iter().any(|p| p.format == Format::Wgsl);
    let rebuilt = targets.package(&scratch.0, shader.layout().stage(), shader.entry())?;
    if bytes != rebuilt {
        return Err("reflection, payload or compiler version differs from package".into());
    }
    Ok(bytes)
}

fn cli() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let (bytes, targets) = match args.as_slice() {
        [cmd, stage, entry, input, output, flags @ ..] if cmd == "compile" => {
            let opts = Targets::parse(flags)?;
            (
                compile(stage, entry, input.as_ref(), output.as_ref(), &opts)?,
                opts,
            )
        }
        [cmd, input, flags @ ..] if cmd == "check" => {
            let mut opts = Targets::parse(flags)?;
            (check(input.as_ref(), &mut opts)?, opts)
        }
        [cmd] if cmd == "--help" => {
            println!("{USAGE}");
            return Ok(());
        }
        _ => return Err(USAGE.into()),
    };
    let shader = Shader::from_bytes(&bytes)?;
    println!("{} {:?}", shader.entry(), shader.layout());
    for p in shader.payloads() {
        println!("{:?} {} ({} bytes)", p.format, p.entry, p.code.len());
    }
    if targets.msl && !targets.validate_metal {
        println!("MSL source only; Metal compiler not run");
    }
    Ok(())
}

fn main() {
    if let Err(err) = cli() {
        eprintln!("pipit-shaderc: {err}");
        process::exit(1);
    }
}
