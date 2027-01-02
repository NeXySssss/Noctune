// Shared by the Linux window renderer and the offscreen portability probe. Geometry and lengths are in device pixels.
struct Material {
    center: vec2f,
    half_size: vec2f,
    radius: f32,
    scale: f32,
    bend: f32,
    frost: f32,
    strength: f32,
    dark: f32,
    inactive: f32,
    increased_contrast: f32,
    brightness: f32,
    center_offset: f32,
    spacing: f32,
    members: f32,
    diameters: vec3f,
    layout_flags: f32, // bit 0 vertical, bit 1 standalone button
    group_diffusion: f32,
    rim_width: f32,
    highlight: f32,
    halo: f32,
    saturation: f32,
    group_falloff: f32,
    group_filter: f32,
    group_shadow: f32,
}
@group(0) @binding(0) var backdrop: texture_2d<f32>;
@group(0) @binding(1) var filtering: sampler;
@group(0) @binding(2) var<uniform> material: Material;

@vertex fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corners = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    return vec4f(corners[index], 0, 1);
}

// xy is the outward normal, z is signed distance from this member.
fn glass_member(local: vec2f, half_size: vec2f, radius: f32) -> vec3f {
    let q = abs(local) - half_size + radius;
    let arc = max(q, vec2f(0));
    var normal = select(vec2f(0, 1), vec2f(1, 0), q.x > q.y);
    if dot(arc, arc) > 1e-6 { normal = normalize(arc); }
    return vec3f(normal * sign(local), length(arc) + min(max(q.x, q.y), 0) - radius);
}

// SwiftUI's continuous corner has three cubic segments per quadrant.
// Fold around the diagonal so only a shoulder or the center arc is needed.
// Coordinates are in radii, measured from the circular corner's center.
fn continuous_member(local: vec2f, half_size: vec2f, radius: f32, circular: vec3f) -> vec3f {
    let q = (abs(local) - half_size) / radius + 1.0;
    let swap_axes = q.x > q.y;
    let p = select(q, q.yx, swap_axes);
    let room = select(half_size.x, half_size.y, swap_axes);
    let extension = clamp(room / radius - 1.0, 0.0, 0.528665);
    if p.x <= -extension || p.y < 0.30 { return circular; }

    let join = vec2f(0.368506, 0.925089);
    let middle = (p.x - join.x) * 0.925089 > (p.y - join.y) * 0.368506;
    let a = select(vec2f(-extension, 1.0), join, middle);
    let b = select(vec2f(0.04 - 0.24307 * extension, 1.0), vec2f(0.627176, 0.83094), middle);
    let c = select(vec2f(0.18 - 0.09154 * extension, 1.0), vec2f(0.83094, 0.627176), middle);
    let d = select(join, join.yx, middle);
    // Project onto the cubic, starting at the chord and refining twice.
    let u = 3.0 * (b - a);
    let v = 3.0 * (c - b) - u;
    let w = d - a - u - v;
    let chord = d - a;
    let t0 = clamp(dot(p - a, chord) / dot(chord, chord), 0.0, 1.0);
    let g0 = u + t0 * (2.0 * v + t0 * 3.0 * w);
    let e0 = p - a - t0 * (u + t0 * (v + t0 * w));
    let t1 = clamp(t0 + dot(e0, g0) / dot(g0, g0), 0.0, 1.0);
    let g1 = u + t1 * (2.0 * v + t1 * 3.0 * w);
    let e1 = p - a - t1 * (u + t1 * (v + t1 * w));
    let t = clamp(t1 + dot(e1, g1) / dot(g1, g1), 0.0, 1.0);
    let g = u + t * (2.0 * v + t * 3.0 * w);
    let n = normalize(vec2f(-g.y, g.x));
    let delta = p - a - t * (u + t * (v + t * w));
    let normal = select(n, n.yx, swap_axes) * sign(local);
    return vec3f(normal, dot(delta, n) * radius);
}

