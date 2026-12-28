//! A small print to find the fit gap that suits a printer.

use crate::cut::mat;
use glam::{DMat3, DVec2, DVec3};
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error, OpType};
use std::f64::consts::TAU;

/// The joint to try out, in millimetres and degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    Peg { diameter: f64, depth: f64 },
    Recess { depth: f64, slope: f64 },
}

/// More sockets than this can't be told apart by their dots at a glance.
const MOST: usize = 8;
/// Cubic millimetres; 14 g of PLA, which has 1.24 g in a thousand of these.
const LIMIT: f64 = 11_300.0;
/// Material around and under a socket.
const WALL: f64 = 2.0;
const FLOOR: f64 = 1.2;
/// Dots are cut in, so that they are never in the way of the matching piece.
const DOT: f64 = 0.8;
const DOT_DEPTH: f64 = 0.6;
const DOT_STEP: f64 = 2.6;
const DOTS_IN_ROW: usize = 4;
/// Room for a full row of dots.
const ROW: f64 = DOT_STEP * (DOTS_IN_ROW - 1) as f64 + DOT * 2.0 + 1.0;
const APART: f64 = 5.0;

/// A plate with one socket for each gap, and one matching piece. Sockets are
/// marked with 1, 2, 3... dots in the order of the gaps. Everything lies flat
/// and prints without support. Joints too large for a small print are made
/// smaller, with the gaps as they are.
pub fn fit_test(fit: &Fit, gaps: &[f64]) -> Result<Vec<(String, Manifold)>, String> {
    if gaps.is_empty() || gaps.len() > MOST {
        return Err(format!("Choose between 1 and {MOST} gaps to try."));
    }
    if gaps.iter().any(|g| !(0.0..=2.0).contains(g)) {
        return Err("Gaps to try have to be between 0 and 2 mm.".into());
    }
    let (sizes, angle, steepest) = match *fit {
        Fit::Peg { diameter, depth } => ([diameter, depth], 0.0, 0.0),
        Fit::Recess { depth, slope } => ([depth, depth], slope, 60.0),
    };
    if sizes.iter().any(|s| !(0.5..=1000.0).contains(s)) {
        return Err("This joint is too small or too large to test.".into());
    }
    if !(0.0..=steepest).contains(&angle) {
        return Err("The walls of this joint lean too much to test.".into());
    }
    // The fit is the same all the way in, so there is no need to print it all.
    let fit = &match *fit {
        Fit::Peg { diameter, depth } => {
            Fit::Peg { diameter: diameter.min(25.0), depth: depth.min(10.0) }
        }
        Fit::Recess { depth, slope } => Fit::Recess { depth: depth.min(6.0), slope },
    };
    let mut scale: f64 = 1.0;
    loop {
        let (plate, piece) = match *fit {
            Fit::Peg { diameter, depth } => {
                // Depth goes first.
                pegs(diameter * scale.sqrt(), (depth * scale).max(depth.min(3.0)), gaps)
            }
            Fit::Recess { depth, slope } => {
                recesses((depth * scale).max(0.5), slope, (4.0 * scale.sqrt()).max(2.0), gaps)
            },
        };
        if [&plate, &piece].iter().any(|s| s.status() != Error::NoError || s.is_empty()) {
            return Err("A test for this joint couldn't be made. Try other sizes.".into());
        }
        if plate.volume() + piece.volume() <= LIMIT {
            let list: Vec<String> =
                gaps.iter().map(|g| format!("{}", (g * 1e3).round() / 1e3)).collect();
            let what = match fit {
                Fit::Peg { .. } => "peg",
                Fit::Recess { .. } => "step",
            };
            // Beside each other on the bed.
            let (a, b) = (plate.bounding_box(), piece.bounding_box());
            let shift = Vec3::new(a.min.x - b.min.x, a.min.y - APART - b.max.y, 0.0);
            return Ok(vec![
                (format!("Fit test sockets {} mm", list.join(", ")), plate),
                (format!("Fit test {what}"), piece.translate(shift)),
            ]);
        }
        scale *= 0.85;
        if scale < 0.02 {
            return Err("This test would be too large. Try fewer or smaller gaps.".into());
        }
    }
}

fn block(lo: DVec3, hi: DVec3) -> Manifold {
    let size = hi - lo;
    Manifold::cube(Vec3::new(size.x, size.y, size.z), false).translate(Vec3::new(lo.x, lo.y, lo.z))
}

