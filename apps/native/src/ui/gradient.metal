// The shader backdrops (`gradients.rs`): Ember haze, Ink current, Contour drift, Dither dusk and Sunrise, Low mist, Marble,
// Terraces and Ember pixels, drawn straight into the
// two planes of a 4:2:0 YCbCr frame (luma, then chroma at half size), which GPUI draws as a surface, or as one BGRA
// picture into a layer under the window (`gradient_rgb`). Wings' own code: a port, with the same maths and constants, of
// the fragment shaders approved on the design canvas (WebGL2, `gl_FragCoord` counting up from the bottom left, which
// `bottom_up` below reproduces).

#include <metal_stdlib>
using namespace metal;

// As `Uniforms` in gradients.rs.
struct Gradient {
  // The look's two accents, the luminance bounds (lowest, highest, the ground's own) and the page's ground and text.
  float4 ink1;
  float4 ink2;
  float4 bound;
  float4 ground;
  float4 text;
  float2 size;
  float2 target;
  // Shader time, and the time a loop earlier, faded into over the loop's last seconds (`fade`, 0 outside them).
  float time;
  float time_before;
  float fade;
  // 0 Ember, 1 Ink, 2 Contour, 3 Dither, 4 Sunrise, 5 Low mist, 6 Marble, 7 Terraces, 8 Ember pixels.
  float shape;
  // 1 on a dark page, 0 on a light one.
  float dark;
  float intensity;
  // A dither cell's side in the frame's pixels.
  float cell;
  // How round the corners of what holds it are, in the frame's pixels.
  float corner;
  // The look's third accent.
  float4 ink3;
};

struct Vertex {
  float4 position [[position]];
};

// One triangle over the whole target.
vertex Vertex gradient_vertex(uint id [[vertex_id]]) {
  float2 corner = float2(float((id << 1) & 2), float(id & 2));
  return Vertex{float4(corner * 2.0 - 1.0, 0.0, 1.0)};
}

// GLSL's mod, which counts from the floor.
float glmod(float x, float y) {
  return x - y * floor(x / y);
}

