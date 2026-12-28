//! Pieces that plug into the model, such as eyes, a hat or a badge. A closed
//! line on the surface marks the piece. It comes out with all that is attached
//! inside the line, and a peg below it that sits in a pocket of the body.
//!
//! The work happens in a frame whose Z is the way out. There, all faces across
//! the way are heights over a flat outline, so nothing can catch.

use crate::around::{Loop, Skin};
use crate::key::{SLIT, first, inside, leaves};
use crate::mesh::{Mesh, dv, mv};
use serde::{Deserialize, Serialize};
use glam::{DMat3, DVec2, DVec3};
use manifold_rust::cross_section::CrossSection;
use manifold_rust::linalg::Vec2;
use manifold_rust::manifold::Manifold;
use manifold_rust::polygon::triangulate;
use manifold_rust::types::{Error, Halfedge};
use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Plug {
    /// How far the peg goes in.
    pub depth: f64,
    /// Width at the bottom compared with the top, 0.2 to 1.2.
    pub taper: f64,
    /// Space all round, also below it.
    pub gap: f64,
    /// The peg grows out of the body and the pocket is in the piece.
    pub flip: bool,
}

pub struct Plugged {
    pub piece: Manifold,
    pub body: Manifold,
    pub warnings: Vec<String>,
}

/// Least material left around a pocket.
const WALL: f64 = 0.8;
/// The shallowest peg worth making.
const SHALLOW: f64 = 0.5;
/// Wide enough for the two sides to come apart, too thin to see.
const KERF: f64 = 0.01;

// ---------------------------------------------------------------- lines on the surface

/// The closest place on the surface, and the way out there.
pub(crate) fn nearest(solid: &Manifold, p: DVec3) -> Option<(DVec3, DVec3)> {
    for reach in [0.2, 1.0, 4.0, 15.0] {
        let mut best: Option<(f64, DVec3, DVec3)> = None;
        for i in 0..13 {
            // Half of the 26 ways to the neighbours in a cube of cells.
            let i = i + 14;
            let way = DVec3::new((i / 9) as f64, (i / 3 % 3) as f64, (i % 3) as f64) - 1.0;
            let way = way.normalize() * reach;
            for h in solid.ray_cast(mv(p - way), mv(p + way)) {
                let at = dv(h.position);
                let far = at.distance(p);
                if best.is_none_or(|b| far < b.0) {
                    best = Some((far, at, dv(h.normal)));
                }
            }
        }
        if let Some((_, at, out)) = best {
            return Some((at, out));
        }
    }
    None
}

/// The surface closest to `p` along `out`, facing that way.
fn along(solid: &Manifold, p: DVec3, out: DVec3, reach: f64) -> Option<(DVec3, DVec3)> {
    solid
        .ray_cast(mv(p + out * reach), mv(p - out * reach))
        .into_iter()
        .map(|h| (dv(h.position), dv(h.normal)))
        .filter(|h| h.1.dot(out) > 0.1)
        .min_by(|a, b| a.0.distance(p).total_cmp(&b.0.distance(p)))
}

/// Walks over the surface from `center` in the direction `way`, seen along `out`.
fn stride(
    solid: &Manifold,
    center: DVec3,
    out: DVec3,
    way: DVec3,
    radius: f64,
) -> Option<(DVec3, DVec3)> {
    let steps = (radius / 0.7).ceil().clamp(4.0, 60.0);
    let step = radius / steps;
    let mut height = 0.0;
    let mut found = None;
    for k in 1..=steps as usize {
        // Following the height keeps it from jumping to another limb.
        let at = center + way * (step * k as f64) + out * height;
        let hit = along(solid, at, out, step * 4.0 + 0.2)?;
        height = (hit.0 - center).dot(out);
        found = Some(hit);
    }
    found
}

/// An even circle (or polygon with `sides` corners) laid onto the surface
/// around `center`. Polygons also get points along their sides, so that a
/// smooth line through them stays straight there.
pub fn circle(
    skin: &Skin,
    center: DVec3,
    out: DVec3,
    radius: f64,
    sides: usize,
) -> Result<Vec<DVec3>, String> {
    /// With more corners than this it counts as round.
    const POLYGON: usize = 12;
    const ALONG: usize = 6;
    if !(radius > 0.2 && radius.is_finite()) {
        return Err("The circle is too small.".into());
    }
    let sides = sides.clamp(3, 720);
    let mut out = out.normalize_or(DVec3::Z);
    // One triangle says little about a rough surface, so look around it.
    for _ in 0..2 {
        let (u, v) = level(out);
        let sum: DVec3 = (0..16)
            .filter_map(|i| {
                let way = DVec2::from_angle(TAU * i as f64 / 16.0);
                stride(&skin.solid, center, out, u * way.x + v * way.y, radius * 0.8)
            })
            .map(|h| h.1)
            .sum();
        out = sum.normalize_or(out);
    }
    let (u, v) = level(out);
    let corner = |i: usize| DVec2::from_angle(TAU * i as f64 / sides as f64 + TAU / 4.0) * radius;
    let count = if sides <= POLYGON { ALONG } else { 1 };
    (0..sides * count)
        .map(|i| {
            let (a, b) = (corner(i / count), corner(i / count + 1));
            let p = a.lerp(b, (i % count) as f64 / count as f64);
            stride(&skin.solid, center, out, (u * p.x + v * p.y).normalize(), p.length())
                .map(|h| h.0)
                .ok_or_else(|| {
                    "The shape runs over the edge of the model here. Make it smaller or move it."
                        .into()
                })
        })
        .collect()
}

/// Two directions square to `out`: one level, the other as upright as it can be.
fn level(out: DVec3) -> (DVec3, DVec3) {
    let u = DVec3::Z.cross(out);
    let u = if u.length() > 1e-3 { u.normalize() } else { DVec3::X };
    (u, out.cross(u))
}

/// The closed lines where a plane cuts the surface.
fn section(solid: &Manifold, origin: DVec3, normal: DVec3) -> Vec<Vec<DVec3>> {
    let imp = solid.as_impl();
    let over: Vec<f64> = imp.vert_pos.iter().map(|v| (dv(*v) - origin).dot(normal)).collect();
    let up = |e: usize| {
        let h = &imp.halfedge[e];
        (over[h.start_vert as usize] >= 0.0, over[h.end_vert as usize] >= 0.0)
    };
    let count = imp.halfedge.len() / 3;
    let mut used = vec![false; count];
    let mut lines = Vec::new();
    for start in 0..count {
        let mut t = start;
        let mut line = Vec::new();
        while !used[t] {
            // Each triangle in the plane has one edge that goes down through it.
            let Some(e) = (t * 3..t * 3 + 3).find(|&e| up(e) == (true, false)) else { break };
            used[t] = true;
            let h = &imp.halfedge[e];
            let (a, b) = (h.start_vert as usize, h.end_vert as usize);
            let k = over[a] / (over[a] - over[b]);
            line.push(dv(imp.vert_pos[a]).lerp(dv(imp.vert_pos[b]), k));
            if h.paired_halfedge < 0 {
                break;
            }
            t = h.paired_halfedge as usize / 3;
        }
        if line.len() > 2 {
            lines.push(line);
        }
    }
    lines
}

/// `count` evenly spaced points on a closed line.
fn even(line: &[DVec3], count: usize) -> Vec<DVec3> {
    let n = line.len();
    let total: f64 = (0..n).map(|i| line[i].distance(line[(i + 1) % n])).sum();
    let (mut i, mut passed) = (0, 0.0);
    (0..count)
        .map(|k| {
            let want = total * k as f64 / count as f64;
            loop {
                let (a, b) = (line[i], line[(i + 1) % n]);
                let size = a.distance(b);
                if passed + size >= want || i + 1 == n {
                    let t = if size > 0.0 { ((want - passed) / size).min(1.0) } else { 0.0 };
                    return a.lerp(b, t);
                }
                passed += size;
                i += 1;
            }
        })
        .collect()
}

