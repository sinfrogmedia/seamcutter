//! Seams that run around the model on its surface: along the border of a
//! color, or wherever they are traced. A film is stretched across each loop,
//! like soap on a wire, and the model comes apart along it.

use crate::mesh::{Lists, Mesh, dv};
use crate::paint::{Colored, clean, joined, smooth_normals};
use crate::pick::Picker;
use crate::stop;
use serde::{Deserialize, Serialize};
use glam::{DMat3, DQuat, DVec3};
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{OpType, WindingRule};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::f64::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A closed line on the surface.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Loop {
    pub points: Vec<DVec3>,
    /// The way out of the surface at each point.
    pub out: Vec<DVec3>,
    /// The filament it runs around, or 0 if it was traced by hand.
    pub filament: u8,
    /// Lines around other places where the two sides touch, which are cut
    /// along with this one. Only seams between `colors` have them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<Loop>,
    /// If not empty, the cut follows the paint exactly, with each color on the
    /// side given here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<(u8, bool)>,
    /// The same for a single area of the color `filament`: a point on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<DVec3>,
    /// Further areas that come off with it: a point on each, and its color.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<(DVec3, u8)>,
    /// Areas that don't touch these. Each line makes a piece of its own, one
    /// after the other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apart: Vec<Loop>,
    /// This one gets plain faces for glue, whatever joint the others have.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub glue: bool,
    /// What to call the piece that comes off, if that is known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

impl Loop {
    /// Whether the cut follows the paint rather than a film across the line.
    pub fn exact(&self) -> bool {
        self.area.is_some() || !self.colors.is_empty()
    }

    /// The colored areas that come off, if it goes around such.
    pub fn picks(&self) -> Vec<(DVec3, u8)> {
        self.area.iter().map(|at| (*at, self.filament)).chain(self.more.iter().copied()).collect()
    }

    /// This line without those that make further pieces, and then each of them.
    pub fn each(&self) -> impl Iterator<Item = Loop> + '_ {
        let first = Loop { apart: vec![], ..self.clone() };
        std::iter::once(first).chain(self.apart.iter().cloned())
    }

    /// The points of all lines, to tell whether anything has changed.
    pub fn trail(&self) -> Vec<DVec3> {
        std::iter::once(self).chain(&self.apart).flat_map(|l| l.points.iter().copied()).collect()
    }

    pub fn length(&self) -> f64 {
        let next = self.points.iter().cycle().skip(1);
        self.points.iter().zip(next).map(|(a, b)| a.distance(*b)).sum()
    }

    /// Evenly spaced points, with wiggles shorter than about `smooth` taken out.
    pub fn smoothed(&self, smooth: f64) -> Self {
        let mut line = self.clone();
        // Ragged lines get shorter as they are smoothed, so go in steps.
        for _ in 0..4 {
            let count = ((line.length() / 0.4) as usize).clamp(AROUND, 6000);
            let step = line.length() / count as f64;
            let rounds = (smooth * smooth / (step * step) / 2.0).ceil().min(400.0) as usize;
            line = line.even(count, rounds);
        }
        line.even(AROUND, 1)
    }

    fn even(&self, count: usize, rounds: usize) -> Self {
        let n = self.points.len();
        let step = self.length() / count as f64;
        let (mut points, mut out) = (Vec::with_capacity(count), Vec::with_capacity(count));
        let (mut i, mut passed) = (0, 0.0);
        for k in 0..count {
            let want = k as f64 * step;
            loop {
                let size = self.points[i].distance(self.points[(i + 1) % n]);
                if passed + size >= want || i + 1 == n {
                    let t = if size > 0.0 { ((want - passed) / size).min(1.0) } else { 0.0 };
                    points.push(self.points[i].lerp(self.points[(i + 1) % n], t));
                    out.push(self.out[i].lerp(self.out[(i + 1) % n], t));
                    break;
                }
                passed += size;
                i += 1;
            }
        }
        let smooth = |list: &mut Vec<DVec3>, rounds: usize| {
            for _ in 0..rounds {
                let (first, mut before) = (list[0], list[count - 1]);
                for i in 0..count {
                    let after = if i + 1 < count { list[i + 1] } else { first };
                    let at = list[i];
                    list[i] = (before + at * 2.0 + after) / 4.0;
                    before = at;
                }
            }
        };
        smooth(&mut points, rounds);
        smooth(&mut out, 8);
        for i in 0..count {
            let along = (points[(i + 1) % count] - points[(i + count - 1) % count]).normalize_or_zero();
            out[i] = (out[i] - along * out[i].dot(along)).normalize_or_zero();
        }
        Self { points, out, filament: self.filament, ..Self::default() }
    }
}

/// A solid prepared for looking around on its surface.
pub struct Skin {
    pub solid: Manifold,
    pub(crate) mesh: Mesh,
    pub(crate) picker: Picker,
    /// No line within the solid is longer than this.
    pub(crate) tall: f64,
}

impl Skin {
    pub fn new(solid: Manifold) -> Self {
        let mesh = Mesh::from_solid(&solid);
        let (lo, hi) = mesh.bounds();
        Self { solid, tall: (hi - lo).length(), picker: Picker::new(&mesh), mesh }
    }

    /// One of a mesh that is closed, without the solid. That is enough to cut
    /// along colors, and takes far less memory.
    pub fn of_mesh(mesh: Mesh) -> Self {
        let (lo, hi) = mesh.bounds();
        let solid = Manifold::empty();
        Self { solid, tall: (hi - lo).length(), picker: Picker::new(&mesh), mesh }
    }

    /// The point, and the way out, where a ray meets the surface.
    pub fn hit(&self, from: DVec3, to: DVec3) -> Option<(DVec3, DVec3)> {
        // The line goes on beyond the second point.
        let way = (to - from).normalize();
        let reach = from.distance(to) + self.picker.farthest(from);
        self.picker.hit(from, from + way * reach).map(|h| (h.point, h.normal))
    }

    fn inside(&self, p: DVec3) -> bool {
        let way = DVec3::new(0.0123, 0.0271, 1.0).normalize();
        self.picker.first(p, way, self.tall).is_some_and(|h| h.2)
    }
}

/// Joins parts into one solid that carries the filament of every face.
pub fn join(parts: &[Colored]) -> Manifold {
    join_meshes(side_by_side(parts, |p| (Arc::new(Mesh::from_solid(&p.solid)), p.own)))
}

/// The same for the meshes of solids and the filaments of what isn't painted.
pub fn join_meshes(parts: Vec<(Arc<Mesh>, u8)>) -> Manifold {
    let mut solids = side_by_side(&parts, |(mesh, own)| {
        let mut mesh = Mesh::clone(mesh);
        mesh.paint.resize(mesh.tris.len(), 0);
        mesh.paint.iter_mut().filter(|n| **n == 0).for_each(|n| *n = *own);
        into_solid(mesh)
    });
    drop(parts);
    match solids.len() {
        1 => solids.remove(0),
        _ => Manifold::batch_boolean(&solids, OpType::Add),
    }
}

