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
uniform float output_scale;
uniform float intensity;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

vec3 sample_clamped(vec2 uv, vec2 margin) {
    return texture2D(tex, clamp(uv, margin, vec2(1.0) - margin)).rgb;
}

void main() {
    float frosted = smoothstep(0.5, 1.0, intensity);
    float sigma = mix(mix(0.8, 1.4, min(2.0 * intensity, 1.0)), 8.0, frosted);
    vec2 margin = vec2(1.0) / capture_size;
    float step_x = (sigma * 0.18 * output_scale) / capture_size.x;

    vec3 sum = sample_clamped(v_coords, margin);
    float weight_sum = 1.0;
    for (int i = 1; i <= 12; i++) {
        float u = float(i) * 0.18;
        float w = exp(-0.5 * u * u);
        vec2 offset = vec2(step_x * float(i), 0.0);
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