/// A quick stroke across a limb (its two ends, and the direction the user
/// looked in) becomes `points` points on a loop around that limb.
pub fn around_limb(
    skin: &Skin,
    from: DVec3,
    to: DVec3,
    look: DVec3,
    points: usize,
) -> Result<Vec<DVec3>, String> {
    const SAMPLES: usize = 41;
    let look = look.normalize_or_zero();
    let stroke = to - from;
    let side = (stroke - look * stroke.dot(look)).normalize_or_zero();
    if look == DVec3::ZERO || side == DVec3::ZERO || stroke.dot(side) < 0.5 {
        return Err("The stroke is too short. Draw it all the way across the limb.".into());
    }
    let wide = stroke.dot(side);
    let lines = section(&skin.solid, from, side.cross(look));
    // Look at them from where the user did: across is X, away is Y.
    let seen_at = |p: &DVec3| DVec2::new((*p - from).dot(side), (*p - from).dot(look));
    let flat: Vec<Vec<DVec2>> = lines.iter().map(|l| l.iter().map(seen_at).collect()).collect();
    // Which one is in front, at places all along the stroke.
    let mut seen = vec![0; lines.len()];
    for k in 0..SAMPLES {
        let x = wide * (k as f64 + 0.5) / SAMPLES as f64;
        let mut front: Option<(f64, usize)> = None;
        for (i, l) in flat.iter().enumerate() {
            for (j, a) in l.iter().enumerate() {
                let b = l[(j + 1) % l.len()];
                if (a.x > x) != (b.x > x) {
                    let y = a.y + (x - a.x) / (b.x - a.x) * (b.y - a.y);
                    if front.is_none_or(|f| y < f.0) {
                        front = Some((y, i));
                    }
                }
            }
        }
        if let Some((_, i)) = front {
            // What the middle of the stroke is on counts most.
            seen[i] += if k.abs_diff(SAMPLES / 2) < SAMPLES / 8 { 10 } else { 1 };
        }
    }
    if seen.iter().all(|s| *s == 0) {
        return Err("The stroke doesn't touch the model.".into());
    }
    let crossed = |i: usize, spare: f64| {
        let ends = flat[i].iter().fold((f64::MAX, f64::MIN), |e, p| (e.0.min(p.x), e.1.max(p.x)));
        let short = (ends.1 - ends.0) * spare;
        ends.0 > -short && ends.1 < wide + short
    };
    let best = |spare: f64| {
        (0..lines.len()).filter(|&i| seen[i] > 0 && crossed(i, spare)).max_by_key(|&i| seen[i])
    };
    // A quick stroke may stop a little short.
    let best = best(0.02).or_else(|| best(0.15));
    let Some(best) = best else {
        return Err("The stroke doesn't go all the way across. Draw it past both edges of the \
                    limb, where the limb stands free."
            .into());
    };
    Ok(even(&lines[best], points.clamp(4, 2000)))
}

/// A smooth closed line over the surface through the points.
pub fn lay(skin: &Skin, points: &[DVec3]) -> Loop {
    let solid = &skin.solid;
    let mut stops: Vec<(DVec3, DVec3)> = Vec::new();
    for p in points {
        let stop = nearest(solid, *p).unwrap_or((*p, DVec3::ZERO));
        if stops.last().is_none_or(|s| s.0.distance(stop.0) > 1e-3) {
            stops.push(stop);
        }
    }
    while stops.len() > 1 && stops[0].0.distance(stops[stops.len() - 1].0) < 1e-3 {
        stops.pop();
    }
    let n = stops.len();
    if n < 3 {
        let (points, out) = stops.into_iter().unzip();
        return Loop { points, out, ..Loop::default() };
    }
    let mut line = Loop::default();
    for i in 0..n {
        let [a, b, c, d] = [i + n - 1, i, i + 1, i + 2].map(|k| stops[k % n]);
        let size = b.0.distance(c.0);
        let count = (size / 0.4).ceil().clamp(1.0, 400.0) as usize;
        for k in 0..count {
            let t = k as f64 / count as f64;
            let p = spline([a.0, b.0, c.0, d.0], t);
            let out = b.1.lerp(c.1, t).normalize_or(b.1);
            // The line may pass far below a round surface between two points.
            let hit = along(solid, p, out, size * 0.7 + 1.0);
            line.points.push(hit.map_or(p, |h| h.0));
            line.out.push(hit.map_or(out, |h| h.1));
        }
    }
    // Take out jumps, then go back to the surface.
    let count = line.points.len();
    let blend = |list: &[DVec3]| -> Vec<DVec3> {
        (0..count)
            .map(|i| (list[(i + count - 1) % count] + list[i] * 2.0 + list[(i + 1) % count]) / 4.0)
            .collect()
    };
    for _ in 0..4 {
        line.out = blend(&line.out).into_iter().map(|v| v.normalize_or_zero()).collect();
    }
    line.points = blend(&line.points);
    for (p, out) in line.points.iter_mut().zip(&line.out) {
        if let Some(h) = along(solid, *p, *out, 1.0) {
            *p = h.0;
        }
    }
    line
}

/// A curve from the second to the third of four points that doesn't overshoot.
fn spline(p: [DVec3; 4], t: f64) -> DVec3 {
    let gap = |a: DVec3, b: DVec3| a.distance(b).sqrt().max(1e-6);
    let t1 = gap(p[0], p[1]);
    let t2 = t1 + gap(p[1], p[2]);
    let t3 = t2 + gap(p[2], p[3]);
    let t = t1 + (t2 - t1) * t;
    let mix = |a: DVec3, b: DVec3, ta: f64, tb: f64| a.lerp(b, (t - ta) / (tb - ta));
    let (a, b, c) = (mix(p[0], p[1], 0.0, t1), mix(p[1], p[2], t1, t2), mix(p[2], p[3], t2, t3));
    mix(mix(a, b, 0.0, t2), mix(b, c, t1, t3), t1, t2)
}

// ---------------------------------------------------------------- which side, and which way

/// Evens out a line and puts it exactly on the surface.
fn prepare(skin: &Skin, line: &Loop, soft: bool) -> Result<Loop, String> {
    if line.points.len() < 3 || line.out.len() != line.points.len() || line.length() < 3.0 {
        return Err("The line is too short to make a piece from.".into());
    }
    // One traced from corner to corner of the mesh zigzags; others are smooth.
    let n = line.points.len();
    let turns: f64 = (0..n)
        .map(|i| {
            let [a, b, c] = [i, i + 1, i + 2].map(|k| line.points[k % n]);
            let (u, v) = (b - a, c - b);
            if u.length() < 1e-9 || v.length() < 1e-9 { 0.0 } else { u.angle_between(v) }
        })
        .sum();
    let line = line.smoothed(if soft || turns > TAU * 6.0 { 1.8 } else { 0.6 });
    let count = ((line.length() / 0.5) as usize).clamp(48, 240);
    let pick = |list: &[DVec3]| -> Vec<DVec3> {
        (0..count).map(|i| list[i * list.len() / count]).collect()
    };
    let (mut points, out) = (pick(&line.points), pick(&line.out));
    for (p, out) in points.iter_mut().zip(&out) {
        if let Some(h) = along(&skin.solid, *p, *out, 1.5) {
            *p = h.0;
        }
    }
    Ok(Loop { points, out, filament: line.filament, ..Loop::default() })
}

/// Where a line goes through a triangle, from 0 to 1, and to which side.
fn pierce(a: DVec3, b: DVec3, t: [DVec3; 3]) -> Option<(f64, bool)> {
    let way = b - a;
    let (u, v) = (t[1] - t[0], t[2] - t[0]);
    let p = way.cross(v);
    let det = u.dot(p);
    if det.abs() < 1e-15 {
        return None;
    }
    let s = a - t[0];
    let x = s.dot(p) / det;
    let q = s.cross(u);
    let y = way.dot(q) / det;
    let far = v.dot(q) / det;
    let hit = x >= 0.0 && y >= 0.0 && x + y <= 1.0 && (0.0..=1.0).contains(&far);
    // The determinant is negative when it leaves through the front.
    hit.then_some((far, det < 0.0))
}

/// Which corners of the mesh are on the piece (1) and on the body (2).
struct Sides {
    corner: Vec<u8>,
}

