#include <metal_stdlib>
#include <simd/simd.h>

using namespace metal;

struct GlassMaterial {
  float2 center;
  float2 half_size;
  float radius;
  float scale;
  float bend;
  float frost;
  float strength;
  float dark;
  float inactive;
  float increased_contrast;
  float brightness;
  float center_offset;
  float spacing;
  float members;
  packed_float3 diameters;
  float layout_flags;
  float group_diffusion;
  float rim_width;
  float highlight;
  float halo;
  float saturation;
  float group_falloff;
  float group_filter;
  float group_shadow;
};

struct GlassUniforms {
  GlassMaterial material;
  float2 snapshot_origin;
  float opacity;
  float _pad0;
  float4 paint_rect;
  float2 viewport_size;
  float2 _pad1;
};

struct GlassVertexOut {
  float4 position [[position]];
};

vertex GlassVertexOut glass_vertex(uint vertex_id [[vertex_id]],
                                   constant GlassUniforms &u [[buffer(0)]]) {
  float2 unit = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
  float2 px = mix(u.paint_rect.xy, u.paint_rect.zw, unit);
  float2 ndc = px / max(u.viewport_size, float2(1.0)) * float2(2.0, -2.0) +
               float2(-1.0, 1.0);
  GlassVertexOut out;
  out.position = float4(ndc, 0.0, 1.0);
  return out;
}

static float3 glass_member_sdf(float2 local, float2 half_size, float radius) {
  float2 q = abs(local) - half_size + radius;
  float2 arc = max(q, float2(0.0));
  float2 normal = q.x > q.y ? float2(1.0, 0.0) : float2(0.0, 1.0);
  if (dot(arc, arc) > 1e-6) {
    normal = normalize(arc);
  }
  return float3(normal * sign(local),
                length(arc) + min(max(q.x, q.y), 0.0) - radius);
}

static float3 continuous_member_sdf(float2 local, float2 half_size,
                                    float radius, float3 circular) {
  float2 q = (abs(local) - half_size) / radius + 1.0;
  bool swap_axes = q.x > q.y;
  float2 p = swap_axes ? q.yx : q;
  float room = swap_axes ? half_size.y : half_size.x;
  float extension = clamp(room / radius - 1.0, 0.0, 0.528665);
  if (p.x <= -extension || p.y < 0.30) {
    return circular;
  }

  float2 join = float2(0.368506, 0.925089);
  bool middle = (p.x - join.x) * 0.925089 > (p.y - join.y) * 0.368506;
  float2 a = middle ? join : float2(-extension, 1.0);
  float2 b = middle ? float2(0.627176, 0.83094)
                    : float2(0.04 - 0.24307 * extension, 1.0);
  float2 c = middle ? float2(0.83094, 0.627176)
                    : float2(0.18 - 0.09154 * extension, 1.0);
  float2 d = middle ? join.yx : join;
  float2 u = 3.0 * (b - a);
  float2 v = 3.0 * (c - b) - u;
  float2 w = d - a - u - v;
  float2 chord = d - a;
  float t0 = clamp(dot(p - a, chord) / dot(chord, chord), 0.0, 1.0);
  float2 g0 = u + t0 * (2.0 * v + t0 * 3.0 * w);
  float2 e0 = p - a - t0 * (u + t0 * (v + t0 * w));
  float t1 = clamp(t0 + dot(e0, g0) / dot(g0, g0), 0.0, 1.0);
  float2 g1 = u + t1 * (2.0 * v + t1 * 3.0 * w);
  float2 e1 = p - a - t1 * (u + t1 * (v + t1 * w));
  float t = clamp(t1 + dot(e1, g1) / dot(g1, g1), 0.0, 1.0);
  float2 g = u + t * (2.0 * v + t * 3.0 * w);
  float2 n = normalize(float2(-g.y, g.x));
  float2 delta = p - a - t * (u + t * (v + t * w));
  float2 normal = (swap_axes ? n.yx : n) * sign(local);
  return float3(normal, dot(delta, n) * radius);
}

