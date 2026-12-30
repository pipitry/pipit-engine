[shader("vertex")]
float4 labeled(float2 pos : POSITION, uint label : TEXCOORD0, out float2 uv : TEXCOORD1) : SV_Position
{
    uv = float2(label == 0 ? 1.25 : -0.25, 0.5);
    return float4(pos.x + float(label) - 1.0, pos.y, 0, 1);
}
