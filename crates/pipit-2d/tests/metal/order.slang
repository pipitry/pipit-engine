[[vk::binding(0, 0)]] StructuredBuffer<uint4> sourceData;
[[vk::binding(0, 1)]] RWStructuredBuffer<uint4> destData;

[shader("compute")] [numthreads(1, 1, 1)]
void initialize() { destData[0] = uint4(40, 0, 0, 0); }

[shader("compute")] [numthreads(1, 1, 1)]
void increment() { destData[0].x += 2u; }

[shader("compute")] [numthreads(1, 1, 1)]
void copyValue() { destData[0] = sourceData[0]; }
