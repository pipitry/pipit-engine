struct RWStructuredBuffer {
    _member0_: array<vec4<f32>>,
}

struct RWStructuredBuffer_1 {
    _member0_: array<u32>,
}

struct Term_std140_ {
    values: vec4<u32>,
}

var<private> global: vec3<u32>;
@group(0) @binding(0)
var picture: texture_2d<f32>;
@group(0) @binding(1)
var factor: texture_2d<f32>;
@group(1) @binding(0)
var pixels: texture_storage_2d<rgba8unorm,write>;
@group(1) @binding(1)
var<storage, read_write> colors: RWStructuredBuffer;
@group(1) @binding(2)
var<storage, read_write> ids: RWStructuredBuffer_1;
@group(2) @binding(0)
var<uniform> multiplier: Term_std140_;
@group(2) @binding(1)
var<uniform> bias: Term_std140_;
@group(0) @binding(32)
var global_1: sampler;

fn sampleGrid() {
    let _e17 = global;
    let _e19 = global;
    let _e23 = global;
    let _e26 = ((_e17.x + (2u * _e19.y)) + (4u * _e23.z));
    let _e27 = textureSampleLevel(picture, global_1, vec2<f32>(1.25f, 0.5f), 0f);
    let _e28 = textureLoad(factor, vec2<i32>(0i, 0i), 0i);
    let _e29 = (_e27 * _e28);
    let _e30 = global;
    let _e32 = global;
    let _e34 = global;
    textureStore(pixels, vec2<u32>(_e30.x, (_e32.y + (2u * _e34.z))), _e29);
    colors._member0_[_e26] = _e29;
    let _e44 = multiplier.values;
    let _e48 = bias.values;
    ids._member0_[_e26] = ((_e44.x * _e26) + _e48.x);
    return;
}

@compute @workgroup_size(1, 1, 1)
fn pipit_main(@builtin(global_invocation_id) param: vec3<u32>) {
    global = param;
    sampleGrid();
}
