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
    let scale = material.scale * select(material.rim_width, 1.0, contrast);
    let highlight = select(material.highlight, 1.0, contrast);
    let halo = select(material.halo, 1.0, contrast);
    let line = saturate(2.8 * (1.12 + distance / scale));
    let glow = 0.66 * exp(min(distance, 0) / (2 * scale));
    return GlassRim(-distance / scale, highlight, halo, line, max(line * highlight, glow * halo));
}

fn lifted_edge(lit: vec3f, facing: f32, rim: GlassRim) -> vec3f {
    // The dark side rim opens into a bright reflection along the horizontal edges.
    let edge = 1.0 - smoothstep(0.65, 1.1, rim.inset);
    let crest = 1.0 - smoothstep(0.25, 1.0, abs(rim.inset - 1.0));
    let color = mix(lit, vec3f(1.0), 0.30 * facing * crest * rim.highlight);
    return color * (1.0 - edge * mix(0.65, select(0.38, 0.04, material.dark > 0.5), facing));
}

// The full, ordinary and prewarmed lifted paths share the measured active
// contrast response. The inactive material has its own fit.
fn active_finish(under: vec4f, lit: vec3f, distance: f32, facing: f32,
                 regular_mix: f32, frosted_mix: f32, mask: f32) -> vec4f {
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
        color = mix(color, vec3f(1), edge.x * facing * exp(min(distance, 0.0) / (material.scale * edge.y)));
        coverage = saturate(0.5 - distance - edge.z * material.scale);
    }
    return mix(under, vec4f(saturate(glass_saturation(color) + material.brightness), 1), coverage);
}

// Linux CPU adapters use the ordinary path only for active standalone lenses.
// scripts/ordinary_shader.py strips marked blocks before module creation.
// Keep shared calibration outside those blocks (including lifted lenses).
override ordinary_surface: bool = false;

