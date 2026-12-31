var<private> global: vec3<u32>;
@group(1) @binding(0)
var color: texture_storage_2d<rgba8unorm,write>;
@group(1) @binding(1)
var mask: texture_storage_2d<r8unorm,write>;

fn typed() {
    let _e7 = global;
    textureStore(color, _e7.xy, vec4<f32>(1f, 0f, 0f, 1f));
    let _e9 = global;
    textureStore(mask, _e9.xy, vec4<f32>(1f, 1f, 1f, 1f));
    return;
}

@compute @workgroup_size(1, 1, 1)
fn pipit_main(@builtin(global_invocation_id) param: vec3<u32>) {
    global = param;
    typed();
}