// Algebraic Snell's law refraction over the millkivey/liquid-glass `soft` squircle bevel.
// h(t) = (1 - (1 - t)^4)^(1/4), zero trig calls, clamped to `depth_px`.
fn snell_squircle_bend(d_in: f32, bezel: f32, depth_px: f32, gap_px: f32, ior: f32) -> f32 {
    if bezel <= 0.0 || depth_px <= 0.0 || d_in >= bezel { return 0.0; }
    let t = clamp(max(d_in, 0.0) / bezel, 0.002, 0.999);
    let u = 1.0 - t;
    let u2 = u * u;
    let u4 = u2 * u2;
    let one_minus_u4 = max(1.0 - u4, 1e-5);
    let h = pow(one_minus_u4, 0.25);
    let dh_dt = (u * u2) / pow(one_minus_u4, 0.75);
    let slope = dh_dt * (depth_px / bezel);
    let inv_len = 1.0 / sqrt(1.0 + slope * slope);
    let sin_a = slope * inv_len;
    let cos_a = inv_len;
    let sin_b = sin_a / ior;
    let cos_b = sqrt(max(1.0 - sin_b * sin_b, 1e-6));
    let tan_diff = (sin_a * cos_b - cos_a * sin_b) / max(cos_a * cos_b + sin_a * sin_b, 1e-4);
    return clamp((h * depth_px + gap_px) * tan_diff, 0.0, depth_px);
}

// Sample backdrop color with optional tangential RGB chromatic dispersion.
fn sample_dispersed(pos: vec2f, aside: vec2f, uv_scale: vec2f, lod: f32, has_disp: bool) -> vec3f {
    let uv = clamp(pos / uv_scale, vec2f(0.0), vec2f(1.0));
    if !has_disp {
        return textureSampleLevel(backdrop, filtering, uv, lod).rgb;
    }
    let uv_r = clamp((pos - aside) / uv_scale, vec2f(0.0), vec2f(1.0));
    let uv_b = clamp((pos + aside) / uv_scale, vec2f(0.0), vec2f(1.0));
    let g = textureSampleLevel(backdrop, filtering, uv, lod).g;
    let r = textureSampleLevel(backdrop, filtering, uv_r, lod).r;
    let b = textureSampleLevel(backdrop, filtering, uv_b, lod).b;
    return vec3f(r, g, b);
}

// SwiftUI Dark Regular at increased contrast compresses the gray ramp
// independently of color detail. Focus changes the balance of the two samples.
fn dark_contrast_regular(wide: vec3f, detail: vec3f, w: f32, d: f32, inactive: bool) -> vec3f {
    let curve = 0.040 * d + 0.358 + (0.339 - 0.145 * w) * w;
    if (inactive) {
        return saturate(curve - 0.025 + 1.141 * (wide - w) + 0.083 * (detail - d));
    }
    return saturate(curve + 1.009 * (wide - w) + 0.236 * (detail - d));
}

// Increase Contrast retains its measured edge and color response.
fn glass_saturation(color: vec3f) -> vec3f {
    if material.saturation == 1.0 || material.increased_contrast > 0.5 { return color; }
    let gray = dot(color, vec3f(0.2126, 0.7152, 0.0722));
    return mix(vec3f(gray), color, material.saturation);
}

// A separable 1:3:3:1 filter. Half-step taps avoid revisiting the same
// stripe when the requested footprint exceeds the coarsest scene mip.
fn material_row(uv: vec2f, dx: vec2f, lod: f32) -> vec3f {
    let outside = textureSampleLevel(backdrop, filtering, uv - 3.0 * dx, lod).rgb
                + textureSampleLevel(backdrop, filtering, uv + 3.0 * dx, lod).rgb;
    let inside = textureSampleLevel(backdrop, filtering, uv - dx, lod).rgb
               + textureSampleLevel(backdrop, filtering, uv + dx, lod).rgb;
    return (outside + 3.0 * inside) * 0.125;
}

// Shared by the full material and Linux's specialized lifted-thumb shader.
// Only scale reflected light. Keep coverage, sampling and refraction fixed.
struct GlassRim {
    inset: f32,
    highlight: f32,
    halo: f32,
    line: f32,
    light: f32,
}

