#include "common.slang"

[[vk::binding(0, 0)]] StructuredBuffer<QuadInstance> instances;
[[vk::binding(0, 1)]] ConstantBuffer<QuadUniform> camera;

// Triangle list, six vertices per instance. No vertex or index buffer.
[shader("vertex")]
QuadVarying quad_vertex(uint id : SV_VulkanVertexID, uint index : SV_VulkanInstanceID) {
    static_assert(sizeof(QuadInstance) == 80, "quad storage stride mismatch");
    static_assert(sizeof(QuadUniform) == 80, "quad uniform size mismatch");
    QuadInstance q = instances[asuint(camera.draw.x) + index];
    float2 unit = float2((id == 2 || id == 3 || id == 5) ? 1 : 0, (id == 1 || id >= 4) ? 1 : 0);
    float2 size = q.position_size.zw;
    float2 p = (unit - q.anchor_rotation_radius.xy) * size * float2(1, -1);
    float angle = q.anchor_rotation_radius.z;
    float2 world = q.position_size.xy + cos(angle) * p + sin(angle) * float2(-p.y, p.x);

    QuadVarying o;
    o.position = camera.column0 * world.x + camera.column1 * world.y + camera.column3;
    o.uv = lerp(q.uv.xy, q.uv.zw, unit);
    o.local = (unit - 0.5) * size;
    o.color = q.color;
    o.shape = float4(0.5 * size, q.anchor_rotation_radius.w, camera.draw.y);
    o.flags = asuint(q.material.y);
    o.outputMode = asuint(camera.draw.zw);
    return o;
}