// Algebraic Snell's law refraction over the millkivey/liquid-glass `soft` squircle bevel.
static float snell_squircle_bend(float d_in, float bezel, float depth_px,
                                 float gap_px, float ior) {
  if (bezel <= 0.0 || depth_px <= 0.0 || d_in >= bezel) {
    return 0.0;
  }
  float t = clamp(max(d_in, 0.0) / bezel, 0.002, 0.999);
  float u = 1.0 - t;
  float u2 = u * u;
  float u4 = u2 * u2;
  float one_minus_u4 = max(1.0 - u4, 1e-5);
  float h = pow(one_minus_u4, 0.25);
  float dh_dt = (u * u2) / pow(one_minus_u4, 0.75);
  float slope = dh_dt * (depth_px / bezel);
  float inv_len = 1.0 / sqrt(1.0 + slope * slope);
  float sin_a = slope * inv_len;
  float cos_a = inv_len;
  float sin_b = sin_a / ior;
  float cos_b = sqrt(max(1.0 - sin_b * sin_b, 1e-6));
  float tan_diff = (sin_a * cos_b - cos_a * sin_b) /
                   max(cos_a * cos_b + sin_a * sin_b, 1e-4);
  return clamp((h * depth_px + gap_px) * tan_diff, 0.0, depth_px);
}

static float3 sample_dispersed(texture2d<float> backdrop, sampler filtering,
                               float2 pos, float2 aside, float2 uv_scale,
                               float lod, bool has_disp) {
  float2 uv = clamp(pos / uv_scale, float2(0.0), float2(1.0));
  if (!has_disp) {
    return backdrop.sample(filtering, uv, level(lod)).rgb;
  }
  float2 uv_r = clamp((pos - aside) / uv_scale, float2(0.0), float2(1.0));
  float2 uv_b = clamp((pos + aside) / uv_scale, float2(0.0), float2(1.0));
  float g = backdrop.sample(filtering, uv, level(lod)).g;
  float r = backdrop.sample(filtering, uv_r, level(lod)).r;
  float b = backdrop.sample(filtering, uv_b, level(lod)).b;
  return float3(r, g, b);
}

static float3 dark_contrast_regular_curve(float3 wide, float3 detail, float w,
                                          float d, bool inactive) {
  float curve = 0.040 * d + 0.358 + (0.339 - 0.145 * w) * w;
  if (inactive) {
    return saturate(curve - 0.025 + 1.141 * (wide - w) + 0.083 * (detail - d));
  }
  return saturate(curve + 1.009 * (wide - w) + 0.236 * (detail - d));
}

static float3 glass_apply_saturation(float3 color,
                                     constant GlassMaterial &material) {
  if (material.saturation == 1.0 || material.increased_contrast > 0.5) {
    return color;
  }
  float gray = dot(color, float3(0.2126, 0.7152, 0.0722));
  return mix(float3(gray), color, material.saturation);
}

static float3 glass_material_row(texture2d<float> backdrop, sampler filtering,
                                 float2 uv, float2 dx, float lod) {
  float3 outside = backdrop.sample(filtering, uv - 3.0 * dx, level(lod)).rgb +
                   backdrop.sample(filtering, uv + 3.0 * dx, level(lod)).rgb;
  float3 inside = backdrop.sample(filtering, uv - dx, level(lod)).rgb +
                  backdrop.sample(filtering, uv + dx, level(lod)).rgb;
  return (outside + 3.0 * inside) * 0.125;
}

struct GlassRim {
  float inset;
  float highlight;
  float halo;
  float line;
  float light;
};

