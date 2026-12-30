//! Seams drawn as a line over the view and cut straight through from there.

use crate::cut::Seam;
use serde::{Deserialize, Serialize};
use glam::{DVec2, DVec3};
use std::f64::consts::{PI, TAU};

/// Most points a finished path may have, so that drawing it stays cheap.
pub const MAX_POINTS: usize = 160;

/// A line on a plane facing the viewer. `view` holds that plane: its X points
/// right, its Y up and its normal back towards the viewer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrawnSeam {
    pub view: Seam,
    pub points: Vec<DVec2>,
    /// The line is a loop that cuts out what's inside it.
    pub closed: bool,
    /// Rounds the line between its points.
    pub smooth: bool,
    /// Space left between the two faces.
    pub gap: f64,
}

/// A drawn line made ready for cutting.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    /// The cutting line. Open lines are extended straight out past the model.
    pub points: Vec<DVec2>,
    /// Counter-clockwise outline of the "above" side. Starts with `points`.
    pub region: Vec<DVec2>,
    /// The way the "above" side pulls straight off, if it can. Without one
    /// the pieces interlock and only slide along the viewing direction.
    pub pull: Option<DVec2>,
}

impl DrawnSeam {
    /// The line through its points, rounded if asked for.
    pub fn curve(&self) -> Vec<DVec2> {
        let p = &self.points;
        let n = p.len();
        if !self.smooth || n < 3 {
            return p.clone();
        }
        let segments = if self.closed { n } else { n - 1 };
        let steps = (MAX_POINTS / segments).clamp(1, 12);
        let at = |i: isize| -> DVec2 {
            if self.closed {
                p[i.rem_euclid(n as isize) as usize]
            } else if i < 0 {
                p[0] * 2.0 - p[1]
            } else if i >= n as isize {
                p[n - 1] * 2.0 - p[n - 2]
            } else {
                p[i as usize]
            }
        };
        let mut out = Vec::with_capacity(segments * steps + 1);
        for s in 0..segments as isize {
            let q = [at(s - 1), at(s), at(s + 1), at(s + 2)];
            // Spacing knots by the root of distance avoids loops and overshoot.
            let mut t = [0.0; 4];
            for i in 1..4 {
                t[i] = t[i - 1] + q[i].distance(q[i - 1]).sqrt().max(1e-9);
            }
            for k in 0..steps {
                let x = t[1] + (t[2] - t[1]) * k as f64 / steps as f64;
                let mix = |a: DVec2, b: DVec2, ta: f64, tb: f64| {
                    a * ((tb - x) / (tb - ta)) + b * ((x - ta) / (tb - ta))
                };
                let a = [0, 1, 2].map(|i| mix(q[i], q[i + 1], t[i], t[i + 1]));
                let b = [0, 1].map(|i| mix(a[i], a[i + 1], t[i], t[i + 2]));
                out.push(mix(b[0], b[1], t[1], t[2]));
            }
        }
        if !self.closed {
            out.push(p[n - 1]);
        }
        out
    }

    /// Adds a point where `at` touches the line, if that is within `reach`.
    pub fn insert(&mut self, at: DVec2, reach: f64) -> bool {
        let curve = self.curve();
        let n = self.points.len();
        let segments = if self.closed { n } else { n - 1 };
        let count = if self.closed { curve.len() } else { curve.len() - 1 };
        let nearest = (0..count)
            .map(|i| {
                let (a, b) = (curve[i], curve[(i + 1) % curve.len()]);
                let t = ((at - a).dot(b - a) / (b - a).length_squared().max(1e-12)).clamp(0.0, 1.0);
                (i, a.lerp(b, t))
            })
            .min_by(|x, y| x.1.distance(at).total_cmp(&y.1.distance(at)));
        match nearest {
            Some((i, p)) if p.distance(at) <= reach && n < MAX_POINTS => {
                self.points.insert(i * segments / count + 1, p);
                true
            }
            _ => false,
        }
    }

    /// Prepares the line for a model that lies within `reach` of the view's
    /// origin.
    pub fn path(&self, reach: f64) -> Result<Path, String> {
        let mut points = self.curve();
        points.dedup_by(|a, b| a.distance(*b) < reach * 1e-6);
        if self.closed && points.len() > 1 && points[0].distance(*points.last().unwrap()) < reach * 1e-6 {
            points.pop();
        }
        if points.len() < if self.closed { 3 } else { 2 } {
            return Err("The line is too short. Draw it again.".into());
        }
        if self.closed {
            if crosses_itself(&points, true) {
                return Err("The loop crosses itself. Move its points or draw it again.".into());
            }
            if area(&points) < 0.0 {
                points.reverse();
            }
            return Ok(Path { region: points.clone(), points, pull: None });
        }

        // Set by the line as drawn, not by where its ends run on to.
        let across = (points[points.len() - 1] - points[0]).perp();
        let radius = points.iter().map(|p| p.length()).fold(reach, f64::max) * 2.2 + 1.0;
        let start = extend(&points, radius);
        points.reverse();
        let end = extend(&points, radius);
        points.reverse();
        points.insert(0, start);
        points.push(end);
        if crosses_itself(&points, false) {
            return Err(
                "The line crosses itself, or its ends would when they run on past the model. \
                 Move its points or draw it again."
                    .into(),
            );
        }
        // Close the left-hand side by going round a circle outside the model.
        let mut region = points.clone();
        let (from, to) = (end.to_angle(), start.to_angle());
        let sweep = (to - from).rem_euclid(TAU);
        let steps = (sweep / (PI / 12.0)).ceil() as usize;
        for i in 1..steps {
            region.push(DVec2::from_angle(from + sweep * i as f64 / steps as f64) * radius);
        }
        let pull = pull_direction(&points, across);
        Ok(Path { points, region, pull })
    }
}

