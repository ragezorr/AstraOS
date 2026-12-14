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
uniform vec2 blur_dir;
uniform float output_scale;
uniform float blur_sigma;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

vec3 sample_clamped(vec2 uv, vec2 margin) {
    return texture2D(tex, clamp(uv, margin, vec2(1.0) - margin)).rgb;
}

void main() {
    float sigma_px = max(blur_sigma * output_scale, 0.0);
    vec2 margin = vec2(1.0) / capture_size;
    if (sigma_px < 0.05) {
        vec3 color = sample_clamped(v_coords, margin);
        gl_FragColor = vec4(color, 1.0) * alpha;
        return;
    }
    // 25-tap separable Gaussian (12 symmetric pairs) spanning 3*sigma, capped to 30 device px.
    float radius = min(sigma_px * 3.0, 30.0);
    float step_px = radius / 12.0;
    vec2 step_uv = (blur_dir * step_px) / capture_size;
    float inv_2s2 = 0.5 / (sigma_px * sigma_px);

    vec3 sum = sample_clamped(v_coords, margin);
    float weight_sum = 1.0;
    for (int i = 1; i <= 12; i++) {
        float d = step_px * float(i);
        float w = exp(-d * d * inv_2s2);
        vec2 offset = step_uv * float(i);
        sum += (sample_clamped(v_coords + offset, margin)
              + sample_clamped(v_coords - offset, margin)) * w;
        weight_sum += 2.0 * w;
    }
    vec3 color = sum / weight_sum;
#if defined(DEBUG_FLAGS)
    color = mix(color, vec3(0.0, 1.0, 0.0), tint * 0.2);
#endif
    gl_FragColor = vec4(color, 1.0) * alpha;
}
