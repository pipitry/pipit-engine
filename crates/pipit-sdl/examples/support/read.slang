[[vk::binding(0, 2)]] Texture2D<float4> ink;

[shader("fragment")]
float4 readInk(float2 uv : TEXCOORD0) : SV_Target
{
    return ink.Load(int3(int2(uv * 2.0), 0));
}
