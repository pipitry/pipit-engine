struct Params { float4 color; };
[[vk::binding(0, 3)]] ConstantBuffer<Params> p;
[shader("fragment")] float4 constant() : SV_Target { return p.color; }
