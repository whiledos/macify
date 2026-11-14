// Liquid Glass, following Apple's description of the material's layers:
// lensing (light is bent and concentrated at the edges, not scattered), scattering (frost),
// adaptive luminosity (regular) or dimming (clear), highlights that follow the geometry and
// the light, a shadow that adapts to the content behind, and illumination from within on touch.
// Larger elements act as thicker glass: stronger lensing, softer scattering, deeper shadow.
Texture2D tex : register(t0);
SamplerState smp : register(s0);

cbuffer C : register(b0) {
    float4 uRes;    // width, height, time, shape count
    float4 uOpt;    // x: composite over desktop (debug shot), y: clear variant (0/1), z: unused, w: merge radius px
    float4 uMouse;  // x, y: cursor px, z: touch illumination 0..1, w: light rotation (radians)
    float4 uA[16];  // cx, cy, half-width, half-height
    float4 uB[16];  // kind
};

struct VO { float4 pos : SV_Position; };

VO vs(uint id : SV_VertexID) {
    VO o;
    float2 p = float2((id << 1) & 2, id & 2);
    o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}

// Rounded box with superellipse corners (n = 2 is a circular corner,
// n > 2 gives the continuous-curvature corner Apple uses).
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

float shape(float2 p, float4 A, float4 B) {
    int kind = (int)B.x;
    float2 q = p - A.xy;
    float2 hs = A.zw;
    float r = min(hs.x, hs.y);
    if (kind == 0) return sdRound(q, hs, r, 2.0);                       // capsule
    if (kind == 1) return length(q) - r;                                // circle
    if (kind == 2) return sdRound(q, hs, r * 0.42, 4.0);                // rounded rect
    if (kind == 3) return sdRound(q, float2(r, r), r, 4.0);             // squircle
    if (kind == 4) return sdStar5(float2(q.x, -q.y), r * 0.78, 0.5) - r * 0.22; // star
    if (kind == 5) return sdHeart(float2(q.x, -q.y) / (2.0 * r) + float2(0, 0.56)) * 2.0 * r - r * 0.06; // heart
    if (kind == 6) return sdHex(q, r * 0.72) - r * 0.2;                 // hexagon
    if (kind == 7) {                                                    // blob
        float a = atan2(q.y, q.x);
        float t = uRes.z;
        float rr = r * (0.86 + 0.07 * sin(3.0 * a + t * 1.3) + 0.05 * sin(5.0 * a - t * 1.9) + 0.03 * sin(2.0 * a + t * 0.7));
        return length(q) - rr;
    }
    return abs(length(q) - r * 0.68) - r * 0.32;                        // ring
}

