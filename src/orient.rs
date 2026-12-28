//! Finds good ways up for printing.

use crate::check::{self, STEEP, share_below};
use crate::mesh::{Mesh, mv};
use glam::{DMat3, DQuat, DVec2, DVec3};
use manifold_rust::manifold::Manifold;

/// One way to lay a model on the bed.
#[derive(Clone, Copy, Debug)]
pub struct Way {
    /// Turn it by this, then let it down onto the bed.
    pub rotation: DQuat,
    /// Square millimetres of overhang that need support.
    pub support: f64,
    /// Square millimetres that touch the bed.
    pub contact: f64,
    pub height: f64,
}

/// What is needed of each triangle to try many ways up.
struct Face {
    normal: DVec3,
    area: f64,
    corners: [DVec3; 3],
}

struct Model {
    faces: Vec<Face>,
    /// Corners of the hull.
    hull: Vec<DVec3>,
    /// Centre of mass.
    middle: DVec3,
    surface: f64,
    volume: f64,
    span: f64,
}

/// Good ways to lay it on the bed, best first, up to `most`, clearly different
/// from each other. Ones that don't fit the bed come last. The way it stands
/// now is always considered.
pub fn ways(mesh: &Mesh, bed: DVec3, most: usize) -> Vec<Way> {
    /// The cosine of the least angle between two ways up.
    const APART: f64 = 0.9;
    /// The same, for ways that come out alike, as all round a cylinder.
    const ALIKE: f64 = 0.2;
    if mesh.tris.is_empty() || most == 0 {
        return vec![];
    }
    let hull = Mesh::from_solid(&Manifold::hull(
        &mesh.verts.iter().map(|v| mv(*v)).collect::<Vec<_>>(),
    ));
    let model = Model::new(mesh, &hull);
    let downs = candidates(&model, &hull);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    let mut scored: Vec<(f64, bool, bool, DVec3, DQuat)> = std::thread::scope(|s| {
        let (model, downs) = (&model, &downs);
        let jobs: Vec<_> = (0..workers)
            .map(|w| {
                s.spawn(move || {
                    let mine = downs.iter().enumerate().skip(w).step_by(workers);
                    mine.map(|(i, &down)| {
                        let (rotation, fits) = model.place(down, bed);
                        // Staying as it is wins when nothing is really better.
                        let (cost, sound) = model.cost(down);
                        let cost = cost - if i == 0 { 0.02 } else { 0.0 };
                        (cost, fits, sound, down, rotation)
                    })
                    .collect::<Vec<_>>()
                })
            })
            .collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
    });
    scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.total_cmp(&b.0)));
    // Nobody wants it on a point or about to fall over, unless there is no choice.
    let choice = [true, false].map(|fits| scored.iter().any(|w| w.1 == fits && w.2));
    scored.retain(|w| w.2 || !choice[!w.1 as usize]);
    let mut out: Vec<(DVec3, Way)> = Vec::new();
    for (_, _, _, down, rotation) in scored {
        if out.len() == most {
            break;
        }
        if out.iter().any(|(d, _)| d.dot(down) > APART) {
            continue;
        }
        let report = check::stand(mesh, rotation);
        let way = Way {
            rotation,
            support: report.support,
            contact: report.contact,
            height: report.size.z,
        };
        let near = |a: f64, b: f64| (a - b).abs() <= a.max(b) * 0.02 + 0.01;
        let alike = |o: &Way| {
            near(o.support, way.support) && near(o.contact, way.contact) && near(o.height, way.height)
        };
        if !out.iter().any(|(d, o)| d.dot(down) > ALIKE && alike(o)) {
            out.push((down, way));
        }
    }
    out.into_iter().map(|(_, way)| way).collect()
}

/// Directions worth trying as down. The first is the way it stands now, made
/// level if that takes next to nothing.
fn candidates(model: &Model, hull: &Mesh) -> Vec<DVec3> {
    const FLATS: usize = 60;
    const FACES: usize = 20;
    /// Directions this close come to the same, but only one is exactly flat.
    const SAME: f64 = 0.01;
    let mut out = vec![DVec3::NEG_Z];
    let mut add = |down: DVec3| {
        if out.iter().all(|o| o.distance(down) > SAME) {
            out.push(down);
        }
    };
    // What it can lie on goes first, as that is exact.
    let flats = flats(hull, FLATS);
    flats.iter().for_each(|f| add(*f));
    [DVec3::Z, DVec3::X, DVec3::NEG_X, DVec3::Y, DVec3::NEG_Y].into_iter().for_each(&mut add);
    // Large faces that something sticks out of, as pegs do from a cut, are best
    // on top, or upright.
    let mut kinds: Vec<(DVec3, f64)> = Vec::new();
    let mut bins = std::collections::HashMap::<[i32; 3], (DVec3, f64)>::new();
    for f in &model.faces {
        let bin = bins.entry((f.normal * 8.0).round().as_ivec3().to_array()).or_default();
        bin.0 += f.normal * f.area;
        bin.1 += f.area;
    }
    kinds.extend(bins.into_values());
    kinds.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.x.total_cmp(&b.0.x)));
    for (sum, _) in kinds.into_iter().take(FACES) {
        if let Some(normal) = sum.try_normalize() {
            add(-normal);
        }
    }
    // It may stand a hair off level now. Rounding in STL files is less than this.
    let level = flats.iter().find(|f| (1e-6..SAME).contains(&f.distance(DVec3::NEG_Z)));
    out[0] = level.copied().unwrap_or(DVec3::NEG_Z);
    out
}

