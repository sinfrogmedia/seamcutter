//! Outlines on the surface: lines that follow the creases of the shape from
//! point to point, and what is inside them.

use super::{Canvas, NONE};
use glam::DVec3;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// Bends below this are the grain of a surface, not a crease to follow.
const GRAIN: f32 = 0.12;
/// Where it bends less than this, lines are straight.
const CALM: f32 = 0.2;

/// The best ways from one triangle to others, found out as they are needed.
pub struct Wire {
    start: u32,
    snap: bool,
    far: Vec<f32>,
    /// Which side of each triangle leads back.
    back: Vec<u8>,
    open: BinaryHeap<Reverse<(u32, u32)>>,
    /// Everything up to this far is known.
    known: f32,
}

impl Wire {
    pub fn start(&self) -> usize {
        self.start as usize
    }

    /// Whether all there is to reach has been reached.
    pub fn is_done(&self) -> bool {
        self.open.is_empty()
    }

    pub fn snaps(&self) -> bool {
        self.snap
    }
}

impl Canvas {
    /// Begins looking for ways, which follow creases if they are to `snap`.
    pub fn wire(&self, start: usize, snap: bool) -> Wire {
        let mut far = vec![f32::INFINITY; self.next.len()];
        far[start] = 0.0;
        let open = BinaryHeap::from([Reverse((0, start as u32))]);
        Wire { start: start as u32, snap, far, back: vec![0; self.next.len()], open, known: -1.0 }
    }

    /// The triangles on the way to another one, or nothing if it takes more
    /// than so many steps to find out, or if there is none.
    pub fn way(&self, wire: &mut Wire, to: usize, mut steps: usize) -> Option<Vec<u32>> {
        // A crease is a short cut, the sharper the better, but not worth a
        // long detour.
        let ease = |t: usize| {
            let bend = if wire.snap { (self.bend[t] - GRAIN).max(0.0) } else { 0.0 };
            1.0 / (1.0 + 7.0 * bend)
        };
        while wire.far[to] > wire.known {
            let Reverse((far, t)) = wire.open.pop()?;
            let (far, t) = (f32::from_bits(far), t as usize);
            if far > wire.far[t] {
                continue;
            }
            wire.known = far;
            for n in self.next[t].into_iter().filter(|&n| n != NONE).map(|n| n as usize) {
                let new = far + self.middle[t].distance(self.middle[n]) * (ease(t) + ease(n)) / 2.0;
                if new < wire.far[n] {
                    wire.far[n] = new;
                    wire.back[n] = self.side_to(n, t);
                    wire.open.push(Reverse((new.to_bits(), n as u32)));
                }
            }
            steps = steps.checked_sub(1)?;
        }
        let mut way = vec![to as u32];
        while way[way.len() - 1] != wire.start {
            let t = way[way.len() - 1] as usize;
            way.push(self.next[t][wire.back[t] as usize]);
        }
        way.reverse();
        Some(self.straight(way, if wire.snap { CALM } else { f32::INFINITY }))
    }

    fn side_to(&self, from: usize, to: usize) -> u8 {
        self.next[from].iter().position(|&n| n == to as u32).unwrap_or(0) as u8
    }

    /// Ways from triangle to triangle are crooked, so this pulls them straight
    /// where there is no crease that they follow.
    fn straight(&self, way: Vec<u32>, calm: f32) -> Vec<u32> {
        let is_calm = |t: u32| self.bend[t as usize] < calm;
        let mut out = vec![way[0]];
        let mut i = 0;
        while i + 1 < way.len() {
            let run = way[i..].iter().take_while(|&&t| is_calm(t)).count();
            let mut step = run.saturating_sub(1);
            let found = loop {
                if step < 3 {
                    break None;
                }
                let line = self.line(&way[i..=i + step]);
                if let Some(line) = line.filter(|l| l.iter().all(|&t| is_calm(t))) {
                    break Some(line);
                }
                step /= 2;
            };
            match found {
                Some(line) => {
                    out.extend(&line[1..]);
                    i += step;
                }
                None => {
                    // Further along it may work, but not right here.
                    let few = 4.min(way.len() - 1 - i);
                    out.extend(&way[i + 1..=i + few]);
                    i += few;
                }
            }
        }
        out
    }

    /// The triangles in a straight line between both ends of a way.
    fn line(&self, way: &[u32]) -> Option<Vec<u32>> {
        let (first, last) = (way[0], way[way.len() - 1]);
        let [from, to] = [first, last].map(|t| self.middle[t as usize].as_dvec3());
        let corners = |t: u32| self.mesh.tris[t as usize].map(|i| self.mesh.verts[i as usize]);
        let up: DVec3 = way
            .iter()
            .map(|&t| {
                let [a, b, c] = corners(t);
                (b - a).cross(c - a)
            })
            .sum();
        let along = (to - from).normalize_or_zero();
        let across = along.cross(up).try_normalize()?;
        let side = |p: DVec3| (p - from).dot(across) >= 0.0;
        // Where it leaves a triangle through each of its sides.
        let exits = |t: u32| {
            let p = corners(t);
            (0..3).filter_map(move |k| {
                let (a, b) = (p[k], p[(k + 1) % 3]);
                let (x, y) = ((a - from).dot(across), (b - from).dot(across));
                (side(a) != side(b)).then(|| (k, a.lerp(b, x / (x - y))))
            })
        };
        let mut k = exits(first).max_by(|a, b| a.1.dot(along).total_cmp(&b.1.dot(along)))?.0;
        let mut line = vec![first];
        while line[line.len() - 1] != last {
            let t = line[line.len() - 1];
            let n = self.next[t as usize][k];
            if n == NONE || line.len() > way.len() * 2 + 8 {
                return None;
            }
            line.push(n);
            let came = self.side_to(n as usize, t as usize) as usize;
            if n != last {
                k = exits(n).find(|e| e.0 != came)?.0;
            }
        }
        Some(line)
    }

