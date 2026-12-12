precision highp float;
// The previous frame's sum of samples (rgb) and the sample count (a); unit 0
uniform sampler2D A;

// Pseudo RNG (Dave Hoskins' hash without sine), -1 ... 1
vec3 D(vec3 p) {
  p = fract(p * vec3(.1031, .1030, .0973));
  p += dot(p, p.yxz + 33.33);
  return fract((p.xxy + p.yxx) * p.zyx) * 2. - 1.;
}
