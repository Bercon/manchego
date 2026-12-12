// The path tracer: one sample per pixel per draw, averaged into the texture A

// Globals
float time;
float curDist;
float inside = 1.;
float PI = acos(-1.);
float tmp;
vec4 material;
vec3 rand;

vec3 cosineSampleHemisphere(vec3 n){
  float r = sqrt(rand.x);
  float theta = 2. * PI * rand.y;
  vec3 B = normalize( cross( n, vec3(0.0,1.0,1.0) ) );
  return normalize(r * sin(theta) * B + sqrt(1.0 - rand.x) * n + r * cos(theta) * cross( B, n ));
}

//////////////////// MATH ////////////////////

vec3 qRotate(vec3 p, vec4 q) {
  return p + 2.0 * cross(q.xyz, cross(q.xyz, p) + q.w * p);
}

//////////////////// TEXTURE ////////////////////

float noise(vec3 p) { // Simplex 3D noise
  vec3 s = floor(p + (p.x + p.y + p.z) / 3.);
  vec3 x = p - s + (s.x + s.y + s.z) / 6.;
  vec3 i = step(x.yzx, x);
	vec3 i1 = i * (1. - i.zxy);
  vec3 i2 = 1. - i.zxy * (1. - i);
	vec3 x1 = x - i1 + 1. / 6.;
	vec3 x2 = x - i2 + 1. / 3.;
	vec3 x3 = x - .5;
	vec4 w = max(
    .6 - vec4(
      dot(x, x),
      dot(x1, x1),
      dot(x2, x2),
      dot(x3, x3)
    ),
    0.
  );
	return .5 + 18. * dot(
    vec4(
      dot(D(s), x),
      dot(D(s + i1), x1),
      dot(D(s + i2), x2),
      dot(D(s + 1.), x3)
    ),
    w * w * w * w
  );
}

//////////////////// BEZIER ////////////////////

// By iq: https://www.shadertoy.com/view/ldj3Wh
vec2 fBezier(vec3 pos, vec3 A, vec3 B, vec3 C) {
  vec3 a = B - A;
  vec3 b = A - 2. * B + C;
  vec3 c = a * 2.;
  vec3 d = A - pos;
  vec3 t;

  float kk = 1. / dot(b, b);
  float kx = kk * dot(a, b);
  float ky = kk * (2. * dot(a, a) + dot(d, b)) / 3.;

  float p = ky - kx*kx;
  float p3 = p*p*p;
  float q = kx*(2.0*kx*kx - 3.0*ky) + kk * dot(d, a);
  float h = q * q + 4.0 * p3;

  if(h >= 0.0) {
    h = sqrt(h);
    p3 /= q;
    vec2 x = abs(p) < 0.001 ? vec2(p3, -p3 - q) :  (vec2(h, -h) - q) * .5;
    x = sign(x) * pow(abs(x), vec2(1./3.));
    kk = clamp(x.x + x.y - kx, 0.0, 1.);
    t = d + (c + b * kk) * kk;
    return vec2(sqrt(dot(t, t)), kk);
  }
  float z = sqrt(-p);
  float v = acos(q / (p * z * 2.)) / 3.;
  float m = cos(v);
  float n = sin(v) * 1.732050808;
  a = clamp(vec3(m + m, -n - m, n - m) * z - kx, 0., 1.);
  t = d + (c + b * a.x) * a.x;
  kx = dot(t, t);
  t = d + (c + b * a.y) * a.y;
  ky = dot(t, t);
  if( ky < kx )
    return vec2(sqrt(ky), a.y );

  return vec2(sqrt(kx), a.x);
}

float fBezier4(vec3 p, vec3 A, vec3 AB, vec3 BC, vec3 C) {
  vec3 B = (AB + BC) * .5;
  return min(fBezier(p, A, AB, B), fBezier(p, B, BC, C)).x;
}

//////////////////// PRIMITIVES ////////////////////

float fEllipsoid( vec3 p, vec3 r ) {
  return (tmp = length(p/r)) < 1. ? (tmp - 1.) * min(min(r.x, r.y), r.z) : tmp * (tmp - 1.) / length( p / (r * r));
}

float fCylinder(vec3 p, float r, float h) {
  p.xy = abs(vec2(length(p.xy),p.z)) - vec2(r,h);
  return min(max(p.x,p.y),0.0) + length(max(p.xy,0.0));
}

float fCircle(vec3 p, float r) {
	return length(vec2(p.z, length(p.xy) - r));
}

