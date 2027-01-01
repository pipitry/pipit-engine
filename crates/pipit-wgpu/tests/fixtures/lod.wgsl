struct Params_std140_ {
    value: vec4<f32>,
}

@group(3) @binding(0)
var<uniform> p: Params_std140_;
var<private> uv_1: vec2<f32>;
@group(2) @binding(0)
var picture: texture_2d<f32>;
var<private> entryPointParam_lod: vec4<f32>;
@group(2) @binding(32)
var global: sampler;

fn lod() {
    let _e7 = p.value;
    let _e9 = uv_1;
    let _e10 = textureSampleLevel(picture, global, _e9, _e7.x);
    entryPointParam_lod = _e10;
    return;
}

@fragment
fn pipit_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    uv_1 = uv;
    lod();
    let _e3 = entryPointParam_lod;
    return _e3;
}