/// The dots of socket `n`, counted from 0, in rows down from `top` around `x`.
fn dots(n: usize, x: f64, top: f64, surface: f64) -> Vec<Manifold> {
    (0..=n)
        .map(|i| {
            let row = i / DOTS_IN_ROW;
            let in_row = (n + 1 - row * DOTS_IN_ROW).min(DOTS_IN_ROW);
            let across = (i % DOTS_IN_ROW) as f64 - (in_row - 1) as f64 / 2.0;
            let y = top - DOT - DOT_STEP * row as f64;
            Manifold::cylinder(DOT_DEPTH + 1.0, DOT, DOT, 24).translate(Vec3::new(
                x + across * DOT_STEP,
                y,
                surface - DOT_DEPTH,
            ))
        })
        .collect()
}

/// Depth of the strip that the dots of `count` sockets need.
fn strip(count: usize) -> f64 {
    count.div_ceil(DOTS_IN_ROW) as f64 * DOT_STEP + 0.8
}

/// A plate with a socket every `pitch`, made by `socket` around the origin with
/// its opening at height 0, and dots in front.
fn plate(
    gaps: &[f64],
    half: f64,
    thick: f64,
    socket: impl Fn(f64) -> Manifold,
) -> Manifold {
    let pitch = (half * 2.0 + WALL).max(ROW);
    let front = half + WALL + strip(gaps.len());
    let lo = DVec3::new(-pitch / 2.0 - WALL / 2.0, -front, 0.0);
    let hi = DVec3::new(pitch * (gaps.len() as f64 - 0.5) + WALL / 2.0, half + WALL, thick);
    let mut all = vec![block(lo, hi)];
    for (i, gap) in gaps.iter().enumerate() {
        let x = pitch * i as f64;
        all.push(socket(*gap).translate(Vec3::new(x, 0.0, thick)));
        all.extend(dots(i, x, -half - WALL / 2.0, thick));
    }
    Manifold::batch_boolean(&all, OpType::Subtract)
}

fn most(gaps: &[f64]) -> f64 {
    gaps.iter().copied().fold(0.0, f64::max)
}

/// The same peg and hole as `cut` makes.
fn pegs(diameter: f64, depth: f64, gaps: &[f64]) -> (Manifold, Manifold) {
    const ROUND: i32 = 48;
    /// Lets the hole's tool stick out of the plate, for a clean opening.
    const OVER: f64 = 1.0;
    let r = diameter / 2.0;
    let hole = |gap: f64| {
        let deep = depth + gap;
        Manifold::cylinder(deep + OVER, r + gap, r + gap, ROUND)
            .translate(Vec3::new(0.0, 0.0, -deep))
    };
    let plate = plate(gaps, r + most(gaps), depth + most(gaps) + FLOOR, hole);
    let tip = (r * 0.25).min(depth * 0.25);
    let foot = 2.0;
    let piece = Manifold::batch_boolean(
        &[
            // Wide enough to stand and to hold.
            Manifold::cylinder(foot, (r + 2.0).max(5.0), (r + 2.0).max(5.0), 64),
            Manifold::cylinder(foot + depth - tip, r, r, ROUND),
            Manifold::cylinder(tip, r, r - tip, ROUND)
                .translate(Vec3::new(0.0, 0.0, foot + depth - tip)),
        ],
        OpType::Add,
    );
    (plate, piece)
}

/// A step like the one from `around`, with the outline of a rounded square.
/// `flat` is about half the width of its top.
fn recesses(depth: f64, slope: f64, flat: f64, gaps: &[f64]) -> (Manifold, Manifold) {
    const OVER: f64 = 0.5;
    let lean = slope.to_radians().tan();
    // From height `from` to `to`, where the walls are `gap` further out.
    let step = |gap: f64, from: f64, to: f64| {
        let ring = |z: f64| {
            let r = 1.5 + (depth + most(gaps) - z) * lean + gap;
            (0..48).map(move |i| {
                let way = DVec2::from_angle(TAU * (i as f64 + 0.5) / 48.0);
                let p = way.signum() * flat + way * r;
                Vec3::new(p.x, p.y, z)
            })
        };
        Manifold::hull(&ring(from).chain(ring(to)).collect::<Vec<_>>())
    };
    let wide = |gap: f64| flat + 1.5 + (depth + most(gaps)) * lean + gap;
    let plate = plate(gaps, wide(most(gaps)), depth + most(gaps) + FLOOR, |gap| {
        // It opens upwards, so the step goes in upside down.
        step(gap, -OVER, depth + gap).transform(&mat(FLIP, DVec3::ZERO))
    });
    let foot = 2.0;
    let half = wide(0.0) + WALL;
    let base = block(DVec3::new(-half, -half, 0.0), DVec3::new(half, half, foot));
    let piece = base.union(&step(0.0, -OVER, depth).translate(Vec3::new(0.0, 0.0, foot)));
    (plate, piece)
}

/// Half a turn about X.
const FLIP: DMat3 = DMat3::from_diagonal(DVec3::new(1.0, -1.0, -1.0));
