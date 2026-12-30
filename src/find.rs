//! Finds lines to slice along from a rough idea of what should come off: a
//! click on a part, a few brush strokes, or colors sorted onto two sides.

use crate::apart::Split;
use crate::around::{Film, Loop, Sides, Skin, blur, outlines, side_by_side};
use crate::mesh::Mesh;
use crate::paint::{clean, smooth_normals};
use crate::pick::Picker;
use crate::plug::nearest;
use glam::DVec3;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

/// Millimetres that found lines are evened out over.
const SOFT: f64 = 1.5;
/// Slicing along a border of colors costs this much of what it does elsewhere.
const ON_BORDER: f64 = 0.08;
/// What a square millimetre on the wrong side costs, in millimetres of line.
const WRONG: f64 = 0.04;

/// The surface prepared for finding lines on it.
pub struct Finder {
    mesh: Mesh,
    next: Vec<[usize; 3]>,
    middle: Vec<DVec3>,
    /// The way out of each triangle, as long as its area.
    push: Vec<DVec3>,
    normals: Vec<DVec3>,
    /// What it costs to slice along each side of each triangle.
    cost: Vec<[f64; 3]>,
    picker: Picker,
    volume: f64,
}

/// A narrow place where a part could come off.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    /// A point on the part.
    pub click: DVec3,
    /// From the part towards the rest, square to the seam.
    pub way: DVec3,
    /// How far along `way` the seam is.
    pub at: f64,
    /// Size of the part, in mm³.
    pub volume: f64,
    /// Lower is better.
    pub score: f64,
}

/// One touch of the brush.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dab {
    pub at: DVec3,
    /// Into the model, the way the user looks.
    pub way: DVec3,
    pub radius: f64,
    /// How far through the model it goes; 0 stays on the surface.
    pub deep: f64,
    pub erase: bool,
}

/// A line that was found.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub line: Loop,
    /// How much of what was asked for ends up on the other side, up to 1.
    pub missed: f64,
    /// A color that turned out to be on both sides.
    pub shared: Option<u8>,
}

impl Finder {
    pub fn new(skin: &Skin) -> Self {
        let b = skin.mesh.bounds();
        let size = (b.1 - b.0).max_element();
        // Large flat faces have too few triangles to find a way between them.
        let mut mesh = Mesh::from_solid(&skin.solid.refine_to_length((size / 150.0).max(0.8)));
        let picker = Picker::new(&mesh);
        if !mesh.paint.is_empty() {
            blur(&mut mesh, SOFT);
            clean(&mut mesh, 12.0);
        }
        let next = mesh.neighbours();
        let corners = |t: usize| mesh.tris[t].map(|i| mesh.verts[i as usize]);
        let count = mesh.tris.len();
        let middle: Vec<DVec3> = (0..count).map(|t| corners(t).iter().sum::<DVec3>() / 3.0).collect();
        let push: Vec<DVec3> = (0..count)
            .map(|t| {
                let [a, b, c] = corners(t);
                (b - a).cross(c - a) / 2.0
            })
            .collect();
        let normals = smooth_normals(&mesh);
        let facing: Vec<DVec3> = mesh
            .tris
            .iter()
            .map(|t| t.map(|i| normals[i as usize]).iter().sum::<DVec3>().normalize_or_zero())
            .collect();
        let cost = (0..count)
            .map(|t| {
                let p = corners(t);
                [0, 1, 2].map(|k| {
                    let n = next[t][k];
                    if n == usize::MAX {
                        return 0.0;
                    }
                    let long = p[k].distance(p[(k + 1) % 3]).max(1e-6);
                    let between = middle[n] - middle[t];
                    // Folds are good places to hide a seam.
                    let bend = facing[t].dot(facing[n]).clamp(-1.0, 1.0).acos();
                    let fold = between.dot(facing[t] - facing[n]) > 0.0;
                    let sharp = if fold { bend / between.length().max(0.05) } else { 0.0 };
                    let border = !mesh.paint.is_empty() && mesh.paint[t] != mesh.paint[n];
                    long / (1.0 + 8.0 * sharp) * if border { ON_BORDER } else { 1.0 }
                })
            })
            .collect();
        let volume = mesh.signed_volume();
        Self { next, middle, push, normals, cost, picker, volume, mesh }
    }

    fn triangle_at(&self, p: DVec3) -> usize {
        let far = |t: &usize| self.middle[*t].distance_squared(p);
        (0..self.middle.len()).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(0)
    }

    // ------------------------------------------------------------ parts