float smin(float a, float b, float k) {
    float h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

// Distance to the merged liquid surface.
float scene(float2 p) {
    float d = 1e5;
    int n = (int)uRes.w;
    for (int i = 0; i < 16; i++) {
        if (i >= n) break;
        d = smin(d, shape(p, uA[i], uB[i]), uOpt.w);
    }
    return d;
}

// Distance plus the (softly blended) size of the element the point belongs to.
float2 sceneSize(float2 p) {
    float d = 1e5, rs = 0.0, ws = 1e-5;
    int n = (int)uRes.w;
    for (int i = 0; i < 16; i++) {
        if (i >= n) break;
        float di = shape(p, uA[i], uB[i]);
        float w = exp(-clamp(di, -60.0, 200.0) / 14.0);
        float r = min(uA[i].z, uA[i].w);
        if ((int)uB[i].x == 8) r *= 0.32;   // a ring is only as thick as its band
        rs += r * w;
        ws += w;
        d = smin(d, di, uOpt.w);
    }
    return float2(d, rs / ws);
}

float luma(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }

// Soft scattering: 9 taps of a pre-filtered mip, spread to hide the mip's box shape.
float3 frost(float2 uv, float lod) {
    float2 px = 0.9 * exp2(lod) / uRes.xy;
    uv = saturate(uv);
    float3 c = tex.SampleLevel(smp, uv, lod).rgb * 0.2;
    const float2 o[8] = {
        float2(1, 0), float2(-1, 0), float2(0, 1), float2(0, -1),
        float2(0.707, 0.707), float2(-0.707, 0.707), float2(0.707, -0.707), float2(-0.707, -0.707)
    };
    for (int i = 0; i < 8; i++)
        c += tex.SampleLevel(smp, saturate(uv + px * o[i]), lod).rgb * 0.1;
    return c;
}

float4 ps(VO i) : SV_Target {
    float2 p = i.pos.xy;
    float2 inv = 1.0 / uRes.xy;
    float2 dr = sceneSize(p);
    float d = dr.x;
    // thickness: 0 for small controls, 1 for large panels
    float thick = saturate((dr.y - 40.0) / 170.0);
    bool clear = uOpt.y > 0.5;

    // ---- shadow: deeper for thick glass, stronger over busy content, weaker over plain light content
    float shOff = lerp(5.0, 16.0, thick);
    float ds = scene(p - float2(0, shOff));
    float sh = lerp(0.16, 0.30, thick) * exp(-max(ds, 0.0) / lerp(9.0, 22.0, thick))
             + 0.10 * exp(-max(d, 0.0) / 2.5);
    if (d > 0.0 && sh > 0.004) {
        float lf = luma(tex.SampleLevel(smp, p * inv, 5.0).rgb);
        float hf = luma(tex.SampleLevel(smp, p * inv, 1.0).rgb);
        float busy = saturate(abs(hf - lf) * 5.0);
        sh *= clamp(0.75 + 0.9 * busy - 0.4 * lf * (1.0 - busy), 0.35, 1.5);
    }

    float aa = saturate(0.5 - d);
    float3 col = 0;

    if (aa > 0.0) {
        float2 g = float2(scene(p + float2(1, 0)) - scene(p - float2(1, 0)),
                          scene(p + float2(0, 1)) - scene(p - float2(0, 1)));
        float gl = length(g);
        g = gl > 1e-4 ? g / gl : float2(0, 0);

        // ---- lensing: a convex squircle bezel, h(u) = (1 - u^4)^(1/4), refracted with Snell's law.
        // The flat middle passes light straight through; the rim bends it sharply inward.
        float bez = clamp(dr.y * 0.46, 11.0, 50.0);
        float depth = bez * lerp(1.5, 2.3, thick);
        float t = saturate(-d / bez);
        float u = 1.0 - t;
        float u4 = u * u * u * u;
        float slope = min(u * u * u / pow(max(1.0 - u4, 1e-3), 0.75), 7.0);
        float thI = atan(slope);
        float3 thR = asin(sin(thI) / float3(1.47, 1.50, 1.53));   // slight dispersion
        float3 disp = depth * tan(thI - thR);

        // ---- scattering: clear glass barely blurs, regular glass blurs more the thicker it is
        float lod = clear ? 0.35 : lerp(1.3, 2.6, thick);
        col.r = frost((p - g * disp.r) * inv, lod).r;
        col.g = frost((p - g * disp.g) * inv, lod).g;
        col.b = frost((p - g * disp.b) * inv, lod).b;

        // ambient brightness of what is behind this part of the glass
        float amb = luma(tex.SampleLevel(smp, saturate((p - g * disp.g) * inv), 6.0).rgb);
        if (clear) {
            // clear: no adaptation, only a dark dimming layer (35%) when the content is bright
            col *= 1.0 - 0.35 * smoothstep(0.45, 0.85, amb);
        } else {
            // regular: adapts its luminosity - lighter glass over light content, darker over dark.
            // Small elements flip fully, large ones only lean, so they stay calm.
            float light = smoothstep(0.30, 0.62, amb);
            float3 body = lerp(float3(0.07, 0.07, 0.08), float3(1.0, 1.0, 1.0), light);
            float l = luma(col);
            col = lerp(float3(l, l, l), col, 1.28);                  // vibrancy
            col = lerp(col, body, lerp(0.20, 0.13, thick));
        }

        // ---- highlights: the light sits up-left and shifts with the pointer, travelling around the rim
        float ca = cos(uMouse.w), sa = sin(uMouse.w);
        float2 L0 = normalize(float2(-0.55, -0.83));
        float2 L = float2(L0.x * ca - L0.y * sa, L0.x * sa + L0.y * ca);
        float nd = dot(g, L);
        float rim = smoothstep(2.2, 0.0, -d);
        col += rim * (pow(saturate(nd), 1.5) * 0.9 + pow(saturate(-nd), 2.2) * 0.5 + 0.08);
        // broad soft sheen over the bezel on the lit side, faint shading on the far side
        col += 0.10 * u * u * u * saturate(nd * 0.5 + 0.5);
        col -= 0.05 * u * u * saturate(-nd) * (1.0 - rim);

        // ---- illumination from within: starts under the pointer and spreads through the glass
        float glow = uMouse.z;
        if (glow > 0.001) {
            float sigma = 50.0 + 260.0 * glow;
            float q = length(p - uMouse.xy) / sigma;
            col += glow * exp(-q * q) * (0.20 + 0.25 * u * u);
        }
        col = saturate(col);
    }

    float a = aa + (1.0 - aa) * sh;
    float4 o = float4(col * aa, a);
    if (uOpt.x > 0.5) {
        float3 bg = tex.SampleLevel(smp, p * inv, 0).rgb;
        o = float4(o.rgb + bg * (1.0 - a), 1.0);
    }
    return o;
}
