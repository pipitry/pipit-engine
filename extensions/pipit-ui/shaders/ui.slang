// Exactly the ten lanes of frame::UiInstance. Never convert the integer tags
// to floats (Metal may flush denormals). Colors are straight, encoded sRGBA.
struct UiInstance {
    float4 rect;
    float4 clipRect;
    float4 affine;
    uint4 translationKindFlags;
    float4 color;
    float4 uv;
    float4 radius;
    float4 widths;
    float4 effect;
    float4 secondary;
};
struct View { float width; float height; uint base; uint imageMode; };
[[vk::binding(0, 0)]] StructuredBuffer<UiInstance> items;
[[vk::binding(0, 1)]] ConstantBuffer<View> view;
[[vk::binding(0, 2)]] Sampler2D<float4> picture;
[[vk::binding(1, 2)]] Sampler2D<float4> glyphs;

struct Varying {
    float4 position : SV_Position;
    float2 local : TEXCOORD0;
    float2 world : TEXCOORD1;
    nointerpolation float2 size : TEXCOORD2;
    nointerpolation uint3 tags : TEXCOORD3;
    nointerpolation float4 clipRect : TEXCOORD4;
    nointerpolation float4 color : TEXCOORD5;
    nointerpolation float4 uv : TEXCOORD6;
    nointerpolation float4 radius : TEXCOORD7;
    nointerpolation float4 widths : TEXCOORD8;
    nointerpolation float4 effect : TEXCOORD9;
    nointerpolation float4 secondary : TEXCOORD10;
};

[shader("vertex")]
Varying uiVertex(uint id : SV_VulkanVertexID, uint index : SV_VulkanInstanceID) {
    static_assert(sizeof(UiInstance) == 160 && sizeof(View) == 16, "UI ABI");
    UiInstance q = items[view.base + index];
    float2 unit = float2((id == 1 || id == 2 || id == 4) ? 1 : 0, (id == 2 || id >= 4) ? 1 : 0);
    Varying o;
    o.tags = uint3(q.translationKindFlags.zw, view.imageMode);
    o.size = q.rect.zw;
    o.local = (unit - 0.5) * o.size;
    if (o.tags.x == 2 && o.tags.y == 0)
        o.local += q.effect.xy + (unit * 2 - 1) * (q.effect.w + q.effect.z);
    if (o.tags.x == 5) o.local += (unit * 2 - 1) * q.effect.x;
    float2 p = q.rect.xy + o.size * 0.5 + o.local;
    if (o.tags.x == 4) p = q.rect.xy + unit * o.size;
    o.world = q.affine.xy * p.x + q.affine.zw * p.y + asfloat(q.translationKindFlags.xy);
    o.position = float4(o.world / float2(view.width, view.height) * float2(2,-2) + float2(-1,1), 0, 1);
    o.clipRect = q.clipRect;
    o.color = q.color;
    o.uv = q.uv;
    o.radius = q.radius;
    o.widths = q.widths;
    o.effect = q.effect;
    o.secondary = q.secondary;
    return o;
}

float rounded(float2 p, float2 extent, float4 radii) {
    float2 pair = p.y < 0 ? radii.xy : radii.wz;
    float r = clamp(p.x < 0 ? pair.x : pair.y, 0, min(extent.x, extent.y));
    float2 d = abs(p) - extent + r;
    return length(max(d, 0)) + min(max(d.x, d.y), 0) - r;
}

float coverage(float d) {
    // Slang's built-in fwidth can raise SPIR-V to 1.4; PSHD requires 1.3.
    float w = spirv_asm { result:$$float = OpFwidth $d; };
    return saturate(0.5 - d / max(w, 0.00001));
}

float boxCoverage(float2 p, float2 extent, float4 radii) {
    // The Euclidean distance has a derivative discontinuity just outside a
    // square corner. Use separable coverage for pixel-aligned sharp borders.
    if (all(radii <= 0))
        return coverage(abs(p.x) - extent.x) * coverage(abs(p.y) - extent.y);
    return coverage(rounded(p, extent, radii));
}

// A shared slice cut is rasterized exactly once by the triangle fill rule.
// Only the image silhouette, never that cut, attenuates tinted alpha.
float imageCoverage(float2 p, float2 extent, uint edges) {
    float a = 1;
    if (edges & 1) a *= coverage(-p.x - extent.x);
    if (edges & 2) a *= coverage( p.x - extent.x);
    if (edges & 4) a *= coverage(-p.y - extent.y);
    if (edges & 8) a *= coverage( p.y - extent.y);
    return a;
}