//////////////////// OPERATIONS ////////////////////

float unionSmooth(float d1, float d2, float k) {
  return mix( d2, d1, (tmp = clamp( .5 + .5*(d2-d1)/k, .0, 1. )) ) - k * tmp * (1. - tmp);
}

float diffSmooth(float d2, float d1, float k) {
  return mix( d2, -d1, (tmp = clamp( .5 - .5*(d2+d1)/k, .0, 1. )) ) + k * tmp * (1. - tmp);
}

void closest(float f, vec4 m) {
  if (curDist > f) {
    curDist = f;
    material = m;
  }
}

//////////////////// OBJECTS ////////////////////

void fNeedle(vec3 p) {
  vec2 c = vec2(sin(.12), cos(.12));
  vec2 q = vec2( length(p.xy), -(p.z - 1.2) );
  closest(max(
    fCylinder(p, .03, 1.2),
    length(q - c * max(dot(q, c), 0.0)) * sign(q.x * c.y - q.y * c.x)
  ) - .0105, vec4(p, 0));
}

void fCup(vec3 p) {
  if ((tmp = length(p) - .9) > .2) { closest(tmp, vec4(0)); return; }
  p /= 1.3;
  closest(
    unionSmooth(
      diffSmooth(
        unionSmooth(
          fBezier(vec3(length(p.xy), 0, p.z), vec3(.4, 0, .4), vec3(.4, 0, 0), vec3(0)).x - 0.015,
          fCircle(p - vec3(0,0,.01), .2) - .03,
          .025
        ),
        length(vec3(abs(p.xy) - vec2(.141, .141), p.z + .02)) - .03,
        0.03),
      fBezier4(p - clamp( p, -.02,.02), vec3(.4, 0, .34), vec3(.56, 0, .41), vec3(0.54, 0, .13), vec3(0.3, 0, .1))  - .025,
      .03
    ) * 1.3,
    vec4(5)
  );
}

void fPlate(vec3 p) {
  if ((tmp = length(p) - .8) > .2) { closest(tmp, vec4(0)); return; }
  p /= 1.3;
  closest(
    unionSmooth(
      fBezier(vec3(length(p.xy), 0, p.z), vec3(.6, 0, .12), vec3(.39, 0,  -0.01), vec3(0)).x - 0.0125,
      fCircle(p - vec3(0,0,.01), .25) - .03,
      .02
    ) * 1.3,
    vec4(5)
  );
}

void fSpoon(vec3 p) {
  if ((tmp = length(p - vec3(.8,0,0)) - 1.) > .2) { closest(tmp, vec4(0)); return; }
  float e = fEllipsoid(p, vec3(.45, .3, .3));
  vec2 b = fBezier(p, vec3(.33, 0, -.305), vec3(.36, 0, .08), vec3(1.6, 0, .26));
  vec2 b2 = fBezier(p, vec3(.456, 0, -0.53) , vec3(.5, 0, -.09), vec3(1.8, 0, .08));
  closest(
    diffSmooth(
      diffSmooth(
        unionSmooth(
          diffSmooth(
            abs(e) - .012,
            -fEllipsoid(p + vec3(0,0,.4), vec3(.45, .3, .3)),
            .01),
          diffSmooth(
            b.x - .09 + (1. - b.y * b.y) * .05,
            b2.x - .25,
            .01),
          .05),
        e + .012,
        .005),
      -min(e - .012, -p.z - .18),
      .01),
    vec4(6)
  );
}

void fLid(vec3 p) {
  if ((tmp = length(p) - .8) > .2) { closest(tmp, vec4(0)); return; }
  closest(
    unionSmooth(
      unionSmooth(
        fBezier(vec3(length(p.xy), 0, p.z), vec3(.49, .0, 0), vec3(.25, .0,  .21), vec3(0, 0, .2)).x - 0.015,
        length(p - vec3(0,0,.32)) - .1,
        .07
      ),
      fCircle(p - vec3(0,0,-.03), .43) - .04,
      0.03
    ),
    vec4(p, 4)
  );
}

