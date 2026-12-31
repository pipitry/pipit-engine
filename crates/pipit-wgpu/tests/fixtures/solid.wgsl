struct StructuredBuffer {
    _member0_: array<vec4<f32>>,
}

struct Params_std140_ {
    tint: vec4<f32>,
}

@group(2) @binding(0)
var<storage> factor: StructuredBuffer;
var<private> color_1: vec4<f32>;
@group(3) @binding(0)
var<uniform> params: Params_std140_;
var<private> entryPointParam_solid: vec4<f32>;

fn solid() {
    let _e7 = factor._member0_[0i];
    let _e8 = color_1;
    let _e11 = params.tint;
    entryPointParam_solid = ((_e8 * _e7) * _e11);
    return;
}

@fragment
fn pipit_main(@location(0) color: vec4<f32>) -> @location(0) vec4<f32> {
    color_1 = color;
    solid();
    let _e3 = entryPointParam_solid;
    return _e3;
}
