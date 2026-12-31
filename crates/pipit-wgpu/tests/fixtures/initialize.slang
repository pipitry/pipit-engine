[[vk::binding(0,1)]] RWStructuredBuffer<uint> dest;
[shader("compute")] [numthreads(1,1,1)] void initialize(uint3 id:SV_DispatchThreadID) { dest[id.x]=44; }
