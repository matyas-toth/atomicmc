/** The shapes of the light. "wisps" is that of the banners in `assets/brand`. */
export const KINDS = ["wisps", "eclipse", "dunes", "ripples", "flow", "folds"] as const;
export type Kind = (typeof KINDS)[number];

export const VERTEX = `attribute vec2 p; void main() { gl_Position = vec4(p, 0., 1.); }`;

export const FRAGMENT = `
precision highp float;
uniform vec2 size; uniform float time, seed, glow, dpr, kind; uniform vec4 calm;

float hash(vec2 p) { vec3 q = fract(vec3(p.xyx) * .1031); q += dot(q, q.yzx + 33.33); return fract((q.x + q.y) * q.z); }
float noise(vec2 p) {
  vec2 i = floor(p), f = fract(p); f = f * f * (3. - 2. * f);
  return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x), mix(hash(i + vec2(0, 1)), hash(i + 1.), f.x), f.y);
}
float r(float n) { return fract(sin(seed * 12.9898 + n * 78.233) * 43758.5453) * min(seed, 1.); }
float band(float a, float b, float x) { float t = clamp((x - a) / (b - a), 0., 1.); return t * t * (3. - 2. * t); }

// Light along x = base + k * max(along - from, 0) ^ e. It fades over "left" on one side and "right" on the other.
float wisp(float x, float along, float base, float k, float from, float e, float left, float right) {
  float a = max(along - from, 0.);
  float d = x - (base + k * pow(a, e));
  float slope = a > 0. ? k * e * pow(max(a, .02), e - 1.) : 0.;
  float q = d / sqrt(1. + slope * slope) * 1.12;
  return q > 0. ? exp(-pow(q / right, 1.2)) : exp(q / left);
}

vec3 lit(float l) {
  vec3 a = vec3(.290, .102, .486), b = vec3(.545, .227, .490), c = vec3(.914, .529, .400), d = vec3(1., .851, .690), e = vec3(1., .980, .941);
  a *= a; b *= b; c *= c; d *= d; e *= e;
  vec3 m = l < .25 ? mix(a, b, l / .25) : l < .5 ? mix(b, c, (l - .25) / .25) : l < .78 ? mix(c, d, (l - .5) / .28) : mix(d, e, min((l - .78) / .27, 1.));
  return sqrt(m);
}

float smoothNoise(vec2 p) { return noise(p) * .65 + noise(p * 2.1 + 9.) * .35; }

// The other shapes. "p" counts in short sides of the picture, with the origin at its bottom left; "far" is its size.
float shape(vec2 p, vec2 far, float t) {
  float a = r(1.), b = r(2.), c = r(3.);
  if (kind < 1.5) { // eclipse
    float d = length(p - far * vec2(.5 + .5 * (a - .5), .42 + .35 * (b - .5))) - (.30 + .16 * c + .015 * sin(t * .4));
    float side = .55 + .45 * sin(atan(p.y - far.y * .5, p.x - far.x * .5) + a * 6.3 + t * .12);
    return (d > 0. ? exp(-d / (.10 + .34 * side)) : exp(d / .035)) * (.35 + .85 * side);
  }
  if (kind < 2.5) { // dunes
    float l = 0.;
    for (int i = 0; i < 4; i++) {
      float f = float(i);
      float crest = far.y * (.14 + .25 * f) + .16 * sin(p.x * (1.9 + .5 * r(f + 4.)) + r(f + 7.) * 6.3 + t * (.12 + .04 * f)) + .05 * sin(p.x * 4.3 + f * 2. - t * .1);
      float d = crest - p.y;
      l = d > 0. ? max(l * smoothstep(0., .5, d), (1. - .17 * f) * exp(-d / (.13 + .10 * r(f + 3.)))) : max(l, .5 * exp(d / .03));
    }
    return l * 1.05;
  }
  if (kind < 3.5) { // ripples
    float d = length(p - far * vec2(a > .5 ? 1.05 : -.05, b > .5 ? 1.02 : -.02)) + .10 * smoothNoise(p * 2.4 + t * .08);
    float w = fract(d * (2.1 + 1.1 * c) - t * .035);
    return (pow(w, 5.) + .8 * exp(-w / .05)) * (1.15 - .32 * d);
  }
  if (kind < 4.5) { // flow
    vec2 q = p * 1.15 + seed;
    vec2 w = vec2(smoothNoise(q + t * .05), smoothNoise(q + 5.2 - t * .04));
    float n = smoothNoise(q + 2.6 * w);
    return 1.1 * pow(1. - abs(2. * n - 1.), 5.) + .9 * smoothstep(.62, .86, w.x);
  }
  // folds
  float u = (p.x + (a - .5) * .9 * p.y) * (2.1 + 1.4 * b) + .35 * sin(p.y * 1.7 + c * 6. + t * .15);
  float w = fract(u - t * .02);
  float edge = exp(-(1. - w) / .30) * smoothstep(1., .965, w);
  return edge * (.45 + .75 * smoothNoise(vec2(floor(u - t * .02) * 3.1, p.y * 1.3 + t * .06)));
}

void main() {
  vec2 uv = gl_FragCoord.xy / size;
  float s = min(size.x, size.y), aspect = clamp(max(size.x, size.y) / s, 1., 5.);
  bool land = size.x >= size.y;
  // "along" runs over the long side from 0 to 5, "x" over the short one from 0 to 1.
  float x = land ? uv.y : uv.x, along = (land ? uv.x : 1. - uv.y) * aspect;
  float k = min(5. / aspect, 9.);
  float A = along * k, B = 5. - (aspect - along) * k, y = land ? 1. - x : x;
  A += (r(10.) - .5) * 1.1; B += (r(11.) - .5) * .9;
  float th = clamp(.52 + .16 * aspect, .6, 1.) * (1. + .35 * r(8.));
  float t = time;
  float w1 = .05 * sin(t * .23 + r(1.) * 6.), w2 = .05 * sin(t * .17 + 2. + r(2.) * 6.), w3 = .06 * sin(t * .13 + 4. + r(3.) * 6.);

  float L = 0.;
  L += band(2.7, .7, A) * wisp(x, A, .15 + .3 * r(1.) + w1, .275, 0., 1.5, .30 * th, .035 * th);
  L += band(2.1, .9, A) * wisp(x, A, .42 + .25 * r(2.) + w2, .25, 0., 1.4, .05 * th, .045 * th);
  L += 1.1 * band(1.1, .2, A) * wisp(x, A, .80 - .2 * r(3.) + w3, .4, 0., 2., .035 * th, .40 * th);
  L += .75 * band(2.3, 3.1, B) * band(3.9, 3., B) * wisp(y, B, 1.02 + w3, -.62 - .2 * r(4.), 2.55, .85, .04 * th, .16 * th);
  L += .7 * band(3., 3.4, B) * band(4.8, 3.9, B) * wisp(y, B, 1.05 - .3 * r(5.) + w1, -.55, 3.1, .9, .02 * th, .06 * th);
  L += 1.15 * band(3.4, 4.4, B) * wisp(y, B, 1.45 - .5 * r(6.) + w2, -.62, 3.4, .95, .20 * th, .50 * th);

  if (kind > .5) L = max(shape(uv * size / s, size / s, t), 0.);
  L = min(L * (.8 + .4 * noise(uv * vec2(aspect, 1.) * 2.2 + seed * 7. + t * .05)), 1.15);
  vec2 c = abs(uv - vec2(calm.x, 1. - calm.y)) / max(calm.zw, vec2(.001));
  float quiet = calm.z > 0. ? exp(-pow(pow(c.x, 2.6) + pow(c.y, 2.6), 1.25)) : 0.;
  L *= (1. - .96 * quiet) * glow;

  float g = (uv.x + 1. - uv.y) / 2.;
  vec3 top = vec3(.227, .078, .400), mid = vec3(.290, .102, .486), low = vec3(.173, .059, .333);
  vec3 base = (g < .5 ? mix(top, mid, g * 2.) : mix(mid, low, g * 2. - 1.)) * (1. - .16 * quiet) * mix(.62, 1., min(glow, 1.));
  vec3 color = mix(base, lit(L), band(0., .3, L));

  vec2 cell = gl_FragCoord.xy / max(dpr, 1.);
  float grain = (hash(floor(cell)) + hash(floor(cell * .71 + 17.)) + hash(floor(cell * .53 + 41.)) - 1.5) * 1.6;
  float m = clamp((color.r + color.g + color.b) / 3., 0., 1.);
  color += grain * .05 * (.45 + 2.6 * m * (1. - m));
  gl_FragColor = vec4(color, 1.);
}`;