/// Where the line's start would leave a circle if it carried on straight.
fn extend(points: &[DVec2], radius: f64) -> DVec2 {
    // Look a little way in, so a twitch at the very end doesn't set the course.
    let length: f64 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
    let start = points[0];
    let inner = points
        .iter()
        .find(|p| p.distance(start) >= length * 0.04)
        .unwrap_or(points.last().unwrap());
    let d = (start - *inner).normalize();
    let along = start.dot(d);
    start + d * (-along + (along * along + radius * radius - start.length_squared()).sqrt())
}

/// Picks the direction closest to straight across the line in which nothing
/// catches, or `None` when the line hooks round too far.
fn pull_direction(points: &[DVec2], across: DVec2) -> Option<DVec2> {
    const STEEPEST: f64 = 80.0 / 180.0 * PI;
    let across = across.try_normalize()?;
    let (lo, hi) = points
        .windows(2)
        .map(|w| across.angle_to((w[1] - w[0]).perp()))
        .fold((f64::MAX, f64::MIN), |(lo, hi), a| (lo.min(a), hi.max(a)));
    let (from, to) = (hi - STEEPEST, lo + STEEPEST);
    (from <= to).then(|| DVec2::from_angle(0f64.clamp(from, to)).rotate(across))
}

fn area(ring: &[DVec2]) -> f64 {
    (0..ring.len()).map(|i| ring[i].perp_dot(ring[(i + 1) % ring.len()])).sum::<f64>() / 2.0
}

fn crosses_itself(points: &[DVec2], closed: bool) -> bool {
    let n = points.len();
    let count = if closed { n } else { n - 1 };
    let segment = |i: usize| (points[i], points[(i + 1) % n]);
    (0..count).any(|i| {
        (i + 2..count).any(|j| {
            let neighbours = closed && i == 0 && j == count - 1;
            !neighbours && segments_cross(segment(i), segment(j))
        })
    })
}

fn segments_cross((a, b): (DVec2, DVec2), (c, d): (DVec2, DVec2)) -> bool {
    // Rounding makes pieces of one straight line look as if they crossed.
    if a.max(b).cmplt(c.min(d)).any() || c.max(d).cmplt(a.min(b)).any() {
        return false;
    }
    let side = |p: DVec2, q: DVec2, r: DVec2| (q - p).perp_dot(r - p);
    let (s1, s2) = (side(a, b, c), side(a, b, d));
    let (s3, s4) = (side(c, d, a), side(c, d, b));
    s1 * s2 <= 0.0 && s3 * s4 <= 0.0 && (s1 != s2 || s3 != s4)
}

/// Drops points that a freehand line doesn't need, keeping within `tolerance`
/// where possible and never more than `most` points.
pub fn simplify(points: &[DVec2], tolerance: f64, most: usize) -> Vec<DVec2> {
    fn keep(points: &[DVec2], first: usize, last: usize, tolerance: f64, out: &mut Vec<usize>) {
        let (a, b) = (points[first], points[last]);
        let far = (first + 1..last)
            .map(|i| {
                let t = ((points[i] - a).dot(b - a) / (b - a).length_squared().max(1e-12)).clamp(0.0, 1.0);
                (i, points[i].distance(a.lerp(b, t)))
            })
            .max_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((i, distance)) = far
            && distance > tolerance
        {
            keep(points, first, i, tolerance, out);
            out.push(i);
            keep(points, i, last, tolerance, out);
        }
    }
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut tolerance = tolerance;
    loop {
        let mut kept = vec![0];
        keep(points, 0, points.len() - 1, tolerance, &mut kept);
        kept.push(points.len() - 1);
        if kept.len() <= most {
            return kept.into_iter().map(|i| points[i]).collect();
        }
        tolerance *= 1.4;
    }
}

/// The part of a segment inside a rectangle centred on the origin.
pub fn clip(a: DVec2, b: DVec2, half: DVec2) -> Option<(DVec2, DVec2)> {
    let d = b - a;
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for i in 0..2 {
        if d[i].abs() < 1e-12 {
            if a[i].abs() > half[i] {
                return None;
            }
            continue;
        }
        let (x, y) = ((-half[i] - a[i]) / d[i], (half[i] - a[i]) / d[i]);
        from = from.max(x.min(y));
        to = to.min(x.max(y));
    }
    (from < to).then(|| (a + d * from, a + d * to))
}

/// Farthest a box's corners get from `origin`.
pub fn reach(lo: DVec3, hi: DVec3, origin: DVec3) -> f64 {
    (lo - origin).abs().max((hi - origin).abs()).length()
}
