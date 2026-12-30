#include "common.slang"

[[vk::binding(0, 2)]] Sampler2D<float4> screen;
[[vk::binding(0, 3)]] ConstantBuffer<PresentUniform> settings;

[shader("vertex")]
float4 fullscreen(uint id : SV_VulkanVertexID) : SV_Position {
    float2 corner = float2((id << 1) & 2, id & 2);
    return float4(2 * corner - 1, 0, 1);
}

// Full target, one texel per output pixel. Hardware sRGB needs no encoding.
[shader("fragment")]
float4 present(float4 pixel : SV_Position) : SV_Target {
    static_assert(sizeof(PresentUniform) == 16, "presentation uniform size mismatch");
    float4 c = screen.Load(int3(int2(pixel.xy), 0));
    float4 grade = settings.grade;
    if (grade.x > 0) {
        uint width, height;
        screen.GetDimensions(width, height);
        float radius = length(pixel.xy / float2(width, height) - 0.5);
        float light = grade.y - grade.z * smoothstep(0.2, 0.72, radius);
        float gray = dot(c.rgb, float3(0.299, 0.587, 0.114));
        c.rgb = lerp(c.rgb, gray * light, saturate(grade.x));
    }
    if (grade.w > 0) c.rgb = linear_to_srgb(c.rgb);
    return c;
}

// A UNORM pass blended in encoded space. Metal does not allow a direct
// copy to a different pixel format. Invert the sRGB attachment's encoding.
[shader("fragment")]
float4 storeEncoded(float4 pixel : SV_Position) : SV_Target {
    float4 c = screen.Load(int3(int2(pixel.xy), 0));
    c.rgb = srgb_to_linear(c.rgb);
    return c;
}
