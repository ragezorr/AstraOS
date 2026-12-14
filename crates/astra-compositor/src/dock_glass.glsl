#version 100

//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif

#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif
uniform float alpha;
varying vec2 v_coords;
uniform vec2 capture_size;
uniform vec2 body_origin;
uniform vec2 body_size;
uniform float output_scale;
uniform float blur_sigma;
uniform float corner_radius;
uniform float dock_edge;
uniform float backdrop_tone;
uniform float glass_bevel;
uniform float glass_depth;
uniform float glass_eta;
uniform float glass_profile;
uniform float glass_displacement;
uniform float glass_chroma;
uniform float glass_saturation;
uniform float glass_rim;
uniform vec4 glass_tint;
// (edge: 0=none, 1=bottom, 2=left, 3=right; pos_px along edge; width_px; length_px)
uniform vec4 bubble_arrow;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

vec3 sample_clamped(vec2 uv, vec2 margin) {
    return texture2D(tex, clamp(uv, margin, vec2(1.0) - margin)).rgb;
}

vec3 blur_vertical(vec2 uv, vec2 margin) {
    float sigma_px = max(blur_sigma * output_scale, 0.0);
    if (sigma_px < 0.05) {
        return sample_clamped(uv, margin);
    }
    float radius = min(sigma_px * 3.0, 30.0);
    float step_px = radius / 12.0;
    float step_y = step_px / capture_size.y;
    float inv_2s2 = 0.5 / (sigma_px * sigma_px);

    vec3 sum = sample_clamped(uv, margin);
    float weight_sum = 1.0;
    for (int i = 1; i <= 12; i++) {
        float d = step_px * float(i);
        float w = exp(-d * d * inv_2s2);
        vec2 offset = vec2(0.0, step_y * float(i));
        sum += (sample_clamped(uv + offset, margin)
              + sample_clamped(uv - offset, margin)) * w;
        weight_sum += 2.0 * w;
    }
    return sum / weight_sum;
}

// Continuous cubic superellipse corner extent (x^3 + y^3 = 1).
vec2 corner_extent(vec2 radius, vec2 half_size) {
    return clamp(radius * 1.5, vec2(0.0), half_size);
}

vec2 corner_normal(vec2 q, vec2 r) {
    return normalize(q * q / r);
}

float round_rect(vec2 p, vec2 half_size, float r) {
    vec2 cr = corner_extent(vec2(r), half_size);
    vec2 edge = abs(p) - half_size;
    vec2 d = edge + cr;
    if (min(cr.x, cr.y) <= 0.0 || min(d.x, d.y) <= 0.0) {
        return max(edge.x, edge.y);
    }
    vec2 q = d / cr;
    float l = pow(dot(q * q, q), 1.0 / 3.0);
    return (l - 1.0) * l * l / length(q * q / cr);
}

