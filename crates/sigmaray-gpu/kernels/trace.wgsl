// Ray / BVH traversal (appended to bvh_common.wgsl). params: [any_hit]
// rays: 8 floats (origin.xyz, tmin, dir.xyz, tmax).
// out:  4 floats per ray (t or -1, triangle index bits, u, v).
@group(0) @binding(4) var<storage, read> rays: array<f32>;
@group(0) @binding(5) var<storage, read_write> out: array<f32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.y * dims.width + gid.x;
    if (gid.x >= dims.width || idx >= dims.count) { return; }
    let r = idx * 8u;
    let o = vec3<f32>(rays[r], rays[r + 1u], rays[r + 2u]);
    let d = vec3<f32>(rays[r + 4u], rays[r + 5u], rays[r + 6u]);
    let hit = trace_ray(o, d, rays[r + 3u], rays[r + 7u], params[0] > 0.5);
    let w = idx * 4u;
    out[w] = hit.x;
    out[w + 1u] = hit.y;
    out[w + 2u] = hit.z;
    out[w + 3u] = hit.w;
}
