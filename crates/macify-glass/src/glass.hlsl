// Macify Liquid Glass, ported from macOS 27.2.1 (26B131).
//
// The optics are those of RenderBox's `glassForeground_v1` (recovered AIR/LLVM IR, see
// sources/macos27-reverse/reports/LIQUID-GLASS-SHADERS.md) fed with the numbers MenuBarAgent gives its
// `GlassBackground` filter and key/fill highlight (`campo.glass.*`). `recipe.rs` lists every number, where
// it comes from and the few places where the reverse is silent and a choice was made; the formulas there
// are the CPU twins of the ones below.
//
//   background  the backdrop, blurred by `blurRadius` with an opacity that follows the five
//               (`blurDistance`, `blurOpacity`) stops of the signed distance to the edge
//   foreground  a displaced copy: base offset `innerRefraction*` and chromatic vector
//               `outerRefraction*`, both with the profile amount * (1 - sqrt(q (2 - q))), sampled 7 times
//               with Apple's per-channel weights, faded out between `refractionDistance0/1`
//   face        colour matrix: saturation 1.2, white 1, black 0
//   specular    key light (angle 0) and fill light (angle pi, spread 120 degrees), 0.5 each, gain 1.2,
//               curvature 0.7, a 1 pt rim inset by 1 pt
//   shadow      opacity 0.25, 8 pt down
//
// Shapes asking for an explicit frost (text panels: menus, alerts, banners) blur harder than the recipe so
// their text stays readable; the Settings slider (Clear .. Tinted) and the accessibility modes act on top.
//
// Output is PREMULTIPLIED alpha, written straight to a composition swap chain with blending off;
// DirectComposition does the final composition. `desk` is the captured background BEFORE this
// glass is drawn, with mip levels (the shader takes its blur from them).
//
// Distances in the cbuffer are physical pixels; the recipe is in points and multiplied by
// S (= uView.z, physical pixels per point), so the look is the same at any DPI and dock size.

#define MAX_SHAPES 32
// share of the displacement spread between the red and blue taps (recipe::DISPERSION)
#define DISPERSION 0.06
// how much stronger the Dock's lens (displacement and its reach) and rim light are than the recipe
#define DOCK_LENS 1.6
#define DOCK_RIM 1.5

