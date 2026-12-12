out vec4 outColor;

int hash(int val) {
    if (val == 1)
        return 10;
    if (val == 10)
        return 1;

    if (val == 2)
        return 20;
    if (val == 20)
        return 2;

    if (val == 3)
        return 30;
    if (val == 30)
        return 3;

    if (val == 4)
        return 40;
    if (val == 40)
        return 4;

    if (val == 5)
        return 50;
    if (val == 50)
        return 5;

    if (val == 6)
        return 55;
    if (val == 55)
        return 6;

    return val;
}

void main() {
    vec2 p0 = gl_FragCoord.xy / vec2(1920,1080),
        pN = p0 + texture(B, p0).xy;
    outColor = texture(A, p0);
    float objId = outColor.w;
    vec4 lightN = texture(C, pN);
    vec4 glow = vec4(0);
    float total = 1.;
    int light0w = int(outColor.w) % 100; // We only need first hits to be same, this improves refl. AA

    if (int(lightN.w) % 100 == light0w) {
        total++;
        outColor += lightN;
        lightN = texture(E, pN += texture(D, pN).xy);
        if (int(lightN.w) % 100 == light0w) {
            total++;
            outColor += lightN;
            lightN = texture(G, pN += texture(F, pN).xy);
            if (int(lightN.w) % 100 == light0w) {
                total++;
                outColor += lightN;
                lightN = texture(I, pN += texture(H, pN).xy);
                if (int(lightN.w) % 100 == light0w) {
                    total++;
                    outColor += lightN;
                    lightN = texture(x, pN += texture(J, pN).xy);
                    if (int(lightN.w) % 100 == light0w) {
                        total++;
                        outColor += lightN;
                    }
                }
            }
        }
    }

    outColor = pow(outColor / total, vec4(.55)); // 1 / 1.8

/*
    outColor = vec4(total / 6.); // 1 / 1.8

    outColor = vec4(.5 - texture(B, p0).xy * 30., 0, 0);
/*
    outColor = vec4(fract(objId) - .1) * (1. / .8);

    //outColor = vec4(light0w) / 58.;
/*
    outColor = vec4(
        hash(int(objId) % 100),
        hash(int(objId / 100.) % 100),
        hash(int(objId / 10000.) % 100),
        0
    ) / 59.;
*/
    //outColor.r = total /  6.;
    outColor.w = 1.;
}