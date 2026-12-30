[[vk::binding(0, 1)]] [[vk::image_format("rgba8")]] RWTexture2D<float4> color;
[[vk::binding(1, 1)]] [[vk::image_format("r8")]] RWTexture2D<float> mask;

[shader("compute")]
[numthreads(1, 1, 1)]
void typed(uint3 id : SV_DispatchThreadID)
{
    color[id.xy] = float4(1, 0, 0, 1);
    mask[id.xy] = 1;
}
