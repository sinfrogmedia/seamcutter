//! Takes a solid apart exactly along its paint, even where the two sides touch
//! in several places, like a skirt that is stuck to the legs here and there.

use crate::around::{
    Film, Halves, Join, Loop, Recess, Skin, Whole, into_solid, outlines, pegged, rims, side_by_side,
};
use crate::mesh::{Mesh, loose_parts};
use crate::paint::smooth_normals;
use crate::pick::Picker;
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

    /// The area of `color` that is nearest to a point, on the second side of
    /// its line, against all the rest.
    fn area(mesh: &Mesh, next: &[[usize; 3]], at: DVec3, color: u8) -> Result<Self, String> {
        let paint = |t: usize| mesh.paint.get(t).copied().unwrap_or(0);
        let far = |t: usize| {
            let p = mesh.tris[t].iter().map(|&i| mesh.verts[i as usize]).sum::<DVec3>() / 3.0;
            p.distance_squared(at)
        };
        let start = (0..next.len())
            .filter(|&t| paint(t) == color)
            .min_by(|&a, &b| far(a).total_cmp(&far(b)))
            .ok_or("This color isn't there any more.")?;
        let mut on = vec![false; next.len()];
        on[start] = true;
        let mut open = vec![start];
        while let Some(t) = open.pop() {
            for &n in next[t].iter().filter(|&&n| n != usize::MAX) {
                if !on[n] && paint(n) == color {
                    on[n] = true;
                    open.push(n);
                }
            }
        }
        let own = on.clone();
        let split = Self::of(mesh, next, on, |t| Some(own[t]))?;
        if split.missed > 0.1 {
            return Err("Without this area the rest would fall apart. Take the parts off that it \
                        holds together first."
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
        let main = (0..shells.len()).max_by(|&a, &b| least(&shells[a]).total_cmp(&least(&shells[b])));
        let main = shells.swap_remove(main.ok_or("There is nothing to slice.")?);
        let mut here = vec![false; on.len()];
        main.iter().for_each(|&t| here[t] = true);
        for side in [false, true] {
            let mut own = areas(next, |a, b| on[a] == on[b]);
            own.retain(|list| here[list[0]] && on[list[0]] == side);
            let best = (0..own.len()).max_by(|&a, &b| size(&own[a]).total_cmp(&size(&own[b])));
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

/// The seam around the colored area at a point on the surface.
pub fn area(skin: &Skin, at: DVec3, color: u8) -> Result<Loop, String> {
    let next = skin.mesh.neighbours();
    let split = Split::area(&skin.mesh, &next, at, color)?;
    let line = split.line(&skin.mesh, &next, &smooth_normals(&skin.mesh));
    let line = line.ok_or("This color touches the rest in too many places.")?;
    // A point well within the area is the same area after small changes, too.
    let mut waiting: VecDeque<usize> = (0..next.len())
        .filter(|&t| split.on[t] && next[t].iter().any(|&n| n != usize::MAX && !split.on[n]))
        .collect();
    let mut seen: Vec<bool> = split.on.iter().map(|on| !on).collect();
    waiting.iter().for_each(|&t| seen[t] = true);
    let mut last = None;
    while let Some(t) = waiting.pop_front() {
        if skin.mesh.paint.get(t) == Some(&color) {
            last = Some(t);
        }
        for &n in next[t].iter().filter(|&&n| n != usize::MAX) {
            if !std::mem::replace(&mut seen[n], true) {
                waiting.push_back(n);
            }
        }
    }
    let middle = |t: usize| {
        skin.mesh.tris[t].iter().map(|&i| skin.mesh.verts[i as usize]).sum::<DVec3>() / 3.0
    };
    Ok(Loop { area: Some(last.map_or(at, middle)), filament: color, ..line })
}

/// The color of the surface that a ray meets, and where.
pub fn color_at(skin: &Skin, from: DVec3, to: DVec3) -> Option<(DVec3, u8)> {
    let hit = skin.picker.hit(from, to)?;
    Some((hit.point, *skin.mesh.paint.get(hit.tri)?))
}

/// Walls off a hole in a surface. `rim` runs around it, and the wall is to its
/// left. Returns new points, and triangles that count on from `first`.
fn wall(mesh: &Mesh, rim: &[u32], first: u32) -> (Vec<DVec3>, Vec<[u32; 3]>) {
    let points: Vec<DVec3> = rim.iter().map(|&v| mesh.verts[v as usize]).collect();
    let n = points.len();
    let line = Loop { out: vec![DVec3::Z; n], points, ..Loop::default() };
    let length = line.length();
    if n < 12 || length < 1.0 {
        let middle = line.points.iter().sum::<DVec3>() / n as f64;
        return (vec![middle], (0..n).map(|i| [rim[i], rim[(i + 1) % n], first]).collect());
    }
    let rings = Film::inner(&line.smoothed((length / 40.0).min(1.0)).points);
    let film = Mesh { verts: rings.iter().flatten().copied().collect(), ..Film::net(&rings) };
    let around = rings[rings.len() - 1].len();
    let ring = first + (film.verts.len() - around) as u32;
    let mut tris: Vec<[u32; 3]> = film.tris.iter().map(|t| t.map(|v| v + first)).collect();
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
    (film.verts, tris)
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
fn only_colors(solid: Manifold, fine: &[bool; 256], lining: u8) -> Manifold {
    let mut mesh = Mesh::from_solid(&solid);
    mesh.paint.resize(mesh.tris.len(), 0);
    mesh.paint.iter_mut().filter(|n| **n == 0).for_each(|n| *n = lining);
    if mesh.paint.iter().all(|&n| fine[n as usize]) {
        return into_solid(mesh);
    }
    let next = mesh.neighbours();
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
    into_solid(mesh)
}

/// A solid without the crumbs that are left where outline and paint are not
/// quite the same. `None` if it is in several parts.
fn largest(solid: Manifold) -> Option<Manifold> {
    const CRUMBS: f64 = 5.0;
    let mut parts = loose_parts(&solid);
    parts.sort_by(|a, b| b.volume().total_cmp(&a.volume()));
    let crumbs: f64 = parts.iter().skip(1).map(|p| p.volume().abs()).sum();
    (crumbs < CRUMBS && !parts.is_empty()).then(|| parts.swap_remove(0))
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

/// Makes `piece` as thick as asked for, with a flat back and straight sides in
/// a pocket of `rest`, so that it slides out against `into`. What `rest` covers
/// of it stays there. `film` is the wall between them.
#[allow(clippy::too_many_arguments)]
fn set_in(
    skin: &Skin,
    piece: Manifold,
    rest: Manifold,
    film: &Mesh,
    into: DVec3,
    r: &Recess,
    lining: [u8; 2],
    looks: impl Fn(DVec3, DVec3) -> Option<(bool, f64)> + Sync,
) -> Result<[Manifold; 2], String> {
    /// How finely the outline is looked at, in mm.
    const STEP: f64 = 0.15;
    /// The least that is left behind the pocket.
    const WALL: f64 = 2.0;
    /// The same at its sides.
    const SIDE: f64 = 1.2;
    /// Outlines may be off by this much.
    const OFF: f64 = 0.2;
    let into = into.normalize_or(DVec3::Z);
    // Straight along an axis if that is nearly the same.
    let axis = [DVec3::X, DVec3::Y, DVec3::Z]
        .into_iter()
        .max_by(|a, b| a.dot(into).abs().total_cmp(&b.dot(into).abs()))
        .map_or(into, |a| a * a.dot(into).signum());
    let into = if axis.dot(into) > 0.7 { axis } else { into };
    let turn = DQuat::from_rotation_arc(DVec3::Z, into);
    let local = |p: DVec3| turn.inverse() * p;
    let (mut lo, mut hi) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
    for v in &skin.mesh.verts {
        (lo, hi) = (lo.min(local(*v)), hi.max(local(*v)));
    }
    let (mut from, mut to) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
    for v in &Mesh::from_solid(&piece).verts {
        (from, to) = (from.min(local(*v)), to.max(local(*v)));
    }
    let deepest = to.z;
    let from = from.truncate() - 2.0;
    let size = ((to.truncate() + 2.0 - from) / STEP).ceil();
    let (wide, high) = (size.x as usize, size.y as usize);
    let behind = Picker::new(film);
    // For each cell: whether the rest is seen first, whether it is in the way
    // later on, and where the film and the far side are.
    let rows: Vec<usize> = (0..high).collect();
    let mut cells: Vec<Cell> = side_by_side(&rows, |&y| {
        (0..wide)
            .map(|x| {
                let p = from + (DVec2::new(x as f64, y as f64) + 0.5) * STEP;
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
                    _ if !own => (far + lo.z - 1.0 < deepest, true, None),
                    None => (false, false, None),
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
    let mut back = middle + r.depth;
    let thin = |back: f64| {
        let thin = walls.iter().filter(|w| w.0 < back && w.1 < back + WALL).count();
        thin * 100 > walls.len()
    };
    while thin(back) && back > middle {
        back -= 0.25;
    }
    // The pocket needs a wall at its sides, too.
    let levels: Vec<f64> = (0..40).map(|i| back - 0.1 - i as f64).collect();
    let inside: Vec<Vec<(f64, f64)>> = side_by_side(&rows, |&y| {
        (0..wide)
            .map(|x| {
                let p = from + (DVec2::new(x as f64, y as f64) + 0.5) * STEP;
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
        far.iter().zip(&cells).map(|(far, c)| deep(c) && far * STEP < SIDE).collect::<Vec<_>>()
    });
    for edge in edges {
        cells.iter_mut().zip(edge).for_each(|(c, edge)| c.1 |= edge);
    }
    drop(inside);
    let frame = crate::cut::mat(DMat3::from_quat(turn), DVec3::ZERO);
    let section = |pick: fn(&Cell) -> bool, by: f64| {
        let on: Vec<bool> = cells.iter().map(pick).collect();
        CrossSection::new(outlines_of(&on, wide, STEP, from)).offset_with_params(by, 1, 2.0, 48)
    };
    let column = |s: &CrossSection, a: f64, b: f64| {
        Manifold::extrude(&s.to_polygons(), b - a, 0, 0.0, Vec2::new(1.0, 1.0))
            .translate(Vec3::new(0.0, 0.0, a))
            .transform(&frame)
    };
    let (front, end) = (lo.z - 2.0, hi.z + 2.0);
    let area = |a: DVec2, b: DVec2| {
        CrossSection::new(vec![vec![
            Vec2::new(a.x, a.y),
            Vec2::new(b.x, a.y),
            Vec2::new(b.x, b.y),
            Vec2::new(a.x, b.y),
        ]])
    };
    let all = area(from + 1.0, from + size * STEP - 1.0);
    // What is taken of the rest, and what stays of the piece.
    let block = |by: f64, back: f64| column(&all.difference(&section(|c| c.1, by)), front, back);
    let covered = |by: f64| column(&section(|c| c.0, by), front, end);
    let [has, takes] = std::thread::scope(|s| {
        let has = s.spawn(|| {
            let kept = piece.difference(&covered(OFF + r.gap));
            kept.union(&rest.intersection(&block(OFF + r.gap, back - r.gap)))
        });
        let takes = rest.difference(&block(OFF, back)).union(&piece.intersection(&covered(OFF)));
        [has.join().unwrap(), takes]
    });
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
            s.spawn(move || {
                let solid = largest(solid)?;
                // Joining its corners again can set more crumbs free.
                largest(only_colors(solid, fine, lining[i]))
            })
        });
        jobs.map(|j| j.join().unwrap())
    });
    let [Some(has), Some(takes)] = sides else {
        return Err("This recess would break a piece apart. Try less depth, or use glue.".into());
    };
    Ok([has, takes])
}

/// Cuts `skin` along the edge between two sets of colors.
pub fn cut(skin: Whole, line: &Loop, join: Option<Join>) -> Result<Halves, String> {
    let next = skin.mesh.neighbours();
    let split = match line.area {
        Some(at) => Split::area(&skin.mesh, &next, at, line.filament)?,
        None => Split::new(&skin.mesh, &next, &line.colors)?,
    };
    let mut mesh = skin.mesh.clone();
    mesh.paint.resize(mesh.tris.len(), 0);
    if line.area.is_some() {
        // Specks within the area would need a filament of their own.
        let specks = areas(&next, |a, b| {
            split.on[a] && split.on[b] && (mesh.paint[a] != line.filament) == (mesh.paint[b] != line.filament)
        });
        for list in specks {
            let other = split.on[list[0]] && mesh.paint[list[0]] != line.filament;
            if other && list.iter().map(|&t| mesh.area(t)).sum::<f64>() < SPECK {
                list.iter().for_each(|&t| mesh.paint[t] = line.filament);
            }
        }
    }
    let mut lists = [Vec::new(), Vec::new()];
    let labels = split.labels();
    for (t, label) in labels.iter().enumerate().filter(|(_, l)| **l > 0) {
        lists[*label as usize - 1].push(t);
    }
    // New faces take the color that is most on their side of those sent there.
    let lining = [false, true].map(|side| {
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
    for (label, rim) in rims(&mesh, &next, &labels) {
        if label != 2 {
            continue;
        }
        let at = |i: usize| mesh.verts[rim[i % rim.len()] as usize];
        let length: f64 = (0..rim.len()).map(|i| at(i).distance(at(i + 1))).sum();
        if length > longest.0 {
            let turn = (0..rim.len()).map(|i| (at(i) - at(0)).cross(at(i + 1) - at(0))).sum();
            longest = (length, turn, Vec::new());
        }
        let (verts, tris) = wall(&mesh, &rim, mesh.verts.len() as u32);
        mesh.verts.extend(verts);
        if longest.2.is_empty() {
            longest.2 = tris.clone();
        }
        // The rim has its own side to the left, so the wall faces the other way
        // around there.
        for (n, list) in lists.iter_mut().enumerate() {
            for t in &tris {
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
    let [a, b] = std::thread::scope(|s| {
        let jobs = sides.map(|m| s.spawn(move || into_solid(m)));
        jobs.map(|j| j.join().unwrap())
    });
    for solid in [&a, &b] {
        if solid.status() != manifold_rust::types::Error::NoError || solid.volume() <= 0.0 {
            return Err("The colors can't be taken apart here.".into());
        }
    }
    // The way that the wall faces on the first side is towards the second.
    let up = longest.1;
    let main = [up.z, up.x, up.y].into_iter().max_by(|a, b| a.abs().total_cmp(&b.abs()));
    let second_up = main.is_some_and(|v| v > 0.0);
    if let Some(Join::Recess(r)) = join {
        // The one that is set in is below, unless it is asked for the other way.
        let first = second_up != r.flip;
        let into = if first { up } else { -up };
        let own = !first;
        let (piece, rest) = if first { (a, b) } else { (b, a) };
        let lining = if first { lining } else { [lining[1], lining[0]] };
        let looks = |p: DVec3, way: DVec3| {
            skin.picker.first(p, way, skin.tall * 3.0).map(|(t, far, _)| (split.on[t] == own, far))
        };
        let [piece, rest] = set_in(&skin, piece, rest, &film, into, &r, lining, looks)?;
        let (above, below) = if first == second_up { (rest, piece) } else { (piece, rest) };
        return Ok(Halves { above, below, pegs: 0, rim: Some(r.rim) });
    }
    let (above, below) = if second_up { (b, a) } else { (a, b) };
    Ok(match join {
        Some(Join::Pegs(p)) => {
            let film = Film::new(&skin, &Loop { also: vec![], ..line.clone() }, 0.5);
            pegged(skin, &film, &p, above, below)
        }
        _ => Halves { above, below, pegs: 0, rim: None },
    })
}
