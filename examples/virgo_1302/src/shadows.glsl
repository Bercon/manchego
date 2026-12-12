// The shadow map, one 128x128 layer at a time (X.y): each quarter of the layer is one of the four
// lights, marching outwards from it. shadowOut[0]: the light left at this step (into the shadow
// texture's layer X.y), shadowOut[1]: the optical depth so far (into a texture read back as A for
// the next layer)
out vec4 shadowOut[2];

void main() {
  vec3 s = vec3(
    gl_FragCoord.xy,
    X.y + .5
  ) / 128.;

  vec3 d = vec3(
    s.z < .5
      ? .5 + s.z * 3.
      : 2. + (s.z - .5) * 32.,
    .95 + fract(s.y * 2.) * 1.25,
    (fract(s.x * 2.) - .5) * 6.2832
  );

  shadowOut[1] =
    min(X.y, 1.) * texture(A, vec3(s.xy, .5 / 128.))
      + V(vec3(
        2.1 * smoothstep(121., 127., X.x)
        * sign(s.x - .5) + d.x * sin(d.y) * cos(d.z),
        d.x * sin(d.y) * sin(d.z),
        d.x * cos(d.y) + sign(s.y - .5) * .3
    ))
    * (s.z < .5 ? .015 : .12)
    ;
  shadowOut[0] = exp(-shadowOut[1]) / d.x;
}
