// Macify Liquid Glass.
//
// Follows Apple's description of the material (WWDC25 219, HIG "Materials"): lensing (light is
// bent and concentrated at the edges, not scattered), scattering (frost), adaptive luminosity
// (regular) or dimming (clear), highlights that follow the geometry and the light, a shadow that
// adapts to the content behind, illumination from within on touch. Larger elements are thicker
// glass: stronger lensing, softer scattering, deeper shadow. It is an approximation, not Apple's
// private shader; the optical constants are artistic choices.
//
// Built from the standalone `liquid-glass` prototype (SDF shapes, superellipse corners, merge,
// Snell-law bezel with dispersion) and the dock's slab shader (premultiplied output, per-slab
// blur, scale-aware constants).
//
// Output is PREMULTIPLIED alpha, written straight to a composition swap chain with blending off;
// DirectComposition does the final composition. `desk` is the captured background BEFORE this
// glass is drawn, with mip levels (the shader takes its blur from them).
//
// Distances in the cbuffer are physical pixels. Every tuned constant below is in UI units and
// multiplied by S (= uView.z, physical pixels per UI unit), so the look is the same at any DPI
// and dock size.

#define MAX_SHAPES 16

cbuffer Scene : register(b0) {
    float4 uView;           // xy: backdrop size px, z: S (px per UI unit), w: shape count
    float4 uLook;           // x: clarity 0 (clear) .. 1 (tinted), y: dark 0/1, z: increase contrast, w: reduce transparency
    float4 uLight;          // xy: pointer px, z: touch glow 0..1, w: light rotation (radians)
    float4 uMisc;           // x: time (s), y: merge radius (UI units), zw: unused
    float4 uA[MAX_SHAPES];  // cx, cy, half width, half height (px)
    float4 uB[MAX_SHAPES];  // kind, corner radius px (0 = automatic), opacity 0..1, variant (0 regular, 1 clear)
    float4 uC[MAX_SHAPES];  // x: frost 0..1 (explicit), y: adapt 0..1, z: scatter bias (mip levels), w: 1 = scatter like the liquid-glass prototype
};

Texture2D desk : register(t0);
SamplerState smp : register(s0);

float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 corner = float2((id << 1) & 2, id & 2);
    return float4(corner * float2(2, -2) + float2(-1, 1), 0, 1);
}

// ---------------------------------------------------------------------------------------------
// Shapes (signed distance, pixels; negative inside)
// ---------------------------------------------------------------------------------------------

// Rounded box with superellipse corners: n = 2 is a circular corner, n > 2 the continuous-
// curvature corner Apple uses.
float sdRound(float2 p, float2 b, float r, float n) {
    float2 q = abs(p) - b + r;
    float2 m = max(q, 0.0);
    float l = pow(pow(m.x, n) + pow(m.y, n), 1.0 / n);
    return l + min(max(q.x, q.y), 0.0) - r;
}

float sdStar5(float2 p, float r, float rf) {
    const float2 k1 = float2(0.809016994375, -0.587785252292);
    const float2 k2 = float2(-k1.x, k1.y);
    p.x = abs(p.x);
    p -= 2.0 * max(dot(k1, p), 0.0) * k1;
    p -= 2.0 * max(dot(k2, p), 0.0) * k2;
    p.x = abs(p.x);
    p.y -= r;
    float2 ba = rf * float2(-k1.y, k1.x) - float2(0, 1);
    float h = clamp(dot(p, ba) / dot(ba, ba), 0.0, r);
    return length(p - ba * h) * sign(p.y * ba.x - p.x * ba.y);
}

float dot2(float2 v) { return dot(v, v); }

float sdHeart(float2 p) {
    p.x = abs(p.x);
    if (p.y + p.x > 1.0)
        return sqrt(dot2(p - float2(0.25, 0.75))) - sqrt(2.0) / 4.0;
    return sqrt(min(dot2(p - float2(0.0, 1.0)), dot2(p - 0.5 * max(p.x + p.y, 0.0)))) * sign(p.x - p.y);
}

float sdHex(float2 p, float r) {
    const float3 k = float3(-0.866025404, 0.5, 0.577350269);
    p = abs(p);
    p -= 2.0 * min(dot(k.xy, p), 0.0) * k.xy;
    p -= float2(clamp(p.x, -k.z * r, k.z * r), r);
    return length(p) * sign(p.y);
}

