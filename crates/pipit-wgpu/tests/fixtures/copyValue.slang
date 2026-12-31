[[vk::binding(0,0)]] StructuredBuffer<uint> src;
[[vk::binding(0,1)]] RWStructuredBuffer<uint> dest;
[shader("compute")] [numthreads(1,1,1)] void copyValue(uint3 id:SV_DispatchThreadID) { dest[id.x]=src[id.x]; }