    /// Whether nothing is in front of a triangle.
    fn is_seen(&self, tri: usize, eye: DVec3) -> bool {
        let p = self.spot(tri);
        self.hit(eye, p).is_none_or(|h| h.1.distance(eye) > p.distance(eye) - 0.05)
    }

    /// The sharpest place within a distance that can be seen from `eye`, or
    /// this one if all is flat.
    pub fn crease(&self, tri: usize, radius: f64, eye: DVec3) -> usize {
        let at = self.middle[tri];
        let mut seen = HashMap::from([(tri, ())]);
        let (mut list, mut done) = (vec![tri], 0);
        let worth = |t: usize| self.bend[t] * (1.0 - 0.4 * self.middle[t].distance(at) / radius as f32);
        let mut best = (CALM, tri);
        while done < list.len() && list.len() < 60_000 {
            let t = list[done];
            done += 1;
            if worth(t) > best.0 && self.is_seen(t, eye) {
                best = (worth(t), t);
            }
            for n in self.next[t].into_iter().filter(|&n| n != NONE).map(|n| n as usize) {
                let near = self.middle[n].distance(at) < radius as f32;
                if near && seen.insert(n, ()).is_none() {
                    list.push(n);
                }
            }
        }
        best.1
    }

    /// The middle of a triangle.
    pub fn spot(&self, tri: usize) -> DVec3 {
        self.middle[tri].as_dvec3()
    }

    /// A way as an even line, to be shown.
    pub fn drawn(&self, way: &[u32]) -> Vec<DVec3> {
        let mut line: Vec<DVec3> = way.iter().map(|&t| self.spot(t as usize)).collect();
        for _ in 0..6 {
            let before = line.clone();
            for i in 1..line.len().saturating_sub(1) {
                line[i] = (before[i - 1] + before[i] * 2.0 + before[i + 1]) / 4.0;
            }
        }
        let gap = self.size * 0.003;
        let mut out: Vec<DVec3> = Vec::new();
        for (i, p) in line.iter().enumerate() {
            if i + 1 == line.len() || out.last().is_none_or(|q| q.distance(*p) > gap) {
                out.push(*p);
            }
        }
        out
    }

    /// What is inside an outline through some points, along with the line
    /// itself. The inside is the smaller part, or the larger one if `flip` is on.
    pub(super) fn inside(&self, points: &[DVec3], snap: bool, flip: bool) -> Vec<u32> {
        let stops: Option<Vec<usize>> = points.iter().map(|p| self.nearest(*p)).collect();
        let Some(stops) = stops.filter(|s| s.len() > 2) else { return vec![] };
        let next = stops.iter().cycle().skip(1);
        let legs: Vec<(usize, usize)> = stops.iter().copied().zip(next.copied()).collect();
        let ways = crate::around::side_by_side(&legs, |&(from, to)| {
            self.way(&mut self.wire(from, snap), to, usize::MAX)
        });
        let Some(ways) = ways.into_iter().collect::<Option<Vec<_>>>() else { return vec![] };
        // The line is a wall, and each part of the surface beside it is found
        // by spreading out from there.
        let mut part = vec![NONE; self.next.len()];
        let mut wall: Vec<u32> = ways.concat();
        wall.sort_unstable();
        wall.dedup();
        wall.iter().for_each(|&t| part[t as usize] = 0);
        // Where it goes somewhere and back again it only leads to a dead end.
        let mut look = wall.clone();
        while let Some(t) = look.pop() {
            let on = |n: &u32| *n != NONE && part[*n as usize] == 0;
            let beside: Vec<u32> = self.next[t as usize].into_iter().filter(on).collect();
            if on(&t) && beside.len() < 2 {
                part[t as usize] = NONE;
                look.extend(beside);
            }
        }
        wall.retain(|&t| part[t as usize] == 0);
        let mut parts: Vec<(f64, Vec<u32>)> = Vec::new();
        for &w in &wall {
            for start in self.next[w as usize] {
                if start == NONE || part[start as usize] != NONE {
                    continue;
                }
                let number = parts.len() as u32 + 1;
                part[start as usize] = number;
                let (mut list, mut done, mut area) = (vec![start], 0, 0.0);
                while done < list.len() {
                    let t = list[done] as usize;
                    done += 1;
                    area += self.area[t] as f64;
                    for n in self.next[t] {
                        if n != NONE && part[n as usize] == NONE {
                            part[n as usize] = number;
                            list.push(n);
                        }
                    }
                }
                parts.push((area, list));
            }
        }
        let largest = (0..parts.len()).max_by(|&a, &b| parts[a].0.total_cmp(&parts[b].0));
        if parts.len() < 2 {
            return vec![];
        }
        // Gaps in the line itself are no area.
        let around: f64 = parts.iter().map(|p| p.0).sum::<f64>() - parts[largest.unwrap_or(0)].0;
        if around < 0.02 {
            return vec![];
        }
        for (i, (_, list)) in parts.into_iter().enumerate() {
            if (Some(i) == largest) == flip {
                wall.extend(list);
            }
        }
        wall
    }
}
