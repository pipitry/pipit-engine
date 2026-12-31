struct VertexOutput {
    @builtin(position) member: vec4<f32>,
    @location(0) member_1: vec2<f32>,
}

var<private> global: i32;
var<private> global_1: vec4<f32> = vec4<f32>(0f, 0f, 0f, 1f);
var<private> uv: vec2<f32>;

fn position() {
    let _e12 = global;
    let _e18 = global;
    let _e22 = vec2<f32>(f32(((bitcast<u32>(_e12) << u32(1i)) & 2u)), f32((bitcast<u32>(_e18) & 2u)));
    global_1 = vec4<f32>(((_e22 * vec2<f32>(2f, -2f)) + vec2<f32>(-1f, 1f)), 0f, 1f);
    uv = _e22;
    return;
}

@vertex
fn pipit_main(@builtin(vertex_index) param: u32) -> VertexOutput {
    global = i32(param);
    position();
    let _e5 = global_1;
    let _e6 = uv;
    return VertexOutput(_e5, _e6);
}
