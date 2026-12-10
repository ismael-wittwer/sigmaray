use glam::Vec3;
use sha2::{Digest, Sha256};

use crate::{Error, Result};

/// A triangulated mesh with optional per-vertex attributes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Option<Vec<[f32; 3]>>,
    pub uvs: Option<Vec<[f32; 2]>>,
    pub colors: Option<Vec<[f32; 4]>>,
    pub triangles: Vec<[u32; 3]>,
    /// Per-triangle material index into `material_names`.
    pub material_ids: Option<Vec<u32>>,
    pub material_names: Vec<String>,
}

impl Mesh {
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    pub fn validate(&self) -> Result<()> {
        let n = self.positions.len() as u32;
        if let Some(t) = self.triangles.iter().find(|t| t.iter().any(|&i| i >= n)) {
            return Err(Error::input(format!("triangle {t:?} references a missing vertex")));
        }
        for (name, len) in [("normals", self.normals.as_ref().map(|v| v.len())), ("uvs", self.uvs.as_ref().map(|v| v.len())), ("colors", self.colors.as_ref().map(|v| v.len()))] {
            if let Some(len) = len
                && len != self.positions.len()
            {
                return Err(Error::input(format!("{name} count does not match vertex count")));
            }
        }
        Ok(())
    }

    /// Area-weighted smooth vertex normals.
    pub fn compute_normals(&mut self) {
        let mut acc = vec![Vec3::ZERO; self.positions.len()];
        for t in &self.triangles {
            let [a, b, c] = t.map(|i| Vec3::from(self.positions[i as usize]));
            let n = (b - a).cross(c - a);
            for &i in t {
                acc[i as usize] += n;
            }
        }
        self.normals = Some(acc.into_iter().map(|n| n.normalize_or(Vec3::Z).to_array()).collect());
    }

    pub fn ensure_normals(&mut self) {
        if self.normals.is_none() {
            self.compute_normals();
        }
    }

    pub fn bounds(&self) -> (Vec3, Vec3) {
        self.positions.iter().fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), p| {
            let p = Vec3::from(*p);
            (lo.min(p), hi.max(p))
        })
    }

    /// Append another mesh (attributes missing on one side are filled with defaults).
    pub fn append(&mut self, other: &Mesh) {
        let base = self.positions.len() as u32;
        let self_len = self.positions.len();
        merge_attr(&mut self.normals, &other.normals, self_len, other.positions.len(), [0.0, 0.0, 1.0]);
        merge_attr(&mut self.uvs, &other.uvs, self_len, other.positions.len(), [0.0, 0.0]);
        merge_attr(&mut self.colors, &other.colors, self_len, other.positions.len(), [1.0, 1.0, 1.0, 1.0]);
        self.positions.extend_from_slice(&other.positions);
        let mat_base = self.material_names.len() as u32;
        if self.material_ids.is_some() || other.material_ids.is_some() {
            let ids = self.material_ids.get_or_insert_with(|| vec![0; self.triangles.len()]);
            match &other.material_ids {
                Some(o) => ids.extend(o.iter().map(|m| m + mat_base)),
                None => ids.extend(std::iter::repeat_n(mat_base, other.triangles.len())),
            }
        }
        self.material_names.extend(other.material_names.iter().cloned());
        self.triangles.extend(other.triangles.iter().map(|t| t.map(|i| i + base)));
    }

    pub fn content_hash(&self) -> String {
        let mut h = Sha256::new();
        h.update(bytemuck::cast_slice::<[f32; 3], u8>(&self.positions));
        h.update(bytemuck::cast_slice::<[u32; 3], u8>(&self.triangles));
        if let Some(uv) = &self.uvs {
            h.update(bytemuck::cast_slice::<[f32; 2], u8>(uv));
        }
        if let Some(n) = &self.normals {
            h.update(bytemuck::cast_slice::<[f32; 3], u8>(n));
        }
        hex::encode(h.finalize())
    }

    /// A unit plane in XY facing +Z with UVs, subdivided `n` x `n` times.
    pub fn plane(n: u32) -> Mesh {
        Mesh::grid(n, |u, v| ([u - 0.5, v - 0.5, 0.0], [0.0, 0.0, 1.0]))
    }

    /// Grid mesh with a position/normal function over (u, v) in 0..1.
    pub fn grid(n: u32, f: impl Fn(f32, f32) -> ([f32; 3], [f32; 3])) -> Mesh {
        let mut m = Mesh::default();
        let mut uvs = Vec::new();
        let mut normals = Vec::new();
        for j in 0..=n {
            for i in 0..=n {
                let (u, v) = (i as f32 / n as f32, j as f32 / n as f32);
                let (p, nrm) = f(u, v);
                m.positions.push(p);
                normals.push(nrm);
                uvs.push([u, v]);
            }
        }
        for j in 0..n {
            for i in 0..n {
                let a = j * (n + 1) + i;
                let b = a + 1;
                let c = a + n + 1;
                let d = c + 1;
                m.triangles.push([a, b, d]);
                m.triangles.push([a, d, c]);
            }
        }
        m.uvs = Some(uvs);
        m.normals = Some(normals);
        m
    }
}

fn merge_attr<T: Copy>(dst: &mut Option<Vec<T>>, src: &Option<Vec<T>>, dst_len: usize, src_len: usize, default: T) {
    if dst.is_none() && src.is_none() {
        return;
    }
    let d = dst.get_or_insert_with(|| vec![default; dst_len]);
    match src {
        Some(s) => d.extend_from_slice(s),
        None => d.extend(std::iter::repeat_n(default, src_len)),
    }
}
