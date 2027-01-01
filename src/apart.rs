//! Takes a solid apart exactly along its paint, even where the two sides touch
//! in several places, like a skirt that is stuck to the legs here and there.

use crate::around::{
    Film, Ghost, Halves, Join, Loop, Recess, Skin, Whole, into_solid, outlines, pegged, rims, side_by_side,
    straightened,
};
use crate::mesh::Mesh;
use crate::paint::{LARGE, smooth_normals};
use crate::pick::Picker;
use crate::stop;
use glam::{DMat3, DQuat, DVec2, DVec3};
use manifold_rust::cross_section::CrossSection;
use manifold_rust::linalg::{Vec2, Vec3};
use manifold_rust::manifold::Manifold;
use manifold_rust::types::Polygons;
use std::collections::{HashMap, VecDeque};

/// With more seams than this the colors are only mixed up.
const MANY: usize = 80;
/// Spots up to this many mm² are only slips of the brush.
const SPECK: f64 = 1.0;

/// Which triangles go to which side.
pub(crate) struct Split {
    on: Vec<bool>,
    /// Triangles of closed surfaces without a seam, each a list.
    shells: Vec<Vec<usize>>,
    /// The largest share of a side's colors that lands on the other one.
    pub missed: f64,
}

/// The areas within which `same` holds from each triangle to the next.
fn areas(next: &[[usize; 3]], same: impl Fn(usize, usize) -> bool) -> Vec<Vec<usize>> {
    let mut seen = vec![false; next.len()];
    let mut all = Vec::new();
    for start in 0..next.len() {
        if std::mem::replace(&mut seen[start], true) {
            continue;
        }
        let (mut list, mut at) = (vec![start], 0);
        while let Some(&t) = list.get(at) {
            at += 1;
            for &n in next[t].iter().filter(|&&n| n != usize::MAX) {
                if !seen[n] && same(t, n) {
                    seen[n] = true;
                    list.push(n);
                }
            }
        }
        all.push(list);
    }
    all
}

