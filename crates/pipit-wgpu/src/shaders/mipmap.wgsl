@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
struct Vertex { @builtin(position) position: vec4f, @location(0) uv: vec2f }
@vertex fn vertex(@builtin(vertex_index) i: u32) -> Vertex {
 let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
 return Vertex(vec4f(p * 2.0 - 1.0, 0.0, 1.0), p * vec2f(1.0, -1.0) + vec2f(0.0, 1.0));
}
@fragment fn fragment(v: Vertex) -> @location(0) vec4f {
 return textureSampleLevel(source, linear_sampler, v.uv, 0.0);
}
