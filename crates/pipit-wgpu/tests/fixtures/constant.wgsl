struct Params_std140_ {
    color: vec4<f32>,
}

@group(3) @binding(0)
var<uniform> p: Params_std140_;
var<private> entryPointParam_constant: vec4<f32>;

fn constant() {
    let _e4 = p.color;
    entryPointParam_constant = _e4;
    return;
}

@fragment
fn pipit_main() -> @location(0) vec4<f32> {
    constant();
    let _e1 = entryPointParam_constant;
    return _e1;
}