    /// Narrow places around the part that was clicked, best first.
    pub fn spots(&self, skin: &Skin, click: DVec3) -> Vec<Spot> {
        const WAYS: usize = 96;
        const TRIED: usize = 12;
        const MOST: usize = 5;
        if self.mesh.tris.is_empty() {
            return vec![];
        }
        let start = self.triangle_at(click);
        let turn = std::f64::consts::PI * (3.0 - 5f64.sqrt());
        let ways: Vec<DVec3> = (0..WAYS)
            .map(|i| {
                let z = 1.0 - (i as f64 + 0.5) / WAYS as f64 * 2.0;
                let (s, c) = (turn * i as f64).sin_cos();
                let r = (1.0 - z * z).sqrt();
                DVec3::new(r * c, r * s, z)
            })
            .collect();
        let find = |way: &DVec3| self.narrow(click, start, *way);
        let mut all: Vec<Spot> = side_by_side(&ways, find).into_iter().flatten().collect();
        all.sort_by(|a, b| a.score.total_cmp(&b.score));
        let mut best: Vec<Spot> = Vec::new();
        for spot in all {
            if best.len() < TRIED && !best.iter().any(|b| self.alike(b, &spot)) {
                best.push(spot);
            }
        }
        // Tilt each to where it is narrowest.
        let mut best = side_by_side(&best, |spot| {
            let mut spot = *spot;
            for lean in [0.25, 0.12, 0.06, 0.03] {
                let u = spot.way.any_orthonormal_vector();
                let v = spot.way.cross(u);
                let around = (0..6).map(|i| {
                    let (s, c) = (i as f64 / 6.0 * std::f64::consts::TAU).sin_cos();
                    (spot.way + (u * c + v * s) * lean).normalize()
                });
                let near = |s: &Spot| (0.75..1.35).contains(&(s.volume / spot.volume));
                let better = around
                    .flat_map(|way| self.narrow(click, start, way))
                    .filter(near)
                    .min_by(|a, b| a.score.total_cmp(&b.score));
                if let Some(better) = better.filter(|b| b.score < spot.score) {
                    spot = better;
                }
            }
            spot
        });
        best.sort_by(|a, b| a.score.total_cmp(&b.score));
        let mut some: Vec<Spot> = Vec::new();
        for spot in best {
            let poor = some.first().is_some_and(|b| spot.score > b.score * 1.6);
            if some.len() < MOST && !poor && !some.iter().any(|o| self.alike(o, &spot)) {
                some.push(spot);
            }
        }
        let good = side_by_side(&some, |s| self.line_at(s, 0.0).is_some_and(|l| parts(skin, &l)));
        some.into_iter().zip(good).filter(|(_, good)| *good).map(|(s, _)| s).collect()
    }

    fn alike(&self, a: &Spot, b: &Spot) -> bool {
        (0.8..1.25).contains(&(a.volume / b.volume)) && a.way.dot(b.way) > 0.3
    }


    /// The narrow places met by a plane that sweeps from the clicked triangle
    /// towards `way`. What it has passed, as far as it hangs together with the
    /// click, is the part; the hole it leaves is the size of the seam.
    fn narrow(&self, click: DVec3, start: usize, way: DVec3) -> Vec<Spot> {
        const STEPS: usize = 400;
        /// A seam this large for its part doesn't look like taking off a part.
        const LARGEST: f64 = 1.1;
        /// How much wider it has to get on both sides, to count as narrow.
        const CLEAR: f64 = 1.06;
        let high = |t: usize| self.middle[t].dot(way);
        let (lo, hi) = (0..self.middle.len())
            .map(high)
            .fold((f64::MAX, f64::MIN), |r, h| (r.0.min(h), r.1.max(h)));
        let step = ((hi - lo) / STEPS as f64).max(1e-9);
        let place = |t: usize| (((high(t) - lo) / step) as usize).min(STEPS - 1);
        let mut waiting: Vec<Vec<u32>> = vec![vec![]; STEPS];
        let mut seen = vec![false; self.middle.len()];
        seen[start] = true;
        let first = place(start);
        waiting[first].push(start as u32);
        let mut left = 1;
        let (mut push, mut moment) = (DVec3::ZERO, 0.0);
        let mut out = Vec::new();
        // The best since it was last clearly worse, and the worst before that.
        let (mut best, mut before): (Option<Spot>, f64) = (None, 0.0);
        for now in first..STEPS {
            while let Some(t) = waiting[now].pop() {
                let t = t as usize;
                left -= 1;
                push += self.push[t];
                moment += self.middle[t].dot(self.push[t]);
                for &n in self.next[t].iter().filter(|&&n| n != usize::MAX) {
                    if !seen[n] {
                        seen[n] = true;
                        left += 1;
                        waiting[place(n).max(now)].push(n as u32);
                    }
                }
            }
            let at = lo + (now + 1) as f64 * step;
            let volume = (moment - at * push.dot(way)) / 3.0;
            if left == 0 || volume > self.volume * 0.55 {
                // The rest has to be there, too.
                if let Some(best) = best.filter(|b| left > 0 && before > b.score * CLEAR) {
                    out.push(best);
                }
                break;
            }
            if volume < (self.volume * 1e-4).max(2.0) {
                continue;
            }
            let score = -push.dot(way) / volume.powf(2.0 / 3.0);
            if score <= 0.0 {
                continue;
            }
            match best {
                Some(b) if score >= b.score => {
                    if score > b.score * CLEAR {
                        if before > b.score * CLEAR {
                            out.push(b);
                        }
                        (best, before) = (None, score);
                    }
                }
                _ => {
                    before = before.max(score);
                    best = Some(Spot { click, way, at, volume, score });
                }
            }
        }
        out.retain(|s| s.score < LARGEST);
        out
    }