fn glass_rim(distance: f32) -> GlassRim {
    let contrast = material.increased_contrast > 0.5;
    let scale = max(material.scale * select(material.rim_width, 1.0, contrast), 1e-5);
    let highlight = select(material.highlight, 1.0, contrast);
    let halo = select(material.halo, 1.0, contrast);
    let line = saturate(2.8 * (1.12 + distance / scale));
    let glow = 0.66 * exp(min(distance, 0.0) / (2.0 * scale));
    return GlassRim(-distance / scale, highlight, halo, line, max(line * highlight, glow * halo));
}

fn lifted_edge(lit: vec3f, facing: f32, rim: GlassRim) -> vec3f {
    // The dark side rim opens into a bright reflection along the horizontal edges.
    let edge = 1.0 - smoothstep(0.65, 1.1, rim.inset);
    let crest = 1.0 - smoothstep(0.25, 1.0, abs(rim.inset - 1.0));
    let color = mix(lit, vec3f(1.0), 0.30 * facing * crest * rim.highlight);
    return color * (1.0 - edge * mix(0.65, select(0.38, 0.04, material.dark > 0.5), facing));
}

fn active_finish_raw(under: vec4f, lit: vec3f, distance: f32, facing: f32,
                     regular_mix: f32, frosted_mix: f32, mask: f32, apply_sat: bool) -> vec4f {
    var coverage = mask;
    var color = lit;
    if material.increased_contrast > 0.5 {
        let regular_fit = select(vec2f(0.38221, 152.344/255.0), vec2f(0.33419, -2.472/255.0), material.dark > 0.5);
        let frosted_fit = select(vec2f(0.18936, 195.239/255.0), vec2f(0.17025, 19.152/255.0), material.dark > 0.5);
        let fit = mix(mix(vec2f(0.41967, -7.288/255.0), regular_fit, regular_mix), frosted_fit, frosted_mix);
        color = saturate(color * fit.x + fit.y);
        let regular_edge = select(vec3f(1, 0.685, 0.012), vec3f(0.304, 0.671, 0.027), material.dark > 0.5);
        let frosted_edge = select(vec3f(1, 1.56, 0), vec3f(0.317, 0.709, 0), material.dark > 0.5);
        let edge = mix(mix(vec3f(0.294, 0.247, 0.086), regular_edge, regular_mix), frosted_edge, frosted_mix);
        color = mix(color, vec3f(1), edge.x * facing * exp(min(distance, 0.0) / max(material.scale * edge.y, 1e-5)));
        coverage = saturate(0.5 - distance - edge.z * material.scale);
    }
    let out_rgb = select(color, glass_saturation(color), apply_sat);
    return mix(under, vec4f(saturate(out_rgb + material.brightness), 1), coverage);
}

// The full, ordinary and prewarmed lifted paths share the measured active
// contrast response. The inactive material has its own fit.
fn active_finish(under: vec4f, lit: vec3f, distance: f32, facing: f32,
                 regular_mix: f32, frosted_mix: f32, mask: f32) -> vec4f {
    return active_finish_raw(under, lit, distance, facing, regular_mix, frosted_mix, mask, true);
}

const GLASS_LUMA: vec3f = vec3f(0.2126, 0.7152, 0.0722);

fn safe_uv_scale() -> vec2f {
    return max(vec2f(textureDimensions(backdrop)), vec2f(1.0));
}