static GlassRim compute_glass_rim(float distance,
                                  constant GlassMaterial &material) {
  bool contrast = material.increased_contrast > 0.5;
  float scale =
      max(material.scale, 1e-4) * (contrast ? 1.0 : max(material.rim_width, 1e-4));
  float highlight = contrast ? 1.0 : material.highlight;
  float halo = contrast ? 1.0 : material.halo;
  float line = saturate(2.8 * (1.12 + distance / scale));
  float glow = 0.66 * exp(min(distance, 0.0) / (2.0 * scale));
  return GlassRim{-distance / scale, highlight, halo, line,
                  max(line * highlight, glow * halo)};
}

static float3 glass_lifted_edge(float3 lit, float facing, GlassRim rim,
                                constant GlassMaterial &material) {
  float edge = 1.0 - smoothstep(0.65, 1.1, rim.inset);
  float crest = 1.0 - smoothstep(0.25, 1.0, abs(rim.inset - 1.0));
  float3 color = mix(lit, float3(1.0), 0.30 * facing * crest * rim.highlight);
  return color *
         (1.0 - edge * mix(0.65, material.dark > 0.5 ? 0.04 : 0.38, facing));
}

static float4 glass_active_finish(float4 under, float3 lit, float distance,
                                  float facing, float regular_mix,
                                  float frosted_mix, float mask,
                                  bool apply_sat,
                                  constant GlassMaterial &material) {
  float coverage = mask;
  float3 color = lit;
  if (material.increased_contrast > 0.5) {
    float2 regular_fit = material.dark > 0.5
                             ? float2(0.33419, -2.472 / 255.0)
                             : float2(0.38221, 152.344 / 255.0);
    float2 frosted_fit = material.dark > 0.5
                             ? float2(0.17025, 19.152 / 255.0)
                             : float2(0.18936, 195.239 / 255.0);
    float2 fit = mix(mix(float2(0.41967, -7.288 / 255.0), regular_fit, regular_mix),
                     frosted_fit, frosted_mix);
    color = saturate(color * fit.x + fit.y);
    float3 regular_edge = material.dark > 0.5
                              ? float3(0.304, 0.671, 0.027)
                              : float3(1.0, 0.685, 0.012);
    float3 frosted_edge = material.dark > 0.5
                              ? float3(0.317, 0.709, 0.0)
                              : float3(1.0, 1.56, 0.0);
    float3 edge = mix(mix(float3(0.294, 0.247, 0.086), regular_edge, regular_mix),
                      frosted_edge, frosted_mix);
    color = mix(color, float3(1.0),
                edge.x * facing *
                    exp(min(distance, 0.0) / (material.scale * edge.y)));
    coverage = saturate(0.5 - distance - edge.z * material.scale);
  }
  float3 out_rgb =
      apply_sat ? glass_apply_saturation(color, material) : color;
  return mix(under, float4(saturate(out_rgb + material.brightness), 1.0),
             coverage);
}

