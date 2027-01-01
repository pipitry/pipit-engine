struct RWStructuredBuffer {
    _member0_: array<u32>,
}

var<private> global: vec3<u32>;
@group(1) @binding(0)
var<storage, read_write> dest: RWStructuredBuffer;

fn increment() {
    let _e4 = global;
    let _e8 = dest._member0_[_e4.x];
    dest._member0_[_e4.x] = (_e8 + 7u);
    return;
}

@compute @workgroup_size(1, 1, 1)
fn pipit_main(@builtin(global_invocation_id) param: vec3<u32>) {
    global = param;
    increment();
}