/// The way out of the largest flat faces of a hull.
fn flats(hull: &Mesh, most: usize) -> Vec<DVec3> {
    /// Corners this close to a plane are on it, as STL files are only exact to
    /// about a hundredth of this.
    const LEVEL: f64 = 1e-3;
    let next = hull.neighbours();
    let cross = |i: usize| {
        let [a, b, c] = hull.tris[i].map(|v| hull.verts[v as usize]);
        (b - a).cross(c - a)
    };
    let mut order: Vec<usize> = (0..hull.tris.len()).collect();
    order.sort_by(|&a, &b| hull.area(b).total_cmp(&hull.area(a)));
    let mut done = vec![false; hull.tris.len()];
    let mut out: Vec<(f64, DVec3)> = Vec::new();
    for start in order {
        let Some(normal) = cross(start).try_normalize().filter(|_| !done[start]) else { continue };
        let level = hull.verts[hull.tris[start][0] as usize].dot(normal);
        done[start] = true;
        let mut list = vec![start];
        let mut at = 0;
        while let Some(&t) = list.get(at) {
            at += 1;
            for &n in next[t].iter().filter(|&&n| n != usize::MAX) {
                let on = |v: u32| (hull.verts[v as usize].dot(normal) - level).abs() < LEVEL;
                if !done[n] && hull.tris[n].iter().all(|&v| on(v)) {
                    done[n] = true;
                    list.push(n);
                }
            }
        }
        // Together they give the direction far more exactly than one triangle.
        let sum: DVec3 = list.iter().map(|&t| cross(t)).sum();
        out.push((sum.length(), sum.normalize()));
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().take(most).map(|f| f.1).collect()
}

impl Model {
    fn new(mesh: &Mesh, hull: &Mesh) -> Self {
        let (lo, hi) = mesh.bounds();
        let centre = (lo + hi) / 2.0;
        let (mut faces, mut middle) = (Vec::with_capacity(mesh.tris.len()), DVec3::ZERO);
        let (mut surface, mut volume) = (0.0, 0.0);
        for t in &mesh.tris {
            let corners = t.map(|i| mesh.verts[i as usize]);
            let [a, b, c] = corners.map(|v| v - centre);
            let part = a.dot(b.cross(c)) / 6.0;
            volume += part;
            middle += (a + b + c) / 4.0 * part;
            let cross = (b - a).cross(c - a);
            let twice = cross.length();
            if twice > 0.0 {
                surface += twice / 2.0;
                faces.push(Face { normal: cross / twice, area: twice / 2.0, corners });
            }
        }
        let size = (hi - lo).max_element().powi(3);
        // Without a proper volume, the middle of the box has to do.
        middle = if volume > size * 1e-6 { centre + middle / volume } else { centre };
        // A flat shape has no hull.
        let hull = if hull.verts.is_empty() { mesh.verts.clone() } else { hull.verts.clone() };
        let volume = volume.max(size * 1e-6);
        Self { faces, hull, middle, surface, volume, span: (hi - lo).length() }
    }

    /// How bad it is to print with `down` on the bed, and whether it stands
    /// there by itself.
    fn cost(&self, down: DVec3) -> (f64, bool) {
        /// Square millimetres; less than this doesn't hold on to the bed.
        const LEAST: f64 = 5.0;
        let depth = |p: DVec3| p.dot(down);
        let (top, floor) = self.hull.iter().fold((f64::MAX, f64::MIN), |(lo, hi), v| {
            let d = depth(*v);
            (lo.min(d), hi.max(d))
        });
        let (mut contact, mut support, mut filled) = (0.0, 0.0, 0.0);
        for f in &self.faces {
            let facing = f.normal.dot(down);
            if facing <= 0.0 {
                continue;
            }
            let height = f.corners.map(|c| floor - depth(c));
            let on = share_below(height, check::FIRST_LAYER);
            contact += f.area * facing * on;
            if facing > STEEP && on < 1.0 {
                let area = f.area * (1.0 - on);
                support += area;
                filled += area * facing * (height.iter().sum::<f64>() / 3.0);
            }
        }
        let height = floor - top;
        // What it stands on, supports aside.
        let (u, v) = down.any_orthonormal_pair();
        let flat = |p: DVec3| DVec2::new(p.dot(u), p.dot(v));
        let feet = self.hull.iter().filter(|p| floor - depth(**p) < check::FIRST_LAYER);
        let base = hull2(feet.map(|p| flat(*p)).collect());
        let reach = room(&base, flat(self.middle));
        let steady = (reach / (0.25 * (floor - depth(self.middle))).max(1e-9)).clamp(0.0, 1.0);
        let grip = (contact / (0.15 * self.volume.powf(2.0 / 3.0))).min(1.0);
        let cost = 15.0 * filled / self.surface.max(1e-9).powf(1.5)
            + support / self.surface.max(1e-9)
            + 0.15 * height / self.span.max(1e-9)
            + 0.3 * (1.0 - steady)
            + 0.3 * (1.0 - grip)
            // It would fall over, or stands on a point.
            + if reach <= 0.0 { 0.3 } else { 0.0 };
        // Small things have less to hold on to.
        let least = LEAST.min(self.volume.powf(2.0 / 3.0) * 0.05);
        (cost, reach > 0.0 && contact >= least)
    }

    /// The turn that puts `down` on the bed, turned on the spot so that it
    /// fits if it can. Also tells whether it does.
    fn place(&self, down: DVec3, bed: DVec3) -> (DQuat, bool) {
        let stay = down == DVec3::NEG_Z;
        let tip = if stay { DQuat::IDENTITY } else { onto_bed(down) };
        let m = DMat3::from_quat(tip);
        let turned: Vec<DVec3> = self.hull.iter().map(|p| m * *p).collect();
        let (lo, hi) = turned.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
            (lo.min(p.z), hi.max(p.z))
        });
        let low = hi - lo <= bed.z + 1e-6;
        let ring = hull2(turned.iter().map(|p| p.truncate()).collect());
        let size = |yaw: f64| {
            let turn = DVec2::from_angle(yaw);
            let (lo, hi) = ring.iter().fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |(lo, hi), p| {
                let p = turn.rotate(*p);
                (lo.min(p), hi.max(p))
            });
            hi - lo
        };
        // Above 1 when it sticks out.
        let fill = |yaw: f64| {
            let s = size(yaw);
            ((s.x - 1e-6) / bed.x).max((s.y - 1e-6) / bed.y)
        };
        if stay && fill(0.0) <= 1.0 {
            return (tip, low);
        }
        // Square with the bed along one of its sides looks tidiest.
        let sides: Vec<f64> = (0..ring.len())
            .flat_map(|i| {
                let side = ring[(i + 1) % ring.len()] - ring[i];
                let yaw = -side.to_angle();
                [yaw, yaw + std::f64::consts::FRAC_PI_2]
            })
            .collect();
        let area = |yaw: f64| size(yaw).element_product();
        let tidy = sides
            .iter()
            .copied()
            .filter(|&yaw| fill(yaw) <= 1.0)
            .min_by(|&a, &b| area(a).total_cmp(&area(b)).then(fill(a).total_cmp(&fill(b))));
        let yaw = tidy.unwrap_or_else(|| {
            // Long things may still fit from corner to corner.
            let best = |list: &mut dyn Iterator<Item = f64>| {
                list.min_by(|&a, &b| fill(a).total_cmp(&fill(b))).unwrap()
            };
            let rough = best(&mut (0..180).map(|i| (i as f64).to_radians()));
            best(&mut (-50..=50).map(|i| rough + (i as f64 * 0.02).to_radians()))
        });
        // Turn by the least that does the same.
        let half = std::f64::consts::PI;
        let yaw = yaw - (yaw / half).round() * half;
        ((DQuat::from_rotation_z(yaw) * tip).normalize(), low && fill(yaw) <= 1.0)
    }
}