/// Finds the two sides of a line on the surface. Also tells whether the piece
/// is to its left, as seen from outside.
fn sides(skin: &Skin, line: &Loop) -> (Option<Sides>, bool) {
    const HIGH: f64 = 0.8;
    const CELL: f64 = 2.0;
    let imp = skin.solid.as_impl();
    let at = |v: i32| dv(imp.vert_pos[v as usize]);
    let n = line.points.len();
    // A band standing on the line that edges of the mesh can't get past.
    let mut band: Vec<[DVec3; 3]> = Vec::new();
    let mut cells: HashMap<[i32; 3], Vec<usize>> = HashMap::new();
    let key = |p: DVec3| (p / CELL).floor().as_ivec3();
    for i in 0..n {
        let j = (i + 1) % n;
        let end = |k: usize, s: f64| line.points[k] + line.out[k] * s * HIGH;
        let (a, b, c, d) = (end(i, -1.0), end(j, -1.0), end(j, 1.0), end(i, 1.0));
        for t in [[a, b, c], [a, c, d]] {
            let (lo, hi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
            let (lo, hi) = (key(lo), key(hi));
            for x in lo.x..=hi.x {
                for y in lo.y..=hi.y {
                    for z in lo.z..=hi.z {
                        cells.entry([x, y, z]).or_default().push(band.len());
                    }
                }
            }
            band.push(t);
        }
    }
    let (lo, hi) = line.points.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |b, p| {
        (b.0.min(*p - HIGH), b.1.max(*p + HIGH))
    });
    let mut blocked = vec![false; imp.halfedge.len()];
    let mut corner = vec![0u8; imp.vert_pos.len()];
    let mut open: Vec<i32> = Vec::new();
    let mut near: Vec<usize> = Vec::new();
    for (e, h) in imp.halfedge.iter().enumerate() {
        if h.start_vert >= h.end_vert || h.start_vert < 0 {
            continue;
        }
        let (a, b) = (at(h.start_vert), at(h.end_vert));
        let (low, high) = (a.min(b), a.max(b));
        if low.cmpgt(hi).any() || high.cmplt(lo).any() {
            continue;
        }
        near.clear();
        let (from, to) = (key(low.max(lo)), key(high.min(hi)));
        let size = to - from + 1;
        if size.x as i64 * size.y as i64 * size.z as i64 > 200 {
            near.extend(0..band.len());
        } else {
            for x in from.x..=to.x {
                for y in from.y..=to.y {
                    for z in from.z..=to.z {
                        near.extend(cells.get(&[x, y, z]).into_iter().flatten());
                    }
                }
            }
            near.sort_unstable();
            near.dedup();
        }
        let hits = near.iter().filter_map(|&i| pierce(a, b, band[i]));
        let (mut head, mut tail, mut count) = ((2.0, false), (-1.0, false), 0);
        for hit in hits {
            head = if hit.0 < head.0 { hit } else { head };
            tail = if hit.0 > tail.0 { hit } else { tail };
            count += 1;
        }
        if count == 0 {
            continue;
        }
        // Fronts of the band face right, so true means that it goes there.
        let (start, end) = (if head.1 { 1 } else { 2 }, if tail.1 { 2 } else { 1 });
        if start != end {
            blocked[e] = true;
            blocked[h.paired_halfedge as usize] = true;
        }
        for (v, side) in [(h.start_vert, start), (h.end_vert, end)] {
            if corner[v as usize] == 0 {
                corner[v as usize] = side;
                open.push(v);
            }
        }
    }
    // Side 1 is to the left now, and 2 to the right.
    let turned = line.out.iter().sum::<DVec3>().dot(turning(&line.points)) >= 0.0;
    if open.is_empty() {
        return (None, turned);
    }
    let mut next: Vec<u32> = vec![u32::MAX; imp.vert_pos.len()];
    for (e, h) in imp.halfedge.iter().enumerate() {
        if h.start_vert >= 0 {
            next[h.start_vert as usize] = e as u32;
        }
    }
    let mut leaks = 0;
    while let Some(v) = open.pop() {
        let first = next[v as usize] as usize;
        let mut e = first;
        loop {
            let h = &imp.halfedge[e];
            if !blocked[e] {
                let to = h.end_vert as usize;
                if corner[to] == 0 {
                    corner[to] = corner[v as usize];
                    open.push(h.end_vert);
                } else if corner[to] != corner[v as usize] {
                    leaks += 1;
                }
            }
            // The next edge around this corner.
            let Some(pair) = usize::try_from(h.paired_halfedge).ok() else { break };
            e = pair / 3 * 3 + (pair % 3 + 1) % 3;
            if e == first {
                break;
            }
        }
    }
    let middle = line.points.iter().sum::<DVec3>() / n as f64;
    let mut volume = [0.0; 2];
    for t in imp.halfedge.chunks_exact(3).filter(|t| t[0].start_vert >= 0) {
        let left = t.iter().filter(|h| corner[h.start_vert as usize] == 1).count() as f64;
        let right = t.iter().filter(|h| corner[h.start_vert as usize] == 2).count() as f64;
        if left + right > 0.0 {
            let [a, b, c] = [0, 1, 2].map(|k| at(t[k].start_vert) - middle);
            let size = a.dot(b.cross(c)) / 6.0;
            volume[0] += size * left / (left + right);
            volume[1] += size * right / (left + right);
        }
    }
    // With a gap in the band the two sides run into each other.
    if leaks > n {
        return (None, turned);
    }
    // The piece is the smaller of the two.
    let whole = volume[0].abs() + volume[1].abs();
    let left = if (volume[0] - volume[1]).abs() < whole * 0.02 {
        turning(&line.points).z >= 0.0
    } else {
        volume[0] < volume[1]
    };
    if !left {
        corner.iter_mut().filter(|c| **c != 0).for_each(|c| *c = 3 - *c);
    }
    (Some(Sides { corner }), left)
}

/// Twice the area that a line goes around, along the direction it does.
fn turning(points: &[DVec3]) -> DVec3 {
    let middle = points.iter().sum::<DVec3>() / points.len() as f64;
    let n = points.len();
    (0..n).map(|i| (points[i] - middle).cross(points[(i + 1) % n] - middle)).sum()
}

/// The way out for a piece, and the sides of its line.
fn way_out(skin: &Skin, line: &Loop) -> (DVec3, Option<Sides>) {
    let (sides, left) = sides(skin, line);
    let turn = turning(&line.points) * if left { 1.0 } else { -1.0 };
    let straight = turn.normalize_or(line.out.iter().sum::<DVec3>().normalize_or(DVec3::Z));
    // A line that crosses itself seen from there may not do so from elsewhere.
    let (u, v) = level(straight);
    for lean in [0.0, 0.15, 0.3, 0.45, 0.6] {
        for k in 0..if lean == 0.0 { 1 } else { 12 } {
            let (s, c) = (TAU * k as f64 / 12.0).sin_cos();
            let out = (straight + (u * c + v * s) * lean).normalize();
            let frame = Frame::new(DVec3::ZERO, out);
            let flat: Vec<DVec2> = line.points.iter().map(|p| frame.local(*p).truncate()).collect();
            if !crosses(&flat) {
                return (out, sides);
            }
        }
    }
    (straight, sides)
}

/// The way in: the unit direction the plug goes, for a line on the surface.
pub fn way_in(skin: &Skin, line: &Loop) -> DVec3 {
    match prepare(skin, line, false) {
        Ok(line) => -way_out(skin, &line).0,
        Err(_) => -line.out.iter().sum::<DVec3>().normalize_or(DVec3::Z),
    }
}

// ---------------------------------------------------------------- flat shapes

type Rings = Vec<Vec<DVec2>>;

fn crosses(ring: &[DVec2]) -> bool {
    let n = ring.len();
    let side = |a: DVec2, b: DVec2, p: DVec2| (b - a).perp_dot(p - a);
    (0..n).any(|i| {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        (i + 2..n).filter(|j| (j + 1) % n != i).any(|j| {
            let (c, d) = (ring[j], ring[(j + 1) % n]);
            side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
        })
    })
}

fn area(ring: &[DVec2]) -> f64 {
    let n = ring.len();
    (0..n).map(|i| ring[i].perp_dot(ring[(i + 1) % n])).sum::<f64>() / 2.0
}

/// How far a point is inside an outline; negative outside.
fn depth_in(rings: &[Vec<DVec2>], p: DVec2) -> f64 {
    let (mut best, mut odd) = (f64::INFINITY, false);
    for ring in rings {
        let mut a = ring[ring.len() - 1];
        for &b in ring {
            let along = b - a;
            let t = ((p - a).dot(along) / along.length_squared().max(1e-18)).clamp(0.0, 1.0);
            best = best.min(p.distance_squared(a + along * t));
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                odd = !odd;
            }
            a = b;
        }
    }
    best.sqrt() * if odd { 1.0 } else { -1.0 }
}

fn cross_section(rings: &[Vec<DVec2>]) -> CrossSection {
    CrossSection::new(
        rings.iter().map(|r| r.iter().map(|p| Vec2::new(p.x, p.y)).collect()).collect(),
    )
}

/// Without shreds, and with a point at least every `step` along the edge.
fn rings_of(section: &CrossSection, step: f64) -> Rings {
    const SHRED: f64 = 1.0;
    let mut out = Rings::new();
    for ring in section.simplify(0.004).to_polygons() {
        let ring: Vec<DVec2> = ring.iter().map(|p| DVec2::new(p.x, p.y)).collect();
        if ring.len() < 3 || area(&ring).abs() < SHRED {
            continue;
        }
        let mut fine = Vec::new();
        for (i, a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            let count = (a.distance(b) / step).ceil().max(1.0) as usize;
            fine.extend((0..count).map(|k| a.lerp(b, k as f64 / count as f64)));
        }
        out.push(fine);
    }
    out
}