float h21(float2 p) {
  p = fract(p * float2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}

float n2(float2 p) {
  float2 i = floor(p);
  float2 f = fract(p);
  float2 u = f * f * (3.0 - 2.0 * f);
  return mix(mix(h21(i), h21(i + float2(1, 0)), u.x), mix(h21(i + float2(0, 1)), h21(i + 1.0), u.x), u.y);
}

float2 turn(float2 p) {
  return float2(1.6 * p.x - 1.2 * p.y, 1.2 * p.x + 1.6 * p.y);
}

float fbm(float2 p) {
  float s = 0.0;
  float a = 0.5;
  for (int i = 0; i < 5; i++) {
    s += a * n2(p);
    p = turn(p);
    a *= 0.5;
  }
  return s;
}

float fbm3(float2 p) {
  float s = 0.0;
  float a = 0.5;
  for (int i = 0; i < 3; i++) {
    s += a * n2(p);
    p = turn(p);
    a *= 0.5;
  }
  return s;
}

float grain(float2 fc, float t) {
  return h21(fc + fract(t * 0.37) * 97.0) - 0.5;
}

// Ember haze: a warm glow drifting in two corners, with fine grain.
float3 ember(float2 fc, float t_s, constant Gradient &g) {
  float2 p = fc / g.size.y;
  float ar = g.size.x / g.size.y;
  float t = t_s * 0.045;
  float w = (fbm(p * 1.7 + float2(t, -t)) - 0.5) * 0.5;
  float2 a = float2(0.08 + 0.10 * sin(t * 1.3), 0.02 + 0.08 * cos(t * 1.1));
  float2 b = float2(ar - 0.12 + 0.08 * cos(t * 0.8), 0.98 + 0.06 * sin(t * 1.2));
  float da = length(p - a) + w;
  float db = length(p - b) + w * 0.8;
  float ga = exp(-da * da * 3.4);
  float gb = exp(-db * db * 5.5);
  float s = g.dark > 0.5 ? 1.0 : 0.7;
  float3 c = g.ground.rgb;
  c = mix(c, g.ink1.rgb, ga * g.intensity * 0.26 * s);
  c = mix(c, g.ink2.rgb, gb * g.intensity * 0.16 * s);
  c += grain(fc, t_s) * (g.dark > 0.5 ? 0.02 : 0.012);
  return c;
}

// Ink current: slow warped smoke in the text colour, a breath of the second accent where it folds.
float3 ink(float2 fc, float t_s, constant Gradient &g) {
  float2 p = fc / g.size.y * 1.5;
  float t = t_s * 0.022;
  float2 q = float2(fbm(p + float2(0.0, t)), fbm(p + float2(5.2, 1.3) - t));
  float2 r = float2(fbm(p + 3.5 * q + float2(1.7, 9.2) + t * 0.7), fbm(p + 3.5 * q + float2(8.3, 2.8) - t * 0.6));
  float f = fbm(p + 3.0 * r);
  float s = g.dark > 0.5 ? 1.0 : 0.85;
  float3 c = mix(g.ground.rgb, g.text.rgb, smoothstep(0.38, 0.95, f) * g.intensity * 0.085 * s);
  c = mix(c, g.ink2.rgb, smoothstep(0.15, 0.6, length(r - q)) * smoothstep(0.45, 0.8, f) * g.intensity * 0.07 * s);
  c += grain(fc, t_s) * 0.01;
  return c;
}

// Contour drift: hairline contour lines of a slowly shifting field, a light of the first accent wandering across them.
float3 contour(float2 fc, float t_s, constant Gradient &g) {
  float2 p = fc / g.size.y;
  float ar = g.size.x / g.size.y;
  float t = t_s * 0.02;
  float h = fbm3(p * 0.9 + float2(t, -t * 0.6));
  float k = h * 13.0;
  float fk = fract(k);
  float d0 = min(fk, 1.0 - fk);
  float w = fwidth(k);
  float line = 1.0 - smoothstep(w * 0.35, w * 1.25, d0);
  float major = glmod(floor(k + 0.5), 4.0) < 0.5 ? 1.7 : 1.0;
  float2 sp = float2(ar * (0.5 + 0.32 * sin(t * 2.1)), 0.55 + 0.3 * cos(t * 1.7));
  float glow = exp(-dot(p - sp, p - sp) * 4.0);
  float3 lc = mix(g.text.rgb, g.ink1.rgb, clamp(glow * 1.3, 0.0, 1.0));
  float a = (g.dark > 0.5 ? 0.05 : 0.06) * g.intensity * major * (1.0 + glow * 1.6);
  return mix(g.ground.rgb, lc, line * clamp(a, 0.0, 1.0));
}

constant float BM[16] = {0., 8., 2., 10., 12., 4., 14., 6., 3., 11., 1., 9., 15., 7., 13., 5.};

// Dither dusk: a big-pixel ordered dither of a slow gradient, three shades only.
float3 dither(float2 fc, float t_s, constant Gradient &g) {
  float2 cell = floor(fc / g.cell);
  float2 p = cell * g.cell / g.size.y;
  float t = t_s * 0.03;
  float v = fbm(p * 1.25 + float2(t, t * 0.45)) * 0.95 + (1.0 - cell.y * g.cell / g.size.y) * 0.28 - 0.18;
  v = clamp(v * g.intensity, 0.0, 1.0);
  int ix = int(glmod(cell.x, 4.0)) + int(glmod(cell.y, 4.0)) * 4;
  float th = (BM[ix] + 0.5) / 16.0;
  float q = clamp(floor(v * 2.0 + th) / 2.0, 0.0, 1.0);
  return q < 0.25 ? g.ground.rgb : (q < 0.75 ? g.ink1.rgb : g.ink2.rgb);
}

// Sunrise: one wide warm glow rising from below the composer, breathing slowly.
float3 sunrise(float2 fc, float t_s, constant Gradient &g) {
  float2 p = fc / g.size.y;
  float ar = g.size.x / g.size.y;
  float t = t_s * 0.04;
  float w = (fbm(p * 1.4 + float2(t * 0.7, -t)) - 0.5) * 0.4;
  float2 c = float2(ar * 0.5 + 0.15 * sin(t * 0.9), -0.28 + 0.04 * sin(t * 1.7));
  float d = length((p - c) * float2(0.75, 1.0)) + w;
  float v = exp(-d * d * 2.0) * (0.88 + 0.12 * sin(t * 2.3));
  float s = g.dark > 0.5 ? 1.0 : 0.7;
  float3 tint = mix(g.ink2.rgb, g.ink1.rgb, smoothstep(0.25, 1.0, v));
  float3 c3 = mix(g.ground.rgb, tint, v * g.intensity * 0.32 * s);
  c3 += grain(fc, t_s) * (g.dark > 0.5 ? 0.02 : 0.012);
  return c3;
}

// Low mist: Ink current's smoke, kept along the bottom and cleared above.
float3 low_mist(float2 fc, float t_s, constant Gradient &g) {
  float2 uv = fc / g.size;
  float2 p = fc / g.size.y * 1.5;
  float t = t_s * 0.022;
  float2 q = float2(fbm(p + float2(t, 0.0)), fbm(p + float2(5.2, 1.3) - t));
  float2 r = float2(fbm(p + 3.5 * q + float2(1.7, 9.2) + t * 0.7), fbm(p + 3.5 * q + float2(8.3, 2.8) - t * 0.6));
  float f = fbm(p + 3.0 * r);
  // GLSL's smoothstep(.62, 0., x): the mirror of smoothstep(0, .62, x).
  float m = 1.0 - smoothstep(0.0, 0.62, uv.y + 0.12 * (q.x - 0.5));
  float s = g.dark > 0.5 ? 1.0 : 0.85;
  float3 c = mix(g.ground.rgb, g.text.rgb, smoothstep(0.3, 0.9, f) * m * g.intensity * 0.12 * s);
  c = mix(c, g.ink2.rgb, smoothstep(0.15, 0.6, length(r - q)) * m * g.intensity * 0.09 * s);
  c += grain(fc, t_s) * 0.01;
  return c;
}

// Marble: thin veins folding through the ground.
float3 marble(float2 fc, float t_s, constant Gradient &g) {
  float2 p = fc / g.size.y * 1.3;
  float t = t_s * 0.02;
  float2 q = float2(fbm(p + float2(0.0, t)), fbm(p + float2(5.2, 1.3) - t));
  float f = fbm(p + 2.8 * q);
  float v = abs(sin(f * 16.0 + q.x * 6.0));
  float vein = 1.0 - smoothstep(0.0, 0.14, v);
  float s = g.dark > 0.5 ? 1.0 : 0.9;
  float3 c = mix(g.ground.rgb, g.text.rgb, vein * g.intensity * 0.055 * s);
  c = mix(c, g.ink2.rgb, vein * smoothstep(0.5, 0.8, f) * g.intensity * 0.06 * s);
  c += grain(fc, t_s) * 0.008;
  return c;
}

// Terraces: contour steps, each filled a shade deeper, with a hairline between them.
float3 terraces(float2 fc, float t_s, constant Gradient &g) {
  float2 p = fc / g.size.y;
  float t = t_s * 0.02;
  float h = fbm3(p * 0.9 + float2(t, -t * 0.6));
  float k = h * 10.0;
  float fk = fract(k);
  float d0 = min(fk, 1.0 - fk);
  float w = fwidth(k);
  float line = 1.0 - smoothstep(w * 0.35, w * 1.25, d0);
  float band = floor(k) / 10.0;
  float3 c = mix(g.ground.rgb, g.text.rgb, band * g.intensity * (g.dark > 0.5 ? 0.2 : 0.16));
  c = mix(c, g.ink1.rgb, line * g.intensity * (g.dark > 0.5 ? 0.06 : 0.07));
  c += grain(fc, t_s) * (g.dark > 0.5 ? 0.01 : 0.006);
  return c;
}

// Ember pixels: Ember haze's two glows in big dithered pixels, four shades.
float3 ember_pixels(float2 fc, float t_s, constant Gradient &g) {
  float2 cell = floor(fc / g.cell);
  float2 p = cell * g.cell / g.size.y;
  float ar = g.size.x / g.size.y;
  float t = t_s * 0.045;
  float w = (fbm(p * 1.7 + float2(t, -t)) - 0.5) * 0.5;
  float2 a = float2(0.1 + 0.1 * sin(t * 1.3), 0.02 + 0.08 * cos(t * 1.1));
  float2 b = float2(ar - 0.1 + 0.08 * cos(t * 0.8), 1.0 + 0.06 * sin(t * 1.2));
  float da = length(p - a) + w;
  float db = length(p - b) + w * 0.8;
  float v = clamp((exp(-da * da * 2.4) + 0.6 * exp(-db * db * 4.0)) * g.intensity, 0.0, 1.0);
  int ix = int(glmod(cell.x, 4.0)) + int(glmod(cell.y, 4.0)) * 4;
  float th = (BM[ix] + 0.5) / 16.0;
  float q = clamp(floor(v * 3.0 + th), 0.0, 3.0);
  return q < 0.5 ? g.ground.rgb : (q < 1.5 ? g.ink1.rgb : (q < 2.5 ? g.ink2.rgb : g.ink3.rgb));
}

float3 look(float2 fc, float t, constant Gradient &g) {
  if (g.shape < 0.5) {
    return ember(fc, t, g);
  } else if (g.shape < 1.5) {
    return ink(fc, t, g);
  } else if (g.shape < 2.5) {
    return contour(fc, t, g);
  } else if (g.shape < 3.5) {
    return dither(fc, t, g);
  } else if (g.shape < 4.5) {
    return sunrise(fc, t, g);
  } else if (g.shape < 5.5) {
    return low_mist(fc, t, g);
  } else if (g.shape < 6.5) {
    return marble(fc, t, g);
  } else if (g.shape < 7.5) {
    return terraces(fc, t, g);
  }
  return ember_pixels(fc, t, g);
}

float3 to_linear(float3 c) {
  return select(pow((c + 0.055) / 1.055, 2.4), c / 12.92, c <= 0.04045);
}

float3 to_srgb(float3 c) {
  return select(1.055 * pow(c, 1.0 / 2.4) - 0.055, c * 12.92, c <= 0.0031308);
}

// The pixel at `at` in the frame's pixels (counting down from the top left): the look, faded into the look a loop earlier
// over the loop's last seconds, and into the ground in the rounded corners of what holds it (where GPUI can't clip a
// surface round), then held within the luminance muted text stays readable on: only the brightest spots on a dark page,
// the darkest on a light one, change.
float3 shade(float2 at, constant Gradient &g) {
  // `gl_FragCoord` of the canvas: up from the bottom left.
  float2 fc = float2(at.x, g.size.y - at.y);
  float3 color = look(fc, g.time, g);
  if (g.fade > 0.0) {
    color = mix(color, look(fc, g.time_before, g), g.fade);
  }
  float corner = max(g.corner, 1.0);
  float2 from_corner = abs(at - g.size * 0.5) - (g.size * 0.5 - corner);
  float into_corner = length(max(from_corner, 0.0));
  color = mix(color, g.ground.rgb, smoothstep(corner * 0.45, corner, into_corner));

  float3 lin = to_linear(saturate(color));
  float3 ground = to_linear(g.ground.rgb);
  float luma = dot(lin, float3(0.2126, 0.7152, 0.0722));
  float ground_luma = g.bound.z;
  // Luminance is linear in linear light, so a move towards the ground lands exactly on the bound.
  if (luma > g.bound.y) {
    lin = ground + (lin - ground) * (max(g.bound.y - ground_luma, 0.0) / max(luma - ground_luma, 1e-6));
  } else if (luma < g.bound.x) {
    lin = ground + (lin - ground) * (max(ground_luma - g.bound.x, 0.0) / max(ground_luma - luma, 1e-6));
  }
  return to_srgb(lin);
}

// GPUI's surface shader reads BT.601 full range (`surface_fragment` in gpui's shaders.metal).
float luma_of(float3 c) {
  return dot(c, float3(0.299, 0.587, 0.114));
}

fragment float4 gradient_luma(Vertex in [[stage_in]], constant Gradient &g [[buffer(0)]]) {
  float2 at = in.position.xy * (g.size / g.target);
  float3 color = shade(at, g);
  // A half step of dither, so the dark ramps don't band in 8 bits.
  float dither = (h21(in.position.xy + 11.0) - 0.5) / 255.0;
  return float4(luma_of(color) + dither, 0.0, 0.0, 1.0);
}

fragment float4 gradient_chroma(Vertex in [[stage_in]], constant Gradient &g [[buffer(0)]]) {
  float2 at = in.position.xy * (g.size / g.target);
  float3 color = shade(at, g);
  float y = luma_of(color);
  return float4((color.b - y) / 1.772 + 0.5, (color.r - y) / 1.402 + 0.5, 0.0, 1.0);
}

// The frame as one opaque BGRA picture, for the layer Wings draws a backdrop in under the window (`native_backdrop.rs`):
// the same colour, untagged as GPUI's own drawing is, which writes sRGB values as they are.
fragment float4 gradient_rgb(Vertex in [[stage_in]], constant Gradient &g [[buffer(0)]]) {
  float2 at = in.position.xy * (g.size / g.target);
  float3 color = shade(at, g);
  float dither = (h21(in.position.xy + 11.0) - 0.5) / 255.0;
  return float4(saturate(color + dither), 1.0);
}
