//! MikkTSpace tangents, the convention of Blender, Unreal, Unity, Godot and glTF, so baked normal
//! maps render without seams in those engines.

use bevy_mikktspace::{Geometry, TangentSpace, generate_tangents};
use glam::Vec3;
use sigmaray_core::{Error, Mesh, Result};

struct Corners<'a> {
    mesh: &'a Mesh,
    normals: &'a [[f32; 3]],
    uvs: &'a [[f32; 2]],
    out: Vec<Option<[f32; 4]>>,
}

impl Geometry for Corners<'_> {
    fn num_faces(&self) -> usize {
        self.mesh.triangles.len()
    }
    fn num_vertices_of_face(&self, _face: usize) -> usize {
        3
    }
    fn position(&self, face: usize, vert: usize) -> [f32; 3] {
        self.mesh.positions[self.mesh.triangles[face][vert] as usize]
    }
    fn normal(&self, face: usize, vert: usize) -> [f32; 3] {
        self.normals[self.mesh.triangles[face][vert] as usize]
    }
    fn tex_coord(&self, face: usize, vert: usize) -> [f32; 2] {
        self.uvs[self.mesh.triangles[face][vert] as usize]
    }
    fn set_tangent(&mut self, ts: Option<TangentSpace>, face: usize, vert: usize) {
        self.out[face * 3 + vert] = ts.map(|t| t.tangent_encoded());
    }
}

/// Any unit vector perpendicular to `n`.
fn perpendicular(n: Vec3) -> Vec3 {
    let a = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    (a - n * n.dot(a)).normalize_or(Vec3::X)
}

/// One tangent per triangle corner (`xyz` tangent, `w` bitangent sign), indexed `tri * 3 + corner`.
pub fn corner_tangents(mesh: &Mesh) -> Result<Vec<[f32; 4]>> {
    let uvs = mesh.uvs.as_deref().ok_or_else(|| Error::input("the low-poly mesh has no UVs"))?;
    let normals = mesh.normals.as_deref().ok_or_else(|| Error::input("the low-poly mesh has no normals"))?;
    let mut g = Corners { mesh, normals, uvs, out: vec![None; mesh.triangles.len() * 3] };
    // Fails only for meshes without faces; corners it cannot solve stay `None`.
    let _ = generate_tangents(&mut g);
    Ok(g.out
        .iter()
        .enumerate()
        .map(|(i, t)| {
            t.unwrap_or_else(|| {
                let n = Vec3::from(normals[mesh.triangles[i / 3][i % 3] as usize]);
                let p = perpendicular(n);
                [p.x, p.y, p.z, 1.0]
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plane_tangents_follow_u() {
        let m = Mesh::plane(2);
        let t = corner_tangents(&m).unwrap();
        for c in t {
            assert!((c[0] - 1.0).abs() < 1e-4 && c[1].abs() < 1e-4 && c[3] == 1.0, "{c:?}");
        }
    }

    #[test]
    fn mirrored_uvs_flip_the_bitangent_sign() {
        let mut m = Mesh::plane(2);
        for uv in m.uvs.as_mut().unwrap() {
            uv[1] = 1.0 - uv[1];
        }
        let t = corner_tangents(&m).unwrap();
        assert!(t.iter().all(|c| c[3] == -1.0));
    }
}