    /// The line around the part at a spot, moved `shift` towards the rest.
    pub fn line_at(&self, spot: &Spot, shift: f64) -> Option<Loop> {
        let at = spot.at + shift;
        let high = |v: u32| self.mesh.verts[v as usize].dot(spot.way) - at;
        let below = |v: u32| high(v) < 0.0;
        let start = self.triangle_at(spot.click);
        if !self.mesh.tris[start].iter().any(|v| below(*v)) {
            return None;
        }
        // Everything on the part, and the triangles that the plane crosses.
        let mut on = vec![false; self.mesh.tris.len()];
        on[start] = true;
        let (mut stack, mut crossed) = (vec![start], Vec::new());
        while let Some(t) = stack.pop() {
            let tri = self.mesh.tris[t];
            if tri.iter().any(|v| !below(*v)) {
                crossed.push(t);
            }
            for k in 0..3 {
                let n = self.next[t][k];
                if n != usize::MAX && !on[n] && (below(tri[k]) || below(tri[(k + 1) % 3])) {
                    on[n] = true;
                    stack.push(n);
                }
            }
        }
        let mut used = vec![false; self.mesh.tris.len()];
        let mut lines: Vec<Loop> = Vec::new();
        for start in crossed {
            let (mut t, mut line) = (start, Loop::default());
            while !used[t] {
                used[t] = true;
                let tri = self.mesh.tris[t];
                // Leave over the side that goes up through the plane.
                let up = (0..3).find(|&k| below(tri[k]) && !below(tri[(k + 1) % 3]))?;
                let (a, b) = (tri[up], tri[(up + 1) % 3]);
                let s = high(a) / (high(a) - high(b));
                let [p, q] = [a, b].map(|v| self.mesh.verts[v as usize]);
                line.points.push(p.lerp(q, s));
                let out = self.normals[a as usize].lerp(self.normals[b as usize], s);
                line.out.push(out.normalize_or(DVec3::Z));
                t = self.next[t][up];
                if t == usize::MAX {
                    return None;
                }
            }
            if line.points.len() > 2 {
                lines.push(line);
            }
        }
        only(lines)
    }

    // ------------------------------------------------------------ brush

    pub fn no_marks(&self) -> Vec<bool> {
        vec![false; self.mesh.tris.len()]
    }

    /// How far the model is solid below a point of its surface.
    pub fn depth(&self, at: DVec3, way: DVec3) -> f64 {
        let limit = self.picker.farthest(at) + 1.0;
        self.picker.way_out(at - way * 1e-3, way, limit).unwrap_or(0.0)
    }

    /// Marks what the brush touches.
    pub fn mark(&self, marks: &mut [bool], dab: &Dab) {
        let end = dab.at + dab.way * dab.deep;
        let through = dab.deep > 0.0;
        let touched = |t: usize| {
            let d = self.middle[t] - dab.at;
            if !through {
                return d.length_squared() < dab.radius * dab.radius
                    && self.push[t].dot(dab.way) < 0.0;
            }
            let along = d.dot(dab.way);
            along > -dab.radius
                && along < dab.deep + dab.radius
                && (d - dab.way * along).length_squared() < dab.radius * dab.radius
        };
        let near: Vec<usize> = (0..self.middle.len()).filter(|&t| touched(t)).collect();
        // Only what hangs together with where it goes in or comes out, not
        // another part of the model that happens to be close.
        let mut open: std::collections::HashSet<usize> = near.iter().copied().collect();
        for from in [dab.at, end] {
            let far = |t: &&usize| self.middle[**t].distance_squared(from);
            let Some(&start) = near.iter().min_by(|a, b| far(a).total_cmp(&far(b))) else { return };
            if !open.remove(&start) {
                continue;
            }
            let mut stack = vec![start];
            while let Some(t) = stack.pop() {
                marks[t] = !dab.erase;
                stack.extend(self.next[t].iter().filter(|n| open.remove(n)));
            }
        }
    }

    /// The corners of the marked triangles, raised a little to be seen.
    pub fn shown(&self, marks: &[bool], raise: f64) -> Vec<[f32; 3]> {
        let corner = |v: u32| {
            let v = v as usize;
            (self.mesh.verts[v] + self.normals[v] * raise).as_vec3().to_array()
        };
        let on = (0..marks.len()).filter(|&t| marks[t]);
        on.flat_map(|t| self.mesh.tris[t].map(corner)).collect()
    }

