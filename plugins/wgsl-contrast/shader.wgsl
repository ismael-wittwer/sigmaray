// Bindings and helpers (dims, params, in_<input>, fetch_<input>(x, y), param_<name>(),
// store(x, y, v), uv(x, y), hash(p)) are generated from generator.toml and prepended.

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= dims.width || id.y >= dims.height) { return; }
    let c = fetch_image(i32(id.x), i32(id.y));
    let rgb = (c.rgb - vec3<f32>(0.5)) * param_amount() + vec3<f32>(0.5);
    store(id.x, id.y, vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), c.a));
}