// kinds: 0 capsule, 1 circle, 2 rounded rect, 3 squircle, 4 star, 5 heart, 6 hexagon, 7 blob, 8 ring
float shapeDistance(float2 p, int i) {
    float4 A = uA[i];
    float4 B = uB[i];
    int kind = (int)B.x;
    float2 q = p - A.xy;
    float2 hs = A.zw;
    float r = min(hs.x, hs.y);
    if (kind == 0) return sdRound(q, hs, r, 2.0);
    if (kind == 1) return length(q) - r;
    if (kind == 2) return sdRound(q, hs, B.y > 0.0 ? min(B.y, r) : r * 0.42, 4.0);
    if (kind == 3) return sdRound(q, float2(r, r), r, 4.0);
    if (kind == 4) return sdStar5(float2(q.x, -q.y), r * 0.78, 0.5) - r * 0.22;
    if (kind == 5) return sdHeart(float2(q.x, -q.y) / (2.0 * r) + float2(0, 0.56)) * 2.0 * r - r * 0.06;
    if (kind == 6) return sdHex(q, r * 0.72) - r * 0.2;
    if (kind == 7) {
        float a = atan2(q.y, q.x);
        float t = uMisc.x;
        float rr = r * (0.86 + 0.07 * sin(3.0 * a + t * 1.3) + 0.05 * sin(5.0 * a - t * 1.9) + 0.03 * sin(2.0 * a + t * 0.7));
        return length(q) - rr;
    }
    // Circular corners (n = 2): the same outline as a CSS border-radius or a Direct2D rounded rectangle, so
    // the glass and everything drawn on it or around it agree. With the radius at half the height this is a
    // true capsule, and with half the width and height a true circle (n = 4 made those squarish).
    if (kind == 9) return sdRound(q, hs, B.y > 0.0 ? min(B.y, r) : r * 0.42, 2.0);
    return abs(length(q) - r * 0.68) - r * 0.32;
}

