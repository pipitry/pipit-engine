struct Params { float4 values; };
[[vk::binding(0, 0)]] StructuredBuffer<float4> palette;
[[vk::binding(0, 1)]] ConstantBuffer<Params> params;

[shader("vertex")]
float4 panels(uint id : SV_VulkanVertexID, uint instance : SV_VulkanInstanceID,
              out float4 color : TEXCOORD0) : SV_Position
{
    float x = (id == 1 || id == 2 || id == 4) ? 1.0 : 0.0;
    float y = (id == 2 || id >= 4) ? 1.0 : -1.0;
    color = palette[instance + uint(params.values.y)];
    return float4((x + instance) * params.values.z - 1.0, y, params.values.x, 1);
}