/// Grows an outline, or shrinks it when negative.
fn grow(rings: &[Vec<DVec2>], by: f64, step: f64) -> Rings {
    const ROUND: i32 = 1;
    rings_of(&cross_section(rings).offset_with_params(by, ROUND, 2.0, 64), step)
}

/// A flat shape divided into triangles.
#[derive(Default)]
struct Net {
    points: Vec<DVec2>,
    tris: Vec<[u32; 3]>,
    /// The triangle to the left of each edge.
    owner: HashMap<(u32, u32), usize>,
}

impl Net {
    /// `folds` are lines inside the outline where the shape may bend sharply.
    fn new(outline: &[Vec<DVec2>], folds: &[Rings], step: f64) -> Self {
        let mut net = Self::default();
        let mut fixed: HashSet<(u32, u32)> = HashSet::new();
        // From the outside in: each region has the next one as its hole.
        let mut layers: Vec<(Rings, u32)> = Vec::new();
        for rings in std::iter::once(outline).chain(folds.iter().map(Vec::as_slice)) {
            layers.push((rings.to_vec(), net.points.len() as u32));
            for ring in rings {
                let base = net.points.len() as u32;
                let n = ring.len() as u32;
                for i in 0..n {
                    let (a, b) = (base + i, base + (i + 1) % n);
                    fixed.extend([(a, b), (b, a)]);
                }
                net.points.extend(ring);
            }
        }
        for (i, (rings, base)) in layers.iter().enumerate() {
            let mut index: Vec<u32> = Vec::new();
            let mut shape = Vec::new();
            let mut add = |rings: &Rings, base: u32, turned: bool| {
                let mut base = base;
                for ring in rings {
                    let n = ring.len();
                    let order: Vec<usize> =
                        if turned { (0..n).rev().collect() } else { (0..n).collect() };
                    index.extend(order.iter().map(|&k| base + k as u32));
                    shape.push(order.iter().map(|&k| Vec2::new(ring[k].x, ring[k].y)).collect());
                    base += n as u32;
                }
            };
            add(rings, *base, false);
            if let Some((hole, base)) = layers.get(i + 1) {
                add(hole, *base, true);
            }
            for t in triangulate(&shape, 1e-9, false) {
                let t = [t.x, t.y, t.z].map(|k| index[k as usize]);
                net.put(net.tris.len(), t);
            }
        }
        // Points inside, for shapes that bend all over.
        let (lo, hi) = net.points.iter().fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |b, p| {
            (b.0.min(*p), b.1.max(*p))
        });
        let step = step.max((hi - lo).max_element() / 36.0);
        let all: Rings = outline.iter().chain(folds.iter().flatten()).cloned().collect();
        let mut row = 0;
        let mut last = 0;
        let mut y = lo.y;
        while y < hi.y {
            let mut x = lo.x + if row % 2 == 0 { 0.0 } else { step / 2.0 };
            while x < hi.x {
                let p = DVec2::new(x, y);
                if depth_in(outline, p) > step * 0.5 && depth_in(&all, p).abs() > step * 0.5 {
                    last = net.insert(p, last, &fixed);
                }
                x += step;
            }
            y += step * 0.866;
            row += 1;
        }
        // Better shaped triangles follow a bent surface more closely.
        let edges: Vec<(u32, u32)> = net.owner.keys().copied().collect();
        let mut edges: Vec<_> = edges.into_iter().filter(|e| e.0 < e.1).collect();
        edges.sort_unstable();
        net.flip(edges, &fixed);
        net
    }

    fn put(&mut self, i: usize, t: [u32; 3]) {
        if i == self.tris.len() {
            self.tris.push(t);
        } else {
            self.tris[i] = t;
        }
        (0..3).for_each(|k| {
            self.owner.insert((t[k], t[(k + 1) % 3]), i);
        });
    }

    fn turn(&self, a: u32, b: u32, p: DVec2) -> f64 {
        let (a, b) = (self.points[a as usize], self.points[b as usize]);
        (b - a).perp_dot(p - a)
    }

    /// Puts a point into the triangle it is in, looking from triangle `near`.
    fn insert(&mut self, p: DVec2, near: usize, fixed: &HashSet<(u32, u32)>) -> usize {
        let has = |net: &Self, i: usize| {
            let t = net.tris[i];
            (0..3).all(|k| net.turn(t[k], t[(k + 1) % 3], p) > 1e-7)
        };
        let mut at = near;
        // Walk towards it, or look everywhere if the shape is in the way.
        for _ in 0..200 {
            let t = self.tris[at];
            let out = (0..3).find(|&k| self.turn(t[k], t[(k + 1) % 3], p) < 0.0);
            let Some(k) = out else { break };
            let Some(&n) = self.owner.get(&(t[(k + 1) % 3], t[k])) else { break };
            at = n;
        }
        if !has(self, at) {
            let Some(found) = (0..self.tris.len()).find(|&i| has(self, i)) else { return near };
            at = found;
        }
        let [a, b, c] = self.tris[at];
        let v = self.points.len() as u32;
        self.points.push(p);
        self.put(at, [a, b, v]);
        self.put(self.tris.len(), [b, c, v]);
        self.put(self.tris.len(), [c, a, v]);
        self.flip(vec![(a, b), (b, c), (c, a)], fixed);
        at
    }

    /// Swaps edges until no triangle's circle has a neighbour's corner in it.
    fn flip(&mut self, mut open: Vec<(u32, u32)>, fixed: &HashSet<(u32, u32)>) {
        let mut left = open.len() * 20 + 200;
        while let Some((a, b)) = open.pop() {
            left -= 1;
            if left == 0 {
                break;
            }
            if fixed.contains(&(a, b)) {
                continue;
            }
            let (Some(&i), Some(&j)) = (self.owner.get(&(a, b)), self.owner.get(&(b, a))) else {
                continue;
            };
            let tip = |t: [u32; 3]| t.into_iter().find(|v| *v != a && *v != b);
            let (Some(c), Some(d)) = (tip(self.tris[i]), tip(self.tris[j])) else { continue };
            let at = |v: u32| self.points[v as usize];
            // The four corners must bulge everywhere for the other edge to fit.
            if self.turn(d, c, at(a)) * self.turn(d, c, at(b)) >= 0.0
                || self.turn(c, a, at(d)) < 1e-9
                || self.turn(b, c, at(d)) < 1e-9
            {
                continue;
            }
            let angle = |v: u32| (at(a) - at(v)).angle_to(at(b) - at(v)).abs();
            if angle(c) + angle(d) <= TAU / 2.0 + 1e-6 {
                continue;
            }
            self.owner.remove(&(a, b));
            self.owner.remove(&(b, a));
            self.put(i, [c, a, d]);
            self.put(j, [d, b, c]);
            open.extend([(a, d), (d, b), (b, c), (c, a)]);
        }
    }

    /// The space between two heights over the shape.
    fn block(&self, frame: &Frame, heights: impl Fn(DVec2) -> (f64, f64)) -> Manifold {
        let n = self.points.len() as u32;
        let ends: Vec<(f64, f64)> = self
            .points
            .iter()
            .map(|p| {
                let (a, b) = heights(*p);
                (a.min(b), a.max(b))
            })
            .collect();
        let side = |high: bool| {
            let height = move |e: &(f64, f64)| if high { e.1 } else { e.0 };
            self.points.iter().zip(&ends).map(move |(p, e)| frame.world(p.extend(height(e))))
        };
        let mut verts: Vec<DVec3> = side(true).collect();
        verts.extend(side(false));
        let mut tris = self.tris.clone();
        tris.extend(self.tris.iter().map(|[a, b, c]| [a + n, c + n, b + n]));
        for (a, b) in self.edge() {
            tris.push([b, a, a + n]);
            tris.push([b, a + n, b + n]);
        }
        solid(verts, tris)
    }

    /// The edges with nothing on their right.
    fn edge(&self) -> Vec<(u32, u32)> {
        let all = self.tris.iter().flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]);
        all.filter(|(a, b)| !self.owner.contains_key(&(*b, *a))).collect()
    }
}

fn solid(verts: Vec<DVec3>, tris: Vec<[u32; 3]>) -> Manifold {
    Manifold::from_mesh_gl64(&Mesh { verts, tris, ..Default::default() }.to_gl())
}

/// Coordinates with Z as the way out.
struct Frame {
    origin: DVec3,
    turn: DMat3,
}

impl Frame {
    fn new(origin: DVec3, out: DVec3) -> Self {
        let (u, v) = level(out);
        Self { origin, turn: DMat3::from_cols(u, v, out) }
    }

    fn local(&self, p: DVec3) -> DVec3 {
        self.turn.transpose() * (p - self.origin)
    }

    fn world(&self, p: DVec3) -> DVec3 {
        self.origin + self.turn * p
    }
}

