//! Binned-SAH bounding volume hierarchy with CPU traversal. Its flattened form is the layout read
//! by the GPU kernels in `sigmaray_gpu::kernels` (`trace`, `occlusion`).

use glam::Vec3;

/// Depth after which nodes are split at the median, so traversal stacks (64 entries on the GPU)
/// never overflow.
const SAH_DEPTH: u32 = 32;
const MAX_LEAF: usize = 8;
const BINS: usize = 16;

#[derive(Debug, Clone, Copy)]
pub struct Node {
    pub min: Vec3,
    /// First triangle (leaf) or left child (interior; the right child follows it).
    pub left_or_first: u32,
    pub max: Vec3,
    /// Triangle count; 0 marks an interior node.
    pub count: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct Ray {
    pub origin: Vec3,
    pub tmin: f32,
    pub dir: Vec3,
    pub tmax: f32,
}

/// A ray hit. `tri` is the index into the mesh's triangle list; the hit point is
/// `(1 - u - v) * v0 + u * v1 + v * v2`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub t: f32,
    pub tri: u32,
    pub u: f32,
    pub v: f32,
}

pub struct Bvh {
    pub nodes: Vec<Node>,
    /// Triangle corners in BVH order.
    pub tris: Vec<[Vec3; 3]>,
    /// Mesh triangle index of each BVH-ordered triangle.
    pub order: Vec<u32>,
}

#[derive(Clone, Copy)]
struct Aabb {
    min: Vec3,
    max: Vec3,
}

impl Aabb {
    const EMPTY: Aabb = Aabb { min: Vec3::splat(f32::INFINITY), max: Vec3::splat(f32::NEG_INFINITY) };
    fn grow(&mut self, p: Vec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }
    fn merge(&mut self, o: &Aabb) {
        self.min = self.min.min(o.min);
        self.max = self.max.max(o.max);
    }
    fn area(&self) -> f32 {
        let e = (self.max - self.min).max(Vec3::ZERO);
        e.x * e.y + e.y * e.z + e.z * e.x
    }
}

