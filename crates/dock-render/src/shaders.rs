/// WGSL shader rendering the macOS rounded frosted-glass pill with SDF anti-aliasing,
/// soft ambient drop shadow, vertical glass sheen, crisp specular rim highlight, and anti-banding grain.
pub const GLASS_PILL_WGSL: &str = r#"
struct GlassUniform {
    screen_size: vec2<f32>,
    corner_radius: f32,
    refraction_strength: f32,
    pill_rect: vec4<f32>, // x, y, width, height
    tint_rgba: vec4<f32>,
    border_outer_rgba: vec4<f32>,
    border_inner_rgba: vec4<f32>,
    shadow_rgba: vec4<f32>,
    noise_amount: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
};

@group(0) @binding(0)
var<uniform> u: GlassUniform;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) px_pos: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    // Fullscreen triangle covering the viewport cleanly in 3 vertices.
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(-1.0, 1.0),
        vec2<f32>(3.0, 1.0)
    );
    let ndc = positions[vid];
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.px_pos = uv * u.screen_size;
    return out;
}

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - r;
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 = p3 + dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let half_size = u.pill_rect.zw * 0.5;
    let center = u.pill_rect.xy + half_size;
    let local = in.px_pos - center;
    let radius = min(u.corner_radius, min(half_size.x, half_size.y));

    let d = sd_rounded_box(local, half_size, radius);

    // Ambient drop shadow shifted slightly downward.
    let shadow_d = sd_rounded_box(local - vec2<f32>(0.0, 5.0), half_size + vec2<f32>(1.0, 1.0), radius + 2.0);
    let shadow_mask = (1.0 - smoothstep(-2.0, 18.0, shadow_d)) * step(0.0, d + 1.0);
    let shadow_a = shadow_mask * u.shadow_rgba.a;

    // Main pill interior coverage.
    let inside = 1.0 - smoothstep(-0.75, 0.75, d);

    // Normalized vertical coordinate inside pill (0 = top, 1 = bottom).
    let norm_y = clamp((local.y + half_size.y) / max(u.pill_rect.w, 1.0), 0.0, 1.0);
    let sheen = mix(0.11, -0.04, norm_y) * (0.5 + u.refraction_strength);
    let grain = (hash12(in.px_pos) - 0.5) * u.noise_amount;

    var fill_rgb = clamp(u.tint_rgba.rgb + vec3<f32>(sheen + grain), vec3<f32>(0.0), vec3<f32>(1.0));
    var fill_a = u.tint_rgba.a;

    // Crisp 1.2px inner specular rim highlight (stronger near top edge, macOS glass signature).
    let inner_rim = smoothstep(-2.2, -0.8, d) * (1.0 - smoothstep(-0.6, 0.3, d));
    let top_boost = mix(1.25, 0.55, norm_y);
    let rim_strength = clamp(inner_rim * u.border_inner_rgba.a * top_boost, 0.0, 1.0);
    fill_rgb = mix(fill_rgb, u.border_inner_rgba.rgb, rim_strength);
    fill_a = clamp(fill_a + rim_strength * 0.25, 0.0, 1.0);

    // Hairline outer contrast border.
    let outer_rim = (1.0 - smoothstep(-0.5, 0.9, abs(d - 0.4))) * u.border_outer_rgba.a;

    // Premultiplied alpha compositing for DirectComposition DXGI_ALPHA_MODE_PREMULTIPLIED.
    let pill_premul = vec4<f32>(fill_rgb * fill_a, fill_a) * inside;
    let outer_premul = vec4<f32>(u.border_outer_rgba.rgb * outer_rim, outer_rim) * (1.0 - inside * 0.5);
    let shadow_premul = vec4<f32>(u.shadow_rgba.rgb * shadow_a, shadow_a) * (1.0 - inside);

    return clamp(pill_premul + outer_premul + shadow_premul, vec4<f32>(0.0), vec4<f32>(1.0));
}
"#;