// ---------------------------------------------------------------- the peg and its pocket

/// Heights evened out, for where the surface dips below the film or the line has
/// sharp bends in height.
struct Dents {
    lo: DVec2,
    step: DVec2,
    list: Vec<f64>,
}

const DENTS: usize = 40;

impl Dents {
    fn at(&self, p: DVec2) -> f64 {
        let most = DVec2::splat(DENTS as f64 - 1.001);
        let q = ((p - self.lo) / self.step).clamp(DVec2::ZERO, most);
        let (x, y) = (q.x as usize, q.y as usize);
        let get = |x: usize, y: usize| self.list[y * DENTS + x];
        let row = |y: usize| get(x, y) + (get(x + 1, y) - get(x, y)) * q.x.fract();
        row(y) + (row(y + 1) - row(y)) * q.y.fract()
    }
}

/// Everything about a plug but the solids.
struct Plan<'a> {
    solid: &'a Manifold,
    frame: Frame,
    /// The line, in the frame, going left around the piece.
    edge: Vec<DVec3>,
    out: Vec<DVec3>,
    ring: Rings,
    dents: Option<Dents>,
    /// The peg where it starts.
    top: Rings,
    /// How far its sides lean in on the way down; negative if they lean out.
    lean: f64,
    depth: f64,
    gap: f64,
    /// Half the width of the shape where it is widest.
    half: f64,
    /// 1 if the peg goes in, -1 if it comes out.
    way: f64,
    /// The largest depth that leaves a wall below the pocket.
    most: f64,
}

/// The solid of the peg starts this far on the other side of the film. It only
/// keeps clear what joins it there, so it has to be taller than its pocket.
const ROOT: f64 = 1.5;

impl<'a> Plan<'a> {
    fn new(skin: &'a Skin, line: &Loop, out: DVec3, plug: &Plug) -> Result<Self, String> {
        let middle = line.points.iter().sum::<DVec3>() / line.points.len() as f64;
        let frame = Frame::new(middle, out);
        let mut both: Vec<(DVec3, DVec3)> =
            line.points.iter().zip(&line.out).map(|(p, o)| (frame.local(*p), *o)).collect();
        let flat = |both: &[(DVec3, DVec3)]| -> Vec<DVec2> {
            both.iter().map(|b| b.0.truncate()).collect()
        };
        if area(&flat(&both)) < 0.0 {
            both.reverse();
        }
        // Where the line runs straight up, its points are on top of each other.
        let mut kept: Vec<(DVec3, DVec3)> = Vec::new();
        for b in both {
            if kept.last().is_none_or(|k| k.0.truncate().distance(b.0.truncate()) > 0.05) {
                kept.push(b);
            }
        }
        let start = kept[0].0.truncate();
        while kept.len() > 3 && kept.last().is_some_and(|k| k.0.truncate().distance(start) < 0.05) {
            kept.pop();
        }
        let ring = flat(&kept);
        if ring.len() < 8 || area(&ring) < 2.0 {
            return Err("The line is too small to make a piece from.".into());
        }
        if crosses(&ring) {
            return Err("This line folds over itself, so the piece couldn't slide out. Draw one \
                        that is easier to look straight into."
                .into());
        }
        let half = widest(&ring);
        let (edge, out) = kept.into_iter().unzip();
        let mut plan = Self {
            solid: &skin.solid,
            frame,
            edge,
            out,
            top: vec![ring.clone()],
            ring: vec![ring],
            dents: None,
            lean: 0.0,
            depth: plug.depth,
            gap: plug.gap.max(0.05),
            half,
            way: if plug.flip { -1.0 } else { 1.0 },
            most: f64::INFINITY,
        };
        if !plug.flip {
            plan.dents = plan.find_dents()?;
        }
        plan.lean = plan.half * (1.0 - plug.taper);
        if plan.lean.abs() < 0.06 {
            plan.lean = 0.0;
        }
        Ok(plan)
    }

    /// Finds the room for it. Without this the peg is as wide as the line.
    fn fitted(mut self) -> Result<Self, String> {
        self.fit()?;
        self.most = self.room();
        Ok(self)
    }

    /// The height of the sheet that spans the line. It sags a little, so that
    /// it doesn't coincide with a flat surface.
    fn film(&self, p: DVec2) -> f64 {
        let deep = depth_in(&self.ring, p);
        self.span(p, deep) - (deep.max(0.0) * 0.25).min(0.25)
    }

    fn span(&self, p: DVec2, deep: f64) -> f64 {
        let n = self.edge.len();
        let at = |i: usize| self.edge[i % n];
        if deep < 1e-6 {
            // On or beyond the line: the height at its nearest point.
            let mut best = (f64::INFINITY, 0.0);
            for i in 0..n {
                let (a, b) = (at(i), at(i + 1));
                let along = (b - a).truncate();
                let t = (p - a.truncate()).dot(along) / along.length_squared().max(1e-18);
                let q = a.lerp(b, t.clamp(0.0, 1.0));
                let far = q.truncate().distance_squared(p);
                if far < best.0 {
                    best = (far, q.z);
                }
            }
            return best.1;
        }
        // Mean value coordinates: a smooth blend of all heights around it.
        let (mut sum, mut all) = (0.0, 0.0);
        for i in 0..n {
            let [a, b, c] = [i + n - 1, i, i + 1].map(|k| at(k).truncate() - p);
            let (ra, rb, rc) = (a.length(), b.length().max(1e-12), c.length());
            let mut w = 0.0;
            for (s, r, q) in [(a.perp_dot(b), ra, a), (b.perp_dot(c), rc, c)] {
                if s.abs() > 1e-12 {
                    w += (r - q.dot(b) / rb) / s;
                }
            }
            sum += w * at(i).z;
            all += w;
        }
        sum / all
    }

    fn find_dents(&self) -> Result<Option<Dents>, String> {
        let (lo, hi) = bounds(&self.ring);
        let step = (hi - lo) / (DENTS - 1) as f64;
        let size = (hi - lo).max_element();
        let mut most: f64 = 0.0;
        let mut list = vec![f64::NAN; DENTS * DENTS];
        for (i, slot) in list.iter_mut().enumerate() {
            let p = lo + step * DVec2::new((i % DENTS) as f64, (i / DENTS) as f64);
            let deep = depth_in(&self.ring, p);
            if deep < 0.1 {
                continue;
            }
            let film = self.span(p, deep);
            let from = self.frame.world(p.extend(film - 1e-4));
            let dent = match first(self.solid, from, -self.frame.turn.z_axis, size.max(10.0)) {
                Some((_, true)) => 0.0,
                Some((far, false)) => far,
                None if inside(self.solid, from) => 0.0,
                None => {
                    return Err("There is a hole inside this line, so a peg has nothing to go \
                                into."
                        .into());
                }
            };
            most = most.max(dent);
            *slot = film - dent;
        }
        let n = self.edge.len();
        let steep = (0..n).any(|i| {
            let by = self.edge[(i + 1) % n] - self.edge[i];
            by.z.abs() > by.truncate().length() * 0.7
        });
        if most < 0.02 && !steep {
            return Ok(None);
        }
        // Spread the known ones outwards, then even them out.
        for _ in 0..DENTS * 2 {
            let old = list.clone();
            for (i, slot) in list.iter_mut().enumerate().filter(|(i, _)| old[*i].is_nan()) {
                let near: Vec<f64> = beside(i).map(|j| old[j]).filter(|d| !d.is_nan()).collect();
                if !near.is_empty() {
                    *slot = near.iter().sum::<f64>() / near.len() as f64;
                }
            }
        }
        // Smooth enough that the peg and its pocket follow it alike.
        let rounds = (2.25 / (0.4 * step.max_element().powi(2))).ceil().clamp(3.0, 150.0);
        for _ in 0..rounds as usize {
            let old = list.clone();
            for (i, slot) in list.iter_mut().enumerate() {
                let (sum, count) = beside(i).fold((old[i], 1.0), |s, j| (s.0 + old[j], s.1 + 1.0));
                *slot = sum / count;
            }
        }
        Ok(Some(Dents { lo, step: step.max(DVec2::splat(1e-6)), list }))
    }

    /// Where the depth is measured from.
    fn floor(&self, p: DVec2) -> f64 {
        match &self.dents {
            Some(d) => d.at(p),
            None => self.span(p, depth_in(&self.ring, p)),
        }
    }

    /// The height `deep` below the floor, and `least` below the film, which sags.
    fn end(&self, p: DVec2, deep: f64, least: f64) -> f64 {
        let (floor, film) = (self.floor(p) * self.way - deep, self.film(p) * self.way - least);
        floor.min(film) * self.way
    }

