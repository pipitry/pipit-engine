struct Params { float4 tint; };
[[vk::binding(0, 2)]] StructuredBuffer<float4> factor;
[[vk::binding(0, 3)]] ConstantBuffer<Params> params;

[shader("fragment")]
float4 solid(float4 color : TEXCOORD0) : SV_Target
{
    return color * factor[0] * params.tint;
}