    /// The line around the whole part that the marks are on, if they cover
    /// enough of one. At least the share `most` of them has to be on it.
    pub fn whole_part(&self, skin: &Skin, marks: &[bool], most: f64) -> Option<Found> {
        /// Less than this much of its surface doesn't stand for a part.
        const ENOUGH: f64 = 0.05;
        let on: Vec<usize> = (0..marks.len()).filter(|&t| marks[t]).collect();
        let area = |t: usize| self.push[t].length();
        let all: f64 = on.iter().map(|&t| area(t)).sum();
        let middle = on.iter().map(|&t| self.middle[t] * area(t)).sum::<DVec3>() / all.max(1e-9);
        let far = |t: &&usize| self.middle[**t].distance_squared(middle);
        let mut starts = vec![*on.iter().min_by(|a, b| far(a).total_cmp(&far(b)))?];
        if most < 0.9 {
            // Only one end may be on something that comes off.
            let end = *on.iter().max_by(|a, b| far(a).total_cmp(&far(b)))?;
            let away = |t: &&usize| self.middle[**t].distance_squared(self.middle[end]);
            starts.extend([end, *on.iter().max_by(|a, b| away(a).total_cmp(&away(b)))?]);
        }
        let mut best: Option<(f64, Spot, f64)> = None;
        let found: Vec<(usize, Vec<Spot>)> = std::thread::scope(|s| {
            let look = |t: usize| s.spawn(move || (t, self.spots(skin, self.middle[t])));
            let all: Vec<_> = starts.into_iter().map(look).collect();
            all.into_iter().filter_map(|t| t.join().ok()).collect()
        });
        for (start, spot) in found.into_iter().flat_map(|(t, l)| l.into_iter().map(move |s| (t, s))) {
            let part = self.part(&spot, start);
            let (mut size, mut inside) = (0.0, 0.0);
            for t in (0..part.len()).filter(|&t| part[t]) {
                size += area(t);
                inside += if marks[t] { area(t) } else { 0.0 };
            }
            let (hit, covered) = (inside / all, inside / size.max(1e-9));
            if hit < most || covered < ENOUGH {
                continue;
            }
            // The better it is covered, the likelier it is meant.
            let score = spot.score / covered;
            if best.as_ref().is_none_or(|b| score < b.0) {
                best = Some((score, spot, 1.0 - hit));
            }
        }
        let (_, spot, missed) = best?;
        Some(Found { line: self.line_at(&spot, 0.0)?, missed, shared: None })
    }

    /// The triangles of the part that comes off at a spot.
    fn part(&self, spot: &Spot, start: usize) -> Vec<bool> {
        let mut on = vec![false; self.middle.len()];
        on[start] = true;
        let mut stack = vec![start];
        while let Some(t) = stack.pop() {
            for &n in self.next[t].iter().filter(|&&n| n != usize::MAX) {
                if !on[n] && self.middle[n].dot(spot.way) < spot.at {
                    on[n] = true;
                    stack.push(n);
                }
            }
        }
        on
    }

    /// The best line around what is marked: near its edge, but in a fold or
    /// along a color where there is one within `reach`.
    pub fn around_marks(&self, marks: &[bool], reach: f64) -> Result<Found, String> {
        if !marks.contains(&true) {
            return Err("Brush over the part that should come off.".into());
        }
        let edge = |t: usize| {
            self.next[t].iter().any(|&n| n != usize::MAX && marks[n] != marks[t])
        };
        let edges: Vec<usize> = (0..marks.len()).filter(|&t| edge(t)).collect();
        if edges.is_empty() {
            return Err("Everything is brushed. Leave out what should stay.".into());
        }
        let far = self.distances(&edges, reach);
        // Something has to be left in the middle of a narrow stroke.
        let inside =
            (0..marks.len()).filter(|&t| marks[t]).map(|t| far[t].min(reach)).fold(0.0, f64::max);
        let inner = reach.min(inside * 0.6);
        let bound = |t: usize| if marks[t] { inner } else { reach };
        let side: Vec<Side> = (0..marks.len())
            .map(|t| match (far[t] < bound(t), marks[t]) {
                (true, _) => Side::Either,
                (_, true) => Side::Sure(true),
                (_, false) => Side::Sure(false),
            })
            .collect();
        // It keeps to the edge that was brushed unless there is a reason.
        let pull = |t: usize| 1.0 + (far[t] / bound(t).max(1e-9)).powi(2) * 1.5;
        let labels = self.divide(&side, |t, k| self.cost[t][k] * pull(t));
        self.outline(labels, marks.iter().map(|m| Some(*m)))
    }

    /// How far each triangle is from the nearest of `from`, over the surface,
    /// up to about `limit`; beyond that it is infinite.
    fn distances(&self, from: &[usize], limit: f64) -> Vec<f64> {
        let mut far = vec![f64::INFINITY; self.middle.len()];
        let mut open = BinaryHeap::new();
        for &t in from {
            far[t] = 0.0;
            open.push(Reverse((0u64, t)));
        }
        while let Some(Reverse((d, t))) = open.pop() {
            if d as f64 / 1e6 > far[t] + 1e-5 {
                continue;
            }
            for &n in self.next[t].iter().filter(|&&n| n != usize::MAX) {
                let to = far[t] + self.middle[t].distance(self.middle[n]);
                if to < far[n] && to <= limit * 1.2 {
                    far[n] = to;
                    open.push(Reverse(((to * 1e6) as u64, n)));
                }
            }
        }
        far
    }

