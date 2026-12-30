// Offline only. Four dense float4 lanes per ParticleGpuInstance, stride 64.
// The host binds the blend pipeline and one straight-alpha RGBA8 atlas per run.
struct ParticleGpuInstance
{
    float4 position_scale;
    float4 uv;
    float4 rgba;
    float4 rotation_tags; // radians, then raw uint bits: blend, texture_slot, linear
};

struct Draw
{
    float4 world_to_clip;
    float4 basis;
    float4 base;
};

[[vk::binding(0, 0)]] StructuredBuffer<ParticleGpuInstance> particles;
[[vk::binding(0, 1)]] ConstantBuffer<Draw> draw;
[[vk::binding(0, 2)]] Sampler2D atlas;

struct Varyings
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    float4 rgba : TEXCOORD1;
    nointerpolation uint is_linear : TEXCOORD2;
};

// Triangle list; both built-in IDs start at zero, including for later batches.
[shader("vertex")]
Varyings particle_vertex(uint vertex : SV_VulkanVertexID, uint instance : SV_VulkanInstanceID)
{
    ParticleGpuInstance p = particles[uint(draw.base.x) + instance];
    float2 corner = float2((vertex == 1 || vertex == 2 || vertex == 4) ? 1 : 0,
                           (vertex == 2 || vertex == 4 || vertex == 5) ? 1 : 0);
    float2 local = (corner - 0.5) * p.position_scale.zw;
    float angle = p.rotation_tags.x;
    float2 rotated = cos(angle) * local + sin(angle) * float2(-local.y, local.x);
    float2 offset = draw.basis.xy * rotated.x + draw.basis.zw * rotated.y;
    float2 world = p.position_scale.xy + offset * float2(1, -1);
    Varyings o;
    o.position = float4(world * draw.world_to_clip.xy + draw.world_to_clip.zw, 0, 1);
    o.uv = lerp(p.uv.xy, p.uv.zw, corner);
    o.rgba = p.rgba;
    o.is_linear = asuint(p.rotation_tags.w);
    return o;
}

float3 to_linear(float3 x)
{
    return select(x <= 0.04045, x / 12.92, pow((x + 0.055) / 1.055, 2.4));
}

[shader("fragment")]
float4 particle_fragment(Varyings i) : SV_Target
{
    float4 texel = atlas.Sample(i.uv);
    float alpha = texel.a * i.rgba.a;
    if (alpha == 0) return 0;
    // Convert in straight space for sRGB authoring. Do not premultiply twice.
    if (i.is_linear != 0)
        return float4(to_linear(texel.rgb) * i.rgba.rgb * texel.a, alpha);
    return float4(to_linear(texel.rgb * (i.rgba.rgb / i.rgba.a)) * alpha, alpha);
}
