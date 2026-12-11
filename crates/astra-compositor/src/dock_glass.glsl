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
uniform float intensity;
uniform float corner_radius;
uniform float dock_edge;
uniform float backdrop_tone;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

vec3 sample_clamped(vec2 uv, vec2 margin) {
    return texture2D(tex, clamp(uv, margin, vec2(1.0) - margin)).rgb;
}

vec3 blur_vertical(vec2 uv, float step_y, vec2 margin) {
    vec3 sum = sample_clamped(uv, margin);
    float weight_sum = 1.0;
    for (int i = 1; i <= 12; i++) {
        float u = float(i) * 0.18;
        float w = exp(-0.5 * u * u);
        vec2 offset = vec2(0.0, step_y * float(i));
        sum += (sample_clamped(uv + offset, margin)
              + sample_clamped(uv - offset, margin)) * w;
        weight_sum += 2.0 * w;
    }
    return sum / weight_sum;
}

void main() {
    float short_side = min(body_size.x, body_size.y);
    float default_radius = floor((short_side / output_scale) * (28.0 / 86.0) + 0.01) * output_scale;
    float radius = corner_radius > 0.0 ? corner_radius * output_scale : default_radius;
    radius = min(radius, short_side * 0.5);

    float bevel = min(12.0 * output_scale, short_side * 0.45);
    float extend = dock_edge > 0.5 ? max(radius, bevel) + 4.0 * output_scale : 0.0;

    // Extend the SDF box past a docked screen edge so the screen-touching edge
    // stays square with zero corner rounding or bevel distortion.
    vec2 box_origin = body_origin;
    vec2 box_size = body_size;
    if (dock_edge > 0.5 && dock_edge < 1.5) {
        // Bottom docked
        box_size.y += extend;
    } else if (dock_edge >= 1.5 && dock_edge < 2.5) {
        // Left docked
        box_origin.x -= extend;
        box_size.x += extend;
    } else if (dock_edge >= 2.5) {
        // Right docked
        box_size.x += extend;
    }

    vec2 half_size = box_size * 0.5;
    vec2 point = v_coords * capture_size - box_origin - half_size;
    vec2 q = abs(point) - half_size + radius;
    float corner = length(max(q, 0.0));
    float distance = corner + min(max(q.x, q.y), 0.0) - radius;
    float cover = clamp(0.5 - distance, 0.0, 1.0);
    if (cover == 0.0) {
        gl_FragColor = vec4(0.0);
        return;
    }

    // Smooth bounded superellipse bevel: prevents steep-lip clamping bands while
    // keeping clean optical glass refraction inside the Dock perimeter.
    float frosted = smoothstep(0.5, 1.0, intensity);
    vec2 shift = vec2(0.0);
    if (frosted < 1.0 && distance > -bevel) {
        vec2 normal = corner > 0.0
            ? sign(point) * max(q, 0.0) / corner
            : (q.x > q.y ? vec2(sign(point.x), 0.0) : vec2(0.0, sign(point.y)));
        float t = clamp(-distance / bevel, 0.04, 1.0);
        float u = 1.0 - t;
        float height = pow(max(1.0 - pow(u, 2.5), 0.0), 0.4);
        float slope = clamp(pow(u, 1.5) / max(pow(height, 1.5), 0.15), 0.0, 1.25);
        vec3 refracted = refract(vec3(0.0, 0.0, -1.0), normalize(vec3(normal * slope, 1.0)), 1.0 / 1.5);
        float denom = max(-refracted.z, 0.55);
        shift = refracted.xy / denom * (0.45 + 0.55 * height) * min(16.0 * output_scale, bevel * 1.25) * (1.0 - frosted);
        float max_shift = min(16.0 * output_scale, short_side * 0.3);
        float shift_len = length(shift);
        if (shift_len > max_shift) {
            shift *= max_shift / shift_len;
        }
    }

    vec2 margin = vec2(1.0) / capture_size;
    vec2 uv = clamp(v_coords + shift / capture_size, margin, vec2(1.0) - margin);
    float sigma = mix(mix(0.8, 1.4, min(2.0 * intensity, 1.0)), 8.0, frosted);
    float step_y = (sigma * 0.18 * output_scale) / capture_size.y;
    vec3 color = blur_vertical(uv, step_y, margin);
    float luminance = dot(color, vec3(0.2126, 0.7152, 0.0722));
    float saturation = mix(mix(1.3, 1.22, min(2.0 * intensity, 1.0)), 1.08, frosted);
    color = clamp(mix(vec3(luminance), color, saturation), 0.0, 1.0);

    // Temper bright backgrounds behind white text and lift shadows behind
    // dark text. Keep the hue of the blurred scene and leave other surfaces alone.
    if (backdrop_tone < 0.0) {
        color *= 1.0 - 0.68 * smoothstep(0.08, 0.90, luminance);
    } else if (backdrop_tone > 0.0) {
        color = mix(color, vec3(1.0), 0.62 * (1.0 - smoothstep(0.10, 0.94, luminance)));
    }

    // Subtle ambient edge depth near the rounded lip.
    float edge_shade = 1.0 - smoothstep(0.0, 6.0 * output_scale, -distance);
    color *= 1.0 - edge_shade * 0.055 * (1.0 - frosted * 0.5);

#if defined(DEBUG_FLAGS)
    color = mix(color, vec3(0.0, 1.0, 0.0), tint * 0.2);
#endif
    gl_FragColor = vec4(color, 1.0) * (cover * alpha);
}
