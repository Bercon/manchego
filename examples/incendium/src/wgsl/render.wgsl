@compute @workgroup_size(8,8)
fn n(@builtin(global_invocation_id) global_id: vec3u) {
    var b = vec2f(global_id.xy);
    var r = D(vec3(vec2f(global_id.xy), u.t)); // Same as composite.wgsl
    /*@ALTERNATIVE*/
    var c = (b + r.xy - .5 * vec2f(P_CANVAS_WIDTH, P_CANVAS_HEIGHT)) / P_CANVAS_WIDTH; /*@OR*/
    var c = (b + r.xy - vec2f(P_CANVAS_WIDTH, P_CANVAS_HEIGHT) / 2) / P_CANVAS_WIDTH; /*@END_ALTERNATIVE*/

    var o = smoothstep(32, 36, u.t); // Orthographic / pinhole transition
    var t = max(0, u.t - 32) * o;
    var a = 2.8 - .8 * abs(cos(t * .1));
    var p = vec3( // Camera position
        sin(t * .3) * a,
        cos(t * .3) * a,
        sin(t * .1) - .2 * o
    );
    // Camera basis
    var z = normalize(-p);
    var x = normalize(vec3(z.y, -z.x, 0));
    var y = cross(z, x);
    // Basic pinhole camera dir
    var d = z
        + c.x * x // * fov
        + c.y * y; // * fov
    // Ortho projection blend
    p = mix(
        /*@ALTERNATIVE*/
        p + x * c.x * 2 + y * c.y * 2 + y * .4375, /*@OR*/
        p + x * c.x * 2 + y * c.y * 2 + y * (P_CANVAS_WIDTH - P_CANVAS_HEIGHT) / P_CANVAS_WIDTH, /*@END_ALTERNATIVE*/
        p,
        o);
    d = normalize(mix(z, d, o));
    // Ray-box intersection
    /*@REORDER*/
    x = (-1 - p) / d;/*@AND*/
    y = (1 - p) / d; /*@END_REORDER*/
    z = min(x, y);
    x = max(x, y);
    /*@REORDER*/
    t = max(z.x, max(z.y, z.z));/*@AND*/
    o = min(x.x, min(x.y, x.z)); /*@END_REORDER*/
    x = vec3(0); // Color
    if (t <= o) { // Hit
        /*@REORDER*/
        a = 1; /*@AND*/
        t = P_STEP_LENGTH * r.z + max(0, t); /*@END_REORDER*/
        while (t < o) { // Raymach loop
            /*@ALTERNATIVE*/
            var s = trilerp4(&smoke_out, .5 + .5 * (p + d * t + 1) * P_GRID_RES); /*@OR*/
            var s = trilerp4(&smoke_out, .5 + (p + d * t + 1) * P_GRID_RES_BY_2); /*@END_ALTERNATIVE*/
            /*@REORDER*/
            s.w *= P_STEP_LENGTH * P_OPTICAL_DENSITY;/*@AND*/
            t += P_STEP_LENGTH;/*@END_REORDER*/
            a *= exp(-s.w);
            x += a * s.xyz * s.w;
        }
    }
    velocity_out[global_id.x + global_id.y * P_CANVAS_WIDTH] = vec4(x, 1);
}
