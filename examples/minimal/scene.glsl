// The picture: rings moving outwards. p_* parameters would be baked from a params file;
// DROP blocks (docs/ANNOTATIONS.md) are dropped.
uniform float u_time;

float ring(vec2 p, float r) {
    return smoothstep(0.02, 0.0, abs(length(p) - r));
}

void main() {
    vec2 uv = (gl_FragCoord.xy - 0.5 * vec2(P_W, P_H)) / P_H;
    float c = 0.0;
    for (int i = 0; i < 6; i++) {
        float r = fract(u_time * 0.2 + float(i) / 6.0) * 0.8;
        c += ring(uv, r) * (1.0 - r);
    }
    gl_FragColor = vec4(vec3(c) * vec3(1.0, 0.8, 0.6), 1.0);
}
