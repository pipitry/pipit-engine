struct Color_std140_ {
    tint: vec4<f32>,
}

var<private> uv_1: vec2<f32>;
@group(2) @binding(0)
var picture: texture_2d<f32>;
@group(3) @binding(0)
var<uniform> color: Color_std140_;
var<private> entryPointParam_shade: vec4<f32>;
@group(2) @binding(32)
var global: sampler;

fn shade() {
    let _e6 = uv_1;
    let _e7 = textureSample(picture, global, _e6);
    let _e9 = color.tint;
    entryPointParam_shade = (_e7 * _e9);
    return;
}

@fragment
fn pipit_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    uv_1 = uv;
    shade();
    let _e3 = entryPointParam_shade;
    return _e3;
}