/// Which value is the largest. Each is only worked out once, as that takes a
/// while for the areas of a large model.
fn largest(values: impl Iterator<Item = f64>) -> Option<usize> {
    values.enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

impl Split {
    /// Each side is one area. Colors that aren't listed go with the listed one
    /// that they share the longest border with.
    pub(crate) fn new(
        mesh: &Mesh,
        next: &[[usize; 3]],
        sides: &[(u8, bool)],
    ) -> Result<Self, String> {
        let paint = |t: usize| mesh.paint.get(t).copied().unwrap_or(0);
        let wanted = |t: usize| sides.iter().find(|s| s.0 == paint(t)).map(|s| s.1);
        let edge = |t: usize, k: usize| {
            let [a, b] = [mesh.tris[t][k], mesh.tris[t][(k + 1) % 3]].map(|i| mesh.verts[i as usize]);
            a.distance(b)
        };
        let mut on: Vec<Option<bool>> = (0..next.len()).map(wanted).collect();
        let mut open = areas(next, |a, b| paint(a) == paint(b));
        open.retain(|list| on[list[0]].is_none());
        loop {
            let found: Vec<Option<bool>> = open
                .iter()
                .map(|list| {
                    let mut sums = [0.0; 2];
                    for &t in list {
                        for k in 0..3 {
                            if let Some(&Some(side)) = on.get(next[t][k]) {
                                sums[side as usize] += edge(t, k);
                            }
                        }
                    }
                    (sums[0] + sums[1] > 0.0).then_some(sums[1] > sums[0])
                })
                .collect();
            if found.iter().all(Option::is_none) {
                break;
            }
            for (list, side) in open.iter().zip(&found) {
                list.iter().for_each(|&t| on[t] = *side);
            }
            open.retain(|list| on[list[0]].is_none());
        }
        let on = on.into_iter().map(|s| s == Some(true)).collect();
        Self::of(mesh, next, on, wanted)
    }

    /// Areas of one color each, on the second side of the line, against all the
    /// rest. `owner` tells which of them each triangle is on, or 0.
    fn areas(
        mesh: &Mesh,
        next: &[[usize; 3]],
        owner: &[u8],
    ) -> Result<Self, String> {
        let on: Vec<bool> = owner.iter().map(|o| *o > 0).collect();
        let split = Self::of(mesh, next, on, |t| Some(owner[t] > 0))?;
        if split.missed > 0.1 {
            return Err("Without this area the rest would fall apart. Ctrl+click what should come off \
                        with it, too."
                .into());
        }
        Ok(split)
    }

    /// Makes each side one area, with its islands going to the other one.
    fn of(
        mesh: &Mesh,
        next: &[[usize; 3]],
        mut on: Vec<bool>,
        wanted: impl Fn(usize) -> Option<bool>,
    ) -> Result<Self, String> {
        // The surface with the largest areas of both is the one to divide.
        let size = |list: &[usize]| list.iter().map(|&t| mesh.area(t)).sum::<f64>();
        let mut shells = areas(next, |_, _| true);
        let least = |list: &Vec<usize>| {
            let set: f64 = list.iter().filter(|&&t| on[t]).map(|&t| mesh.area(t)).sum();
            set.min(size(list) - set)
        };
        let main = largest(shells.iter().map(least));
        let main = shells.swap_remove(main.ok_or("There is nothing to slice.")?);
        let mut here = vec![false; on.len()];
        main.iter().for_each(|&t| here[t] = true);
        for side in [false, true] {
            let mut own = areas(next, |a, b| on[a] == on[b]);
            own.retain(|list| here[list[0]] && on[list[0]] == side);
            let best = largest(own.iter().map(|list| size(list)));
            let best = best.ok_or("Send at least one color to each piece.")?;
            own.swap_remove(best);
            own.iter().flatten().for_each(|&t| on[t] = !side);
        }
        let mut sums = [[0.0; 2]; 2];
        for &t in &main {
            if let Some(want) = wanted(t) {
                sums[want as usize][(want != on[t]) as usize] += mesh.area(t);
            }
        }
        let share = |s: [f64; 2]| s[1] / (s[0] + s[1]).max(1e-9);
        Ok(Self { on, shells, missed: share(sums[0]).max(share(sums[1])) })
    }

    /// The seam to show for it: its longest line, with the others along.
    pub(crate) fn line(
        &self,
        mesh: &Mesh,
        next: &[[usize; 3]],
        normals: &[DVec3],
    ) -> Option<Loop> {
        let mut mesh = mesh.clone();
        mesh.paint = self.labels();
        let mut lines = outlines(&mesh, next, normals, 0.0);
        lines.retain(|l| l.filament == 2);
        if lines.is_empty() || lines.len() > MANY {
            return None;
        }
        let mut lines = lines.into_iter().map(|l| {
            let soft = (l.length() / 40.0).min(0.5);
            Loop { filament: 0, ..l.smoothed(soft) }
        });
        let line = lines.next()?;
        Some(Loop { also: lines.collect(), ..line })
    }

    fn labels(&self) -> Vec<u8> {
        let mut paint: Vec<u8> = self.on.iter().map(|&on| 1 + on as u8).collect();
        self.shells.iter().flatten().for_each(|&t| paint[t] = 0);
        paint
    }
}

/// Which of the picked areas each triangle is on, counted from 1. Each is the
/// area of a color that is nearest to a point.
fn owners(mesh: &Mesh, next: &[[usize; 3]], picks: &[(DVec3, u8)]) -> Result<Vec<u8>, String> {
    let paint = |t: usize| mesh.paint.get(t).copied().unwrap_or(0);
    let mut owner = vec![0; next.len()];
    for (i, &(at, color)) in picks.iter().enumerate().take(250) {
        let far = |t: usize| {
            let p = mesh.tris[t].iter().map(|&i| mesh.verts[i as usize]).sum::<DVec3>() / 3.0;
            p.distance_squared(at)
        };
        let start = (0..next.len())
            .filter(|&t| paint(t) == color)
            .min_by(|&a, &b| far(a).total_cmp(&far(b)))
            .ok_or("This color isn't there any more.")?;
        if owner[start] > 0 {
            continue;
        }
        owner[start] = i as u8 + 1;
        let mut open = vec![start];
        while let Some(t) = open.pop() {
            for &n in next[t].iter().filter(|&&n| n != usize::MAX) {
                if owner[n] == 0 && paint(n) == color {
                    owner[n] = i as u8 + 1;
                    open.push(n);
                }
            }
        }
    }
    Ok(owner)
}

/// A point well within each area is on the same area after small changes, too.
fn deepest(mesh: &Mesh, next: &[[usize; 3]], owner: &[u8], picks: &mut [(DVec3, u8)]) {
    let mut waiting: VecDeque<usize> = (0..next.len())
        .filter(|&t| {
            owner[t] > 0 && next[t].iter().any(|&n| n != usize::MAX && owner[n] != owner[t])
        })
        .collect();
    let mut seen: Vec<bool> = owner.iter().map(|o| *o == 0).collect();
    waiting.iter().for_each(|&t| seen[t] = true);
    while let Some(t) = waiting.pop_front() {
        // The last one is the farthest from any edge.
        if let Some(pick) = picks.get_mut(owner[t] as usize - 1) {
            pick.0 = mesh.tris[t].iter().map(|&i| mesh.verts[i as usize]).sum::<DVec3>() / 3.0;
        }
        for &n in next[t].iter().filter(|&&n| n != usize::MAX) {
            if owner[n] == owner[t] && !std::mem::replace(&mut seen[n], true) {
                waiting.push_back(n);
            }
        }
    }
}

/// What comes off when some colored areas were picked.
pub struct Picked {
    /// The seam around them, or why there is none.
    pub line: Result<Loop, String>,
    /// Which of the areas each triangle is on, counted from 1, or 0.
    pub owner: Vec<u8>,
    /// Triangles that weren't picked, but hang on those that were.
    pub along: Vec<bool>,
    /// The parts that come off, each made of areas that touch.
    pub parts: Vec<Part>,
    /// Which part each triangle comes off with, counted from 1, or 0.
    pub part: Vec<u8>,
}

/// Areas that were picked and touch each other.
pub struct Part {
    /// Which of the picks are on it.
    pub picks: Vec<usize>,
    pub lo: DVec3,
    pub hi: DVec3,
    /// How far up everything else goes, but for specks such as eyeballs.
    pub rest_top: f64,
    /// Which of the lines goes around it, once there are any.
    pub line: Option<usize>,
    /// Why it can't come off.
    pub trouble: Option<String>,
}

/// What a triangle is shown as: its color, whether it was picked, and its part.
pub type Shown = (u8, bool, u8);

impl Picked {
    /// Triangles for showing it, sorted by color, by whether they were picked
    /// and by part, and raised a little to be in front of the model.
    pub fn shown(&self, skin: &Skin, raise: f64) -> Vec<(Shown, Vec<[f32; 3]>)> {
        let mesh = &skin.mesh;
        let normals = smooth_normals(mesh);
        let mut all: Vec<(Shown, Vec<[f32; 3]>)> = Vec::new();
        for t in 0..self.owner.len() {
            let own = self.owner[t] > 0;
            if !own && !self.along.get(t).is_some_and(|a| *a) {
                continue;
            }
            let key = (mesh.paint.get(t).copied().unwrap_or(0), own, self.part[t]);
            let i = all.iter().position(|a| a.0 == key).unwrap_or_else(|| {
                all.push((key, vec![]));
                all.len() - 1
            });
            all[i].1.extend(mesh.tris[t].map(|v| {
                (mesh.verts[v as usize] + normals[v as usize] * raise).as_vec3().to_array()
            }));
        }
        all
    }
}

/// Those of `more` that are on other areas than all of `picks`, one for each.
pub fn others(skin: &Skin, picks: &[(DVec3, u8)], more: &[(DVec3, u8)]) -> Vec<(DVec3, u8)> {
    let all = [picks, more].concat();
    let Ok(owner) = owners(&skin.mesh, &skin.mesh.neighbours(), &all) else { return vec![] };
    let mut there = [false; 256];
    owner.iter().for_each(|o| there[*o as usize] = true);
    (picks.len()..all.len().min(250)).filter(|i| there[i + 1]).map(|i| all[i]).collect()
}

/// Works out the seam around areas that were picked, each by a point on it and
/// its color.
pub fn picked(skin: &Skin, picks: &[(DVec3, u8)]) -> Picked {
    let next = skin.mesh.neighbours();
    let owner = match owners(&skin.mesh, &next, picks) {
        Ok(owner) => owner,
        Err(why) => {
            return Picked { line: Err(why), owner: vec![], along: vec![], parts: vec![], part: vec![] };
        }
    };
    // Two clicks may have been on the same one.
    let mut there = [false; 256];
    owner.iter().for_each(|o| there[*o as usize] = true);
    let mut number = [0; 256];
    let (mut kept, mut from) = (Vec::new(), Vec::new());
    for (i, pick) in picks.iter().enumerate().take(250).filter(|(i, _)| there[i + 1]) {
        kept.push(*pick);
        from.push(i);
        number[i + 1] = kept.len() as u8;
    }
    let owner_kept: Vec<u8> = owner.iter().map(|o| number[*o as usize]).collect();
    deepest(&skin.mesh, &next, &owner_kept, &mut kept);
    let (line, mut parts, part) = in_turn(&skin.mesh, &next, &owner_kept, &kept);
    parts.iter_mut().flat_map(|p| &mut p.picks).for_each(|i| *i = from[*i]);
    let along = part.iter().zip(&owner).map(|(part, own)| *part > 0 && *own == 0).collect();
    Picked { line, owner, along, parts, part }
}

/// Lines around the picked areas, those that touch together, in the order that
/// they can come off in. Also tells the parts, and which triangle is on which.
fn in_turn(
    mesh: &Mesh,
    next: &[[usize; 3]],
    owner: &[u8],
    picks: &[(DVec3, u8)],
) -> (Result<Loop, String>, Vec<Part>, Vec<u8>) {
    // Areas that touch get the lowest number among them.
    let mut group: Vec<u8> = (0..=picks.len() as u8).collect();
    for t in (0..next.len()).filter(|&t| owner[t] > 0) {
        for &n in next[t].iter().filter(|&&n| n != usize::MAX && owner[n] > 0) {
            let [a, b] = [group[owner[t] as usize], group[owner[n] as usize]];
            group.iter_mut().filter(|g| **g == a.max(b)).for_each(|g| *g = a.min(b));
        }
    }
    let mut waiting: Vec<u8> = group[1..].to_vec();
    waiting.sort_unstable();
    waiting.dedup();
    let normals = smooth_normals(mesh);
    let mut found = Vec::new();
    let around = |g: u8| {
        let own: Vec<u8> = owner.iter().map(|&o| (group[o as usize] == g && o > 0) as u8).collect();
        let split = Split::areas(mesh, next, &own)?;
        let line = split.line(mesh, next, &normals);
        let line = line.ok_or("This color touches the rest in too many places.")?;
        let mut picks = (1..).zip(picks).filter(|(i, _)| group[*i] == g).map(|(_, p)| *p);
        let (at, filament) = picks.next().ok_or("This color isn't there any more.")?;
        let line = Loop { area: Some(at), filament, more: picks.collect(), ..line };
        // Others that only hang on this one have to come off before.
        let mut sums = [[0.0; 2]; 256];
        for t in 0..owner.len() {
            sums[group[owner[t] as usize] as usize][split.on[t] as usize] += mesh.area(t);
        }
        let first: Vec<u8> =
            waiting.iter().copied().filter(|&o| o != g && sums[o as usize][1] > sums[o as usize][0]).collect();
        Ok::<_, String>((g, first, line, split.on))
    };
    let place = |g: u8| waiting.iter().position(|w| *w == g).unwrap_or(0);
    let mut part: Vec<u8> = owner
        .iter()
        .map(|&o| if o > 0 { place(group[o as usize]) as u8 + 1 } else { 0 })
        .collect();
    let mut parts = Vec::new();
    for (i, &g) in waiting.iter().enumerate() {
        let trouble = match around(g) {
            Ok(one) => {
                // What hangs on it comes off with it.
                let new = part.iter_mut().zip(&one.3).filter(|(part, on)| **part == 0 && **on);
                new.for_each(|(part, _)| *part = i as u8 + 1);
                found.push(one);
                None
            }
            Err(why) => Some(why),
        };
        let picks = (0..picks.len()).filter(|i| group[i + 1] == g).collect();
        let (lo, hi) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
        parts.push(Part { picks, lo, hi, rest_top: f64::NEG_INFINITY, line: None, trouble });
    }
    measure(mesh, &part, &mut parts);
    if let Some(why) = parts.iter().find_map(|p| p.trouble.clone()) {
        return (Err(why), parts, part);
    }
    let mut lines = Vec::new();
    while !found.is_empty() {
        let free = found.iter().position(|f| f.1.iter().all(|o| found.iter().all(|f| f.0 != *o)));
        let (g, _, line, _) = found.remove(free.unwrap_or(0));
        parts[place(g)].line = Some(lines.len());
        lines.push(line);
    }
    let mut lines = lines.into_iter();
    let line = match lines.next() {
        Some(first) => Ok(Loop { apart: lines.collect(), ..first }),
        None => Err("There is nothing to slice.".into()),
    };
    (line, parts, part)
}

/// Finds out where the parts are. `part` tells which one each triangle is on.
fn measure(mesh: &Mesh, part: &[u8], parts: &mut [Part]) {
    /// Slices of the height that the area is added up in.
    const HIGH: usize = 256;
    let (low, high) = mesh.bounds();
    let step = ((high.z - low.z) / HIGH as f64).max(1e-9);
    let mut sums = vec![[0.0; HIGH]; parts.len() + 1];
    for (t, tri) in mesh.tris.iter().enumerate() {
        let n = part.get(t).map_or(0, |n| *n as usize);
        let points = tri.map(|v| mesh.verts[v as usize]);
        if let Some(part) = parts.get_mut(n.wrapping_sub(1)) {
            for p in points {
                (part.lo, part.hi) = (part.lo.min(p), part.hi.max(p));
            }
        }
        let z = points.iter().map(|p| p.z).sum::<f64>() / 3.0;
        sums[n][(((z - low.z) / step) as usize).min(HIGH - 1)] += mesh.area(t);
    }
    for (i, part) in parts.iter_mut().enumerate() {
        let speck = sums[i + 1].iter().sum::<f64>() * 0.04;
        let mut above = 0.0;
        let top = (0..HIGH).rev().find(|&z| {
            above += (0..sums.len()).filter(|n| *n != i + 1).map(|n| sums[n][z]).sum::<f64>();
            above > speck
        });
        part.rest_top = low.z + top.map_or(0.0, |z| (z + 1) as f64 * step);
    }
}

/// The seam around the colored area at a point on the surface.
pub fn area(skin: &Skin, at: DVec3, color: u8) -> Result<Loop, String> {
    picked(skin, &[(at, color)]).line
}

/// The triangle that a ray meets, the middle of it and its color.
pub fn color_at(skin: &Skin, from: DVec3, to: DVec3) -> Option<(usize, DVec3, u8)> {
    let t = skin.picker.hit(from, to)?.tri;
    let middle = skin.mesh.tris[t].iter().map(|&i| skin.mesh.verts[i as usize]).sum::<DVec3>() / 3.0;
    Some((t, middle, *skin.mesh.paint.get(t)?))
}

/// The edge of a part that is set into the rest.
struct Lip<'a> {
    skin: &'a Skin,
    normals: Vec<DVec3>,
    /// The way that the part goes in.
    into: DVec3,
}