/// Large meshes shouldn't be there in more forms at once than it takes.
pub(crate) fn into_solid(mesh: Mesh) -> Manifold {
    let gl = mesh.to_gl();
    drop(mesh);
    Manifold::from_mesh_gl64(&gl)
}

/// The loops around every area of color, longest first. Loops shorter than
/// `shortest` are left out, and details of the paint finer than `soft`.
pub fn borders(solid: &Manifold, shortest: f64, soft: f64) -> Vec<Loop> {
    let mut mesh = Mesh::from_solid(solid);
    if mesh.paint.is_empty() {
        return vec![];
    }
    // Ragged edges and small spots would only break up the borders.
    blur(&mut mesh, soft);
    clean(&mut mesh, 12.0);
    outlines(&mesh, &mesh.neighbours(), &smooth_normals(&mesh), shortest)
}

/// The loops around every area of one color, longest first. `next` are the
/// neighbours of the triangles, and `normals` the ways out at the corners.
pub(crate) fn outlines(
    mesh: &Mesh,
    next: &[[usize; 3]],
    normals: &[DVec3],
    shortest: f64,
) -> Vec<Loop> {
    let mut loops: Vec<Loop> = rims(mesh, next, &mesh.paint)
        .into_iter()
        .map(|(filament, rim)| Loop {
            points: rim.iter().map(|&v| mesh.verts[v as usize]).collect(),
            out: rim.iter().map(|&v| normals[v as usize]).collect(),
            filament,
            ..Loop::default()
        })
        .filter(|found| found.length() >= shortest)
        .collect();
    loops.sort_by(|a, b| b.length().total_cmp(&a.length()));
    loops
}

/// The corners around every area of one paint, with that area to the left.
pub(crate) fn rims(mesh: &Mesh, next: &[[usize; 3]], paint: &[u8]) -> Vec<(u8, Vec<u32>)> {
    let mut found = Vec::new();
    let mut used = vec![[false; 3]; mesh.tris.len()];
    for start in 0..mesh.tris.len() {
        for side in 0..3 {
            let edge = |t: usize, k: usize| {
                next[t][k] != usize::MAX && paint[next[t][k]] != paint[t]
            };
            if used[start][side] || !edge(start, side) {
                continue;
            }
            let (mut t, mut k) = (start, side);
            let mut rim = Vec::new();
            while !used[t][k] {
                used[t][k] = true;
                rim.push(mesh.tris[t][k]);
                // Turn around the far corner, within the color, to its next edge.
                let corner = mesh.tris[t][(k + 1) % 3];
                k = (k + 1) % 3;
                while !edge(t, k) {
                    t = next[t][k];
                    k = (0..3).find(|&k| mesh.tris[t][k] == corner).unwrap_or(0);
                }
            }
            found.push((paint[start], rim));
        }
    }
    found
}

/// All there is to know for slicing around parts: the solid they make, the net
/// to trace lines on it, and its borders as `slices` finds them.
pub fn survey(parts: &[Colored], shortest: f64, smooth: f64) -> (Skin, Paths, Vec<Loop>) {
    let skin = Skin::new(join(parts));
    let (paths, loops) = std::thread::scope(|s| {
        let paths = s.spawn(|| Paths::new(&skin.solid));
        let loops = slices(&skin, shortest, smooth);
        (paths.join().unwrap(), loops)
    });
    (skin, paths, loops)
}

/// The borders that the solid comes apart along, evened out, each once.
pub fn slices(skin: &Skin, shortest: f64, smooth: f64) -> Vec<Loop> {
    // Lines don't affect each other until one is taken, so they are worked out
    // side by side.
    let found = side_by_side(&borders(&skin.solid, shortest, smooth), |found| {
        let line = found.smoothed(smooth);
        if line.length() < shortest {
            return None;
        }
        let film = Film::new(skin, &line, smooth);
        let samples = film.samples();
        // Many go around thin air.
        let solid = samples.iter().filter(|(p, _)| skin.inside(*p)).count();
        (solid * 2 > samples.len()).then_some((line, film))
    });
    let mut lines: Vec<(Loop, Film)> = Vec::new();
    for (line, film) in found.into_iter().flatten() {
        // Both colors have the same border.
        let near = |other: &Loop| {
            let far = |p: &DVec3| {
                other.points.iter().map(|q| p.distance(*q)).fold(f64::INFINITY, f64::min)
            };
            (line.length() / other.length() - 1.0).abs() < 0.1
                && line.points.iter().step_by(8).map(far).fold(0.0, f64::max) < 1.5
        };
        if !lines.iter().any(|l| near(&l.0)) {
            lines.push((line, film));
        }
    }
    // Most are ruled out by a quick look, which saves trying the cut.
    let next = skin.mesh.neighbours();
    let hangs = side_by_side(&lines, |(_, film)| film.hangs_together(skin, &next));
    let mut hangs = hangs.into_iter();
    lines.retain(|_| !hangs.next().unwrap());
    // A few at a time, as each needs a copy of the model.
    let mut out = Vec::new();
    for some in lines.chunks(4) {
        let good = side_by_side(some, |(_, film)| Sides::new(skin, film).is_ok());
        out.extend(some.iter().zip(good).filter(|(_, good)| *good).map(|(l, _)| l.0.clone()));
    }
    out
}

