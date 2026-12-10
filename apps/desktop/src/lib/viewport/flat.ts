/** One shader for the 2D, tiling and compare views: pan/zoom, channel isolation, overlays. */
export const flatVertex = /* glsl */ `
varying vec2 vUv;
void main() {
  vUv = uv;
  gl_Position = vec4(position.xy, 0.0, 1.0);
}
`;

export const flatFragment = /* glsl */ `
uniform sampler2D mapA;
uniform sampler2D mapB;
uniform sampler2D overlay;
uniform bool hasA;
uniform bool hasB;
uniform bool hasOverlay;
uniform bool srgbA;
uniform bool srgbB;
uniform int channel;
uniform int mode;
uniform vec2 view;
uniform vec2 sizeA;
uniform vec2 sizeB;
uniform float zoom;
uniform vec2 pan;
uniform float split;
uniform vec3 checkA;
uniform vec3 checkB;
uniform vec3 overlayColor;
uniform float overlayAmount;
uniform bool tileGrid;
varying vec2 vUv;

vec3 toSRGB(vec3 c) {
  return mix(c * 12.92, 1.055 * pow(max(c, vec3(0.0)), vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c));
}

vec2 snap(vec2 uv, vec2 size) {
  return zoom > 3.0 ? (floor(uv * size) + 0.5) / size : uv;
}

// Gradients come from the unwrapped coordinates so fract() at tile borders doesn't pick the smallest mip.
vec4 fetch(sampler2D t, vec2 uv, vec2 gx, vec2 gy, vec2 size, bool srgb) {
  vec4 c = textureGrad(t, snap(uv, size), gx, gy);
  if (srgb) c.rgb = toSRGB(c.rgb);
  return c;
}

vec3 isolate(vec4 c) {
  if (channel == 1) return vec3(c.r);
  if (channel == 2) return vec3(c.g);
  if (channel == 3) return vec3(c.b);
  if (channel == 4) return vec3(c.a);
  return c.rgb;
}

void main() {
  vec2 px = vUv * view;
  vec2 uv = (px - view * 0.5 - pan) / (zoom * sizeA) + 0.5;
  // Taken before any branch: derivatives are undefined in non-uniform control flow.
  vec2 gx = dFdx(uv);
  vec2 gy = dFdy(uv);
  bool inside = mode == 1
    ? all(greaterThanEqual(uv, vec2(-1.0))) && all(lessThan(uv, vec2(2.0)))
    : all(greaterThanEqual(uv, vec2(0.0))) && all(lessThan(uv, vec2(1.0)));
  if (!inside || !hasA) {
    gl_FragColor = vec4(0.0);
    return;
  }
  vec2 tuv = mode == 1 ? fract(uv) : uv;
  float splitX = split * view.x;
  bool showB = mode == 2 && hasB && px.x < splitX;
  vec4 c = showB ? fetch(mapB, tuv, gx, gy, sizeB, srgbB) : fetch(mapA, tuv, gx, gy, sizeA, srgbA);
  float checker = mod(floor(px.x / 10.0) + floor(px.y / 10.0), 2.0);
  vec3 bg = mix(checkA, checkB, checker);
  vec3 col = mix(bg, isolate(c), channel == 0 ? c.a : 1.0);
  if (hasOverlay && !showB) {
    float o = textureGrad(overlay, tuv, gx, gy).r;
    col = mix(col, overlayColor, clamp(o * overlayAmount, 0.0, 1.0));
  }
  if (mode == 1 && tileGrid) {
    vec2 d = abs(uv - floor(uv + 0.5)) * sizeA * zoom;
    col = mix(col, vec3(1.0), (1.0 - smoothstep(0.0, 1.25, min(d.x, d.y))) * 0.35);
  }
  if (mode == 2 && hasB) {
    col = mix(col, vec3(1.0), 1.0 - smoothstep(0.5, 1.5, abs(px.x - splitX)));
  }
  gl_FragColor = vec4(col, 1.0);
}
`;
