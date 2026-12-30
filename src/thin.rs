//! Leaves out detail that is too fine to matter for finding lines. It works on
//! the plain mesh, so a large model isn't there a second time as a solid.

use crate::mesh::{Lists, Mesh};
use crate::stop;
use glam::{DVec3, Vec3};

/// How far a corner is from the planes it stands for, on average. It is kept
/// relative to the corner, where small numbers are exact enough.
#[derive(Clone, Copy, Default)]
struct Planes {
    /// xx, yy, zz, xy, xz, yz
    a: [f32; 6],
    b: Vec3,
    c: f32,
    weight: f32,
}

impl Planes {
    /// Adds a plane through the corner.
    fn add(&mut self, n: Vec3, weight: f32) {
        let new = [n.x * n.x, n.y * n.y, n.z * n.z, n.x * n.y, n.x * n.z, n.y * n.z];
        self.a.iter_mut().zip(new).for_each(|(a, n)| *a += n * weight);
        self.weight += weight;
    }

    fn times(&self, d: Vec3) -> Vec3 {
        let [xx, yy, zz, xy, xz, yz] = self.a;
        Vec3::new(
            xx * d.x + xy * d.y + xz * d.z,
            xy * d.x + yy * d.y + yz * d.z,
            xz * d.x + yz * d.y + zz * d.z,
        )
    }

    /// The sum of the squares at a place that is `d` away.
    fn at(&self, d: Vec3) -> f32 {
        (self.times(d).dot(d) + 2.0 * self.b.dot(d) + self.c).max(0.0)
    }

    fn moved(&self, d: Vec3) -> Self {
        Self { b: self.b + self.times(d), c: self.at(d), ..*self }
    }

    fn with(mut self, other: Self) -> Self {
        self.a.iter_mut().zip(other.a).for_each(|(a, o)| *a += o);
        self.b += other.b;
        self.c += other.c;
        self.weight += other.weight;
        self
    }
}

/// The mesh with about `most` triangles, or with more if it would be off by
/// more than `far` otherwise. It stays closed, and colors keep their edges.
pub fn thin(mesh: &Mesh, far: f64, most: usize) -> Mesh {
    /// How much edges between colors count, against the shape.
    const COLOR: f32 = 1.0;
    const PASSES: usize = 60;
    let mut verts = mesh.verts.clone();
    let mut tris = mesh.tris.clone();
    let mut paint = mesh.paint.clone();
    let mut planes = vec![Planes::default(); verts.len()];
    let mut limit = (far * far * 0.05) as f32;
    let widest = (far * far) as f32;
    for pass in 0..PASSES {
        if tris.len() <= most {
            break;
        }
        stop::check(0.0);
        // The triangles at each corner. Corners that move are left alone until
        // the next pass, and so is everything around them.
        let at = Lists::new(
            verts.len(),
            tris.iter().enumerate().flat_map(|(i, t)| t.map(|v| (v, i as u32))),
        );
        let corners = |t: usize| tris[t].map(|v| verts[v as usize]);
        if pass == 0 {
            for (t, tri) in tris.iter().enumerate() {
                let [a, b, c] = corners(t);
                let n = (b - a).cross(c - a);
                let size = n.length();
                let n = (n / size.max(1e-30)).as_vec3();
                tri.iter().for_each(|v| planes[*v as usize].add(n, size as f32));
                if paint.is_empty() {
                    continue;
                }
                for k in 0..3 {
                    let (p, q) = (tri[k], tri[(k + 1) % 3]);
                    let beside = |o: &&u32| {
                        **o as usize != t && tris[**o as usize].contains(&q)
                    };
                    let other = at.of(p as usize).iter().find(beside);
                    if other.is_some_and(|o| paint[*o as usize] != paint[t]) {
                        let along = (verts[q as usize] - verts[p as usize]).as_vec3();
                        let side = along.cross(n).normalize_or_zero();
                        let weight = along.length_squared() * COLOR;
                        planes[p as usize].add(side, weight);
                        planes[q as usize].add(side, weight);
                    }
                }
            }
        }
        let mut busy = vec![false; verts.len()];
        // Where a corner went, if it was joined with another.
        let mut moves: Vec<(u32, u32, DVec3)> = Vec::new();
        let mut gone = 0;
        for t in 0..tris.len() {
            for k in 0..3 {
                let (u, v) = (tris[t][k], tris[t][(k + 1) % 3]);
                if u > v || busy[u as usize] || busy[v as usize] {
                    continue;
                }
                let (p, q) = (verts[u as usize], verts[v as usize]);
                let (a, b) = (&planes[u as usize], &planes[v as usize]);
                let d = (q - p).as_vec3();
                let cost = |s: f32| a.at(d * s) + b.at(d * (s - 1.0));
                let (sum, s) = [0.5, 0.0, 1.0]
                    .map(|s| (cost(s), s))
                    .into_iter()
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .unwrap_or_default();
                if sum > limit * (a.weight + b.weight) {
                    continue;
                }
                let to = p.lerp(q, s as f64);
                if !fits(&tris, &verts, &at, (u, v), to) {
                    continue;
                }
                for w in [u, v] {
                    for &t in at.of(w as usize) {
                        tris[t as usize].iter().for_each(|c| busy[*c as usize] = true);
                    }
                }
                moves.push((u, v, to));
                gone += 2;
            }
            if tris.len() - gone <= most {
                break;
            }
        }
        for (u, v, to) in &moves {
            let (u, v) = (*u as usize, *v as usize);
            let [a, b] = [u, v].map(|w| planes[w].moved((*to - verts[w]).as_vec3()));
            planes[u] = a.with(b);
            verts[u] = *to;
            at.of(v).iter().for_each(|&t| {
                tris[t as usize].iter_mut().filter(|c| **c as usize == v).for_each(|c| *c = u as u32);
            });
        }
        drop(at);
        let flat = |t: &[u32; 3]| t[0] == t[1] || t[1] == t[2] || t[2] == t[0];
        if !paint.is_empty() {
            let mut i = 0;
            paint.retain(|_| {
                i += 1;
                !flat(&tris[i - 1])
            });
        }
        let before = tris.len();
        tris.retain(|t| !flat(t));
        // Corners that are left get numbers without gaps.
        let mut number = vec![u32::MAX; verts.len()];
        let mut count = 0;
        for v in tris.iter_mut().flatten() {
            let old = *v as usize;
            if number[old] == u32::MAX {
                number[old] = count;
                count += 1;
            }
            *v = number[old];
        }
        verts = renumbered(verts, &number, count as usize);
        planes = renumbered(planes, &number, count as usize);
        // Little by little, so that flat places go first.
        if limit < widest {
            limit = (limit * 1.6).min(widest);
        } else if (before - tris.len()) * 100 < before {
            break;
        }
    }
    Mesh { verts, tris, paint }
}