/// Works out `job` for every item, on all processors.
pub(crate) fn side_by_side<T: Sync, R: Send>(items: &[T], job: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(items.len());
    let turn = AtomicUsize::new(0);
    let place = &stop::here();
    let mut done: Vec<(usize, R)> = std::thread::scope(|s| {
        let work = || {
            let mut done = Vec::new();
            loop {
                let i = turn.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(i) else { return done };
                done.push((i, job(item)));
            }
        };
        let jobs: Vec<_> = (0..threads).map(|_| s.spawn(move || stop::at(place, work))).collect();
        jobs.into_iter()
            .flat_map(|j| j.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    done.sort_unstable_by_key(|d| d.0);
    done.into_iter().map(|d| d.1).collect()
}

/// Gives each face the color that prevails within about `radius` of it.
pub(crate) fn blur(mesh: &mut Mesh, radius: f64) {
    let next = mesh.neighbours();
    let middle: Vec<DVec3> =
        mesh.tris.iter().map(|t| t.map(|i| mesh.verts[i as usize]).iter().sum::<DVec3>() / 3.0).collect();
    // Colors spread like heat, faster over long edges and short distances.
    let links: Vec<[(u32, f64); 3]> = (0..mesh.tris.len())
        .map(|t| {
            [0, 1, 2].map(|k| {
                let n = next[t][k];
                if n == usize::MAX {
                    return (t as u32, 0.0);
                }
                let [a, b] = [k, (k + 1) % 3].map(|k| mesh.verts[mesh.tris[t][k] as usize]);
                let far = middle[t].distance(middle[n]).max(1e-3);
                (n as u32, radius * radius * a.distance(b) / far)
            })
        })
        .collect();
    let area: Vec<f64> = (0..mesh.tris.len()).map(|i| mesh.area(i)).collect();
    let mut colors = mesh.paint.clone();
    colors.sort_unstable();
    colors.dedup();
    let spread = |color: &u8| {
        let own = |t: usize| mesh.paint[t] == *color;
        // Nothing changes until the heat arrives, one triangle farther each
        // round. So they are lined up by how far they are from the color's edge.
        const ROUNDS: usize = 80;
        let near = |t: usize| next[t].into_iter().filter(|&n| n != usize::MAX);
        let mut order: Vec<usize> =
            (0..next.len()).filter(|&t| near(t).any(|n| own(n) != own(t))).collect();
        let mut place = vec![u32::MAX; next.len()];
        order.iter().enumerate().for_each(|(i, &t)| place[t] = i as u32);
        let mut ends = vec![order.len()];
        for round in 0..ROUNDS {
            for at in if round > 0 { ends[round - 1] } else { 0 }..ends[round] {
                for n in near(order[at]) {
                    if place[n] == u32::MAX {
                        place[n] = order.len() as u32;
                        order.push(n);
                    }
                }
            }
            ends.push(order.len());
        }
        let first: Vec<f64> = order.iter().map(|&t| own(t) as u8 as f64).collect();
        let (mut heat, mut new) = (first.clone(), first);
        // What each starts with, the sum of its links, and the links themselves.
        let steps: Vec<(f64, f64, [(u32, f64); 3])> = order[..ends[ROUNDS - 1]]
            .iter()
            .map(|&t| {
                let all = links[t].iter().fold(area[t], |sum, l| sum + l.1);
                let links = links[t].map(|(n, w)| (place[n as usize], w));
                (heat[place[t] as usize] * area[t], all, links)
            })
            .collect();
        for end in &ends[..ROUNDS] {
            for (i, (base, all, links)) in steps[..*end].iter().enumerate() {
                if *all > 0.0 {
                    let sum = links.iter().fold(*base, |sum, (n, w)| sum + heat[*n as usize] * w);
                    new[i] = sum / all;
                }
            }
            std::mem::swap(&mut heat, &mut new);
        }
        let mut out: Vec<f64> = (0..next.len()).map(|t| own(t) as u8 as f64).collect();
        order.iter().zip(heat).for_each(|(&t, h)| out[t] = h);
        out
    };
    let heat: Vec<Vec<f64>> = std::thread::scope(|s| {
        let jobs: Vec<_> = colors.iter().map(|c| s.spawn(|| spread(c))).collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    for i in 0..mesh.paint.len() {
        let best = (0..colors.len()).max_by(|&a, &b| heat[a][i].total_cmp(&heat[b][i])).unwrap();
        mesh.paint[i] = colors[best];
    }
}

/// The surface stretched across a loop.
pub struct Film {
    /// From the middle out to the loop, and one ring beyond the surface.
    rings: Vec<Vec<DVec3>>,
    /// Square to the film as a whole.
    pub up: DVec3,
}

/// The shortest way out of the solid from each point of a loop, and a bit more.
fn beyond(skin: &Skin, line: &Loop) -> Vec<DVec3> {
    const EXTRA: f64 = 0.6;
    const FARTHEST: f64 = 8.0;
    const WINDOW: usize = 4;
    let n = line.points.len();
    let turned = |i: usize, angle: f64| {
        let along = line.points[(i + 1) % n] - line.points[(i + n - 1) % n];
        DQuat::from_axis_angle(along.normalize_or(DVec3::Z), angle) * line.out[i]
    };
    let exit = |i: usize, way: DVec3| {
        let from = line.points[i];
        if !skin.inside(from) {
            return 0.0;
        }
        skin.picker.first(from, way, FARTHEST).map_or(FARTHEST, |h| h.1)
    };
    // Straight out, or leaning to either side where that is much shorter.
    let angles = [0.0, 0.4, -0.4, 0.8, -0.8, 1.2, -1.2];
    let exits: Vec<Vec<f64>> =
        angles.iter().map(|a| (0..n).map(|i| exit(i, turned(i, *a))).collect()).collect();
    let near = |i: usize| (0..=WINDOW * 2).map(move |k| (i + n + k - WINDOW) % n);
    let mut reach: Vec<DVec3> = (0..n)
        .map(|i| {
            let far = |a: usize| near(i).map(|j| exits[a][j]).fold(0.0, f64::max);
            let cost = |a: usize| far(a) + angles[a].abs() * 0.5;
            let best = (0..angles.len()).min_by(|&a, &b| cost(a).total_cmp(&cost(b))).unwrap();
            turned(i, angles[best]) * (far(best) + EXTRA)
        })
        .collect();
    for _ in 0..3 {
        reach = (0..n)
            .map(|i| (reach[(i + n - 1) % n] + reach[i] * 2.0 + reach[(i + 1) % n]) / 4.0)
            .collect();
    }
    reach
}

const AROUND: usize = 240;
const RINGS: usize = 36;

impl Film {
    pub fn new(skin: &Skin, line: &Loop, smooth: f64) -> Self {
        let mut line = line.smoothed(smooth);
        // Let it face up, or else the way that its axis counts.
        let turn: DVec3 =
            line.points.windows(2).map(|p| (p[0] - line.points[0]).cross(p[1] - line.points[0])).sum();
        let main = [turn.z, turn.x, turn.y].into_iter().max_by(|a, b| a.abs().total_cmp(&b.abs()));
        if main.is_some_and(|v| v < 0.0) {
            line.points.reverse();
            line.out.reverse();
        }
        let reach = beyond(skin, &line);
        let p = &line.points;
        let middle = p.iter().sum::<DVec3>() / AROUND as f64;
        let up = (0..AROUND)
            .map(|i| (p[i] - middle).cross(p[(i + 1) % AROUND] - middle))
            .sum::<DVec3>()
            .normalize_or(DVec3::Z);
        let mut rings = Self::inner(p);
        rings.push(p.clone());
        rings.push(p.iter().zip(&reach).map(|(p, o)| *p + *o).collect());
        Self { rings, up }
    }

    /// Rings of points on the film within a loop, from its middle outwards.
    pub(crate) fn inner(p: &[DVec3]) -> Vec<Vec<DVec3>> {
        // Waves around the loop fade towards the middle, short ones first.
        let circle: Vec<(f64, f64)> =
            (0..AROUND).map(|i| (TAU * i as f64 / AROUND as f64).sin_cos()).collect();
        let waves: Vec<(DVec3, DVec3)> = (0..=AROUND / 4)
            .map(|k| {
                let mut sum = (DVec3::ZERO, DVec3::ZERO);
                for (i, p) in p.iter().enumerate() {
                    let (s, c) = circle[k * i % AROUND];
                    sum.0 += *p * c;
                    sum.1 += *p * s;
                }
                let scale = if k == 0 { 1.0 } else { 2.0 } / AROUND as f64;
                (sum.0 * scale, sum.1 * scale)
            })
            .collect();
        let mut rings = vec![vec![waves[0].0]];
        for r in 1..RINGS {
            let r = r as f64 / RINGS as f64;
            // Rings are closer together near the loop, where the film bends most.
            let r = 1.0 - (1.0 - r) * (1.0 - r);
            rings.push(
                (0..AROUND)
                    .map(|i| {
                        let mut at = DVec3::ZERO;
                        let mut fade = 1.0;
                        for (k, (a, b)) in waves.iter().enumerate() {
                            let (s, c) = circle[k * i % AROUND];
                            at += (*a * c + *b * s) * fade;
                            fade *= r;
                        }
                        at
                    })
                    .collect(),
            );
        }
        rings
    }

    fn mesh(&self) -> Mesh {
        Self::net(&self.rings)
    }

    /// The triangles between rings of points.
    pub(crate) fn net(rings: &[Vec<DVec3>]) -> Mesh {
        let verts: Vec<DVec3> = rings.iter().flatten().copied().collect();
        let n = AROUND as u32;
        let mut tris: Vec<[u32; 3]> = (0..n).map(|i| [0, 1 + i, 1 + (i + 1) % n]).collect();
        for r in 1..rings.len() as u32 - 1 {
            let (a, b) = (1 + (r - 1) * n, 1 + r * n);
            for i in 0..n {
                let j = (i + 1) % n;
                tris.push([a + i, b + i, b + j]);
                tris.push([a + i, b + j, a + j]);
            }
        }
        Mesh { verts, tris, ..Default::default() }
    }

    /// The triangles to show, without the part beyond the surface.
    pub fn triangles(&self) -> Vec<[DVec3; 3]> {
        let mesh = self.mesh();
        let shown = mesh.tris.len() - AROUND * 2;
        mesh.tris[..shown].iter().map(|t| t.map(|i| mesh.verts[i as usize])).collect()
    }

    /// The film as a sheet thin enough not to matter.
    pub fn sheet(&self, thickness: f64) -> Manifold {
        let film = self.mesh();
        let mut normals = vec![DVec3::ZERO; film.verts.len()];
        for t in &film.tris {
            let [a, b, c] = t.map(|i| film.verts[i as usize]);
            t.iter().for_each(|&i| normals[i as usize] += (b - a).cross(c - a));
        }
        let n = film.verts.len() as u32;
        let side = |sign: f64| {
            let shift = move |(p, m): (&DVec3, &DVec3)| {
                *p + m.normalize_or(self.up) * sign * thickness / 2.0
            };
            film.verts.iter().zip(&normals).map(shift).collect::<Vec<_>>()
        };
        let mut verts = side(1.0);
        verts.extend(side(-1.0));
        let mut tris = film.tris.clone();
        tris.extend(film.tris.iter().map(|[a, b, c]| [a + n, c + n, b + n]));
        let (rim, count) = (n - AROUND as u32, AROUND as u32);
        for i in 0..count {
            let (a, b) = (rim + i, rim + (i + 1) % count);
            tris.push([b, a, a + n]);
            tris.push([b, a + n, b + n]);
        }
        let mesh = Mesh { verts, tris, ..Default::default() };
        Manifold::from_mesh_gl64(&mesh.to_gl())
    }

    /// Points spread over the film, with the way out of its upper face.
    fn samples(&self) -> Vec<(DVec3, DVec3)> {
        let mut out = Vec::new();
        for r in (2..RINGS).step_by(2) {
            for i in (0..AROUND).step_by(8) {
                let ring = &self.rings[r];
                let across = self.rings[r + 1][i] - ring[i];
                let along = ring[(i + 1) % AROUND] - ring[i];
                out.push((ring[i], across.cross(along).normalize_or(self.up)));
            }
        }
        out
    }
}

/// Pegs that hold the two sides together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pegs {
    pub count: usize,
    pub diameter: f64,
    /// How far they reach into each side.
    pub depth: f64,
    /// Space around them.
    pub gap: f64,
    /// Least material left around them.
    pub wall: f64,
    /// Put them on the side that `Film::up` points to.
    pub flip: bool,
}

/// A step on one side that sits in a pocket of the other.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recess {
    pub depth: f64,
    /// Width of the rim around it.
    pub rim: f64,
    /// How far its walls lean in, in degrees from upright.
    pub slope: f64,
    /// Space around it.
    pub gap: f64,
    /// Put the step on the side that `Film::up` points to, or on what was not
    /// picked.
    pub flip: bool,
    /// How much a picked part's body narrows, in degrees from upright.
    #[serde(default = "Recess::taper")]
    pub taper: f64,
}

impl Recess {
    pub fn taper() -> f64 {
        10.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Join {
    Pegs(Pegs),
    Recess(Recess),
}

pub struct Halves {
    /// The side that `Film::up` points to.
    pub above: Manifold,
    pub below: Manifold,
    pub pegs: usize,
    /// The rim that was left around the step, if there is one.
    pub rim: Option<f64>,
    /// Whether what was picked, or sent to the second piece, is above.
    pub second_up: bool,
}

fn cylinder(at: DVec3, turn: DQuat, from: f64, to: f64, radius: f64) -> Manifold {
    let m = DMat3::from_quat(turn);
    let start = at + m.z_axis * from;
    Manifold::cylinder(to - from, radius, radius, 48).transform(&crate::cut::mat(m, start))
}

/// What a cut leaves of a solid: the bodies on each side of the film.
pub(crate) struct Sides {
    mesh: Mesh,
    /// The triangles of each side, first the one that `Film::up` points to.
    faces: [Vec<usize>; 2],
    volumes: [f64; 2],
}

/// A body and its hollows.
struct Body {
    volume: f64,
    faces: Vec<usize>,
}

/// The separate bodies of a mesh, each with its hollows. Crumbs too small to
/// print are dropped. Also tells which body each triangle is on.
fn bodies(mesh: &Mesh, picker: &Picker) -> (Vec<Body>, Vec<usize>) {
    /// Cubic millimetres.
    const CRUMB: f64 = 0.5;
    let next = mesh.neighbours();
    let mut waiting = vec![true; mesh.tris.len()];
    let (mut bodies, mut hollows) = (Vec::new(), Vec::new());
    for start in 0..mesh.tris.len() {
        if !std::mem::take(&mut waiting[start]) {
            continue;
        }
        let base = mesh.verts[mesh.tris[start][0] as usize];
        let (mut faces, mut volume, mut at) = (vec![start], 0.0, 0);
        while let Some(&t) = faces.get(at) {
            at += 1;
            let [a, b, c] = mesh.tris[t].map(|i| mesh.verts[i as usize] - base);
            volume += a.dot(b.cross(c)) / 6.0;
            for &n in next[t].iter().filter(|&&n| n != usize::MAX) {
                if std::mem::take(&mut waiting[n]) {
                    faces.push(n);
                }
            }
        }
        if volume.abs() > CRUMB {
            if volume > 0.0 { &mut bodies } else { &mut hollows }.push(Body { volume, faces });
        }
    }
    let mut owner = vec![usize::MAX; mesh.tris.len()];
    for (i, body) in bodies.iter().enumerate() {
        body.faces.iter().for_each(|&t| owner[t] = i);
    }
    // A hollow belongs to the smallest body around it.
    let sizes: Vec<f64> = bodies.iter().map(|b| b.volume).collect();
    let mut found = Vec::new();
    for hollow in hollows {
        let at = mesh.verts[mesh.tris[hollow.faces[0]][0] as usize];
        let mut around = vec![false; bodies.len()];
        for t in picker.crossed(at, DVec3::new(0.0123, 0.0271, 1.0).normalize()) {
            if let Some(odd) = around.get_mut(owner[t]) {
                *odd = !*odd;
            }
        }
        let around = (0..bodies.len()).filter(|&i| around[i]);
        if let Some(i) = around.min_by(|&a, &b| sizes[a].total_cmp(&sizes[b])) {
            found.push((i, hollow));
        }
    }
    for (i, hollow) in found {
        hollow.faces.iter().for_each(|&t| owner[t] = i);
        bodies[i].volume += hollow.volume;
        bodies[i].faces.extend(hollow.faces);
    }
    (bodies, owner)
}

impl Sides {
    pub(crate) fn new(skin: &Skin, film: &Film) -> Result<Self, String> {
        /// Wide enough for the two sides to come apart, too thin to see.
        const KERF: f64 = 0.01;
        let mesh = Mesh::from_solid(&stop::boolean(&skin.solid, &film.sheet(KERF), OpType::Subtract));
        let picker = Picker::new(&mesh);
        let (bodies, owner) = bodies(&mesh, &picker);
        let mut side: Vec<[usize; 2]> = vec![[0; 2]; bodies.len()];
        for (p, up) in film.samples() {
            for (n, way) in [up, -up].into_iter().enumerate() {
                // Looking back at the cut from either side shows whose face it is.
                if let Some((t, _, true)) = picker.first(p + way * LOOK, -way, LOOK * 2.0)
                    && owner[t] != usize::MAX
                {
                    side[owner[t]][n] += 1;
                }
            }
        }
        let total: usize = side.iter().flatten().sum();
        if total == 0 {
            return Err("There is nothing to cut inside this loop. It goes around a hollow.".into());
        }
        // A body on both sides means the loop doesn't go all the way around.
        if side.iter().any(|s| s[0].min(s[1]) * SHARED > total) {
            return Err("The two sides still hang together somewhere outside this loop.".into());
        }
        let middle = film.rings[0][0];
        let (mut faces, mut volumes) = ([Vec::new(), Vec::new()], [0.0; 2]);
        for (body, count) in bodies.into_iter().zip(&side) {
            let up = if count[0] == count[1] {
                let corners = body.faces.iter().flat_map(|&t| mesh.tris[t]);
                let (lo, hi) = corners.map(|i| mesh.verts[i as usize]).fold(
                    (DVec3::INFINITY, DVec3::NEG_INFINITY),
                    |(lo, hi), p| (lo.min(p), hi.max(p)),
                );
                ((lo + hi) / 2.0 - middle).dot(film.up) > 0.0
            } else {
                count[0] > count[1]
            };
            faces[!up as usize].extend(body.faces);
            volumes[!up as usize] += body.volume;
        }
        if volumes.iter().any(|v| *v < 0.5) {
            return Err("Nothing comes off along this loop.".into());
        }
        Ok(Self { mesh, faces, volumes })
    }

    /// How much of each filament is on each side, in mm², and their volumes.
    pub(crate) fn shares(&self) -> ([Vec<f64>; 2], [f64; 2]) {
        let areas = self.faces.each_ref().map(|faces| {
            let mut areas = vec![0.0; 256];
            for &t in faces {
                areas[self.mesh.paint.get(t).copied().unwrap_or(0) as usize] += self.mesh.area(t);
            }
            areas
        });
        (areas, self.volumes)
    }

    /// Both sides as solids.
    fn solids(self, line: &[DVec3]) -> [Manifold; 2] {
        let Self { mesh, faces, .. } = self;
        let mut sides = faces.map(|faces| mesh.only(&faces));
        drop(mesh);
        clear_strays(&mut sides, line);
        std::thread::scope(|s| {
            let jobs = sides.map(|m| s.spawn(move || into_solid(m)));
            jobs.map(|j| j.join().unwrap())
        })
    }
}

/// How far from the film to look for its sides.
const LOOK: f64 = 0.05;

/// The two sides may share one part in this many of what is cut.
const SHARED: usize = 50;

/// What is to be cut. If it is the only one of its kind it goes as soon as it
/// has done its part, as it takes as much memory as the pieces.
pub enum Whole<'a> {
    Own(Box<Skin>),
    Lent(&'a Skin),
}

impl std::ops::Deref for Whole<'_> {
    type Target = Skin;

    fn deref(&self) -> &Skin {
        match self {
            Whole::Own(skin) => skin,
            Whole::Lent(skin) => skin,
        }
    }
}

/// Cuts `skin` along the film of a loop.
pub fn cut(skin: &Skin, film: &Film, join: Option<Join>) -> Result<Halves, String> {
    cut_whole(Whole::Lent(skin), film, join)
}

/// The same with a skin that may be let go of on the way.
pub fn cut_whole(skin: Whole, film: &Film, join: Option<Join>) -> Result<Halves, String> {
    let sides = Sides::new(&skin, film)?;
    stop::check(0.5);
    let [mut above, mut below] = sides.solids(&film.rings[RINGS]);
    stop::check(0.7);
    if let Some(Join::Pegs(p)) = join {
        return Ok(pegged(skin, film, &p, above, below));
    }
    let mut rim = None;
    if let Some(Join::Recess(r)) = join {
        let way = if r.flip { -film.up } else { film.up };
        let mut found = None;
        // Where the other side is too thin for the pocket, make it smaller.
        for wide in [1.0, 1.5, 2.0, 3.0, 4.0].map(|n| r.rim * n) {
            let Some(room) = film.step(way, wide - r.gap, r.depth + r.gap, r.slope) else { break };
            // The pocket needs a wall around it, and something above it.
            let Some(wall) = film.step(way, wide - r.gap - 0.8, r.depth + r.gap + 0.8, r.slope)
            else {
                break;
            };
            let free = wall.difference(&skin.solid).volume();
            if free > wall.volume() * 0.002 {
                continue;
            }
            let Some(step) = film.step(way, wide, r.depth, r.slope) else { break };
            found = Some((step.intersection(&skin.solid), room));
            rim = Some(wide);
            break;
        }
        drop(skin);
        if let Some((step, room)) = found {
            // One after the other, each in place of what it is made from.
            let (has, takes) = if r.flip { (&mut above, &mut below) } else { (&mut below, &mut above) };
            *has = stop::boolean(has, &step, OpType::Add);
            stop::check(0.85);
            *takes = stop::boolean(takes, &room, OpType::Subtract);
        }
    }
    Ok(Halves { above, below, pegs: 0, rim, second_up: false })
}

/// What a joint will look like inside the model, before anything is cut.
#[derive(Default)]
pub struct Ghost {
    pub tris: Vec<[DVec3; 3]>,
    pub lines: Vec<[DVec3; 2]>,
    /// Whether there is room for it.
    pub fits: bool,
    /// How deep it gets if there is no room for all of its depth.
    pub only: Option<f64>,
    /// The way that it goes in, if that isn't the film's.
    pub way: Option<DVec3>,
}

impl Ghost {
    fn add(&mut self, solid: &Manifold) {
        let mesh = Mesh::from_solid(solid);
        self.tris.extend(mesh.tris.iter().map(|t| t.map(|i| mesh.verts[i as usize])));
        self.add_edges(&mesh);
    }

    /// Shows another one together with it.
    pub fn with(mut self, other: Ghost) -> Ghost {
        self.tris.extend(other.tris);
        self.lines.extend(other.lines);
        self.fits &= other.fits;
        self.only = match (self.only, other.only) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self
    }

    pub(crate) fn add_edges(&mut self, mesh: &Mesh) {
        /// Edges that bend less than this are part of something round.
        const FLAT: f64 = 0.9;
        let next = mesh.neighbours();
        let at = |t: usize| mesh.tris[t].map(|i| mesh.verts[i as usize]);
        let normals: Vec<DVec3> = (0..mesh.tris.len())
            .map(|t| {
                let [a, b, c] = at(t);
                (b - a).cross(c - a).normalize_or_zero()
            })
            .collect();
        for t in 0..mesh.tris.len() {
            let corners = at(t);
            for k in 0..3 {
                let n = next[t][k];
                if n != usize::MAX && t < n && normals[t].dot(normals[n]) < FLAT {
                    self.lines.push([corners[k], corners[(k + 1) % 3]]);
                }
            }
        }
    }
}

/// Shows a joint on the film of a line. Recesses along paint are in `apart`.
pub fn ghost(skin: &Skin, film: &Film, join: &Join) -> Ghost {
    let mut out = Ghost::default();
    match join {
        Join::Pegs(p) => {
            let turn = DQuat::from_rotation_arc(DVec3::Z, if p.flip { -film.up } else { film.up });
            let places = film.places(skin, p, turn);
            out.fits = places.len() >= p.count;
            for at in places {
                out.add(&cylinder(at, turn, 0.0, p.depth, p.diameter / 2.0));
            }
        }
        Join::Recess(r) => {
            let way = if r.flip { -film.up } else { film.up };
            for wide in [1.0, 1.5, 2.0, 3.0, 4.0].map(|n| r.rim * n) {
                let Some(wall) = film.step(way, wide - r.gap - 0.8, r.depth + r.gap + 0.8, r.slope)
                else {
                    break;
                };
                let Some(step) = film.step(way, wide, r.depth, r.slope) else { break };
                // What is seen of it is within the model, or nearly so.
                let corners = Mesh::from_solid(&wall).verts;
                let film_side = |p: &&DVec3| {
                    film.rings.iter().flatten().any(|q| q.distance_squared(**p) < 0.25)
                };
                let free = corners.iter().filter(|p| !skin.inside(**p) && !film_side(p)).count();
                if free * 50 > corners.len() {
                    if out.tris.is_empty() {
                        out.add(&step);
                    }
                    continue;
                }
                (out.tris, out.lines, out.fits) = (vec![], vec![], true);
                out.add(&step);
                break;
            }
        }
    }
    out
}

/// Along an axis if that is nearly the same.
pub(crate) fn straightened(way: DVec3, near: f64) -> DVec3 {
    let axis = [DVec3::X, DVec3::Y, DVec3::Z]
        .into_iter()
        .max_by(|a, b| a.dot(way).abs().total_cmp(&b.dot(way).abs()))
        .map_or(way, |a| a * a.dot(way).signum());
    if axis.dot(way) > near { axis } else { way }
}

/// Puts pegs on one side of the film, and holes for them in the other.
pub(crate) fn pegged(skin: Whole, film: &Film, p: &Pegs, above: Manifold, below: Manifold) -> Halves {
    let turn = DQuat::from_rotation_arc(DVec3::Z, if p.flip { -film.up } else { film.up });
    let places = film.places(&skin, p, turn);
    drop(skin);
    let (mut has, mut takes) = if p.flip { (above, below) } else { (below, above) };
    let mut placed = 0;
    let count = places.len();
    for at in places {
        stop::check(0.7 + 0.3 * placed as f32 / count as f32);
        has = has.union(&cylinder(at, turn, -1.0, p.depth, p.diameter / 2.0).difference(&has));
        takes = takes
            .difference(&cylinder(at, turn, -p.depth, p.depth + p.gap, p.diameter / 2.0 + p.gap));
        placed += 1;
    }
    let (above, below) = if p.flip { (has, takes) } else { (takes, has) };
    Halves { above, below, pegs: placed, rim: None, second_up: false }
}

/// Slivers of a color that belongs to the other side take the color beside
/// them, so that they don't need a filament of their own. Only those right at
/// the `line` of the cut are slivers: farther away it is a detail, like an eye.
fn clear_strays(sides: &mut [Mesh; 2], line: &[DVec3]) {
    /// Share of a color's area up to which it is only a sliver.
    const SLIVER: f64 = 0.04;
    /// Paint is as ragged as this, in mm.
    const NEAR: f64 = 2.0;
    let at_line = |p: DVec3| {
        (0..line.len()).any(|i| {
            let (a, b) = (line[i], line[(i + 1) % line.len()]);
            let t = (p - a).dot(b - a) / (b - a).length_squared().max(1e-12);
            p.distance_squared(a.lerp(b, t.clamp(0.0, 1.0))) < NEAR * NEAR
        })
    };
    if sides.iter().any(|m| m.paint.is_empty()) {
        return;
    }
    let areas = sides.each_ref().map(|m| {
        let mut areas = [0.0; 256];
        (0..m.tris.len()).for_each(|t| areas[m.paint[t] as usize] += m.area(t));
        areas
    });
    for (i, mesh) in sides.iter_mut().enumerate() {
        let rare = |n: u8| {
            let (here, there) = (areas[i][n as usize], areas[1 - i][n as usize]);
            n != 0 && here < (here + there) * SLIVER
        };
        if !mesh.paint.iter().any(|&n| rare(n)) {
            continue;
        }
        let next = mesh.neighbours();
        // Patch by patch, as one color can have both slivers and details.
        let mut waiting: Vec<bool> = mesh.paint.iter().map(|&n| rare(n)).collect();
        let mut stray = vec![false; mesh.tris.len()];
        let mut left = Vec::new();
        for start in 0..mesh.tris.len() {
            if !std::mem::take(&mut waiting[start]) {
                continue;
            }
            let (mut patch, mut at) = (vec![start], 0);
            while let Some(&t) = patch.get(at) {
                at += 1;
                for &n in next[t].iter().filter(|&&n| n != usize::MAX) {
                    if waiting[n] && mesh.paint[n] == mesh.paint[start] {
                        waiting[n] = false;
                        patch.push(n);
                    }
                }
            }
            if patch.iter().all(|&t| mesh.tris[t].iter().all(|&v| at_line(mesh.verts[v as usize]))) {
                patch.iter().for_each(|&t| stray[t] = true);
                left.extend(patch);
            }
        }
        while !left.is_empty() {
            let beside = |t: usize| {
                let near = next[t].iter().filter(|&&n| n != usize::MAX && !stray[n]);
                near.map(|&n| mesh.paint[n]).max()
            };
            let found: Vec<(usize, u8)> =
                left.iter().filter_map(|&t| beside(t).map(|n| (t, n))).collect();
            if found.is_empty() {
                break;
            }
            for (t, n) in found {
                mesh.paint[t] = n;
                stray[t] = false;
            }
            left.retain(|&t| stray[t]);
        }
    }
}

impl Film {
    /// Whether the solid surely still hangs together after cutting along the
    /// film, as far as can be told without the cut. `next` are the neighbours
    /// of the triangles of `skin`.
    fn hangs_together(&self, skin: &Skin, next: &[[usize; 3]]) -> bool {
        let sheet = Picker::new(&self.mesh());
        // Triangles that the film doesn't touch stay joined as they are now.
        let whole: Vec<bool> = skin
            .mesh
            .tris
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| skin.mesh.verts[i as usize]);
                !sheet.near(a.min(b).min(c) - LOOK, a.max(b).max(c) + LOOK)
            })
            .collect();
        let mut group = vec![usize::MAX; whole.len()];
        let mut stack = Vec::new();
        let mut groups = 0;
        let mut group_of = |start: usize| {
            if whole[start] && group[start] == usize::MAX {
                group[start] = groups;
                stack.push(start);
                while let Some(t) = stack.pop() {
                    for &n in next[t].iter().filter(|&&n| n != usize::MAX) {
                        if whole[n] && group[n] == usize::MAX {
                            group[n] = groups;
                            stack.push(n);
                        }
                    }
                }
                groups += 1;
            }
            group[start]
        };
        // From a place beside the film, whatever is seen of the surface is on
        // the same body, unless the film is in the way.
        let samples = self.samples();
        let mut seen: HashMap<usize, [usize; 2]> = HashMap::new();
        for (p, up) in &samples {
            if !skin.inside(*p) {
                continue;
            }
            for (n, way) in [*up, -*up].into_iter().enumerate() {
                let from = *p + way * LOOK;
                // Straight ahead, or leaning over where that meets the film.
                let aside = way.any_orthonormal_vector();
                let ways = [way, way + aside, way - aside].map(DVec3::normalize);
                let found = ways.into_iter().find_map(|way| {
                    let (t, far, inside) = skin.picker.first(from, way, skin.tall)?;
                    let free = inside && sheet.first(from, way, far).is_none();
                    free.then(|| group_of(t)).filter(|g| *g != usize::MAX)
                });
                if let Some(g) = found {
                    seen.entry(g).or_default()[n] += 1;
                }
            }
        }
        // There can't be more than all samples on both sides.
        seen.values().any(|s| s[0].min(s[1]) * SHARED > samples.len() * 2)
    }

    /// How far a point is from the loop.
    fn to_edge(&self, p: DVec3) -> f64 {
        let edge = &self.rings[RINGS];
        (0..AROUND)
            .map(|i| {
                let (a, along) = (edge[i], edge[(i + 1) % AROUND] - edge[i]);
                let t = (p - a).dot(along) / along.length_squared().max(1e-12);
                p.distance(a + along * t.clamp(0.0, 1.0))
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// A block that follows the film `rim` inside its edge and rises `height`
    /// along `way`, leaning in by `slope`. It starts a little below the film.
    fn step(&self, way: DVec3, rim: f64, height: f64, slope: f64) -> Option<Manifold> {
        const ROOT: f64 = 0.3;
        // Rings of points from a distance inside the edge to the middle.
        let patch = |inset: f64, lift: f64| -> Option<Vec<Vec<DVec3>>> {
            let spokes: Vec<Vec<DVec3>> = (0..AROUND)
                .map(|i| {
                    let mut line: Vec<DVec3> = (1..=RINGS).rev().map(|r| self.rings[r][i]).collect();
                    line.push(self.rings[0][0]);
                    // From the middle out, up to `inset` from the edge at its nearest,
                    // as spokes may meet the edge at any angle.
                    line.reverse();
                    let sizes: Vec<f64> = line.windows(2).map(|p| p[0].distance(p[1])).collect();
                    let at = |want: f64| {
                        let mut left = want;
                        for (p, size) in line.windows(2).zip(&sizes) {
                            if left <= *size && *size > 0.0 {
                                return p[0].lerp(p[1], left / size);
                            }
                            left -= size;
                        }
                        line[line.len() - 1]
                    };
                    let total: f64 = sizes.iter().sum();
                    let fits = |far: f64| self.to_edge(at(far)) >= inset;
                    let count = 60;
                    let first = (0..=count).map(|k| total * k as f64 / count as f64).find(|f| !fits(*f));
                    let mut end = first.unwrap_or(total);
                    if first.is_some() {
                        let mut low = (end - total / count as f64).max(0.0);
                        for _ in 0..20 {
                            let half = (low + end) / 2.0;
                            if fits(half) { low = half } else { end = half }
                        }
                        end = low;
                    }
                    let steps = 12;
                    (0..steps)
                        .map(|k| {
                            let part = k as f64 / steps as f64;
                            at(end * (1.0 - part)) + way * lift
                        })
                        .collect::<Vec<_>>()
                })
                .collect();
            let least = (0..AROUND)
                .map(|i| spokes[i][0].distance(self.rings[0][0] + way * lift))
                .fold(f64::INFINITY, f64::min);
            (least > 1.5).then_some(spokes)
        };
        let lean = slope.to_radians().tan();
        let low = patch((rim - ROOT * lean).max(0.0), -ROOT)?;
        let high = patch(rim + height * lean, height)?;
        let n = AROUND as u32;
        let steps = low[0].len() as u32;
        let mut mesh = Mesh::default();
        let up = way.dot(self.up) > 0.0;
        for (list, lift, top) in [(&low, -ROOT, false), (&high, height, true)] {
            let base = mesh.verts.len() as u32;
            list.iter().for_each(|s| mesh.verts.extend(s));
            mesh.verts.push(self.rings[0][0] + way * lift);
            let at = |i: u32, k: u32| base + if k == steps { n * steps } else { i % n * steps + k };
            for i in 0..n {
                for k in 0..steps {
                    let mut faces = vec![[at(i, k), at(i + 1, k), at(i, k + 1)]];
                    if k + 1 < steps {
                        faces.push([at(i + 1, k), at(i + 1, k + 1), at(i, k + 1)]);
                    }
                    for [a, b, c] in faces {
                        mesh.tris.push(if top == up { [a, b, c] } else { [a, c, b] });
                    }
                }
            }
        }
        let lift = n * steps + 1;
        for i in 0..n {
            let (a, b) = (i * steps, (i + 1) % n * steps);
            for [x, y, z] in [[a, b, b + lift], [a, b + lift, a + lift]] {
                mesh.tris.push(if up { [x, y, z] } else { [x, z, y] });
            }
        }
        let solid = Manifold::from_mesh_gl64_robust(&mesh.to_gl()).rebuild_solid(WindingRule::Positive);
        (solid.volume() > 1.0).then_some(solid)
    }

    /// Where pegs fit, far from each other and from the surface.
    fn places(&self, skin: &Skin, pegs: &Pegs, turn: DQuat) -> Vec<DVec3> {
        let radius = pegs.diameter / 2.0 + pegs.gap + pegs.wall;
        let mut free: Vec<DVec3> = Vec::new();
        let axis = turn * DVec3::Z;
        for r in (0..RINGS).step_by(4) {
            for at in self.rings[r].iter().step_by(10) {
                let fits = (0..12).all(|i| {
                    let rim = turn * (DQuat::from_rotation_z(TAU * i as f64 / 12.0) * DVec3::X);
                    // Walls count all the way up the hole and down the root.
                    let from = *at + rim * radius - axis * 1.5;
                    let to = *at + rim * radius + axis * (pegs.depth + pegs.gap + pegs.wall);
                    skin.inside(from)
                        && skin.picker.first(from, axis, (to - from).length()).is_none()
                });
                if fits {
                    free.push(*at);
                }
            }
        }
        let mut out: Vec<DVec3> = Vec::new();
        // Start with the two farthest apart, then fill in between.
        let middle = free.iter().sum::<DVec3>() / free.len().max(1) as f64;
        while out.len() < pegs.count && !free.is_empty() {
            let space = |p: &DVec3| {
                let near = out.iter().map(|q| p.distance(*q)).fold(f64::INFINITY, f64::min);
                match (out.is_empty(), pegs.count) {
                    (true, 1) => -p.distance(middle),
                    (true, _) => p.distance(middle),
                    _ => near,
                }
            };
            let best = *free.iter().max_by(|a, b| space(a).total_cmp(&space(b))).unwrap();
            if !out.is_empty() && space(&best) < pegs.diameter * 1.5 {
                break;
            }
            out.push(best);
        }
        out
    }
}

/// A net over the surface to find ways along it.
pub struct Paths {
    mesh: Mesh,
    normals: Vec<DVec3>,
    next: Lists<u32>,
    surface: Picker,
}

impl Paths {
    pub fn new(solid: &Manifold) -> Self {
        let b = solid.bounding_box();
        let size = (dv(b.max) - dv(b.min)).max_element();
        // Large flat faces have too few points to walk on.
        let mesh = Mesh::from_solid(&solid.refine_to_length((size / 150.0).max(0.8)));
        let surface = Picker::new(&mesh);
        Self { normals: smooth_normals(&mesh), next: joined(&mesh), mesh, surface }
    }

    fn nearest(&self, p: DVec3) -> u32 {
        let far = |i: &u32| self.mesh.verts[*i as usize].distance_squared(p);
        (0..self.mesh.verts.len() as u32).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(0)
    }

    /// The shortest way over the surface, without the last point.
    fn walk(&self, from: u32, to: u32) -> Vec<u32> {
        let end = self.mesh.verts[to as usize];
        let at = |i: u32| self.mesh.verts[i as usize];
        // Micrometres, as whole numbers can be put in order.
        let left = |i: u32| (at(i).distance(end) * 1e3) as u64;
        let mut best = vec![(u64::MAX, u32::MAX); self.mesh.verts.len()];
        best[from as usize] = (0, from);
        let mut open = BinaryHeap::from([Reverse((left(from), 0, from))]);
        while let Some(Reverse((_, far, i))) = open.pop() {
            if i == to {
                break;
            }
            if best[i as usize].0 < far {
                continue;
            }
            for &n in self.next.of(i as usize) {
                let far = far + (at(i).distance(at(n)) * 1e3) as u64 + 1;
                if far < best[n as usize].0 {
                    best[n as usize] = (far, i);
                    open.push(Reverse((far + left(n), far, n)));
                }
            }
        }
        let mut way = Vec::new();
        let mut i = to;
        while i != from {
            // The two may be on parts that don't touch.
            i = best[i as usize].1;
            if i == u32::MAX {
                return vec![from];
            }
            way.push(i);
        }
        way.reverse();
        way
    }

    /// The line over the surface from point to point, and back to the first
    /// one if `closed`. It goes through the points themselves.
    pub fn trace(&self, clicks: &[DVec3], closed: bool) -> Loop {
        let stops: Vec<u32> = clicks.iter().map(|p| self.nearest(*p)).collect();
        let mut line = Loop::default();
        let n = clicks.len();
        for i in 0..if closed { n } else { n.saturating_sub(1) } {
            let j = (i + 1) % n;
            let mut way = self.walk(stops[i], stops[j]);
            way.push(stops[j]);
            let mut points: Vec<DVec3> =
                way.iter().map(|&i| self.mesh.verts[i as usize]).collect();
            let mut out: Vec<DVec3> = way.iter().map(|&i| self.normals[i as usize]).collect();
            points[0] = clicks[i];
            match points.len() {
                1 => {
                    points.push(clicks[j]);
                    out.push(out[0]);
                }
                len => points[len - 1] = clicks[j],
            }
            self.tighten(&mut points, &mut out);
            points.pop();
            out.pop();
            line.points.extend(points);
            line.out.extend(out);
        }
        if !closed && let Some(last) = clicks.last() {
            line.points.push(*last);
            line.out.push(self.normals[stops[n - 1] as usize]);
        }
        line
    }

    /// Pulls a line that zigzags from corner to corner of the mesh taut
    /// between its ends, keeping it on the surface.
    fn tighten(&self, points: &mut [DVec3], out: &mut [DVec3]) {
        let n = points.len();
        if n < 3 {
            return;
        }
        let rounds = (n * n / 4).clamp(6, 60);
        for _ in 0..rounds {
            for i in 1..n - 1 {
                let p = (points[i - 1] + points[i + 1]) / 2.0;
                let way = (out[i - 1] + out[i] + out[i + 1]).normalize_or(out[i]);
                // Not farther than the move itself, or it could land on
                // another part of the model.
                let reach = way * (p.distance(points[i]) * 1.5 + 0.05);
                let hit = self
                    .surface
                    .hit(p + reach, p - reach)
                    .filter(|h| h.normal.dot(way) > 0.2);
                if let Some(hit) = hit {
                    (points[i], out[i]) = (hit.point, way);
                }
            }
        }
    }
}