impl Lip<'_> {
    /// Moves a ring on the surface, along a `rim`, into the solid. It never gets
    /// wider than the rim, seen the way that the part goes in. Returns for each
    /// point how much of a side it gets, from 0 to 1: that needs space to slide.
    fn sink(&self, ring: &mut [DVec3], rim: &[u32]) -> Vec<f64> {
        /// How thick the edge gets.
        const THICK: f64 = 2.0;
        /// How much narrower it is there at least. So it slides, and leads over to
        /// the body without a ledge.
        const DRAFT: f64 = 0.7;
        let n = ring.len();
        let length: f64 = (0..n).map(|i| ring[i].distance(ring[(i + 1) % n])).sum();
        let draft = (length * 0.02).min(DRAFT);
        let turn: DVec3 = (0..n).map(|i| (ring[i] - ring[0]).cross(ring[(i + 1) % n] - ring[0])).sum();
        let around = self.into * turn.dot(self.into).signum();
        // Away from the part, square to the way in.
        let beside: Vec<DVec3> = (0..n)
            .map(|i| (ring[(i + 2) % n] - ring[(i + n - 2) % n]).cross(around).normalize_or_zero())
            .collect();
        // Straight in, and to the inside as far as it leads there.
        let straight = |i: usize, to: DVec3| {
            let out = to.dot(beside[i]).min(0.0);
            self.into * to.dot(self.into).max(0.0) + beside[i] * out
        };
        let mesh = &self.skin.mesh;
        let mut ways: Vec<DVec3> = ring
            .iter()
            .map(|p| {
                let far = |i: u32| mesh.verts[i as usize].distance_squared(*p);
                let nearest = rim.iter().min_by(|a, b| far(**a).total_cmp(&far(**b)));
                nearest.map_or(DVec3::ZERO, |&i| -self.normals[i as usize])
            })
            .collect();
        let even = |ways: &mut Vec<DVec3>| {
            for _ in 0..12 {
                *ways = (0..n)
                    .map(|i| (ways[(i + n - 1) % n] + ways[i] * 2.0 + ways[(i + 1) % n]) / 4.0)
                    .collect();
            }
        };
        even(&mut ways);
        for (i, (p, way)) in ring.iter().zip(&mut ways).enumerate() {
            // It has to come out again the same way.
            let to = straight(i, way.normalize_or_zero()).normalize_or(self.into);
            let room = self.skin.picker.way_out(*p + to * 0.05, to, THICK * 4.0);
            *way = to * room.map_or(THICK, |r| (r / 3.0).min(THICK));
        }
        even(&mut ways);
        let mut sides = Vec::new();
        for (i, (p, way)) in ring.iter_mut().zip(&ways).enumerate() {
            let way = straight(i, *way);
            let steep = way.normalize_or_zero().dot(self.into);
            sides.push(((steep - 0.3) / 0.5).clamp(0.0, 1.0));
            *p += way - beside[i] * (draft * (way.length() / THICK).min(1.0) + way.dot(beside[i])).max(0.0);
        }
        sides
    }
}