fragment float4 glass_fragment(GlassVertexOut input [[stage_in]],
                               constant GlassUniforms &u [[buffer(0)]],
                               texture2d<float> backdrop [[texture(0)]]) {
  constexpr sampler filtering(coord::normalized, address::clamp_to_edge,
                              filter::linear, mip_filter::linear);
  constant GlassMaterial &material = u.material;
  float2 uv_scale = float2(backdrop.get_width(), backdrop.get_height());
  float2 pixel = input.position.xy - u.snapshot_origin;
  float4 original = backdrop.sample(filtering, pixel / uv_scale, level(0.0));
  uint flags = uint(material.layout_flags);
  bool vertical = (flags & 1u) != 0u;
  float2 screen = input.position.xy - material.center;
  float2 local = vertical ? screen.yx : screen;
  float2 half_size = vertical ? material.half_size.yx : material.half_size;
  float3 diameters = float3(material.diameters);
  bool trio = diameters.x > 0.0;
  float2 offset = float2(trio ? 0.0 : material.center_offset, 0.0);
  float2 member_half = half_size - offset;
  float2 relative = local + offset;
  float pitch = 2.0 * offset.x / max(material.members - 1.0, 1.0);
  if (material.members > 2.0 && pitch > 0.0) {
    float index = clamp(floor(relative.x / pitch), 0.0, material.members - 2.0);
    relative.x -= index * pitch;
  }
  float radius = material.radius;
  float other_radius = radius;
  float2 other_half = member_half;
  if (trio) {
    float3 r = diameters * 0.5;
    float center = r.x - r.z + material.center_offset;
    bool left = local.x < center;
    radius = left ? r.x : r.y;
    other_radius = left ? r.y : r.z;
    member_half = float2(radius);
    other_half = float2(other_radius);
    float start = left ? (r.x - half_size.x) : center;
    relative.x = local.x - start;
    pitch = (left ? center : (half_size.x - r.z)) - start;
  }
  float3 member = glass_member_sdf(relative, member_half, radius);
  bool continuous =
      material.members == 1.0 && material.spacing < 0.0 && radius > 0.0;
  if (continuous) {
    member = continuous_member_sdf(relative, member_half, radius, member);
  }
  float distance = member.z;
  float2 normal = vertical ? member.yx : member.xy;
  if (material.center_offset > 0.0 || trio) {
    float3 other =
        glass_member_sdf(relative - float2(pitch, 0.0), other_half, other_radius);
    radius = mix(radius, other_radius,
                 smoothstep(-material.scale, material.scale, member.z - other.z));
    float facing_join = saturate(0.5 - 0.5 * dot(member.xy, other.xy));
    float span = material.spacing * facing_join;
    float h = saturate(1.0 - abs(member.z - other.z) / max(span, 1e-5));
    distance = min(member.z, other.z) - 0.25 * span * h * h;
    float2 gradient = float2(dfdx(distance), dfdy(distance));
    normal = dot(gradient, gradient) > 1e-6 ? normalize(gradient)
                                            : float2(0.0, 1.0);
    distance /= clamp(length(gradient), 0.15, 1.0);
  }
  bool group = material.members > 1.0 && material.inactive < 0.5 &&
               material.increased_contrast < 0.5;
  float group_weight =
      group ? saturate(1.0 - abs(2.0 * material.strength - 1.0)) : 0.0;
  bool button = (flags & 2u) != 0u && material.inactive < 0.5 &&
                material.increased_contrast < 0.5;
  bool minify = material.bend < 0.0;
  bool snell_lens = !minify && material.members > 0.0 &&
                    material.inactive < 0.5 &&
                    material.increased_contrast < 0.5;
  float coverage = saturate(0.5 - distance);
  float4 under = original;
  float shadow = 0.0;
  // Outer silhouette hairline (`millkivey/liquid-glass` shadeAt) + optional group drop shadow.
  if (distance > -1.0 && material.members > 0.0 &&
      material.increased_contrast < 0.5 && material.inactive < 0.5) {
    if (distance < 1.5 * material.scale) {
      float d_s = distance / material.scale + 0.2;
      float shade_amt = material.dark > 0.5 ? 0.26 : 0.16;
      shadow = shade_amt * exp(-(d_s / 0.55) * (d_s / 0.55));
    }
    if (group_weight > 0.0 && material.group_shadow > 0.0 && distance > 0.0) {
      float d = distance / material.scale;
      float lower = smoothstep(0.1, 0.8, normal.y);
      float fade = 1.0 - smoothstep(-2.0, 5.0, d - 5.0 * normal.y);
      float drop_shadow = 0.0125 * material.group_shadow * group_weight *
                          lower * fade * smoothstep(0.0, 1.0, d);
      shadow += (1.0 - shadow) * drop_shadow;
    }
    under = mix(original, float4(0.0, 0.0, 0.0, 1.0), shadow);
  }
  if (distance > 0.5) {
    if (shadow <= 0.0) {
      discard_fragment();
    }
    return under;
  }
  if (material.members == 0.0) {
    float2 uv = pixel / uv_scale;
    float2 step_uv = 0.25 * material.frost / uv_scale;
    float2 dx = float2(step_uv.x, 0.0);
    float2 dy = float2(0.0, step_uv.y);
    float lvl = log2(max(material.frost, 1.0));
    float3 outer = glass_material_row(backdrop, filtering, uv - 3.0 * dy, dx, lvl) +
                   glass_material_row(backdrop, filtering, uv + 3.0 * dy, dx, lvl);
    float3 inner = glass_material_row(backdrop, filtering, uv - dy, dx, lvl) +
                   glass_material_row(backdrop, filtering, uv + dy, dx, lvl);
    float3 blurred = (outer + 3.0 * inner) * 0.125;
    float3 face = mix(glass_apply_saturation(blurred, material),
                      float3(material.brightness), material.strength);
    return mix(original, float4(saturate(face), 1.0), coverage);
  }

  float regular_mix = saturate(2.0 * material.strength);
  float frosted_mix = saturate(2.0 * material.strength - 1.0);
  float3 luma = float3(0.2126, 0.7152, 0.0722);

  // Active convex lens: exact algebraic Snell + squircle bevel + tangential dispersion + 16-tap Vogel frost.
  if (snell_lens) {
    float d_in = max(-distance, 0.0);
    float short_half = max(min(member_half.x, member_half.y), material.scale);
    float bezel = clamp(0.88 * material.bend, 4.0 * material.scale, short_half);
    float r_dir = min(max(radius, bezel), min(member_half.x, member_half.y));
    float2 refract_normal = normal;
    if (material.members <= 1.0 && !trio && r_dir > radius + 0.25) {
      float3 dir_m = glass_member_sdf(relative, member_half, r_dir);
      refract_normal = vertical ? dir_m.yx : dir_m.xy;
    }
    float snell_bend =
        snell_squircle_bend(d_in, bezel, material.bend, 0.42 * material.bend, 1.5);
    float pull = button ? (0.025 * smoothstep(0.0, bezel, d_in)) : 0.0;
    float2 sample_at = pixel - refract_normal * snell_bend - screen * pull;

    float disp_band = max(bezel * 0.92, 2.0 * material.scale);
    float disp_fade = 1.0 - smoothstep(0.58, 1.0, d_in / disp_band);
    float disp_px = mix(2.15, 1.35, regular_mix) * material.scale * disp_fade *
                    saturate(material.bend / max(16.0 * material.scale, 1.0));
    float2 tangent = float2(-refract_normal.y, refract_normal.x);
    float2 aside = tangent * disp_px;
    bool has_disp = disp_px > 0.08;

    float eff_frost =
        material.frost * mix(0.45, 1.0, smoothstep(0.0, bezel * 0.75, d_in));
    float3 color = float3(0.0);
    if (eff_frost < 0.45 * material.scale) {
      color = sample_dispersed(backdrop, filtering, sample_at, aside, uv_scale,
                               0.0, has_disp);
    } else {
      float lod = log2(max(1.0, eff_frost * 0.55));
      float spread = min(1.35 * eff_frost, 1.45 * material.frost);
      float2 s = float2(spread, 0.0);
      float w_sum = 0.0;
      float2x2 rot = float2x2(float2(-0.7374, -0.6755), float2(0.6755, -0.7374));
      for (int i = 0; i < 16; i++) {
        float t = (float(i) + 0.5) / 16.0;
        float w = exp(-2.42 * t);
        float2 tap_pos = sample_at + s * sqrt(t);
        color += sample_dispersed(backdrop, filtering, tap_pos, aside, uv_scale,
                                  lod, has_disp) *
                 w;
        w_sum += w;
        s = rot * s;
      }
      color /= max(w_sum, 1e-5);
    }

    float3 vibrant = glass_apply_saturation(color, material);
    float lum = dot(vibrant, luma);
    float3 veiled;
    if (material.dark > 0.5) {
      float bright_bg = smoothstep(0.22, 0.88, lum);
      float alpha = saturate(mix(0.06, 0.16, regular_mix) +
                             bright_bg * mix(0.26, 0.44, regular_mix) +
                             0.16 * frosted_mix);
      float3 tinted = mix(vibrant, float3(0.068, 0.075, 0.102), alpha);
      veiled = saturate((tinted - 0.5) * 1.04 + 0.5);
    } else {
      float dark_bg = 1.0 - smoothstep(0.15, 0.75, lum);
      float alpha = saturate(mix(0.10, 0.24, regular_mix) +
                             dark_bg * mix(0.14, 0.24, regular_mix) +
                             0.18 * frosted_mix);
      veiled = saturate(mix(vibrant, float3(0.96, 0.97, 0.995), alpha));
    }

    GlassRim rim = compute_glass_rim(distance, material);
    float2 light_dir = normalize(float2(-0.3746, -0.9272));
    float f_dir = dot(normal, light_dir);
    float lit_dir = (f_dir > 0.0 ? 1.0 : 0.72) * pow(max(abs(f_dir), 1e-5), 1.6);
    float e = d_in / (material.scale * max(material.rim_width, 0.5));
    float re = (e - 0.72) / 0.62;
    float rg = max(0.0, e - 0.8) / 2.8;
    float rim_line = exp(-(re * re)) * (0.14 + 0.86 * lit_dir);
    float rim_glow = exp(-(rg * rg)) * lit_dir;
    float shine = mix(0.46, 0.34, regular_mix) * rim.highlight;
    float glow_amt = mix(0.18, 0.13, regular_mix) * rim.halo;
    float3 irid =
        float3(1.0 + 0.05 * tangent.x, 1.0, 1.0 - 0.05 * tangent.x);
    float3 rim_tint = mix(float3(0.75), veiled * 0.55 + 0.45, 0.5);
    float3 lit =
        saturate(veiled + irid * rim_tint * (rim_line * shine + rim_glow * glow_amt));
    float facing = pow(max(abs(normal.y), 1e-5), 2.4);
    return glass_active_finish(under, lit, distance, facing, regular_mix,
                               frosted_mix, coverage, false, material);
  }

  // Legacy minifying (lifted thumb), inactive, and increased-contrast paths.
  float2 ray = minify ? (screen / max(material.half_size, float2(1.0)))
                      : float2(0.0);
  float2 sample_at = pixel - ray * material.bend;
  float frost = material.frost;
  float lod = log2(max(frost, 1.0));
  float spread = frost * (1.0 + 0.5 * group_weight);
  float3 color = float3(0.0);
  for (int y = -1; y <= 1; y++) {
    for (int x = -1; x <= 1; x++) {
      float weight = (x == 0 ? 2.0 : 1.0) * (y == 0 ? 2.0 : 1.0) / 16.0;
      float2 uv =
          clamp((sample_at + float2(float(x), float(y)) * spread) / uv_scale,
                float2(0.0), float2(1.0));
      color += weight * backdrop.sample(filtering, uv, level(lod)).rgb;
    }
  }
  if (material.inactive > 0.5) {
    float3 detail =
        backdrop
            .sample(filtering,
                    clamp(sample_at / uv_scale, float2(0.0), float2(1.0)),
                    level(log2(max(4.0 * material.scale, 1.0))))
            .rgb;
    float w = dot(color, luma);
    float d = dot(detail, luma);
    float3 clear_i;
    float3 regular_i;
    float3 frosted_i;
    if (material.dark > 0.5) {
      clear_i = 0.935 * color - 0.259 * w + 0.110;
      if (material.increased_contrast > 0.5) {
        regular_i = dark_contrast_regular_curve(color, detail, w, d, true);
      } else {
        regular_i = 0.074 * detail + 1.013 * color + 0.026 * d -
                    (0.125 + 0.421 * w) * w + 0.090;
      }
      frosted_i = 0.078 * detail + 0.712 * color - 0.018 * d -
                  (0.358 + 0.160 * w) * w + 0.146;
    } else {
      clear_i = 0.888 * color - 0.246 * w + 0.292;
      regular_i = 0.357 * detail + 0.781 * color - 0.222 * d -
                  (0.358 + 0.046 * w) * w + 0.405;
      frosted_i = 0.161 * detail + 0.557 * color - 0.087 * d -
                  (0.388 + 0.022 * w) * w + 0.678;
    }
    color = mix(mix(saturate(clear_i), saturate(regular_i), regular_mix),
                saturate(frosted_i), frosted_mix);
    if (material.increased_contrast > 0.5) {
      float2 regular_fit = material.dark > 0.5
                               ? float2(0.3263, -1.38 / 255.0)
                               : float2(0.3527, 156.43 / 255.0);
      float2 frosted_fit = material.dark > 0.5
                               ? float2(0.1520, 20.33 / 255.0)
                               : float2(0.1696, 198.99 / 255.0);
      float2 fit = mix(mix(float2(1.0, 0.0), regular_fit, regular_mix),
                       frosted_fit, frosted_mix);
      color = saturate(color * fit.x + fit.y);
    }
    return mix(
        original,
        float4(saturate(glass_apply_saturation(color, material) +
                        material.brightness),
               1.0),
        coverage);
  }

  GlassRim rim = compute_glass_rim(distance, material);
  float facing = pow(max(abs(normal.y), 1e-5), 2.4);
  float strength = mix(1.0, 0.58 - 0.06 * normal.y, regular_mix);
  float3 clear = saturate(1.04 * color - 0.15 * dot(color, luma) + 0.16);
  if (minify) {
    clear = 0.90 * color + (material.dark > 0.5 ? 0.092 : 0.0);
    strength *= 0.20;
  }
  if (regular_mix > 0.0) {
    float3 detail =
        backdrop
            .sample(filtering,
                    clamp(sample_at / uv_scale, float2(0.0), float2(1.0)),
                    level(0.5))
            .rgb;
    float3 regular;
    float3 frosted;
    if (material.dark > 0.5) {
      float wide_luma = dot(color, luma);
      float detail_luma = dot(detail, luma);
      if (material.increased_contrast > 0.5 && !minify) {
        regular = dark_contrast_regular_curve(color, detail, wide_luma,
                                              detail_luma, false);
      } else {
        regular = saturate(0.217 * detail + 0.882 * color - 0.083 * detail_luma +
                           0.124 - (0.047 + 0.417 * wide_luma) * wide_luma);
      }
      frosted = saturate(0.054 * detail + 0.745 * color - 0.006 * detail_luma +
                         0.161 - (0.379 + 0.165 * wide_luma) * wide_luma);
      strength =
          mix(1.0,
              mix(0.249 - 0.034 * normal.y, 0.206 - 0.011 * normal.y, frosted_mix),
              regular_mix);
    } else {
      regular = saturate(0.41 * detail + 0.62 * color - 0.14 * dot(detail, luma) -
                         0.29 * dot(color, luma) + 0.421);
      frosted = saturate(0.177 * detail + 0.514 * color -
                         0.089 * dot(detail, luma) - 0.353 * dot(color, luma) +
                         0.704);
    }
    color = mix(mix(clear, regular, regular_mix), frosted, frosted_mix);
  } else {
    color = clear;
  }
  color *= 1.0 - 0.06 * (1.0 - facing) * rim.line;
  float3 lit = mix(color, float3(1.0), strength * facing * rim.light);
  if (minify) {
    lit = glass_lifted_edge(lit, facing, rim, material);
  }
  return glass_active_finish(under, lit, distance, facing, regular_mix,
                             frosted_mix, coverage, true, material);
}