impl Bvh {
    pub fn build(positions: &[[f32; 3]], triangles: &[[u32; 3]]) -> Bvh {
        let corners: Vec<[Vec3; 3]> = triangles.iter().map(|t| t.map(|i| Vec3::from(positions[i as usize]))).collect();
        let bounds: Vec<Aabb> = corners
            .iter()
            .map(|c| {
                let mut b = Aabb::EMPTY;
                c.iter().for_each(|&p| b.grow(p));
                b
            })
            .collect();
        let centroids: Vec<Vec3> = bounds.iter().map(|b| (b.min + b.max) * 0.5).collect();
        let mut idx: Vec<u32> = (0..triangles.len() as u32).collect();
        let mut nodes = vec![Node { min: Vec3::ZERO, left_or_first: 0, max: Vec3::ZERO, count: 0 }];
        // (node, start, end, depth)
        let mut work = vec![(0usize, 0usize, idx.len(), 0u32)];
        while let Some((ni, start, end, depth)) = work.pop() {
            let mut bb = Aabb::EMPTY;
            let mut cb = Aabb::EMPTY;
            for &i in &idx[start..end] {
                bb.merge(&bounds[i as usize]);
                cb.grow(centroids[i as usize]);
            }
            let count = end - start;
            let leaf = |nodes: &mut Vec<Node>| nodes[ni] = Node { min: bb.min, left_or_first: start as u32, max: bb.max, count: count as u32 };
            let extent = cb.max - cb.min;
            let axis = if extent.x >= extent.y && extent.x >= extent.z {
                0
            } else if extent.y >= extent.z {
                1
            } else {
                2
            };
            let degenerate = extent[axis] <= 1e-12;
            if count <= 2 || (degenerate && count <= MAX_LEAF) {
                leaf(&mut nodes);
                continue;
            }

            let mid = if !degenerate && depth < SAH_DEPTH {
                match sah_split(&idx[start..end], &bounds, &centroids, &cb, axis, &bb) {
                    Some(split) => {
                        let (lo, hi) = (cb.min[axis], cb.max[axis]);
                        let k = BINS as f32 / (hi - lo);
                        let slice = &mut idx[start..end];
                        let mut l = 0;
                        for j in 0..slice.len() {
                            let b = (((centroids[slice[j] as usize][axis] - lo) * k) as usize).min(BINS - 1);
                            if b < split {
                                slice.swap(l, j);
                                l += 1;
                            }
                        }
                        start + l
                    }
                    None if count <= MAX_LEAF => {
                        leaf(&mut nodes);
                        continue;
                    }
                    None => median(&mut idx[start..end], &centroids, axis) + start,
                }
            } else if count <= MAX_LEAF {
                leaf(&mut nodes);
                continue;
            } else {
                median(&mut idx[start..end], &centroids, axis) + start
            };
            let mid = if mid == start || mid == end { start + count / 2 } else { mid };
            let left = nodes.len();
            nodes.push(Node { min: Vec3::ZERO, left_or_first: 0, max: Vec3::ZERO, count: 0 });
            nodes.push(Node { min: Vec3::ZERO, left_or_first: 0, max: Vec3::ZERO, count: 0 });
            nodes[ni] = Node { min: bb.min, left_or_first: left as u32, max: bb.max, count: 0 };
            work.push((left, start, mid, depth + 1));
            work.push((left + 1, mid, end, depth + 1));
        }
        let tris = idx.iter().map(|&i| corners[i as usize]).collect();
        Bvh { nodes, tris, order: idx }
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// Nodes and triangles as flat float buffers for the GPU kernels.
    pub fn flatten(&self) -> (Vec<f32>, Vec<f32>) {
        let mut nodes = Vec::with_capacity(self.nodes.len() * 8);
        for n in &self.nodes {
            nodes.extend_from_slice(&[n.min.x, n.min.y, n.min.z, f32::from_bits(n.left_or_first), n.max.x, n.max.y, n.max.z, f32::from_bits(n.count)]);
        }
        let mut tris = Vec::with_capacity(self.tris.len() * 9);
        for t in &self.tris {
            for p in t {
                tris.extend_from_slice(&[p.x, p.y, p.z]);
            }
        }
        (nodes, tris)
    }

    /// Closest hit (or any hit) along `ray`, with `tri` in BVH order.
    fn intersect_raw(&self, ray: &Ray, any_hit: bool) -> Option<Hit> {
        if self.tris.is_empty() {
            return None;
        }
        let inv = Vec3::new(safe_inv(ray.dir.x), safe_inv(ray.dir.y), safe_inv(ray.dir.z));
        let mut tmax = ray.tmax;
        let mut best: Option<Hit> = None;
        let mut stack = [0u32; 64];
        let mut sp = 1;
        while sp > 0 {
            sp -= 1;
            let n = &self.nodes[stack[sp] as usize];
            if slab(ray.origin, inv, n.min, n.max, tmax) >= 1e29 {
                continue;
            }
            if n.count > 0 {
                for t in n.left_or_first..n.left_or_first + n.count {
                    if let Some((th, u, v)) = triangle(&self.tris[t as usize], ray.origin, ray.dir)
                        && th > ray.tmin
                        && th < tmax
                    {
                        tmax = th;
                        best = Some(Hit { t: th, tri: t, u, v });
                    }
                }
                if any_hit && best.is_some() {
                    break;
                }
            } else if sp + 2 <= stack.len() {
                let (a, b) = (n.left_or_first, n.left_or_first + 1);
                let ta = slab(ray.origin, inv, self.nodes[a as usize].min, self.nodes[a as usize].max, tmax);
                let tb = slab(ray.origin, inv, self.nodes[b as usize].min, self.nodes[b as usize].max, tmax);
                let (near, far) = if ta < tb { (a, b) } else { (b, a) };
                stack[sp] = far;
                stack[sp + 1] = near;
                sp += 2;
            }
        }
        best
    }

    /// Closest hit, with `tri` mapped to the mesh's triangle index.
    pub fn intersect(&self, ray: &Ray) -> Option<Hit> {
        self.intersect_raw(ray, false).map(|h| Hit { tri: self.order[h.tri as usize], ..h })
    }

    /// Whether anything is hit within `(tmin, tmax)`.
    pub fn occluded(&self, ray: &Ray) -> bool {
        self.intersect_raw(ray, true).is_some()
    }

    /// Map a BVH-ordered triangle index (as returned by the GPU kernels) to the mesh's index.
    pub fn mesh_triangle(&self, bvh_index: u32) -> u32 {
        self.order[bvh_index as usize]
    }
}

fn sah_split(idx: &[u32], bounds: &[Aabb], centroids: &[Vec3], cb: &Aabb, axis: usize, parent: &Aabb) -> Option<usize> {
    let (lo, hi) = (cb.min[axis], cb.max[axis]);
    let k = BINS as f32 / (hi - lo);
    let mut bins = [(Aabb::EMPTY, 0usize); BINS];
    for &i in idx {
        let b = (((centroids[i as usize][axis] - lo) * k) as usize).min(BINS - 1);
        bins[b].0.merge(&bounds[i as usize]);
        bins[b].1 += 1;
    }
    let mut left_area = [0.0f32; BINS];
    let mut left_count = [0usize; BINS];
    let (mut acc, mut n) = (Aabb::EMPTY, 0);
    for i in 0..BINS - 1 {
        acc.merge(&bins[i].0);
        n += bins[i].1;
        left_area[i] = acc.area();
        left_count[i] = n;
    }
    let (mut acc, mut n) = (Aabb::EMPTY, 0);
    let mut best = (f32::INFINITY, 0);
    for i in (1..BINS).rev() {
        acc.merge(&bins[i].0);
        n += bins[i].1;
        let (lc, rc) = (left_count[i - 1], n);
        if lc == 0 || rc == 0 {
            continue;
        }
        let cost = left_area[i - 1] * lc as f32 + acc.area() * rc as f32;
        if cost < best.0 {
            best = (cost, i);
        }
    }
    let leaf_cost = parent.area() * idx.len() as f32;
    // Interior traversal costs about one triangle test per child.
    (best.1 > 0 && (best.0 + parent.area() * 2.0 < leaf_cost || idx.len() > MAX_LEAF)).then_some(best.1)
}

fn median(idx: &mut [u32], centroids: &[Vec3], axis: usize) -> usize {
    let mid = idx.len() / 2;
    idx.select_nth_unstable_by(mid, |a, b| centroids[*a as usize][axis].total_cmp(&centroids[*b as usize][axis]));
    mid
}

#[inline]
fn safe_inv(d: f32) -> f32 {
    1.0 / if d.abs() < 1e-20 { 1e-20 } else { d }
}

#[inline]
fn slab(o: Vec3, inv: Vec3, lo: Vec3, hi: Vec3, tmax: f32) -> f32 {
    let t0 = (lo - o) * inv;
    let t1 = (hi - o) * inv;
    let tn = t0.min(t1).max_element().max(0.0);
    let tf = t0.max(t1).min_element().min(tmax);
    if tn <= tf { tn } else { 1e30 }
}

/// Barycentric slack so rays through shared edges hit one of the two triangles.
pub const EDGE_EPS: f32 = 1e-6;

/// Möller-Trumbore; returns (t, u, v).
#[inline]
pub fn triangle(c: &[Vec3; 3], o: Vec3, d: Vec3) -> Option<(f32, f32, f32)> {
    let e1 = c[1] - c[0];
    let e2 = c[2] - c[0];
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - c[0];
    let u = s.dot(p) * inv;
    if !(-EDGE_EPS..=1.0 + EDGE_EPS).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < -EDGE_EPS || u + v > 1.0 + EDGE_EPS {
        return None;
    }
    Some((e2.dot(q) * inv, u, v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(n: u32) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
        let m = sigmaray_core::Mesh::plane(n);
        (m.positions, m.triangles)
    }

    #[test]
    fn matches_brute_force() {
        let (p, t) = grid(24);
        let bvh = Bvh::build(&p, &t);
        let mut seed = 1u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / 16777216.0
        };
        for _ in 0..500 {
            let o = Vec3::new(rnd() - 0.5, rnd() - 0.5, 1.0);
            let d = Vec3::new(rnd() * 0.4 - 0.2, rnd() * 0.4 - 0.2, -1.0).normalize();
            let ray = Ray { origin: o, tmin: 0.0, dir: d, tmax: 10.0 };
            let brute = t
                .iter()
                .enumerate()
                .filter_map(|(i, tri)| triangle(&tri.map(|k| Vec3::from(p[k as usize])), o, d).filter(|h| h.0 > 0.0).map(|h| (h.0, i as u32)))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let hit = bvh.intersect(&ray);
            match (brute, hit) {
                (Some((bt, _)), Some(h)) => assert!((bt - h.t).abs() < 1e-5),
                (None, None) => {}
                other => panic!("mismatch {other:?}"),
            }
        }
    }

    #[test]
    fn depth_fits_the_gpu_stack() {
        // A degenerate "needle" distribution must still produce a shallow tree.
        let p: Vec<[f32; 3]> = (0..30000)
            .flat_map(|i| {
                let x = (i as f32).powf(3.0) * 1e-9;
                [[x, 0.0, 0.0], [x + 1e-6, 1.0, 0.0], [x, 0.0, 1.0]]
            })
            .collect();
        let t: Vec<[u32; 3]> = (0..30000u32).map(|i| [i * 3, i * 3 + 1, i * 3 + 2]).collect();
        let bvh = Bvh::build(&p, &t);
        fn depth(b: &Bvh, n: usize) -> u32 {
            let node = &b.nodes[n];
            if node.count > 0 { 1 } else { 1 + depth(b, node.left_or_first as usize).max(depth(b, node.left_or_first as usize + 1)) }
        }
        assert!(depth(&bvh, 0) < 60, "depth {}", depth(&bvh, 0));
        let leaves: u32 = bvh.nodes.iter().map(|n| n.count).sum();
        assert_eq!(leaves, 30000);
    }
}
