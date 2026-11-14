// Liquid Glass-inspired screen-space material; not Apple's private shader.
// Same 64-byte Uniforms layout, t0/s0 bindings, and vs/ps entry points as input.
// box.xy = center in pixels; box.zw = HALF extents in pixels.
// size = canvas/backdrop texture size. Radii are already in pixels.
// scale = physical pixels per UI unit. frost/dark/tagAlpha are in [0, 1].
//
// Output is PREMULTIPLIED alpha. Tahoe writes it directly to its composition
// swapchain with D3D blending disabled; DirectComposition performs composition.
// Keep the existing blend state and linear clamp sampler in src/gfx.rs.
// desk contains the captured background BEFORE this glass is drawn.
// Start with frost = 0.10 for clear glass, or 0.65 for a softer regular look.
//
// Tahoe generates six backdrop mip levels in Lens::load(), so mip sampling
// is enabled here. Set USE_MIPS = 0 if porting to a host without valid mips.
// Both slabs sample desk: overlapping slabs are composited, not ray-traced
// through each other. Truly stacked glass needs an intermediate background pass.
// Interactive deformation/light motion must be driven by the host; this buffer
// contains no pointer, velocity, time, or device-orientation inputs.
// Optical constants below are artistic choices, not recovered Apple values.
// Public material reference: https://developer.apple.com/videos/play/wwdc2025/219/

#ifndef GLASS_USE_MIPS
#define GLASS_USE_MIPS 1
#endif

#ifndef GLASS_BLUR_PAIRS
#define GLASS_BLUR_PAIRS 8  // 8 symmetric pairs = 16 taps per blur
#endif

static const float GLASS_IOR        = 1.46;
static const float GLASS_REFRACTION = 1.0;
static const float GLASS_DISPERSION = 0.015;
static const float GLASS_HIGHLIGHT  = 0.80;

cbuffer Uniforms : register(b0) {
    float2 size;
    float scale;
    float dark;
    float4 pill;
    float4 tag;
    float pillRadius;
    float tagRadius;
    float tagAlpha;
    float frost;
};

Texture2D desk : register(t0);
SamplerState smp : register(s0);

float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 corner = float2((id << 1) & 2, id & 2);
    return float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
}

float sdf(float2 p, float2 extent, float radius) {
    float2 q = abs(p) - extent + radius;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius;
}

// Analytic outward normal. No finite differences or normalize(0).
float2 sdfNormal(float2 p, float2 extent, float radius) {
    float2 q = abs(p) - extent + radius;
    float2 v = max(q, 0.0);
    float v2 = dot(v, v);
    float2 s = float2(p.x >= 0.0 ? 1.0 : -1.0,
                      p.y >= 0.0 ? 1.0 : -1.0);
    if (v2 > 1e-10)
        return s * v * rsqrt(max(v2, 1e-10));
    return q.x > q.y ? float2(s.x, 0.0) : float2(0.0, s.y);
}

float3 background(float2 pixel, float lod) {
    float2 dimensions = max(size, float2(1.0, 1.0));
    float2 uv = clamp(pixel / dimensions,
                      0.5 / dimensions, 1.0 - 0.5 / dimensions);
    return desk.SampleLevel(smp, uv, lod).rgb;
}

float3 dispersedSample(float2 pixel, float2 split, float lod) {
    float3 c = background(pixel, lod);
    // Skip the extra channel reads in the flat center of the glass.
    [branch] if (dot(split, split) > 0.0025) {
        c.r = background(pixel + split, lod).r;
        c.b = background(pixel - split, lod).b;
    }
    return c;
}

float3 glassBlur(float2 pixel, float2 split, float radius, float maxMip) {
    float lod = min(log2(max(radius * 0.35, 1.0)), maxMip);
    float3 sum = 0.0;
    float weightSum = 0.0;

    // Paired disk samples keep the blur centered. The weights soften its edge.
    [unroll] for (int i = 0; i < GLASS_BLUR_PAIRS; ++i) {
        float u = (i + 0.5) / float(GLASS_BLUR_PAIRS);
        float a = i * 2.39996323;
        float2 offset = float2(cos(a), sin(a)) * sqrt(u) * radius;
        float w = exp2(-2.0 * u);
        sum += (dispersedSample(pixel + offset, split, lod) +
                dispersedSample(pixel - offset, split, lod)) * w;
        weightSum += 2.0 * w;
    }
    return sum / max(weightSum, 1e-5);
}

float shadowLobe(float distance, float softness) {
    float x = max(distance, 0.0) / max(softness, 0.001);
    return exp2(-1.442695 * x * x);
}