    /// Space beside a sloping side, so that the gap is the same square to it.
    fn beside(&self) -> f64 {
        self.gap * (1.0 + (self.lean / self.depth).powi(2)).sqrt()
    }

    /// How deep the peg is at `d` mm inside its edge, and its pocket.
    fn peg_depth(&self, d: f64) -> f64 {
        if self.lean > 0.0 {
            self.depth.min(d.max(0.0) * self.depth / self.lean)
        } else {
            self.depth
        }
    }

    fn pocket_depth(&self, d: f64) -> f64 {
        let deep = self.depth + self.gap;
        if self.lean > 0.0 {
            deep.min((d + self.beside()).max(0.0) * self.depth / self.lean)
        } else {
            deep
        }
    }

    /// Makes the peg narrower than the line where the pocket would otherwise
    /// come out at the side.
    fn fit(&mut self) -> Result<(), String> {
        let n = self.edge.len();
        let ring = &self.ring[0];
        let beside = self.beside();
        let deep = self.depth + self.gap;
        let levels: Vec<f64> = (1..=8).map(|k| (deep * k as f64 / 8.0).max(0.3)).collect();
        let sideways: Vec<DVec2> = (0..n).map(|i| self.sideways(i)).collect();
        let mut inset: Vec<f64> = (0..n)
            .map(|i| {
                let (p, side) = (self.edge[i], sideways[i]);
                let way = self.frame.turn * side.extend(0.0);
                let floor = self.floor(p.truncate()).min(p.z);
                let back = self.half.min(6.0);
                let mut need: f64 = if self.way < 0.0 { WALL + self.gap } else { 0.0 };
                for &z in &levels {
                    let at = self.frame.world(DVec3::new(p.x, p.y, floor - self.way * z));
                    let limit = back + WALL + beside + 0.5;
                    // How far beyond the line the material goes, starting a little inside.
                    let far = (back + limit) / 2.0;
                    let middle = at + way * (limit - back) / 2.0;
                    let hits: Vec<(f64, bool)> = self
                        .solid
                        .ray_cast(mv(middle - way * far), mv(middle + way * far))
                        .iter()
                        .map(|h| (h.distance * far * 2.0 - back, dv(h.normal).dot(way) > 0.0))
                        .collect();
                    let whole = hits.is_empty() && inside(self.solid, at);
                    let leaves = |start: f64| {
                        let mut left = hits.iter().filter(|h| h.0 > -start).peekable();
                        // The next surface shows whether it starts inside, or else the last.
                        let within = match (left.peek(), hits.last()) {
                            (Some(next), _) => next.1,
                            (None, Some(last)) => !last.1,
                            (None, None) => whole,
                        };
                        if !within {
                            return None;
                        }
                        // Slits between parts that were joined are no harm.
                        while let Some(h) = left.next() {
                            match left.next() {
                                Some(next) if next.0 < h.0 + SLIT => {}
                                _ => return Some(h.0),
                            }
                        }
                        Some(limit)
                    };
                    let starts = [0.05, 0.4, 1.0, 2.0, 4.0, 6.0].into_iter().filter(|s| *s <= back);
                    let room = starts.into_iter().find_map(leaves).unwrap_or(-back);
                    // An edge that opens up like a plate's is thin only at the top.
                    let wall = if self.way < 0.0 { WALL } else { WALL.min(z * 0.35) };
                    let lean = self.lean * z.min(self.depth) / self.depth;
                    need = need.max(beside + wall - lean - room);
                }
                need.max(0.0)
            })
            .collect();
        if inset.iter().all(|s| *s < 0.15) {
            return Ok(());
        }
        // Go in gradually on both sides of a tight spot.
        for _ in 0..2 {
            for back in [false, true] {
                for k in 0..n * 2 {
                    let (i, j) = (k % n, (k + 1) % n);
                    let (i, j) = if back { (n - 1 - i, n - 1 - j) } else { (i, j) };
                    inset[j] = inset[j].max(inset[i] - ring[i].distance(ring[j]) * 0.5);
                }
            }
        }
        let moved: Vec<DVec2> = (0..n).map(|i| ring[i] - sideways[i] * inset[i]).collect();
        let shape = cross_section(&[moved]).intersection(&cross_section(&self.ring));
        // Take off thorns, which wouldn't print.
        let shape = cross_section(&grow(&grow(&rings_of(&shape, 9e9), -0.4, 9e9), 0.4, 9e9));
        let mut top = rings_of(&shape, self.step());
        top.retain(|r| area(r) > 3.0);
        if top.is_empty() {
            return Err("There is no room for a peg here, as the model is too narrow behind the \
                        line. Try less depth, or another place for the line."
                .into());
        }
        self.top = top;
        Ok(())
    }

    fn step(&self) -> f64 {
        let (lo, hi) = bounds(&self.ring);
        ((hi - lo).max_element() / 40.0).clamp(0.5, 1.5)
    }

    /// The largest depth that leaves enough below the pocket.
    fn room(&self) -> f64 {
        const ACROSS: usize = 24;
        let (lo, hi) = bounds(&self.top);
        let limit = self.depth + self.gap + WALL + 1.0;
        let mut most = f64::INFINITY;
        let grid = (0..ACROSS * ACROSS).map(|i| {
            let k = DVec2::new((i % ACROSS) as f64, (i / ACROSS) as f64) + 0.5;
            lo + (hi - lo) * k / ACROSS as f64
        });
        for p in grid.chain(grow(&self.top, -0.35, 1.5).into_iter().flatten()) {
            let d = depth_in(&self.top, p);
            if d < 0.3 {
                continue;
            }
            let from = self.frame.world(p.extend(self.floor(p) - self.way * 0.06));
            let way = self.frame.turn.z_axis * -self.way;
            let far = match leaves(self.solid, from, way, limit) {
                None if inside(self.solid, from) => continue,
                None => 0.0,
                Some((far, true)) => far + 0.06,
                // A rough surface has small dents that the floor doesn't follow.
                Some((dent, false)) if dent < 1.5 => {
                    let below = dent + 0.01;
                    match leaves(self.solid, from + way * below, way, limit) {
                        Some((far, true)) => far + below + 0.06,
                        Some((_, false)) => 0.0,
                        None => continue,
                    }
                }
                Some((_, false)) => 0.0,
            };
            let mut fits = far - WALL - self.gap;
            if self.lean > 0.0 {
                // The sloping sides end higher up, and may be thin near their edge.
                let deep = (far - WALL).max(far / 1.35);
                fits = fits.max(deep * self.lean / (d + self.beside()));
            }
            most = most.min(fits);
        }
        most
    }

    /// The outline at its far end.
    fn tip(&self) -> Rings {
        if self.lean == 0.0 { self.top.clone() } else { grow(&self.top, -self.lean, self.step()) }
    }

    /// The peg as a solid.
    fn peg(&self) -> Manifold {
        let step = self.step();
        let near = |p| self.film(p) + self.way * ROOT;
        if self.lean >= 0.0 {
            let folds = if self.lean > 0.0 { self.folds(&self.top, self.lean) } else { vec![] };
            return Net::new(&self.top, &folds, step).block(&self.frame, |p| {
                (near(p), self.end(p, self.peg_depth(depth_in(&self.top, p)), 0.05))
            });
        }
        self.flared(0.0, self.depth, |_| ROOT)
    }

    /// Lines around the inside of an outline, down to where the slope ends.
    fn folds(&self, outline: &[Vec<DVec2>], end: f64) -> Vec<Rings> {
        let count = (end / 1.5).ceil().max(1.0);
        let rings = (1..=count as usize)
            .map(|k| grow(outline, -end * k as f64 / count, self.step()));
        rings.take_while(|r| !r.is_empty()).collect()
    }

    /// A peg that gets wider on its way, or its pocket `beside` wider.
    fn flared(&self, beside: f64, deep: f64, root: impl Fn(DVec2) -> f64) -> Manifold {
        /// Lets the side start with a crisp edge.
        const CRISP: f64 = 0.05;
        let (out, step) = (-self.lean, self.step());
        let end = grow(&self.top, out + beside, step);
        let folds = [grow(&self.top, beside + CRISP, step), grow(&self.top, beside, step)];
        Net::new(&end, &folds, step).block(&self.frame, |p| {
            let d = depth_in(&self.top, p) + beside;
            let floor = self.floor(p);
            let near = if d > -CRISP / 2.0 {
                self.film(p) + self.way * root(p)
            } else {
                floor - self.way * (-d * self.depth / out).min(self.depth - 0.2)
            };
            (near, floor - self.way * deep)
        })
    }

