use crate::{guards::Production, source::masked, *};

pub fn check(files: &Files, roots: &arch::TargetRoots) -> Result<()> {
    let src = Production::new(files, roots).code;
    for (path, s) in &src {
        if path == "crates/pipit-full/src/lib.rs" {
            // Match the original attribute, not the projection with masked literals.
            let live = source::live_source(&files[path]);
            let export = "#[cfg(feature = \"wgpu\")]\npub use pipit_wgpu as wgpu;";
            ensure!(
                live.matches(export).count() == 1,
                "missing gated wgpu export"
            );
            per_file(path, &masked(&live.replacen(export, "", 1), None))?;
        } else {
            per_file(path, s)?;
        }
    }
    layout(files)
}
pub fn per_file(path: &str, s: &str) -> Result<()> {
    if path.starts_with("crates/pipit-2d/src/native/sdl")
        || path.starts_with("crates/pipit-2d/src/native/gpu/")
        || path.starts_with("crates/pipit-sdl/src/")
        || path.starts_with("crates/pipit-gpu/src/")
        || path.starts_with("crates/pipit-wgpu/src/")
    {
        owner_thread(path, s)?;
    }
    if path.starts_with("crates/pipit-full/") {
        ensure!(
            !re!(r"\b(bevy_ecs|bevy_app|wgpu|pipit_wgpu)\b|#!\s*\[\s*feature\s*\(").is_match(s),
            "{path}: pure stable facade"
        );
    }
    Ok(())
}
fn parts(files: &Files) -> Result<[String; 5]> {
    let read = |path: &str| -> Result<String> {
        let key = format!("crates/pipit-2d/{path}");
        let src = files.get(&key).with_context(|| format!("missing {key}"))?;
        Ok(source::compact(&masked(src, None)))
    };
    Ok([
        read("shaders/common.slang")?,
        read("src/native/abi.rs")?,
        read("shaders/vertex.slang")?,
        read("shaders/quad.slang")?,
        read("shaders/present.slang")?,
    ])
}
pub fn layout(files: &Files) -> Result<()> {
    let [common, host, vertex, quad, present] = parts(files)?;
    for (src, tokens) in [
        (
            &common,
            &[
                "structQuadInstance{float4position_size;float4anchor_rotation_radius;float4uv;float4color;float4material;};",
                "structQuadUniform{float4column0;float4column1;float4column2;float4column3;float4draw;};",
                "structPresentUniform{float4grade;};",
                "structQuadVarying{float4position:SV_Position;float2uv:TEXCOORD0;float2local:TEXCOORD1;float4color:TEXCOORD2;nointerpolationfloat4shape:TEXCOORD3;nointerpolationuintflags:TEXCOORD4;nointerpolationuint2outputMode:TEXCOORD5;};",
            ][..],
        ),
        (
            &host,
            &[
                "assert_layout!(QuadInstance,80,position:0,size:8,anchor:16,rotation:24,radius:28,uv:32,color:48,texture_slot:64,flags:68,reserved:72,);",
                "assert_layout!(QuadUniform,80,projection:0,first_instance:64,edge_width:68,reserved:72,);",
                "assert_layout!(PresentUniform,16,grayscale:0,brightness:4,vignette:8,encode_srgb:12,);",
                "pubtexture_slot:u32,pubflags:u32,pubreserved:[u32;2]",
                "pubfirst_instance:u32,pubedge_width:f32",
            ][..],
        ),
        (
            &vertex,
            &[
                "[[vk::binding(0,0)]]StructuredBuffer<QuadInstance>instances;",
                "[[vk::binding(0,1)]]ConstantBuffer<QuadUniform>camera;",
                "QuadVaryingquad_vertex(uintid:SV_VulkanVertexID,uintindex:SV_VulkanInstanceID)",
                "instances[asuint(camera.draw.x)+index]",
                "o.flags=asuint(q.material.y);",
                "o.outputMode=asuint(camera.draw.zw);",
            ][..],
        ),
        (
            &quad,
            &[
                "[[vk::binding(0,2)]]Sampler2D<float4>atlas;",
                "float4quad_fragment(QuadVaryingi):SV_Target",
            ][..],
        ),
        (
            &present,
            &[
                "[[vk::binding(0,2)]]Sampler2D<float4>screen;",
                "[[vk::binding(0,3)]]ConstantBuffer<PresentUniform>settings;",
                "float4present(float4pixel:SV_Position):SV_Target",
            ][..],
        ),
    ] {
        for token in tokens {
            ensure!(
                src.matches(token).count() == 1,
                "native shader ABI: {token}"
            );
        }
    }
    Ok(())
}
#[test]
fn instance_vertex_contract() {
    let mut files = Files::new();
    for file in [
        "shaders/common.slang",
        "src/native/abi.rs",
        "shaders/vertex.slang",
        "shaders/quad.slang",
        "shaders/present.slang",
    ] {
        let path = format!("crates/pipit-2d/{file}");
        files.insert(
            path.clone(),
            fs::read_to_string(Path::new("../..").join(path)).unwrap(),
        );
    }
    layout(&files).unwrap();
    for token in [
        "position_size",
        "column3",
        "grade;",
        "TEXCOORD5",
        "QuadInstance, 80",
        "QuadUniform, 80",
        "PresentUniform, 16",
        "asuint(camera.draw.x)",
        "asuint(q.material.y)",
        "binding(0, 0)",
        "binding(0, 1)",
        "binding(0, 2)",
        "binding(0, 3)",
        "quad_fragment",
        "quad_vertex",
    ] {
        let bad = files
            .iter()
            .map(|(k, v)| (k.clone(), v.replace(token, "missing")))
            .collect();
        assert!(layout(&bad).is_err(), "{token}");
    }
    for path in [
        "crates/pipit-2d/src/native/sdl.rs",
        "crates/pipit-2d/src/native/gpu/execute.rs",
        "crates/pipit-sdl/src/gpu.rs",
        "crates/pipit-gpu/src/device.rs",
    ] {
        assert!(per_file(path, "std::thread::spawn(work)").is_err());
    }
}
pub fn owner_thread(path: &str, s: &str) -> Result<()> {
    let pattern = re!(
        r"\bthread\s*::\s*spawn\b|\.\s*spawn(?:_local)?\s*\(|\b\w*TaskPool\b|\bRes(?:Mut)?\s*<\s*Renderer\s*>"
    );
    ensure!(!pattern.is_match(s), "{path}: GPU owner thread");
    Ok(())
}
