use pipit_particles::ParticleGpuInstance as Instance;
use serde_json::Value;
use std::{
    io::Write,
    mem::offset_of,
    process::{Command, Stdio},
};

const LANES: [(&str, usize); 4] = [
    ("position_scale", offset_of!(Instance, position)),
    ("uv", offset_of!(Instance, uv)),
    ("rgba", offset_of!(Instance, rgba)),
    ("rotation_tags", offset_of!(Instance, rotation)),
];

#[test]
fn reference_declares_dense_instance_and_draw_lanes() {
    let source = include_str!("../shaders/particle.slang");
    let fields = |name: &str| {
        let (_, body) = source.split_once(name).unwrap();
        let (_, data) = body.split_once('{').unwrap();
        data.split_once('}')
            .unwrap()
            .0
            .lines()
            .map(|line| line.split("//").next().unwrap().trim())
            .filter(|s| !s.is_empty())
            .map(|s| {
                s.strip_prefix("float4 ")
                    .unwrap()
                    .strip_suffix(';')
                    .unwrap()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fields("struct ParticleGpuInstance"),
        LANES.map(|(name, _)| name)
    );
    assert_eq!(fields("struct Draw"), ["world_to_clip", "basis", "base"]);
    assert_eq!(size_of::<Instance>(), 16 * LANES.len());
    assert_eq!(align_of::<Instance>(), 16);
}

fn run(tool: &str, args: &[&str], input: &[u8]) -> Vec<u8> {
    let mut child = Command::new(tool)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{tool} {args:?}");
    output.stdout
}

fn reflect(stage: &str) -> Value {
    let entry = format!("particle_{stage}");
    let spirv = run(
        "slangc",
        &[
            "shaders/particle.slang",
            "-stage",
            stage,
            "-entry",
            &entry,
            "-target",
            "spirv",
            "-profile",
            "spirv_1_3",
            "-fvk-use-entrypoint-name",
            "-line-directive-mode",
            "none",
        ],
        &[],
    );
    run("spirv-val", &["--target-env", "vulkan1.1", "-"], &spirv);
    let json = run("spirv-cross", &["-", "--reflect"], &spirv);
    let doc: Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(doc["entryPoints"][0]["name"], entry);
    doc
}

fn binding<'a>(stage: &'a Value, kind: &str, set: u32) -> &'a Value {
    let resources = stage[kind].as_array().unwrap();
    assert_eq!(resources.len(), 1);
    let item = &resources[0];
    assert_eq!(item["set"], set);
    assert_eq!(item["binding"], 0);
    item
}

#[test]
#[ignore = "offline validation requires slangc, spirv-val and spirv-cross"]
fn reflected_spirv_matches_rust_stride_offsets_bindings_and_stage_link() {
    let vs = reflect("vertex");
    let fs = reflect("fragment");
    let storage = binding(&vs, "ssbos", 0);
    assert_eq!(storage["readonly"], true);
    let members = |item: &Value| {
        vs["types"][item["type"].as_str().unwrap()]["members"]
            .as_array()
            .unwrap()
    };
    let array = &members(storage)[0];
    assert_eq!(array["offset"], 0);
    assert_eq!(array["array_stride"], size_of::<Instance>());
    assert_eq!(members(array).len(), LANES.len());
    for (member, (name, offset)) in members(array).iter().zip(LANES) {
        assert_eq!(member["name"], name);
        assert_eq!(member["offset"], offset);
        assert_eq!(member["type"], "vec4");
    }
    let draw = binding(&vs, "ubos", 1);
    assert_eq!(draw["block_size"], 48);
    for (i, field) in members(draw).iter().enumerate() {
        assert_eq!(field["offset"], i * 16);
        assert_eq!(field["type"], "vec4");
    }
    assert_eq!(binding(&fs, "textures", 2)["type"], "sampler2D");
    for interface in [&vs["outputs"], &fs["inputs"]] {
        assert_eq!(interface.as_array().unwrap().len(), 3);
        for (i, ty) in ["vec2", "vec4", "uint"].into_iter().enumerate() {
            assert_eq!(interface[i]["location"], i);
            assert_eq!(interface[i]["type"], ty);
        }
    }
}

#[test]
fn ballistic_seed_has_six_ordered_lanes_not_four_instance_lanes() {
    use pipit_particles::ParticleSeed as Seed;
    let shader = include_str!("../shaders/ballistic.slang");
    let fields = shader
        .split_once("struct ParticleSeed {")
        .unwrap()
        .1
        .split_once('}')
        .unwrap()
        .0;
    let names = fields
        .split(';')
        .filter_map(|s| s.trim().strip_prefix("float4 "))
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "origin_velocity",
            "acceleration_life",
            "dimensions_rotation",
            "color",
            "basis",
            "anchor_minimum"
        ]
    );
    assert_eq!(size_of::<Seed>(), 96);
    assert_eq!(
        [
            offset_of!(Seed, origin),
            offset_of!(Seed, acceleration),
            offset_of!(Seed, size),
            offset_of!(Seed, color),
            offset_of!(Seed, basis),
            offset_of!(Seed, anchor)
        ],
        [0, 16, 32, 48, 64, 80]
    );
}
