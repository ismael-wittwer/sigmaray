// Shared BVH traversal for the ray-casting kernels.
// nodes: 8 floats (min.xyz, left_or_first bits, max.xyz, count bits). count == 0 => interior node,
//        children at left_or_first and left_or_first + 1.
// tris:  9 floats per triangle.
struct Dims { width: u32, height: u32, count: u32, extra: u32 }
@group(0) @binding(0) var<uniform> dims: Dims;
@group(0) @binding(1) var<storage, read> params: array<f32>;
@group(0) @binding(2) var<storage, read> nodes: array<f32>;
@group(0) @binding(3) var<storage, read> tris: array<f32>;

fn node_min(i: u32) -> vec3<f32> { return vec3<f32>(nodes[i * 8u], nodes[i * 8u + 1u], nodes[i * 8u + 2u]); }
fn node_max(i: u32) -> vec3<f32> { return vec3<f32>(nodes[i * 8u + 4u], nodes[i * 8u + 5u], nodes[i * 8u + 6u]); }
fn node_left(i: u32) -> u32 { return bitcast<u32>(nodes[i * 8u + 3u]); }
fn node_count(i: u32) -> u32 { return bitcast<u32>(nodes[i * 8u + 7u]); }

fn vert(t: u32, k: u32) -> vec3<f32> {
    let b = t * 9u + k * 3u;
    return vec3<f32>(tris[b], tris[b + 1u], tris[b + 2u]);
}

fn slab(o: vec3<f32>, inv_d: vec3<f32>, lo: vec3<f32>, hi: vec3<f32>, tmax: f32) -> f32 {
    let t0 = (lo - o) * inv_d;
    let t1 = (hi - o) * inv_d;
    let tmin_v = min(t0, t1);
    let tmax_v = max(t0, t1);
    let tn = max(max(tmin_v.x, tmin_v.y), max(tmin_v.z, 0.0));
    let tf = min(min(tmax_v.x, tmax_v.y), min(tmax_v.z, tmax));
    if (tn <= tf) { return tn; }
    return 1e30;
}

// Closest (or any) hit: (t or -1, triangle index bits, u, v).
fn trace_ray(o: vec3<f32>, d: vec3<f32>, tmin: f32, tmax_in: f32, any_hit: bool) -> vec4<f32> {
    var tmax = tmax_in;
    let inv_d = 1.0 / select(d, vec3<f32>(1e-20), abs(d) < vec3<f32>(1e-20));
    var best = vec4<f32>(-1.0, 0.0, 0.0, 0.0);
    var stack: array<u32, 64>;
    var sp = 1u;
    stack[0] = 0u;
    loop {
        if (sp == 0u) { break; }
        sp -= 1u;
        let n = stack[sp];
        if (slab(o, inv_d, node_min(n), node_max(n), tmax) >= 1e29) { continue; }
        let count = node_count(n);
        let first = node_left(n);
        if (count > 0u) {
            for (var i = 0u; i < count; i++) {
                let t = first + i;
                let v0 = vert(t, 0u);
                let e1 = vert(t, 1u) - v0;
                let e2 = vert(t, 2u) - v0;
                let p = cross(d, e2);
                let det = dot(e1, p);
                if (abs(det) < 1e-12) { continue; }
                let inv_det = 1.0 / det;
                let s = o - v0;
                let u = dot(s, p) * inv_det;
                if (u < -1e-6 || u > 1.0 + 1e-6) { continue; }
                let q = cross(s, e1);
                let v = dot(d, q) * inv_det;
                if (v < -1e-6 || u + v > 1.0 + 1e-6) { continue; }
                let th = dot(e2, q) * inv_det;
                if (th > tmin && th < tmax) {
                    tmax = th;
                    best = vec4<f32>(th, bitcast<f32>(t), u, v);
                }
            }
            if (any_hit && best.x >= 0.0) { break; }
        } else if (sp + 2u <= 64u) {
            // Visit the nearer child first.
            let a = first;
            let b = first + 1u;
            let ta = slab(o, inv_d, node_min(a), node_max(a), tmax);
            let tb = slab(o, inv_d, node_min(b), node_max(b), tmax);
            if (ta < tb) {
                stack[sp] = b;
                stack[sp + 1u] = a;
            } else {
                stack[sp] = a;
                stack[sp + 1u] = b;
            }
            sp += 2u;
        }
    }
    return best;
}
