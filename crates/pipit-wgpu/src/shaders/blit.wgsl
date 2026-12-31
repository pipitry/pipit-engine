@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;

struct Vertex { @builtin(position) position: vec4f, @location(0) uv: vec2f }

@vertex fn vertex(@builtin(vertex_index) i: u32) -> Vertex {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Vertex(vec4f(p * 2.0 - 1.0, 0.0, 1.0), vec2f(p.x, 1.0 - p.y));
}

@fragment fn direct(v: Vertex) -> @location(0) vec4f {
    return textureSampleLevel(source, linear_sampler, v.uv, 0.0);
}

// The source already contains display bytes. Undo only the RGB transfer
// function when the attachment will apply it again. Alpha stays linear.
fn srgb_to_linear(rgb: vec3f) -> vec3f {
    return select(pow((rgb + 0.055) / 1.055, vec3f(2.4)), rgb / 12.92, rgb <= vec3f(0.04045));
}

@fragment fn srgb(v: Vertex) -> @location(0) vec4f {
    let color = textureSampleLevel(source, linear_sampler, v.uv, 0.0);
    return vec4f(srgb_to_linear(color.rgb), color.a);
}
