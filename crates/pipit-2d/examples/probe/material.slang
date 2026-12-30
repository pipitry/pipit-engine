struct Camera { float4 a; float4 b; float4 c; float4 d; };
[[vk::binding(0, 1)]] ConstantBuffer<Camera> camera;
[shader("vertex")]
float4 projectMesh(float3 p : POSITION) : SV_Position {
    return camera.a*p.x + camera.b*p.y + camera.c*p.z + camera.d;
}

struct Paint {
    float4 a; float4 b; float4 c; float4 d; float4 e; float4 f; float4 g;
};
[[vk::binding(0, 3)]] ConstantBuffer<Paint> paint;
[shader("fragment")]
float4 painted() : SV_Target { return paint.a * paint.g; }
