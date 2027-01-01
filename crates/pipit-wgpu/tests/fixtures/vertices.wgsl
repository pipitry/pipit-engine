var<private> offset_1: vec4<f32>;
var<private> pos_1: vec2<f32>;
var<private> global: vec4<f32> = vec4<f32>(0f, 0f, 0f, 1f);

fn streamVertex() {
    let _e4 = offset_1;
    let _e6 = pos_1;
    let _e8 = offset_1;
    global = vec4<f32>((_e6 + _e4.xy), _e8.z, 1f);
    return;
}

@vertex
fn pipit_main(@location(0) pos: vec2<f32>, @location(1) offset: vec4<f32>) -> @builtin(position) vec4<f32> {
    pos_1 = pos;
    offset_1 = offset;
    streamVertex();
    let _e5 = global;
    return _e5;
}
