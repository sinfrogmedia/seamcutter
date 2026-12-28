//! Keys that are placed by hand on a seam: they stand on one side and sit in
//! a socket of the other, or lie loose between the two.

use crate::mesh::{dv, mv};
use serde::{Deserialize, Serialize};
use glam::{DMat3, DVec2, DVec3};
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error, OpType};
use std::f64::consts::TAU;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum KeyShape {
    Round,
    Box,
    Hex,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Key {
    pub shape: KeyShape,
    /// On the seam, in the coordinates of the model.
    pub at: DVec3,
    /// Square to the seam there, towards `above`.
    pub up: DVec3,
    /// Degrees about `up`.
    pub turn: f64,
    /// Width and length.
    pub size: [f64; 2],
    /// How far it reaches into the other side.
    pub depth: f64,
    /// Size of the tip compared with the base, 0.3 to 1.
    pub taper: f64,
    /// Space around it, also beyond the tip.
    pub gap: f64,
    /// Stand it on `above`, with the socket in `below`.
    pub flip: bool,
    /// A separate key, with sockets of `depth` in both sides.
    pub loose: bool,
}

pub struct Keyed {
    pub above: Vec<Manifold>,
    pub below: Vec<Manifold>,
    pub loose: Vec<Manifold>,
    pub warnings: Vec<String>,
}

/// How far it is sunk into a flat seam, so that it fuses with its own side.
const ROOT: f64 = 0.5;
/// The deepest it is sunk into a curved one.
const DEEPEST: f64 = 6.0;
/// How far above the seam a curved one may rise beside the key.
const RISE: f64 = 3.0;

/// Sizes the UI may hand over halfway through typing.
fn sane(key: &Key) -> Key {
    let up = key.up.normalize_or(DVec3::Z);
    Key {
        up,
        size: key.size.map(|s| s.max(0.2)),
        depth: key.depth.max(0.2),
        taper: key.taper.clamp(0.3, 1.0),
        gap: key.gap.max(0.0),
        ..*key
    }
}

/// Across, along, and the way the key points.
fn axes(key: &Key, way: DVec3) -> DMat3 {
    // Turned from the level direction, so that keys side by side agree.
    let level = DVec3::Z.cross(key.up);
    let level = if level.length() > 1e-3 { level.normalize() } else { DVec3::X };
    let (s, c) = key.turn.to_radians().sin_cos();
    let x = level * c + key.up.cross(level) * s;
    DMat3::from_cols(x, way.cross(x), way)
}

/// The outline of its base, grown by `gap`.
fn base(key: &Key, gap: f64) -> Vec<DVec2> {
    let half = DVec2::from(key.size) / 2.0;
    let round = |count: usize, half: DVec2| {
        (0..count).map(|i| DVec2::from_angle(TAU * i as f64 / count as f64) * half).collect()
    };
    match key.shape {
        KeyShape::Round => round(48, half + gap),
        KeyShape::Box => {
            let h = half + gap;
            vec![h, DVec2::new(-h.x, h.y), -h, DVec2::new(h.x, -h.y)]
        }
        KeyShape::Hex => {
            // The size is measured over its corners one way, its flats the other.
            let flat = (TAU / 6.0).sin();
            round(6, DVec2::new(half.x + gap / flat, (half.y + gap / flat) / flat))
        }
    }
}

/// How much wider a socket has to be for `gap` square to the sloping sides.
fn sideways(key: &Key) -> f64 {
    let lean = key.size[0].max(key.size[1]) / 2.0 * (1.0 - key.taper) / key.depth;
    key.gap * (1.0 + lean * lean).sqrt()
}

/// Size of the key at a height, compared with its base.
fn narrow(key: &Key, height: f64) -> f64 {
    1.0 + (key.taper - 1.0) * (height / key.depth).max(0.0)
}

/// The key, or its socket if `gap` is given. It starts `root` below the seam.
fn body(key: &Key, way: DVec3, root: f64, gap: Option<f64>) -> Manifold {
    let turn = axes(key, way);
    let (side, end) = gap.map_or((0.0, key.depth), |g| (sideways(key), key.depth + g));
    let mut points: Vec<Vec3> = Vec::new();
    let mut ring = |height: f64| {
        // Only the key itself gets narrower, not the space around it.
        let k = narrow(key, height);
        let slim = Key { size: key.size.map(|s| s * k), ..*key };
        points.extend(
            base(&slim, side).iter().map(|p| mv(key.at + turn * p.extend(height))),
        );
    };
    ring(-root);
    ring(0.0);
    ring(end);
    Manifold::hull(&points)
}

/// A loose key, narrower towards both ends.
fn double(key: &Key) -> Manifold {
    let turn = axes(key, key.up);
    let ring = |height: f64, k: f64| {
        let points = base(key, 0.0);
        points.into_iter().map(move |p| mv(key.at + turn * (p * k).extend(height)))
    };
    let mut points: Vec<Vec3> = ring(0.0, 1.0).collect();
    points.extend(ring(key.depth, key.taper));
    points.extend(ring(-key.depth, key.taper));
    Manifold::hull(&points)
}

/// The 12-ish lines to draw it.
pub fn outline(key: &Key) -> Vec<[DVec3; 2]> {
    let key = &sane(key);
    let way = if key.flip && !key.loose { -key.up } else { key.up };
    let turn = axes(key, way);
    let ring = base(key, 0.0);
    let at = |i: usize, height: f64| {
        let k = narrow(key, height.abs());
        key.at + turn * (ring[i % ring.len()] * k).extend(height)
    };
    // A round one needs more lines around it than from end to end.
    let (count, skip) = (ring.len(), if key.shape == KeyShape::Round { 2 } else { 1 });
    let posts = if key.shape == KeyShape::Round { count / 4 } else { 1 };
    let mut heights = vec![0.0, key.depth];
    if key.loose {
        heights.insert(0, -key.depth);
    }
    let mut lines = Vec::new();
    for h in &heights {
        lines.extend((0..count).step_by(skip).map(|i| [at(i, *h), at(i + skip, *h)]));
    }
    for pair in heights.windows(2) {
        lines.extend((0..count).step_by(posts).map(|i| [at(i, pair[0]), at(i, pair[1])]));
    }
    lines
}

/// The first surface on the way, as how far it is and whether it is met from inside.
pub(crate) fn first(solid: &Manifold, from: DVec3, way: DVec3, limit: f64) -> Option<(f64, bool)> {
    // The library looks at everything in the box around a ray, so go in steps.
    const STEP: f64 = 4.0;
    let mut start = 0.0;
    while start < limit {
        let size = STEP.min(limit - start);
        let hits = solid.ray_cast(mv(from + way * start), mv(from + way * (start + size)));
        if let Some(h) = hits.first() {
            return Some((start + h.distance * size, dv(h.normal).dot(way) > 0.0));
        }
        start += size;
    }
    None
}

/// Hollows thinner than this are left where parts were joined.
pub(crate) const SLIT: f64 = 0.4;

/// Like `first`, but goes on through slits, as they are no harm.
pub(crate) fn leaves(solid: &Manifold, from: DVec3, way: DVec3, limit: f64) -> Option<(f64, bool)> {
    const NEXT: f64 = 1e-6;
    let mut start = 0.0;
    loop {
        let (far, out) = first(solid, from + way * start, way, limit - start)?;
        let far = start + far;
        if !out {
            return Some((far, false));
        }
        match first(solid, from + way * (far + NEXT), way, SLIT) {
            Some((gap, false)) if far + gap + NEXT * 2.0 < limit => start = far + gap + NEXT * 2.0,
            _ => return Some((far, true)),
        }
    }
}

pub(crate) fn inside(solid: &Manifold, p: DVec3) -> bool {
    let b = solid.bounding_box();
    let (lo, hi) = (dv(b.min), dv(b.max));
    if p.cmplt(lo).any() || p.cmpgt(hi).any() {
        return false;
    }
    let way = DVec3::new(0.0123, 0.0271, 1.0).normalize();
    first(solid, p, way, (hi - lo).length() + 1.0).is_some_and(|h| h.1)
}

/// None if it fits inside the uncut model with `wall` mm to spare.
pub fn problem(solid: &Manifold, key: &Key, wall: f64) -> Option<String> {
    let key = &sane(key);
    let wall = wall.max(0.0);
    if !inside(solid, key.at) {
        return Some("The key has to be inside the model.".into());
    }
    let deep = key.depth + key.gap + wall;
    let ways: &[f64] = match (key.loose, key.flip) {
        (true, _) => &[1.0, -1.0],
        (false, false) => &[1.0],
        (false, true) => &[-1.0],
    };
    let ring: Vec<DVec2> = {
        // Corners matter most, and the middles of long sides.
        let ring = base(key, sideways(key) + wall);
        let count = ring.len();
        match key.shape {
            KeyShape::Round => ring.into_iter().step_by(2).collect(),
            _ => (0..count)
                .flat_map(|i| {
                    let (a, b) = (ring[i], ring[(i + 1) % count]);
                    [0.0, 0.25, 0.5, 0.75].map(|t| a.lerp(b, t))
                })
                .collect(),
        }
    };
    let mut room = f64::INFINITY;
    let mut tight = false;
    for &way in ways {
        let way = key.up * way;
        let turn = axes(key, way);
        // Up through the middle, and halfway to the sides.
        for p in ring.iter().step_by(3).map(|p| *p * 0.5).chain([DVec2::ZERO]) {
            let from = key.at + turn * p.extend(0.0);
            if let Some((far, _)) = leaves(solid, from, way, deep) {
                room = room.min(far - key.gap - wall);
            }
        }
        // Out to the sides, at several heights, and up along them.
        let root = if key.loose { 0.0 } else { -ROOT };
        let rest = [0.0, 0.25, 0.5, 0.75, 1.0].map(|h| h * key.depth);
        for height in std::iter::once(root).chain(rest) {
            let k = narrow(key, height);
            let middle = key.at + way * height;
            // Beyond a wall that the ray up the middle has already met.
            if height >= room + key.gap + wall {
                break;
            }
            tight |= ring.iter().any(|p| {
                let to = turn * (*p * k).extend(0.0);
                leaves(solid, middle, to.normalize_or(turn.x_axis), to.length()).is_some()
            });
        }
        for p in &ring {
            let from = key.at + turn * p.extend(0.0);
            let to = key.at + turn * (*p * narrow(key, key.depth)).extend(key.depth);
            let along = to - from;
            tight |= leaves(solid, from, along.normalize_or(way), along.length()).is_some();
        }
    }
    if room < key.depth {
        let most = (room * 10.0).floor() / 10.0;
        return Some(if most >= 0.5 {
            format!("The key is too deep here. The deepest that fits is {most:.1} mm.")
        } else {
            "The model is too thin here for a key.".into()
        });
    }
    tight.then(|| {
        "The key is too close to the surface here. Move it further in or make it smaller.".into()
    })
}

/// The part that a key stands on most, and how far it must be sunk to reach it.
fn stand(parts: &[Manifold], key: &Key, way: DVec3) -> Option<(usize, f64)> {
    let turn = axes(key, way);
    let ring = base(key, 0.0);
    let step = (ring.len() / 12).max(1);
    let foot: Vec<DVec3> = ring
        .iter()
        .step_by(step)
        .flat_map(|p| [0.35, 0.7, 0.98].map(|k| *p * k))
        .chain([DVec2::ZERO])
        .map(|p| key.at + turn * p.extend(RISE))
        .collect();
    let found = parts.iter().enumerate().filter_map(|(i, part)| {
        // How far below the seam's tangent the part begins, at each point.
        let downs: Vec<f64> = foot
            .iter()
            .filter_map(|p| match first(part, *p, -way, RISE + DEEPEST)? {
                // It rises beyond where the look down started.
                (_, true) => Some(-RISE),
                (far, false) => Some(far - RISE),
            })
            .collect();
        let sum: f64 = downs.iter().map(|d| d.max(0.0)).sum();
        let deepest = downs.iter().copied().fold(0.0, f64::max);
        (!downs.is_empty()).then_some((i, downs.len(), sum, deepest))
    });
    let best = found.min_by(|a, b| b.1.cmp(&a.1).then(a.2.total_cmp(&b.2)))?;
    Some((best.0, (best.3 + ROOT).min(DEEPEST)))
}

fn touching(a: &Manifold, b: &Manifold) -> bool {
    let (a, b) = (a.bounding_box(), b.bounding_box());
    dv(a.min).cmple(dv(b.max)).all() && dv(b.min).cmple(dv(a.max)).all()
}

/// Adds the keys to the halves of a cut. A key joins the part it stands on
/// most, and its socket is cut from every part of the other side.
pub fn apply(above: Vec<Manifold>, below: Vec<Manifold>, keys: &[Key]) -> Result<Keyed, String> {
    let mut sides = [above, below];
    let mut warnings: Vec<String> = Vec::new();
    let mut warn = |text: &str| {
        if !warnings.iter().any(|w| w == text) {
            warnings.push(text.into());
        }
    };
    let mut loose = Vec::new();
    // What to add to each part, and what to take from each side.
    let mut add = sides.each_ref().map(|s| vec![Vec::<Manifold>::new(); s.len()]);
    let mut take: [Vec<Manifold>; 2] = [vec![], vec![]];
    // Places inside each socket, to see whether it meets anything.
    let mut places: [Vec<Vec<DVec3>>; 2] = [vec![], vec![]];
    let mut room: Vec<Manifold> = Vec::new();
    for key in keys.iter().map(sane) {
        let sockets: Vec<(usize, Manifold)> = if key.loose {
            // They overlap at the seam, so that none of it is left between them.
            [(0, key.up), (1, -key.up)]
                .into_iter()
                .map(|(side, way)| {
                    let root = stand(&sides[1 - side], &key, way).map_or(ROOT, |s| s.1);
                    (side, body(&key, way, root, Some(key.gap)))
                })
                .collect()
        } else {
            let (own, way) = if key.flip { (0, -key.up) } else { (1, key.up) };
            let Some((part, root)) = stand(&sides[own], &key, way) else {
                warn("A key has nothing to stand on, so it was left out.");
                continue;
            };
            let mut made = body(&key, way, root, None);
            // Its root must not reach into the parts beside its own.
            for (i, other) in sides[own].iter().enumerate() {
                if i != part && touching(&made, other) {
                    made = made.difference(other);
                }
            }
            add[own][part].push(made);
            vec![(1 - own, body(&key, way, root, Some(key.gap)))]
        };
        let whole = Manifold::batch_boolean(
            &sockets.iter().map(|s| s.1.clone()).collect::<Vec<_>>(),
            OpType::Add,
        );
        if room.iter().any(|r| touching(r, &whole) && r.intersection(&whole).volume() > 1e-3) {
            warn("Two keys are so close together that they run into each other.");
        }
        room.push(whole);
        for (side, socket) in sockets {
            let way = if side == 0 { key.up } else { -key.up };
            let turn = axes(&key, way);
            let ring = base(&key, 0.0);
            let across = ring.iter().step_by((ring.len() / 8).max(1)).map(|p| *p * 0.5);
            let inner = across.chain([DVec2::ZERO]).flat_map(|p| {
                [0.1, 0.5, 0.9].map(|h| key.at + turn * (p * key.taper).extend(h * key.depth))
            });
            places[side].push(inner.collect());
            take[side].push(socket);
        }
        if key.loose {
            loose.push(double(&key));
        }
    }
    let mut met = take.each_ref().map(|t| vec![false; t.len()]);
    for side in 0..2 {
        for (i, part) in sides[side].iter_mut().enumerate() {
            let before = part.clone();
            // Sockets go first, or a key too close to one would lose its foot.
            let near: Vec<usize> =
                (0..take[side].len()).filter(|&k| touching(part, &take[side][k])).collect();
            for &k in &near {
                met[side][k] |= places[side][k].iter().any(|p| inside(part, *p));
            }
            if !near.is_empty() {
                let mut all = vec![part.clone()];
                all.extend(near.iter().map(|&k| take[side][k].clone()));
                *part = Manifold::batch_boolean(&all, OpType::Subtract);
            }
            if !add[side][i].is_empty() {
                let mut all = vec![part.clone()];
                all.append(&mut add[side][i]);
                *part = Manifold::batch_boolean(&all, OpType::Add);
            }
            if part.is_empty() && !before.is_empty() {
                return Err("A key is so big that nothing is left of a part around it.".into());
            }
            if part.status() != Error::NoError {
                return Err("The keys failed on this shape. Try moving them slightly.".into());
            }
        }
    }
    if met.iter().flatten().any(|m| !m) {
        warn("A key meets nothing on the other side.");
    }
    let [above, below] = sides;
    Ok(Keyed { above, below, loose, warnings })
}
