[[vk::binding(0, 1)]] RWStructuredBuffer<uint> outputData;
[shader("compute")]
[numthreads(1, 1, 1)]
void sequence(uint3 id: SV_DispatchThreadID) {
    outputData[id.x] = 0x12340000u + id.x;
}
