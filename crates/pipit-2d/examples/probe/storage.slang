struct Record { float4 a; float4 b; float4 c; float4 d; float4 e; };
[[vk::binding(0, 0)]] StructuredBuffer<Record> records;
[shader("vertex")]
float4 shadeVertex(uint id: SV_VulkanVertexID, out float4 color:TEXCOORD0) : SV_Position {
    color = records[1].e;
    float2 p = float2((id << 1) & 2, id & 2);
    return float4(2*p - 1,0,1);
}
struct Style {float4 a; float4 b;};
[[vk::binding(0, 2)]] Sampler2D<float4> first;
[[vk::binding(1, 2)]] Sampler2D<float4> second;
[[vk::binding(2, 2)]] StructuredBuffer<float4> palette;
[[vk::binding(0, 3)]] ConstantBuffer<Style> style;
[shader("fragment")]
float4 shadePixel(float4 color:TEXCOORD0) : SV_Target {
    float2 uv = float2(0.5,0.5);
    return color * style.b * palette[31] * first.Sample(uv) * second.Sample(uv);
}