void fTeapot(vec3 p) {
  // Body
  float ellipsoid = diffSmooth(
    fEllipsoid(p + vec3(0,0,.1), vec3(1, 1, .8)), // Body
    p.z + .8, // Slice bottom
    .2);

  if (ellipsoid > .9)
    closest(ellipsoid - .7, vec4(0));
  else {
    // Spout
    vec3 sp = qRotate(p + vec3(.7,0,.1), vec4(0, 0.342, 0, 0.939));
    float spout = diffSmooth(
      fBezier4(vec3(length(sp.xy), 0.0001, sp.z),
        vec3(.3, .0, 0),
        vec3(.4, .0, .1),
        vec3(.0, .0, .9),
        vec3(.09, .0, 1.2)
      ) - 0.035,
      dot(sp - vec3(0,0,1.1), normalize(vec3(-.5, 0, -.8))),
      0.035);

    // Handle
    vec2 seg1 = fBezier(p, vec3(1.1, 0, .65), vec3(.9, 0, .65), vec3(.77, 0, .43));
    float handle = seg1.x - seg1.y * seg1.y * .03;
    seg1 = fBezier(p, vec3(1.1, 0, .65), vec3(1.36, 0, .65), vec3(1.4, 0, .3));
    handle = min(handle, seg1.x);
    seg1 = fBezier(p, vec3(1.4, 0, .3), vec3(1.46, 0, -.2), vec3(.77, 0, -.4));
    handle = min(handle, seg1.x - seg1.y * seg1.y * .04);
    handle = unionSmooth(handle - .085, length(p - vec3(1.17,0,.71)) - .055, .06); // Handle bump

    float body =
      unionSmooth(
        diffSmooth(
          unionSmooth(
            ellipsoid, // Body
            fCylinder(p - vec3(0, 0, .68), .55, .015) - .05, // Top lip
          .1),
          fCylinder(p - vec3(0, 0, .68), .5, .3), .03), // Drill top hole,
        fCylinder(p + vec3(0, 0, .7), .55, .015) - .05,  // Bottom foot
      .2);

    float res = max(unionSmooth(unionSmooth(body, handle, .1), spout, .1), -(ellipsoid + .06)); // Hollow out

    if (res < .05) // Only evaluate noise if close enough that it would matter
      res += noise(p * 10.) * .002; // Noise

    closest(res, vec4(p + vec3(0, 0, .1), handle < min(spout, body) ? 2 : 3));
  }
}

void fKnitting(vec3 p) {
  p.x += noise(p * 4.) * .05;
  p.y += noise(p * 4. + vec3(10)) * .05;

  p.z += sin(p.y * 8. + p.x * 4.) * .03;
  p.z -= 1. - cos(clamp(p.x * .3, -1., 1.));
  p.z -= 1. - cos(clamp(p.y * (.45 + .05 * time), -2., 2.));

  for (float i = 0.; i < 4.; i++) {
    float phase = floor(i * .5 + .1);
    vec3 q = p * 15. + vec3(mod(i,2.),phase,0);
    vec2 c = vec2(1, 2) * clamp(floor(q.xy / vec2(1, 2) + .5), -vec2(19,26), vec2(20, 27));
    q.xy = q.xy - c;
    q.x *= mod(c.x, 2.) * 2. - 1.;
    if (i == 0.) { // If we are far away, just approximate distance with sphere and skip 8x bezier curve
      if ((tmp = length(q) - 2.) > 1.) {
        closest(tmp * .066, vec4(0)); // 1. / 15. * .9 == 0.06
        break;
      }
    }
    c.x =
      fBezier4(q, vec3(.5, .4, 0), vec3(-.2, .4, 0), vec3(-.3, -.2, .5), vec3(0, -.5, .5)) - .3 + .1 * noise(q * vec3(12,2,12));
    closest(c.x * .06, vec4(c.x, abs((c.y * 2. - i - phase) * (1. - phase * 2.)) + 150., 0, 1)); // 1. / 15. * .9 == 0.06 Safety factor to account for space deformation
    p *= vec3(1, -1, 1);
  }
}

//////////////////// TRACING ////////////////////


