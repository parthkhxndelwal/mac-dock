// The desktop unfolding from the hinge. `open` runs 0 (shut) to 1 (flat, untouched image).
Texture2D shot : register(t0);
SamplerState smooth : register(s0);
cbuffer Frame : register(b0) { float open; float aspect; float levels; float unused; };

struct Vertex { float4 at : SV_Position; float2 uv : TEXCOORD0; };

Vertex vs(uint id : SV_VertexID) {
    Vertex v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.at = float4(v.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}

// Used once per picture, to put it into a texture that can hold smaller copies of itself.
float4 copied(Vertex v) : SV_Target { return float4(shot.SampleLevel(smooth, v.uv, 0).rgb, 1); }

// Wide, even blur: a spiral of taps on a mip level that matches their spacing.
float3 blurred(float2 uv, float radius) {
    float lod = clamp(log2(max(radius * 1080.0 * 0.45, 1.0)), 0.0, levels);
    float3 sum = shot.SampleLevel(smooth, uv, lod).rgb;
    float weight = 1.0;
    [unroll] for (int i = 1; i <= 24; i++) {
        float r = sqrt(i / 24.0), a = i * 2.39996;
        float w = exp(-1.6 * r * r);
        sum += shot.SampleLevel(smooth, uv + float2(cos(a) / aspect, sin(a)) * r * radius, lod).rgb * w;
        weight += w;
    }
    return sum / weight;
}

float4 opening(Vertex v) : SV_Target {
    if (open >= 1.0) return float4(shot.SampleLevel(smooth, v.uv, 0).rgb, 1);
    float up = 1.0 - v.uv.y;            // height above the hinge
    float shut = 1.0 - open;

    // Focus and light climb from the hinge; the middle leads the edges slightly, like a dome.
    float side = abs(v.uv.x - 0.5) * 2.0;
    float reach = open * 2.05 - up * 0.95 - side * side * 0.10;
    float lit = smoothstep(0.0, 0.62, reach);
    float sharp = smoothstep(0.12, 1.0, reach);

    // The picture holds still in space while the lid swings up behind it: it starts larger,
    // more so towards the top edge, which is nearest to you when the lid is low.
    float2 uv;
    uv.x = 0.5 + (v.uv.x - 0.5) * (1.0 - shut * (0.06 + 0.17 * up));
    uv.y = 1.0 - up * (1.0 - shut * 0.20);

    float radius = (1.0 - sharp) * 0.075;
    float3 c = radius > 0.0004 ? blurred(uv, radius) : shot.SampleLevel(smooth, uv, 0).rgb;
    float grey = dot(c, float3(0.2126, 0.7152, 0.0722));
    c = lerp(c, lerp(grey.xxx, c, 1.25), 1.0 - sharp);   // richer while out of focus
    c *= lit * lerp(0.55, 1.0, sharp);

    // Light sliding up the glass, slightly tilted.
    float streak = reach - 0.36 + (v.uv.x - 0.5) * 0.10;
    float band = exp(-streak * streak * 46.0) + 0.35 * exp(-streak * streak * 700.0);
    float fade = smoothstep(0.0, 0.12, open) * smoothstep(1.0, 0.72, open);
    c += float3(1.0, 0.975, 0.94) * band * fade * (0.055 + 0.16 * grey);

    // Break up banding in the dark gradients.
    float noise = frac(sin(dot(v.at.xy, float2(12.9898, 78.233))) * 43758.5453) - 0.5;
    return float4(saturate(c + noise / 255.0 * step(0.001, lit)), 1);
}
