struct Params_std140_ {
    values: vec4<f32>,
}

struct StructuredBuffer {
    _member0_: array<vec4<f32>>,
}

struct VertexOutput {
    @builtin(position) member: vec4<f32>,
    @location(0) member_1: vec4<f32>,
}

var<private> global: i32;
@group(1) @binding(0)
var<uniform> params: Params_std140_;
var<private> global_1: i32;
@group(0) @binding(0)
var<storage> palette: StructuredBuffer;
var<private> global_2: vec4<f32> = vec4<f32>(0f, 0f, 0f, 1f);
var<private> color: vec4<f32>;

fn panels() {
    var phi_36_: bool;
    var phi_45_: bool;
    var phi_50_: f32;
    var phi_62_: bool;
    var phi_66_: f32;

    let _e14 = global;
    if (bitcast<u32>(_e14) == 1u) {
        phi_36_ = true;
    } else {
        let _e17 = global;
        phi_36_ = (bitcast<u32>(_e17) == 2u);
    }
    let _e21 = phi_36_;
    if _e21 {
        phi_45_ = true;
    } else {
        let _e22 = global;
        phi_45_ = (bitcast<u32>(_e22) == 4u);
    }
    let _e26 = phi_45_;
    if _e26 {
        phi_50_ = 1f;
    } else {
        phi_50_ = 0f;
    }
    let _e28 = phi_50_;
    let _e29 = global;
    if (bitcast<u32>(_e29) == 2u) {
        phi_62_ = true;
    } else {
        let _e32 = global;
        phi_62_ = (bitcast<u32>(_e32) >= 4u);
    }
    let _e36 = phi_62_;
    if _e36 {
        phi_66_ = 1f;
    } else {
        phi_66_ = -1f;
    }
    let _e38 = phi_66_;
    let _e40 = params.values;
    let _e43 = global_1;
    let _e48 = palette._member0_[(bitcast<u32>(_e43) + u32(_e40.y))];
    let _e49 = global_1;
    let _e53 = params.values;
    let _e57 = params.values;
    global_2 = vec4<f32>((((_e28 + f32(bitcast<u32>(_e49))) * _e53.z) - 1f), _e38, _e57.x, 1f);
    color = _e48;
    return;
}

@vertex
fn pipit_main(@builtin(vertex_index) param: u32, @builtin(instance_index) param_1: u32) -> VertexOutput {
    global = i32(param);
    global_1 = i32(param_1);
    panels();
    let _e8 = global_2;
    let _e9 = color;
    return VertexOutput(_e8, _e9);
}