void field(vec3 p) {
  curDist = 100.;

  fTeapot(qRotate(p - vec3(-1.4, 0.34, 0.67), vec4(-0.195, 0.106, -0.975, -.0045)));
  fLid(qRotate(p - mix(vec3(-0.77, -.013, 1.9), vec3(-.81, -.013, 1.85), time), vec4(-0.266, -0.103, -0.307, 0.908)));
  fKnitting(qRotate(p - vec3(1.3, -.27, -0.87), vec4(-.00432, 0.108, 0.632, 0.767)));
  fNeedle(qRotate(p - vec3(0.082, 0.3, -0.11), mix(vec4(0.777, -0.15, -0.17, -0.587), vec4(0.745, -0.148, -0.261, -0.596), time)));
  fNeedle(qRotate(p - vec3(0.92, -0.61, -0.5), vec4(0.632, -0.457, -0.616, -0.109)));
  if (p.x > 0.) {
    float teaThickness =
      .05
      + sin(p.x * 15. + time * 1.5) * .01
      + cos(p.y * 15. + time * 1.5) * .01;
    closest(fBezier(p, vec3(.16, 0.25, .78), vec3(1.1, .1, 1.4), vec3(2.2, -.1, .2)).x - teaThickness, vec4(7));
    closest(fBezier(p, vec3(2.5, -.3, .4), vec3(2.7, -.8, 2), mix(vec3(1.3, -.3, 1.7), vec3(1.4, -.3, 1.8), time)).x - teaThickness, vec4(7));

    fCup(qRotate(p - vec3(2.6, -0.18, 0.25), vec4(-0.119, 0.301, 0.325, 0.889)));
    fPlate(qRotate(p - vec3(2.7, -0.17, -0.08), mix(vec4(-0.106, 0.156, 0.497, 0.847), vec4(-0.0788, 0.125, 0.486, 0.861), time)));
    fSpoon(qRotate(p - mix(vec3(3.2, -0.71, 0.84), vec3(3.3, -0.75, 0.87), time), mix(vec4(-0.415, 0.0586, 0.904, 0.0811), vec4(-0.408, 0.0718, 0.909, 0.0511), time)));
  } else {
    fCup(qRotate(p - mix(vec3(-1.9, -1.6, .18), vec3(-2, -1.6, .22), time), vec4(-0.0414, -0.164, 0.314, 0.934)));
    fPlate(qRotate(p - mix(vec3(-1.9, -1.5, -.18), vec3(-1.9, -1.5, -0.14), time), vec4(0.12, -0.168, -0.206, 0.956)));
    fSpoon(qRotate(p - mix(vec3(-.86, -0.92, -0.27), vec3(-.91, -0.92, -.24), time), vec4(-0.05, -0.109, 0.983, -0.137)));
  }
}

vec3 calcNormal(vec3 p) {
  vec4 e = vec4(0.0005, 0, 0, 0);
  vec4 v;
  for(int i=0; i<4; i++) {
    field(p + e.xyz);
    v.x = curDist;
    e = e.wxyz;
    v = v.wxyz;
  }
  return normalize(v.xwz - v.y);
}

//////////////////// SHADING ////////////////////

float flowers(vec4 mat, float a, float b) {
  b = atan(sqrt(mat.x * mat.x + mat.y * mat.y), mat.z) / PI * b  + .6;
  vec2 uv = .5 - fract(abs(vec2(atan(mat.y, mat.x) / PI * a, b) + vec2(floor(mod(b, 2.)), .0) * .5));
  a = mod(atan(uv.y, uv.x) + PI * .2, PI * .4) - PI * .2;
  uv = vec2(cos(a), sin(a)) * length(uv);
  uv.x -= noise(mat.xyz * 10.) * .08;
  return min(
    length(uv) - .05,
    diffSmooth(
      length(uv - vec2(.28,0)) - .13,
      fEllipsoid(vec3(uv - vec2(.3,0), 0) + vec3(.1,0,0), vec3(.1, .025, 1)),
      0.05
    )
  );
}

//////////////////// MAIN ////////////////////