/// Instanced sprite shader for HD app icons, glass dividers, glowing indicator dots,
/// popup cards, tooltips, and poof smoke clouds.
pub const SPRITE_WGSL: &str = r#"
struct ScreenUniform {
    screen_size: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> screen: ScreenUniform;

@group(1) @binding(0)
var atlas_tex: texture_2d<f32>;
@group(1) @binding(1)
var atlas_sampler: sampler;

struct SpriteInstance {
    @location(0) rect: vec4<f32>,       // x, y, w, h
    @location(1) uv_rect: vec4<f32>,    // u0, v0, u1, v1
    @location(2) color: vec4<f32>,      // rgba tint
    @location(3) params: vec4<f32>,     // corner_radius, kind (0=icon,1=rect,2=dot,3=poof,4=icon_bg,5=panel), shadow_pad, rim_or_glow
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) local_px: vec2<f32>,
    @location(2) size_px: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) params: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, inst: SpriteInstance) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0)
    );
    let c = corners[vid];
    let px = inst.rect.xy + c * inst.rect.zw;
    let ndc = vec2<f32>(
        (px.x / max(screen.screen_size.x, 1.0)) * 2.0 - 1.0,
        1.0 - (px.y / max(screen.screen_size.y, 1.0)) * 2.0
    );

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = mix(inst.uv_rect.xy, inst.uv_rect.zw, c);
    out.local_px = c * inst.rect.zw;
    out.size_px = inst.rect.zw;
    out.color = inst.color;
    out.params = inst.params;
    return out;
}

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - r;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let half_sz = in.size_px * 0.5;
    let local = in.local_px - half_sz;
    let radius = min(in.params.x, min(half_sz.x, half_sz.y));
    let kind = in.params.y;

    let sampled = textureSample(atlas_tex, atlas_sampler, in.uv);

    if (kind < 0.5) {
        // Textured sprite (normalized icon glyph or crisp UI text label).
        let rgba = sampled * in.color;
        var mask = 1.0;
        if (radius > 0.01) {
            let d = sd_rounded_box(local, half_sz, radius);
            mask = 1.0 - smoothstep(-0.75, 0.75, d);
        }
        let a = rgba.a * mask;
        return vec4<f32>(rgba.rgb * a, a);
    } else if (kind < 1.5) {
        // Solid rounded rectangle (divider, tooltip, popup panel, badge).
        let d = sd_rounded_box(local, half_sz, radius);
        let mask = 1.0 - smoothstep(-0.75, 0.75, d);
        let a = in.color.a * mask;
        return vec4<f32>(in.color.rgb * a, a);
    } else if (kind < 2.5) {
        // Glowing open-application indicator dot.
        let dist = length(local) / max(min(half_sz.x, half_sz.y), 0.5);
        let core = 1.0 - smoothstep(0.45, 0.72, dist);
        let halo = (1.0 - smoothstep(0.4, 1.0, dist)) * 0.35 * in.params.w;
        let a = clamp((core + halo) * in.color.a, 0.0, 1.0);
        return vec4<f32>(in.color.rgb * a, a);
    } else if (kind < 3.5) {
        // Soft radial poof cloud puff.
        let dist = length(local) / max(min(half_sz.x, half_sz.y), 1.0);
        let puff = pow(clamp(1.0 - dist, 0.0, 1.0), 1.8);
        let a = puff * in.color.a;
        return vec4<f32>(in.color.rgb * a, a);
    } else if (kind > 4.5) {
        // macOS vibrant panel (menus, Stacks, previews, tooltips): fill, 0.5px hairline border
        // (light on dark themes when rim > 0, dark on light themes when rim < 0), top specular
        // line and a wide, soft drop shadow offset downwards.
        let pad = max(in.params.z, 0.0);
        let panel_half = max(half_sz - vec2<f32>(pad, pad), vec2<f32>(1.0, 1.0));
        let r = min(in.params.x, min(panel_half.x, panel_half.y));
        let d = sd_rounded_box(local, panel_half, r);
        let inside = 1.0 - smoothstep(-0.6, 0.6, d);

        let shadow_d = sd_rounded_box(local - vec2<f32>(0.0, pad * 0.30), panel_half, r);
        let shadow_falloff = 1.0 - smoothstep(-pad * 0.15, max(pad * 0.95, 1.0), shadow_d);
        let shadow_a = shadow_falloff * shadow_falloff * (1.0 - inside) * clamp(in.color.a * 0.38, 0.0, 0.34);

        let rim = in.params.w;
        let hairline = (1.0 - smoothstep(0.0, 1.0, abs(d + 0.5)));
        let rim_rgb = select(vec3<f32>(0.0, 0.0, 0.0), vec3<f32>(1.0, 1.0, 1.0), rim > 0.0);
        let rim_a = clamp(abs(rim), 0.0, 1.0) * hairline;

        let norm_y = clamp((local.y + panel_half.y) / max(panel_half.y * 2.0, 1.0), 0.0, 1.0);
        let top_spec = (1.0 - smoothstep(0.0, 0.08, norm_y)) * 0.05 * select(0.4, 1.0, rim > 0.0);
        let fill_rgb = clamp(in.color.rgb + vec3<f32>(top_spec), vec3<f32>(0.0), vec3<f32>(1.0));

        let fill_a = in.color.a * inside;
        var col = vec4<f32>(fill_rgb * fill_a, fill_a);
        // Hairline over the fill edge (premultiplied "over").
        let ra = rim_a * inside;
        col = vec4<f32>(rim_rgb * ra + col.rgb * (1.0 - ra), ra + col.a * (1.0 - ra));
        let shadow_premul = vec4<f32>(0.0, 0.0, 0.0, shadow_a);
        return clamp(col + shadow_premul, vec4<f32>(0.0), vec4<f32>(1.0));
    } else {
        // Standardized centered macOS icon background tile with soft ambient shadow & glass rim.
        let pad = max(in.params.z, 0.0);
        let tile_half = max(half_sz - vec2<f32>(pad, pad), vec2<f32>(1.0, 1.0));
        let tile_radius = min(in.params.x, min(tile_half.x, tile_half.y));

        let d = sd_rounded_box(local, tile_half, tile_radius);
        let inside = 1.0 - smoothstep(-0.75, 0.75, d);

        // Soft centered drop shadow that fades completely to zero strictly inside the quad.
        let shadow_offset = vec2<f32>(0.0, pad * 0.22);
        let shadow_d = sd_rounded_box(local - shadow_offset, tile_half, tile_radius);
        let shadow_falloff = 1.0 - smoothstep(-1.0, max(pad * 0.75, 1.0), shadow_d);
        let shadow_a = shadow_falloff * (1.0 - inside) * clamp(in.color.a * 0.42, 0.0, 0.26);

        // Subtle vertical glass sheen and crisp inner specular rim highlight.
        let norm_y = clamp((local.y + tile_half.y) / max(tile_half.y * 2.0, 1.0), 0.0, 1.0);
        let sheen = mix(0.07, -0.05, norm_y);
        let base_rgb = clamp(in.color.rgb + vec3<f32>(sheen), vec3<f32>(0.0), vec3<f32>(1.0));

        let inner_rim = smoothstep(-2.0, -0.7, d) * (1.0 - smoothstep(-0.5, 0.35, d));
        let rim_strength = clamp(inner_rim * in.params.w * mix(1.2, 0.45, norm_y), 0.0, 1.0);
        let tile_rgb = mix(base_rgb, vec3<f32>(1.0, 1.0, 1.0), rim_strength);
        let tile_a = clamp(in.color.a + rim_strength * 0.22, 0.0, 1.0);

        let tile_premul = vec4<f32>(tile_rgb * tile_a, tile_a) * inside;
        let shadow_premul = vec4<f32>(0.0, 0.0, 0.0, shadow_a);
        return clamp(tile_premul + shadow_premul, vec4<f32>(0.0), vec4<f32>(1.0));
    }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use naga::front::wgsl;
    use naga::valid::{Capabilities, ValidationFlags, Validator};

    fn assert_valid_wgsl(name: &str, src: &str) {
        let module = wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("WGSL parse error in {name}: {}", e.emit_to_string(src)));
        let mut validator = Validator::new(ValidationFlags::all(), Capabilities::empty());
        validator
            .validate(&module)
            .unwrap_or_else(|e| panic!("WGSL validation error in {name}: {e}"));
    }

    #[test]
    fn all_wgsl_shaders_parse_and_validate_cleanly_with_naga() {
        assert_valid_wgsl("GLASS_PILL_WGSL", GLASS_PILL_WGSL);
        assert_valid_wgsl("SPRITE_WGSL", SPRITE_WGSL);
    }
}
