struct Record { float4 value; uint4 tags; };
struct Range { uint first; uint count; uint mask; uint outputBase; };

[[vk::binding(0, 0)]] StructuredBuffer<uint> indices;
[[vk::binding(1, 0)]] StructuredBuffer<Record> records;
[[vk::binding(0, 1)]] RWStructuredBuffer<float4> outputValues;
[[vk::binding(0, 2)]] ConstantBuffer<Range> limits;

[shader("compute")]
[numthreads(8, 4, 1)]
void gatherValues(uint3 id : SV_DispatchThreadID)
{
    uint i = id.x + id.y * 8;
    if (i >= limits.count) return;
    Record r = records[indices[limits.first + i]];
    outputValues[limits.outputBase + i] = r.value * float(r.tags.x & limits.mask);
}