void main() {
  gl_FragColor = texture2D(A, gl_FragCoord.xy / vec2(1920,1080));
  rand = D(vec3(gl_FragCoord.xy, gl_FragColor.w));
  time = fract(rand.z * 1000.); // Motion blur
  vec2 np = (gl_FragCoord.xy + rand.xy * 0.5) / vec2(1920,1080) * 2. - 1.;
  np.y *= 1080./1920.;
  rand = abs(D(rand*2.));
  ////////// CAMERA
  vec3 origin = vec3(-0.3990, -3.0709, 0.5419);
  vec3 fw = normalize(vec3(0,0,.4) - origin);
	vec3 rt = normalize(cross(fw, normalize(vec3(0,0,1))));
	mat3 transform = mat3(rt, fw, cross(rt, fw));
  float len = length(np); // -1 ... 1
  vec3 dir = normalize(transform * vec3(np / len * sin(len), cos(len)).xzy);
  vec3 color = vec3(1);
  vec3 result = vec3(0);

  fw = origin + dir * 3.; // Focus distance
  origin += transform * vec3(rand.x, 0, rand.y) * .05; // Depth of field
  dir = normalize(fw - origin);

  for (int i = 0; i < 4; i++) { // Bounces
    float dist = .001;
    for (int i = 0; i <150; i++) { // Shadows i from surrounding loop, but we don't care
      field(origin + dir * dist);
      curDist *= inside;
      dist += max(curDist, 0.0005);
      if (curDist < 0.0001 || dist > 9.) break;
    }

    if (dist > 0.0 && dist < 9.) {
      rand = abs(D(rand*2.));
      vec3 pos = origin + dir * dist;
      vec3 normal = calcNormal(pos);
      vec3 diffuse = vec3(.56);
      float eta = 1.08 - 0.42 * inside;
      float spots = 0.;
      float fresnel = 0.;
      float blue = 0.;

      if (material.w == 3. && length(material.xy) > .52) { // body + spout
        if (flowers(material, 7.5, 10.) > .0) blue = 1.;
        if (material.z > .64) blue = 1.; // Near rim solid blue
        if (material.z < -.63) blue = 0.; // White bottom
        if (length(material.xyz) > 1.17) blue = 1.; // Tip of spout solid blue
        else if (material.z > .69 ) spots = 1.;
      } else if (material.w == 4.) { // lid
        if (flowers(material - vec4(0,0,-.25,0), 2.5, 4.) > 0.) blue = 1.;
        if (material.z > .205) spots = 1.;
        if (material.z < -.01) blue = 0.;
      } else if (material.w == 2.)  // handle
        spots = dot(normal, normalize(pos-vec3(-2.3, .2, 1.4)));
      else if (material.w == 0.) { // needle
        float n = noise(material.xyz * vec3(150,150,2));
        diffuse = mix(vec3(0.97, 0.8, 0.7), vec3(.72, .49, .28), n * n) * .6;
      } else if (material.w == 1.) // knitting
        diffuse = mix(
          vec3(1, .2, 0),
          vec3(1,0.718,0.012),
          fract(material.y * PI)
        ) * .4;

      if (material.w > 1.) { // Not needle, knitting
        float cosThetaI = abs(dot(dir, normal));
        float sinThetaTSq = eta * eta * (1.0 - cosThetaI * cosThetaI);
        if (sinThetaTSq > 1.0) fresnel = 1.0; // Total internal reflection
        else {
          float cosThetaT = sqrt(max(1.0 - sinThetaTSq, 0.0));
          float rs = (eta * cosThetaT - cosThetaI) / (eta * cosThetaT + cosThetaI);
          float rp = (eta * cosThetaI - cosThetaT) / (eta * cosThetaI + cosThetaT);
          fresnel = mix(0.04, 1.0, (rs * rs + rp * rp) * .5);
        }
      }

      if (rand.z < fresnel || material.w == 6.) { // Reflect / clear coat or spoon
        dir = reflect(dir, normal);
        if (material.w < 5.) // Blurry teapot + lid
          dir = normalize(dir + cosineSampleHemisphere(normal) * .06);
      } else if (material.w == 7.) { // Refract
        if (inside < 0.)
          color *= exp(-(1. - vec3(1., .4, .2)) * dist * 35.); // Absorption
        dir = refract(dir, normal * inside, eta);
        inside *= -1.;
      } else {
        if (spots > 0.) {
          vec3 a = material.xyz  * 20.;
          vec3 fp = floor(a);
          blue = 1. - smoothstep(.3, .1, length(.5 - (a - fp) - D(fp) * .3));
        }
        color *= mix(diffuse, vec3(.035, .1, .314), blue);
        dir = cosineSampleHemisphere(normal);
      }

      origin = pos + normal * 0.005 * inside;

    } else {
      float coord = atan(dir.y, dir.x);
      float f = (1. + dir.z) * .5 + .1;
      if (abs(dir.z) < .6 && coord > -1. && coord < .2)
        result = color * 2.5; // Fill Right side
      else if (abs(dir.z) < .6 && coord < -2.2)
        result = color * 6.5; // Primary
      else {
        dir = qRotate(dir, normalize(vec4(0, 0,  -0.14, 0.99 + time *.3)));
        result = color
          * f * f * f * (.5 + .5 * dir.y)
          * (sin(atan(dir.z, dir.x) * 12.) < 0. ? vec3(.3,.27,.24) : vec3(.19,.22,.24));
      }

      break;
    }
  }

  gl_FragColor = vec4(
    mix(gl_FragColor.rgb, result, 1. / (gl_FragColor.w + 1.)),
    gl_FragColor.w + 1.
  );
}
