//! Finding where a line first meets a surface, quickly.

use crate::mesh::Mesh;
use glam::DVec3;

/// Where a line meets the surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// How far along the line, from 0 to 1.
    pub t: f64,
    pub point: DVec3,
    /// The way out of the surface.
    pub normal: DVec3,
    /// The triangle of the mesh.
    pub tri: usize,
}

/// A mesh prepared for finding what a line hits first. Neighbouring triangles
/// share a box, neighbouring boxes share a larger one, and so on up to a few,
/// so that a line only looks into the boxes it passes through.
pub struct Picker {
    verts: Vec<DVec3>,
    /// The triangles in the order of their boxes, and their places in the mesh.
    tris: Vec<([u32; 3], u32)>,
    /// All boxes, the smallest first. Those of a level come after each other.
    boxes: Vec<(DVec3, DVec3)>,
    /// Where each level starts in `boxes`.
    levels: Vec<usize>,
}

/// How many triangles or boxes go into a box.
const SHARE: usize = 4;

/// Spreads out the lowest 21 bits, with room for two others between them.
fn spread(n: u64) -> u64 {
    let mut n = n & 0x1f_ffff;
    for (shift, mask) in [
        (32, 0x1f00000000ffff),
        (16, 0x1f0000ff0000ff),
        (8, 0x100f00f00f00f00f),
        (4, 0x10c30c30c30c30c3),
        (2, 0x1249249249249249),
    ] {
        n = (n | n << shift) & mask;
    }
    n
}

