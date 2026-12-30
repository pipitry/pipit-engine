// Tightly packed float2 + float2, with scale and translation in slot zero.
[[vk::binding(0, 0)]] StructuredBuffer<float4> transforms;

[shader("vertex")]
float4 transform(float2 position : POSITION, float2 tex : TEXCOORD0,
                 uint instance : SV_VulkanInstanceID, out float2 uv : TEXCOORD0) : SV_Position
{
    uv = tex;
    float4 t = transforms[instance];
    return float4(position * t.xy + t.zw, 0, 1);
}