float smoothMin(float a, float b, float k) {
    if (k <= 0.0) return min(a, b);
    float h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

// Distance to the (merged) surface only.
float sceneDistance(float2 p) {
    float d = 1e5;
    int n = (int)uView.w;
    float k = uMisc.y * uView.z;
    [loop] for (int i = 0; i < MAX_SHAPES; i++) {
        if (i >= n) break;
        d = smoothMin(d, shapeDistance(p, i), k);
    }
    return d;
}

struct Field {
    float d;        // merged distance, px
    float size;     // blended half-size of the element(s) near this pixel, UI units
    float frost;    // blended
    float bias;     // blended
    float autos;    // blended; 1 = prototype scattering
    float adapt;    // blended
    float variant;  // blended, 0 regular .. 1 clear
    float opacity;  // of the nearest shape
};

Field field(float2 p) {
    Field f;
    f.d = 1e5; f.size = 0.0; f.frost = 0.0; f.bias = 0.0; f.autos = 0.0; f.adapt = 0.0; f.variant = 0.0; f.opacity = 1.0;
    float ws = 1e-5, nearest = 1e5;
    int n = (int)uView.w;
    float S = uView.z;
    float k = uMisc.y * S;
    [loop] for (int i = 0; i < MAX_SHAPES; i++) {
        if (i >= n) break;
        float di = shapeDistance(p, i);
        float w = exp(-clamp(di / S, -60.0, 200.0) / 14.0);
        float r = min(uA[i].z, uA[i].w) / S;
        if ((int)uB[i].x == 8) r *= 0.32;      // a ring is only as thick as its band
        f.size += r * w;
        f.frost += uC[i].x * w;
        f.bias += uC[i].z * w;
        f.autos += uC[i].w * w;
        f.adapt += uC[i].y * w;
        f.variant += uB[i].w * w;
        ws += w;
        if (di < nearest) { nearest = di; f.opacity = uB[i].z; }
        f.d = smoothMin(f.d, di, k);
    }
    f.size /= ws; f.frost /= ws; f.bias /= ws; f.autos /= ws; f.adapt /= ws; f.variant /= ws;
    return f;
}

// ---------------------------------------------------------------------------------------------
// Backdrop access
// ---------------------------------------------------------------------------------------------

float luma(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }

float3 backdrop(float2 pixel, float lod) {
    float2 dim = max(uView.xy, 1.0);
    float2 uv = clamp(pixel / dim, 0.5 / dim, 1.0 - 0.5 / dim);
    return desk.SampleLevel(smp, uv, lod).rgb;
}

// Soft scattering: 9 taps of a pre-filtered mip, spread to hide the mip's box shape.
float3 frostSample(float2 pixel, float lod) {
    float2 spread = 0.9 * exp2(lod);
    float3 c = backdrop(pixel, lod) * 0.2;
    const float2 o[8] = {
        float2(1, 0), float2(-1, 0), float2(0, 1), float2(0, -1),
        float2(0.707, 0.707), float2(-0.707, 0.707), float2(0.707, -0.707), float2(-0.707, -0.707)
    };
    [unroll] for (int i = 0; i < 8; i++)
        c += backdrop(pixel + spread * o[i], lod) * 0.1;
    return c;
}

// ---------------------------------------------------------------------------------------------
// The glass
// ---------------------------------------------------------------------------------------------

float4 ps(float4 sv : SV_Position) : SV_Target {
    float2 p = sv.xy;
    float S = max(uView.z, 0.25);
    float clarity = saturate(uLook.x);
    float dark = saturate(uLook.y);
    bool contrast = uLook.z > 0.5;
    bool matte = uLook.w > 0.5;

    Field f = field(p);
    float d = f.d;
    float dU = d / S;
    // Nothing is drawn beyond the shadow's reach.
    if (dU > 90.0) return float4(0, 0, 0, 0);

    // thickness: 0 for small controls, 1 for large panels
    float thick = saturate((f.size - 40.0) / 170.0);

    // ---- shadow: deeper for thick glass, stronger over busy content, weaker over plain light content
    float shOff = lerp(5.0, 16.0, thick) * S;
    float ds = sceneDistance(p - float2(0, shOff)) / S;
    float sh = lerp(0.16, 0.30, thick) * exp(-max(ds, 0.0) / lerp(9.0, 22.0, thick))
             + 0.10 * exp(-max(dU, 0.0) / 2.5);
    if (d > 0.0 && sh > 0.004) {
        float lf = luma(backdrop(p, 5.0));
        float hf = luma(backdrop(p, 1.0));
        float busy = saturate(abs(hf - lf) * 5.0);
        sh *= clamp(0.75 + 0.9 * busy - 0.4 * lf * (1.0 - busy), 0.35, 1.5);
    }

    float aa = saturate(0.5 - d);
    float3 col = 0;

    if (aa > 0.0) {
        float2 g = float2(sceneDistance(p + float2(1, 0)) - sceneDistance(p - float2(1, 0)),
                          sceneDistance(p + float2(0, 1)) - sceneDistance(p - float2(0, 1)));
        float gl = length(g);
        g = gl > 1e-4 ? g / gl : float2(0, 0);

        float3 lightBody = float3(1.0, 1.0, 1.0);
        float3 darkBody = float3(0.07, 0.07, 0.08);

        // Scattering. Default: the liquid-glass prototype's rule - clear glass barely blurs, regular
        // glass blurs more the thicker it is. A shape can ask for an explicit frost instead (text
        // panels do). The Tinted end of the slider adds to either.
        float lod;
        if (f.autos > 0.5) {
            lod = (f.variant > 0.5) ? 0.35 : lerp(1.3, 2.6, thick);
            lod += clarity * 1.6;
        } else {
            lod = lerp(0.35, 4.0, saturate(f.frost + clarity * 0.5));
        }
        // mip level = log2(blur radius in px), so the blur grows with the display scale
        lod = max(lod + f.bias + log2(S), 0.0);
        float inset = max(-dU, 0.0);

        if (matte) {
            // Reduce Transparency: a matte fill. A heavily blurred hint of the backdrop keeps the
            // surface from looking like a flat sticker; no refraction, no see-through.
            float3 hint = backdrop(p, 5.0);
            float3 body = lerp(lightBody, darkBody * 1.6, dark);
            col = lerp(hint, body, 0.93);
        } else {
            // ---- lensing: a convex squircle bezel, h(u) = (1 - u^4)^(1/4), refracted with Snell's law.
            // The flat middle passes light straight through; the rim bends it sharply inward.
            float bez = clamp(f.size * 0.46, 11.0, 50.0);
            float depth = bez * lerp(1.5, 2.3, thick);
            float t = saturate(-dU / bez);
            float u = 1.0 - t;
            float u4 = u * u * u * u;
            float slope = min(u * u * u / pow(max(1.0 - u4, 1e-3), 0.75), 7.0);
            float thI = atan(slope);
            float3 thR = asin(sin(thI) / float3(1.47, 1.50, 1.53));    // slight dispersion
            float3 disp = depth * tan(thI - thR) * S;

            // ---- scattering
            float2 at = p - g * disp.g;
            [branch] if (abs(disp.r - disp.b) > 0.2) {
                col.r = frostSample(p - g * disp.r, lod).r;
                col.g = frostSample(at, lod).g;
                col.b = frostSample(p - g * disp.b, lod).b;
            } else {
                col = frostSample(at, lod);
            }

            // ambient brightness of what is behind this part of the glass
            float amb = luma(backdrop(at, 6.0));

            if (f.variant > 0.5) {
                // clear: no adaptation, a dimming layer (35%) when the content is bright; the
                // Tinted end of the slider turns it into a tinted body instead
                col *= 1.0 - 0.35 * smoothstep(0.45, 0.85, amb) * (1.0 - clarity);
                float tint = clarity * 0.58;
                float3 body = lerp(lightBody, darkBody, dark);
                col = lerp(col, body, tint);
            } else {
                // regular: adapts its luminosity - lighter glass over light content, darker over
                // dark. Small elements flip fully, large ones only lean, so they stay calm.
                float light = smoothstep(0.30, 0.62, amb);
                float mode = 1.0 - dark;
                float shown = lerp(mode, light, saturate(f.adapt));
                float3 body = lerp(darkBody, lightBody, shown);
                float l = luma(col);
                col = lerp(float3(l, l, l), col, lerp(1.28, 1.05, clarity));   // vibrancy
                float baseTint = lerp(0.20, 0.13, thick);
                float tint = baseTint + (0.62 - baseTint) * clarity;
                col = lerp(col, body, tint);
            }
        }

        // ---- highlights: the light sits up-left and shifts with the pointer, travelling around the rim
        float ca = cos(uLight.w), sa = sin(uLight.w);
        float2 L0 = normalize(float2(-0.55, -0.83));
        float2 L = float2(L0.x * ca - L0.y * sa, L0.x * sa + L0.y * ca);
        float nd = dot(g, L);
        float rim = smoothstep(2.2 * S, 0.0, -d);
        float tone = lerp(1.0, 0.62, clarity);
        if (matte) tone = 0.18;
        float bezelU = 1.0 - saturate(inset / max(clamp(f.size * 0.46, 11.0, 50.0), 1.0));
        col += tone * rim * (pow(saturate(nd), 1.5) * 0.9 + pow(saturate(-nd), 2.2) * 0.5 + 0.08);
        if (!matte) {
            // broad soft sheen over the bezel on the lit side, faint shading on the far side
            col += tone * 0.10 * bezelU * bezelU * bezelU * saturate(nd * 0.5 + 0.5);
            col -= 0.05 * bezelU * bezelU * saturate(-nd) * (1.0 - rim);
        }

        // ---- illumination from within: starts under the pointer and spreads through the glass
        float glow = uLight.z;
        if (glow > 0.001 && !matte) {
            float sigma = (50.0 + 260.0 * glow) * S;
            float q = length(p - uLight.xy) / sigma;
            col += glow * exp(-q * q) * (0.20 + 0.25 * bezelU * bezelU);
        }

        // ---- Increase Contrast: an outline that does not depend on the backdrop
        if (contrast) {
            float outline = saturate(1.0 - abs(dU + 1.0) / 1.0);
            float3 ink = lerp(float3(0.0, 0.0, 0.0), float3(1.0, 1.0, 1.0), dark);
            col = lerp(col, ink, outline * 0.85);
            col = lerp(col, lerp(lightBody, darkBody, dark), 0.18);
        }
        col = saturate(col);
    }

    float a = aa + (1.0 - aa) * sh;
    if (matte) a = aa + (1.0 - aa) * sh * 0.6;
    return float4(col * aa, a) * saturate(f.opacity);
}
