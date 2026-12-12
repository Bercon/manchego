// Necessary setup for WebGL shader.
precision highp float;

// We define the texture and 4-dimensional vector that gets the simulation step
// number, iteration, x and y resolution.
uniform sampler2D e;
uniform vec4 r;

void main() {
  // Iterations is increasing at a rate of 42 * 60 per second so it needs
  // some scaling to be used as time.
  float i = r.g * .0004;
  vec2 a = gl_FragCoord.rg / r.ba;
  // We get the data for the previous simulation step at multiple places.
  // Some steps don't require all of these, but exceptions cost bytes which are
  // less expendable than a minor performance hit.
  vec4 g = texture2D(e, a + vec2(1, 0) / r.b),
    b = texture2D(e, a - vec2(1, 0) / r.b),
    o = texture2D(e, a + vec2(0, 1) / r.a),
    f = texture2D(e, a - vec2(0, 1) / r.a),
    s = texture2D(e, a);

  // Rendering. We take the smoke as base and then as time passes we add more
  // and more velocity channel x, y components to red and green, and pressure
  // to blue. This way the output starts black and white and slowly gains color
  // as the intro progresses.
  if (r.r == 0.)
    s = vec4(
      s.a + min(i * .001, 1.) * s.rg,
      s.a + min(i * .002, .1) * s.b,
      1
    );

  // Combined Jacobi iteration, and Divergence steps. To save space, we don't
  // store divergence into a temporary texture, we just calculate it anew for
  // each Jacobi iteration. Since we are already sampling the texture that
  // contains both pressure and velocity the performance hit is minuscule.
  if (r.r == 1.)
    //     Jacobi                   Divergence
    s.b = (g.b + b.b + o.b + f.b - (g.r - b.r + o.g - f.g) * .5) * .25;

  // Gradient Subtraction.
  if (r.r == 2.)
    s.rg -= vec2(g.b - b.b, o.b - f.b) * .5;


  // Advection and emitting smoke.
  if (r.r == 3.) {
    // Advect
    s.rga = texture2D(e, a - s.rg / r.ba).rga;

    // Emit
    a -= .5;
    // Limit emitting to the bottom and top of the screen
    if (a.g * a.g > .247)
      // We use atan to create rays from the center of the screen, which
      // emit smoke. To make it wobble sin(i * .2) is used. Finally mod
      // increases the rays over time, so you start with one and have ~5
      // at the end.
      if (.01 > mod(atan(a.r, a.g) + sin(i * .2) * .5, 100. / i))
        // We emit smoke by setting the y velocity to towards center.
        // Steady flow of smoke would be pretty boring, so combination
        // of mod and sin squared produces nice random variation. The
        // speed also increases over time to produce smoke faster and
        // faster to fill the whole screen.
        s.g = -mod(i,1.) * sin(i) * sin(i) * (10. + i * .2) * a.g,
        // Emitting smoke at 1.1 so it remains perfectly white for a short
        // time despite decay.
        s.a = 1.1;

    // There is a slight decay of velocity, smoke and pressure over time. We
    // also bump it up roughly every 19 seconds to clear the whole screen
    // so the simulation resets. Finally this is used to black out the
    // screen at the very end.
    s *= i > 153. ? 0. : 1. > mod(i, 19.) ? .9 : .998;
  }

  // Finally output the results.
  gl_FragColor = s;
}