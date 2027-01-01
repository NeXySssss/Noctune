// Synchronized with shaders/glass.wgsl (millkivey/liquid-glass physical optics).
struct Material {
    float2 center_;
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
    float3 diameters;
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

struct GlassRim {
    float inset;
    float highlight;
    float halo;
    float line_;
    float light;
};

Texture2D<float4> backdrop : register(t0);
SamplerState filtering : register(s1);
cbuffer GlassParameters : register(b2) { Material material; float2 snapshot_origin; }

struct FragmentInput_fragment {
    float4 position_1 : SV_Position;
};

float4 vertex(uint id : SV_VertexID) : SV_Position {
    return float4(id == 1 ? 3.0 : -1.0, id == 2 ? 3.0 : -1.0, 0.0, 1.0);
}

float3 glass_member(float2 local_p, float2 half_size, float radius_v) {
    float2 q = abs(local_p) - half_size + radius_v;
    float2 arc = max(q, float2(0.0, 0.0));
    float2 normal_v = (q.x > q.y) ? float2(1.0, 0.0) : float2(0.0, 1.0);
    if (dot(arc, arc) > 1e-6) {
        normal_v = normalize(arc);
    }
    return float3(normal_v * sign(local_p), length(arc) + min(max(q.x, q.y), 0.0) - radius_v);
}

float3 continuous_member(float2 local_p, float2 half_size, float radius_v, float3 circular) {
    float2 q = (abs(local_p) - half_size) / radius_v + 1.0;
    bool swap_axes = q.x > q.y;
    float2 p = swap_axes ? q.yx : q;
    float room = swap_axes ? half_size.y : half_size.x;
    float extension = clamp(room / radius_v - 1.0, 0.0, 0.528665);
    if (p.x <= -extension || p.y < 0.30) {
        return circular;
    }

    float2 join = float2(0.368506, 0.925089);
    bool middle = (p.x - join.x) * 0.925089 > (p.y - join.y) * 0.368506;
    float2 a = middle ? join : float2(-extension, 1.0);
    float2 b = middle ? float2(0.627176, 0.83094) : float2(0.04 - 0.24307 * extension, 1.0);
    float2 c = middle ? float2(0.83094, 0.627176) : float2(0.18 - 0.09154 * extension, 1.0);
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
    float2 normal_v = (swap_axes ? n.yx : n) * sign(local_p);
    return float3(normal_v, dot(delta, n) * radius_v);
}

// Algebraic Snell's law refraction over the millkivey/liquid-glass `soft` squircle bevel.
float snell_squircle_bend(float d_in, float bezel, float depth_px, float gap_px, float ior) {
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
    float tan_diff = (sin_a * cos_b - cos_a * sin_b) / max(cos_a * cos_b + sin_a * sin_b, 1e-4);
    return clamp((h * depth_px + gap_px) * tan_diff, 0.0, depth_px);
}

float3 sample_dispersed(float2 pos, float2 aside, float2 uv_scale, float lod, bool has_disp) {
    float2 uv = clamp(pos / uv_scale, float2(0.0, 0.0), float2(1.0, 1.0));
    if (!has_disp) {
        return backdrop.SampleLevel(filtering, uv, lod).rgb;
    }
    float2 uv_r = clamp((pos - aside) / uv_scale, float2(0.0, 0.0), float2(1.0, 1.0));
    float2 uv_b = clamp((pos + aside) / uv_scale, float2(0.0, 0.0), float2(1.0, 1.0));
    float g = backdrop.SampleLevel(filtering, uv, lod).g;
    float r = backdrop.SampleLevel(filtering, uv_r, lod).r;
    float b = backdrop.SampleLevel(filtering, uv_b, lod).b;
    return float3(r, g, b);
}

float3 dark_contrast_regular(float3 wide, float3 detail, float w, float d, bool inactive) {
    float curve = 0.040 * d + 0.358 + (0.339 - 0.145 * w) * w;
    if (inactive) {
        return saturate(curve - 0.025 + 1.141 * (wide - w) + 0.083 * (detail - d));
    }
    return saturate(curve + 1.009 * (wide - w) + 0.236 * (detail - d));
}

float3 glass_saturation(float3 color) {
    if (material.saturation == 1.0 || material.increased_contrast > 0.5) {
        return color;
    }
    float gray = dot(color, float3(0.2126, 0.7152, 0.0722));
    return lerp(float3(gray, gray, gray), color, material.saturation);
}

float3 material_row(float2 uv, float2 dx, float lod) {
    float3 outside = backdrop.SampleLevel(filtering, uv - 3.0 * dx, lod).rgb
                   + backdrop.SampleLevel(filtering, uv + 3.0 * dx, lod).rgb;
    float3 inside = backdrop.SampleLevel(filtering, uv - dx, lod).rgb
                  + backdrop.SampleLevel(filtering, uv + dx, lod).rgb;
    return (outside + 3.0 * inside) * 0.125;
}

GlassRim glass_rim(float distance_v) {
    bool contrast = material.increased_contrast > 0.5;
    float scale_v = material.scale * (contrast ? 1.0 : material.rim_width);
    float highlight_v = contrast ? 1.0 : material.highlight;
    float halo_v = contrast ? 1.0 : material.halo;
    float line_v = saturate(2.8 * (1.12 + distance_v / scale_v));
    float glow = 0.66 * exp(min(distance_v, 0.0) / (2.0 * scale_v));
    GlassRim ret;
    ret.inset = -distance_v / scale_v;
    ret.highlight = highlight_v;
    ret.halo = halo_v;
    ret.line_ = line_v;
    ret.light = max(line_v * highlight_v, glow * halo_v);
    return ret;
}

float3 lifted_edge(float3 lit, float facing, GlassRim rim) {
    float edge = 1.0 - smoothstep(0.65, 1.1, rim.inset);
    float crest = 1.0 - smoothstep(0.25, 1.0, abs(rim.inset - 1.0));
    float3 color = lerp(lit, float3(1.0, 1.0, 1.0), 0.30 * facing * crest * rim.highlight);
    return color * (1.0 - edge * lerp(0.65, (material.dark > 0.5) ? 0.04 : 0.38, facing));
}

float4 active_finish_raw(float4 under, float3 lit, float distance_v, float facing,
                         float regular_mix, float frosted_mix, float mask, bool apply_sat) {
    float coverage = mask;
    float3 color = lit;
    if (material.increased_contrast > 0.5) {
        float2 regular_fit = (material.dark > 0.5) ? float2(0.33419, -2.472 / 255.0)
                                                   : float2(0.38221, 152.344 / 255.0);
        float2 frosted_fit = (material.dark > 0.5) ? float2(0.17025, 19.152 / 255.0)
                                                   : float2(0.18936, 195.239 / 255.0);
        float2 fit = lerp(lerp(float2(0.41967, -7.288 / 255.0), regular_fit, regular_mix),
                          frosted_fit, frosted_mix);
        color = saturate(color * fit.x + fit.y);
        float3 regular_edge = (material.dark > 0.5) ? float3(0.304, 0.671, 0.027)
                                                    : float3(1.0, 0.685, 0.012);
        float3 frosted_edge = (material.dark > 0.5) ? float3(0.317, 0.709, 0.0)
                                                    : float3(1.0, 1.56, 0.0);
        float3 edge = lerp(lerp(float3(0.294, 0.247, 0.086), regular_edge, regular_mix),
                           frosted_edge, frosted_mix);
        color = lerp(color, float3(1.0, 1.0, 1.0),
                     edge.x * facing * exp(min(distance_v, 0.0) / (material.scale * edge.y)));
        coverage = saturate(0.5 - distance_v - edge.z * material.scale);
    }
    float3 out_rgb = apply_sat ? glass_saturation(color) : color;
    return lerp(under, float4(saturate(out_rgb + material.brightness), 1.0), coverage);
}

float4 fragment(FragmentInput_fragment fragmentinput_fragment) : SV_Target0 {
    float4 position = float4(fragmentinput_fragment.position_1.xyz, 1.0 / fragmentinput_fragment.position_1.w);
    float2 screen_px = position.xy;
    position.xy -= snapshot_origin;
    uint tex_w = 0;
    uint tex_h = 0;
    backdrop.GetDimensions(tex_w, tex_h);
    float2 uv_scale = float2(tex_w, tex_h);
    float4 original = backdrop.SampleLevel(filtering, position.xy / uv_scale, 0.0);

    uint flags = uint(max(material.layout_flags, 0.0));
    bool vertical = (flags & 1u) != 0u;
    float2 screen = screen_px - material.center_;
    float2 local_p = vertical ? screen.yx : screen;
    float2 half_size = vertical ? material.half_size.yx : material.half_size;
    bool trio = material.diameters.x > 0.0;
    float2 offset = float2(trio ? 0.0 : material.center_offset, 0.0);
    float2 member_half = half_size - offset;
    float2 relative = local_p + offset;
    float pitch = 2.0 * offset.x / max(material.members - 1.0, 1.0);
    if (material.members > 2.0 && pitch > 0.0) {
        float index = clamp(floor(relative.x / pitch), 0.0, material.members - 2.0);
        relative.x -= index * pitch;
    }
    float radius_v = material.radius;
    float other_radius = radius_v;
    float2 other_half = member_half;
    if (trio) {
        float3 r = material.diameters * 0.5;
        float center_x = r.x - r.z + material.center_offset;
        bool left = local_p.x < center_x;
        radius_v = left ? r.x : r.y;
        other_radius = left ? r.y : r.z;
        member_half = float2(radius_v, radius_v);
        other_half = float2(other_radius, other_radius);
        float start = left ? (r.x - half_size.x) : center_x;
        relative.x = local_p.x - start;
        pitch = (left ? center_x : (half_size.x - r.z)) - start;
    }
    float3 member = glass_member(relative, member_half, radius_v);
    bool continuous = material.members == 1.0 && material.spacing < 0.0 && radius_v > 0.0;
    if (continuous) {
        member = continuous_member(relative, member_half, radius_v, member);
    }
    float distance_v = member.z;
    float2 normal_v = vertical ? member.yx : member.xy;
    if (material.center_offset > 0.0 || trio) {
        float3 other = glass_member(relative - float2(pitch, 0.0), other_half, other_radius);
        radius_v = lerp(radius_v, other_radius,
                        smoothstep(-material.scale, material.scale, member.z - other.z));
        float facing_join = saturate(0.5 - 0.5 * dot(member.xy, other.xy));
        float span = material.spacing * facing_join;
        float h = saturate(1.0 - abs(member.z - other.z) / max(span, 1e-5));
        distance_v = min(member.z, other.z) - 0.25 * span * h * h;
        float2 gradient = float2(ddx(distance_v), ddy(distance_v));
        normal_v = (dot(gradient, gradient) > 1e-6) ? normalize(gradient) : float2(0.0, 1.0);
        distance_v /= clamp(length(gradient), 0.15, 1.0);
    }
    bool group = material.members > 1.0 && material.inactive < 0.5 && material.increased_contrast < 0.5;
    float group_weight = group ? saturate(1.0 - abs(2.0 * material.strength - 1.0)) : 0.0;
    bool button = (flags & 2u) != 0u && material.inactive < 0.5 && material.increased_contrast < 0.5;
    bool minify = material.bend < 0.0;
    bool snell_lens = !minify && material.members > 0.0 && material.inactive < 0.5 && material.increased_contrast < 0.5;
    float coverage = saturate(0.5 - distance_v);
    float4 under = original;
    // Outer silhouette hairline (`millkivey/liquid-glass` shadeAt) + optional group drop shadow.
    if (distance_v > -1.0 && material.members > 0.0 && material.increased_contrast < 0.5 && material.inactive < 0.5) {
        float shadow = 0.0;
        if (distance_v < 1.5 * material.scale) {
            float d_s = distance_v / material.scale + 0.2;
            float shade_amt = (material.dark > 0.5) ? 0.26 : 0.16;
            shadow = shade_amt * exp(-(d_s / 0.55) * (d_s / 0.55));
        }
        if (group_weight > 0.0 && material.group_shadow > 0.0 && distance_v > 0.0) {
            float d = distance_v / material.scale;
            float lower = smoothstep(0.1, 0.8, normal_v.y);
            float fade = 1.0 - smoothstep(-2.0, 5.0, d - 5.0 * normal_v.y);
            float drop_shadow = 0.0125 * material.group_shadow * group_weight * lower * fade * smoothstep(0.0, 1.0, d);
            shadow += (1.0 - shadow) * drop_shadow;
        }
        under = lerp(original, float4(0.0, 0.0, 0.0, 1.0), shadow);
    }
    if (distance_v > 0.5) {
        return under;
    }
    if (material.members == 0.0) {
        float2 uv = position.xy / uv_scale;
        float2 step_uv = (0.25 * material.frost) / uv_scale;
        float2 dx = float2(step_uv.x, 0.0);
        float2 dy = float2(0.0, step_uv.y);
        float lvl = log2(max(material.frost, 1.0));
        float3 outer = material_row(uv - 3.0 * dy, dx, lvl) + material_row(uv + 3.0 * dy, dx, lvl);
        float3 inner = material_row(uv - dy, dx, lvl) + material_row(uv + dy, dx, lvl);
        float3 blurred = (outer + 3.0 * inner) * 0.125;
        float3 face = lerp(glass_saturation(blurred), float3(material.brightness, material.brightness, material.brightness), material.strength);
        return lerp(original, float4(saturate(face), 1.0), coverage);
    }

    float regular_mix = saturate(2.0 * material.strength);
    float frosted_mix = saturate(2.0 * material.strength - 1.0);
    float3 luma = float3(0.2126, 0.7152, 0.0722);

    // Active convex lens: exact algebraic Snell + squircle bevel + tangential dispersion + 16-tap Vogel frost.
    if (snell_lens) {
        float d_in = max(-distance_v, 0.0);
        float short_half = max(min(member_half.x, member_half.y), material.scale);
        float bezel = clamp(0.88 * material.bend, 4.0 * material.scale, short_half);
        float r_dir = min(max(radius_v, bezel), min(member_half.x, member_half.y));
        float2 refract_normal = normal_v;
        if (material.members <= 1.0 && !trio && r_dir > radius_v + 0.25) {
            float3 dir_m = glass_member(relative, member_half, r_dir);
            refract_normal = vertical ? dir_m.yx : dir_m.xy;
        }
        float snell_bend = snell_squircle_bend(d_in, bezel, material.bend, 0.42 * material.bend, 1.5);
        float pull = button ? (0.025 * smoothstep(0.0, bezel, d_in)) : 0.0;
        float2 sample_at = position.xy - refract_normal * snell_bend - screen * pull;

        float disp_band = max(bezel * 0.92, 2.0 * material.scale);
        float disp_fade = 1.0 - smoothstep(0.58, 1.0, d_in / disp_band);
        float disp_px = lerp(2.15, 1.35, regular_mix) * material.scale * disp_fade
                      * saturate(material.bend / max(16.0 * material.scale, 1.0));
        float2 tangent = float2(-refract_normal.y, refract_normal.x);
        float2 aside = tangent * disp_px;
        bool has_disp = disp_px > 0.08;

        float eff_frost = material.frost * lerp(0.45, 1.0, smoothstep(0.0, bezel * 0.75, d_in));
        float3 color = float3(0.0, 0.0, 0.0);
        if (eff_frost < 0.45 * material.scale) {
            color = sample_dispersed(sample_at, aside, uv_scale, 0.0, has_disp);
        } else {
            float lod = log2(max(1.0, eff_frost * 0.55));
            float spread = min(1.35 * eff_frost, 1.45 * material.frost);
            float2 s = float2(spread, 0.0);
            float w_sum = 0.0;
            [unroll]
            for (int i = 0; i < 16; i++) {
                float t = (float(i) + 0.5) / 16.0;
                float w = exp(-2.42 * t);
                float2 tap_pos = sample_at + s * sqrt(t);
                color += sample_dispersed(tap_pos, aside, uv_scale, lod, has_disp) * w;
                w_sum += w;
                s = float2(-0.7374 * s.x + 0.6755 * s.y, -0.6755 * s.x - 0.7374 * s.y);
            }
            color /= max(w_sum, 1e-5);
        }

        float3 vibrant = glass_saturation(color);
        float lum = dot(vibrant, luma);
        float3 veiled;
        if (material.dark > 0.5) {
            float bright_bg = smoothstep(0.22, 0.88, lum);
            float alpha = saturate(lerp(0.06, 0.16, regular_mix) + bright_bg * lerp(0.26, 0.44, regular_mix) + 0.16 * frosted_mix);
            float3 tinted = lerp(vibrant, float3(0.068, 0.075, 0.102), alpha);
            veiled = saturate((tinted - 0.5) * 1.04 + 0.5);
        } else {
            float dark_bg = 1.0 - smoothstep(0.15, 0.75, lum);
            float alpha = saturate(lerp(0.10, 0.24, regular_mix) + dark_bg * lerp(0.14, 0.24, regular_mix) + 0.18 * frosted_mix);
            veiled = saturate(lerp(vibrant, float3(0.96, 0.97, 0.995), alpha));
        }

        GlassRim rim = glass_rim(distance_v);
        float2 light_dir = normalize(float2(-0.3746, -0.9272));
        float f_dir = dot(normal_v, light_dir);
        float lit_dir = ((f_dir > 0.0) ? 1.0 : 0.72) * pow(max(abs(f_dir), 1e-5), 1.6);
        float e = d_in / (material.scale * max(material.rim_width, 0.5));
        float re = (e - 0.72) / 0.62;
        float rg = max(0.0, e - 0.8) / 2.8;
        float rim_line = exp(-(re * re)) * (0.14 + 0.86 * lit_dir);
        float rim_glow = exp(-(rg * rg)) * lit_dir;
        float shine = lerp(0.46, 0.34, regular_mix) * rim.highlight;
        float glow_amt = lerp(0.18, 0.13, regular_mix) * rim.halo;
        float3 irid = float3(1.0 + 0.05 * tangent.x, 1.0, 1.0 - 0.05 * tangent.x);
        float3 rim_tint = lerp(float3(0.75, 0.75, 0.75), veiled * 0.55 + 0.45, 0.5);
        float3 lit = saturate(veiled + irid * rim_tint * (rim_line * shine + rim_glow * glow_amt));
        float facing = pow(max(abs(normal_v.y), 1e-5), 2.4);
        return active_finish_raw(under, lit, distance_v, facing, regular_mix, frosted_mix, coverage, false);
    }

    // Legacy minifying (lifted thumb), inactive, and increased-contrast paths.
    float2 ray = minify ? (screen / max(material.half_size, float2(1.0, 1.0))) : float2(0.0, 0.0);
    float2 sample_at = position.xy - ray * material.bend;
    float frost = material.frost;
    float lod = log2(max(frost, 1.0));
    float spread = frost * (1.0 + 0.5 * group_weight);
    float3 color = float3(0.0, 0.0, 0.0);
    [unroll]
    for (int y = -1; y <= 1; y++) {
        [unroll]
        for (int x = -1; x <= 1; x++) {
            float weight = ((x == 0) ? 2.0 : 1.0) * ((y == 0) ? 2.0 : 1.0) / 16.0;
            float2 uv = clamp((sample_at + float2(float(x), float(y)) * spread) / uv_scale, float2(0.0, 0.0), float2(1.0, 1.0));
            color += weight * backdrop.SampleLevel(filtering, uv, lod).rgb;
        }
    }
    if (material.inactive > 0.5) {
        float3 detail = backdrop.SampleLevel(filtering, clamp(sample_at / uv_scale, float2(0.0, 0.0), float2(1.0, 1.0)),
                                             log2(max(4.0 * material.scale, 1.0))).rgb;
        float w = dot(color, luma);
        float d = dot(detail, luma);
        float3 clear_i;
        float3 regular_i;
        float3 frosted_i;
        if (material.dark > 0.5) {
            clear_i = 0.935 * color - 0.259 * w + 0.110;
            if (material.increased_contrast > 0.5) {
                regular_i = dark_contrast_regular(color, detail, w, d, true);
            } else {
                regular_i = 0.074 * detail + 1.013 * color + 0.026 * d - (0.125 + 0.421 * w) * w + 0.090;
            }
            frosted_i = 0.078 * detail + 0.712 * color - 0.018 * d - (0.358 + 0.160 * w) * w + 0.146;
        } else {
            clear_i = 0.888 * color - 0.246 * w + 0.292;
            regular_i = 0.357 * detail + 0.781 * color - 0.222 * d - (0.358 + 0.046 * w) * w + 0.405;
            frosted_i = 0.161 * detail + 0.557 * color - 0.087 * d - (0.388 + 0.022 * w) * w + 0.678;
        }
        color = lerp(lerp(saturate(clear_i), saturate(regular_i), regular_mix), saturate(frosted_i), frosted_mix);
        if (material.increased_contrast > 0.5) {
            float2 regular_fit = (material.dark > 0.5) ? float2(0.3263, -1.38 / 255.0)
                                                       : float2(0.3527, 156.43 / 255.0);
            float2 frosted_fit = (material.dark > 0.5) ? float2(0.1520, 20.33 / 255.0)
                                                       : float2(0.1696, 198.99 / 255.0);
            float2 fit = lerp(lerp(float2(1.0, 0.0), regular_fit, regular_mix), frosted_fit, frosted_mix);
            color = saturate(color * fit.x + fit.y);
        }
        return lerp(original, float4(saturate(glass_saturation(color) + material.brightness), 1.0), coverage);
    }

    GlassRim rim = glass_rim(distance_v);
    float facing = pow(abs(normal_v.y), 2.4);
    float strength = lerp(1.0, 0.58 - 0.06 * normal_v.y, regular_mix);
    float3 clear = saturate(1.04 * color - 0.15 * dot(color, luma) + 0.16);
    if (minify) {
        clear = 0.90 * color + ((material.dark > 0.5) ? 0.092 : 0.0);
        strength *= 0.20;
    }
    if (regular_mix > 0.0) {
        float3 detail = backdrop.SampleLevel(filtering, clamp(sample_at / uv_scale, float2(0.0, 0.0), float2(1.0, 1.0)), 0.5).rgb;
        float3 regular;
        float3 frosted;
        if (material.dark > 0.5) {
            float wide_luma = dot(color, luma);
            float detail_luma = dot(detail, luma);
            if (material.increased_contrast > 0.5 && !minify) {
                regular = dark_contrast_regular(color, detail, wide_luma, detail_luma, false);
            } else {
                regular = saturate(0.217 * detail + 0.882 * color - 0.083 * detail_luma
                                   + 0.124 - (0.047 + 0.417 * wide_luma) * wide_luma);
            }
            frosted = saturate(0.054 * detail + 0.745 * color - 0.006 * detail_luma
                               + 0.161 - (0.379 + 0.165 * wide_luma) * wide_luma);
            strength = lerp(1.0, lerp(0.249 - 0.034 * normal_v.y, 0.206 - 0.011 * normal_v.y, frosted_mix), regular_mix);
        } else {
            regular = saturate(0.41 * detail + 0.62 * color - 0.14 * dot(detail, luma) - 0.29 * dot(color, luma) + 0.421);
            frosted = saturate(0.177 * detail + 0.514 * color - 0.089 * dot(detail, luma) - 0.353 * dot(color, luma) + 0.704);
        }
        color = lerp(lerp(clear, regular, regular_mix), frosted, frosted_mix);
    } else {
        color = clear;
    }
    color *= 1.0 - 0.06 * (1.0 - facing) * rim.line_;
    float3 lit = lerp(color, float3(1.0, 1.0, 1.0), strength * facing * rim.light);
    if (minify) {
        lit = lifted_edge(lit, facing, rim);
    }
    return active_finish_raw(under, lit, distance_v, facing, regular_mix, frosted_mix, coverage, true);
}
