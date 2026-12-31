struct Color { float4 tint; };
[[vk::binding(0, 2)]] Sampler2D picture;
[[vk::binding(0, 3)]] ConstantBuffer<Color> color;

[shader("fragment")]
float4 shade(float2 uv : TEXCOORD0) : SV_Target
{
    return picture.Sample(uv) * color.tint;
}
