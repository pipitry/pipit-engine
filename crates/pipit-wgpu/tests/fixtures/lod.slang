[[vk::binding(0,2)]] Sampler2D picture;
struct Params { float4 value; };
[[vk::binding(0,3)]] ConstantBuffer<Params> p;
[shader("fragment")] float4 lod(float2 uv:TEXCOORD0):SV_Target { return picture.SampleLevel(uv,p.value.x); }