    // ------------------------------------------------------------ colors

    /// The best line that puts each color on the side it is sent to. Colors
    /// that aren't listed go wherever that makes the seam shortest.
    /// `known` are borders that are worth a try. If it can't be done, one of
    /// the listed colors may be on both sides.
    pub fn between_colors(
        &self,
        skin: &Skin,
        known: &[Trial],
        sides: &[(u8, bool)],
    ) -> Result<Found, String> {
        /// More than this on the wrong side isn't what was asked for.
        const TOO_MUCH: f64 = 0.35;
        /// A single smooth seam is nicer, unless it misses this much more.
        const BETTER: f64 = 0.03;
        let good = |sides: &[(u8, bool)]| {
            let made = self.try_colors(sides).map(|found| Trial::new(skin, found.line));
            let own = match &made {
                Ok(own) => own.as_ref(),
                Err(why) if known.is_empty() => return Err(why.clone()),
                Err(_) => None,
            };
            // A small seam for what comes off is what one would choose.
            known
                .iter()
                .chain(own)
                .map(|t| (t, t.missed(sides)))
                .filter(|(_, missed)| *missed < TOO_MUCH)
                .min_by(|(a, m), (b, n)| {
                    (a.score * (1.0 + m * 10.0)).total_cmp(&(b.score * (1.0 + n * 10.0)))
                })
                .map(|(t, missed)| Found { line: t.line.clone(), missed, shared: None })
                .ok_or_else(|| {
                    "One seam can't sort the colors like that. Leave those that are on both \
                     pieces on \"Either\"."
                        .to_owned()
                })
        };
        let first = good(sides);
        // Where no single seam does it, several at once along the paint may.
        let split = Split::new(&self.mesh, &self.next, sides).ok().filter(|split| {
            split.missed < first.as_ref().map_or(TOO_MUCH, |f| f.missed - BETTER)
        });
        if let Some(split) = split
            && let Some(line) = split.line(&self.mesh, &self.next, &self.normals)
        {
            let line = Loop { colors: sides.to_vec(), ..line };
            return Ok(Found { line, missed: split.missed, shared: None });
        }
        if first.is_ok() || sides.len() < 3 {
            return first;
        }
        let open: Vec<usize> = (0..sides.len()).collect();
        let others = side_by_side(&open, |&i| {
            let mut fewer = sides.to_vec();
            let shared = Some(fewer.remove(i).0);
            good(&fewer).map(|found| Found { shared, ..found })
        });
        let best = others.into_iter().flatten().min_by(|a, b| a.missed.total_cmp(&b.missed));
        best.map_or(first, Ok)
    }

    fn try_colors(&self, sides: &[(u8, bool)]) -> Result<Found, String> {
        let wanted = |t: usize| {
            let paint = self.mesh.paint.get(t).copied().unwrap_or(0);
            sides.iter().find(|s| s.0 == paint).map(|s| s.1)
        };
        let want: Vec<Option<bool>> = (0..self.middle.len()).map(wanted).collect();
        if !want.contains(&Some(true)) || !want.contains(&Some(false)) {
            return Err("Send at least one color to each piece.".into());
        }
        // First with patches of triangles, then more exactly near the line.
        let total: f64 = self.push.iter().map(|p| p.length()).sum();
        let (patch, count) = self.patches(total / 12000.0);
        let mut weights = vec![[0.0; 2]; count];
        let mut links: Vec<(u32, u32, f64)> = Vec::new();
        for t in 0..patch.len() {
            if let Some(side) = want[t] {
                weights[patch[t]][side as usize] += self.push[t].length() * WRONG;
            }
            for k in 0..3 {
                let n = self.next[t][k];
                if n != usize::MAX && patch[n] > patch[t] {
                    links.push((patch[t] as u32, patch[n] as u32, self.cost[t][k]));
                }
            }
        }
        let rough = cheapest(&weights, &links);
        let rough: Vec<bool> = patch.iter().map(|&p| rough[p]).collect();
        let edges: Vec<usize> = (0..rough.len())
            .filter(|&t| self.next[t].iter().any(|&n| n != usize::MAX && rough[n] != rough[t]))
            .collect();
        if edges.is_empty() {
            return Err("One of these colors is too small to slice off.".into());
        }
        let far = self.distances(&edges, (total / 12000.0).sqrt() * 3.0);
        let side: Vec<Side> = (0..rough.len())
            .map(|t| match (far[t].is_finite(), want[t]) {
                (false, _) => Side::Sure(rough[t]),
                (_, Some(side)) => Side::Rather(side),
                _ => Side::Either,
            })
            .collect();
        let labels = self.divide(&side, |t, k| self.cost[t][k]);
        self.outline(labels, want.into_iter())
    }