fn renumbered<T: Copy + Default>(old: Vec<T>, number: &[u32], count: usize) -> Vec<T> {
    let mut new = vec![T::default(); count];
    for (item, n) in old.into_iter().zip(number) {
        if let Some(place) = new.get_mut(*n as usize) {
            *place = item;
        }
    }
    new
}

/// Whether two corners can become one at `to`: the surface has to stay whole,
/// and no triangle may turn over.
fn fits(tris: &[[u32; 3]], verts: &[DVec3], at: &Lists<u32>, (u, v): (u32, u32), to: DVec3) -> bool {
    let (around_u, around_v) = (at.of(u as usize), at.of(v as usize));
    // Only the two triangles beside the edge may have a corner next to both.
    let shared = around_u.iter().filter(|t| tris[**t as usize].contains(&v)).count();
    if shared != 2 || around_u.len() + around_v.len() > 40 {
        return false;
    }
    let mut both = 0;
    for &t in around_u {
        // Each corner around `u` is the next one after it in one triangle.
        let tri = tris[t as usize];
        let Some(k) = tri.iter().position(|c| *c == u) else { return false };
        let w = tri[(k + 1) % 3];
        both += (w != v && around_v.iter().any(|t| tris[*t as usize].contains(&w))) as usize;
    }
    if both != 2 {
        return false;
    }
    let turns = |list: &[u32], from: u32, other: u32| {
        list.iter().map(|t| tris[*t as usize]).filter(|t| !t.contains(&other)).any(|tri| {
            let old = tri.map(|c| verts[c as usize]);
            let new = tri.map(|c| if c == from { to } else { verts[c as usize] });
            let [n, m] = [old, new].map(|[a, b, c]| (b - a).cross(c - a));
            let long = [0, 1, 2].map(|k| new[k].distance_squared(new[(k + 1) % 3]));
            let long = long.into_iter().fold(0.0, f64::max);
            // Needles are no better than triangles that turned over.
            n.dot(m) <= 0.3 * n.length() * m.length() || m.length() < long * 0.02
        })
    };
    !turns(around_u, u, v) && !turns(around_v, v, u)
}

#[cfg(test)]
mod tests {
    use super::*;
    use manifold_rust::manifold::Manifold;
    use manifold_rust::types::Error;

    #[test]
    fn stays_closed_and_keeps_shape_and_colors() {
        let ball = Manifold::sphere(20.0, 256);
        let hole = Manifold::cylinder(60.0, 6.0, 6.0, 128).translate(crate::mesh::mv(DVec3::new(0.0, 0.0, -30.0)));
        let mut mesh = Mesh::from_solid(&ball.difference(&hole).refine_to_length(0.4));
        let high = |m: &Mesh, t: usize| m.tris[t].map(|v| m.verts[v as usize].x).iter().sum::<f64>() / 3.0;
        mesh.paint = (0..mesh.tris.len()).map(|t| if high(&mesh, t) > 3.0 { 2 } else { 1 }).collect();
        let area = |m: &Mesh| (0..m.tris.len()).filter(|t| m.paint[*t] == 2).map(|t| m.area(t)).sum::<f64>();
        let less = thin(&mesh, 0.05, 8_000);
        assert!(less.tris.len() < mesh.tris.len() / 5, "{} of {}", less.tris.len(), mesh.tris.len());
        assert_eq!(less.paint.len(), less.tris.len());
        assert!(less.neighbours().iter().flatten().all(|n| *n != usize::MAX));
        let solid = Manifold::from_mesh_gl64(&less.to_gl());
        assert_eq!(solid.status(), Error::NoError);
        assert_eq!(solid.genus(), 1);
        assert!((less.signed_volume() / mesh.signed_volume() - 1.0).abs() < 0.01);
        assert!((area(&less) / area(&mesh) - 1.0).abs() < 0.02, "{} {}", area(&less), area(&mesh));
    }
}