// Signed distance to a bubble shape with continuous corners and an arrow with
// circular-arc base fillets and rounded tip.
float bubble_shape_sd(vec2 frag_px, vec2 box_origin, vec2 box_size, vec2 p, vec2 half_size, float r) {
    float sd = round_rect(p, half_size, r);
    if (bubble_arrow.x < 0.5) {
        return sd;
    }
    float arrow_w = bubble_arrow.z;
    float arrow_h = bubble_arrow.w;
    if (arrow_w <= 0.0 || arrow_h <= 0.0) {
        return sd;
    }
    float hw = arrow_w * 0.5;
    float slant = length(vec2(hw, arrow_h));
    float tip_r = clamp(1.8 * output_scale, 0.0, arrow_h * hw / slant);
    float tip_c = arrow_h - tip_r * slant / hw;
    float tip_start = (hw * hw + tip_c * arrow_h) / slant;
    float base_r = clamp(4.0 * output_scale, 0.0, tip_start * arrow_h / max(slant - hw, 1e-4));
    float footprint = hw + base_r * (slant - hw) / arrow_h;
    float clearance = 2.0 * output_scale;

    float edge_len = bubble_arrow.x < 1.5 ? box_size.x : box_size.y;
    float cr = clamp(r * 1.5, 0.0, edge_len * 0.5);
    float reserved = cr + footprint + clearance;
    if (edge_len < 2.0 * reserved) {
        return sd;
    }
    float pos = clamp(bubble_arrow.y, reserved, edge_len - reserved);

    float along = 0.0;
    float out_d = 0.0;
    float ext = arrow_h + base_r + 16.0 * output_scale;
    vec2 ext_p = p;
    vec2 ext_half = half_size;
    if (bubble_arrow.x < 1.5) {
        // Bottom arrow
        along = frag_px.x - (box_origin.x + pos);
        out_d = frag_px.y - (box_origin.y + box_size.y);
        ext_half.y += ext * 0.5;
        ext_p.y -= ext * 0.5;
    } else if (bubble_arrow.x < 2.5) {
        // Left arrow
        along = frag_px.y - (box_origin.y + pos);
        out_d = box_origin.x - frag_px.x;
        ext_half.x += ext * 0.5;
        ext_p.x += ext * 0.5;
    } else {
        // Right arrow
        along = frag_px.y - (box_origin.y + pos);
        out_d = frag_px.x - (box_origin.x + box_size.x);
        ext_half.x += ext * 0.5;
        ext_p.x -= ext * 0.5;
    }

    float x = abs(along);
    float nx_s = arrow_h / slant;
    float ny_s = hw / slant;
    float d_tri = (-x * hw + (out_d - tip_c) * arrow_h) >= 0.0
        ? (length(vec2(x, out_d - tip_c)) - tip_r)
        : ((x - hw) * nx_s + out_d * ny_s);

    vec2 fv = vec2(x - footprint, out_d - base_r);
    float d_arrow = (fv.x <= 0.0 && (fv.x * hw - fv.y * arrow_h) >= 0.0)
        ? (base_r - length(fv))
        : d_tri;

    if (x < footprint) {
        float d_other = round_rect(ext_p, ext_half, r);
        return max(d_other, d_arrow);
    }
    if (out_d > 0.0) {
        return min(sd, d_arrow);
    }
    return sd;
}

vec2 outward_at(vec2 p, vec2 half_size, float r) {
    vec2 cr = corner_extent(vec2(r), half_size);
    vec2 edge = abs(p) - half_size;
    vec2 q = edge + cr;
    if (min(cr.x, cr.y) <= 0.0 || min(q.x, q.y) <= 0.0) {
        return edge.x > edge.y ? vec2(sign(p.x), 0.0) : vec2(0.0, sign(p.y));
    }
    return sign(p) * corner_normal(q / cr, cr);
}

// Superellipse surface height: flat on top, rolling off to nothing over one band.
float height_at(float sd, float band, float depth_px) {
    float t = clamp(-sd / band, 0.0, 1.0);
    float n = max(glass_profile, 1.01);
    return pow(max(1.0 - pow(1.0 - t, n), 0.0), 1.0 / n) * depth_px;
}

// Forward-difference surface normal along outward direction with bounded slope.
vec3 normal_at(vec2 p, vec2 half_size, float r, float band, float depth_px) {
    vec2 outward = outward_at(p, half_size, r);
    float slope = height_at(round_rect(p + outward, half_size, r), band, depth_px)
                - height_at(round_rect(p, half_size, r), band, depth_px);
    float limit = depth_px / max(band * 0.7, 1.0);
    return normalize(vec3(-outward * clamp(slope, -limit, limit), 1.0));
}

vec2 inside_lens(vec2 p, vec2 half_size, float r) {
    float sd = round_rect(p, half_size, r);
    return sd > 0.0 ? p - outward_at(p, half_size, r) * (sd + 0.5) : p;
}

