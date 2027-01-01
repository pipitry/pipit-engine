[[vk::binding(0, 0)]] Sampler2D picture;
[[vk::binding(1, 0)]] Texture2D<float4> factor;
[[vk::binding(0, 1)]] [[vk::image_format("rgba8")]] RWTexture2D<float4> pixels;
[[vk::binding(1, 1)]] RWStructuredBuffer<float4> colors;
[[vk::binding(2, 1)]] RWStructuredBuffer<uint> ids;
struct Term { uint4 values; };
[[vk::binding(0, 2)]] ConstantBuffer<Term> multiplier;
[[vk::binding(1, 2)]] ConstantBuffer<Term> bias;

[shader("compute")]
[numthreads(1, 1, 1)]
void sampleGrid(uint3 id : SV_DispatchThreadID)
{
    uint i = id.x + 2 * id.y + 4 * id.z;
    float4 c = picture.SampleLevel(float2(1.25, 0.5), 0) * factor.Load(int3(0, 0, 0));
    pixels[uint2(id.x, id.y + 2 * id.z)] = c;
    colors[i] = c;
    ids[i] = multiplier.values.x * i + bias.values.x;
}
