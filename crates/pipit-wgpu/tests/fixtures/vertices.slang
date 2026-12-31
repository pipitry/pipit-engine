struct Out { float4 position:SV_Position; };
[shader("vertex")] Out streamVertex(float2 pos:POSITION, float4 offset:TEXCOORD0) { Out o; o.position=float4(pos+offset.xy,offset.z,1); return o; }
