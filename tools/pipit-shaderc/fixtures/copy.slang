[[vk::binding(0, 0)]] StructuredBuffer<float4> source;
[[vk::binding(0, 1)]] RWStructuredBuffer<float4> destination;

[shader("compute")]
[numthreads(8, 1, 1)]
void copyValues(uint3 id : SV_DispatchThreadID)
{
    destination[id.x] = source[id.x];
}