/// Walls off a hole in a surface. `rim` runs around it, and the wall is to its
/// left. Returns new points, and triangles that count on from `first`. With a
/// `Lip` it goes straight into the surface at first, so that neither side ends
/// in a thin edge. With a `gap` there are triangles for a second wall, that is
/// the same but for its edge, which is that much farther in.
#[allow(clippy::type_complexity)]
fn wall(
    mesh: &Mesh,
    rim: &[u32],
    first: u32,
    lip: Option<&Lip>,
    gap: f64,
) -> (Vec<DVec3>, Vec<[u32; 3]>, Option<Vec<[u32; 3]>>) {
    let points: Vec<DVec3> = rim.iter().map(|&v| mesh.verts[v as usize]).collect();
    let n = points.len();
    let line = Loop { out: vec![DVec3::Z; n], points, ..Loop::default() };
    let length = line.length();
    if n < 12 || length < 1.0 {
        let middle = line.points.iter().sum::<DVec3>() / n as f64;
        return (vec![middle], (0..n).map(|i| [rim[i], rim[(i + 1) % n], first]).collect(), None);
    }
    let mut ring = line.smoothed((length / 40.0).min(1.0)).points;
    let sides = lip.map(|lip| lip.sink(&mut ring, rim));
    let rings = Film::inner(&ring);
    let mut film = Mesh { verts: rings.iter().flatten().copied().collect(), ..Film::net(&rings) };
    let around = rings[rings.len() - 1].len();
    // The net up to one of the rings, joined to the rim.
    let joined = |film: &Mesh, count: usize| {
        let ring = first + (1 + (count - 2) * around) as u32;
        let used = (count - 2) * around * 2 + around;
        let mut tris: Vec<[u32; 3]> = film.tris[..used].iter().map(|t| t.map(|v| v + first)).collect();
        // Join the last ring to the rim, taking the next step on whichever is behind.
        let (mut i, mut j, mut passed) = (0, 0, 0.0);
        while i < n || j < around {
            let (a, b) = (rim[i % n], ring + (j % around) as u32);
            let step = line.points[i % n].distance(line.points[(i + 1) % n]);
            if i < n && (j == around || passed + step / 2.0 <= (j as f64 + 0.5) / around as f64 * length) {
                tris.push([a, rim[(i + 1) % n], b]);
                passed += step;
                i += 1;
            } else {
                tris.push([b, a, ring + ((j + 1) % around) as u32]);
                j += 1;
            }
        }
        tris
    };
    let all = rings.len();
    let closest = |r: usize| {
        let far = rings[r].iter().zip(&rings[all - 1]).map(|(a, b)| a.distance(*b));
        far.sum::<f64>() / around as f64
    };
    let inner = lip.is_some().then(|| (all / 2..all).rev().find(|&r| closest(r) >= gap)).flatten();
    let tris = joined(&film, all);
    let inner = inner.zip(sides).map(|(r, sides)| {
        // The same net, but with this ring as its last, moved in where it has to be.
        let start = film.verts.len() as u32;
        let last = (1 + (r - 1) * around) as u32;
        let edge = |i: usize| rings[all - 1][i].lerp(rings[r][i], sides[i]);
        film.verts.extend((0..around).map(edge));
        let moved = |v: u32| if v >= first + last { v - last + start } else { v };
        // Those of the rim are numbered below `first`.
        joined(&film, r + 1).into_iter().map(|t| t.map(moved)).collect()
    });
    (film.verts, tris, inner)
}

/// The outlines of the cells that are set, evened out, in steps of `step`.
fn outlines_of(cells: &[bool], wide: usize, step: f64, from: DVec2) -> Polygons {
    let high = cells.len() / wide;
    let on = |x: isize, y: isize| {
        x >= 0 && y >= 0 && x < wide as isize && y < high as isize
            && cells[y as usize * wide + x as usize]
    };
    // Steps along the edges of cells, with what is set to the left.
    let mut steps: HashMap<(isize, isize), Vec<(isize, isize)>> = HashMap::new();
    for y in 0..high as isize {
        for x in 0..wide as isize {
            if !on(x, y) {
                continue;
            }
            let sides = [
                ((x, y - 1), (x, y), (x + 1, y)),
                ((x + 1, y), (x + 1, y), (x + 1, y + 1)),
                ((x, y + 1), (x + 1, y + 1), (x, y + 1)),
                ((x - 1, y), (x, y + 1), (x, y)),
            ];
            for (beside, a, b) in sides {
                if !on(beside.0, beside.1) {
                    steps.entry(a).or_default().push(b);
                }
            }
        }
    }
    let mut rings = Polygons::new();
    let mut starts: Vec<(isize, isize)> = steps.keys().copied().collect();
    starts.sort_unstable();
    for start in starts {
        while let Some(mut at) = steps.get_mut(&start).and_then(Vec::pop) {
            let mut ring = vec![start];
            while at != start {
                ring.push(at);
                match steps.get_mut(&at).and_then(Vec::pop) {
                    Some(next) => at = next,
                    None => break,
                }
            }
            if ring.len() < 24 {
                continue;
            }
            let mut ring: Vec<DVec2> =
                ring.iter().map(|p| from + DVec2::new(p.0 as f64, p.1 as f64) * step).collect();
            for _ in 0..12 {
                let n = ring.len();
                ring = (0..n)
                    .map(|i| (ring[(i + n - 1) % n] + ring[i] * 2.0 + ring[(i + 1) % n]) / 4.0)
                    .collect();
            }
            rings.push(ring.iter().map(|p| Vec2::new(p.x, p.y)).collect());
        }
    }
    rings
}

/// Colors that don't belong on a piece take the one beside them.
fn only_colors(mesh: &mut Mesh, next: &[[usize; 3]], fine: &[bool; 256], lining: u8) {
    mesh.paint.resize(mesh.tris.len(), 0);
    mesh.paint.iter_mut().filter(|n| **n == 0).for_each(|n| *n = lining);
    if mesh.paint.iter().all(|&n| fine[n as usize]) {
        return;
    }
    let mut open: VecDeque<usize> =
        (0..next.len()).filter(|&t| fine[mesh.paint[t] as usize]).collect();
    while let Some(t) = open.pop_front() {
        for &n in next[t].iter().filter(|&&n| n != usize::MAX) {
            if !fine[mesh.paint[n] as usize] {
                mesh.paint[n] = mesh.paint[t];
                open.push_back(n);
            }
        }
    }
}

/// The triangles of a mesh without the crumbs that are left where outline and
/// paint are not quite the same, if there are any. An error if it is in several
/// parts. Works on the triangles, as making solids of all parts is slow.
fn crumbless(mesh: &Mesh, next: &[[usize; 3]]) -> Result<Option<Vec<usize>>, ()> {
    const CRUMBS: f64 = 5.0;
    let mut shells = areas(next, |_, _| true);
    if shells.len() == 1 {
        return Ok(None);
    }
    let base = mesh.verts.first().copied().unwrap_or_default();
    let volume = |list: &Vec<usize>| {
        let one = |&t: &usize| {
            let [a, b, c] = mesh.tris[t].map(|i| mesh.verts[i as usize] - base);
            a.dot(b.cross(c)) / 6.0
        };
        list.iter().map(one).sum::<f64>()
    };
    let sizes: Vec<f64> = shells.iter().map(volume).collect();
    let main = (0..shells.len()).max_by(|&a, &b| sizes[a].total_cmp(&sizes[b])).ok_or(())?;
    let others = sizes.iter().enumerate().filter(|(i, v)| *i != main && **v > 0.0);
    if sizes[main] <= 0.0 || others.map(|(_, v)| v).sum::<f64>() >= CRUMBS {
        return Err(());
    }
    // Hollows stay if they are within it.
    let hollows: Vec<usize> = (0..shells.len()).filter(|&i| sizes[i] < 0.0).collect();
    let mut kept = std::mem::take(&mut shells[main]);
    if !hollows.is_empty() {
        let body = Picker::new(&mesh.only(&kept));
        let way = DVec3::new(0.0123, 0.0271, 1.0).normalize();
        let (lo, hi) = mesh.bounds();
        for i in hollows {
            let p = mesh.verts[mesh.tris[shells[i][0]][0] as usize];
            if body.first(p, way, (hi - lo).length() * 2.0).is_some_and(|h| h.2) {
                kept.append(&mut shells[i]);
            }
        }
    }
    kept.sort_unstable();
    Ok(Some(kept))
}

/// A solid as a cut left it, with only the colors that belong on it and without
/// crumbs. `None` if it is in several parts.
fn finished(solid: Manifold, fine: &[bool; 256], lining: u8) -> Option<Manifold> {
    let mut mesh = Mesh::from_solid(&solid);
    drop(solid);
    let mut next = mesh.neighbours();
    if let Some(kept) = crumbless(&mesh, &next).ok()? {
        mesh = mesh.only(&kept);
        next = mesh.neighbours();
    }
    only_colors(&mut mesh, &next, fine, lining);
    let solid = into_solid(mesh);
    // Joining its corners again can set more crumbs free.
    let mesh = Mesh::from_solid(&solid);
    Some(match crumbless(&mesh, &mesh.neighbours()).ok()? {
        Some(kept) => into_solid(mesh.only(&kept)),
        None => solid,
    })
}

