//! Mesh loading. All loaders return meshes in a single convention:
//! right-handed, triangles counter-clockwise, UV origin at the bottom-left (OpenGL / OBJ / Blender).

use std::io::Write;
use std::path::Path;

use glam::{Mat3, Mat4, Vec3};
use sigmaray_core::{Error, Mesh, Result};

pub fn load_mesh(path: impl AsRef<Path>) -> Result<Mesh> {
    let path = path.as_ref();
    if !path.exists() {
        return Err(Error::NotFound(path.display().to_string()));
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mut mesh = match ext.as_str() {
        "obj" => load_obj(path)?,
        "gltf" | "glb" => load_gltf(path)?,
        "ply" => load_ply(path)?,
        "fbx" => load_fbx(path)?,
        _ => return Err(Error::input(format!("unsupported mesh format '.{ext}' (expected obj, gltf, glb, ply, fbx)"))),
    };
    if mesh.triangles.is_empty() {
        return Err(Error::input(format!("{} contains no triangles", path.display())));
    }
    mesh.ensure_normals();
    mesh.validate()?;
    Ok(mesh)
}

fn load_obj(path: &Path) -> Result<Mesh> {
    let (models, materials) = tobj::load_obj(path, &tobj::GPU_LOAD_OPTIONS).map_err(|e| Error::input(format!("obj: {e}")))?;
    let material_names: Vec<String> = materials.map(|m| m.into_iter().map(|m| m.name).collect()).unwrap_or_default();
    let mut out = Mesh { material_names, ..Default::default() };
    let has_materials = models.iter().any(|m| m.mesh.material_id.is_some());
    for model in models {
        let m = model.mesh;
        let n = m.positions.len() / 3;
        let part = Mesh {
            positions: m.positions.as_chunks::<3>().0.iter().map(|p| [p[0], p[1], p[2]]).collect(),
            normals: (m.normals.len() == n * 3).then(|| m.normals.as_chunks::<3>().0.iter().map(|p| [p[0], p[1], p[2]]).collect()),
            uvs: (m.texcoords.len() == n * 2).then(|| m.texcoords.as_chunks::<2>().0.iter().map(|p| [p[0], p[1]]).collect()),
            colors: (m.vertex_color.len() == n * 3).then(|| m.vertex_color.as_chunks::<3>().0.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect()),
            triangles: m.indices.as_chunks::<3>().0.iter().map(|t| [t[0], t[1], t[2]]).collect(),
            material_ids: None,
            material_names: Vec::new(),
        };
        let mat = m.material_id.unwrap_or(0) as u32;
        let tri_count = part.triangles.len();
        out.append(&part);
        if has_materials {
            let ids = out.material_ids.get_or_insert_with(Vec::new);
            ids.resize(out.triangles.len() - tri_count, 0);
            ids.extend(std::iter::repeat_n(mat, tri_count));
        }
    }
    Ok(out)
}

fn load_gltf(path: &Path) -> Result<Mesh> {
    let (doc, buffers, _) = gltf::import(path).map_err(|e| Error::input(format!("gltf: {e}")))?;
    let mut out = Mesh { material_names: doc.materials().map(|m| m.name().unwrap_or("material").to_string()).collect(), ..Default::default() };
    let scene = doc.default_scene().or_else(|| doc.scenes().next()).ok_or_else(|| Error::input("gltf has no scene"))?;
    let mut stack: Vec<(gltf::Node, Mat4)> = scene.nodes().map(|n| (n, Mat4::IDENTITY)).collect();
    while let Some((node, parent)) = stack.pop() {
        let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        let normal_m = Mat3::from_mat4(world).inverse().transpose();
        if let Some(mesh) = node.mesh() {
            for prim in mesh.primitives() {
                if prim.mode() != gltf::mesh::Mode::Triangles {
                    continue;
                }
                let reader = prim.reader(|b| Some(&buffers[b.index()]));
                let Some(pos) = reader.read_positions() else { continue };
                let positions: Vec<[f32; 3]> = pos.map(|p| world.transform_point3(Vec3::from(p)).to_array()).collect();
                let n = positions.len();
                let normals = reader.read_normals().map(|it| it.map(|v| (normal_m * Vec3::from(v)).normalize_or(Vec3::Z).to_array()).collect());
                // glTF UVs have their origin top-left; flip to bottom-left.
                let uvs = reader.read_tex_coords(0).map(|t| t.into_f32().map(|[u, v]| [u, 1.0 - v]).collect());
                let colors = reader.read_colors(0).map(|c| c.into_rgba_f32().collect());
                let indices: Vec<u32> = match reader.read_indices() {
                    Some(i) => i.into_u32().collect(),
                    None => (0..n as u32).collect(),
                };
                let mut tris: Vec<[u32; 3]> = indices.as_chunks::<3>().0.iter().map(|t| [t[0], t[1], t[2]]).collect();
                if world.determinant() < 0.0 {
                    tris.iter_mut().for_each(|t| t.swap(1, 2));
                }
                let part = Mesh { positions, normals, uvs, colors, triangles: tris, material_ids: None, material_names: vec![] };
                let mat = prim.material().index().unwrap_or(0) as u32;
                let before = out.triangles.len();
                out.append(&part);
                let ids = out.material_ids.get_or_insert_with(Vec::new);
                ids.resize(before, 0);
                ids.extend(std::iter::repeat_n(mat, part.triangles.len()));
            }
        }
        stack.extend(node.children().map(|c| (c, world)));
    }
    Ok(out)
}

fn load_ply(path: &Path) -> Result<Mesh> {
    use ply_rs::ply::Property as P;
    let mut f = std::io::BufReader::new(std::fs::File::open(path)?);
    let parser = ply_rs::parser::Parser::<ply_rs::ply::DefaultElement>::new();
    let ply = parser.read_ply(&mut f).map_err(|e| Error::input(format!("ply: {e}")))?;
    let scalar = |p: Option<&P>| -> Option<f32> {
        Some(match p? {
            P::Float(v) => *v,
            P::Double(v) => *v as f32,
            P::Int(v) => *v as f32,
            P::UInt(v) => *v as f32,
            P::Short(v) => *v as f32,
            P::UShort(v) => *v as f32,
            P::Char(v) => *v as f32,
            P::UChar(v) => *v as f32 / 255.0,
            _ => return None,
        })
    };
    let list = |p: Option<&P>| -> Option<Vec<u32>> {
        Some(match p? {
            P::ListInt(v) => v.iter().map(|&i| i as u32).collect(),
            P::ListUInt(v) => v.clone(),
            P::ListUChar(v) => v.iter().map(|&i| i as u32).collect(),
            P::ListShort(v) => v.iter().map(|&i| i as u32).collect(),
            P::ListUShort(v) => v.iter().map(|&i| i as u32).collect(),
            P::ListChar(v) => v.iter().map(|&i| i as u32).collect(),
            _ => return None,
        })
    };
    let verts = ply.payload.get("vertex").ok_or_else(|| Error::input("ply has no vertex element"))?;
    let mut m = Mesh::default();
    let has_n = verts.first().is_some_and(|v| v.contains_key("nx"));
    let uv_keys = if verts.first().is_some_and(|v| v.contains_key("u")) { ("u", "v") } else { ("s", "t") };
    let has_uv = verts.first().is_some_and(|v| v.contains_key(uv_keys.0));
    let has_c = verts.first().is_some_and(|v| v.contains_key("red"));
    let (mut normals, mut uvs, mut colors) = (vec![], vec![], vec![]);
    for v in verts {
        let g = |k: &str| scalar(v.get(k)).unwrap_or(0.0);
        m.positions.push([g("x"), g("y"), g("z")]);
        if has_n {
            normals.push([g("nx"), g("ny"), g("nz")]);
        }
        if has_uv {
            uvs.push([g(uv_keys.0), g(uv_keys.1)]);
        }
        if has_c {
            let a = if v.contains_key("alpha") { g("alpha") } else { 1.0 };
            colors.push([g("red"), g("green"), g("blue"), a]);
        }
    }
    if let Some(faces) = ply.payload.get("face") {
        for f in faces {
            let idx = list(f.get("vertex_indices").or_else(|| f.get("vertex_index"))).unwrap_or_default();
            for i in 1..idx.len().saturating_sub(1) {
                m.triangles.push([idx[0], idx[i], idx[i + 1]]);
            }
        }
    }
    m.normals = has_n.then_some(normals);
    m.uvs = has_uv.then_some(uvs);
    m.colors = has_c.then_some(colors);
    Ok(m)
}

#[cfg(feature = "fbx")]
fn load_fbx(path: &Path) -> Result<Mesh> {
    let opts = ufbx::LoadOpts { generate_missing_normals: true, target_unit_meters: 1.0, ..Default::default() };
    let scene = ufbx::load_file(&path.to_string_lossy(), opts).map_err(|e| Error::input(format!("fbx: {e:?}")))?;
    let mut out = Mesh::default();
    let mut material_index = std::collections::HashMap::<String, u32>::new();
    for node in scene.nodes.iter() {
        let Some(mesh) = node.mesh.as_ref() else { continue };
        let xf = &node.geometry_to_world;
        let mut part = Mesh::default();
        let (mut normals, mut uvs, mut colors, mut mats) = (vec![], vec![], vec![], vec![]);
        let mut tri_idx = Vec::new();
        for (fi, face) in mesh.faces.iter().enumerate() {
            tri_idx.clear();
            let ntri = ufbx::triangulate_face_vec(&mut tri_idx, mesh, *face);
            let mat_name = mesh
                .face_material
                .get(fi)
                .and_then(|&mi| node.materials.get(mi as usize).or_else(|| mesh.materials.get(mi as usize)))
                .map(|m| m.element.name.to_string())
                .unwrap_or_else(|| "default".into());
            let next = material_index.len() as u32;
            let mat_id = *material_index.entry(mat_name).or_insert(next);
            for t in 0..ntri as usize {
                let base = part.positions.len() as u32;
                for k in 0..3 {
                    let ix = tri_idx[t * 3 + k] as usize;
                    let p = ufbx::transform_position(xf, mesh.vertex_position[ix]);
                    part.positions.push([p.x as f32, p.y as f32, p.z as f32]);
                    if mesh.vertex_normal.exists {
                        let n = ufbx::transform_direction(xf, mesh.vertex_normal[ix]);
                        normals.push(Vec3::new(n.x as f32, n.y as f32, n.z as f32).normalize_or(Vec3::Z).to_array());
                    }
                    if mesh.vertex_uv.exists {
                        let uv = mesh.vertex_uv[ix];
                        uvs.push([uv.x as f32, uv.y as f32]);
                    }
                    if mesh.vertex_color.exists {
                        let c = mesh.vertex_color[ix];
                        colors.push([c.x as f32, c.y as f32, c.z as f32, c.w as f32]);
                    }
                }
                part.triangles.push([base, base + 1, base + 2]);
                mats.push(mat_id);
            }
        }
        part.normals = mesh.vertex_normal.exists.then_some(normals);
        part.uvs = mesh.vertex_uv.exists.then_some(uvs);
        part.colors = mesh.vertex_color.exists.then_some(colors);
        let before = out.triangles.len();
        out.append(&part);
        let ids = out.material_ids.get_or_insert_with(Vec::new);
        ids.resize(before, 0);
        ids.extend(mats);
    }
    let mut names: Vec<(String, u32)> = material_index.into_iter().collect();
    names.sort_by_key(|(_, i)| *i);
    out.material_names = names.into_iter().map(|(n, _)| n).collect();
    Ok(out)
}

#[cfg(not(feature = "fbx"))]
fn load_fbx(_path: &Path) -> Result<Mesh> {
    Err(Error::Unavailable("FBX import requires the 'fbx' feature".into()))
}

/// Write a mesh as Wavefront OBJ (positions, UVs, normals).
pub fn save_obj(mesh: &Mesh, path: impl AsRef<Path>) -> Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    for p in &mesh.positions {
        writeln!(f, "v {} {} {}", p[0], p[1], p[2])?;
    }
    if let Some(uvs) = &mesh.uvs {
        for t in uvs {
            writeln!(f, "vt {} {}", t[0], t[1])?;
        }
    }
    if let Some(ns) = &mesh.normals {
        for n in ns {
            writeln!(f, "vn {} {} {}", n[0], n[1], n[2])?;
        }
    }
    let (has_uv, has_n) = (mesh.uvs.is_some(), mesh.normals.is_some());
    for t in &mesh.triangles {
        let v = t.map(|i| i + 1);
        match (has_uv, has_n) {
            (true, true) => writeln!(f, "f {0}/{0}/{0} {1}/{1}/{1} {2}/{2}/{2}", v[0], v[1], v[2])?,
            (true, false) => writeln!(f, "f {0}/{0} {1}/{1} {2}/{2}", v[0], v[1], v[2])?,
            (false, true) => writeln!(f, "f {0}//{0} {1}//{1} {2}//{2}", v[0], v[1], v[2])?,
            (false, false) => writeln!(f, "f {} {} {}", v[0], v[1], v[2])?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obj_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("plane.obj");
        let plane = Mesh::plane(2);
        save_obj(&plane, &p).unwrap();
        let back = load_mesh(&p).unwrap();
        assert_eq!(back.triangle_count(), plane.triangle_count());
        assert!(back.uvs.is_some());
    }
}
