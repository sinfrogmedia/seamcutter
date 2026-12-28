//! Plain triangle meshes, and turning them into watertight solids that can be cut.

use glam::DVec3;
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error, MeshGL64, WindingRule};
use std::collections::{HashMap, VecDeque};
use std::sync::OnceLock;

/// An indexed triangle mesh in millimetres.
#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub verts: Vec<DVec3>,
    pub tris: Vec<[u32; 3]>,
    /// The filament painted on each triangle, with 0 for the part's own.
    /// Empty when nothing is painted.
    pub paint: Vec<u8>,
}

/// The library labels every surface with where it came from, and keeps that
/// through cuts. These labels, one for each filament, are the paint.
fn paint_label() -> u32 {
    static FIRST: OnceLock<u32> = OnceLock::new();
    *FIRST.get_or_init(|| Manifold::reserve_ids(crate::paint::MOST as u32 + 1))
}

/// Volume that is negative when the surface is inside out, as hollows are.
/// The library's own `volume()` drops the sign.
pub fn signed_volume(solid: &Manifold) -> f64 {
    Mesh::from_solid(solid).signed_volume()
}

pub fn dv(v: Vec3) -> DVec3 {
    DVec3::new(v.x, v.y, v.z)
}

pub fn mv(v: DVec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

impl Mesh {
    pub fn from_solid(solid: &Manifold) -> Self {
        let gl = solid.get_mesh_gl64(-1);
        let stride = gl.num_prop as usize;
        if stride < 3 {
            return Self::default();
        }
        let mut paint = Vec::new();
        for (run, label) in gl.run_original_id.iter().enumerate() {
            let filament = label.wrapping_sub(paint_label());
            if (1..=crate::paint::MOST as u32).contains(&filament) {
                paint.resize(gl.tri_verts.len() / 3, 0);
                let (from, to) = (gl.run_index[run] as usize / 3, gl.run_index[run + 1] as usize / 3);
                paint[from..to].fill(filament as u8);
            }
        }
        Self {
            paint,
            verts: gl
                .vert_properties
                .chunks_exact(stride)
                .map(|p| DVec3::new(p[0], p[1], p[2]))
                .collect(),
            tris: gl
                .tri_verts
                .chunks_exact(3)
                .map(|t| [t[0] as u32, t[1] as u32, t[2] as u32])
                .collect(),
        }
    }

    /// The surface area of one triangle.
    pub fn area(&self, tri: usize) -> f64 {
        let [a, b, c] = self.tris[tri].map(|i| self.verts[i as usize]);
        (b - a).cross(c - a).length() / 2.0
    }

    /// The triangle across each side of each triangle, or `usize::MAX`.
    pub fn neighbours(&self) -> Vec<[usize; 3]> {
        // The sides that start at each corner, as where they end and whose they are.
        let sides = Lists::new(
            self.verts.len(),
            self.tris.iter().enumerate().flat_map(|(i, t)| {
                [0, 1, 2].map(|k| (t[k], (t[(k + 1) % 3], i as u32)))
            }),
        );
        let across = |t: &[u32; 3], k: usize| {
            let from = sides.of(t[(k + 1) % 3] as usize);
            from.iter().rfind(|s| s.0 == t[k]).map_or(usize::MAX, |s| s.1 as usize)
        };
        self.tris.iter().map(|t| [0, 1, 2].map(|k| across(t, k))).collect()
    }

    /// Smallest and largest corner, or zeros for an empty mesh.
    pub fn bounds(&self) -> (DVec3, DVec3) {
        if self.verts.is_empty() {
            return (DVec3::ZERO, DVec3::ZERO);
        }
        self.verts.iter().fold(
            (DVec3::INFINITY, DVec3::NEG_INFINITY),
            |(lo, hi), v| (lo.min(*v), hi.max(*v)),
        )
    }

    pub fn signed_volume(&self) -> f64 {
        let base = self.verts.first().copied().unwrap_or_default();
        self.tris
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| self.verts[i as usize] - base);
                a.dot(b.cross(c)) / 6.0
            })
            .sum()
    }

    /// Joins vertices that share a position (or a grid cell, when `cell > 0`)
    /// and drops triangles that collapse.
    fn weld(&self, cell: f64) -> Mesh {
        let mut seen: HashMap<[i64; 3], u32> = HashMap::with_capacity(self.verts.len());
        let mut verts = Vec::new();
        // `+ 0.0` makes -0.0 and 0.0 the same key.
        let key = |c: f64| {
            if cell > 0.0 {
                (c / cell).round() as i64
            } else {
                (c + 0.0).to_bits() as i64
            }
        };
        let remap: Vec<u32> = self
            .verts
            .iter()
            .map(|v| {
                *seen
                    .entry([key(v.x), key(v.y), key(v.z)])
                    .or_insert_with(|| {
                        verts.push(*v);
                        verts.len() as u32 - 1
                    })
            })
            .collect();
        let mut out = Mesh { verts, ..Default::default() };
        for (i, t) in self.tris.iter().enumerate() {
            let t = t.map(|i| remap[i as usize]);
            if t[0] != t[1] && t[1] != t[2] && t[2] != t[0] {
                out.tris.push(t);
                out.paint.extend(self.paint.get(i));
            }
        }
        out
    }

    pub fn to_gl(&self) -> MeshGL64 {
        let mut gl = MeshGL64 {
            num_prop: 3,
            vert_properties: self.verts.iter().flat_map(|v| [v.x, v.y, v.z]).collect(),
            ..Default::default()
        };
        if self.paint.iter().all(|p| *p == 0) {
            gl.tri_verts = self.tris.iter().flatten().map(|&i| i as u64).collect();
            return gl;
        }
        // Labels go on runs of triangles, so those of one filament go together.
        // Holes are filled at the end, without paint.
        let paint = |i: usize| self.paint.get(i).copied().unwrap_or(0);
        let mut order: Vec<usize> = (0..self.tris.len()).collect();
        order.sort_by_key(|&i| paint(i));
        let mut last = None;
        for i in order {
            if last != Some(paint(i)) {
                last = Some(paint(i));
                gl.run_index.push(gl.tri_verts.len() as u64);
                gl.run_original_id.push(paint_label() + paint(i) as u32);
            }
            gl.tri_verts.extend(self.tris[i].map(|v| v as u64));
        }
        gl.run_index.push(gl.tri_verts.len() as u64);
        gl
    }

    /// Some of the triangles, as a mesh of their own.
    pub(crate) fn only(&self, tris: &[usize]) -> Mesh {
        let mut index = vec![u32::MAX; self.verts.len()];
        let mut out = Mesh::default();
        for &t in tris {
            out.tris.push(self.tris[t].map(|v| {
                let slot = &mut index[v as usize];
                if *slot == u32::MAX {
                    *slot = out.verts.len() as u32;
                    out.verts.push(self.verts[v as usize]);
                }
                *slot
            }));
            out.paint.extend(self.paint.get(t));
        }
        out
    }

    /// The closed surface around everything passed while moving along `by`. It
    /// may cross itself.
    fn dragged(&self, by: DVec3) -> Mesh {
        // Faces that look ahead move along; walls join them to those left behind.
        let ahead = |t: &[u32; 3]| {
            let [a, b, c] = t.map(|i| self.verts[i as usize]);
            (b - a).cross(c - a).dot(by) > 0.0
        };
        let (ahead, mut tris): (Vec<[u32; 3]>, Vec<[u32; 3]>) =
            self.tris.iter().copied().partition(|t| ahead(t));
        let n = self.verts.len() as u32;
        tris.extend(ahead.iter().map(|t| t.map(|v| v + n)));
        self.walled(tris, &ahead, by)
    }

    /// The space passed by the faces alone while they move along `by`, which
    /// they all have to look away from.
    pub(crate) fn dropped(&self, by: DVec3) -> Manifold {
        let n = self.verts.len() as u32;
        let ends: Vec<[u32; 3]> = self.tris.iter().map(|[a, b, c]| [*a, *c, *b]).collect();
        let mut tris = self.tris.clone();
        tris.extend(ends.iter().map(|t| t.map(|v| v + n)));
        self.walled(tris, &ends, by).merged()
    }

    /// Joins `moved` faces to where they were by walls around their edges. In
    /// `tris`, corners that moved along `by` come after all those that didn't.
    fn walled(&self, mut tris: Vec<[u32; 3]>, moved: &[[u32; 3]], by: DVec3) -> Mesh {
        let n = self.verts.len() as u32;
        let mut rim: Vec<(u32, u32, i32)> = moved
            .iter()
            .flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])])
            .map(|(a, b)| (a.min(b), a.max(b), if a < b { 1 } else { -1 }))
            .collect();
        // Sorted, the two sides of an edge come together. They cancel out where
        // both faces move.
        rim.sort_unstable();
        for same in rim.chunk_by(|p, q| (p.0, p.1) == (q.0, q.1)) {
            let count: i32 = same.iter().map(|e| e.2).sum();
            let (a, b) = if count > 0 { (same[0].0, same[0].1) } else { (same[0].1, same[0].0) };
            for _ in 0..count.abs() {
                tris.push([a, b, b + n]);
                tris.push([a, b + n, a + n]);
            }
        }
        let mut used = vec![u32::MAX; self.verts.len() * 2];
        let mut verts = Vec::new();
        for i in tris.iter_mut().flatten() {
            let slot = &mut used[*i as usize];
            if *slot == u32::MAX {
                *slot = verts.len() as u32;
                let from = self.verts[(*i % n) as usize];
                verts.push(if *i < n { from } else { from + by });
            }
            *i = *slot;
        }
        Mesh { verts, tris, ..Default::default() }
    }

    /// The solid of a closed surface that crosses itself. Every part of it has
    /// to add space, so what overlaps is simply merged.
    fn merged(&self) -> Manifold {
        if self.tris.is_empty() {
            return Manifold::empty();
        }
        Manifold::from_mesh_gl64_robust(&self.to_gl()).rebuild_solid(WindingRule::Positive)
    }

    /// Makes neighbouring triangles agree on which side is outside.
    fn orient(&mut self) {
        let mut edges: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
        for (i, t) in self.tris.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                edges.entry((a.min(b), a.max(b))).or_default().push(i as u32);
            }
        }
        let has = |t: &[u32; 3], a: u32, b: u32| (0..3).any(|k| t[k] == a && t[(k + 1) % 3] == b);
        let mut done = vec![false; self.tris.len()];
        let mut queue = VecDeque::new();
        for start in 0..self.tris.len() {
            if done[start] {
                continue;
            }
            done[start] = true;
            queue.push_back(start);
            while let Some(i) = queue.pop_front() {
                let t = self.tris[i];
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    let pair = &edges[&(a.min(b), a.max(b))];
                    if pair.len() != 2 {
                        continue;
                    }
                    let j = if pair[0] as usize == i { pair[1] } else { pair[0] } as usize;
                    if done[j] {
                        continue;
                    }
                    // A consistent neighbour walks the shared edge the other way.
                    if has(&self.tris[j], a, b) {
                        self.tris[j].swap(1, 2);
                    }
                    done[j] = true;
                    queue.push_back(j);
                }
            }
        }
    }

    /// Closes every open edge loop with a fan of triangles. Returns the number
    /// of holes closed.
    fn fill_holes(&mut self) -> usize {
        let mut balance: HashMap<(u32, u32), i32> = HashMap::new();
        for t in &self.tris {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                if a < b {
                    *balance.entry((a, b)).or_default() += 1;
                } else {
                    *balance.entry((b, a)).or_default() -= 1;
                }
            }
        }
        // For each missing edge, step from its start to its end.
        let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut open: Vec<_> = balance.into_iter().filter(|(_, n)| *n != 0).collect();
        open.sort_unstable();
        for ((a, b), n) in open {
            let (from, to) = if n > 0 { (b, a) } else { (a, b) };
            for _ in 0..n.abs() {
                next.entry(from).or_default().push(to);
            }
        }
        let mut starts: Vec<u32> = next.keys().copied().collect();
        starts.sort_unstable();
        let mut holes = 0;
        for start in starts {
            while next.get(&start).is_some_and(|v| !v.is_empty()) {
                let mut path = vec![start];
                let mut at = start;
                while let Some(to) = next.get_mut(&at).and_then(Vec::pop) {
                    at = to;
                    // Close as soon as the walk touches itself, so that loops
                    // meeting at a single point are filled separately.
                    if let Some(p) = path.iter().position(|&v| v == at) {
                        let ring = path.split_off(p);
                        holes += self.fill_ring(&ring) as usize;
                        if path.is_empty() {
                            break;
                        }
                    }
                    path.push(at);
                }
            }
        }
        holes
    }

    fn fill_ring(&mut self, ring: &[u32]) -> bool {
        match ring {
            [] | [_] | [_, _] => return false,
            [a, b, c] => self.tris.push([*a, *b, *c]),
            _ => {
                let centre =
                    ring.iter().map(|&i| self.verts[i as usize]).sum::<DVec3>() / ring.len() as f64;
                let c = self.verts.len() as u32;
                self.verts.push(centre);
                for k in 0..ring.len() {
                    self.tris.push([ring[k], ring[(k + 1) % ring.len()], c]);
                }
            }
        }
        true
    }

    /// Turns the mesh into a watertight solid, repairing it when needed.
    /// Returns the solid and a plain description of each repair.
    pub fn into_solid(self) -> Result<(Manifold, Vec<String>), String> {
        if self.verts.iter().any(|v| !v.is_finite()) {
            return Err("it contains invalid coordinates".into());
        }
        let mut notes = Vec::new();
        let (lo, hi) = self.bounds();
        let size = (hi - lo).length();

        let mut mesh = self.weld(0.0);
        if mesh.tris.is_empty() {
            return Err("it contains no triangles".into());
        }
        let mut solid = Manifold::from_mesh_gl64(&mesh.to_gl());
        if solid.status() != Error::NoError {
            let loose = mesh.weld(size * 1e-6);
            solid = Manifold::from_mesh_gl64(&loose.to_gl());
            mesh = loose;
        }
        if solid.status() != Error::NoError {
            mesh.orient();
            let holes = mesh.fill_holes();
            if holes > 0 {
                notes.push(match holes {
                    1 => "closed 1 hole".to_owned(),
                    n => format!("closed {n} holes"),
                });
            }
            solid = Manifold::from_mesh_gl64(&mesh.to_gl());
        }
        if solid.status() != Error::NoError {
            let soup = Manifold::from_mesh_gl64_robust(&mesh.to_gl());
            solid = soup.rebuild_solid(WindingRule::Nonzero);
            notes.push("rebuilt tangled surfaces".into());
        } else if solid.has_self_intersections() {
            let rebuilt = solid.rebuild_solid(WindingRule::Nonzero);
            if rebuilt.status() == Error::NoError && !rebuilt.is_empty() {
                solid = dusted(rebuilt);
                notes.push("merged overlapping surfaces".into());
            }
        }
        if solid.status() != Error::NoError {
            return Err(format!("its surface could not be repaired ({:?})", solid.status()));
        }
        if has_inverted_body(&solid) {
            solid = solid.repair_orientation();
            notes.push("turned an inside-out surface the right way round".into());
        }
        if solid.is_empty() || solid.volume() <= size.powi(3) * 1e-12 {
            return Err("it is a flat surface with no volume".into());
        }
        Ok((solid, notes))
    }
}