/// What is seen along a line through both pieces: whether the other piece comes
/// first, whether there can't be a block behind, and otherwise how far the wall
/// between them is and where the solid ends.
type Cell = (bool, bool, Option<(f64, f64)>);

/// From where to where a line is within the solid. It starts outside, at `at`.
fn spans(skin: &Skin, start: DVec3, way: DVec3, at: f64) -> Vec<(f64, f64)> {
    let mut found = Vec::new();
    let mut far = 0.0;
    while let Some((_, step, _)) = skin.picker.first(start + way * far, way, skin.tall * 3.0) {
        let enter = far + step + 1e-3;
        let Some(end) = skin.picker.way_out(start + way * enter, way, skin.tall * 3.0) else { break };
        found.push((at + enter, at + enter + end));
        far = enter + end + 1e-3;
    }
    found
}

/// How many cells it is from each to the nearest one that is 0.
fn distances(far: &mut [f64], wide: usize) {
    const ASLANT: f64 = std::f64::consts::SQRT_2;
    let near = |far: &mut [f64], i: usize, dx: isize, dy: isize, cost: f64| {
        let (x, y) = ((i % wide) as isize + dx, (i / wide) as isize + dy);
        if x >= 0 && y >= 0 && x < wide as isize && y < (far.len() / wide) as isize {
            far[i] = far[i].min(far[y as usize * wide + x as usize] + cost);
        }
    };
    let steps = [(-1, 0, 1.0), (0, -1, 1.0), (-1, -1, ASLANT), (1, -1, ASLANT)];
    for i in 0..far.len() {
        steps.iter().for_each(|&(x, y, cost)| near(far, i, x, y, cost));
    }
    for i in (0..far.len()).rev() {
        steps.iter().for_each(|&(x, y, cost)| near(far, i, -x, -y, cost));
    }
}

/// A shape without notches and corners that fits into another one.
fn rounded(part: &CrossSection) -> CrossSection {
    const RAYS: usize = 120;
    /// Corners are rounded over this many rays to both sides.
    const SOFT: usize = 3;
    let rings: Vec<Vec<DVec2>> = part
        .to_polygons()
        .iter()
        .map(|r| r.iter().map(|p| DVec2::new(p.x, p.y)).collect())
        .collect();
    let (mut sum, mut area) = (DVec2::ZERO, 0.0);
    for ring in &rings {
        for (i, a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            sum += (*a + b) * a.perp_dot(b) / 6.0;
            area += a.perp_dot(b) / 2.0;
        }
    }
    let middle = sum / area;
    let mut hits = 0;
    let far: Vec<f64> = (0..RAYS)
        .map(|i| {
            let way = DVec2::from_angle(std::f64::consts::TAU * i as f64 / RAYS as f64);
            let mut nearest = f64::MAX;
            for ring in &rings {
                for (k, a) in ring.iter().enumerate() {
                    let (a, b) = (*a - middle, ring[(k + 1) % ring.len()] - middle);
                    let (s, t) = (way.perp_dot(a), way.perp_dot(b));
                    if (s < 0.0) != (t < 0.0) {
                        let far = way.dot(a.lerp(b, s / (s - t)));
                        if far > 0.0 {
                            hits += (i == 0) as usize;
                            nearest = nearest.min(far);
                        }
                    }
                }
            }
            nearest
        })
        .collect();
    let near = |list: &[f64], i: usize| -> Vec<f64> {
        (0..=SOFT * 2).map(|k| list[(i + RAYS + k - SOFT) % RAYS]).collect()
    };
    let least: Vec<f64> =
        (0..RAYS).map(|i| near(&far, i).into_iter().fold(f64::MAX, f64::min)).collect();
    let ring: Vec<Vec2> = (0..RAYS)
        .map(|i| {
            let list = near(&least, i);
            let p = middle
                + DVec2::from_angle(std::f64::consts::TAU * i as f64 / RAYS as f64)
                    * (list.iter().sum::<f64>() / list.len() as f64);
            Vec2::new(p.x, p.y)
        })
        .collect();
    let shape = CrossSection::new(vec![ring]);
    // Long and bent shapes only lose what is narrow.
    if hits % 2 == 0 || shape.area() < area * 0.5 {
        let soft = (area.sqrt() * 0.1).clamp(0.3, 2.0);
        return part.offset_with_params(-soft, 1, 2.0, 48).offset_with_params(soft, 1, 2.0, 48);
    }
    shape.intersection(part)
}

/// A point of an outline that gets smaller by `less` to all sides.
fn slimmer(p: DVec2, middle: DVec2, half: DVec2, less: f64) -> DVec2 {
    middle + (p - middle) * (1.0 - less / half).max(DVec2::splat(0.4))
}

/// Where the body of a recess goes. Seen along `into`, in cells.
struct Plan {
    cells: Vec<Cell>,
    wide: usize,
    from: DVec2,
    size: DVec2,
    step: f64,
    turn: DQuat,
    into: DVec3,
    /// The whole model from front to end.
    ends: (f64, f64),
    /// Where the body begins, how far the seam goes, and where its flat end is.
    low: f64,
    seam: f64,
    back: f64,
    /// Less than what was asked for.
    short: bool,
    /// There is no room for a body worth having.
    flat: bool,
    /// How much narrower it gets on its way, or `None` for straight sides.
    taper: Option<f64>,
}