impl Picker {
    pub fn new(mesh: &Mesh) -> Self {
        let (lo, hi) = mesh.bounds();
        let scale = ((1 << 21) - 1) as f64 / (hi - lo).max_element().max(1e-9) / 3.0;
        // Along this winding order, what is near in space is mostly near in the list.
        let mut order: Vec<(u64, u32)> = mesh
            .tris
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let sum: DVec3 = t.iter().map(|&i| mesh.verts[i as usize] - lo).sum();
                let [x, y, z] = (sum * scale).to_array().map(|c| spread(c as u64));
                (x | y << 1 | z << 2, i as u32)
            })
            .collect();
        order.sort_unstable();
        let tris: Vec<([u32; 3], u32)> =
            order.into_iter().map(|(_, i)| (mesh.tris[i as usize], i)).collect();
        // A little larger, so that rounding never hides a triangle.
        let spare = DVec3::splat((lo.abs().max(hi.abs())).max_element() * 1e-12 + 1e-12);
        let around = |list: &mut dyn Iterator<Item = (DVec3, DVec3)>| {
            list.fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |a, b| (a.0.min(b.0), a.1.max(b.1)))
        };
        let mut boxes: Vec<(DVec3, DVec3)> = tris
            .chunks(SHARE)
            .map(|some| {
                let corners = some.iter().flat_map(|t| t.0).map(|i| mesh.verts[i as usize]);
                let (lo, hi) = around(&mut corners.map(|p| (p, p)));
                (lo - spare, hi + spare)
            })
            .collect();
        let mut levels = vec![0];
        let mut from = 0;
        while boxes.len() - from > SHARE {
            let next = boxes.len();
            for i in (from..next).step_by(SHARE) {
                let end = (i + SHARE).min(next);
                boxes.push(around(&mut boxes[i..end].iter().copied()));
            }
            levels.push(next);
            from = next;
        }
        Self { verts: mesh.verts.clone(), tris, boxes, levels }
    }

    /// The closest place where the line between two points meets the surface,
    /// from either side.
    pub fn hit(&self, from: DVec3, to: DVec3) -> Option<Hit> {
        let long = from.distance(to);
        let way = (to - from).try_normalize()?;
        let (tri, far, _, corners) = self.closest(from, way, long, false)?;
        let [a, b, c] = corners.map(|i| self.verts[i as usize]);
        let normal = (b - a).cross(c - a).normalize_or(-way);
        Some(Hit { t: far / long, point: from + way * far, normal, tri })
    }

    /// No part of the surface is farther from a point than this.
    pub(crate) fn farthest(&self, from: DVec3) -> f64 {
        let far = |(lo, hi): &(DVec3, DVec3)| (*lo - from).abs().max((*hi - from).abs()).length();
        self.boxes[self.levels[self.levels.len() - 1]..].iter().map(far).fold(0.0, f64::max)
    }

    /// The first triangle met on the way, how far it is, and whether it is met
    /// from inside.
    pub(crate) fn first(&self, from: DVec3, way: DVec3, limit: f64) -> Option<(usize, f64, bool)> {
        self.closest(from, way, limit, false).map(|(tri, far, inside, _)| (tri, far, inside))
    }

    /// How far it is out of the solid this way, from a point inside of it.
    pub fn depth_inside(&self, from: DVec3, way: DVec3) -> Option<f64> {
        self.first(from, way, f64::INFINITY).filter(|f| f.2).map(|f| f.1)
    }

    /// How far it is to where the way next leaves the solid.
    pub(crate) fn way_out(&self, from: DVec3, way: DVec3, limit: f64) -> Option<f64> {
        self.closest(from, way, limit, true).map(|found| found.1)
    }

    /// Every triangle that a line crosses, however far it is.
    pub(crate) fn crossed(&self, from: DVec3, way: DVec3) -> Vec<usize> {
        let steep = steep(way);
        let mut out = Vec::new();
        self.each(|b| enter(b, from, steep, f64::INFINITY).is_some(), |t, id| {
            if meet(t.map(|i| self.verts[i as usize]), from, way, 0.0).is_some() {
                out.push(id);
            }
            false
        });
        out
    }

    /// Whether the box around any triangle reaches into this one.
    pub fn near(&self, lo: DVec3, hi: DVec3) -> bool {
        let meets = |a: DVec3, b: DVec3| a.cmple(hi).all() && b.cmpge(lo).all();
        self.each(|(a, b)| meets(*a, *b), |t, _| {
            let [a, b, c] = t.map(|i| self.verts[i as usize]);
            meets(a.min(b).min(c), a.max(b).max(c))
        })
    }

    /// Goes through the triangles in all boxes that `open` lets it into, until
    /// `done` says so. Tells whether it did.
    fn each(
        &self,
        open: impl Fn(&(DVec3, DVec3)) -> bool,
        mut done: impl FnMut([u32; 3], usize) -> bool,
    ) -> bool {
        let top = self.levels.len() - 1;
        let mut stack: Vec<(usize, usize)> =
            (0..self.boxes.len() - self.levels[top]).map(|i| (top, i)).collect();
        while let Some((level, i)) = stack.pop() {
            if !open(&self.boxes[self.levels[level] + i]) {
                continue;
            }
            let count = if level > 0 {
                self.levels[level] - self.levels[level - 1]
            } else {
                self.tris.len()
            };
            for i in i * SHARE..((i + 1) * SHARE).min(count) {
                if level > 0 {
                    stack.push((level - 1, i));
                } else if done(self.tris[i].0, self.tris[i].1 as usize) {
                    return true;
                }
            }
        }
        false
    }

    /// The triangle first met, from either side or only `leaving` the solid.
    fn closest(
        &self,
        from: DVec3,
        way: DVec3,
        limit: f64,
        leaving: bool,
    ) -> Option<(usize, f64, bool, [u32; 3])> {
        let steep = steep(way);
        let mut best = None;
        let mut limit = limit;
        // Boxes still to look into: how far, which level, and which there.
        let mut open: Vec<(f64, usize, usize)> = Vec::with_capacity(64);
        let top = self.levels.len() - 1;
        let look = |open: &mut Vec<_>, level: usize, first: usize, limit: f64| {
            let start = self.levels[level];
            let end = self.levels.get(level + 1).copied().unwrap_or(self.boxes.len());
            let old = open.len();
            let some = &self.boxes[start + first..(start + first + SHARE).min(end)];
            for (i, b) in some.iter().enumerate() {
                if let Some(far) = enter(b, from, steep, limit) {
                    open.push((far, level, first + i));
                }
            }
            // The nearest is taken from the end.
            open[old..].sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        };
        look(&mut open, top, 0, limit);
        while let Some((far, level, i)) = open.pop() {
            if far > limit {
                continue;
            }
            if level > 0 {
                look(&mut open, level - 1, i * SHARE, limit);
                continue;
            }
            for (t, id) in &self.tris[i * SHARE..((i + 1) * SHARE).min(self.tris.len())] {
                // Triangles overlap a hair, so that no line slips between them.
                let met = meet(t.map(|i| self.verts[i as usize]), from, way, 1e-12);
                let nearer = |(far, inside): &(f64, bool)| {
                    (*far < limit || *far == limit && best.is_none()) && (*inside || !leaving)
                };
                if let Some((far, inside)) = met.filter(nearer) {
                    best = Some((*id as usize, far, inside, *t));
                    limit = far;
                }
            }
        }
        best
    }
}

/// One divided by each part of a direction.
fn steep(way: DVec3) -> DVec3 {
    // Never quite zero, as infinity times zero is not a number.
    let part = |c: f64| 1.0 / if c.abs() < 1e-200 { 1e-200 } else { c };
    DVec3::from_array(way.to_array().map(part))
}

/// How far it is into a box, if the line gets there within `limit`.
fn enter((lo, hi): &(DVec3, DVec3), from: DVec3, steep: DVec3, limit: f64) -> Option<f64> {
    let (a, b) = ((*lo - from) * steep, (*hi - from) * steep);
    let near = a.min(b).max_element().max(0.0);
    (near <= a.max(b).min_element().min(limit)).then_some(near)
}

/// How far it is to a triangle, and whether it is met from inside.
fn meet([a, b, c]: [DVec3; 3], from: DVec3, way: DVec3, hair: f64) -> Option<(f64, bool)> {
    let (u, v) = (b - a, c - a);
    let p = way.cross(v);
    let det = u.dot(p);
    if det.abs() < 1e-14 {
        return None;
    }
    let s = from - a;
    let x = s.dot(p) / det;
    let q = s.cross(u);
    let y = way.dot(q) / det;
    let far = v.dot(q) / det;
    (x >= -hair && y >= -hair && x + y <= 1.0 + hair && far > 0.0).then_some((far, det < 0.0))
}