vec2 lens_offset(vec2 p, vec2 half_size, float r, float band, float depth_px, float disp_px) {
    p = inside_lens(p, half_size, r);
    vec3 ray = refract(vec3(0.0, 0.0, -1.0), normal_at(p, half_size, r, band, depth_px), glass_eta);
    if (length(ray) < 0.0001) {
        return vec2(0.0);
    }
    return ray.xy / max(-ray.z, 0.45) * disp_px;
}

vec3 refracted_at(
    vec2 p,
    vec2 offset,
    vec2 half_size,
    float r,
    float band,
    float depth_px,
    float disp_px,
    vec2 uv,
    vec2 texel,
    vec2 margin
) {
    vec2 bend = lens_offset(p + offset, half_size, r, band, depth_px, disp_px);
    float reach = min(capture_size.x, capture_size.y) * 0.35;
    if (length(bend) > reach) {
        bend = normalize(bend) * reach;
    }
    vec2 duv = bend / capture_size;
    vec2 sample_uv = uv + offset * texel;
    vec3 color;
    if (glass_chroma <= 0.0001) {
        color = blur_vertical(clamp(sample_uv + duv, margin, vec2(1.0) - margin), margin);
    } else {
        color.r = blur_vertical(clamp(sample_uv + duv * (1.0 + glass_chroma), margin, vec2(1.0) - margin), margin).r;
        color.g = blur_vertical(clamp(sample_uv + duv, margin, vec2(1.0) - margin), margin).g;
        color.b = blur_vertical(clamp(sample_uv + duv * (1.0 - glass_chroma), margin, vec2(1.0) - margin), margin).b;
    }
    return color;
}