/// The turn that brings `down` to point at the bed, exact to the last digits
/// where `from_rotation_arc` rounds small angles away.
fn onto_bed(down: DVec3) -> DQuat {
    let over = DQuat::from_xyzw(1.0, 0.0, 0.0, 0.0);
    let (from, first) = if down.z > 0.0 {
        (DVec3::new(down.x, -down.y, -down.z), over)
    } else {
        (down, DQuat::IDENTITY)
    };
    let axis = from.cross(DVec3::NEG_Z);
    let arc = DQuat::from_xyzw(axis.x, axis.y, axis.z, 1.0 - from.z).normalize();
    (arc * first).normalize()
}

/// The outline around points, counterclockwise.
fn hull2(mut points: Vec<DVec2>) -> Vec<DVec2> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let mut out: Vec<DVec2> = Vec::new();
    for back in [false, true] {
        let first = out.len();
        let mut add = |p: DVec2| {
            while out.len() >= first + 2 {
                let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
                if (b - a).perp_dot(p - b) > 0.0 {
                    break;
                }
                out.pop();
            }
            out.push(p);
        };
        if back {
            points.iter().rev().for_each(|p| add(*p));
        } else {
            points.iter().for_each(|p| add(*p));
        }
        out.pop();
    }
    out
}

/// How far inside an outline a point is; not above 0 when it's outside.
fn room(ring: &[DVec2], p: DVec2) -> f64 {
    if ring.len() < 3 {
        return 0.0;
    }
    (0..ring.len())
        .map(|i| {
            let side = (ring[(i + 1) % ring.len()] - ring[i]).normalize_or_zero();
            side.perp_dot(p - ring[i])
        })
        .fold(f64::INFINITY, f64::min)
}
