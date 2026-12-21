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
  float scale = material.scale * (contrast ? 1.0 : material.rim_width);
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
                                  constant GlassMaterial &material,
                                  float opacity) {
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
  float4 res = mix(
      under,
      float4(saturate(glass_apply_saturation(color, material) +
                      material.brightness),
             1.0),
      coverage);
  return float4(res.rgb * opacity, res.a * opacity);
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
    float facing = saturate(0.5 - 0.5 * dot(member.xy, other.xy));
    float span = material.spacing * facing;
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
  float rim_weight = button ? 1.0 : group_weight;
  if (continuous && material.inactive < 0.5 &&
      material.increased_contrast < 0.5) {
    rim_weight = saturate(1.0 - abs(2.0 * material.strength - 1.0));
  }
  float coverage = saturate(0.5 - distance);
  float4 under = original;
  if (rim_weight > 0.0 && distance > -0.5) {
    float edge = mix(0.49, material.dark > 0.5 ? 0.015 : 0.14, abs(normal.y));
    if (button && material.dark < 0.5) {
      edge *= 1.0 -
              0.44 *
                  smoothstep(0.55, 0.88,
                             dot(original.rgb, float3(0.2126, 0.7152, 0.0722))) *
                  (1.0 - abs(normal.y));
    }
    float shadow =
        rim_weight * edge * saturate(0.5 + 0.55 * material.scale - distance);
    if (button && abs(normal.y) < 0.75) {
      float3 filtered =
          backdrop
              .sample(filtering, pixel / uv_scale,
                      level(log2(max(1.0, material.scale))))
              .rgb;
      float3 weights = float3(0.2126, 0.7152, 0.0722);
      float level_v = dot(filtered, weights);
      float raw = dot(original.rgb, weights);
      float transmission =
          min(0.30 + 0.46 * level_v,
              material.dark > 0.5 ? (0.66 - 0.19 * level_v) : 1.0);
      float shade = 1.0 - saturate(level_v * transmission / max(raw, 0.001));
      float chroma = max(filtered.r, max(filtered.g, filtered.b)) -
                     min(filtered.r, min(filtered.g, filtered.b));
      float falloff =
          saturate(1.0 + (0.5 - distance) / (0.53 * material.scale));
      float side = (1.0 - smoothstep(0.30, 0.75, abs(normal.y))) *
                   (1.0 - smoothstep(0.02, 0.09, chroma));
      float amount = smoothstep(0.0, 0.35,
                                min(material.strength, 1.0 - material.strength));
      shadow = mix(shadow, shade * falloff * (1.0 - 0.80 * abs(normal.y)),
                   amount * side);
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
    return float4(under.rgb * u.opacity, under.a * u.opacity);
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
    float4 res = mix(original, float4(saturate(face), 1.0), coverage);
    return float4(res.rgb * u.opacity, res.a * u.opacity);
  }
  float depth = saturate(-distance / max(0.55 * radius, material.scale));
  float reach = 1.0 - sqrt(depth * (2.0 - depth));
  if (group_weight > 0.0) {
    float r = trio ? 0.5 * min(diameters.x, min(diameters.y, diameters.z))
                   : radius;
    float t = saturate(-distance / max(0.48 * r, material.scale));
    float bend = min(1.0, 1.07 * r / (45.0 * material.scale));
    if (material.group_falloff > 0.0 && material.bend > 0.0) {
      float largest = 0.5 * max(diameters.x, max(diameters.y, diameters.z));
      float spread = clamp(largest / max(r, material.scale) - 1.0, 0.0, 0.8);
      float tip = spread * (1.0 - smoothstep(0.0, 0.08, t));
      float shoulder =
          smoothstep(0.07, 0.16, t) * (1.0 - smoothstep(0.18, 0.48, t));
      bend = min(1.0,
                 bend * (1.0 + material.group_falloff *
                                   (0.20 * tip - 0.04 * shoulder)));
    }
    reach = mix(reach, bend * (1.0 - sqrt(t * (2.0 - t))), group_weight);
  }
  if (button) {
    float r = min(half_size.x, half_size.y);
    float t = saturate(-distance / max(0.49 * r, material.scale));
    reach = min(1.0, r / (45.0 * material.scale)) * (1.0 - sqrt(t * (2.0 - t)));
  }
  bool capsule = material.members == 1.0 && !button && material.bend > 0.0 &&
                 radius == min(member_half.x, member_half.y) &&
                 material.inactive < 0.5 && material.increased_contrast < 0.5;
  float capsule_weight =
      capsule ? saturate(1.0 - abs(2.0 * material.strength - 1.0)) : 0.0;
  if (capsule && continuous && material.strength < 0.5 &&
      material.bend > 1.25 * radius) {
    float limit = 1.25 * radius / material.bend;
    float t =
        saturate(-distance * sqrt(limit) / max(0.55 * radius, material.scale));
    float clear_reach = limit * (1.0 - sqrt(t * (2.0 - t)));
    reach = mix(clear_reach, reach * radius / material.bend,
                2.0 * material.strength);
  } else if (capsule_weight > 0.0) {
    reach *= mix(1.0, min(1.0, radius / material.bend), capsule_weight);
  }
  bool minify = material.bend < 0.0;
  float2 ray = minify ? (screen / max(material.half_size, float2(1.0)))
                      : (normal * reach);
  float2 sample_at = pixel - ray * material.bend;
  float frost = material.frost;
  if (button) {
    float amount = 1.0 - 0.91 * (1.0 - saturate(2.0 * material.strength - 1.0));
    frost = max(0.45 * material.scale, frost * amount);
    if (material.dark < 0.5) {
      frost = max(frost,
                  0.75 * material.scale * saturate(material.strength / 0.35));
    }
  }
  float lod = log2(max(frost, 1.0));
  float spread = frost * (1.0 + 0.5 * group_weight);
  float3 color = float3(0.0);
  float energy = 0.0;
  float3 chroma_luma = float3(0.0);
  for (int y = -1; y <= 1; y++) {
    for (int x = -1; x <= 1; x++) {
      float weight = (x == 0 ? 2.0 : 1.0) * (y == 0 ? 2.0 : 1.0) / 16.0;
      float2 uv = (sample_at + float2(float(x), float(y)) * spread) / uv_scale;
      float3 tap = backdrop.sample(filtering, uv, level(lod)).rgb;
      color += weight * tap;
      if (group) {
        float3 chroma = tap - dot(tap, float3(1.0 / 3.0));
        energy += weight * dot(chroma, chroma);
        chroma_luma += weight * chroma * dot(tap, float3(0.2126, 0.7152, 0.0722));
      }
    }
  }
  if (material.inactive > 0.5) {
    float3 luma = float3(0.2126, 0.7152, 0.0722);
    float3 detail =
        backdrop
            .sample(filtering, sample_at / uv_scale,
                    level(log2(max(4.0 * material.scale, 1.0))))
            .rgb;
    float w = dot(color, luma);
    float d = dot(detail, luma);
    float3 clear;
    float3 regular;
    float3 frosted;
    if (material.dark > 0.5) {
      clear = 0.935 * color - 0.259 * w + 0.110;
      if (material.increased_contrast > 0.5) {
        regular = dark_contrast_regular_curve(color, detail, w, d, true);
      } else {
        regular = 0.074 * detail + 1.013 * color + 0.026 * d -
                  (0.125 + 0.421 * w) * w + 0.090;
      }
      frosted = 0.078 * detail + 0.712 * color - 0.018 * d -
                (0.358 + 0.160 * w) * w + 0.146;
    } else {
      clear = 0.888 * color - 0.246 * w + 0.292;
      regular = 0.357 * detail + 0.781 * color - 0.222 * d -
                (0.358 + 0.046 * w) * w + 0.405;
      frosted = 0.161 * detail + 0.557 * color - 0.087 * d -
                (0.388 + 0.022 * w) * w + 0.678;
    }
    color = mix(
        mix(saturate(clear), saturate(regular), saturate(2.0 * material.strength)),
        saturate(frosted), saturate(2.0 * material.strength - 1.0));
    if (material.increased_contrast > 0.5) {
      float2 regular_fit = material.dark > 0.5
                               ? float2(0.3263, -1.38 / 255.0)
                               : float2(0.3527, 156.43 / 255.0);
      float2 frosted_fit = material.dark > 0.5
                               ? float2(0.1520, 20.33 / 255.0)
                               : float2(0.1696, 198.99 / 255.0);
      float2 fit = mix(mix(float2(1.0, 0.0), regular_fit,
                           saturate(2.0 * material.strength)),
                       frosted_fit, saturate(2.0 * material.strength - 1.0));
      color = saturate(color * fit.x + fit.y);
    }
    float4 res = mix(
        original,
        float4(saturate(glass_apply_saturation(color, material) +
                        material.brightness),
               1.0),
        saturate(0.5 - distance));
    return float4(res.rgb * u.opacity, res.a * u.opacity);
  }

  GlassRim rim = compute_glass_rim(distance, material);
  float facing = pow(abs(normal.y), 2.4);
  float regular_mix = saturate(2.0 * material.strength);
  float frosted_mix = saturate(2.0 * material.strength - 1.0);
  float strength = mix(1.0, 0.58 - 0.06 * normal.y, regular_mix);
  float3 luma = float3(0.2126, 0.7152, 0.0722);
  float3 clear = saturate(1.04 * color - 0.15 * dot(color, luma) + 0.16);
  bool clear_rim = !button && !group && !minify &&
                   material.increased_contrast < 0.5 && regular_mix < 1.0;
  if (clear_rim) {
    float chroma = max(color.r, max(color.g, color.b)) -
                   min(color.r, min(color.g, color.b));
    clear = mix(clear, saturate(0.955 * color + 0.126),
                1.0 - smoothstep(0.025, 0.18, chroma));
  }
  if (minify) {
    clear = 0.90 * color + (material.dark > 0.5 ? 0.092 : 0.0);
    strength *= 0.20;
  }
  if (regular_mix > 0.0) {
    float range = max(color.r, max(color.g, color.b)) -
                  min(color.r, min(color.g, color.b));
    float tone = dot(color, luma);
    float neutral = (1.0 - smoothstep(0.04, 0.16, range)) *
                    smoothstep(0.10, 0.22, abs(tone - 0.5));
    float detail_lod =
        0.5 + group_weight * neutral * (log2(max(material.scale, 1.0)) - 0.25);
    float group_face =
        group_weight * smoothstep(2.0, 3.0, -distance / material.scale);
    float point_lod = log2(max(material.scale, 1.0));
    detail_lod = mix(detail_lod, max(detail_lod, point_lod), group_face);
    if (group_weight > 0.0 && material.bend > 0.0 &&
        (material.group_filter > 0.0 || material.group_diffusion > 0.0)) {
      float edge =
          group_weight * (1.0 - smoothstep(0.3, 2.0, -distance / material.scale));
      float r_ray = saturate(material.bend / max(radius, material.scale));
      detail_lod = mix(detail_lod, max(detail_lod, point_lod + 0.6),
                       edge * r_ray * material.group_diffusion);
      detail_lod = mix(detail_lod, 1.25 + point_lod, edge * material.group_filter);
    }
    if (button && material.dark < 0.5) {
      detail_lod = log2(max(material.scale, 1.0));
    }
    float3 detail =
        backdrop.sample(filtering, sample_at / uv_scale, level(detail_lod)).rgb;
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
    if (button) {
      float quiet = 1.0 - smoothstep(0.09, 0.22, range);
      float shift = material.dark > 0.5 ? (0.08 * max(tone - 0.5, 0.0))
                                        : (0.15 * (0.52 - tone));
      if (shift < 0.0) {
        shift *= smoothstep(0.8, 2.0, -distance / material.scale);
      }
      regular = saturate(regular + quiet * shift);
      if (material.dark < 0.5) {
        float vivid = smoothstep(0.43, 0.64, range) *
                      (1.0 - smoothstep(0.42, 0.76, tone));
        float dim = smoothstep(0.08, 0.22, range) *
                    (1.0 - smoothstep(0.18, 0.43, tone));
        regular = saturate(regular + max(vivid, dim) *
                                         (0.090 + 0.27 * (color - tone)));
        float level_width = log2(max(4.0 * material.scale, 1.0));
        float2 span = float2(4.0, 3.0) * material.scale;
        float3 low =
            backdrop
                .sample(filtering, (sample_at - span) / uv_scale,
                        level(level_width))
                .rgb;
        float3 high =
            backdrop
                .sample(filtering, (sample_at + span) / uv_scale,
                        level(level_width))
                .rgb;
        float3 field = 0.5 * (low + high);
        float value = dot(field, luma);
        float chroma = max(field.r, max(field.g, field.b)) -
                       min(field.r, min(field.g, field.b));
        float shadow = (1.0 - smoothstep(0.09, 0.22, value)) *
                       smoothstep(0.045, 0.11, chroma) *
                       (1.0 - smoothstep(0.15, 0.26, chroma));
        float textured =
            smoothstep(0.00001, 0.00055, dot(high - low, high - low));
        float mid = smoothstep(0.21, 0.34, value) *
                    (1.0 - smoothstep(0.61, 0.78, value));
        float interior = smoothstep(0.8, 2.4, -distance / material.scale);
        regular = saturate(
            regular + interior * (shadow * (0.062 + 1.25 * (field - value)) +
                                  (0.043 + 0.085 * (field - value)) * mid *
                                      textured));
      }
      float2 center_px = material.center - u.snapshot_origin;
      float2 arm = float2(0.70 * half_size.x, 0.0);
      float broad =
          log2(max(1.0, min(8.0 * material.scale, 0.60 * half_size.y)));
      float3 a = backdrop
                     .sample(filtering, (center_px - arm) / uv_scale, level(broad))
                     .rgb;
      float3 b =
          backdrop.sample(filtering, center_px / uv_scale, level(broad)).rgb;
      float3 c = backdrop
                     .sample(filtering, (center_px + arm) / uv_scale, level(broad))
                     .rgb;
      float3 levels = float3(dot(a, luma), dot(b, luma), dot(c, luma));
      float contrast = max(levels.x, max(levels.y, levels.z)) -
                       min(levels.x, min(levels.y, levels.z));
      float3 field = (a + b + c) / 3.0;
      float chroma = max(field.r, max(field.g, field.b)) -
                     min(field.r, min(field.g, field.b));
      float weight = smoothstep(0.18, 0.48, contrast) *
                     (1.0 - smoothstep(0.06, 0.17, chroma));
      float3 spread_rgb =
          max(abs(a - a.yzx), max(abs(b - b.yzx), abs(c - c.yzx)));
      weight *= 1.0 - smoothstep(0.12, 0.20,
                                 max(spread_rgb.x,
                                     max(spread_rgb.y, spread_rgb.z)));
      float inside = smoothstep(1.0, 2.6, -distance / material.scale);
      float bias = material.dark > 0.5 ? (-0.042 * tone) : (0.058 - 0.024 * tone);
      float saturation =
          max(spread_rgb.x, max(spread_rgb.y, spread_rgb.z));
      float gray = (1.0 - smoothstep(0.006, 0.045, saturation)) *
                   smoothstep(0.025, 0.14, contrast);
      float midtones = smoothstep(0.365, 0.735, tone) *
                       (1.0 - smoothstep(0.79, 1.0, tone));
      float neutral_bias =
          material.dark > 0.5
              ? (-0.118 * midtones - 0.019 * tone)
              : (0.104 * (1.0 - smoothstep(0.025, 0.40, tone)) + 0.007 -
                 0.015 * midtones);
      float correction = mix(weight * bias, neutral_bias, gray);
      regular = saturate(regular + mix(inside, 1.0, gray) * correction);
      float flank =
          gray * abs(normal.x) * (1.0 - smoothstep(0.6, 2.4, -distance / material.scale));
      float soft_lod =
          log2(max(1.0, (material.dark > 0.5 ? 8.0 : 2.5) * material.scale));
      float soft =
          dot(backdrop.sample(filtering, sample_at / uv_scale, level(soft_lod))
                  .rgb,
              luma);
      float inset = -distance / material.scale;
      float sharp = smoothstep(0.0, 1.25, inset);
      float fine = dot(detail, luma);
      float3 left_s =
          backdrop
              .sample(filtering, (center_px - 0.5 * arm) / uv_scale, level(broad))
              .rgb;
      float3 right_s =
          backdrop
              .sample(filtering, (center_px + 0.5 * arm) / uv_scale, level(broad))
              .rgb;
      float3 spread_inner =
          max(abs(left_s - left_s.yzx), abs(right_s - right_s.yzx));
      float chromatic = max(
          saturation, max(spread_inner.x, max(spread_inner.y, spread_inner.z)));
      float low_v = min(
          min(levels.x, levels.y),
          min(levels.z, min(dot(left_s, luma), dot(right_s, luma))));
      float high_v = max(
          max(levels.x, levels.y),
          max(levels.z, max(dot(left_s, luma), dot(right_s, luma))));
      float exposure = dot((a + b + c + left_s + right_s) * 0.2, luma);
      float neutral_field =
          1.0 - smoothstep(0.006, 0.045, max(chromatic, range));
      float bright = smoothstep(0.39, 0.47, exposure) *
                     smoothstep(0.19, 0.27, low_v) *
                     smoothstep(0.54, 0.63, high_v) *
                     smoothstep(0.055, 0.15, high_v - low_v) * neutral_field;
      float response =
          material.dark > 0.5
              ? (0.076 + tone * (1.35 + tone * (-1.176 + 0.386 * tone)) +
                 0.40 * (fine - tone))
              : (0.83 + tone * (-0.32 + 0.51 * tone) + 0.38 * (fine - tone));
      regular = mix(regular, float3(response) + (regular - dot(regular, luma)),
                    bright * inside);
      float edge_tone =
          material.dark > 0.5
              ? (0.19 + 0.23 * soft + 0.15 * (1.0 - sharp) +
                 mix(0.08, 0.32, sharp) * fine)
              : (0.76 + 0.15 * soft + mix(-0.20, 0.07, sharp) * fine);
      float broad_bias =
          material.dark > 0.5
              ? (0.68 * (0.12 + 0.62 * soft - dot(regular, luma)))
              : (0.36 * (soft - tone));
      regular = saturate(
          regular +
          flank * mix(float3(broad_bias), float3(edge_tone) - regular, 0.65));
      float shoulder = smoothstep(0.13, 0.84, inset);
      float glint =
          material.dark > 0.5
              ? (0.385 - 0.108 * shoulder + (0.205 + 0.18 * shoulder) * fine)
              : (0.815 - 0.12 * shoulder + (-0.07 + 0.25 * shoulder) * fine);
      float field_light = smoothstep(0.18, 0.40, exposure) *
                          smoothstep(0.095, 0.23, high_v - low_v) *
                          neutral_field;
      float reflectance =
          field_light * abs(normal.x) * (1.0 - smoothstep(0.8, 1.9, inset));
      regular = mix(regular, float3(glint), reflectance);
      if (reflectance > 0.0 && inset < 1.30 && material.bend > 0.0) {
        float outward = min(
            material.bend,
            max(0.0, min(half_size.x, half_size.y) + 5.0 * distance));
        float3 reflected =
            backdrop
                .sample(filtering, (pixel + normal * outward) / uv_scale,
                        level(broad))
                .rgb;
        float gain =
            (material.dark > 0.5 ? 0.30 : 0.43) * saturate(1.0 - inset / 1.30);
        regular += float3((dot(reflected, luma) - 0.43) * gain * reflectance *
                          rim.highlight);
      }
      coverage = saturate(coverage -
                          0.10 * regular_mix * (1.0 - frosted_mix) *
                              reflectance * (1.0 - smoothstep(0.05, 0.35, inset)));
      coverage = saturate(coverage -
                          0.078 * regular_mix * (1.0 - frosted_mix) * flank *
                              (1.0 - smoothstep(0.10, 0.40, inset)));
    }
    if (group) {
      float interior = saturate(-distance / (12.0 * material.scale));
      float3 chroma = regular - dot(regular, luma);
      float3 correction =
          material.dark > 0.5
              ? (0.03 * chroma + (-1.25 + 3.0 * interior) / 255.0)
              : (0.12 * chroma + (-7.0 + 3.0 * interior) / 255.0);
      float3 contrast = detail - color;
      float amount = smoothstep(0.0025, 0.04, dot(contrast, contrast));
      float d = dot(detail, luma);
      float w = dot(color, luma);
      float3 textured =
          material.dark > 0.5
              ? (0.72 * detail - 0.30 * d - 0.07 * color + 0.14 * w + 0.228)
              : (0.61 * detail - 0.39 * d + 0.58 * color - 0.22 * w + 0.453);
      float3 rich =
          material.dark > 0.5
              ? (0.48 * detail - 0.12 * d + 0.62 * color - 0.30 * w + 0.126)
              : (1.04 * detail - 0.56 * d + 0.17 * color - 0.03 * w + 0.438);
      float3 mean_chroma = color - dot(color, float3(1.0 / 3.0));
      float variance = energy - dot(mean_chroma, mean_chroma);
      float uniform_hue = 1.0 - smoothstep(0.008, 0.026, variance);
      textured = mix(textured, rich, uniform_hue * smoothstep(0.22, 0.35, range));
      amount = mix(amount, smoothstep(0.0002, 0.005, dot(contrast, contrast)),
                   neutral);
      float ink = material.dark > 0.5 ? (0.42 * d + 0.185) : (0.32 * d + 0.69);
      textured =
          mix(textured, ink + 0.7 * (detail - d) + 0.4 * (color - w), neutral);
      regular = saturate(mix(regular + correction, textured, amount));
      if (material.dark > 0.5) {
        float dim = 1.0 - smoothstep(0.28, 0.42, w);
        float texture_weight =
            uniform_hue * smoothstep(0.0002, 0.002, variance);
        float gain = dim * texture_weight * smoothstep(0.10, 0.22, range) *
                     (1.0 - smoothstep(0.28, 0.40, range));
        regular = saturate(regular + gain * (0.32 * mean_chroma - 0.018));
      }
      float3 delta_chroma = contrast - dot(contrast, float3(1.0 / 3.0));
      float isolated =
          uniform_hue * (1.0 - neutral) *
          smoothstep(0.007, 0.055, dot(delta_chroma, delta_chroma));
      float polarity = 0.54 * smoothstep(0.08, 0.32, d - w) -
                       0.27 * smoothstep(0.08, 0.32, w - d);
      regular = saturate(regular + (material.dark > 0.5 ? -1.0 : 1.0) *
                                       isolated * polarity *
                                       (contrast - 0.68 * (d - w)));
      float3 covariance = chroma_luma - mean_chroma * w;
      float muted = uniform_hue * (1.0 - smoothstep(0.06, 0.26, range));
      float3 tint = (material.dark > 0.5 ? -6.0 : 4.0) * muted * covariance;
      regular =
          saturate(regular + group_face * clamp(tint, float3(-0.08), float3(0.08)));
      float extent = material.group_diffusion > 0.0 ? 2.0 : 1.1;
      if (group_weight > 0.0 && rim.inset < extent && material.bend > 0.0 &&
          rim.highlight > 0.0) {
        float outward = min(material.bend, 0.70 * radius);
        float broad = log2(max(1.0, 8.0 * material.scale));
        float3 reflected =
            backdrop
                .sample(filtering, (pixel + normal * outward) / uv_scale,
                        level(broad))
                .rgb;
        float3 delta = reflected - detail;
        float level_v = dot(delta, luma);
        float gain = material.dark > 0.5 ? 0.21 : (0.16 - 0.09 * neutral);
        float agreement = 1.0 - smoothstep(0.003, 0.012, variance);
        float3 diffuse = -0.10 * (regular - dot(regular, luma));
        float3 response =
            mix(diffuse, gain * level_v + 0.34 * (delta - level_v), agreement);
        float amount_r = saturate(material.bend / max(radius, material.scale));
        float weight_r = (1.0 - smoothstep(0.2, 1.1, rim.inset)) *
                         rim.highlight * amount_r;
        float3 reflection = weight_r * response;
        if (material.group_diffusion > 0.0) {
          float3 bounce = reflected - color;
          float light = dot(bounce, luma);
          float3 fill = material.dark > 0.5
                            ? (0.10 * bounce)
                            : (0.14 * light + 0.17 * (bounce - light));
          float shoulder = (1.0 - smoothstep(0.0, 2.0, rim.inset)) * agreement *
                           (1.0 - neutral);
          float ink_v =
              neutral * smoothstep(0.0, 0.02, abs(w - d) + abs(level_v));
          float crest = ink_v * (material.dark > 0.5 ? 0.036 : -0.004) *
                        (1.0 - smoothstep(0.3, 0.9, rim.inset));
          reflection += material.group_diffusion * rim.highlight * amount_r *
                        (shoulder * fill + crest);
        }
        regular = saturate(regular + reflection);
      }
    }
    color = mix(mix(clear, regular, regular_mix), frosted, frosted_mix);
  } else {
    color = clear;
  }
  if (!continuous && capsule_weight > 0.0) {
    rim_weight = capsule_weight * (1.0 - smoothstep(1.0, 2.0, rim.inset));
  }
  float3 face_color = color;
  color *= 1.0 - 0.06 * (1.0 - rim_weight) * (1.0 - facing) * rim.line;
  float3 lit = mix(color, float3(1.0), strength * facing * rim.light);
  if (material.increased_contrast > 0.5 && !minify && regular_mix < 1.0) {
    float inset = max(-distance / material.scale, 0.0);
    float crest = facing * saturate(2.0 * (1.05 - inset));
    float halo = 0.25 * facing * facing * exp(-0.5 * inset);
    float3 reflection = face_color + (0.02 + 0.40 * face_color) * crest + halo;
    float weight = (1.0 - regular_mix) * saturate(2.0 * (1.75 - inset));
    lit = mix(lit, reflection, weight);
  } else if (clear_rim) {
    float n = abs(normal.y);
    float n2 = n * n;
    float n8 = n2 * n2 * n2 * n2;
    float shift = 0.53 * smoothstep(0.84, 0.99, n) * (1.0 - smoothstep(0.99, 1.0, n));
    float inset = rim.inset - shift;
    float crest = 0.5 * n2 * (1.0 + n8) * saturate(2.0 * (1.05 - inset));
    float3 peak = (float3(0.315) + 0.565 * face_color) * crest;
    float3 halo =
        (float3(0.064) + 0.47 * min(face_color, float3(1.0) - face_color)) *
        n8 * exp(-max(inset, 0.0) / 2.0);
    lit = mix(saturate(face_color + max(peak * rim.highlight, halo * rim.halo)),
              lit, regular_mix);
    coverage =
        saturate(0.5 - distance - shift * material.scale * (1.0 - regular_mix));
    float shadow = 0.57 * (1.0 - n) * (1.0 - n) * (1.0 - regular_mix);
    under = mix(original, float4(0.0, 0.0, 0.0, 1.0), shadow);
  }
  if (material.increased_contrast > 0.5 && material.dark < 0.5 && !minify) {
    float weight = regular_mix * (1.0 - frosted_mix) *
                   saturate(4.0 * (2.0 - rim.inset));
    float inset = max(rim.inset, 0.0);
    float3 crest = (0.125 + 0.22 * face_color) * saturate(2.0 * (1.12 - inset));
    float3 halo = (0.03 + 0.175 * face_color) * exp(-0.5 * inset);
    float3 reflection = face_color + facing * facing * facing * (crest + halo);
    lit = mix(lit, reflection, weight);
    facing *= 1.0 - weight;
  }
  if (rim_weight > 0.0) {
    float inset = max(rim.inset, 0.0);
    float peak =
        material.dark > 0.5 ? (0.36 - 0.025 * normal.y) : 0.245;
    if (button) {
      peak = material.dark > 0.5 ? 0.47 : 0.31;
    }
    float reflection =
        peak * normal.y * normal.y * saturate(2.5 * (1.10 - inset));
    float halo = (material.dark > 0.5 ? 0.16 : 0.11) * facing * facing *
                 exp(-inset / 3.0);
    float3 tint = (material.dark > 0.5 && !button)
                      ? mix(color, float3(0.42), 0.28)
                      : color;
    if (continuous) {
      float chroma = max(color.r, max(color.g, color.b)) -
                     min(color.r, min(color.g, color.b));
      float gray = 1.0 - smoothstep(0.015, 0.105, chroma);
      float roundness =
          1.0 - smoothstep(1.0, 1.55, max(member_half.x, member_half.y) / radius);
      float coarse = saturate(2.0 - material.scale);
      float level_v = material.dark > 0.5 ? 0.009 : -0.020;
      float compact = material.dark > 0.5 ? (gray * roundness) : 0.0;
      coverage += 0.42 * coarse * compact * coverage * (1.0 - coverage);
      float n2 = normal.y * normal.y;
      color += float3(gray * level_v - compact * 0.008 * saturate(2.5 - inset));
      tint = mix(tint, color, gray);
      peak = material.dark > 0.5 ? 0.58 : 0.35;
      float neutral_peak = material.dark > 0.5 ? (0.54 - 0.13 * roundness)
                                               : (0.37 - 0.13 * roundness);
      peak = mix(peak, neutral_peak * (1.0 - 0.17 * coarse * (1.0 - roundness)),
                 gray);
      reflection =
          peak * normal.y * normal.y *
          saturate(2.0 * (1.05 + 0.11 * gray * roundness - inset));
      reflection *= mix(1.0, n2, compact);
      halo = (material.dark > 0.5 ? 0.21 : 0.095) * facing * facing *
             exp(-inset / 2.1) * mix(1.0, n2, compact);
    }
    if (button && material.dark > 0.5) {
      float chroma = max(color.r, max(color.g, color.b)) -
                     min(color.r, min(color.g, color.b));
      tint = mix(float3(0.55), color, smoothstep(0.04, 0.24, chroma));
      reflection = peak * normal.y * normal.y * saturate(2.0 * (1.04 - inset));
    }
    lit = mix(
        lit,
        saturate(color + tint * max(reflection * rim.highlight, halo * rim.halo)),
        rim_weight);
  }
  if (minify) {
    lit = glass_lifted_edge(lit, facing, rim, material);
  }
  return glass_active_finish(under, lit, distance, facing, regular_mix,
                             frosted_mix, coverage, material, u.opacity);
}
