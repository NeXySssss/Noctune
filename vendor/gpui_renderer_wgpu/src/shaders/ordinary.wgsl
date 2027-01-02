// Active standalone lenses only. The renderer prepends the shared declarations
// and helpers from shaders/glass.wgsl (everything before the fragment entry).
@fragment fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let uv_scale = safe_uv_scale();
    let original = textureSampleLevel(backdrop, filtering, position.xy / uv_scale, 0.0);
    let flags = u32(material.layout_flags);
    let vertical = (flags & 1u) != 0u;
    let screen = position.xy - material.center;
    let local = select(screen, screen.yx, vertical);
    let half_size = select(material.half_size, material.half_size.yx, vertical);
    let offset = vec2f(material.center_offset, 0.0);
    let member_half = half_size - offset;
    let relative = local + offset;
    let radius = material.radius;
    var member = glass_member(relative, member_half, radius);
    if material.members == 1.0 && material.spacing < 0.0 && radius > 0.0 {
        member = continuous_member(relative, member_half, radius, member);
    }
    let dist = member.z;
    let normal = select(member.xy, member.yx, vertical);
    let minify = material.bend < 0.0;
    let snell_lens = !minify && material.members > 0.0 && material.inactive < 0.5 && material.increased_contrast < 0.5;
    let coverage = saturate(0.5 - dist);
    var under = original;
    if dist > -1.0 && material.members > 0.0 && material.increased_contrast < 0.5 && material.inactive < 0.5 {
        under = outer_silhouette_under(original, dist, normal, 0.0);
    }
    if dist > 0.5 { return under; }
    if material.members == 0.0 {
        return standard_material(position.xy, uv_scale, original, coverage);
    }
    let regular_mix = saturate(2.0 * material.strength);
    let frosted_mix = saturate(2.0 * material.strength - 1.0);
    if snell_lens {
        return snell_convex_lens(
            position.xy, screen, relative, member_half, radius, vertical,
            false, false, dist, normal, regular_mix, frosted_mix, coverage, under, uv_scale
        );
    }
    let ray = select(normal * 0.0, screen / max(material.half_size, vec2f(1.0)), minify);
    let sample_at = position.xy - ray * material.bend;
    let color = legacy_sample(sample_at, uv_scale, 0.0);
    return legacy_finish(under, color, sample_at, uv_scale, dist, normal, regular_mix, frosted_mix, coverage, minify);
}
