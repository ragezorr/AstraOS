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

uniform mat3 tex_matrix;
uniform float alpha;
uniform vec2 clip_offset;
uniform vec2 clip_size;
uniform vec4 corner_radii;
uniform vec4 color_mod;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

void main() {
    // Invert the 2x2 affine part of Smithay's tex_matrix to recover the exact
    // pixel position inside this element's destination rectangle (0..dst.size),
    // invariant to buffer_transform, y_inverted, wp_viewporter crops, output
    // transforms, and offscreen relocation.
    vec2 d = v_coords - tex_matrix[2].xy;
    float det = tex_matrix[0].x * tex_matrix[1].y - tex_matrix[1].x * tex_matrix[0].y;
    vec2 dst_pos = abs(det) > 1e-15
        ? vec2(
              tex_matrix[1].y * d.x - tex_matrix[1].x * d.y,
              -tex_matrix[0].y * d.x + tex_matrix[0].x * d.y
          ) / det
        : vec2(0.0);

    vec2 p = dst_pos - clip_offset;
    vec2 half_size = clip_size * 0.5;
    vec2 rel = p - half_size;
    // corner_radii = (top_left, top_right, bottom_right, bottom_left)
    vec2 r_pair = rel.x > 0.0 ? corner_radii.yz : corner_radii.xw;
    float r = rel.y > 0.0 ? r_pair.y : r_pair.x;
    r = clamp(r, 0.0, min(half_size.x, half_size.y));

    vec2 q = abs(rel) - half_size + vec2(r);
    float dist = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
    float mask = 1.0 - smoothstep(-0.5, 0.5, dist);
    if (mask <= 0.0) {
        discard;
    }

    vec4 color = texture2D(tex, v_coords);

#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0) * color_mod * alpha;
#else
    color = color * color_mod * alpha;
#endif

    color *= mask;

#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif

    gl_FragColor = color;
}
