use crate::{Result, mode, run};
use pipit_pshd::{CROSS_ENTRY, Kind, Layout, Stage};
use std::{collections::BTreeMap, fs, path::Path, process::Command};

// SPIRV-Cross normally numbers buffers in discovery order. Even a two-buffer
// copy can then give the write buffer index 0. Rewrite Binding decorations in
// a private translation input only, never in the validated Vulkan payload.
fn metal_input(spirv: &[u8], layout: &Layout) -> Result<Vec<u8>> {
    let (chunks, []) = spirv.as_chunks::<4>() else {
        return Err("unaligned SPIR-V module".into());
    };
    let mut words: Vec<_> = chunks.iter().copied().map(u32::from_le_bytes).collect();
    let mut sets = BTreeMap::new();
    let mut bindings = BTreeMap::new();
    let mut i = 5;
    while i < words.len() {
        let n = (words[i] >> 16) as usize;
        if n == 0 || n > words.len() - i {
            return Err("invalid SPIR-V instruction".into());
        }
        if n == 4 && words[i] & 0xffff == 71 {
            // OpDecorate
            let id = words[i + 1];
            let duplicate = match words[i + 2] {
                33 => bindings.insert(id, i + 3).is_some(),    // Binding
                34 => sets.insert(id, words[i + 3]).is_some(), // DescriptorSet
                _ => false,
            };
            if duplicate {
                return Err("duplicate resource decoration".into());
            }
        }
        i += n;
    }
    let mut indices: BTreeMap<_, _> = layout
        .locations()
        .map(|p| ((p.set, p.binding), p.metal))
        .collect();
    for (id, position) in bindings {
        let set = sets.remove(&id).ok_or("missing descriptor set")?;
        words[position] = indices
            .remove(&(set, words[position]))
            .ok_or("unreflected resource")?;
    }
    if !indices.is_empty() || !sets.is_empty() {
        return Err("incomplete Metal resource map".into());
    }
    Ok(words.into_iter().flat_map(u32::to_le_bytes).collect())
}

fn cross(path: &Path, layout: &Layout, entry: &str, args: &[&str]) -> Result<String> {
    let source = run(Command::new("spirv-cross").arg(path).args(args).args([
        "--rename-entry-point",
        entry,
        CROSS_ENTRY,
        mode(layout.stage()),
    ]))?;
    Ok(String::from_utf8(source)?)
}

// Reject hidden helper bindings (e.g. buffer-length tables), omitted slots
// and unexpected register spaces instead of passing bad counts to a driver.
fn check_slots(source: &str, layout: &Layout, metal: bool) -> Result<()> {
    let mut expected = Vec::new();
    for (b, loc) in layout.bindings().iter().zip(layout.locations()) {
        use Kind::*;
        let mut add = |msl: &str, dx: char| {
            expected.push(if metal {
                format!("[[{msl}({})]]", loc.metal)
            } else {
                format!("register({dx}{}, space{})", loc.binding, loc.set)
            });
        };
        match b.kind {
            Sampler => {
                add("texture", 't');
                add("sampler", 's');
            }
            ReadTexture => add("texture", 't'),
            ReadBuffer => add("buffer", 't'),
            WriteTexture => add("texture", 'u'),
            WriteBuffer => add("buffer", 'u'),
            Uniform => add("buffer", 'b'),
        }
    }
    let count = if metal {
        ["[[texture(", "[[sampler(", "[[buffer("]
            .iter()
            .map(|s| source.matches(s).count())
            .sum()
    } else {
        // BaseVertex/BaseInstance emulation can synthesize a cbuffer with
        // no register annotation, outside of reflected descriptor space.
        if source
            .lines()
            .any(|l| l.starts_with("cbuffer ") && !l.contains("register("))
        {
            return Err("implicit HLSL constant buffer outside shader layout".into());
        }
        source.matches("register(").count()
    };
    if count != expected.len() || expected.iter().any(|s| source.matches(s).count() != 1) {
        return Err(format!("cross-compiled resource ABI mismatch; expected {expected:?}").into());
    }
    Ok(())
}

pub fn msl(
    dir: &Path,
    spirv: &[u8],
    layout: &Layout,
    entry: &str,
    validate: bool,
) -> Result<Vec<u8>> {
    let path = dir.join("metal.spv");
    fs::write(&path, metal_input(spirv, layout)?)?;
    let text = cross(
        &path,
        layout,
        entry,
        &[
            "--msl",
            "--msl-version",
            "20100",
            "--msl-decoration-binding",
        ],
    )?;
    check_slots(&text, layout, true)?;
    if validate {
        fs::write(dir.join("shader.metal"), &text)?;
        run(Command::new("xcrun").current_dir(dir).args([
            "-sdk",
            "macosx",
            "metal",
            "-c",
            "shader.metal",
            "-o",
            "shader.air",
        ]))?;
        if fs::metadata(dir.join("shader.air"))?.len() == 0 {
            return Err("Metal compiler emitted no object code".into());
        }
    }
    let mut code = text.into_bytes();
    code.push(0);
    Ok(code)
}

pub fn dxil(dir: &Path, path: &Path, layout: &Layout, entry: &str) -> Result<Vec<u8>> {
    let text = cross(path, layout, entry, &["--hlsl", "--shader-model", "60"])?;
    check_slots(&text, layout, false)?;
    let profile = match layout.stage() {
        Stage::Vertex => "vs_6_0",
        Stage::Fragment => "ps_6_0",
        Stage::Compute => "cs_6_0",
    };
    fs::write(dir.join("shader.hlsl"), text)?;
    run(Command::new("dxc").current_dir(dir).args([
        "-T",
        profile,
        "-E",
        CROSS_ENTRY,
        "-Fo",
        "shader.dxil",
        "shader.hlsl",
    ]))?;
    run(Command::new("dxv").current_dir(dir).arg("shader.dxil"))?;
    Ok(fs::read(dir.join("shader.dxil"))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pipit_pshd::Binding;

    #[test]
    fn checks_register_spaces_sampler_pairs_and_auxiliary_slots() {
        let layout = Layout::new(
            Stage::Fragment,
            [0; 3],
            vec![Binding {
                kind: Kind::Sampler,
                slot: 0,
                bytes: 0,
            }],
        )
        .unwrap();
        let pair = "register(t0, space2) register(s0, space2)";
        assert!(check_slots(pair, &layout, false).is_ok());
        assert!(check_slots(&pair.replace("s0, space2", "s0, space0"), &layout, false).is_err());
        assert!(check_slots(&format!("cbuffer Extra\n{pair}"), &layout, false).is_err());
        let slots = "[[texture(0)]] [[sampler(0)]]";
        assert!(check_slots(slots, &layout, true).is_ok());
        assert!(check_slots(&format!("{slots} [[buffer(25)]]"), &layout, true).is_err());
    }
}
