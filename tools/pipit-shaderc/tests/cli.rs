//! Never substitute test bytecode when a required external tool is missing.
use pipit_pshd::{Binding, Format, Kind, Layout, Shader, Stage, encode};
use std::{env, fs, path::PathBuf, process::Command};

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir = env::temp_dir().join(format!("pipit-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn cli(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pipit-shaderc"));
        cmd.current_dir(&self.0);
        cmd
    }

    fn invoke(&self, args: &[&str], success: bool) -> String {
        let output = self.cli().args(args).output().unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.success(), success, "{args:?}: {error}");
        error.into_owned()
    }

    fn fixture(&self, name: &str) {
        fs::copy(format!("fixtures/{name}.slang"), self.0.join("in.slang")).unwrap();
    }

    fn bytes(&self) -> Vec<u8> {
        fs::read(self.0.join("out.pshd")).unwrap()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn missing_compiler_preserves_output_and_cleans_scratch() {
    let tmp = Temp::new("no-compiler");
    tmp.fixture("tint");
    fs::write(tmp.0.join("out.pshd"), b"previous").unwrap();
    let output = tmp
        .cli()
        .env("PATH", &tmp.0)
        .args(["compile", "fragment", "shade", "in.slang", "out.pshd"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot run slangc"));
    assert_eq!(tmp.bytes(), b"previous");
    assert_eq!(fs::read_dir(&tmp.0).unwrap().count(), 2);
}

#[test]
#[ignore = "requires slangc, spirv-val and spirv-cross"]
fn real_programs_rebuild_identically_and_select_native_entries() {
    let tmp = Temp::new("stages");
    let other = Temp::new("relocated");
    for (fixture, stage, entry, kind) in [
        ("triangle", "vertex", "position", Stage::Vertex),
        ("tint", "fragment", "shade", Stage::Fragment),
        ("copy", "compute", "copyValues", Stage::Compute),
    ] {
        for dir in [&tmp, &other] {
            dir.fixture(fixture);
            dir.invoke(
                &["compile", stage, entry, "in.slang", "out.pshd", "--msl"],
                true,
            );
        }
        let bytes = tmp.bytes();
        assert_eq!(bytes, other.bytes());
        tmp.invoke(&["check", "out.pshd"], true);
        let shader = Shader::from_bytes(&bytes).unwrap();
        let layout = shader.layout();
        assert_eq!(layout.stage(), kind);
        let msl = shader
            .select(entry, layout, &[Format::Msl, Format::SpirV])
            .unwrap();
        let spv = shader
            .select(entry, layout, &[Format::SpirV, Format::Msl])
            .unwrap();
        assert_eq!(msl.entry, "pipit_main");
        assert_eq!(spv.entry, entry);
        let reversed = [(msl.format, msl.code), (spv.format, spv.code)];
        assert_eq!(encode(entry, layout, &reversed).unwrap(), bytes);
        if kind == Stage::Compute {
            assert_eq!(layout.workgroup(), [8, 1, 1]);
            assert_eq!(layout.count(Kind::ReadBuffer), 1);
            assert_eq!(layout.count(Kind::WriteBuffer), 1);
            let source = str::from_utf8(msl.code).unwrap();
            assert!(source.contains("source [[buffer(0)]]"));
            assert!(source.contains("destination [[buffer(1)]]"));
        }
    }
}

#[test]
#[ignore = "requires slangc, spirv-val and spirv-cross"]
fn portable_rebuild_preserves_legacy_payloads_and_rejects_wgsl_drift() {
    let tmp = Temp::new("wgsl");
    tmp.fixture("tint");
    let args = [
        "compile", "fragment", "shade", "in.slang", "out.pshd", "--msl", "--wgsl",
    ];
    tmp.invoke(&args[..6], true);
    let old = tmp.bytes();
    assert!(old.starts_with(pipit_pshd::MAGIC));
    tmp.invoke(&args, true);
    tmp.invoke(&["check", "out.pshd"], true);
    let bytes = tmp.bytes();
    assert!(bytes.starts_with(pipit_pshd::MAGIC_V2));
    let package = Shader::from_bytes(&bytes).unwrap();
    let [spv, msl, wgsl] = package.payloads() else {
        panic!("missing payload");
    };
    assert_eq!([*spv, *msl], Shader::from_bytes(&old).unwrap().payloads());
    assert_eq!(wgsl.format, Format::Wgsl);
    assert_eq!(wgsl.entry, "pipit_main");
    let source = str::from_utf8(wgsl.code).unwrap();
    assert!(source.contains("@binding(32)") && source.contains("fn pipit_main("));
    let wrong = source.replace("@binding(32)", "@binding(33)");
    let mismatch = encode(
        "shade",
        package.layout(),
        &[
            (spv.format, spv.code),
            (msl.format, msl.code),
            (wgsl.format, wrong.as_bytes()),
        ],
    )
    .unwrap();
    fs::write(tmp.0.join("out.pshd"), mismatch).unwrap();
    assert!(
        tmp.invoke(&["check", "out.pshd"], false)
            .contains("differs from package")
    );
    tmp.invoke(&["check", "out.pshd", "--wgsl"], false);
    tmp.invoke(
        &[
            "compile", "fragment", "shade", "in.slang", "out.pshd", "--wgsl", "--wgsl",
        ],
        false,
    );
}

#[test]
#[ignore = "requires slangc, spirv-val and spirv-cross"]
fn indexed_compute_round_trips_and_rejects_padded_records() {
    let tmp = Temp::new("indexed");
    tmp.fixture("indexed_compute");
    let compile = [
        "compile",
        "compute",
        "gatherValues",
        "in.slang",
        "out.pshd",
        "--msl",
    ];
    tmp.invoke(&compile, true);
    tmp.invoke(&["check", "out.pshd"], true);
    let bytes = tmp.bytes();
    let shader = Shader::from_bytes(&bytes).unwrap();
    assert_eq!(shader.layout().workgroup(), [8, 4, 1]);
    let slots: Vec<_> = shader
        .layout()
        .bindings()
        .iter()
        .map(|b| (b.kind, b.slot, b.bytes))
        .collect();
    assert_eq!(
        slots,
        [
            (Kind::ReadBuffer, 0, 4),
            (Kind::ReadBuffer, 1, 32),
            (Kind::WriteBuffer, 0, 16),
            (Kind::Uniform, 0, 16)
        ]
    );
    let path = tmp.0.join("in.slang");
    let padded = fs::read_to_string(&path)
        .unwrap()
        .replace("float4 value;", "float gap; float4 value;");
    fs::write(path, padded).unwrap();
    assert!(
        tmp.invoke(&compile, false)
            .contains("expected dense fields")
    );
    assert_eq!(tmp.bytes(), bytes);
}

#[test]
#[ignore = "requires slangc, spirv-val and spirv-cross"]
fn rejects_overlap_and_independently_rechecks_reflection() {
    let tmp = Temp::new("tamper");
    tmp.fixture("tint");
    let compile = [
        "compile", "fragment", "shade", "in.slang", "out.pshd", "--msl",
    ];
    tmp.invoke(&compile, true);
    let original = tmp.bytes();
    // Fragment texture in the vertex set: compiles, but not the SDL ABI.
    let path = tmp.0.join("in.slang");
    let bad = fs::read_to_string(&path)
        .unwrap()
        .replace("binding(0, 2)", "binding(0, 0)");
    fs::write(&path, bad).unwrap();
    assert!(tmp.invoke(&compile, false).contains("expected set 2"));
    assert_eq!(tmp.bytes(), original);
    let shader = Shader::from_bytes(&original).unwrap();
    let layout = shader.layout();
    assert_eq!(layout.count(Kind::Sampler), 1);
    assert_eq!(layout.count(Kind::Uniform), 1);
    let mut overlap = original.clone();
    let table = 36 + shader.entry().len().next_multiple_of(4) + 12 * layout.bindings().len();
    overlap.copy_within(table + 4..table + 8, table + 16);
    assert_eq!(
        Shader::from_bytes(&overlap).unwrap_err(),
        "non-contiguous payload offset"
    );

    // Structurally valid package and checksum, but a different uniform ABI.
    let wrong = Layout::new(
        Stage::Fragment,
        [0; 3],
        vec![
            layout.bindings()[0],
            Binding {
                kind: Kind::Uniform,
                slot: 0,
                bytes: 32,
            },
        ],
    )
    .unwrap();
    let variants: Vec<_> = shader
        .payloads()
        .iter()
        .map(|p| (p.format, p.code))
        .collect();
    let mismatch = encode("shade", &wrong, &variants).unwrap();
    fs::write(tmp.0.join("out.pshd"), mismatch).unwrap();
    assert!(
        tmp.invoke(&["check", "out.pshd"], false)
            .contains("differs from package")
    );
}
