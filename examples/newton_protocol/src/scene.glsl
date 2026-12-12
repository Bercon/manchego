// The path tracer: 4 samples a pixel, 4 bounces, the spheres from the physics texture A (and
// their velocities from B). outLight: lighting and a reflection id, outMotion: screen space motion, outAlbedo: albedo
layout(location = 0) out vec4 outLight; // Lighting
layout(location = 1) out vec4 outMotion; // Velocity
layout(location = 2) out vec4 outAlbedo; // Albedo

vec2 hash23(vec3 p3) {
	p3 = fract(p3 * vec3(.1031, .1030, .0973));
    p3 += dot(p3, p3.yzx+19.19);
    return fract((p3.xx+p3.yz)*p3.zy);
}

// Full blackout from start to start+duration with .5 fade outside, total length duration+1.0
//    ___     ____ 1
//       \___/     0
//       s   s+d
float blackout(float start, float dur) {
    return
        smoothstep(start, start - 1., X.y)
        + smoothstep(start + dur, start + dur + 1., X.y);
}

// ##################### Main #####################

void main() {
    outLight = vec4(0,0,0,.1);
    outAlbedo = vec4(0);

    // RENDER

    float floatVar = X.y;
    vec3 p0 = vec3(
        sin(floatVar * .1) * 2.,
        9.,
        -cos(floatVar * .2) * 1.5);
    floatVar = X.x;
    vec3 p1 = vec3(
        sin(floatVar * .1) * 2.,
        9.,
        -cos(floatVar * .2) * 1.5);
    vec3 n0 = normalize(-p0);
    vec3 x0 = normalize(vec3(n0.y, -n0.x, 0));

    vec3 seed = vec3(gl_FragCoord.xy * vec2(.831, .283184), X.y * 6.283184);
    vec3 albedo = vec3(0);
    int first = -1;
    float albedoTotal = 0.;

    for (int j=0; j<6; j++) { // Samples per pixel
        vec2 pos = (
            (vec2(1920,1080) * .5 - gl_FragCoord.xy)/1080. // Screen space: -.5 .. .5
            + (hash23(seed*(float(j)+1.)) - vec2(.5)) / vec2(1920,1080)
        ) * .6;
        vec3 rayO = p0;
        vec3 rayD = normalize(
            n0 + pos.x * x0 - pos.y * cross(n0, x0)
        );

        vec3 tint = vec3(1);
        int sphereID;
        int foundDiffuse = 0;
        float reflectedObjectId = 0.;
        for (int bounce = 0; bounce < 4; bounce++) {

            // RAYTRACING

            floatVar = 100.;
            vec4 closestSphere;
            for (int i = 0; i < 57; i++) { // Skip front wall, 57
                vec4 sphere = texture(A, vec2((float(i) + .5) * .01724, 0)); // 1/58
                vec3 m = rayO - sphere.xyz;
                float b = dot(m, rayD);
                float discr = b*b - dot(m, m) + sphere.w * sphere.w;
                float t = -b - sqrt(discr);
                // Exit if r’s origin outside s (c > 0) and r pointing away from s (b > 0)
                // A negative discriminant corresponds to ray missing sphere
                // Ray now found to intersect sphere, compute smallest t value of intersection
                if (b < 0. && discr > 0. && t < floatVar) {
                    floatVar = t;
                    closestSphere = sphere;
                    sphereID = i;
                }
            }
            if (floatVar == 100.) // Didn't hit anything
                break; // Return black

            vec3 hitNormal = ((rayO + rayD * floatVar) - closestSphere.xyz) / closestSphere.w;
            rayO += rayD * floatVar + hitNormal * .001;

            if (rayO.y > 3.) // Outside box
                break; // Return black

            // VELOCITY VECTORS

            if (first < 0) { // First hit determines velocity channel, it's integer channel thus not anti aliased
                vec3 n1 = normalize(-p1);
                vec3 x1 = normalize(vec3(n1.y, -n1.x, 0));
                vec3 rayDir1 = normalize(
                    rayO
                    + texture(B, vec2((float(sphereID) + .5) / 58. , 0)).xyz
                    - closestSphere.xyz
                    - p1);
                rayDir1 = p1 + rayDir1 * dot(n1, n1) / dot(n1, rayDir1); // Var reuse
                outMotion = vec4(
                    pos.x - dot(x1, rayDir1),
                    (pos.y - dot(-cross(n1, x1), rayDir1)) / .5625,
                    0,
                    0
                );
                first = sphereID; // Also take sphere ID from here, used for improved temporal anti aliasing
            }

            // SHADING

            // Hash function to prevent bluring reflections
            if (bounce == 1)
                reflectedObjectId += float(sphereID+1) * 100.; // +1 so zero index works
            if (bounce == 2)
                reflectedObjectId += float(sphereID+1) * 10000.;


            // 0 Back, 1 Left, 2 Right, 3 Ceiling, 4 Floor, 5 Left corner, 6 Right corner, 57 Front
            floatVar = 1.; // Reuse floatVar
            float luminosity = 0.;
            vec3 material = vec3(1);
            if (sphereID < 5) { // Walls
                vec3 coords = rayO * vec3(1.6, 1.6, .8);
                coords = sphereID > 0 ? sphereID > 2 ?  coords : coords.yzx : coords.xzy;
                coords.z *= .1;
                vec2 val = 1. - abs(1. - fract(coords.xy) * 2.);
                if (sphereID < 3)
                    val.y *= 2.;
                material = vec3(smoothstep(0., .08, min(val.x, val.y)));
                val = abs(val - .3);
                if (smoothstep(0., .03, dot(val, val)) < .6) {
                    floatVar = 0.;
                    material = vec3(1);
                } else {
                    if (X.y > 65. && X.y < 120. && sphereID < 3
                        && hash23(floor(coords + floor(X.y * .2) * 90.)).x > .9) {
                        material *= vec3(.8, .7, .6);
                        luminosity = 2. * blackout(103., 1.);
                    } else {
                        floatVar = (blackout(96., 16.) * .9 + .1) * blackout(80.5, 7.);
                        //floatVar *= blackout(80.5, 7.);
                        material = material * .5 + hash23(floor(coords)).x * .4;
                    }
                }
            } else if (sphereID < 7) { // Left corner, Right corner
                material = vec3(.1 + sin(rayO.z * 90.) * sin(rayO.z * 90.) * .4);
                if (fract(rayO.z) < .6) {
                    material += .5;
                    luminosity = 2.
                        * smoothstep(1., 7., sphereID < 6 ? X.y - 3. : X.y)
                        * blackout(8., 1.)
                        * blackout(16., 1.)
                        * blackout(24., 1.)
                        * blackout(64., 40.) // 63+42=105
                        * smoothstep(126., 123., X.y);
                    luminosity *= 6. - blackout(104., 2.) * 5.;
                }
            } else { // Sphere material
                floatVar = smoothstep(50., 51., X.y);
                if  (sphereID % 2 == 0)
                    floatVar *= .15;
                if  (sphereID % 3 == 0) { // Metal
                    if  (sphereID % 6 != 0)
                        floatVar = 0.;
                } else {
                    material = mix(
                        material,
                        mix(
                            sphereID % 3 == 1 ? vec3(1,.2,.1) : vec3(.1,.2,1),
                            sphereID % 3 == 1 ? vec3(.5,.1,1) : vec3(.1,1,.3),
                            smoothstep(66., 74., X.y)),
                        smoothstep(40., 44., X.y));
                    if (X.y > 117. && (sphereID + int(X.y) * 3) % 5 == 0) { // 147 music ends
                        luminosity = 3. * (.4 - dot(rayD, hitNormal) * .6) * smoothstep(148., 146., X.y);
                    }
                }
                floatVar = max(floatVar, 1. - blackout(80., 7.5));
            }

            //material = vec3(.7);
            //if (sphereID == 5 || sphereID == 6)
            //    luminosity = 2.;



            //if (dot(tint, tint) < .1) // If ray loses too much energy, terminate it
            //    break; // Return black

            // PREP NEXT RAY DIRECTION

            // The first glossy hit's material goes into outAlbedo instead, which the second blur
            // multiplies in, so the blur smooths the lighting and not the texture
            if (floatVar <= 0. || foundDiffuse > 0)
                tint *= material;
            rayD = reflect(rayD, hitNormal);
            if (floatVar > 0.) {
                // Use first non 0.0 glossy hit to get albedo
                if (foundDiffuse == 0) {
                    albedoTotal++;
                    albedo += material;
                    foundDiffuse = 1;
                    if (outLight.w < 1.) { // Pick first reflect ID we can create
                        outLight.w = float(reflectedObjectId) + .8 - floatVar * .8;
                    }
                }
                vec2 u = hash23(seed * (vec3(j+1, bounce+1, 1)));
                vec3 x = normalize(vec3(hitNormal.y, -hitNormal.x, 0));
                rayD = normalize(mix(rayD, // * (1. - floatVar)
                    + mat3(x, cross(hitNormal,x), hitNormal)
                        * vec3(sqrt(u.x) * vec2(cos(6.283184 * u.y), sin(6.283184 * u.y)), sqrt(1. - u.x))
                        , floatVar));
            }

            // LIGHTS

            if (luminosity > 0.) { // Hit light, return lighting color
                outLight.rgb += tint * luminosity;
                break;
            }
        }
    }
    if (albedoTotal > 0.)
        outAlbedo = vec4(albedo / albedoTotal, 0);
    outLight.rgb /= 6.;
    outLight.w += float(first);
}