cbuffer Scene : register(b0) {
    float4 uView;           // xy: backdrop size px, z: S (px per UI unit), w: shape count
    float4 uLook;           // x: clarity 0 (clear) .. 1 (tinted), y: dark 0/1, z: increase contrast, w: reduce transparency
    float4 uLight;          // xy: pointer px, z: touch glow 0..1, w: light rotation (radians)
    float4 uMisc;           // x: time (s), y: merge radius (UI units), zw: unused
    // the recipe (recipe.rs, Recipe::constants), points
    float4 uR0;             // innerRefractionAmount, innerRefractionHeight, outerRefractionAmount, outerRefractionHeight
    float4 uR1;             // refractionDistance0, refractionDistance1, refractionOpacity, blurRadius
    float4 uR2;             // blurOpacity0..3
    float4 uR3;             // blurDistance0..3
    float4 uR4;             // blurOpacity4, blurDistance4, faceColorMatrixSaturation, faceOpacity
    float4 uR5;             // key: amount, angle, spread, height
    float4 uR6;             // fill: amount, angle, spread, height
    float4 uR7;             // specular curvature, gain, effectOffset, -
    float4 uR8;             // glassShadowOpacity, shadow effectOffset, faceColorMatrixWhite, faceColorMatrixBlack
    float4 uA[MAX_SHAPES];  // cx, cy, half width, half height (px)
    float4 uB[MAX_SHAPES];  // kind (+16: an inlay, see `inlays`), corner radius px (0 = automatic), opacity 0..1, variant (0 regular, 1 clear)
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
    int kind = ((int)B.x) % 16;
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
// The recipe's formulas (twins of recipe.rs)
// ---------------------------------------------------------------------------------------------

// glassForeground_v1: amount * (1 - saturate(sqrt(q (2 - q)))), q = saturate(depth / height)
float refraction(float amount, float height, float depth) {
    float q = saturate(depth / max(height, 1e-4));
    return amount * (1.0 - saturate(sqrt(q * (2.0 - q))));
}

// the five (blurDistance, blurOpacity) stops, piecewise linear in the signed distance (points)
float blurOpacity(float d) {
    float o[5] = { uR2.x, uR2.y, uR2.z, uR2.w, uR4.x };
    float x[5] = { uR3.x, uR3.y, uR3.z, uR3.w, uR4.y };
    if (d <= x[0]) return o[0];
    [unroll] for (int i = 0; i < 4; i++) {
        if (d <= x[i + 1]) {
            float span = x[i + 1] - x[i];
            return span <= 0.0 ? o[i + 1] : lerp(o[i], o[i + 1], (d - x[i]) / span);
        }
    }
    return o[4];
}

// a highlight lobe: a clamped cosine, widened by `spread`
float lobe(float delta, float spread) {
    float c = cos(1.5707963 + spread * 0.5);
    return saturate((cos(delta) - c) / (1.0 - c));
}

// ---------------------------------------------------------------------------------------------
// Inlays (kind + 16): pieces set into the glass, the Dock's Clear icons. Where one leaves the surface it is part
// of it (the union); inside it, it bends the backdrop once more with the recipe's two refractions measured from
// its own edge, and lights its own rim, so every icon is a lens of its own in the Dock.
// ---------------------------------------------------------------------------------------------

struct Inlay {
    float2 shift;   // extra displacement, px
    float inside;   // 0 .. 1, coverage of the nearest inlay
    float rim;      // its key and fill light
};

Inlay inlays(float2 p, float S) {
    Inlay o;
    o.shift = float2(0, 0); o.inside = 0.0; o.rim = 0.0;
    int n = (int)uView.w;
    float ca = cos(uLight.w), sa = sin(uLight.w);
    float2 L0 = normalize(float2(-0.55, -0.83));
    float2 Lk = float2(L0.x * ca - L0.y * sa, L0.x * sa + L0.y * ca);
    [loop] for (int i = 0; i < MAX_SHAPES; i++) {
        if (i >= n) break;
        if ((int)uB[i].x < 16) continue;
        float di = shapeDistance(p, i);
        if (di > 1.0) continue;
        float2 g = float2(shapeDistance(p + float2(1, 0), i) - shapeDistance(p - float2(1, 0), i),
                          shapeDistance(p + float2(0, 1), i) - shapeDistance(p - float2(0, 1), i));
        float gl = length(g);
        g = gl > 1e-4 ? g / gl : float2(0, 0);
        float inset = max(-di / S, 0.0);
        float small = max(min(uA[i].z, uA[i].w) / S, 1.0);
        float shift = refraction(uR0.x, min(uR0.y, small * 0.6), inset) + refraction(uR0.z, min(uR0.w, small), inset);
        float inside = saturate(0.5 - di) * saturate(uB[i].z);
        o.shift += g * shift * S * inside;
        o.inside = max(o.inside, inside);
        float theta = atan2(g.y, g.x) - atan2(Lk.y, Lk.x);
        float band = pow(saturate(1.0 - abs(inset - abs(uR7.z)) / max(uR5.w, 1e-3)), 1.0 / max(uR7.x, 1e-3));
        // only the key light's side and, weaker, the fill light's: not a line all the way round
        o.rim += inside * band * uR7.y * 0.75 * (uR5.x * lobe(theta - uR5.y, uR5.z) + 0.6 * uR6.x * lobe(theta - uR6.y, uR6.z));
    }
    return o;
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
    // text panels (an explicit frost) are the "thick" materials of menus and alerts
    float panel = 1.0 - saturate(f.autos);

    // ---- shadow: glassShadowOpacity, effectOffset points down; a gaussian edge (the radius is not in
    // the reverse; the kit's menus and alerts are darker in the dark appearance)
    float ds = sceneDistance(p - float2(0, uR8.y * S)) / S;
    float sigma = lerp(8.0, 16.0, thick);
    float shOpacity = lerp(uR8.x, 0.45, dark * panel);
    float sh = shOpacity / (1.0 + exp(1.702 * ds / sigma));

    float aa = saturate(0.5 - d);
    float3 col = 0;

    if (aa > 0.0) {
        float2 g = float2(sceneDistance(p + float2(1, 0)) - sceneDistance(p - float2(1, 0)),
                          sceneDistance(p + float2(0, 1)) - sceneDistance(p - float2(0, 1)));
        float gl = length(g);
        g = gl > 1e-4 ? g / gl : float2(0, 0);
        float inset = max(-dU, 0.0);

        float3 lightBody = float3(1.0, 1.0, 1.0);
        float3 darkBody = float3(0.07, 0.07, 0.08);

        // blur: the recipe's radius (mip level = log2 of the radius in px), the Clear variant
        // barely blurs, text panels take their frost
        float lod = log2(max(uR1.w * S, 1.0));
        // The recipe's 2 pt alone left the glass invisible on screen (text behind the Dock read as if there were
        // no glass): regular glass keeps the prototype's scattering, more the thicker it is.
        // The Dock is the exception: frosted it read as "glassmorphism"; it stays as clear as the recipe and gets
        // its depth from the lens and the rim.
        if (f.variant <= 0.5 && f.autos <= 1.5) lod = max(lod, lerp(1.3, 2.6, thick) + clarity * 1.6 + log2(S));
        if (f.autos > 1.5) lod += clarity * 1.6;
        if (f.variant > 0.5) lod = log2(S) * 0.5;
        if (panel > 0.5) lod = max(lod, lerp(0.35, 4.0, saturate(f.frost + clarity * 0.5)) + log2(S));
        lod = max(lod + f.bias, 0.0);
        Inlay il = inlays(p, S);
        // an inlay is clear glass that scatters a little, so a busy backdrop does not fight the symbol on it
        lod = lerp(lod, log2(S) + 1.6, il.inside);

        if (matte) {
            // Reduce Transparency: a matte fill. A heavily blurred hint of the backdrop keeps the
            // surface from looking like a flat sticker; no refraction, no see-through.
            float3 hint = backdrop(p, 5.0);
            float3 body = lerp(lightBody, darkBody * 1.6, dark);
            col = lerp(hint, body, 0.93);
        } else {
            // ---- background: the backdrop, blurred as much as the distance stops say
            float2 q = p + il.shift;
            float3 sharp = backdrop(q, f.variant > 0.5 ? 0.0 : log2(S));
            float3 back = lerp(sharp, frostSample(q, lod), blurOpacity(-inset));

            // ---- refraction: GlassBackground's inner and outer refraction, each with the quarter-circle
            // profile of glassForeground_v1, added along the edge normal: a strong inward pull at the rim
            // (inner, -60 over 16.7 pt) and a gentle outward push deeper in (outer, +44.8 over 28 pt).
            // The displaced copy is sampled 7 times along the normal with Apple's per-channel weights
            // (red leans out, blue in); the dispersion amount is not in the reverse, see recipe.rs.
            float small = max(min(f.size, 200.0), 1.0);      // tiny shapes cannot bend light from beyond them
            // the Dock asks for a stronger lens (DOCK_LENS): at the recipe's strength it was barely visible
            float lens = f.autos > 1.5 ? DOCK_LENS : 1.0;
            float shift = lens * (refraction(uR0.x, min(uR0.y * lens, small), inset) + refraction(uR0.z, min(uR0.w * lens, small), inset));
            float2 A = g * shift * S;
            float2 B = g * abs(shift) * DISPERSION * S;
            float2 base = p + A + il.shift;
            float3 acc = 0;
            [unroll] for (int k = 0; k < 3; k++) {
                float t = 1.0 - k / 3.0;                     // 1, 2/3, 1/3
                float3 c = panel > 0.5 ? frostSample(base + B * t, lod) : backdrop(base + B * t, lod);
                acc.r += c.r * t;
                acc.g += c.g * (1.0 - t);
            }
            [unroll] for (int m = 0; m < 4; m++) {
                float t = m / 3.0;                           // 0, 1/3, 2/3, 1
                float3 c = panel > 0.5 ? frostSample(base - B * t, lod) : backdrop(base - B * t, lod);
                acc.g += c.g * (1.0 - t);
                acc.b += c.b * t;
            }
            float3 fore = acc * float3(0.5, 1.0 / 3.0, 0.5);
            float t0 = saturate((-inset - uR1.x) / (uR1.y - uR1.x));
            // deep inside the Dock the displaced copy has faded out; inside an inlay it is its lens again
            float keep = lerp(uR1.z * (1.0 - t0), uR1.z, il.inside);
            col = lerp(back, fore, keep);

            // ---- face: the colour matrix (saturation around Rec. 709 luma, black and white points)
            float l = luma(col);
            float3 faced = uR8.w + (l + (col - l) * uR4.z) * (uR8.z - uR8.w);
            col = lerp(col, faced, uR4.w);

            // ambient brightness of what is behind this part of the glass
            float amb = luma(backdrop(base, 6.0));

            // an inlay dims what is bright behind it, as Apple's Clear glass does, so its white symbol stays readable
            col *= 1.0 - il.inside * (0.18 + 0.30 * smoothstep(0.35, 0.85, amb));

            if (f.variant > 0.5) {
                // clear: a dimming layer (35%) when the content is bright; the Tinted end of the
                // slider turns it into a tinted body instead
                col *= 1.0 - 0.35 * smoothstep(0.45, 0.85, amb) * (1.0 - clarity);
                float3 body = lerp(lightBody, darkBody, dark);
                col = lerp(col, body, clarity * 0.58);
            } else {
                // regular: no tint of its own (faceFillColor is not in the reverse); text panels keep a
                // light veil for legibility, and the slider tints toward a body that follows the
                // appearance or, as much as the shape adapts, the backdrop
                float light = smoothstep(0.30, 0.62, amb);
                float shown = lerp(1.0 - dark, light, saturate(f.adapt));
                float3 body = lerp(darkBody, lightBody, shown);
                // every regular glass has the prototype's body veil (light over light content, dark over dark)
                // (the Dock's own body below replaces this veil: both together made it murky)
                float baseTint = f.autos > 1.5 ? 0.0 : lerp(0.20, 0.13, thick);
                col = lerp(col, body, baseTint + (0.62 - baseTint) * clarity);
                if (f.autos > 1.5) {
                    // the Dock's fill in the Tahoe design files ("Desktop Templates"): a grey in luminosity
                    // mode (#454545 at 50 % dark, #4D4D4D at 30 % light), #1A1A1A at 10 % plus-darker and white
                    // at 8 % lighten. Over a blurred backdrop the full share read as murky glassmorphism; over
                    // the clear one it is kept at a third, enough to keep a body on flat backdrops.
                    float grey = lerp(0.302, 0.2706, dark);
                    float share = lerp(0.30, 0.50, dark) * 0.55;
                    float l0 = luma(col);
                    col = saturate(col + (lerp(l0, grey, share) - l0));
                    col = lerp(col, max(col + 0.102 - 1.0, 0.0), 0.1);       // plus-darker: dst + src - 1
                    col = lerp(col, float3(1.0, 1.0, 1.0), 0.08);
                }
            }
        }

        // ---- specular: key and fill light around the rim, a band `height` thick inset by |effectOffset|
        float ca = cos(uLight.w), sa = sin(uLight.w);
        float2 L0 = normalize(float2(-0.55, -0.83));
        float2 Lk = float2(L0.x * ca - L0.y * sa, L0.x * sa + L0.y * ca);
        float theta = atan2(g.y, g.x) - atan2(Lk.y, Lk.x);
        float key = lobe(theta - uR5.y, uR5.z);
        float fill = lobe(theta - uR6.y, uR6.z);
        float offset = abs(uR7.z);
        float bandK = pow(saturate(1.0 - abs(inset - offset) / max(uR5.w, 1e-3)), 1.0 / max(uR7.x, 1e-3));
        float bandF = pow(saturate(1.0 - abs(inset - offset) / max(uR6.w, 1e-3)), 1.0 / max(uR7.x, 1e-3));
        float spec = uR7.y * (uR5.x * key * bandK + uR6.x * fill * bandF) * (f.autos > 1.5 ? DOCK_RIM : 1.0);
        float tone = matte ? 0.18 : 1.0;
        col += tone * (spec + il.rim);

        // ---- illumination from within: starts under the pointer and spreads through the glass
        float glow = uLight.z;
        if (glow > 0.001 && !matte) {
            float sigmaG = (50.0 + 260.0 * glow) * S;
            float q = length(p - uLight.xy) / sigmaG;
            float bezelU = 1.0 - saturate(inset / 20.0);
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
