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
    var radius = material.radius;
    var member = glass_member(relative, member_half, radius);
    // A single lens has no join. Negative spacing requests continuous corners.
    let continuous = material.members == 1.0 && material.spacing < 0.0 && radius > 0.0;
    if continuous {
        member = continuous_member(relative, member_half, radius, member);
    }
    var distance = member.z;
    var normal = select(member.xy, member.yx, vertical);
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
    let lod = log2(max(frost, 1));
    let spread = frost * (1.0 + 0.5 * group_weight);
    var color = vec3f(0);
    var energy = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let weight = select(1., 2., x == 0) * select(1., 2., y == 0) / 16.;
            let uv = (sample_at + vec2f(f32(x), f32(y)) * spread) / uv_scale;
            let tap = textureSampleLevel(backdrop, filtering, uv, lod).rgb;
            color += weight * tap;
        }
    }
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