    /// Patches of one color, about `size` mm² each.
    fn patches(&self, size: f64) -> (Vec<usize>, usize) {
        let mut patch = vec![usize::MAX; self.middle.len()];
        let mut count = 0;
        let paint = |t: usize| self.mesh.paint.get(t).copied().unwrap_or(0);
        for start in 0..patch.len() {
            if patch[start] != usize::MAX {
                continue;
            }
            let (mut open, mut area) = (VecDeque::from([start]), 0.0);
            patch[start] = count;
            while let Some(t) = open.pop_front() {
                area += self.push[t].length();
                if area > size {
                    // The ones still waiting are left for other patches.
                    open.iter().for_each(|&t| patch[t] = usize::MAX);
                    break;
                }
                for &n in self.next[t].iter().filter(|&&n| n != usize::MAX) {
                    if patch[n] == usize::MAX && paint(n) == paint(start) {
                        patch[n] = count;
                        open.push_back(n);
                    }
                }
            }
            count += 1;
        }
        (patch, count)
    }

    // ------------------------------------------------------------ both

    /// The cheapest way to divide the triangles between two sides.
    fn divide(&self, side: &[Side], cost: impl Fn(usize, usize) -> f64) -> Vec<bool> {
        const SURE: f64 = 1e6;
        let mut place = vec![u32::MAX; side.len()];
        let mut open = Vec::new();
        for (t, side) in side.iter().enumerate() {
            if !matches!(side, Side::Sure(_)) {
                place[t] = open.len() as u32;
                open.push(t);
            }
        }
        let mut weights = vec![[0.0; 2]; open.len()];
        let mut links = Vec::new();
        for (i, &t) in open.iter().enumerate() {
            if let Side::Rather(s) = side[t] {
                weights[i][s as usize] += self.push[t].length() * WRONG;
            }
            for k in 0..3 {
                let n = self.next[t][k];
                if n == usize::MAX {
                    continue;
                }
                match side[n] {
                    // Next to one that is settled, slicing between them costs.
                    Side::Sure(s) => weights[i][s as usize] += cost(t, k).min(SURE),
                    _ if n > t => links.push((i as u32, place[n], cost(t, k))),
                    _ => {}
                }
            }
        }
        let found = cheapest(&weights, &links);
        (0..side.len())
            .map(|t| match side[t] {
                Side::Sure(s) => s,
                _ => found[place[t] as usize],
            })
            .collect()
    }

    /// The line around the main area that is set, without its islands and
    /// holes.
    fn outline(
        &self,
        mut on: Vec<bool>,
        want: impl Iterator<Item = Option<bool>>,
    ) -> Result<Found, String> {
        for side in [true, false] {
            let mut seen = vec![false; on.len()];
            let mut best: (f64, Vec<usize>) = (0.0, vec![]);
            for start in 0..on.len() {
                if seen[start] || on[start] != side {
                    continue;
                }
                seen[start] = true;
                let (mut stack, mut list, mut area) = (vec![start], vec![], 0.0);
                while let Some(t) = stack.pop() {
                    area += self.push[t].length();
                    list.push(t);
                    for &n in self.next[t].iter().filter(|&&n| n != usize::MAX) {
                        if !seen[n] && on[n] == side {
                            seen[n] = true;
                            stack.push(n);
                        }
                    }
                }
                if area > best.0 {
                    best = (area, list);
                }
            }
            on.fill(!side);
            best.1.into_iter().for_each(|t| on[t] = side);
        }
        let mut sums = [[0.0; 2]; 2];
        for (t, want) in want.enumerate() {
            if let Some(want) = want {
                sums[want as usize][(want != on[t]) as usize] += self.push[t].length();
            }
        }
        let share = |s: [f64; 2]| s[1] / (s[0] + s[1]).max(1e-9);
        let missed = share(sums[0]).max(share(sums[1]));
        let mut mesh = self.mesh.clone();
        mesh.paint = on.iter().map(|&on| 1 + on as u8).collect();
        let lines = outlines(&mesh, &self.next, &self.normals, 0.0);
        let own = lines.into_iter().filter(|l| l.filament == 2).collect();
        let line = only(own).ok_or(
            "This part is joined to the rest in more than one place, so one seam can't take it off.",
        )?;
        let line = Loop { filament: 0, ..line.smoothed(SOFT) };
        if line.length() < 6.0 {
            return Err("That is too small to slice off.".into());
        }
        Ok(Found { line, missed, shared: None })
    }
}

/// What slicing along a line would do to the colors.
pub struct Trial {
    pub line: Loop,
    /// How much of each color each side gets, in mm².
    areas: [Vec<f64>; 2],
    /// Size of the seam compared with what comes off; lower is better.
    score: f64,
}

impl Trial {
    /// `None` if the model doesn't come apart along the line.
    pub fn new(skin: &Skin, line: Loop) -> Option<Self> {
        let film = Film::new(skin, &line, SOFT);
        let size: f64 =
            film.triangles().iter().map(|[a, b, c]| (*b - *a).cross(*c - *a).length() / 2.0).sum();
        let (areas, volumes) = Sides::new(skin, &film).ok()?.shares();
        let part = volumes[0].min(volumes[1]).max(1e-6);
        Some(Self { line, areas, score: size / part.powf(2.0 / 3.0) })
    }

