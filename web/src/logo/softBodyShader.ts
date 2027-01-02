/**
 * The soft body of Zeno and of the bots: a shape described by its distance to every point, found by walking along the
 * line of sight. The middle of the body is the origin and its radius about .575; the picture shows 2.24 units, see `softBody`.
 */
export const SOFT_SHAPES = ["plain", "bear", "cat", "bunny", "sprout", "curl", "drop"] as const;
export const SOFT_MATERIALS = ["smooth", "fur", "metal", "slime"] as const;

const define = (prefix: string, names: readonly string[]) => names.map((name, i) => `#define ${prefix}_${name.toUpperCase()} ${i}`).join("\n");

export const VERTEX = `#version 300 es
layout(location = 0) in vec2 p;
void main() { gl_Position = vec4(p, 0, 1); }`;

export const FRAGMENT = `#version 300 es
precision highp float;
${define("SHAPE", SOFT_SHAPES)}
${define("MAT", SOFT_MATERIALS)}
uniform float res;
uniform int shape, mat;
uniform vec3 skin, tile;
out vec4 o;

// Joins two shapes with a soft edge, and cuts one out of the other with one.
float smin(float a, float b, float k) { float h = max(k - abs(a - b), 0.) / k; return min(a, b) - h * h * k * .25; }
float smax(float a, float b, float k) { return -smin(-a, -b, k); }
float ell(vec3 p, vec3 r) { float a = length(p / r), b = length(p / (r * r)); return a * (a - 1.) / b; }
// A cone with round ends, from a to b.
float cone(vec3 p, vec3 a, vec3 b, float r1, float r2) {
  vec3 ba = b - a, pa = p - a;
  float l2 = dot(ba, ba), rr = r1 - r2, a2 = l2 - rr * rr, il2 = 1. / l2, y = dot(pa, ba), z = y - l2;
  vec3 x = pa * l2 - ba * y;
  float x2 = dot(x, x), y2 = y * y * l2, z2 = z * z * l2, k = sign(rr) * rr * rr * x2;
  if (sign(z) * a2 * z2 > k) return sqrt(x2 + z2) * il2 - r2;
  if (sign(y) * a2 * y2 < k) return sqrt(x2 + y2) * il2 - r1;
  return (sqrt(x2 * a2 * il2) + y * rr) * il2 - r1;
}
mat2 rot(float a) { float c = cos(a), s = sin(a); return mat2(c, -s, s, c); }

float head(vec3 p) { return length(p) - .565; }
float leaf(vec3 p, float r) {
  float d = smax(length(p - vec3(.15, 0, 0)) - r, length(p + vec3(.15, 0, 0)) - r, .05);
  return smax(d, abs(p.z - .25 * p.x * p.x) - .05, .07);
}
float body(vec3 p) {
  if (shape == SHAPE_DROP) {
    vec3 q = p - vec3(.02, -.12, 0);
    float d = smin(length(q) - .54, cone(q, vec3(0, .16, 0), vec3(-.2, .72, 0), .38, .1), .28);
    return smin(d, cone(q, vec3(-.2, .72, 0), vec3(-.28, .83, 0), .1, .055), .1);
  }
  float d = head(p);
  // What grows on the head leans with it: it looks to the upper right.
  vec3 q = p; q.xy = rot(-.12) * q.xy; q.xz = rot(.3) * q.xz;
  if (shape == SHAPE_BEAR) {
    for (float s = -1.; s < 2.; s += 2.) {
      vec3 e = q - vec3(s * .40, .47, -.02);
      d = smin(d, smax(ell(e, vec3(.215, .215, .13)), -ell(e - vec3(0, -.015, .15), vec3(.13, .13, .11)), .06), .09);
    }
  } else if (shape == SHAPE_CAT) {
    for (float s = -1.; s < 2.; s += 2.) {
      vec3 e = q * vec3(s, 1, 1.5);
      float ear = smax(cone(e, vec3(.30, .34, 0), vec3(.45, .74, 0), .235, .06), -cone(e - vec3(0, 0, .235), vec3(.32, .40, 0), vec3(.43, .66, 0), .13, .02), .07);
      d = smin(d, ear * .8, .09);
    }
  } else if (shape == SHAPE_BUNNY) {
    vec3 e = q * vec3(1, 1, 1.35);
    float up = smax(cone(e, vec3(-.2, .4, 0), vec3(-.37, .98, 0), .125, .165), -cone(e - vec3(0, 0, .175), vec3(-.24, .56, 0), vec3(-.365, .95, 0), .06, .105), .06);
    float bent = smin(cone(e, vec3(.22, .4, -.02), vec3(.31, .84, -.04), .125, .145), cone(e, vec3(.31, .84, -.04), vec3(.62, .74, .1), .145, .155), .08);
    d = smin(d, min(up, bent) * .85, .09);
  } else if (shape == SHAPE_SPROUT) {
    vec3 l = q - vec3(-.215, .80, 0), r = q - vec3(.215, .87, 0);
    l.xy = rot(1.15) * l.xy; r.xy = rot(-.75) * r.xy;
    d = smin(d, smin(cone(q, vec3(0, .44, 0), vec3(.01, .70, 0), .065, .045), min(leaf(l, .285), leaf(r, .30)), .07), .1);
  } else if (shape == SHAPE_CURL) {
    float c = smin(cone(q, vec3(.02, .34, 0), vec3(.05, .64, 0), .24, .1), cone(q, vec3(.05, .64, 0), vec3(-.05, .82, 0), .1, .055), .1);
    d = smin(d, smin(c, cone(q, vec3(-.05, .82, 0), vec3(-.17, .84, 0), .055, .035), .06), .2);
  }
  return d;
}
vec3 normal(vec3 p) {
  const vec2 e = vec2(.0025, -.0025);
  return normalize(e.xyy * body(p + e.xyy) + e.yyx * body(p + e.yyx) + e.yxy * body(p + e.yxy) + e.xxx * body(p + e.xxx));
}
// Less light where something else is near.
float open(vec3 p, vec3 n) {
  float a = 0., w = 1.;
  for (int i = 1; i < 5; i++) { float h = .05 * float(i); a += (h - body(p + n * h)) * w; w *= .65; }
  return clamp(1. - a * 2.6, 0., 1.);
}
float hash(vec3 p) { p = fract(p * .3183 + .1); p *= 17.; return fract(p.x * p.y * p.z * (p.x + p.y + p.z)); }
float light(vec3 c) { return dot(c, vec3(.3, .6, .1)); }

const vec3 LAMP = vec3(-.42, .66, .62);
vec3 matte(vec3 n, float ao) {
  vec3 l = normalize(LAMP);
  float rim = pow(1. - max(n.z, 0.), 2.6), low = smoothstep(.25, -.95, n.y), lum = light(skin);
  vec3 dark = mix(skin * skin * .72 + skin * .06, skin * vec3(.43, .41, .42), smoothstep(.3, .85, lum));
  vec3 c = mix(dark, skin, smoothstep(.08, .90, dot(n, l) * .5 + .5));
  c = mix(c, vec3(1), (.22 - .14 * smoothstep(.3, .9, lum)) * pow(max(dot(n, normalize(l + vec3(0, 0, 1.1))), 0.), 7.));
  // The colour of the tile comes back from below and around the edge, less so from a pale one.
  c = mix(c, tile * 1.08 + .05, mix(.34 * low + .42 * rim * (low * .7 + .3), .04 * low + .08 * rim, smoothstep(.45, .85, light(tile))));
  return c * mix(vec3(.5) + tile * .2, vec3(1), ao);
}
// The studio a metal body mirrors.
vec3 studio(vec3 r) {
  float y = r.y + .12 * sin(r.x * 2.);
  vec3 c = mix(vec3(.36, .38, .43), vec3(1.05), smoothstep(-.02, .75, y));
  c = mix(c, vec3(.07, .075, .1), smoothstep(.1, -.02, y) * smoothstep(-.5, -.08, y));
  c = mix(c, tile * .55 + .3, smoothstep(-.2, -.8, y));
  return c + vec3(1.1) * smoothstep(.16, .1, abs(r.x + .5)) * smoothstep(.34, .26, abs(r.y - .5)) * .9;
}
vec3 metal(vec3 n, float ao) {
  vec3 c = studio(reflect(vec3(0, 0, -1), n)) * mix(skin, vec3(1), pow(1. - max(n.z, 0.), 4.) * .6) * 1.06;
  return mix(c * .55, c, ao);
}
vec4 slime(vec3 n, float ao) {
  float edge = pow(1. - max(n.z, 0.), 1.7), through = smoothstep(-.1, 1., dot(n, normalize(vec3(.5, -.72, .35))));
  vec3 c = mix(mix(skin, tile, .22), skin * skin * .5 + tile * .16, smoothstep(0., .85, edge));
  c = (c + (skin * .5 + .12) * through * through * .8) * mix(.72, 1., ao);
  float shine = smoothstep(.930, .948, dot(n, normalize(vec3(-.46, .62, .66)))), spot = smoothstep(.982, .988, dot(n, normalize(vec3(-.76, .2, .6))));
  c = mix(c, vec3(1), max(shine * .94, spot * .8));
  c = mix(c, vec3(1), .35 * smoothstep(.72, 1., edge) * smoothstep(.1, -.8, n.y));
  float a = max(mix(.74, .97, edge), max(shine, spot) * .96);
  return vec4(c * a, a);
}
// Everything below returns premultiplied, linear colour.
vec4 solid(vec2 uv) {
  float z = 1.2;
  for (int i = 0; i < 90 && z > -1.; i++) {
    vec3 p = vec3(uv, z);
    float d = body(p);
    if (d < .0008) {
      vec3 n = normal(p);
      float ao = open(p, n);
      return mat == MAT_SLIME ? slime(n, ao) : vec4(mat == MAT_METAL ? metal(n, ao) : matte(n, ao), 1);
    }
    z -= d * .85;
  }
  return vec4(0);
}
// A coat of single hairs around the body, which bend down and lie in tufts.
const mat3 TURN = mat3(.36, .48, -.80, -.80, .60, 0., .48, .64, .60);
vec4 fur(vec2 uv) {
  const float LONG = .10;
  vec4 acc = vec4(0);
  float z = 1.2;
  for (int i = 0; i < 70; i++) {
    vec3 p = vec3(uv, z);
    float d = body(p);
    if (d > LONG) { z -= max(d - LONG, .004) * .9; if (z < -1.) break; continue; }
    vec3 n = normal(p);
    if (d < .004) { acc += (1. - acc.a) * vec4(matte(n, open(p, n)) * .8, 1); break; }
    float h = d / LONG;
    vec3 q = p - n * d;
    float sway = sin(q.x * 9. + q.y * 5.) * .5 + sin(q.y * 11. - q.x * 4.) * .4;
    q += vec3(.35 * sway, -.5 + .3 * sway, .1) * d * (.3 + h * .9);
    // The hairs stand in a grid; turned, and a little out of line, it does not show.
    vec3 cell = TURN * (q + .006 * sin(q.yzx * 31.)) * 44., f = fract(cell) - .5, along = TURN * n;
    f -= along * dot(f, along);
    float one = hash(floor(cell)), a = smoothstep(.1, -.12, length(f) - .52 * (1. - h / (.45 + .55 * one))) * .62;
    acc += (1. - acc.a) * vec4(matte(n, 1.) * mix(.74, 1.3, smoothstep(0., .8, h)) * (.86 + .24 * one) * a, a);
    if (acc.a > .98) break;
    z -= .0045 + .004 * h;
  }
  return acc;
}
void main() {
  vec2 uv = (gl_FragCoord.xy / res * 2. - 1.) * 1.12;
  uv.y += .16;
  vec4 c = mat == MAT_FUR ? fur(uv) : solid(uv);
  o = c.a > 0. ? vec4(pow(clamp(c.rgb / c.a, 0., 1.), vec3(1. / 2.2)) * c.a, c.a) : vec4(0);
}`;