@fragment fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let uv_scale = vec2f(textureDimensions(backdrop));
    let original = textureSampleLevel(backdrop, filtering, position.xy / uv_scale, 0.0);
    let flags = u32(material.layout_flags);
    let vertical = (flags & 1u) != 0u;
    let screen = position.xy - material.center;
    let local = select(screen, screen.yx, vertical);
    let half_size = select(material.half_size, material.half_size.yx, vertical);
    // Uniform groups carry a half-span. Explicit circles carry the middle shift instead.
    let trio = !ordinary_surface && material.diameters.x > 0.0;
    let offset = vec2f(select(material.center_offset, 0.0, trio), 0);
    var member_half = half_size - offset;
    // Evaluate the adjacent pair, independent of the total number of tools.
    var relative = local + offset;
    // @general-only
    var pitch = 2.0 * offset.x / max(material.members - 1.0, 1.0);
    if material.members > 2.0 && pitch > 0.0 {
        let index = clamp(floor(relative.x / pitch), 0.0, material.members - 2.0);
        relative.x -= index * pitch;
    }
    // @end-general
    var radius = material.radius;
    // @general-only
    var other_radius = radius;
    var other_half = member_half;
    if trio {
        // The outer circles touch opposite ends. Only the middle moves with the gap difference.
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
    // @end-general
    var member = glass_member(relative, member_half, radius);
    // A single lens has no join. Negative spacing requests continuous corners.
    let continuous = material.members == 1.0 && material.spacing < 0.0 && radius > 0.0;
    if continuous {
        member = continuous_member(relative, member_half, radius, member);
    }
    var distance = member.z;
    var normal = select(member.xy, member.yx, vertical);
    // @general-only
    if !ordinary_surface && (material.center_offset > 0.0 || trio) {
        let other = glass_member(relative - vec2f(pitch, 0), other_half, other_radius);
        // Keep lens depth continuous across the join, with lighting in screen coordinates.
        radius = mix(radius, other_radius, smoothstep(-material.scale, material.scale, member.z - other.z));
        // Scale the smooth minimum's support as well as its depth. This cancels the
        // slope discontinuity where the two distances tie, even on oblique edges.
        let facing = saturate(0.5 - 0.5 * dot(member.xy, other.xy));
        let span = material.spacing * facing;
        let h = saturate(1.0 - abs(member.z - other.z) / max(span, 1e-5));
        distance = min(member.z, other.z) - 0.25 * span * h * h;
        let gradient = vec2f(dpdx(distance), dpdy(distance));
        normal = select(vec2f(0, 1), normalize(gradient), dot(gradient, gradient) > 1e-6);
        // Restore a pixel-wide antialiased contour near the saddle between members.
        distance /= clamp(length(gradient), 0.15, 1.0);
    }
    // @end-general
    let group = !ordinary_surface && material.members > 1.0 && material.inactive < 0.5 && material.increased_contrast < 0.5;
    let group_weight = select(0.0, saturate(1.0 - abs(2.0 * material.strength - 1.0)), group);
    let button = !ordinary_surface && (flags & 2u) != 0u && material.inactive < 0.5 && material.increased_contrast < 0.5;
    // Continuous Regular glass keeps the backdrop hue in the narrow crest.
    var rim_weight = select(group_weight, 1.0, button);
    if continuous && material.inactive < 0.5 && material.increased_contrast < 0.5 {
        rim_weight = saturate(1.0 - abs(2.0 * material.strength - 1.0));
    }
    // The outside keyline is strongest on vertical sides. Only the uncovered fraction shows.
    var coverage = saturate(0.5 - distance);
    var under = original;
    if rim_weight > 0.0 && distance > -0.5 {
        var edge = mix(0.49, select(0.14, 0.015, material.dark > 0.5), abs(normal.y));
        if button && material.dark < 0.5 {
            edge *= 1.0 - 0.44 * smoothstep(0.55, 0.88, dot(original.rgb, vec3f(0.2126, 0.7152, 0.0722))) * (1.0 - abs(normal.y));
        }
        var shadow = rim_weight * edge * saturate(0.5 + 0.55 * material.scale - distance);
        // @general-only
        if button && abs(normal.y) < 0.75 {
            // A neutral keyline transmits the local one-point average. Convert
            // that target back to shadow opacity over the sharp background.
            let filtered = textureSampleLevel(backdrop, filtering, position.xy / uv_scale, log2(max(1.0, material.scale))).rgb;
            let weights = vec3f(0.2126, 0.7152, 0.0722);
            let level = dot(filtered, weights);
            let raw = dot(original.rgb, weights);
            let transmission = min(0.30 + 0.46 * level, select(1.0, 0.66 - 0.19 * level, material.dark > 0.5));
            let shade = 1.0 - saturate(level * transmission / max(raw, 0.001));
            let chroma = max(filtered.r, max(filtered.g, filtered.b)) - min(filtered.r, min(filtered.g, filtered.b));
            let falloff = saturate(1.0 + (0.5 - distance) / (0.53 * material.scale));
            let side = (1.0 - smoothstep(0.30, 0.75, abs(normal.y))) * (1.0 - smoothstep(0.02, 0.09, chroma));
            let amount = smoothstep(0.0, 0.35, min(material.strength, 1.0 - material.strength));
            shadow = mix(shadow, shade * falloff * (1.0 - 0.80 * abs(normal.y)), amount * side);
        }
        // @end-general
        if group_weight > 0.0 && material.group_shadow > 0.0 && distance > 0.0 {
            // The lower contour casts downwards even on vertical toolbars.
            // Leave the narrow keyline intact and fade out by 10 logical points.
            let d = distance / material.scale;
            let lower = smoothstep(0.1, 0.8, normal.y);
            let fade = 1.0 - smoothstep(-2.0, 5.0, d - 5.0 * normal.y);
            let drop_shadow = 0.0125 * material.group_shadow * group_weight * lower * fade * smoothstep(0.0, 1.0, d);
            shadow += (1.0 - shadow) * drop_shadow;
        }
        under = mix(original, vec4f(0, 0, 0, 1), shadow);
    }
    if distance > 0.5 { return under; }
    // Standard material has zero refracting members and no rim or shadow.
    if material.members == 0.0 {
        let uv = position.xy / uv_scale;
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
    let depth = saturate(-distance / max(0.55 * radius, material.scale));
    var reach = 1 - sqrt(depth * (2 - depth));
    // @general-only
    if group_weight > 0.0 {
        // A shared Regular toolbar bends near the edge on the scale of its smallest circle.
        let sizes = material.diameters;
        let r = select(radius, 0.5 * min(sizes.x, min(sizes.y, sizes.z)), trio);
        let t = saturate(-distance / max(0.48 * r, material.scale));
        var bend = min(1.0, 1.07 * r / (45.0 * material.scale));
        if material.group_falloff > 0.0 && material.bend > 0.0 {
            // Mixed circles share a little of the largest radius at the very edge.
            let largest = 0.5 * max(sizes.x, max(sizes.y, sizes.z));
            let spread = clamp(largest / max(r, material.scale) - 1.0, 0.0, 0.8);
            let tip = spread * (1.0 - smoothstep(0.0, 0.08, t));
            let shoulder = smoothstep(0.07, 0.16, t) * (1.0 - smoothstep(0.18, 0.48, t));
            bend = min(1.0, bend * (1.0 + material.group_falloff * (0.20 * tip - 0.04 * shoulder)));
        }
        reach = mix(reach, bend * (1.0 - sqrt(t * (2.0 - t))), group_weight);
    }
    // The bend of a standalone button tracks its height, including the square-ended sizes.
    if button {
        let r = min(half_size.x, half_size.y);
        let t = saturate(-distance / max(0.49 * r, material.scale));
        reach = min(1.0, r / (45.0 * material.scale)) * (1.0 - sqrt(t * (2.0 - t)));
    }
    // @end-general
    let capsule = material.members == 1.0 && !button && material.bend > 0.0
        && radius == min(member_half.x, member_half.y) && material.inactive < 0.5 && material.increased_contrast < 0.5;
    let capsule_weight = select(0.0, saturate(1.0 - abs(2.0 * material.strength - 1.0)), capsule);
    if capsule && continuous && material.strength < 0.5 && material.bend > 1.25 * radius {
        // Clear has a shorter edge ray and a broader transition into the flat face.
        let limit = 1.25 * radius / material.bend;
        let t = saturate(-distance * sqrt(limit) / max(0.55 * radius, material.scale));
        let clear_reach = limit * (1.0 - sqrt(t * (2.0 - t)));
        reach = mix(clear_reach, reach * radius / material.bend, 2.0 * material.strength);
    } else if capsule_weight > 0.0 {
        // At Regular strength a small capsule samples at most one cap radius away.
        reach *= mix(1.0, min(1.0, radius / material.bend), capsule_weight);
    }
    // Negative bend specifies outward displacement at the edge of a minifying lens.
    let minify = material.bend < 0.0;
    let ray = select(normal * reach, screen / max(material.half_size, vec2f(1.0)), minify);
    let sample_at = position.xy - ray * material.bend;
    // Keep the sharper response of small controls at the default glass strength.
    var frost = material.frost;
    // @general-only
    if button {
        let amount = 1.0 - 0.91 * (1.0 - saturate(2.0 * material.strength - 1.0));
        frost = max(0.45 * material.scale, frost * amount);
        if material.dark < 0.5 { frost = max(frost, 0.75 * material.scale * saturate(material.strength / 0.35)); }
    }
    // @end-general
    let lod = log2(max(frost, 1));
    let spread = frost * (1.0 + 0.5 * group_weight);
    var color = vec3f(0);
    var energy = 0.0;
    // @general-only
    var chroma_luma = vec3f(0.0);
    // @end-general
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let weight = select(1., 2., x == 0) * select(1., 2., y == 0) / 16.;
            let uv = (sample_at + vec2f(f32(x), f32(y)) * spread) / uv_scale;
            let tap = textureSampleLevel(backdrop, filtering, uv, lod).rgb;
            color += weight * tap;
            // @general-only
            if group {
                let chroma = tap - dot(tap, vec3f(1.0 / 3.0));
                energy += weight * dot(chroma, chroma);
                chroma_luma += weight * chroma * dot(tap, vec3f(0.2126, 0.7152, 0.0722));
            }
            // @end-general
        }
    }
    // @general-only
    if !ordinary_surface && material.inactive > 0.5 {
        let luma = vec3f(0.2126, 0.7152, 0.0722);
        let detail = textureSampleLevel(backdrop, filtering, sample_at / uv_scale, log2(max(4.0 * material.scale, 1.0))).rgb;
        let w = dot(color, luma);
        let d = dot(detail, luma);
        var clear: vec3f;
        var regular: vec3f;
        var frosted: vec3f;
        if material.dark > 0.5 {
            clear = 0.935 * color - 0.259 * w + 0.110;
            if (material.increased_contrast > 0.5) {
                regular = dark_contrast_regular(color, detail, w, d, true);
            } else {
                regular = 0.074 * detail + 1.013 * color + 0.026 * d - (0.125 + 0.421 * w) * w + 0.090;
            }
            frosted = 0.078 * detail + 0.712 * color - 0.018 * d - (0.358 + 0.160 * w) * w + 0.146;
        } else {
            clear = 0.888 * color - 0.246 * w + 0.292;
            regular = 0.357 * detail + 0.781 * color - 0.222 * d - (0.358 + 0.046 * w) * w + 0.405;
            frosted = 0.161 * detail + 0.557 * color - 0.087 * d - (0.388 + 0.022 * w) * w + 0.678;
        }
        color = mix(mix(saturate(clear), saturate(regular), saturate(2.0 * material.strength)),
                    saturate(frosted), saturate(2.0 * material.strength - 1.0));
        if material.increased_contrast > 0.5 {
            let regular_fit = select(vec2f(0.3527, 156.43/255.0), vec2f(0.3263, -1.38/255.0), material.dark > 0.5);
            let frosted_fit = select(vec2f(0.1696, 198.99/255.0), vec2f(0.1520, 20.33/255.0), material.dark > 0.5);
            let fit = mix(mix(vec2f(1, 0), regular_fit, saturate(2.0 * material.strength)),
                          frosted_fit, saturate(2.0 * material.strength - 1.0));
            color = saturate(color * fit.x + fit.y);
        }
        return mix(original, vec4f(saturate(glass_saturation(color) + material.brightness), 1), saturate(0.5 - distance));
    }
    // @end-general
    let rim = glass_rim(distance);
    var facing = pow(abs(normal.y), 2.4);
    let regular_mix = saturate(2.0 * material.strength);
    let frosted_mix = saturate(2.0 * material.strength - 1.0);
    var strength = mix(1., 0.58 - 0.06 * normal.y, regular_mix);
    let luma = vec3f(0.2126, 0.7152, 0.0722);
    var clear = saturate(1.04 * color - 0.15 * dot(color, luma) + 0.16);
    let clear_rim = !button && !group && !minify && material.increased_contrast < 0.5 && regular_mix < 1.0;
    if clear_rim {
        // The SwiftUI gray ramp retains more contrast than the colored chart.
        let chroma = max(color.r, max(color.g, color.b)) - min(color.r, min(color.g, color.b));
        clear = mix(clear, saturate(0.955 * color + 0.126), 1.0 - smoothstep(0.025, 0.18, chroma));
    }
    if minify {
        clear = 0.90 * color + select(0.0, 0.092, material.dark > 0.5);
        strength *= 0.20;
    }
    if regular_mix > 0. {
        // Broaden fine strokes over light and dark paper without softening colored boundaries.
        let range = max(color.r, max(color.g, color.b)) - min(color.r, min(color.g, color.b));
        let tone = dot(color, luma);
        let neutral = (1.0 - smoothstep(0.04, 0.16, range)) * smoothstep(0.10, 0.22, abs(tone - 0.5));
        var detail_lod = 0.5 + group_weight * neutral * (log2(max(material.scale, 1.0)) - 0.25);
        // @general-only
        // Filter the interior over at least one logical point. Keep the
        // calibrated detail ray and independent edge filter on the outer rim.
        let group_face = group_weight * smoothstep(2.0, 3.0, -distance / material.scale);
        let point_lod = log2(max(material.scale, 1.0));
        detail_lod = mix(detail_lod, max(detail_lod, point_lod), group_face);
        if group_weight > 0.0 && material.bend > 0.0 && (material.group_filter > 0.0 || material.group_diffusion > 0.0) {
            // Broaden the footprint where the refracted ray moves fastest.
            // A flat lens needs no extra filtering. Preserve the explicit filter endpoint.
            let edge = group_weight * (1.0 - smoothstep(0.3, 2.0, -distance / material.scale));
            let ray = saturate(material.bend / max(radius, material.scale));
            detail_lod = mix(detail_lod, max(detail_lod, point_lod + 0.6), edge * ray * material.group_diffusion);
            detail_lod = mix(detail_lod, 1.25 + point_lod, edge * material.group_filter);
        }
        if button && material.dark < 0.5 { detail_lod = log2(max(material.scale, 1.0)); }
        // @end-general
        let detail = textureSampleLevel(backdrop, filtering, sample_at / uv_scale, detail_lod).rgb;
        var regular: vec3f;
        var frosted: vec3f;
        if material.dark > 0.5 {
            let wide_luma = dot(color, luma);
            let detail_luma = dot(detail, luma);
            if (material.increased_contrast > 0.5 && !minify) {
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
                                  - 0.14 * dot(detail, luma) - 0.29 * dot(color, luma) + 0.421);
            frosted = saturate(0.177 * detail + 0.514 * color
                                  - 0.089 * dot(detail, luma) - 0.353 * dot(color, luma) + 0.704);
        }
        // @general-only
        if button {
            // Small glass faces compress the tonal extremes of quiet backdrops.
            let quiet = 1.0 - smoothstep(0.09, 0.22, range);
            var shift = select(0.15 * (0.52 - tone), 0.08 * max(tone - 0.5, 0.0), material.dark > 0.5);
            // Leave the pale outer reflection intact as the bright face darkens.
            if shift < 0.0 { shift *= smoothstep(0.8, 2.0, -distance / material.scale); }
            regular = saturate(regular + quiet * shift);
            if material.dark < 0.5 {
                let vivid = smoothstep(0.43, 0.64, range) * (1.0 - smoothstep(0.42, 0.76, tone));
                let dim = smoothstep(0.08, 0.22, range) * (1.0 - smoothstep(0.18, 0.43, tone));
                regular = saturate(regular + max(vivid, dim) * (0.090 + 0.27 * (color - tone)));
                // Estimate local color from a broader neighborhood. A per-pixel
                // contrast gate shimmers as fine detail crosses the sampling grid.
                let level_width = log2(max(4.0 * material.scale, 1.0));
                let span = vec2f(4.0, 3.0) * material.scale;
                let low = textureSampleLevel(backdrop, filtering, (sample_at - span) / uv_scale, level_width).rgb;
                let high = textureSampleLevel(backdrop, filtering, (sample_at + span) / uv_scale, level_width).rgb;
                let field = 0.5 * (low + high);
                let value = dot(field, luma);
                let chroma = max(field.r, max(field.g, field.b)) - min(field.r, min(field.g, field.b));
                let shadow = (1.0 - smoothstep(0.09, 0.22, value)) * smoothstep(0.045, 0.11, chroma)
                             * (1.0 - smoothstep(0.15, 0.26, chroma));
                let textured = smoothstep(0.00001, 0.00055, dot(high - low, high - low));
                let mid = smoothstep(0.21, 0.34, value) * (1.0 - smoothstep(0.61, 0.78, value));
                let interior = smoothstep(0.8, 2.4, -distance / material.scale);
                regular = saturate(regular + interior * (shadow * (0.062 + 1.25 * (field - value))
                                   + (0.043 + 0.085 * (field - value)) * mid * textured));
            }
            // Broad neutral edges change the apparent brightness of the entire
            // button. Sample across its face so moving detail can't toggle the fit.
            let arm = vec2f(0.70 * half_size.x, 0.0);
            let broad = log2(max(1.0, min(8.0 * material.scale, 0.60 * half_size.y)));
            let a = textureSampleLevel(backdrop, filtering, (material.center - arm) / uv_scale, broad).rgb;
            let b = textureSampleLevel(backdrop, filtering, material.center / uv_scale, broad).rgb;
            let c = textureSampleLevel(backdrop, filtering, (material.center + arm) / uv_scale, broad).rgb;
            let levels = vec3f(dot(a, luma), dot(b, luma), dot(c, luma));
            let contrast = max(levels.x, max(levels.y, levels.z)) - min(levels.x, min(levels.y, levels.z));
            let field = (a + b + c) / 3.0;
            let chroma = max(field.r, max(field.g, field.b)) - min(field.r, min(field.g, field.b));
            var weight = smoothstep(0.18, 0.48, contrast) * (1.0 - smoothstep(0.06, 0.17, chroma));
            // Opposing hues can average to gray. Keep a saturated part of the
            // backdrop from being mistaken for a neutral edge.
            let spread_rgb = max(abs(a - a.yzx), max(abs(b - b.yzx), abs(c - c.yzx)));
            weight *= 1.0 - smoothstep(0.12, 0.20, max(spread_rgb.x, max(spread_rgb.y, spread_rgb.z)));
            let inside = smoothstep(1.0, 2.6, -distance / material.scale);
            let bias = select(0.058 - 0.024 * tone, -0.042 * tone, material.dark > 0.5);
            // Match the neutral tone curve and displaced side sample in Metal.
            let saturation = max(spread_rgb.x, max(spread_rgb.y, spread_rgb.z));
            let gray = (1.0 - smoothstep(0.006, 0.045, saturation)) * smoothstep(0.025, 0.14, contrast);
            let midtones = smoothstep(0.365, 0.735, tone) * (1.0 - smoothstep(0.79, 1.0, tone));
            let neutral_bias = select(0.104 * (1.0 - smoothstep(0.025, 0.40, tone)) + 0.007 - 0.015 * midtones,
                                      -0.118 * midtones - 0.019 * tone, material.dark > 0.5);
            let correction = mix(weight * bias, neutral_bias, gray);
            regular = saturate(regular + mix(inside, 1.0, gray) * correction);
            let flank = gray * abs(normal.x) * (1.0 - smoothstep(0.6, 2.4, -distance / material.scale));
            let soft_lod = log2(max(1.0, select(2.5, 8.0, material.dark > 0.5) * material.scale));
            let soft = dot(textureSampleLevel(backdrop, filtering, sample_at / uv_scale, soft_lod).rgb, luma);
            // Blend reflected detail into the broad sample at the silhouette.
            let inset = -distance / material.scale;
            let sharp = smoothstep(0.0, 1.25, inset);
            let fine = dot(detail, luma);
            // Use the same face-wide exposure as Metal, independent of the refracted ray.
            let left = textureSampleLevel(backdrop, filtering, (material.center - 0.5 * arm) / uv_scale, broad).rgb;
            let right = textureSampleLevel(backdrop, filtering, (material.center + 0.5 * arm) / uv_scale, broad).rgb;
            let spread_inner = max(abs(left - left.yzx), abs(right - right.yzx));
            let chromatic = max(saturation, max(spread_inner.x, max(spread_inner.y, spread_inner.z)));
            let low = min(min(levels.x, levels.y), min(levels.z, min(dot(left, luma), dot(right, luma))));
            let high = max(max(levels.x, levels.y), max(levels.z, max(dot(left, luma), dot(right, luma))));
            let exposure = dot((a + b + c + left + right) * 0.2, luma);
            let neutral_field = 1.0 - smoothstep(0.006, 0.045, max(chromatic, range));
            let bright = smoothstep(0.39, 0.47, exposure) * smoothstep(0.19, 0.27, low)
                       * smoothstep(0.54, 0.63, high) * smoothstep(0.055, 0.15, high - low)
                       * neutral_field;
            let response = select(0.83 + tone * (-0.32 + 0.51 * tone) + 0.38 * (fine - tone),
                                  0.076 + tone * (1.35 + tone * (-1.176 + 0.386 * tone)) + 0.40 * (fine - tone),
                                  material.dark > 0.5);
            regular = mix(regular, vec3f(response) + (regular - dot(regular, luma)), bright * inside);
            let edge_tone = select(0.76 + 0.15 * soft + mix(-0.20, 0.07, sharp) * fine,
                                   0.19 + 0.23 * soft + 0.15 * (1.0 - sharp) + mix(0.08, 0.32, sharp) * fine,
                                   material.dark > 0.5);
            let broad_bias = select(0.36 * (soft - tone), 0.68 * (0.12 + 0.62 * soft - dot(regular, luma)), material.dark > 0.5);
            regular = saturate(regular + flank * mix(vec3f(broad_bias), vec3f(edge_tone) - regular, 0.65));
            // Fine detail is reflected more strongly just inside the silhouette.
            let shoulder = smoothstep(0.13, 0.84, inset);
            let glint = select(0.815 - 0.12 * shoulder + (-0.07 + 0.25 * shoulder) * fine,
                               0.385 - 0.108 * shoulder + (0.205 + 0.18 * shoulder) * fine, material.dark > 0.5);
            // The highlight sees a broad patch outside the silhouette as well
            // as the inward ray. Its exposure stays stable as narrow bars pass.
            let field_light = smoothstep(0.18, 0.40, exposure) * smoothstep(0.095, 0.23, high - low) * neutral_field;
            let reflectance = field_light * abs(normal.x) * (1.0 - smoothstep(0.8, 1.9, inset));
            regular = mix(regular, vec3f(glint), reflectance);
            if reflectance > 0.0 && inset < 1.30 && material.bend > 0.0 {
                let outward = min(material.bend, max(0.0, min(half_size.x, half_size.y) + 5.0 * distance));
                let reflected = textureSampleLevel(backdrop, filtering, (position.xy + normal * outward) / uv_scale, broad).rgb;
                let gain = select(0.43, 0.30, material.dark > 0.5) * saturate(1.0 - inset / 1.30);
                regular += vec3f((dot(reflected, luma) - 0.43) * gain * reflectance * rim.highlight);
            }
            coverage = saturate(coverage - 0.10 * regular_mix * (1.0 - frosted_mix)
                                * reflectance * (1.0 - smoothstep(0.05, 0.35, inset)));
            coverage = saturate(coverage - 0.078 * regular_mix * (1.0 - frosted_mix)
                                * flank * (1.0 - smoothstep(0.10, 0.40, inset)));
        }
        // Active Regular toolbars: fit side falloff on flat colors and detail on shifted stripes.
        if group {
            let interior = saturate(-distance / (12.0 * material.scale));
            let chroma = regular - dot(regular, luma);
            let correction = select(0.12 * chroma + (-7.0 + 3.0 * interior) / 255.0,
                                    0.03 * chroma + (-1.25 + 3.0 * interior) / 255.0, material.dark > 0.5);
            let contrast = detail - color;
            // Retain the solid material on quiet backdrops. Fine detail follows the displaced sample.
            var amount = smoothstep(0.0025, 0.04, dot(contrast, contrast));
            let d = dot(detail, luma);
            let w = dot(color, luma);
            var textured = select(0.61 * detail - 0.39 * d + 0.58 * color - 0.22 * w + 0.453,
                                  0.72 * detail - 0.30 * d - 0.07 * color + 0.14 * w + 0.228, material.dark > 0.5);
            // Saturated surrounds contribute more broad color in dark mode and finer detail in light mode.
            let rich = select(1.04 * detail - 0.56 * d + 0.17 * color - 0.03 * w + 0.438,
                              0.48 * detail - 0.12 * d + 0.62 * color - 0.30 * w + 0.126, material.dark > 0.5);
            // Keep the original response where several different hues cross the lens.
            let mean_chroma = color - dot(color, vec3f(1.0 / 3.0));
            let variance = energy - dot(mean_chroma, mean_chroma);
            let uniform_hue = 1.0 - smoothstep(0.008, 0.026, variance);
            textured = mix(textured, rich, uniform_hue * smoothstep(0.22, 0.35, range));
            amount = mix(amount, smoothstep(0.0002, 0.005, dot(contrast, contrast)), neutral);
            let ink = select(0.32 * d + 0.69, 0.42 * d + 0.185, material.dark > 0.5);
            textured = mix(textured, ink + 0.7 * (detail - d) + 0.4 * (color - w), neutral);
            regular = saturate(mix(regular + correction, textured, amount));
            // Preserve broad color through repeated filtering in dim, textured regions.
            // Flat fills and boundaries with opposing hues keep their calibrated response.
            if material.dark > 0.5 {
                let dim = 1.0 - smoothstep(0.28, 0.42, w);
                let texture_weight = uniform_hue * smoothstep(0.0002, 0.002, variance);
                let gain = dim * texture_weight * smoothstep(0.10, 0.22, range) * (1.0 - smoothstep(0.28, 0.40, range));
                regular = saturate(regular + gain * (0.32 * mean_chroma - 0.018));
            }
            // The same narrow highlight carries more color in Aqua and less in Dark Aqua.
            // Compare local chroma to the broad sample, preserving paper and multi-hue edges.
            let delta_chroma = contrast - dot(contrast, vec3f(1.0 / 3.0));
            let isolated = uniform_hue * (1.0 - neutral) * smoothstep(0.007, 0.055, dot(delta_chroma, delta_chroma));
            let polarity = 0.54 * smoothstep(0.08, 0.32, d - w) - 0.27 * smoothstep(0.08, 0.32, w - d);
            regular = saturate(regular + select(1.0, -1.0, material.dark > 0.5) * isolated * polarity * (contrast - 0.68 * (d - w)));
            // A bright and a dark patch can average to grey. Recover the
            // chroma of the brighter patch in Aqua and the darker one in Dark
            // Aqua from the covariance of the same nine blur samples.
            let covariance = chroma_luma - mean_chroma * w;
            let muted = uniform_hue * (1.0 - smoothstep(0.06, 0.26, range));
            let tint = select(4.0, -6.0, material.dark > 0.5) * muted * covariance;
            regular = saturate(regular + group_face * clamp(tint, vec3f(-0.08), vec3f(0.08)));
            // Diffusion extends the existing outward ray across the shoulder.
            let extent = select(1.1, 2.0, material.group_diffusion > 0.0);
            if group_weight > 0.0 && rim.inset < extent && material.bend > 0.0 && rim.highlight > 0.0 {
                let outward = min(material.bend, 0.70 * radius);
                let broad = log2(max(1.0, 8.0 * material.scale));
                let reflected = textureSampleLevel(backdrop, filtering, (position.xy + normal * outward) / uv_scale, broad).rgb;
                let delta = reflected - detail;
                let level = dot(delta, luma);
                let gain = select(0.16 - 0.09 * neutral, 0.21, material.dark > 0.5);
                // Where opposing hues meet, soften the refracted color instead
                // of moving a second colored edge across the original stripe.
                let agreement = 1.0 - smoothstep(0.003, 0.012, variance);
                let diffuse = -0.10 * (regular - dot(regular, luma));
                let response = mix(diffuse, gain * level + 0.34 * (delta - level), agreement);
                let amount = saturate(material.bend / max(radius, material.scale));
                let weight = (1.0 - smoothstep(0.2, 1.1, rim.inset)) * rim.highlight * amount;
                var reflection = weight * response;
                if material.group_diffusion > 0.0 {
                    // Both broad samples see the same color on a flat field.
                    // Fade across opposing hues and reserve a narrower crest for ink.
                    let bounce = reflected - color;
                    let light = dot(bounce, luma);
                    let fill = select(0.14 * light + 0.17 * (bounce - light), 0.10 * bounce, material.dark > 0.5);
                    let shoulder = (1.0 - smoothstep(0.0, 2.0, rim.inset)) * agreement * (1.0 - neutral);
                    let ink = neutral * smoothstep(0.0, 0.02, abs(w - d) + abs(level));
                    let crest = ink * select(-0.004, 0.036, material.dark > 0.5) * (1.0 - smoothstep(0.3, 0.9, rim.inset));
                    reflection += material.group_diffusion * rim.highlight * amount * (shoulder * fill + crest);
                }
                regular = saturate(regular + reflection);
            }
        }
        // @end-general
        color = mix(mix(clear, regular, regular_mix), frosted, frosted_mix);
    } else {
        color = clear;
    }
    if !continuous && capsule_weight > 0.0 {
        // Keep the hue of the face in the outer two points of the reflection.
        rim_weight = capsule_weight * (1.0 - smoothstep(1.0, 2.0, rim.inset));
    }
    let face_color = color;
    color *= 1.0 - 0.06 * (1.0 - rim_weight) * (1.0 - facing) * rim.line;
    var lit = mix(color, vec3f(1), strength * facing * rim.light);
    // Preserve the hue of the Clear reflection before the contrast transform.
    // Fade back to the existing halo inside the outer two points.
    if (material.increased_contrast > 0.5 && !minify && regular_mix < 1.0) {
        let inset = max(-distance / material.scale, 0.0);
        let crest = facing * saturate(2.0 * (1.05 - inset));
        let halo = 0.25 * facing * facing * exp(-0.5 * inset);
        let reflection = face_color + (0.02 + 0.40 * face_color) * crest + halo;
        let weight = (1.0 - regular_mix) * saturate(2.0 * (1.75 - inset));
        lit = mix(lit, reflection, weight);
    } else if clear_rim {
        // The Clear crest follows the hue beneath it. Its broad halo peaks at mid-gray.
        let n = abs(normal.y);
        let n2 = n * n;
        let n8 = n2 * n2 * n2 * n2;
        // The reflection sits slightly farther inside near the shoulders of the curve.
        let shift = 0.53 * smoothstep(0.84, 0.99, n) * (1.0 - smoothstep(0.99, 1.0, n));
        let inset = rim.inset - shift;
        let crest = 0.5 * n2 * (1.0 + n8) * saturate(2.0 * (1.05 - inset));
        let peak = (vec3f(0.315) + 0.565 * face_color) * crest;
        let halo = (vec3f(0.064) + 0.47 * min(face_color, vec3f(1.0) - face_color)) * n8 * exp(-max(inset, 0.0) / 2.0);
        lit = mix(saturate(face_color + max(peak * rim.highlight, halo * rim.halo)), lit, regular_mix);
        coverage = saturate(0.5 - distance - shift * material.scale * (1.0 - regular_mix));
        let shadow = 0.57 * (1.0 - n) * (1.0 - n) * (1.0 - regular_mix);
        under = mix(original, vec4f(0, 0, 0, 1), shadow);
    }
    // In light high contrast the Regular reflection follows the face tint
    // and fades quickly around the shoulders. Crossfade the outer two
    // points, including the white highlight in active_finish.
    if material.increased_contrast > 0.5 && material.dark < 0.5 && !minify {
        let weight = regular_mix * (1.0 - frosted_mix) * saturate(4.0 * (2.0 - rim.inset));
        let inset = max(rim.inset, 0.0);
        let crest = (0.125 + 0.22 * face_color) * saturate(2.0 * (1.12 - inset));
        let halo = (0.03 + 0.175 * face_color) * exp(-0.5 * inset);
        let reflection = face_color + facing * facing * facing * (crest + halo);
        lit = mix(lit, reflection, weight);
        facing *= 1.0 - weight;
    }
    if rim_weight > 0.0 {
        // The narrow reflection preserves the underlying hue. Its halo is more directional.
        let inset = max(rim.inset, 0.0);
        var peak = select(0.245, 0.36 - 0.025 * normal.y, material.dark > 0.5);
        if button { peak = select(0.31, 0.47, material.dark > 0.5); }
        var reflection = peak * normal.y * normal.y * saturate(2.5 * (1.10 - inset));
        var halo = select(0.11, 0.16, material.dark > 0.5) * facing * facing * exp(-inset / 3.0);
        var tint = select(color, mix(color, vec3f(0.42), 0.28), material.dark > 0.5 && !button);
        if continuous {
            // Short shoulders spread the neutral crest over the first point.
            // At 1x the first pixel integrates the full width of the crest.
            let chroma = max(color.r, max(color.g, color.b)) - min(color.r, min(color.g, color.b));
            let gray = 1.0 - smoothstep(0.015, 0.105, chroma);
            let roundness = 1.0 - smoothstep(1.0, 1.55, max(member_half.x, member_half.y) / radius);
            let coarse = saturate(2.0 - material.scale);
            let level = select(-0.020, 0.009, material.dark > 0.5);
            let compact = select(0.0, gray * roundness, material.dark > 0.5);
            // Keep a partially covered shoulder visible beside the dark keyline.
            coverage += 0.42 * coarse * compact * coverage * (1.0 - coverage);
            let n2 = normal.y * normal.y;
            color += vec3f(gray * level - compact * 0.008 * saturate(2.5 - inset));
            tint = mix(tint, color, gray);
            peak = select(0.35, 0.58, material.dark > 0.5);
            let neutral_peak = select(0.37 - 0.13 * roundness, 0.54 - 0.13 * roundness, material.dark > 0.5);
            peak = mix(peak, neutral_peak * (1.0 - 0.17 * coarse * (1.0 - roundness)), gray);
            reflection = peak * normal.y * normal.y * saturate(2.0 * (1.05 + 0.11 * gray * roundness - inset));
            reflection *= mix(1.0, n2, compact);
            halo = select(0.095, 0.21, material.dark > 0.5) * facing * facing * exp(-inset / 2.1) * mix(1.0, n2, compact);
        }
        if button && material.dark > 0.5 {
            // A neutral reflection stays visible on charcoal. Colored faces carry
            // their hue into the crest, which falls away inside the first point.
            let chroma = max(color.r, max(color.g, color.b)) - min(color.r, min(color.g, color.b));
            tint = mix(vec3f(0.55), color, smoothstep(0.04, 0.24, chroma));
            reflection = peak * normal.y * normal.y * saturate(2.0 * (1.04 - inset));
        }
        lit = mix(lit, saturate(color + tint * max(reflection * rim.highlight, halo * rim.halo)), rim_weight);
    }
    if minify {
        lit = lifted_edge(lit, facing, rim);
    }
    return active_finish(under, lit, distance, facing, regular_mix, frosted_mix, coverage);
}
