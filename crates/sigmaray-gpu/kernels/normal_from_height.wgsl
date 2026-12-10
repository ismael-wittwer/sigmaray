// params: [strength, kernel (0 sobel, 1 scharr, 2 central), y_sign, wrap (0 repeat, 1 clamp)]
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
    if (params[3] > 0.5) {
        px = clamp(x, 0, w - 1);
        py = clamp(y, 0, h - 1);
    } else {
        px = ((x % w) + w) % w;
        py = ((y % h) + h) % h;
    }
    return height[u32(py) * dims.width + u32(px)];
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= dims.width || gid.y >= dims.height) { return; }
    let x = i32(gid.x);
    let y = i32(gid.y);
    var a = 1.0;
    var b = 2.0;
    var norm = 8.0;
    let k = u32(params[1]);
    if (k == 1u) { a = 3.0; b = 10.0; norm = 32.0; }
    if (k == 2u) { a = 0.0; b = 1.0; norm = 2.0; }
    let dx = (a * (fetch(x + 1, y - 1) - fetch(x - 1, y - 1))
            + b * (fetch(x + 1, y) - fetch(x - 1, y))
            + a * (fetch(x + 1, y + 1) - fetch(x - 1, y + 1))) / norm;
    let dy = (a * (fetch(x - 1, y + 1) - fetch(x - 1, y - 1))
            + b * (fetch(x, y + 1) - fetch(x, y - 1))
            + a * (fetch(x + 1, y + 1) - fetch(x + 1, y - 1))) / norm;
    let s = params[0];
    let n = normalize(vec3<f32>(-dx * s, dy * s * params[2], 1.0));
    let i = (gid.y * dims.width + gid.x) * 3u;
    out[i] = n.x * 0.5 + 0.5;
    out[i + 1u] = n.y * 0.5 + 0.5;
    out[i + 2u] = n.z * 0.5 + 0.5;
}
