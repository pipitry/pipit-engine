// Portable storage and uniform ABI: only contiguous float4 lanes. The host
// binds material.x (texture slot) on the CPU, not via descriptor indexing.
struct QuadInstance {
    float4 position_size;
    float4 anchor_rotation_radius;
    float4 uv;
    float4 color;
    float4 material;
};

struct QuadUniform {
    float4 column0;
    float4 column1;
    float4 column2;
    float4 column3;
    float4 draw;
};

struct PresentUniform {
    float4 grade;
};

struct QuadVarying {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    float2 local : TEXCOORD1;
    float4 color : TEXCOORD2;
    nointerpolation float4 shape : TEXCOORD3;
    nointerpolation uint flags : TEXCOORD4;
    nointerpolation uint2 outputMode : TEXCOORD5;
};

float3 linear_to_srgb(float3 rgb) {
    return select(rgb <= 0.0031308, 12.92 * rgb,
                  1.055 * pow(max(rgb, 0), 1.0 / 2.4) - 0.055);
}

float3 srgb_to_linear(float3 c) {
    return select(c <= 0.04045, c / 12.92, pow((c + 0.055) / 1.055, 2.4));
}

// ImageSample wire values. Ordinary textures (0) belong to the material.
static const uint LINEAR_PMA = 1;
static const uint SRGB_PMA_DECODED = 2;

// Convert each encoded-premultiplied tap before filtering. Hardware sRGB
// decode operates on the product, not the straight color, so undo it first.
float4 target_tap(Sampler2D<float4> atlas, int2 p, uint source) {
    float4 t = atlas.Load(int3(p, 0));
    if (t.a == 0) return 0;
    float3 encoded = source == SRGB_PMA_DECODED ? linear_to_srgb(t.rgb) : t.rgb;
    float3 c = saturate(encoded / t.a);
    return float4(t.a * srgb_to_linear(c), t.a);
}

// All camera samples enter filtering as linear PMA. LINEAR already has
// that representation after hardware decode, so a single sample suffices.
float4 filtered_target(Sampler2D<float4> atlas, float2 uv, uint source) {
    if (source == LINEAR_PMA) return atlas.SampleLevel(uv, 0);
    uint width, height;
    atlas.GetDimensions(width, height);
    int2 size = int2(width, height);
    float2 p = clamp(uv * size - 0.5, 0.0, float2(size - 1));
    int2 lo = int2(floor(p));
    int2 hi = min(lo + 1, size - 1);
    float2 w = p - lo;
    float4 top = lerp(target_tap(atlas, lo, source), target_tap(atlas, int2(hi.x, lo.y), source), w.x);
    float4 bottom = lerp(target_tap(atlas, int2(lo.x, hi.y), source), target_tap(atlas, hi, source), w.x);
    return lerp(top, bottom, w.y);
}
