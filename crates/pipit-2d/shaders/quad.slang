#include "common.slang"

[[vk::binding(0, 2)]] Sampler2D<float4> atlas;

float rounded_coverage(float2 local, float4 shape) {
    float r = min(shape.z, min(shape.x, shape.y));
    if (r == 0) return 1;
    float2 d = abs(local) - shape.xy + r;
    float distance = length(max(d, 0)) + min(max(d.x, d.y), 0) - r;
    // Use the draw's pixel footprint: Slang derivatives require SPIR-V 1.4.
    return saturate(0.5 - distance / max(shape.w, 0.00001));
}

[shader("fragment")]
float4 quad_fragment(QuadVarying i) : SV_Target {
    uint source = i.outputMode.x >> 1;
    float4 texel;
    if (i.flags == 4) texel = 1;                  // solid
    else if (i.flags == 2) texel = atlas.Sample(i.uv).r; // R8 coverage
    else if (source != 0) texel = filtered_target(atlas, i.uv, source);
    else {
        texel = atlas.Sample(i.uv);
        if (i.flags != 1) texel.rgb *= texel.a;
    }
    float4 c = texel * i.color * rounded_coverage(i.local, i.shape);
    bool encode = (i.outputMode.x & 1) != 0;
    if (c.a > 0 && (encode || i.outputMode.y != 0)) {
        c.rgb /= c.a;
        if (encode) c.rgb = select(c.rgb == 1.0, 1.0, linear_to_srgb(c.rgb));
        if (i.outputMode.y == 0) c.rgb *= c.a;
    }
    return c;
}