impl Plan {
    /// `corners` are those of the piece that gets the body, `film` is the wall
    /// between it and the rest, and `looks` tells whose surface is seen first.
    /// A part that was `picked` ends flat, beyond all of the seam.
    #[allow(clippy::too_many_arguments)]
    fn new<'a>(
        skin: &Skin,
        corners: impl Iterator<Item = &'a DVec3>,
        film: &Mesh,
        into: DVec3,
        r: &Recess,
        picked: bool,
        step: f64,
        looks: impl Fn(DVec3, DVec3) -> Option<(bool, f64)> + Sync,
    ) -> Result<Self, String> {
    /// A body that is less than this deep holds nothing.
    const LEAST: f64 = 0.4;
    /// The least that is left behind the pocket.
    const WALL: f64 = 2.0;
    // The same at its sides. A picked part's body reaches out as far as it can.
    let side = if picked { 0.8 } else { 1.2 };
    let into = into.normalize_or(DVec3::Z);
    let into = straightened(into, if picked { 0.6 } else { 0.7 });
    let turn = DQuat::from_rotation_arc(DVec3::Z, into);
    let local = |p: DVec3| turn.inverse() * p;
    let (mut lo, mut hi) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
    for v in &skin.mesh.verts {
        (lo, hi) = (lo.min(local(*v)), hi.max(local(*v)));
    }
    let (mut from, mut to) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
    for v in corners {
        (from, to) = (from.min(local(*v)), to.max(local(*v)));
    }
    let deepest = to.z;
    let from = from.truncate() - 2.0;
    let size = ((to.truncate() + 2.0 - from) / step).ceil();
    let (wide, high) = (size.x as usize, size.y as usize);
    let behind = Picker::new(film);
    // For each cell: whether the rest is seen first, whether it is in the way
    // later on, and where the film and the far side are.
    let rows: Vec<usize> = (0..high).collect();
    let mut cells: Vec<Cell> = side_by_side(&rows, |&y| {
        (0..wide)
            .map(|x| {
                let p = from + (DVec2::new(x as f64, y as f64) + 0.5) * step;
                let start = turn * p.extend(lo.z - 1.0);
                let Some((own, far)) = looks(start, into) else { return (false, false, None) };
                let wall = behind.first(start, into, skin.tall * 3.0).map(|h| h.1);
                let leaves = |far: f64| {
                    let end = skin.picker.way_out(start + into * (far + 1e-3), into, skin.tall * 3.0);
                    end.map_or(far, |e| far + 1e-3 + e)
                };
                let mut end = leaves(far);
                // Air within the piece, as between chin and chest, is no matter.
                while let Some(wall) = wall
                    && own
                    && end < wall
                    && let Some((true, more)) = looks(start + into * (end + 1e-3), into)
                {
                    end = leaves(end + 1e-3 + more);
                }
                match wall {
                    // Beyond the piece it can't cover any of it.
                    _ if !own => {
                        // It only covers what is there: not the foot beside it.
                        let mut covers = wall.is_some();
                        while !covers
                            && let Some((own, more)) = looks(start + into * (end + 1e-3), into)
                        {
                            covers = own;
                            end = leaves(end + 1e-3 + more);
                        }
                        (covers && far + lo.z - 1.0 < deepest, true, None)
                    }
                    // Beside the wall, as where a shoe is wider than the ankle: what
                    // comes behind stays with the rest.
                    None => (false, true, None),
                    // There is air before the film.
                    Some(wall) if end < wall => (false, true, None),
                    Some(wall) => (false, false, Some((wall + lo.z - 1.0, end + lo.z - 1.0))),
                }
            })
            .collect::<Vec<_>>()
    })
    .into_iter()
    .flatten()
    .collect();
    let walls: Vec<(f64, f64)> = cells.iter().filter_map(|c| c.2).collect();
    if walls.is_empty() {
        return Err("There is no way to slide this piece in. Use glue or pegs.".into());
    }
    let middle = walls.iter().map(|w| w.0).sum::<f64>() / walls.len() as f64;
    let seam = walls.iter().map(|w| w.0).fold(f64::MIN, f64::max);
    let wanted = if picked { seam } else { middle } + r.depth;
    let mut back = wanted;
    let shallow = |w: &(f64, f64), back: f64| w.0 < back && w.1 < back + WALL;
    let shorten = |mut back: f64, few: f64| {
        while back > middle
            && walls.iter().filter(|w| shallow(w, back)).count() as f64 > walls.len() as f64 * few
        {
            back -= 0.25;
        }
        back
    };
    if picked {
        // It may be a bit slimmer instead of shorter, but not go around
        // something hollow.
        back = shorten(back, 0.15);
        let on = |c: &Cell| c.2.is_some_and(|w| !shallow(&w, back));
        let on: Vec<bool> = cells.iter().map(on).collect();
        let parts = CrossSection::new(outlines_of(&on, wide, step, from)).decompose();
        if parts.iter().any(|p| p.to_polygons().len() > 1) {
            back = shorten(back, 0.01);
        }
    } else {
        back = shorten(back, 0.01);
    }
    if picked {
        for c in &mut cells {
            c.1 |= c.2.is_some_and(|w| shallow(&w, back));
        }
    }
    // The pocket needs a wall at its sides, too.
    let levels: Vec<f64> = (0..40).map(|i| back - 0.1 - i as f64).collect();
    let inside: Vec<Vec<(f64, f64)>> = side_by_side(&rows, |&y| {
        (0..wide)
            .map(|x| {
                let p = from + (DVec2::new(x as f64, y as f64) + 0.5) * step;
                spans(skin, turn * p.extend(lo.z - 1.0), into, lo.z - 1.0)
            })
            .collect::<Vec<_>>()
    })
    .into_iter()
    .flatten()
    .collect();
    let edges = side_by_side(&levels, |&z| {
        let mut far: Vec<f64> = inside
            .iter()
            .map(|s| if s.iter().any(|s| s.0 < z && z < s.1) { f64::INFINITY } else { 0.0 })
            .collect();
        distances(&mut far, wide);
        let deep = |c: &Cell| c.2.is_some_and(|w| z > w.0 + 0.3);
        far.iter().zip(&cells).map(|(far, c)| deep(c) && far * step < side).collect::<Vec<_>>()
    });
    for edge in edges {
        cells.iter_mut().zip(edge).for_each(|(c, edge)| c.1 |= edge);
    }
    let body = cells.iter().filter(|c| !c.1).filter_map(|c| c.2).map(|w| w.0);
    let low = body.fold(f64::MAX, f64::min).min(back - 0.1);
    Ok(Self {
        cells,
        wide,
        from,
        size,
        step,
        turn,
        into,
        ends: (lo.z - 2.0, hi.z + 2.0),
        low,
        seam: if picked { seam } else { middle },
        back,
        short: back < wanted,
        flat: picked && back - low < r.gap + LEAST,
        taper: picked.then_some(r.taper.clamp(0.0, 45.0).to_radians().tan()),
    })
    }

    fn section(&self, pick: impl Fn(&Cell) -> bool, by: f64) -> CrossSection {
        let on: Vec<bool> = self.cells.iter().map(pick).collect();
        CrossSection::new(outlines_of(&on, self.wide, self.step, self.from))
            .offset_with_params(by, 1, 2.0, 48)
    }

    fn column(&self, s: &CrossSection, a: f64, b: f64) -> Manifold {
        let frame = crate::cut::mat(DMat3::from_quat(self.turn), DVec3::ZERO);
        Manifold::extrude(&s.to_polygons(), b - a, 0, 0.0, Vec2::new(1.0, 1.0))
            .translate(Vec3::new(0.0, 0.0, a))
            .transform(&frame)
    }

    /// Levels of the narrowing body, and how much less it is there to all sides.
    /// Down to the end of the seam it stays wide, to reach the border.
    fn levels(&self, taper: f64, back: f64) -> [(f64, f64); 3] {
        const STEEP: f64 = 0.035;
        let bend = self.seam.min(back).max(self.low);
        let less = taper.min(STEEP) * (bend - self.low);
        [(self.low, 0.0), (bend, less), (back, less + taper * (back - bend))]
    }

    /// Outlines of the narrowing body where it begins, each with its middle and
    /// half of its size.
    fn narrowing(&self, by: f64) -> Vec<(CrossSection, DVec2, DVec2)> {
        /// Outlines may be off by this much.
        const OFF: f64 = 0.2;
        let mut parts = self.section(|c| c.2.is_some() && !c.1, -OFF).decompose();
        parts.sort_by(|a, b| b.area().total_cmp(&a.area()));
        let least = parts.first().map_or(0.0, |p| p.area() * 0.1).max(1.0);
        parts
            .into_iter()
            .filter(|p| p.area() > least)
            .map(|p| rounded(&p).offset_with_params(OFF - by, 1, 2.0, 48))
            .filter(|p| p.area() > 0.5)
            .map(|p| {
                let b = p.bounds();
                let (min, max) = (DVec2::new(b.min.x, b.min.y), DVec2::new(b.max.x, b.max.y));
                (p, (min + max) / 2.0, ((max - min) / 2.0).max(DVec2::splat(0.1)))
            })
            .collect()
    }

    /// The body, made smaller by `by` all around.
    fn block(&self, by: f64, back: f64) -> Manifold {
        let Some(taper) = self.taper else {
            let (a, b) = (self.from + 1.0, self.from + self.size * self.step - 1.0);
            let all = CrossSection::new(vec![vec![
                Vec2::new(a.x, a.y),
                Vec2::new(b.x, a.y),
                Vec2::new(b.x, b.y),
                Vec2::new(a.x, b.y),
            ]]);
            return self.column(&all.difference(&self.section(|c| c.1, by)), self.ends.0, back);
        };
        let frame = crate::cut::mat(DMat3::from_quat(self.turn), DVec3::ZERO);
        let mut all = Manifold::empty();
        let levels = self.levels(taper, back);
        for (part, middle, half) in self.narrowing(by) {
            let straight = self.column(&part, self.low, back);
            // One division has its corners in the middle, at 1.
            let slim = Manifold::extrude(&part.to_polygons(), 2.0, 1, 0.0, Vec2::new(1.0, 1.0))
                .warp(|p| {
                    let (z, less) = levels[(p.z.round() as usize).min(2)];
                    let at = slimmer(DVec2::new(p.x, p.y), middle, half, less);
                    *p = Vec3::new(at.x, at.y, z);
                })
                .transform(&frame);
            // Bends would else lean out where they face the middle.
            all = all.union(&slim.intersection(&straight));
        }
        all
    }

    /// What it looks like within the model.
    fn ghost(&self) -> Ghost {
        const OFF: f64 = 0.2;
        let mut out = Ghost { fits: true, way: Some(self.into), ..Ghost::default() };
        out.only = self.short.then_some(self.back - self.seam);
        let mesh = Mesh::from_solid(&self.block(OFF, self.back));
        out.fits = !mesh.tris.is_empty() && !self.flat;
        out.tris = mesh.tris.iter().map(|t| t.map(|i| mesh.verts[i as usize])).collect();
        let Some(taper) = self.taper else {
            out.add_edges(&mesh);
            return out;
        };
        let levels = self.levels(taper, self.back);
        for (part, middle, half) in self.narrowing(OFF) {
            for ring in part.to_polygons() {
                let at = |i: usize, level: usize| {
                    let p = DVec2::new(ring[i % ring.len()].x, ring[i % ring.len()].y);
                    let (z, less) = levels[level];
                    self.turn * slimmer(p, middle, half, less).extend(z)
                };
                for i in 0..ring.len() {
                    out.lines.extend([0, 2].map(|n| [at(i, n), at(i + 1, n)]));
                    if i % (ring.len() / 12).max(1) == 0 {
                        out.lines.extend([0, 1].map(|n| [at(i, n), at(i, n + 1)]));
                    }
                }
            }
        }
        out
    }
}