    /// How far a pocket reaches beyond the film.
    fn rise(&self, p: DVec2) -> f64 {
        if depth_in(&self.ring, p) > 0.1 {
            // It only has to meet the sheet here, and must not weaken the foot of the peg.
            return 0.12;
        }
        // At the line it cuts through the surface. In a crease that may rise steeply
        // beside it, but where the line runs around a limb there is only the piece.
        let far = |i: &usize| self.ring[0][*i].distance_squared(p);
        let i = (0..self.edge.len()).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(0);
        let out = self.frame.turn.transpose() * self.out[i];
        if out.truncate().dot(self.sideways(i)) > 0.4 { 0.3 } else { 1.2 }
    }

    /// The way from a point of the line that leads away from the piece.
    fn sideways(&self, i: usize) -> DVec2 {
        let (ring, n) = (&self.ring[0], self.edge.len());
        -(ring[(i + 1) % n] - ring[(i + n - 1) % n]).perp().normalize_or(DVec2::X)
    }

    /// The pocket as a solid. It ends just short of where the peg starts.
    fn pocket(&self) -> Manifold {
        let step = self.step();
        let deep = self.depth + self.gap;
        if self.lean < 0.0 {
            return self.flared(self.beside(), deep, |p| self.rise(p));
        }
        let outline = grow(&self.top, self.gap, step);
        let folds = if self.lean > 0.0 {
            self.folds(&outline, deep * self.lean / self.depth - self.beside() + self.gap)
        } else {
            vec![]
        };
        Net::new(&outline, &folds, step).block(&self.frame, |p| {
            let d = depth_in(&self.top, p);
            let end = self.end(p, self.pocket_depth(d), 0.05 + self.gap * 2.0);
            (self.film(p) + self.way * self.rise(p), end)
        })
    }

    /// The film as a thin sheet that reaches `lip` out of the surface.
    fn sheet(&self, lip: f64) -> Manifold {
        // It sags within 1 mm of the line, and the pocket has to meet it there.
        let sag = [0.5, 1.0].map(|d| grow(&self.ring, -d, self.step()));
        let sag: Vec<Rings> = sag.into_iter().take_while(|r| !r.is_empty()).collect();
        let net = Net::new(&self.ring, &sag, self.step());
        let mut verts: Vec<DVec3> =
            net.points.iter().map(|p| self.frame.world(p.extend(self.film(*p)))).collect();
        let (n, count) = (verts.len() as u32, self.edge.len() as u32);
        for (p, out) in self.edge.iter().zip(&self.out) {
            verts.push(self.frame.world(*p) + *out * lip);
        }
        let mut tris = net.tris.clone();
        for i in 0..count {
            let j = (i + 1) % count;
            tris.push([i, n + i, n + j]);
            tris.push([i, n + j, j]);
        }
        let mut normals = vec![DVec3::ZERO; verts.len()];
        for t in &tris {
            let [a, b, c] = t.map(|i| verts[i as usize]);
            t.iter().for_each(|&i| normals[i as usize] += (b - a).cross(c - a));
        }
        let all = verts.len() as u32;
        let shift: Vec<DVec3> =
            normals.iter().map(|m| m.normalize_or(self.frame.turn.z_axis) * KERF / 2.0).collect();
        let low: Vec<DVec3> = verts.iter().zip(&shift).map(|(v, s)| *v - *s).collect();
        verts.iter_mut().zip(&shift).for_each(|(v, s)| *v += *s);
        verts.extend(low);
        let count_all = tris.len();
        tris.extend_from_within(..count_all);
        for t in &mut tris[count_all..] {
            *t = [t[0] + all, t[2] + all, t[1] + all];
        }
        for i in 0..count {
            let (a, b) = (n + i, n + (i + 1) % count);
            tris.push([b, a, a + all]);
            tris.push([b, a + all, b + all]);
        }
        solid(verts, tris)
    }
}

fn beside(i: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % DENTS, i / DENTS);
    [(0, 1), (2, 1), (1, 0), (1, 2)].into_iter().filter_map(move |(dx, dy)| {
        let (x, y) = ((x + dx).checked_sub(1)?, (y + dy).checked_sub(1)?);
        (x < DENTS && y < DENTS).then_some(y * DENTS + x)
    })
}

fn bounds(rings: &[Vec<DVec2>]) -> (DVec2, DVec2) {
    let start = (DVec2::INFINITY, DVec2::NEG_INFINITY);
    rings.iter().flatten().fold(start, |b, p| (b.0.min(*p), b.1.max(*p)))
}

/// Radius of the largest circle that fits, roughly.
fn widest(ring: &[DVec2]) -> f64 {
    const ACROSS: usize = 32;
    let rings = [ring.to_vec()];
    let (lo, hi) = bounds(&rings);
    let grid = (0..ACROSS * ACROSS).map(|i| {
        let k = DVec2::new((i % ACROSS) as f64, (i / ACROSS) as f64) + 0.5;
        lo + (hi - lo) * k / ACROSS as f64
    });
    let far = |p: DVec2| (depth_in(&rings, p), p);
    let best = grid.map(far).max_by(|a, b| a.0.total_cmp(&b.0));
    let mut best = best.unwrap_or((0.0, lo));
    let mut step = (hi - lo).max_element() / ACROSS as f64;
    while step > 1e-3 {
        let near = (0..8).map(|k| far(best.1 + DVec2::from_angle(TAU * k as f64 / 8.0) * step));
        match near.max_by(|a, b| a.0.total_cmp(&b.0)) {
            Some(n) if n.0 > best.0 => best = n,
            _ => step /= 2.0,
        }
    }
    best.0
}

/// Settings the UI may hand over halfway through typing.
fn sane(plug: &Plug) -> Plug {
    Plug {
        depth: plug.depth.clamp(SHALLOW, 500.0),
        taper: plug.taper.clamp(0.2, 1.2),
        gap: plug.gap.clamp(0.0, 5.0),
        flip: plug.flip,
    }
}

/// Lines to draw the body that will be made: pairs of points.
pub fn outline(skin: &Skin, line: &Loop, plug: &Plug) -> Vec<[DVec3; 2]> {
    let Ok(line) = prepare(skin, line, false) else { return vec![] };
    let out = way_out(skin, &line).0;
    let Ok(mut plan) = Plan::new(skin, &line, out, &sane(plug)) else { return vec![] };
    // One that doesn't fit is drawn as it was asked for.
    let _ = plan.fit();
    let mut lines = Vec::new();
    let mut draw = |rings: &Rings, height: &dyn Fn(DVec2) -> f64| {
        for ring in rings {
            let at: Vec<DVec3> =
                ring.iter().map(|p| plan.frame.world(p.extend(height(*p)))).collect();
            lines.extend((0..at.len()).map(|i| [at[i], at[(i + 1) % at.len()]]));
        }
    };
    let bottom = |p: DVec2| plan.floor(p) - plan.way * plan.depth;
    let tip = plan.tip();
    draw(&plan.top, &|p| plan.film(p));
    draw(&tip, &bottom);
    // Posts from the start to the closest place at the end.
    let ends: Vec<DVec2> = tip.iter().flatten().copied().collect();
    for ring in &plan.top {
        for k in 0..12 {
            let p = ring[k * ring.len() / 12];
            let far = |q: &&DVec2| q.distance_squared(p);
            if let Some(q) = ends.iter().min_by(|a, b| far(a).total_cmp(&far(b))) {
                lines.push([
                    plan.frame.world(p.extend(plan.film(p))),
                    plan.frame.world(q.extend(bottom(*q))),
                ]);
            }
        }
    }
    lines
}