float border(Varying i, float outer) {
    float4 b = i.widths; // top, right, bottom, left
    float2 halfSize = i.size * 0.5;
    float2 extent = halfSize - (b.wz + b.yx) * 0.5;
    float2 p = i.local - (b.wx - b.yz) * 0.5;
    float4 radii = i.radius - max(b, b.wxyz);
    float inner = boxCoverage(p, max(extent, 0), radii);
    if (i.tags.y != 0) {
        // Disjoint weighted miters, including ties on the pixel diagonal.
        float2 lo = halfSize + i.local, hi = halfSize - i.local;
        float4 d = float4(lo.y,hi.x,hi.y,lo.x) / max(b, 0.00001);
        d = select(b > 0, d, float4(1e20));
        float m = min(min(d.x,d.y), min(d.z,d.w));
        uint side = d.x == m ? 1 : d.y == m ? 2 : d.z == m ? 3 : 4;
        if (i.tags.y != side) return 0;
    }
    return any(extent <= 0) ? outer : saturate(outer - inner);
}

float shadow(Varying i, float outer) {
    bool inset = i.tags.y != 0;
    float spread = inset ? -i.effect.w : i.effect.w;
    float2 extent = i.size * 0.5 + spread;
    float d = rounded(i.local - i.effect.xy, max(extent, 0), i.radius + spread);
    float a = i.effect.z > 0 ? 1 - smoothstep(-i.effect.z, i.effect.z, d) : coverage(d);
    if (any(extent <= 0)) a = 0;
    return inset ? outer * (1 - a) : (1 - outer) * a;
}

float2 safeUV(float2 unit, float4 uv, float2 texels) {
    float2 margin = min(0.5 / texels, (uv.zw - uv.xy) * 0.5);
    return clamp(lerp(uv.xy, uv.zw, unit), uv.xy + margin, uv.zw - margin);
}

float ink(float2 unit, float4 uv, float2 texels) {
    if (any(unit < 0) || any(unit >= 1)) return 0;
    return glyphs.SampleLevel(safeUV(unit, uv, texels), 0).r;
}

float glyph(Varying i, float2 unit) {
    uint w, h;
    glyphs.GetDimensions(w,h);
    float2 size = float2(w,h);
    if (i.effect.x <= 0) return ink(unit, i.uv, size);
    float a = 0;
    for (int y = -1; y <= 1; ++y)
        for (int x = -1; x <= 1; ++x) {
            float2 delta = float2(x,y) * i.effect.x / max(i.size, 0.00001);
            a += (x == 0 ? 2 : 1) * (y == 0 ? 2 : 1) * ink(unit + delta, i.uv, size);
        }
    return a / 16;
}

float3 toLinear(float3 c) {
    return select(c <= 0.04045, c / 12.92, pow((c + 0.055) / 1.055, 2.4));
}

float3 toSrgb(float3 c) {
    return select(c <= 0.0031308, 12.92 * c, 1.055 * pow(c, 1.0 / 2.4) - 0.055);
}

// A host with render-target images can supply a sampler returning straight
// sRGBA. Standalone UI images are already straight sRGBA in UNORM.
#ifndef PIPIT_UI_SAMPLE_IMAGE
#define PIPIT_UI_SAMPLE_IMAGE(tex, uv, mode) tex.SampleLevel(uv, 0)
#endif

[shader("fragment")]
float4 uiFragment(Varying i) : SV_Target {
    float4 c = i.color;
    float2 unit = i.local / max(i.size, 0.00001) + 0.5;
    float a = (i.tags.x == 4 && i.tags.y != 15)
        ? imageCoverage(i.local, i.size * 0.5, i.tags.y)
        : boxCoverage(i.local, i.size * 0.5, i.radius);
    if (i.tags.x == 1) a = border(i, a);
    if (i.tags.x == 2) a = shadow(i, a);
    if (i.tags.x == 3) {
        float2 axis = i.effect.xy;
        float t;
        if (i.tags.y == 1)
            t = saturate(length(i.local - axis) / max(i.widths.x, 0.001));
        else
            t = saturate(dot(i.local, axis) / dot(i.size, abs(axis)) + 0.5);
        if (t < i.effect.z || (t >= i.effect.w && i.effect.w < 1)) discard;
        float f = saturate((t - i.effect.z) / (i.effect.w - i.effect.z));
        c = lerp(c, i.secondary, f);
        if (i.tags.y == 1 && i.widths.y != 0)
            c.rgb = toSrgb(lerp(toLinear(i.color.rgb), toLinear(i.secondary.rgb), f));
    }
    if (i.tags.x == 4) {
        uint w,h;
        picture.GetDimensions(w,h);
        float2 uv = safeUV(unit, i.uv, float2(w,h));
        c *= PIPIT_UI_SAMPLE_IMAGE(picture, uv, i.tags.z);
    }
    if (i.tags.x == 5) a = glyph(i, unit);
    if (any(i.world < i.clipRect.xy) || any(i.world >= i.clipRect.xy + i.clipRect.zw)) discard;
    return float4(c.rgb, c.a * a);
}