// Outer silhouette hairline (`millkivey/liquid-glass` shadeAt) + optional group drop shadow.
fn outer_silhouette_under(original: vec4f, dist: f32, normal: vec2f, group_weight: f32) -> vec4f {
    let mat_scale = max(material.scale, 1e-5);
    var shadow = 0.0;
    if dist < 1.5 * mat_scale {
        let d_s = dist / mat_scale + 0.2;
        let shade_amt = select(0.16, 0.26, material.dark > 0.5);
        shadow = shade_amt * exp(-(d_s / 0.55) * (d_s / 0.55));
    }
    if group_weight > 0.0 && material.group_shadow > 0.0 && dist > 0.0 {
        let d = dist / mat_scale;
        let lower = smoothstep(0.1, 0.8, normal.y);
        let fade = 1.0 - smoothstep(-2.0, 5.0, d - 5.0 * normal.y);
        let drop_shadow = 0.0125 * material.group_shadow * group_weight * lower * fade * smoothstep(0.0, 1.0, d);
        shadow += (1.0 - shadow) * drop_shadow;
    }
    return mix(original, vec4f(0.0, 0.0, 0.0, 1.0), shadow);
}

// Standard material has zero refracting members and no rim or shadow.
fn standard_material(position: vec2f, uv_scale: vec2f, original: vec4f, coverage: f32) -> vec4f {
    let uv = position / uv_scale;
    let step_uv = 0.25 * material.frost / uv_scale;
    let dx = vec2f(step_uv.x, 0.0);
    let dy = vec2f(0.0, step_uv.y);
    let level = log2(max(material.frost, 1.0));
    let outer = material_row(uv - 3.0 * dy, dx, level) + material_row(uv + 3.0 * dy, dx, level);
    let inner = material_row(uv - dy, dx, level) + material_row(uv + dy, dx, level);
    let blurred = (outer + 3.0 * inner) * 0.125;
    let face = mix(glass_saturation(blurred), vec3f(material.brightness), material.strength);
    return mix(original, vec4f(saturate(face), 1.0), coverage);
}

