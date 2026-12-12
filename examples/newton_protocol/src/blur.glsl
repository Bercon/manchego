out vec4 outBlur;

// Blur's image in one direction given by X
void main() {
    outBlur = vec4(0);
	vec2 p = gl_FragCoord.xy / vec2(1920,1080);
	float primary = texture(A, p).w;
    //float glossyness = fract(primary);
    float total = .0;
    int id = int(primary);

    for (int i=-24; i<25; i++) {
        vec4 color = texture(A, p + float(i) * X / vec2(1920,1080));
        if (int(color.w) == id) {
            float weight = max(27. - abs(float(i)) - 23. * fract(primary), .0); // glossyness .1 - 0.9
            total += weight *= weight;
            outBlur += color * weight;
        }
    }
    outBlur /= total;

    if (X.x < .1)
        outBlur *= texture(B, p); // Multiply lighting with albedo on the second round of blurring
    outBlur.w = primary;
}