/// Makes `piece` as thick as asked for, with a flat end in a pocket of `rest`,
/// so that it slides out against the plan's way. What `rest` covers of it stays
/// there.
fn set_in(
    piece: Manifold,
    rest: Manifold,
    plan: &Plan,
    gap: f64,
    lining: [u8; 2],
) -> Result<[Manifold; 2], String> {
    /// Outlines may be off by this much.
    const OFF: f64 = 0.2;
    // What is taken of the rest, and what stays of the piece.
    let block = |by: f64, back: f64| plan.block(by, back);
    let covered = |by: f64| plan.column(&plan.section(|c| c.0, by), plan.ends.0, plan.ends.1);
    let back = plan.back;
    let [has, takes] = std::thread::scope(|s| {
        let has = s.spawn(|| {
            let kept = piece.difference(&covered(OFF + gap));
            kept.union(&rest.intersection(&block(OFF + gap, back - gap)))
        });
        let takes = rest.difference(&block(OFF, back)).union(&piece.intersection(&covered(OFF)));
        [has.join().unwrap(), takes]
    });
    stop::check(0.8);
    let colors = |solid: &Manifold| {
        let mut fine = [false; 256];
        Mesh::from_solid(solid).paint.iter().for_each(|&n| fine[n as usize] = true);
        fine
    };
    let fine = [colors(&piece), colors(&rest)];
    drop((piece, rest));
    let sides = std::thread::scope(|s| {
        let jobs = [(has, 0), (takes, 1)].map(|(solid, i)| {
            let fine = &fine[i];
            s.spawn(move || finished(solid, fine, lining[i]))
        });
        jobs.map(|j| j.join().unwrap())
    });
    let [Some(has), Some(takes)] = sides else {
        return Err("This recess would break a piece apart. Try less depth, or use glue.".into());
    };
    Ok([has, takes])
}

/// Whether the first side gets the body of a recess, when the seam's axis points
/// to the second one or not. That is what was picked, or else the lower one.
fn first_set_in(line: &Loop, second_up: bool, flip: bool) -> bool {
    if line.area.is_some() { flip } else { second_up != flip }
}

fn faces_up(up: DVec3) -> bool {
    let main = [up.z, up.x, up.y].into_iter().max_by(|a, b| a.abs().total_cmp(&b.abs()));
    main.is_some_and(|v| v > 0.0)
}

/// The way that the longest rim of the second side faces.
fn facing(mesh: &Mesh, rims: &[(u8, Vec<u32>)]) -> DVec3 {
    let turn = |rim: &Vec<u32>| {
        let at = |i: usize| mesh.verts[rim[i % rim.len()] as usize];
        let length: f64 = (0..rim.len()).map(|i| at(i).distance(at(i + 1))).sum();
        let turn: DVec3 = (0..rim.len()).map(|i| (at(i) - at(0)).cross(at(i + 1) - at(0))).sum();
        (length, turn)
    };
    let all = rims.iter().filter(|r| r.0 == 2).map(|r| turn(&r.1));
    all.max_by(|a, b| a.0.total_cmp(&b.0)).map_or(DVec3::Z, |r| r.1)
}

/// Parts that were picked get a solid edge.
fn lip<'a>(skin: &'a Skin, line: &Loop, up: DVec3, r: &Recess) -> Option<Lip<'a>> {
    line.area?;
    let into = if first_set_in(line, faces_up(up), r.flip) { up } else { -up };
    let into = straightened(into.normalize_or(DVec3::Z), 0.6);
    Some(Lip { skin, normals: smooth_normals(&skin.mesh), into })
}

/// Shows the body that a recess would get, before anything is cut.
pub fn preview(skin: &Skin, line: &Loop, r: &Recess) -> Result<Ghost, String> {
    /// Coarser than for the cut, to keep up with the pointer.
    const STEP: f64 = 0.25;
    let mesh = &skin.mesh;
    let next = mesh.neighbours();
    let picks = line.picks();
    let split = if picks.is_empty() {
        Split::new(mesh, &next, &line.colors)?
    } else {
        Split::areas(mesh, &next, &owners(mesh, &next, &picks)?)?
    };
    let mut longest = (0.0, Vec::new());
    for (label, rim) in rims(mesh, &next, &split.labels()) {
        let at = |i: usize| mesh.verts[rim[i % rim.len()] as usize];
        let length: f64 = (0..rim.len()).map(|i| at(i).distance(at(i + 1))).sum();
        if label == 2 && length > longest.0 {
            longest = (length, rim);
        }
    }
    let rim = longest.1;
    let at = |i: usize| mesh.verts[rim[i % rim.len()] as usize];
    let up: DVec3 = (0..rim.len()).map(|i| (at(i) - at(0)).cross(at(i + 1) - at(0))).sum();
    let lip = lip(skin, line, up, r);
    let (verts, tris, _) = wall(mesh, &rim, mesh.verts.len() as u32, lip.as_ref(), 0.0);
    let used = tris.iter().flatten().map(|&i| match (i as usize).checked_sub(mesh.verts.len()) {
        Some(i) => verts[i],
        None => mesh.verts[i as usize],
    });
    let verts: Vec<DVec3> = used.collect();
    let tris = (0..tris.len() as u32).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]).collect();
    let film = Mesh { verts, tris, paint: vec![] };
    let first = first_set_in(line, faces_up(up), r.flip);
    let looks = |p: DVec3, way: DVec3| {
        skin.picker.first(p, way, skin.tall * 3.0).map(|(t, far, _)| (split.on[t] != first, far))
    };
    let own = (0..mesh.tris.len()).filter(|&t| split.on[t] != first).flat_map(|t| mesh.tris[t]);
    let corners = own.map(|i| &mesh.verts[i as usize]).chain(&film.verts);
    let into = if first { up } else { -up };
    let plan = Plan::new(skin, corners, &film, into, r, line.area.is_some(), STEP, looks)?;
    Ok(plan.ghost())
}

