cbuffer Flight : register(b0) {
    float2 screen;
    float progress;
    float fade;
    float4 source;
    float4 target;
    float radius;
    float mode;   // 0 = Genie, 1 = Scale
    float2 pad;
};

Texture2D window : register(t0);
SamplerState smp : register(s0);

static const uint COLUMNS = 24;
static const uint ROWS = 72;

struct Vertex {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

float ease(float x) {
    return x * x * (3 - 2 * x);
}

Vertex vs(uint id : SV_VertexID) {
    uint quad = id / 6;
    uint corner = id % 6;
    float2 offset = float2(corner == 1 || corner == 2 || corner == 4, corner == 2 || corner == 4 || corner == 5);
    float2 uv = (float2(quad % COLUMNS, quad / COLUMNS) + offset) / float2(COLUMNS, ROWS);

    if (mode > 0.5) {
        // Scale: the window shrinks straight into the icon, no pinch
        float t = ease(saturate(progress));
        float2 p = lerp(lerp(source.xy, target.xy, t), lerp(source.zw, target.zw, t), uv);
        Vertex scaled;
        scaled.position = float4(p.x / screen.x * 2 - 1, 1 - p.y / screen.y * 2, 0, 1);
        scaled.uv = uv;
        return scaled;
    }

    float squeeze = ease(saturate(progress / 0.45));
    float slide = ease(saturate((progress - 0.14) / 0.86));
    float mouth = (target.y + target.w) * 0.5;
    float travel = max(mouth - source.y, 1);
    float y = min(lerp(source.y, source.w, uv.y) + slide * travel, mouth);
    float pull = squeeze * ease(saturate((y - source.y) / travel));
    float x = lerp(lerp(source.x, target.x, pull), lerp(source.z, target.z, pull), uv.x);

    Vertex vertex;
    vertex.position = float4(x / screen.x * 2 - 1, 1 - y / screen.y * 2, 0, 1);
    vertex.uv = uv;
    return vertex;
}

float4 ps(Vertex vertex) : SV_Target {
    float2 extent = source.zw - source.xy;
    float2 q = abs((vertex.uv - 0.5) * extent) - extent * 0.5 + radius;
    float edge = length(max(q, 0)) + min(max(q.x, q.y), 0) - radius;
    return float4(window.Sample(smp, vertex.uv).rgb, 1) * (fade * saturate(0.5 - edge));
}