/// Many short lists kept as one long one, which is far quicker to make.
pub(crate) struct Lists<T> {
    starts: Vec<u32>,
    items: Vec<T>,
}

impl<T: Copy + Default> Lists<T> {
    /// Puts each item on the list whose number comes with it.
    pub(crate) fn new(count: usize, all: impl Iterator<Item = (u32, T)> + Clone) -> Self {
        let mut starts = vec![0u32; count + 1];
        all.clone().for_each(|(i, _)| starts[i as usize + 1] += 1);
        for i in 0..count {
            starts[i + 1] += starts[i];
        }
        let mut next = starts.clone();
        let mut items = vec![T::default(); starts[count] as usize];
        for (i, item) in all {
            items[next[i as usize] as usize] = item;
            next[i as usize] += 1;
        }
        Self { starts, items }
    }

    pub(crate) fn of(&self, i: usize) -> &[T] {
        &self.items[self.starts[i] as usize..self.starts[i + 1] as usize]
    }
}

/// Splits a solid into its disconnected bodies. Hollow spaces stay with the
/// body that surrounds them.
pub fn loose_parts(solid: &Manifold) -> Vec<Manifold> {
    let (mut bodies, voids): (Vec<_>, Vec<_>) = solid
        .decompose()
        .into_iter()
        .filter(|p| !p.is_empty())
        .partition(|p| signed_volume(p) > 0.0);
    bodies.sort_by(|a, b| b.volume().total_cmp(&a.volume()));
    let mut groups: Vec<Vec<Manifold>> = bodies.into_iter().map(|b| vec![b]).collect();
    for void in voids {
        let point = Mesh::from_solid(&void).verts[0];
        // The smallest body around the void owns it; the list is largest first.
        if let Some(owner) = groups.iter_mut().rev().find(|g| contains(&g[0], point)) {
            owner.push(void);
        }
    }
    groups
        .into_iter()
        .map(|g| if g.len() == 1 { g[0].clone() } else { Manifold::compose(&g) })
        .collect()
}