float4 slab(float2 at, float4 box, float radius, float depth,
            float spread, float wash, float maxMip) {
    // These conditions depend on uniforms, so they don't split pixel quads.
    if (min(box.z, box.w) <= 0.0)
        return float4(0.0, 0.0, 0.0, 0.0);

    float px = max(scale, 0.001);
    float mode = saturate(dark);
    float f = saturate(wash);
    float2 p = at - box.xy;
    radius = clamp(radius, 0.0, min(box.z, box.w));

    float d = sdf(p, box.zw, radius);
    // Evaluate derivatives BEFORE the spatial early return below.
    float aa = max(fwidth(d), 1.0);
    float coverage = 1.0 - smoothstep(-0.5 * aa, 0.5 * aa, d);

    float ds = sdf(p - float2(0.0, 4.0 * px), box.zw, radius);
    float dc = sdf(p - float2(0.0, 1.0 * px), box.zw, radius);
    float softShadow = 0.13 * shadowLobe(ds, 9.0 * px);
    float contactShadow = 0.07 * shadowLobe(dc, 2.0 * px);
    float shade = 1.0 - (1.0 - softShadow) * (1.0 - contactShadow);

    [branch] if (coverage <= 0.0)
        return float4(0.0, 0.0, 0.0, shade);

    float2 n = sdfNormal(p, box.zw, radius);
    float inset = max(-d, 0.0);
    // Keep bending outside the corner medial axes; tight radii need a
    // narrower bevel to avoid diagonal changes in the SDF normal.
    float band = min(depth, min(box.z, box.w) * 0.85);
    band = max(min(band, max(radius, 0.5 * px)), 0.001);
    float rim = 1.0 - smoothstep(0.0, band, inset);

    // A rounded bevel becomes a 3D surface normal. Cap its slope just before
    // the vertical tangent to avoid the original sqrt singularity at the edge.
    float lateral = 0.97 * rim;
    float nz = sqrt(max(1.0 - lateral * lateral, 1e-4));
    float3 surfaceNormal = float3(n * lateral, nz);
    float3 ray = refract(float3(0.0, 0.0, -1.0), surfaceNormal,
                         1.0 / GLASS_IOR);

    // An artistic optical path length, not a full solid-glass ray tracer.
    // The inward sampling offset gives the convex/magnifying appearance.
    float2 bend = ray.xy / max(-ray.z, 0.1) * (band * 1.65);
    bend *= GLASS_REFRACTION;
    float2 zoom = -p * (0.008 * (1.0 - rim * rim));
    float2 split = bend * (GLASS_DISPERSION * rim * rim);
    float blurRadius = max(0.35 * px, spread * (1.0 - 0.70 * rim * rim));
    float3 seen = glassBlur(at + zoom + bend, split, blurRadius, maxMip);

    float luma = dot(seen, float3(0.2126, 0.7152, 0.0722));
    seen = max(lerp(float3(luma, luma, luma), seen, lerp(1.06, 1.14, f)), 0.0);

    // Restrained tint: a clear center still shows the scene. The backdrop
    // modulates tint strength; dark remains the host's light/dark preference.
    float brightBackdrop = smoothstep(0.08, 0.75, luma);
    float tintAmount = lerp(0.025, 0.30, f);
    tintAmount *= lerp(1.15, 0.85, brightBackdrop);
    float3 tint = lerp(float3(0.97, 0.98, 1.0),
                       float3(0.025, 0.028, 0.035), mode);
    seen = lerp(seen, tint, tintAmount);

    // Directional highlights, with a weaker reflection on the opposite edge.
    float2 light = normalize(float2(-0.55, -0.83));
    float facing = dot(n, light);
    float key = pow(saturate(facing), 4.0);
    float fill = pow(saturate(-facing), 5.0);
    float fresnel = 0.035 + 0.965 * pow(1.0 - nz, 5.0);
    float hairline = exp2(-inset / max(0.65 * px, 0.5 * aa));

    // Sample nearby scene color for a subtle environment-color suggestion.
    float reflectionLod = min(log2(max(4.0 * px, 1.0)), maxMip);
    float3 reflection = background(at + n * (8.0 * px), reflectionLod);
    seen = lerp(seen, reflection, fresnel * rim * 0.12);

    // A slight inner dark edge keeps the material visible on a white backdrop.
    float innerShade = exp2(-inset / max(1.8 * px, 0.001));
    seen *= 1.0 - innerShade * (0.018 + 0.045 * fill) *
                  lerp(0.55, 1.0, brightBackdrop);

    float specular = hairline * (0.10 + 0.58 * key + 0.24 * fill);
    specular += fresnel * rim * rim * (0.10 + 0.25 * key);

    // Restrained displaced light band, strongest opposite the key light.
    float causticX = (inset - 0.24 * band) / max(0.16 * band, 0.5 * aa);
    specular += exp2(-causticX * causticX) * fill * 0.055;
    float highlight = saturate(specular * GLASS_HIGHLIGHT);
    seen = lerp(saturate(seen), float3(1.0, 1.0, 1.0), highlight);

    // Source-over of covered glass onto its black shadow, in premultiplied form.
    return float4(seen * coverage, coverage + (1.0 - coverage) * shade);
}

float4 ps(float4 at : SV_Position) : SV_Target {
    float px = max(scale, 0.001);
    float f = saturate(frost);
    float maxMip = 0.0;
#if GLASS_USE_MIPS
    uint texWidth, texHeight, mipCount;
    desk.GetDimensions(0, texWidth, texHeight, mipCount);
    maxMip = float(max(mipCount, 1u) - 1u);
#endif

    float4 body = slab(at.xy, pill, pillRadius, 22.0 * px,
                       lerp(1.8, 18.0, f) * px, f, maxMip);
    float4 label = float4(0.0, 0.0, 0.0, 0.0);
    [branch] if (tagAlpha > 0.0) {
        label = slab(at.xy, tag, tagRadius, 9.0 * px,
                      1.4 * px, 0.0, maxMip) * saturate(tagAlpha);
    }
    return label + body * (1.0 - label.a);
}
