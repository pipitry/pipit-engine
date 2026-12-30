// Named SDL textures accept only whole-image transfers. Unpack a tightly
// packed dirty rectangle into an R8 attachment, retaining all other texels.
struct Patch { uint4 rect; };
[[vk::binding(0, 2)]] StructuredBuffer<uint> packedRows;
[[vk::binding(0, 3)]] ConstantBuffer<Patch> patchInfo;

[shader("vertex")]
float4 patchVertex(uint id : SV_VulkanVertexID) : SV_Position {
    float2 unit = float2((id << 1) & 2, id & 2);
    return float4(unit * float2(2,-2) + float2(-1,1), 0, 1);
}

[shader("fragment")]
float4 patchFragment(float4 position : SV_Position) : SV_Target {
    uint2 p = uint2(position.xy) - patchInfo.rect.xy;
    if (any(p >= patchInfo.rect.zw)) discard;
    uint offset = p.y * patchInfo.rect.z + p.x;
    uint word = packedRows[offset >> 2];
    return float4(float((word >> (8 * (offset & 3))) & 255) / 255, 0, 0, 1);
}