impl Mesh {
    /// The solid of a mesh that was made here, just as it is. Repairing it
    /// would be slow, and could only change it.
    pub fn as_made(&self) -> Option<Manifold> {
        let solid = Manifold::from_mesh_gl64(&self.weld(0.0).to_gl());
        (solid.status() == Error::NoError && signed_volume(&solid) > 0.0).then_some(solid)
    }
}

/// Drops the specks that rebuilding leaves where surfaces just touched.
fn dusted(solid: Manifold) -> Manifold {
    let speck = |b: &Manifold| signed_volume(b).abs() < 1e-6;
    let (specks, bodies): (Vec<_>, Vec<_>) = solid.decompose().into_iter().partition(speck);
    if specks.is_empty() || bodies.is_empty() { solid } else { Manifold::compose(&bodies) }
}

/// Looks for bodies facing the wrong way: the whole model, or one that isn't a
/// hollow inside another.
fn has_inverted_body(solid: &Manifold) -> bool {
    if signed_volume(solid) < 0.0 {
        return true;
    }
    let (bodies, voids): (Vec<_>, Vec<_>) =
        solid.decompose().into_iter().partition(|p| signed_volume(p) > 0.0);
    voids.iter().any(|v| {
        let point = Mesh::from_solid(v).verts[0];
        !bodies.iter().any(|b| contains(b, point))
    })
}

fn contains(solid: &Manifold, point: DVec3) -> bool {
    let bounds = solid.bounding_box();
    let (lo, hi) = (dv(bounds.min), dv(bounds.max));
    if point.cmplt(lo).any() || point.cmpgt(hi).any() {
        return false;
    }
    // A slightly skewed direction avoids running along edges.
    let reach = (hi - lo).length() * 2.0 + 1.0;
    let end = point + DVec3::new(0.5377, 0.2193, 0.8143) * reach;
    solid.ray_cast(mv(point), mv(end)).len() % 2 == 1
}

/// The space a solid passes through while it moves along `by`.
pub fn sweep(solid: &Manifold, by: DVec3) -> Manifold {
    Mesh::from_solid(solid).dragged(by).merged()
}