// Active convex lens: exact algebraic Snell + squircle bevel + tangential dispersion + 16-tap Vogel frost.
fn snell_convex_lens(position: vec2f, screen: vec2f, relative: vec2f, member_half: vec2f,
                     radius: f32, vertical: bool, trio: bool, button: bool,
                     dist: f32, normal: vec2f, regular_mix: f32, frosted_mix: f32,
                     coverage: f32, under: vec4f, uv_scale: vec2f) -> vec4f {
    let mat_scale = max(material.scale, 1e-5);
    let d_in = max(-dist, 0.0);
    let short_half = max(min(member_half.x, member_half.y), mat_scale);
    let bezel = clamp(0.88 * material.bend, 4.0 * mat_scale, short_half);
    // Dual-radius anti-crease direction normal so wide bezels bend smoothly across tight corners.
    let r_dir = min(max(radius, bezel), min(member_half.x, member_half.y));
    var refract_normal = normal;
    if material.members <= 1.0 && !trio && r_dir > radius + 0.25 {
        let dir_m = glass_member(relative, member_half, r_dir);
        refract_normal = select(dir_m.xy, dir_m.yx, vertical);
    }
    let snell_bend = snell_squircle_bend(d_in, bezel, material.bend, 0.42 * material.bend, 1.5);
    let pull = select(0.0, 0.025 * smoothstep(0.0, bezel, d_in), button);
    let sample_at = position - refract_normal * snell_bend - screen * pull;

    // Tangential chromatic dispersion strictly along the curved bezel.
    let disp_band = max(bezel * 0.92, 2.0 * mat_scale);
    let disp_fade = 1.0 - smoothstep(0.58, 1.0, d_in / disp_band);
    let disp_px = mix(2.15, 1.35, regular_mix) * mat_scale * disp_fade
                * saturate(material.bend / max(16.0 * mat_scale, 1.0));
    let tangent = vec2f(-refract_normal.y, refract_normal.x);
    let aside = tangent * disp_px;
    let has_disp = disp_px > 0.08;

    // 16-tap Vogel golden-angle spiral Gaussian frost (sharper near the curved bezel rim).
    let eff_frost = material.frost * mix(0.45, 1.0, smoothstep(0.0, bezel * 0.75, d_in));
    var color = vec3f(0.0);
    if eff_frost < 0.45 * mat_scale {
        color = sample_dispersed(sample_at, aside, uv_scale, 0.0, has_disp);
    } else {
        let lod = log2(max(1.0, eff_frost * 0.55));
        let spread = min(1.35 * eff_frost, 1.45 * material.frost);
        var s = vec2f(spread, 0.0);
        var w_sum = 0.0;
        let rot = mat2x2f(vec2f(-0.7374, -0.6755), vec2f(0.6755, -0.7374));
        for (var i = 0; i < 16; i++) {
            let t = (f32(i) + 0.5) / 16.0;
            let w = exp(-2.42 * t);
            let tap_pos = sample_at + s * sqrt(t);
            color += sample_dispersed(tap_pos, aside, uv_scale, lod, has_disp) * w;
            w_sum += w;
            s = rot * s;
        }
        color /= max(w_sum, 1e-5);
    }

    // Optical vibrancy boost BEFORE adaptive dark/light readability veil.
    let vibrant = glass_saturation(color);
    let lum = dot(vibrant, GLASS_LUMA);
    var veiled: vec3f;
    if material.dark > 0.5 {
        let bright_bg = smoothstep(0.22, 0.88, lum);
        let alpha = saturate(mix(0.06, 0.16, regular_mix) + bright_bg * mix(0.26, 0.44, regular_mix) + 0.16 * frosted_mix);
        let tinted = mix(vibrant, vec3f(0.068, 0.075, 0.102), alpha);
        // Subtle midtone contrast lift for crisp liquid-crystal clarity.
        veiled = saturate((tinted - 0.5) * 1.04 + 0.5);
    } else {
        let dark_bg = 1.0 - smoothstep(0.15, 0.75, lum);
        let alpha = saturate(mix(0.10, 0.24, regular_mix) + dark_bg * mix(0.14, 0.24, regular_mix) + 0.18 * frosted_mix);
        veiled = saturate(mix(vibrant, vec3f(0.96, 0.97, 0.995), alpha));
    }

    // Physical millkivey/liquid-glass directional rim lighting (-22 deg key lamp + exit caustic).
    let rim = glass_rim(dist);
    let light_dir = normalize(vec2f(-0.3746, -0.9272));
    let f_dir = dot(normal, light_dir);
    let lit_dir = select(0.72, 1.0, f_dir > 0.0) * pow(max(abs(f_dir), 1e-5), 1.6);
    let e = d_in / (mat_scale * max(material.rim_width, 0.5));
    let re = (e - 0.72) / 0.62;
    let rg = max(0.0, e - 0.8) / 2.8;
    let rim_line = exp(-(re * re)) * (0.14 + 0.86 * lit_dir);
    let rim_glow = exp(-(rg * rg)) * lit_dir;
    let shine = mix(0.46, 0.34, regular_mix) * rim.highlight;
    let glow_amt = mix(0.18, 0.13, regular_mix) * rim.halo;
    let irid = vec3f(1.0 + 0.05 * tangent.x, 1.0, 1.0 - 0.05 * tangent.x);
    let rim_tint = mix(vec3f(0.75), veiled * 0.55 + 0.45, 0.5);
    let lit = saturate(veiled + irid * rim_tint * (rim_line * shine + rim_glow * glow_amt));
    let facing = pow(max(abs(normal.y), 1e-5), 2.4);
    return active_finish_raw(under, lit, dist, facing, regular_mix, frosted_mix, coverage, false);
}

fn legacy_sample(sample_at: vec2f, uv_scale: vec2f, group_weight: f32) -> vec3f {
    let frost = material.frost;
    let lod = log2(max(frost, 1.0));
    let spread = frost * (1.0 + 0.5 * group_weight);
    var color = vec3f(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let weight = select(1.0, 2.0, x == 0) * select(1.0, 2.0, y == 0) / 16.0;
            let uv = clamp((sample_at + vec2f(f32(x), f32(y)) * spread) / uv_scale, vec2f(0.0), vec2f(1.0));
            color += weight * textureSampleLevel(backdrop, filtering, uv, lod).rgb;
        }
    }
    return color;
}

