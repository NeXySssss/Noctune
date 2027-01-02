// Active, ungrouped minifying lenses only. The full-material reference is
// shaders/glass.wgsl. The renderer prepends its common declarations, helpers,
// and vertex shader (everything before the fragment entry).
@fragment fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let uv_scale = safe_uv_scale();
    let original = textureSampleLevel(backdrop, filtering, position.xy / uv_scale, 0.0);
    let screen = position.xy - material.center;
    let member = glass_member(screen, material.half_size, material.radius);
    let normal = member.xy;
    let dist = member.z;
    if dist > 0.5 { return original; }
    let ray = screen / max(material.half_size, vec2f(1.0));
    let sample_at = position.xy - ray * material.bend;
    let color = legacy_sample(sample_at, uv_scale, 0.0);
    let regular_mix = saturate(2.0 * material.strength);
    let frosted_mix = saturate(2.0 * material.strength - 1.0);
    return legacy_finish(original, color, sample_at, uv_scale, dist, normal, regular_mix, frosted_mix, saturate(0.5 - dist), true);
}