/// Whether something of the body is above the piece, on its way out.
fn caught(plan: &Plan, sides: Option<&Sides>, piece: &Manifold) -> bool {
    /// Square millimetres in the way that don't matter.
    const LITTLE: f64 = 1.0;
    const ACROSS: usize = 24;
    let out = plan.frame.turn.z_axis;
    let imp = plan.solid.as_impl();
    let on = |t: usize| [0, 1, 2].map(|k| imp.halfedge[t * 3 + k].start_vert as usize);
    // Once it is past its own height it can go anywhere.
    let b = piece.bounding_box();
    let (lo, hi) = (dv(b.min), dv(b.max));
    let way = plan.depth + out.abs().dot(hi - lo);
    let blocked = |at: DVec3| {
        let mut start = 0.02;
        while start < way {
            let size = (way - start).min(4.0);
            let hits = plan.solid.ray_cast(mv(at + out * start), mv(at + out * (start + size)));
            let body = |t: usize| {
                sides.is_none_or(|s| on(t).iter().any(|v| s.corner[*v] == 2))
            };
            if hits.iter().any(|h| dv(h.normal).dot(out) < 0.0 && body(h.face_id as usize)) {
                return true;
            }
            start += size;
        }
        false
    };
    // Straight above the peg, and above all that is wider than it.
    let (lo, hi) = bounds(&plan.ring);
    let cell = (hi - lo) / ACROSS as f64;
    let mut area = 0.0;
    for i in 0..ACROSS * ACROSS {
        let k = DVec2::new((i % ACROSS) as f64, (i / ACROSS) as f64) + 0.5;
        let p = lo + cell * k;
        if depth_in(&plan.ring, p) > 0.2 && blocked(plan.frame.world(p.extend(plan.film(p)))) {
            area += cell.x * cell.y;
        }
    }
    let Some(sides) = sides else { return area > LITTLE };
    let mut faces: Vec<(DVec3, f64)> = Vec::new();
    for t in 0..imp.halfedge.len() / 3 {
        if imp.halfedge[t * 3].start_vert < 0 || on(t).iter().any(|v| sides.corner[*v] != 1) {
            continue;
        }
        let [a, b, c] = on(t).map(|v| dv(imp.vert_pos[v]));
        let up = (b - a).cross(c - a).dot(out) / 2.0;
        if up > 0.0 {
            faces.push(((a + b + c) / 3.0, up));
        }
    }
    let skip = (faces.len() / 1500).max(1);
    for (at, size) in faces.iter().step_by(skip) {
        if area > LITTLE {
            return true;
        }
        if blocked(*at) {
            area += size * skip as f64;
        }
    }
    area > LITTLE
}

/// The plan for a plug, or how deep one could be if this is too much.
fn plan_of<'a>(skin: &'a Skin, line: &Loop, out: DVec3, plug: &Plug) -> Result<Plan<'a>, String> {
    let plan = |depth: f64| Plan::new(skin, line, out, &Plug { depth, ..*plug });
    let first = plan(plug.depth)?.fitted();
    let mut most = match first {
        Ok(p) if p.most >= plug.depth - 0.01 => return Ok(p),
        Ok(ref p) => p.most,
        Err(_) => plug.depth * 0.75,
    };
    // Less depth leaves more at the sides, so what fits may change with it.
    for _ in 0..16 {
        most = ((most + 1e-6) * 10.0).floor() / 10.0;
        if most < SHALLOW {
            break;
        }
        match plan(most)?.fitted() {
            Ok(p) if p.most >= most - 0.01 => {
                return Err(format!(
                    "The pocket would break through the other side. The deepest that fits here \
                     is {most:.1} mm."
                ));
            }
            Ok(p) => most = p.most.min(most - 0.1),
            Err(_) => most *= 0.75,
        }
    }
    Err(match first {
        _ if plug.flip => {
            "The piece is too thin to take a pocket. Put the peg on the piece instead.".into()
        }
        Err(e) => e,
        _ => "The model is too thin here for a plug.".into(),
    })
}

/// Takes the piece inside a line out of the solid, with a peg on one of the
/// two and a pocket for it in the other.
pub fn cut(skin: &Skin, line: &Loop, plug: &Plug) -> Result<Plugged, String> {
    if !(plug.depth >= SHALLOW) {
        return Err(format!("Make the plug at least {SHALLOW} mm deep."));
    }
    let plug = sane(plug);
    // In a rough place, a line that bends less may do what the exact one can't.
    for soft in [false, true] {
        if let Some(made) = attempt(skin, &prepare(skin, line, soft)?, &plug)? {
            return Ok(made);
        }
    }
    Err("The piece still hangs on to the body somewhere outside this line. The line has to go \
         all the way around it."
        .into())
}

/// Cuts along a prepared line. None if the two sides still hang together.
fn attempt(skin: &Skin, line: &Loop, plug: &Plug) -> Result<Option<Plugged>, String> {
    let (out, sides) = way_out(skin, line);
    let plan = plan_of(skin, line, out, plug)?;
    let (peg, pocket) = (plan.peg(), plan.pocket());
    let failed = || "This shape couldn't be cut out. Try moving the line slightly.".to_string();
    if [&peg, &pocket].iter().any(|s| s.status() != Error::NoError || s.volume() < 0.5) {
        return Err(failed());
    }
    // All that is lost goes in one cut: the space around the peg, and a sheet
    // from there to the line. So both sides keep their surface as it was.
    let space = pocket.difference(&peg);
    let mut apart = None;
    for lip in [0.8, 2.5] {
        let tool = space.union(&plan.sheet(lip).difference(&peg));
        if tool.status() != Error::NoError {
            continue;
        }
        let left = skin.solid.difference(&tool);
        if left.status() != Error::NoError || left.is_empty() {
            continue;
        }
        // A rough surface may rise past a short lip and hold the two together.
        if let Some(found) = plan.sort(bodies(&left)) {
            apart = Some(found);
            break;
        }
    }
    let Some((piece, body)) = apart else { return Ok(None) };
    if piece.is_empty() || body.is_empty() {
        return Err(failed());
    }
    let whole = |list: Vec<Manifold>| {
        if list.len() == 1 { list[0].clone() } else { Manifold::compose(&list) }
    };
    let (piece, body) = (whole(piece), whole(body));
    let mut warnings = Vec::new();
    if plan.lean < 0.0 {
        warnings.push(
            "The peg is wider at the bottom, so it won't slide in or out. Use a taper of 1 or \
             less, unless it is to stay in place."
                .into(),
        );
    }
    if caught(&plan, sides.as_ref(), &piece) {
        warnings.push(
            "Part of the body is in the way of the piece, so it won't slide straight out.".into(),
        );
    }
    Ok(Some(Plugged { piece, body, warnings }))
}

/// The separate bodies of a solid, each with its hollows. Crumbs too small to
/// print are dropped.
fn bodies(solid: &Manifold) -> Vec<Manifold> {
    /// Cubic millimetres.
    const CRUMB: f64 = 0.5;
    let volume = |s: &Manifold| {
        let imp = s.as_impl();
        let base = dv(imp.vert_pos[0]);
        let size = |t: &[Halfedge]| {
            let [a, b, c] = [0, 1, 2].map(|k| dv(imp.vert_pos[t[k].start_vert as usize]) - base);
            a.dot(b.cross(c)) / 6.0
        };
        imp.halfedge.chunks_exact(3).filter(|t| t[0].start_vert >= 0).map(size).sum::<f64>()
    };
    let shells = solid.decompose().into_iter().filter(|s| !s.is_empty()).map(|s| (volume(&s), s));
    let (mut full, hollow): (Vec<_>, Vec<_>) = shells.partition(|s| s.0 > 0.0);
    full.retain(|s| s.0 > CRUMB);
    // The smallest body around a hollow is the one that has it.
    full.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut groups: Vec<Vec<Manifold>> = full.into_iter().map(|s| vec![s.1]).collect();
    for (_, h) in hollow {
        let at = dv(h.as_impl().vert_pos[0]);
        if let Some(group) = groups.iter_mut().find(|g| inside(&g[0], at)) {
            group.push(h);
        }
    }
    let whole = |g: Vec<Manifold>| if g.len() == 1 { g[0].clone() } else { Manifold::compose(&g) };
    groups.into_iter().map(whole).collect()
}

impl Plan<'_> {
    /// Sorts what the cut left into piece and body, or None if they still hang
    /// together.
    fn sort(&self, parts: Vec<Manifold>) -> Option<(Vec<Manifold>, Vec<Manifold>)> {
        // Places just inside the end of the peg, and just beyond its pocket.
        let (mut tips, mut below) = (Vec::new(), Vec::new());
        let (lo, hi) = bounds(&self.top);
        for i in 0..144 {
            let k = DVec2::new((i % 12) as f64, (i / 12) as f64) + 0.5;
            let p = lo + (hi - lo) * k / 12.0;
            let d = depth_in(&self.top, p);
            if d > 0.2 {
                let at = |z: f64| self.frame.world(p.extend(self.floor(p) - self.way * z));
                tips.push(at((self.peg_depth(d) - 0.1).max(0.05)));
                below.push(at(self.pocket_depth(d) + 0.1));
            }
        }
        let count = |part: &Manifold, list: &[DVec3]| {
            list.iter().filter(|p| inside(part, **p)).count()
        };
        let (mut piece, mut body) = (Vec::new(), Vec::new());
        for part in parts {
            let (a, b) = (count(&part, &tips), count(&part, &below));
            if a > 0 && b > 0 {
                return None;
            }
            // The peg belongs to the body when it is turned around.
            let own = if a == b {
                let b = part.bounding_box();
                let p = self.frame.local((dv(b.min) + dv(b.max)) / 2.0);
                depth_in(&self.ring, p.truncate()) > 0.0 && p.z > self.film(p.truncate())
            } else {
                (a > b) != (self.way < 0.0)
            };
            if own { piece.push(part) } else { body.push(part) }
        }
        Some((piece, body))
    }
}
