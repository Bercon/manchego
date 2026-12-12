// The glow: the image (B) blurred in direction X, run twice; the second time (X.x > 0) the
// unblurred image (D) is added back
out vec4 blurOut;

uniform sampler2D B, D;

void main() {
  for (float i = -40.; i < 40.; i += 2.)
    blurOut += texture(B, (.5 + i * X + gl_FragCoord.xy) / vec2(1920,1080))
      / (abs(i) + 2.) * .4;

  if (0. < X.x)
    blurOut += pow(texture(D, gl_FragCoord.xy / vec2(1920, 1080)), vec4(.7));

  blurOut.a = 1.;
}
