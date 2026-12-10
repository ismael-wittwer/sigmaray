// Hemisphere occlusion (appended to bvh_common.wgsl).
// params:  [rays, mode (0 = ambient occlusion, 1 = thickness), ground (0/1), ground_y, bias]
// samples: 8 floats (origin.xyz, max_dist, normal.xyz, seed bits).
// out:     4 floats. AO: (visibility, bent.xyz unnormalised). Thickness: (mean hit distance / max_dist, 0, 0, 0).
@group(0) @binding(4) var<storage, read> samples: array<f32>;
@group(0) @binding(5) var<storage, read_write> out: array<f32>;

fn pcg(v: u32) -> u32 {
    let s = v * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

// Orthonormal basis around n (Duff et al. 2017); columns are tangent, bitangent, n.
fn onb(n: vec3<f32>) -> mat3x3<f32> {
    let s = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    return mat3x3<f32>(vec3<f32>(1.0 + s * n.x * n.x * a, s * b, -s * n.x), vec3<f32>(b, s + n.y * n.y * a, -n.y), n);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.y * dims.width + gid.x;
    if (gid.x >= dims.width || idx >= dims.count) { return; }
    let s = idx * 8u;
    let o = vec3<f32>(samples[s], samples[s + 1u], samples[s + 2u]);
    let maxd = max(samples[s + 3u], 1e-6);
    let n = vec3<f32>(samples[s + 4u], samples[s + 5u], samples[s + 6u]);
    let seed = bitcast<u32>(samples[s + 7u]);
    let rays = max(u32(params[0]), 1u);
    let thickness = params[1] > 0.5;
    let ground = params[2] > 0.5;
    let gy = params[3];
    let bias = params[4];

    let axis = select(n, -n, thickness);
    let basis = onb(axis);
    let r1 = f32(pcg(seed) & 0xffffffu) / 16777216.0;
    let r2 = f32(pcg(seed ^ 0x9e3779b9u) & 0xffffffu) / 16777216.0;
    let start = o + axis * bias;
    var vis = 0.0;
    var bent = vec3<f32>(0.0);
    var dist = 0.0;
    for (var i = 0u; i < rays; i++) {
        let u1 = fract((f32(i) + 0.5) / f32(rays) + r1);
        let u2 = fract(f32(i) * 0.618034 + r2);
        let r = sqrt(u1);
        let phi = 6.2831853 * u2;
        let d = basis * vec3<f32>(r * cos(phi), r * sin(phi), sqrt(max(0.0, 1.0 - u1)));
        if (thickness) {
            let hit = trace_ray(start, d, 0.0, maxd, false);
            dist += select(maxd, hit.x, hit.x >= 0.0);
        } else {
            let hit = trace_ray(start, d, 0.0, maxd, true);
            var occluded = hit.x >= 0.0;
            if (!occluded && ground && d.y < -1e-6) {
                let tg = (gy - start.y) / d.y;
                occluded = tg > 0.0 && tg < maxd;
            }
            if (!occluded) {
                vis += 1.0;
                bent += d;
            }
        }
    }
    let w = idx * 4u;
    if (thickness) {
        out[w] = dist / (f32(rays) * maxd);
        out[w + 1u] = 0.0;
        out[w + 2u] = 0.0;
        out[w + 3u] = 0.0;
    } else {
        out[w] = vis / f32(rays);
        out[w + 1u] = bent.x;
        out[w + 2u] = bent.y;
        out[w + 3u] = bent.z;
    }
}