    /// Tries several lines at once, but not all, as each needs a copy of the
    /// model.
    pub fn all(skin: &Skin, lines: &[Loop]) -> Vec<Self> {
        let some = |some: &[Loop]| side_by_side(some, |l| Self::new(skin, l.clone()));
        lines.chunks(4).flat_map(some).flatten().collect()
    }

    /// The largest share of a side's colors that lands on the other one.
    fn missed(&self, sides: &[(u8, bool)]) -> f64 {
        let share = |swap: bool, above: bool| {
            let sum = |n: usize| -> f64 {
                sides.iter().filter(|s| s.1 == above).map(|s| self.areas[n][s.0 as usize]).sum()
            };
            let (right, wrong) = if swap == above { (sum(0), sum(1)) } else { (sum(1), sum(0)) };
            wrong / (right + wrong).max(1e-9)
        };
        let way = |swap| share(swap, true).max(share(swap, false));
        way(true).min(way(false))
    }
}

/// Whether slicing along the line takes the model apart.
fn parts(skin: &Skin, line: &Loop) -> bool {
    Sides::new(skin, &Film::new(skin, line, SOFT)).is_ok()
}

/// Where a triangle belongs.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Sure(bool),
    Rather(bool),
    Either,
}

/// The longest line, unless there are others that matter.
fn only(mut lines: Vec<Loop>) -> Option<Loop> {
    lines.sort_by(|a, b| b.length().total_cmp(&a.length()));
    let rest: f64 = lines.iter().skip(1).map(Loop::length).sum();
    let first = lines.into_iter().next()?;
    (rest < first.length() * 0.2).then_some(first)
}

/// Divides things into two sides so that the least weight is lost: each thing's
/// weights for the sides it isn't on, and the links between the sides. This is
/// a minimum cut, found with Dinic's method.
fn cheapest(weights: &[[f64; 2]], links: &[(u32, u32, f64)]) -> Vec<bool> {
    let n = weights.len();
    let (from, to) = (n, n + 1);
    let whole = |w: f64| (w * 1e4).round() as i64;
    let mut starts = vec![0u32; n + 3];
    let mut each = |a: usize, b: usize| {
        starts[a + 1] += 1;
        starts[b + 1] += 1;
    };
    let ends: Vec<(usize, usize, i64, i64)> = weights
        .iter()
        .enumerate()
        .flat_map(|(i, w)| [(from, i, whole(w[1]), 0), (i, to, whole(w[0]), 0)])
        .filter(|e| e.2 > 0)
        .chain(links.iter().map(|l| (l.0 as usize, l.1 as usize, whole(l.2) + 1, whole(l.2) + 1)))
        .collect();
    ends.iter().for_each(|e| each(e.0, e.1));
    for i in 0..n + 2 {
        starts[i + 1] += starts[i];
    }
    let mut next = starts.clone();
    // Where each link leads, its place in the other's list, and its room.
    let mut arcs = vec![(0u32, 0u32, 0i64); ends.len() * 2];
    for (a, b, there, back) in ends {
        let (i, j) = (next[a], next[b]);
        arcs[i as usize] = (b as u32, j, there);
        arcs[j as usize] = (a as u32, i, back);
        next[a] += 1;
        next[b] += 1;
    }
    let mut level = vec![0u32; n + 2];
    loop {
        level.fill(u32::MAX);
        level[from] = 0;
        let mut open = VecDeque::from([from]);
        while let Some(v) = open.pop_front() {
            for a in &arcs[starts[v] as usize..starts[v + 1] as usize] {
                if a.2 > 0 && level[a.0 as usize] == u32::MAX {
                    level[a.0 as usize] = level[v] + 1;
                    open.push_back(a.0 as usize);
                }
            }
        }
        if level[to] == u32::MAX {
            return (0..n).map(|i| level[i] != u32::MAX).collect();
        }
        let mut at = starts.clone();
        let mut way: Vec<usize> = Vec::new();
        let mut v = from;
        loop {
            if v == to {
                let least = way.iter().map(|&a| arcs[a].2).min().unwrap();
                let mut keep = way.len();
                for (i, &a) in way.iter().enumerate() {
                    arcs[a].2 -= least;
                    let back = arcs[a].1 as usize;
                    arcs[back].2 += least;
                    if arcs[a].2 == 0 {
                        keep = keep.min(i);
                    }
                }
                // Go on from before the first that is full now.
                v = arcs[arcs[way[keep]].1 as usize].0 as usize;
                way.truncate(keep);
                continue;
            }
            let mut found = false;
            while at[v] < starts[v + 1] {
                let a = &arcs[at[v] as usize];
                if a.2 > 0 && level[a.0 as usize] == level[v] + 1 {
                    found = true;
                    break;
                }
                at[v] += 1;
            }
            if found {
                way.push(at[v] as usize);
                v = arcs[at[v] as usize].0 as usize;
            } else if let Some(a) = way.pop() {
                v = arcs[arcs[a].1 as usize].0 as usize;
                at[v] += 1;
            } else {
                break;
            }
        }
    }
}