fn legacy_finish(under: vec4f, base_color: vec3f, sample_at: vec2f, uv_scale: vec2f,
                 dist: f32, normal: vec2f, regular_mix: f32, frosted_mix: f32,
                 coverage: f32, minify: bool) -> vec4f {
    var color = base_color;
    let rim = glass_rim(dist);
    let facing = pow(max(abs(normal.y), 1e-5), 2.4);
    var strength = mix(1.0, 0.58 - 0.06 * normal.y, regular_mix);
    var clear = saturate(1.04 * color - 0.15 * dot(color, GLASS_LUMA) + 0.16);
    if minify {
        clear = 0.90 * color + select(0.0, 0.092, material.dark > 0.5);
        strength *= 0.20;
    }
    if regular_mix > 0.0 {
        let detail = textureSampleLevel(backdrop, filtering, clamp(sample_at / uv_scale, vec2f(0.0), vec2f(1.0)), 0.5).rgb;
        var regular: vec3f;
        var frosted: vec3f;
        if material.dark > 0.5 {
            let wide_luma = dot(color, GLASS_LUMA);
            let detail_luma = dot(detail, GLASS_LUMA);
            if material.increased_contrast > 0.5 && !minify {
                regular = dark_contrast_regular(color, detail, wide_luma, detail_luma, false);
            } else {
                regular = saturate(0.217 * detail + 0.882 * color - 0.083 * detail_luma
                                   + 0.124 - (0.047 + 0.417 * wide_luma) * wide_luma);
            }
            frosted = saturate(0.054 * detail + 0.745 * color - 0.006 * detail_luma
                               + 0.161 - (0.379 + 0.165 * wide_luma) * wide_luma);
            strength = mix(1.0, mix(0.249 - 0.034 * normal.y, 0.206 - 0.011 * normal.y, frosted_mix), regular_mix);
        } else {
            regular = saturate(0.41 * detail + 0.62 * color
                                  - 0.14 * dot(detail, GLASS_LUMA) - 0.29 * dot(color, GLASS_LUMA) + 0.421);
            frosted = saturate(0.177 * detail + 0.514 * color
                                  - 0.089 * dot(detail, GLASS_LUMA) - 0.353 * dot(color, GLASS_LUMA) + 0.704);
        }
        color = mix(mix(clear, regular, regular_mix), frosted, frosted_mix);
    } else {
        color = clear;
    }
    color *= 1.0 - 0.06 * (1.0 - facing) * rim.line;
    var lit = mix(color, vec3f(1), strength * facing * rim.light);
    if minify {
        lit = lifted_edge(lit, facing, rim);
    }
    return active_finish(under, lit, dist, facing, regular_mix, frosted_mix, coverage);
}

