// Physics: 58 spheres in a 58x1 texture pair (outPosition: position and radius, outVelocity: velocity and inverse
// mass): the walls, then 50 balls that collide, fall and get pushed around with the music
layout(location = 0) out vec4 outPosition;
layout(location = 1) out vec4 outVelocity;

/*
    outPosition = x, y, z, radius
    outVelocity = vx, vy, vz, inverse mass
*/

void main() {
    outVelocity = vec4(0);
    float index = gl_FragCoord.x / 58.;
    int indexInt = int(gl_FragCoord.x);
    if (indexInt == 5) // Left corner
        outPosition = vec4(-700, -700, 0, 986.95); // TODO: Simplify to gain bytes or two?
    if (indexInt == 6) // Right corner
        outPosition = vec4(700, -700, 0, 986.95);
    if (indexInt == 0) // Back
        outPosition = vec4(0,-22,0,20); // Back
    if (indexInt == 4) // Floor
        outPosition = vec4(0,0,22,20);
    if (indexInt == 3) // Ceiling
        outPosition = vec4(0,0,-22,20);
    if (indexInt == 1) // Left
        outPosition = vec4(10.5,0,0,8);
    if (indexInt == 2) // Right
        outPosition = vec4(-10.5,0,0,8);
    if (indexInt == 57)
        outPosition = vec4(0,100.5,0,98); // Front

    if (indexInt > 6 && indexInt < 57)
        outPosition = vec4(
        X.y < 8.2 ? vec3(-5) : vec3(indexInt % 4, indexInt / 4 % 4, indexInt / 16) - 1.5,
            //(1.5 - fract(vec3(.17,.93,.03) * gl_FragCoord.x) * 3.),
            0.
        );
    if (indexInt > 6 && indexInt < 57 && X.y > 8.3) {

        // Collisions

        outPosition = texture(A, vec2(index,0));
        outVelocity = texture(B, vec2(index,0));
        outPosition.w = .2 + index * .15 + smoothstep(110., 113., X.y) * .25 - smoothstep(120., 123., X.y) * .25;
        outVelocity.w = 1. / outPosition.w * outPosition.w * outPosition.w; // TODO: Do we want real mass based on volume?
        //outVelocity.w = .2;
        //vec4 newVel = outVelocity;
        for (int i=0; i<58; i++) {
            if (indexInt != i) {
                vec4 bPos = texture(A, vec2((float(i) + .5) / 58., 0));
                vec4 bVel = texture(B, vec2((float(i) + .5) / 58., 0));
                if ((outPosition.w + bPos.w) * (outPosition.w + bPos.w) > dot(outPosition.xyz - bPos.xyz, outPosition.xyz - bPos.xyz)) {
                    vec3 n = normalize(outPosition.xyz - bPos.xyz);
                    float velAlongNormal = dot(outVelocity.xyz + bVel.xyz, n);
                    if(velAlongNormal < 0.) {
                        outVelocity.xyz += n * -1.5 * velAlongNormal * outVelocity.w / (outVelocity.w + bVel.w);
                    }
                }
            }
        }

        // Gravity

        float floatVar = atan(outPosition.x, outPosition.z);
        vec3 center = outPosition.xyz * .5;
        vec3 rotation = vec3(cos(floatVar), 0, -sin(floatVar)) * .3;
        vec3 down = vec3(0,0,-1);
        floatVar = (X.y - X.x) * 60. * (
            X.y < 8.9 ? 2. :
            X.y < 16.2 ? 0. :
            X.y < 16.5 ? 2. :
            X.y < 24.2 ? 0. :
            X.y < 24.9 ? 2. :
            X.y < 28. ? 0. :
            X.y < 50. ? 1. :
            X.y < 54. ? .2 :
            X.y < 64. ? 1. :
            X.y < 74. ? .2 :
            X.y < 103. ? .5 :
            X.y < 106. ? .2 :
            X.y < 144. ? smoothstep(144., 128., X.y) :
            1.
        ); // 147 music ends

        // Calulate and apply velocity

        outVelocity.xyz -= (
            X.y < 9. ? center :
                X.y < 17. ? -center :
                X.y < 25. ? center :
                X.y < 28.3 ? -center * 8. :
                X.y < 32. ? down :
                X.y < 48. ? rotation * .5 :
                X.y < 56. ? center :
                X.y < 64. ? vec3(sign(-outPosition.x), 0, 0) :
                X.y < 72. ? down :
                X.y < 88. ? vec3(
                        sign(dot(outPosition.xz, outPosition.xz) - 2.) * outPosition.xz,
                        outPosition.y
                    ).xzy * .5 :
                X.y < 96. ? down :
                X.y < 104. ? center * .8 + rotation :
                X.y < 108. ? center :
                X.y < 113. ? vec3(sign(-outPosition.x), 0, 0) :
                X.y < 129. ? down :
                X.y < 144. ? center - rotation :
                down // 147 music ends
            ) * .0017 * floatVar;
        outVelocity.xyz /= 1. + dot(outVelocity.xyz, outVelocity.xyz) * floatVar;
        outPosition.xyz += outVelocity.xyz * floatVar;
        outVelocity.xyz = outVelocity.xyz;

        // Position correction to prevent sinking

        for (int j=0; j<10; j++)
            for (int i=0; i<58; i++)
                if (indexInt != i) {
                    vec4 newVel = texture(A, vec2((float(i) + .5) / 58., 0)); // Variable reuse
                    floatVar = outPosition.w + newVel.w;
                    if (floatVar * floatVar
                        > dot(outPosition.xyz - newVel.xyz, outPosition.xyz - newVel.xyz)) {
                        outPosition.xyz = outPosition.xyz
                            + max(
                                // slop 0.01 to 0.1
                                floatVar - length(outPosition.xyz - newVel.xyz) - .005,
                                0.
                            // percent .2 - .8
                            ) * .5 * normalize(outPosition.xyz - newVel.xyz);
                    }
                }
    }
}