// ---------------------------------------------------------------- mirroring

/// An upright plane that a model is the same on both sides of.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mirror {
    /// 0 swaps left and right, 1 front and back.
    pub axis: usize,
    pub at: f64,
}

impl Mirror {
    pub fn point(&self, mut p: DVec3) -> DVec3 {
        p[self.axis] = self.at * 2.0 - p[self.axis];
        p
    }

    pub fn way(&self, mut v: DVec3) -> DVec3 {
        v[self.axis] = -v[self.axis];
        v
    }

    /// The one of `lines` that is where `line` would be on the other side. The
    /// two sides of a model are rarely quite the same, so it may be a bit off.
    pub fn twin<'a>(&self, lines: &'a [Loop], line: &Loop) -> Option<&'a Loop> {
        const SOME: usize = 6;
        let there: Vec<DVec3> = line.points.iter().map(|p| self.point(*p)).collect();
        let length = line.length();
        let off = |a: &[DVec3], b: &[DVec3]| {
            let near = |p: &DVec3| b.iter().map(|q| p.distance(*q)).fold(f64::INFINITY, f64::min);
            let far: Vec<f64> = a.iter().step_by(SOME).map(near).collect();
            far.iter().sum::<f64>() / far.len().max(1) as f64
        };
        lines
            .iter()
            .filter(|l| (0.6..1.6).contains(&(l.length() / length)))
            .map(|l| (l, off(&there, &l.points).max(off(&l.points, &there))))
            .filter(|(_, off)| *off < (length * 0.1).clamp(1.5, 8.0))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(l, _)| l)
    }

    /// Whether what is above `line` is below `twin`, its line on the other side.
    pub fn swaps(&self, line: &Loop, twin: &[DVec3]) -> bool {
        self.way(facing(&line.points)).dot(facing(twin)) < 0.0
    }

    /// The best such plane for each axis, and how far off the two sides are,
    /// compared with the size of the model.
    pub fn find(skin: &Skin) -> [(Self, f64); 2] {
        let (lo, hi) = skin.mesh.bounds();
        let size = (hi - lo).max_element().max(1e-9);
        let count = skin.mesh.tris.len();
        let middle = |t: usize| {
            skin.mesh.tris[t].map(|i| skin.mesh.verts[i as usize]).iter().sum::<DVec3>() / 3.0
        };
        // Weighted by area, or finely detailed spots would count too much.
        let total: f64 = (0..count).map(|t| skin.mesh.area(t)).sum();
        let mut samples = Vec::new();
        let mut passed = 0.0;
        for t in 0..count {
            passed += skin.mesh.area(t);
            while (samples.len() as f64) < passed / total * 240.0 {
                samples.push(middle(t));
            }
        }
        let center = samples.iter().sum::<DVec3>() / samples.len().max(1) as f64;
        [0, 1].map(|axis| {
            let tries = [(lo[axis] + hi[axis]) / 2.0, center[axis]];
            let best = tries.map(|at| {
                let mirror = Self { axis, at };
                let off = side_by_side(&samples, |p| {
                    let p = mirror.point(*p);
                    nearest(&skin.solid, p).map_or(15.0, |(q, _)| q.distance(p))
                });
                (mirror, off.iter().sum::<f64>() / off.len().max(1) as f64 / size)
            });
            if best[1].1 < best[0].1 * 0.8 { best[1] } else { best[0] }
        })
    }
}

/// Which way the film across a closed line faces: up, or else the way that its
/// axis counts.
pub(crate) fn facing(points: &[DVec3]) -> DVec3 {
    let turn: DVec3 =
        points.windows(2).map(|p| (p[0] - points[0]).cross(p[1] - points[0])).sum();
    let main = [turn.z, turn.x, turn.y].into_iter().max_by(|a, b| a.abs().total_cmp(&b.abs()));
    if main.is_some_and(|v| v < 0.0) { -turn } else { turn }
}

/// Puts points onto the surface nearby. Fails with how far off they are, in
/// the middle of them all, if that is more than `reach`.
pub fn onto(solid: &manifold_rust::manifold::Manifold, points: &[DVec3], reach: f64) -> Result<Vec<DVec3>, f64> {
    let found: Vec<(DVec3, f64)> = points
        .iter()
        .map(|p| nearest(solid, *p).map_or((*p, 99.0), |(q, _)| (q, q.distance(*p))))
        .collect();
    let mut far: Vec<f64> = found.iter().map(|f| f.1).collect();
    far.sort_by(f64::total_cmp);
    let usual = far.get(far.len() * 3 / 4).copied().unwrap_or(99.0);
    if usual > reach { Err(usual) } else { Ok(found.into_iter().map(|f| f.0).collect()) }
}