@fragment fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let uv_scale = safe_uv_scale();
    let original = textureSampleLevel(backdrop, filtering, position.xy / uv_scale, 0.0);
    let flags = u32(material.layout_flags);
    let vertical = (flags & 1u) != 0u;
    let screen = position.xy - material.center;
    let local = select(screen, screen.yx, vertical);
    let half_size = select(material.half_size, material.half_size.yx, vertical);
    let trio = material.diameters.x > 0.0;
    let offset = vec2f(select(material.center_offset, 0.0, trio), 0);
    var member_half = half_size - offset;
    var relative = local + offset;
    var pitch = 2.0 * offset.x / max(material.members - 1.0, 1.0);
    if material.members > 2.0 && pitch > 0.0 {
        let index = clamp(floor(relative.x / pitch), 0.0, material.members - 2.0);
        relative.x -= index * pitch;
    }
    var radius = material.radius;
    var other_radius = radius;
    var other_half = member_half;
    if trio {
        let r = material.diameters * 0.5;
        let center = r.x - r.z + material.center_offset;
        let left = local.x < center;
        radius = select(r.y, r.x, left);
        other_radius = select(r.z, r.y, left);
        member_half = vec2f(radius);
        other_half = vec2f(other_radius);
        let start = select(center, r.x - half_size.x, left);
        relative.x = local.x - start;
        pitch = select(half_size.x - r.z, center, left) - start;
    }
    var member = glass_member(relative, member_half, radius);
    let continuous = material.members == 1.0 && material.spacing < 0.0 && radius > 0.0;
    if continuous {
        member = continuous_member(relative, member_half, radius, member);
    }
    var distance = member.z;
    var normal = select(member.xy, member.yx, vertical);
    if material.center_offset > 0.0 || trio {
        let other = glass_member(relative - vec2f(pitch, 0), other_half, other_radius);
        radius = mix(radius, other_radius, smoothstep(-material.scale, material.scale, member.z - other.z));
        let facing_join = saturate(0.5 - 0.5 * dot(member.xy, other.xy));
        let span = material.spacing * facing_join;
        let h = saturate(1.0 - abs(member.z - other.z) / max(span, 1e-5));
        distance = min(member.z, other.z) - 0.25 * span * h * h;
        let gradient = vec2f(dpdx(distance), dpdy(distance));
        normal = select(vec2f(0, 1), normalize(gradient), dot(gradient, gradient) > 1e-6);
        distance /= clamp(length(gradient), 0.15, 1.0);
    }
    let group = material.members > 1.0 && material.inactive < 0.5 && material.increased_contrast < 0.5;
    let group_weight = select(0.0, saturate(1.0 - abs(2.0 * material.strength - 1.0)), group);
    let button = (flags & 2u) != 0u && material.inactive < 0.5 && material.increased_contrast < 0.5;
    let minify = material.bend < 0.0;
    let snell_lens = !minify && material.members > 0.0 && material.inactive < 0.5 && material.increased_contrast < 0.5;
    let coverage = saturate(0.5 - distance);
    var under = original;
    if distance > -1.0 && material.members > 0.0 && material.increased_contrast < 0.5 && material.inactive < 0.5 {
        under = outer_silhouette_under(original, distance, normal, group_weight);
    }
    if distance > 0.5 { return under; }
    if material.members == 0.0 {
        return standard_material(position.xy, uv_scale, original, coverage);
    }
    let regular_mix = saturate(2.0 * material.strength);
    let frosted_mix = saturate(2.0 * material.strength - 1.0);

    if snell_lens {
        return snell_convex_lens(
            position.xy, screen, relative, member_half, radius, vertical,
            trio, button, distance, normal, regular_mix, frosted_mix, coverage, under, uv_scale
        );
    }

    // Legacy minifying (lifted thumb), inactive, and increased-contrast paths.
    let ray = select(normal * 0.0, screen / max(material.half_size, vec2f(1.0)), minify);
    let sample_at = position.xy - ray * material.bend;
    var color = legacy_sample(sample_at, uv_scale, group_weight);
    if material.inactive > 0.5 {
        let detail = textureSampleLevel(backdrop, filtering, clamp(sample_at / uv_scale, vec2f(0.0), vec2f(1.0)), log2(max(4.0 * material.scale, 1.0))).rgb;
        let w = dot(color, GLASS_LUMA);
        let d = dot(detail, GLASS_LUMA);
        var clear_i: vec3f;
        var regular_i: vec3f;
        var frosted_i: vec3f;
        if material.dark > 0.5 {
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
        color = mix(mix(saturate(clear_i), saturate(regular_i), regular_mix), saturate(frosted_i), frosted_mix);
        if material.increased_contrast > 0.5 {
            let regular_fit = select(vec2f(0.3527, 156.43/255.0), vec2f(0.3263, -1.38/255.0), material.dark > 0.5);
            let frosted_fit = select(vec2f(0.1696, 198.99/255.0), vec2f(0.1520, 20.33/255.0), material.dark > 0.5);
            let fit = mix(mix(vec2f(1, 0), regular_fit, regular_mix), frosted_fit, frosted_mix);
            color = saturate(color * fit.x + fit.y);
        }
        return mix(original, vec4f(saturate(glass_saturation(color) + material.brightness), 1), coverage);
    }
    return legacy_finish(under, color, sample_at, uv_scale, distance, normal, regular_mix, frosted_mix, coverage, minify);
}
