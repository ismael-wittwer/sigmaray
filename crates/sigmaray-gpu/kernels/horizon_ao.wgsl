// params: [radius_px, directions, steps, depth_px, wrap (0 repeat, 1 clamp)]
struct Dims { width: u32, height: u32, count: u32, extra: u32 }
@group(0) @binding(0) var<uniform> dims: Dims;
@group(0) @binding(1) var<storage, read> params: array<f32>;
@group(0) @binding(2) var<storage, read> height: array<f32>;
@group(0) @binding(3) var<storage, read_write> out: array<f32>;

fn fetch(x: i32, y: i32) -> f32 {
    let w = i32(dims.width);
    let h = i32(dims.height);
    var px: i32;
    var py: i32;
    if (params[4] > 0.5) {
        px = clamp(x, 0, w - 1);
        py = clamp(y, 0, h - 1);
    } else {
        px = ((x % w) + w) % w;
        py = ((y % h) + h) % h;
    }
    return height[u32(py) * dims.width + u32(px)];
}

// Bilinear height lookup at a fractional pixel position.
fn sample(p: vec2<f32>) -> f32 {
    let f = floor(p);
    let t = p - f;
    let x = i32(f.x);
    let y = i32(f.y);
    let a = mix(fetch(x, y), fetch(x + 1, y), t.x);
    let b = mix(fetch(x, y + 1), fetch(x + 1, y + 1), t.x);
    return mix(a, b, t.y);
}

fn hash(p: vec2<u32>) -> f32 {
    var h = p.x * 374761393u + p.y * 668265263u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    return f32(h & 0xffffu) / 65535.0;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= dims.width || gid.y >= dims.height) { return; }
    let radius = params[0];
    let dirs = max(u32(params[1]), 1u);
    let steps = max(u32(params[2]), 1u);
    let depth = params[3];
    let p = vec2<f32>(f32(gid.x), f32(gid.y));
    let h0 = fetch(i32(gid.x), i32(gid.y)) * depth;
    let jitter = hash(gid.xy);
    var occlusion = 0.0;
    for (var d = 0u; d < dirs; d++) {
        let angle = (f32(d) + jitter) / f32(dirs) * 6.28318530718;
        let dir = vec2<f32>(cos(angle), sin(angle));
        var max_sin = 0.0;
        for (var s = 1u; s <= steps; s++) {
            let dist = radius * f32(s) / f32(steps);
            let h = sample(p + dir * dist) * depth;
            let dh = h - h0;
            let sin_e = dh / sqrt(dh * dh + dist * dist);
            // Distance falloff keeps far-away horizons from over-darkening.
            let falloff = 1.0 - (dist / radius) * (dist / radius) * 0.5;
            max_sin = max(max_sin, sin_e * falloff);
        }
        occlusion += max_sin;
    }
    out[gid.y * dims.width + gid.x] = clamp(1.0 - occlusion / f32(dirs), 0.0, 1.0);
}