/// Cuts `skin` along the edge between two sets of colors.
pub fn cut(skin: Whole, line: &Loop, join: Option<Join>) -> Result<Halves, String> {
    let next = skin.mesh.neighbours();
    let picks = line.picks();
    let owner = owners(&skin.mesh, &next, &picks)?;
    let split = if picks.is_empty() {
        Split::new(&skin.mesh, &next, &line.colors)?
    } else {
        Split::areas(&skin.mesh, &next, &owner)?
    };
    stop::check(0.1);
    let mut mesh = skin.mesh.clone();
    mesh.paint.resize(mesh.tris.len(), 0);
    if !picks.is_empty() {
        // Specks within an area would need a filament of their own.
        let stray = |t: usize| split.on[t] && owner[t] == 0;
        let specks = areas(&next, |a, b| stray(a) && stray(b));
        for list in specks.iter().filter(|l| stray(l[0])) {
            let mut beside = list.iter().flat_map(|&t| next[t]).filter(|&n| n != usize::MAX);
            let around = beside.find(|&n| split.on[n] && owner[n] > 0).map(|n| mesh.paint[n]);
            if let Some(color) = around
                && list.iter().map(|&t| mesh.area(t)).sum::<f64>() < SPECK
            {
                list.iter().for_each(|&t| mesh.paint[t] = color);
            }
        }
    }
    let mut lists = [Vec::new(), Vec::new()];
    let labels = split.labels();
    for (t, label) in labels.iter().enumerate().filter(|(_, l)| **l > 0) {
        lists[*label as usize - 1].push(t);
    }
    // New faces take the color that is most on their side of those sent there.
    // With areas picked, a color can be on both, so what counts then is how
    // much of it there is beside the seam.
    let mut along = [[0.0; 256]; 2];
    if !picks.is_empty() {
        /// How far from the seam that is looked at, in mm.
        const BESIDE: f64 = 4.0;
        let middle = |t: usize| mesh.tris[t].map(|i| mesh.verts[i as usize]).iter().sum::<DVec3>() / 3.0;
        let mut far = vec![f64::MAX; next.len()];
        let mut open: VecDeque<usize> = (0..next.len())
            .filter(|&t| {
                let other = |n: &usize| *n != usize::MAX && labels[*n] != labels[t];
                labels[t] > 0 && next[t].iter().any(other)
            })
            .collect();
        open.iter().for_each(|&t| far[t] = 0.0);
        while let Some(t) = open.pop_front() {
            along[split.on[t] as usize][mesh.paint[t] as usize] += mesh.area(t);
            for &n in next[t].iter().filter(|&&n| n != usize::MAX) {
                let there = far[t] + middle(t).distance(middle(n));
                if labels[n] == labels[t] && far[n] == f64::MAX && there < BESIDE {
                    far[n] = there;
                    open.push_back(n);
                }
            }
        }
    }
    let lining = [false, true].map(|side| {
        if !picks.is_empty() {
            let along = &along[side as usize];
            return (1..256).max_by(|&a, &b| along[a].total_cmp(&along[b])).map_or(0, |n| n as u8);
        }
        let mut areas = [0.0; 256];
        let list: &Vec<usize> = &lists[side as usize];
        list.iter().for_each(|&t| areas[mesh.paint[t] as usize] += mesh.area(t));
        let sent = |n: usize| match line.area {
            Some(_) => (n == line.filament as usize) == side,
            None => line.colors.contains(&(n as u8, side)),
        };
        (1..256).filter(|&n| sent(n) && areas[n] > 0.0).max_by(|&a, &b| areas[a].total_cmp(&areas[b]))
            .map_or(0, |n| n as u8)
    });
    let mut longest = (0.0, DVec3::ZERO, Vec::new());
    let found = rims(&mesh, &next, &labels);
    let lip = match join {
        Some(Join::Recess(r)) => lip(&skin, line, facing(&mesh, &found), &r),
        _ => None,
    };
    let (gap, flip) = match join {
        Some(Join::Recess(r)) => (r.gap, r.flip),
        _ => (0.0, false),
    };
    for (label, rim) in found {
        if label != 2 {
            continue;
        }
        let at = |i: usize| mesh.verts[rim[i % rim.len()] as usize];
        let length: f64 = (0..rim.len()).map(|i| at(i).distance(at(i + 1))).sum();
        if length > longest.0 {
            let turn = (0..rim.len()).map(|i| (at(i) - at(0)).cross(at(i + 1) - at(0))).sum();
            longest = (length, turn, Vec::new());
        }
        let (verts, tris, inner) = wall(&mesh, &rim, mesh.verts.len() as u32, lip.as_ref(), gap);
        mesh.verts.extend(verts);
        if longest.2.is_empty() {
            longest.2 = tris.clone();
        }
        // The rim has its own side to the left, so the wall faces the other way
        // around there.
        for (n, list) in lists.iter_mut().enumerate() {
            // What goes in gets the space around it.
            let own = inner.as_ref().filter(|_| (n == 1) != flip).unwrap_or(&tris);
            for t in own {
                list.push(mesh.tris.len());
                mesh.tris.push(if n == 0 { *t } else { [t[0], t[2], t[1]] });
                mesh.paint.push(lining[n]);
            }
        }
    }
    // Hollows go with the side that they are in.
    if !split.shells.is_empty() {
        let first = Picker::new(&mesh.only(&lists[0]));
        let way = DVec3::new(0.0123, 0.0271, 1.0).normalize();
        for shell in &split.shells {
            let p = mesh.verts[mesh.tris[shell[0]][0] as usize];
            let inside = first.first(p, way, skin.tall).is_some_and(|h| h.2);
            lists[!inside as usize].extend(shell);
        }
    }
    let sides = lists.map(|list| mesh.only(&list));
    let film = Mesh { verts: std::mem::take(&mut mesh.verts), tris: longest.2, paint: vec![] };
    let film = film.only(&(0..film.tris.len()).collect::<Vec<_>>());
    drop(mesh);
    // The way that the wall faces on the first side is towards the second.
    let up = longest.1;
    let second_up = faces_up(up);
    stop::check(0.2);
    // Where there is no room for a recess, this tells before the slow part.
    let plan = match join {
        Some(Join::Recess(r)) => {
            /// How finely the outline is looked at, in mm.
            const STEP: f64 = 0.15;
            let first = first_set_in(line, second_up, r.flip);
            let looks = |p: DVec3, way: DVec3| {
                let hit = skin.picker.first(p, way, skin.tall * 3.0);
                hit.map(|(t, far, _)| (split.on[t] != first, far))
            };
            let corners = &sides[!first as usize].verts;
            let into = if first { up } else { -up };
            let picked = line.area.is_some();
            let plan = Plan::new(&skin, corners.iter(), &film, into, &r, picked, STEP, looks)?;
            if plan.flat || (picked && plan.narrowing(0.0).is_empty()) {
                return Err("There is no room for a recess here. Try less depth, or use glue.".into());
            }
            Some((plan, first, r))
        }
        _ => None,
    };
    stop::check(0.4);
    // Only pegs still need the skin. All of this takes a lot of memory.
    let skin = Some(skin).filter(|_| matches!(join, Some(Join::Pegs(_))));
    drop((split, next, owner, labels));
    let [a, b] = if sides.iter().map(|m| m.tris.len()).sum::<usize>() > LARGE {
        // One after the other, for the same reason. The larger one comes first,
        // while there is less besides it.
        let swap = sides[0].tris.len() < sides[1].tris.len();
        let [a, b] = sides;
        let (large, small) = if swap { (b, a) } else { (a, b) };
        let large = into_solid(large);
        stop::check(0.5);
        let small = into_solid(small);
        if swap { [small, large] } else { [large, small] }
    } else {
        std::thread::scope(|s| {
            let jobs = sides.map(|m| s.spawn(move || into_solid(m)));
            jobs.map(|j| j.join().unwrap())
        })
    };
    for solid in [&a, &b] {
        if solid.status() != manifold_rust::types::Error::NoError || solid.volume() <= 0.0 {
            return Err("The colors can't be taken apart here.".into());
        }
    }
    stop::check(0.6);
    if let Some((plan, first, r)) = plan {
        let (piece, rest) = if first { (a, b) } else { (b, a) };
        let lining = if first { lining } else { [lining[1], lining[0]] };
        let [piece, rest] = set_in(piece, rest, &plan, r.gap, lining)?;
        let (above, below) = if first == second_up { (rest, piece) } else { (piece, rest) };
        return Ok(Halves { above, below, pegs: 0, rim: Some(r.rim), second_up });
    }
    let (above, below) = if second_up { (b, a) } else { (a, b) };
    Ok(match join {
        Some(Join::Pegs(p)) => {
            let skin = skin.expect("kept for pegs");
            let film = Film::new(&skin, &Loop { also: vec![], ..line.clone() }, 0.5);
            Halves { second_up, ..pegged(skin, &film, &p, above, below) }
        }
        _ => Halves { above, below, pegs: 0, rim: None, second_up },
    })
}