void main() {
    float short_side = min(body_size.x, body_size.y);
    float default_radius = floor((short_side / output_scale) * (28.0 / 86.0) + 0.01) * output_scale;
    float radius = corner_radius > 0.0 ? corner_radius * output_scale : default_radius;
    radius = min(radius, short_side * 0.5);

    float bevel_px = max(glass_bevel * output_scale, 0.0);
    float depth_px = max(glass_depth * output_scale, 0.0);
    float disp_px = glass_displacement * output_scale;
    float extend = dock_edge > 0.5 ? max(radius, bevel_px) + 4.0 * output_scale : 0.0;

    // Extend the SDF box past a docked screen edge so the screen-touching edge
    // stays square with zero corner rounding or bevel distortion.
    vec2 box_origin = body_origin;
    vec2 box_size = body_size;
    if (dock_edge > 0.5 && dock_edge < 1.5) {
        box_size.y += extend;
    } else if (dock_edge >= 1.5 && dock_edge < 2.5) {
        box_origin.x -= extend;
        box_size.x += extend;
    } else if (dock_edge >= 2.5) {
        box_size.x += extend;
    }

    vec2 half_size = box_size * 0.5;
    vec2 frag_px = v_coords * capture_size;
    vec2 p = frag_px - box_origin - half_size;
    float sd_lens = round_rect(p, half_size, radius);
    float sd_shape = bubble_shape_sd(frag_px, box_origin, box_size, p, half_size, radius);
    float cover = clamp(0.5 - sd_shape, 0.0, 1.0);
    if (cover <= 0.0) {
        gl_FragColor = vec4(0.0);
        return;
    }

    float band = clamp(bevel_px > 0.0 ? bevel_px : radius, 1.0, min(half_size.x, half_size.y));
    vec2 margin = vec2(1.2) / capture_size;
    vec3 refracted;
    if (abs(disp_px) < 0.01) {
        vec2 texel = mix(0.75, 2.5, clamp(1.0 + sd_lens / band, 0.0, 1.0)) / capture_size;
        refracted = 0.25 * (
            blur_vertical(clamp(v_coords + vec2(0.375, -0.125) * texel, margin, vec2(1.0) - margin), margin) +
            blur_vertical(clamp(v_coords + vec2(0.125, 0.375) * texel, margin, vec2(1.0) - margin), margin) +
            blur_vertical(clamp(v_coords + vec2(-0.375, 0.125) * texel, margin, vec2(1.0) - margin), margin) +
            blur_vertical(clamp(v_coords + vec2(-0.125, -0.375) * texel, margin, vec2(1.0) - margin), margin)
        );
    } else {
        // 4-tap rotated-grid supersampling with lip footprint widening to avoid
        // aliasing across high-contrast backdrop edges.
        vec2 texel = mix(0.75, 2.5, clamp(1.0 + sd_lens / band, 0.0, 1.0)) / capture_size;
        refracted = 0.25 * (
            refracted_at(p, vec2(0.375, -0.125), half_size, radius, band, depth_px, disp_px, v_coords, texel, margin) +
            refracted_at(p, vec2(0.125, 0.375), half_size, radius, band, depth_px, disp_px, v_coords, texel, margin) +
            refracted_at(p, vec2(-0.375, 0.125), half_size, radius, band, depth_px, disp_px, v_coords, texel, margin) +
            refracted_at(p, vec2(-0.125, -0.375), half_size, radius, band, depth_px, disp_px, v_coords, texel, margin)
        );
    }

    float luma = dot(refracted, vec3(0.2126, 0.7152, 0.0722));
    refracted = max(mix(vec3(luma), refracted, glass_saturation), 0.0);
    vec3 color = mix(refracted, glass_tint.rgb, glass_tint.a);

    // Optional tone balancing for frosted overlay card groups (Notification / Control Center).
    if (backdrop_tone < -0.5) {
        float cl = dot(color, vec3(0.2126, 0.7152, 0.0722));
        color *= 1.0 - 0.68 * smoothstep(0.08, 0.90, cl);
    } else if (backdrop_tone > 0.5) {
        float cl = dot(color, vec3(0.2126, 0.7152, 0.0722));
        color = mix(color, vec3(1.0), 0.62 * (1.0 - smoothstep(0.10, 0.94, cl)));
    }

    // Crisp rim hairline, headroom-clamped inner glow, and subtle outer edge shade.
    if (glass_rim > 0.001) {
        vec2 outward = outward_at(inside_lens(p, half_size, radius), half_size, radius);
        float lit = abs(outward.y) * mix(1.0, 0.35, 0.5 + 0.5 * outward.y);
        float inset = -sd_shape;
        float px_scale = max(1.0, output_scale);
        float lit_w = max(0.75 * px_scale, 1.0);
        float shade_w = max(0.5 * px_scale, 1.0);
        float lit_start = shade_w;
        float hairline = clamp(min(inset + 0.5, lit_start + lit_w) - max(inset - 0.5, lit_start), 0.0, 1.0);
        float glow = exp(-max(inset - lit_start - lit_w, 0.0) / (1.7 * px_scale))
                   * clamp(inset + 0.5 - lit_start, 0.0, 1.0);
        float headroom = 1.0 - smoothstep(0.88, 1.0, dot(color, vec3(0.2126, 0.7152, 0.0722)));
        color += glass_rim * lit * headroom * 0.075 * glow;
        color = 1.0 - (1.0 - color) * (1.0 - glass_rim * lit * 0.43 * hairline);
        float shade = (0.3 + 0.7 * outward.x * outward.x)
                    * (1.0 - smoothstep(shade_w - 0.5, shade_w + 0.5, inset));
        color = mix(color, color * (1.0 - 0.1 * glass_rim) - 0.05 * glass_rim, shade);
        color = clamp(color, 0.0, 1.0);
    }

#if defined(DEBUG_FLAGS)
    color = mix(color, vec3(0.0, 1.0, 0.0), tint * 0.2);
#endif
    gl_FragColor = vec4(max(color, vec3(0.0)), 1.0) * (cover * alpha);
}
