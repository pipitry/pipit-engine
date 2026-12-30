// Birth data is immutable between emissions. Neither buffer contains a current pose.
struct ParticleSeed {
    float4 origin_velocity;
    float4 acceleration_life;
    float4 dimensions_rotation;
    float4 color;
    float4 basis;
    float4 anchor_minimum;
};
struct Params {
    float4 time_space;
    float4 anchor_fade;
    float4 stretch;
    uint4 curve_counts;
    float4 emitter_origin;
    float4 world_to_clip;
};
[[vk::binding(0, 0)]] StructuredBuffer<ParticleSeed> seeds;
[[vk::binding(1, 0)]] StructuredBuffer<float4> curves;
[[vk::binding(0, 1)]] ConstantBuffer<Params> params;
[[vk::binding(0, 2)]] Sampler2D<float4> atlas;

struct Varyings {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    float4 color : TEXCOORD1;
    nointerpolation uint3 flags : TEXCOORD2; // linear author, multiply, encoded output
};

float4 sampleCurve(uint base, uint count, float progress) {
    float pos = progress * float(count - 1);
    uint i = min(uint(pos), count - 2);
    return lerp(curves[base + i], curves[base + i + 1], pos - float(i));
}

float2 transformVector(float4 basis, float2 v) {
    return basis.xy * v.x + basis.zw * v.y;
}

[shader("vertex")]
Varyings ballistic_vertex(uint vertex : SV_VulkanVertexID, uint instance : SV_VulkanInstanceID) {
    static_assert(sizeof(ParticleSeed) == 96 && sizeof(Params) == 96, "ballistic ABI");
    ParticleSeed p = seeds[instance];
    Varyings o;
    o.flags = uint3(uint(params.time_space.w), params.curve_counts.zw);
    o.position = float4(0, 0, 2, 1);
    o.uv = 0;
    o.color = 0;
    float age = params.time_space.x - p.acceleration_life.z;
    float lifetime = p.acceleration_life.w;
    if (lifetime <= 0 || age < 0 || age >= lifetime) return o;

    float progress = saturate(age / lifetime);
    uint scales = params.curve_counts.x;
    float scale = sampleCurve(0, scales, progress).x;
    o.color = p.color * sampleCurve(scales, params.curve_counts.y, progress);
    if (params.anchor_fade.z > 0) o.color.a *= smoothstep(0, params.anchor_fade.z, progress);
    if (params.anchor_fade.w < 1) o.color.a *= 1 - smoothstep(params.anchor_fade.w, 1, progress);

    float2 size = max(p.dimensions_rotation.xy * scale, p.anchor_minimum.zw);
    float angle = p.dimensions_rotation.z + p.dimensions_rotation.w * age;
    float2 velocity = p.origin_velocity.zw + p.acceleration_life.xy * age;
    float speed = length(velocity);
    if (params.stretch.z > 1 && speed >= params.stretch.x && speed > 0.01) {
        size.y *= clamp(1 + (speed - params.stretch.x) * params.stretch.y, 1, params.stretch.z);
        angle = atan2(velocity.y, velocity.x) + 1.5707963267948966;
    }
    o.uv = float2((vertex == 1 || vertex == 2 || vertex == 4) ? 1 : 0,
                  (vertex == 2 || vertex >= 4) ? 1 : 0);
    float2 corner = (o.uv - 0.5) * size;
    float2 rotated = cos(angle) * corner + sin(angle) * float2(-corner.y, corner.x);
    float2 offset = transformVector(p.basis, rotated);
    float2 center = p.origin_velocity.xy + p.origin_velocity.zw * age
                  + 0.5 * p.acceleration_life.xy * age * age;
    float2 anchor = p.anchor_minimum.xy;
    if (params.time_space.z > 0) {
        center = transformVector(p.basis, center) + params.emitter_origin.xy;
        anchor = params.anchor_fade.xy;
    }
    float2 world = anchor + (center + offset) * float2(1, -1) / params.time_space.y;
    o.position = float4(world * params.world_to_clip.xy + params.world_to_clip.zw, 0, 1);
    return o;
}

float3 toLinear(float3 c) {
    return select(c <= 0.04045, c / 12.92, pow((c + 0.055) / 1.055, 2.4));
}

[shader("fragment")]
float4 ballistic_fragment(Varyings i) : SV_Target {
    // Native atlases are straight sRGBA in UNORM, without hardware decode.
    float4 texel = atlas.Sample(i.uv);
    float alpha = texel.a * i.color.a;
    bool multiply = i.flags.y != 0;
    if (!multiply && alpha < 0.00001) discard;
    float3 c = i.flags.x != 0 ? toLinear(texel.rgb) * i.color.rgb : toLinear(texel.rgb * i.color.rgb);
    if (i.flags.z != 0) c = select(c <= 0.0031308, c * 12.92, 1.055 * pow(c, 1.0 / 2.4) - 0.055);
    return float4(multiply ? c : c * alpha, alpha);
}
