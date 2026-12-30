//! Keeps the eye out of the model. Its surface is like a wall for the eye, which
//! slides along it and never comes out on the other side.

use crate::view::{CLOSEST, Camera};
use glam::{DQuat, DVec3};
use seamcutter::pick::Picker;
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

/// The surfaces that show, each with how it is turned and where it is.
pub struct Walls(pub Vec<(Arc<Picker>, DQuat, DVec3)>);

/// The largest turn that is tried at once.
const TURN: f32 = 0.06;
/// The eye never comes closer than this part of where it was, to get past
/// something.
const SHARE: f64 = 0.35;
/// How much closer it goes at once to get in front of something.
const NEARER: f64 = 0.9;

impl Walls {
    /// Whether something is in the way between two points, or closer than
    /// `room` to the second.
    fn block(&self, from: DVec3, to: DVec3, room: f64) -> bool {
        let to = to + (to - from).normalize_or_zero() * 0.05;
        self.0.iter().any(|(picker, turn, at)| {
            let back = turn.inverse();
            let [from, to] = [from, to].map(|p| back * (p - at));
            picker.hit(from, to).is_some() || room > 0.0 && picker.near(to - room, to + room)
        })
    }

    /// How much room the eye can keep around it, without having more now.
    fn room(&self, eye: DVec3, held: DVec3) -> f64 {
        let most = (eye.distance(held) * 0.1).min(1.0);
        [1.0, 0.3, 0.1].map(|part| part * most).into_iter().find(|r| !self.block(eye, eye, *r)).unwrap_or(0.0)
    }

    /// Whether a point is inside of something solid. A surface that is open
    /// somewhere has no inside.
    fn holds(&self, p: DVec3) -> bool {
        self.0.iter().any(|(picker, turn, at)| {
            let p = turn.inverse() * (p - at);
            let ways = [DVec3::X, DVec3::Y, DVec3::Z];
            ways.into_iter().flat_map(|w| [w, -w]).all(|w| picker.depth_inside(p, w).is_some())
        })
    }

    /// How far it is out of everything that a point is inside of.
    fn way_out(&self, from: DVec3, way: DVec3) -> f64 {
        let mut gone = 0.0;
        // There may be another part right behind the first.
        for _ in 0..8 {
            let p = from + way * gone;
            if !self.holds(p) {
                break;
            }
            let depth = self.0.iter().filter_map(|(picker, turn, at)| {
                let back = turn.inverse();
                picker.depth_inside(back * (p - at), back * way)
            });
            let far = depth.fold(0.0, f64::max);
            // Not so close to it that only a bit shows.
            gone += far + 1.0 + far.min(8.0);
        }
        gone
    }
}

impl Camera {
    fn away(&self, from: DVec3) -> f64 {
        self.eye().as_dvec3().distance(from).max(1e-3)
    }

    /// Whether the eye can go from here to there.
    fn can_go(&self, to: &Camera, room: f64, walls: &Walls) -> bool {
        !walls.block(self.eye().as_dvec3(), to.eye().as_dvec3(), room)
    }

    /// Whether nothing is right in front of the eye that hides what is held. What
    /// is closer to that may well be a part of it, seen from the other side.
    fn is_open(&self, held: DVec3, walls: &Walls) -> bool {
        let eye = self.eye().as_dvec3();
        !walls.block(eye, eye.lerp(held, 0.5), 0.0)
    }

    /// Turns to where `goal` faces, around `held`. The eye comes closer to that
    /// where the model leaves no room, and goes back to `far` where it does.
    pub fn turn_among(&mut self, goal: [f32; 2], held: DVec3, far: f64, walls: &Walls) {
        let (yaw, pitch) = (goal[0] - self.yaw, goal[1] - self.pitch);
        // Held still, or already seen from straight above.
        if yaw == 0.0 && pitch == 0.0 {
            return;
        }
        let steps = (yaw.hypot(pitch) / TURN).ceil().clamp(1.0, 60.0);
        let (yaw, pitch) = (yaw / steps, pitch / steps);
        let give = yaw.hypot(pitch) as f64 * 0.6;
        let room = walls.room(self.eye().as_dvec3(), held);
        let least = (far * SHARE).max(CLOSEST as f64);
        // Where it can't go all the way it goes along the wall.
        let mut ways = [[yaw, pitch], [yaw, 0.0], [0.0, pitch]];
        if pitch.abs() > yaw.abs() {
            ways.swap(1, 2);
        }
        let open = self.is_open(held, walls);
        for _ in 0..steps as usize {
            let away = self.away(held);
            let turned = |way: &[f32; 2], to: f64| {
                let mut there = *self;
                there.turn_to(self.yaw + way[0], self.pitch + way[1], held);
                there.back_off(to - away, held);
                there
            };
            let fits = |from: &Camera, there: &Camera| {
                from.can_go(there, room, walls) && (!open || there.is_open(held, walls))
            };
            let bit = |way: &[f32; 2]| {
                (-5..=3).rev().find_map(|k: i32| {
                    let to = (away * (1.0 + give * k as f64)).min(far.max(away));
                    let there = turned(way, to);
                    (to >= least.min(away) && fits(self, &there)).then_some(there)
                })
            };
            // With room only much closer it first goes there, bit by bit.
            let closer = || {
                let list = std::iter::successors(Some(away * NEARER), |to| Some(to * NEARER));
                list.take_while(|to| *to >= least).find_map(|to| {
                    let near = turned(&[0.0; 2], to);
                    let there = turned(&ways[0], to);
                    (self.can_go(&near, 0.0, walls) && fits(&near, &there))
                        .then(|| turned(&[0.0; 2], away * NEARER))
                })
            };
            let along = || ways[1..].iter().filter(|w| **w != [0.0; 2]).find_map(bit);
            let Some(next) = bit(&ways[0]).or_else(closer).or_else(along) else { break };
            *self = next;
        }
    }

    /// Moves sideways to where `goal` is, as far as there is room.
    pub fn move_among(&mut self, goal: &Camera, held: DVec3, walls: &Walls) {
        let by = goal.target - self.target;
        let steps = (by.length() / (self.distance * 0.05)).ceil().clamp(1.0, 60.0);
        let by = by / steps;
        let room = walls.room(self.eye().as_dvec3(), held);
        let mut ways = [by, self.right() * by.dot(self.right()), self.up() * by.dot(self.up())];
        if ways[2].length() > ways[1].length() {
            ways.swap(1, 2);
        }
        for _ in 0..steps as usize {
            let next = ways.iter().find_map(|way| {
                let there = Camera { target: self.target + *way, ..*self };
                self.can_go(&there, room, walls).then_some(there)
            });
            let Some(next) = next else { break };
            *self = next;
        }
    }

    /// Goes nearer to `held` or farther away, until it is `times` as far. With
    /// something behind the eye, the view swings to where there is room.
    pub fn zoom_among(&mut self, times: f64, held: DVec3, walls: &Walls) {
        let scaled = |c: &Camera, times: f64| {
            let mut there = *c;
            there.back_off(c.away(held) * (times - 1.0), held);
            there
        };
        if times <= 1.0 {
            let there = scaled(self, times);
            if self.can_go(&there, 0.0, walls) {
                *self = there;
            }
            return;
        }
        let steps = (times.ln() / 0.06).ceil().clamp(1.0, 60.0);
        let times = (times.ln() / steps).exp();
        let room = walls.room(self.eye().as_dvec3(), held);
        for _ in 0..steps as usize {
            let open = self.is_open(held, walls);
            let there = scaled(self, times);
            if self.can_go(&there, room, walls) {
                *self = there;
                continue;
            }
            let swung = |angle: f32, i: usize, times: f64| {
                let (s, c) = (std::f32::consts::TAU * i as f32 / 16.0).sin_cos();
                let mut there = scaled(self, times);
                let pitch = (self.pitch + angle * s).clamp(-FRAC_PI_2, FRAC_PI_2);
                there.turn_to(self.yaw + angle * c / self.pitch.cos().max(0.2), pitch, held);
                let fits = self.can_go(&there, room, walls) && (!open || there.is_open(held, walls));
                fits.then_some(there)
            };
            let angles = [2.0_f32, 4.0, 7.0, 11.0, 16.0, 22.0, 30.0, 40.0, 52.0, 66.0, 80.0];
            let next = angles.into_iter().find_map(|angle| {
                let angle = angle.to_radians();
                (0..16).find_map(|i| {
                    let there = swung(angle, i, times)?;
                    // A large turn is made bit by bit.
                    let bit = if angle > 0.15 { swung(0.1, i, 1.0) } else { None };
                    Some(bit.unwrap_or(there))
                })
            });
            match next {
                Some(next) => *self = next,
                // Shut in all around.
                None => {
                    *self = there;
                    self.leave(held, walls);
                    return;
                }
            }
        }
    }

    /// Gets the eye out of the model if it is inside: closer to `held` if there
    /// is room in front of that, or else on backwards to the other side.
    pub fn leave(&mut self, held: DVec3, walls: &Walls) {
        let eye = self.eye().as_dvec3();
        if !walls.holds(eye) {
            return;
        }
        let way = (eye - held).normalize_or(self.back().as_dvec3());
        let (closer, away) = (walls.way_out(eye, -way), self.away(held));
        let fits = away - closer > (away * SHARE).max(CLOSEST as f64);
        self.back_off(if fits { -closer } else { walls.way_out(eye, way) }, held);
    }

    /// Whether nothing is in front of a point on the surface.
    pub fn sees(&self, p: DVec3, walls: &Walls) -> bool {
        let eye = self.eye().as_dvec3();
        !walls.block(eye, p + (eye - p).normalize_or_zero() * 0.5, 0.0)
    }

    /// Whether the eye is inside of the model.
    pub fn is_inside(&self, walls: &Walls) -> bool {
        walls.holds(self.eye().as_dvec3())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use seamcutter::mesh::Mesh;

    fn block(lo: DVec3, hi: DVec3) -> (Arc<Picker>, DQuat, DVec3) {
        let verts = (0..8).map(|i| {
            let pick = |bit: usize, a: f64, b: f64| if i >> bit & 1 == 1 { b } else { a };
            DVec3::new(pick(0, lo.x, hi.x), pick(1, lo.y, hi.y), pick(2, lo.z, hi.z))
        });
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let tris = quads.into_iter().flat_map(|[a, b, c, d]| [[a, b, c], [a, c, d]]).collect();
        let mesh = Mesh { verts: verts.collect(), tris, ..Default::default() };
        (Arc::new(Picker::new(&mesh)), DQuat::IDENTITY, DVec3::ZERO)
    }

    /// A shoe in front of a tall leg, looked at from the front.
    fn shoe() -> (Walls, Camera, DVec3) {
        let leg = block(DVec3::new(-10.0, 0.0, 0.0), DVec3::new(10.0, 20.0, 100.0));
        let shoe = block(DVec3::new(-10.0, -20.0, 0.0), DVec3::new(10.0, -0.01, 8.0));
        let held = DVec3::new(0.0, -10.0, 8.0);
        let camera = Camera { target: held.as_vec3(), distance: 40.0, yaw: 0.0, pitch: 0.5, flat: false };
        (Walls(vec![leg, shoe]), camera, held)
    }

    #[test]
    fn turning_into_the_model_goes_along_it() {
        let (walls, start, held) = shoe();
        for (yaw, pitch) in [(0.0, 1.5), (3.1, 0.8), (-3.1, 0.6), (2.0, 1.5), (0.0, -1.5), (6.0, 0.3)] {
            let mut camera = start;
            for _ in 0..80 {
                let before = camera;
                let goal = [camera.yaw + yaw / 40.0, (camera.pitch + pitch / 40.0).clamp(-FRAC_PI_2, FRAC_PI_2)];
                camera.turn_among(goal, held, 40.0, &walls);
                assert!(!camera.is_inside(&walls));
                assert!(before.eye().distance(camera.eye()) < 14.0);
                let away = camera.away(held);
                assert!((14.0 - 1e-3..40.01).contains(&away), "{away}");
            }
        }
        // Around the free side it isn't held up.
        let mut camera = start;
        camera.turn_among([1.2, 0.5], held, 40.0, &walls);
        assert!((camera.yaw - 1.2).abs() < 1e-3 && (camera.away(held) - 40.0).abs() < 1e-3);
    }

    #[test]
    fn it_stays_below_what_hangs_over_the_held_spot() {
        let (mut walls, start, held) = shoe();
        walls.0.push(block(DVec3::new(-15.0, -30.0, 38.0), DVec3::new(15.0, 0.0, 60.0)));
        let mut camera = start;
        for _ in 0..60 {
            let before = camera;
            camera.turn_among([0.0, (camera.pitch + 0.03).min(1.4)], held, 40.0, &walls);
            assert!(camera.sees(held, &walls) && !camera.is_inside(&walls));
            assert!(before.eye().distance(camera.eye()) < 8.0);
        }
        assert!((camera.pitch - 1.4).abs() < 1e-3 && camera.eye().z < 38.0);
        // Turning back it goes as far away again.
        for _ in 0..60 {
            camera.turn_among([0.0, (camera.pitch - 0.03).max(0.5)], held, 40.0, &walls);
        }
        assert!((camera.away(held) - 40.0).abs() < 0.1, "{}", camera.away(held));
    }

    #[test]
    fn zooming_out_swings_to_where_there_is_room() {
        let (mut walls, mut camera, held) = shoe();
        // Another leg close behind the eye.
        walls.0.push(block(DVec3::new(-10.0, -80.0, 0.0), DVec3::new(10.0, -60.0, 100.0)));
        for _ in 0..60 {
            let before = camera;
            camera.zoom_among(1.08, held, &walls);
            assert!(!camera.is_inside(&walls));
            assert!(before.can_go(&camera, 0.0, &walls));
        }
        assert!(camera.away(held) > 500.0, "{}", camera.away(held));
    }

    #[test]
    fn moving_stops_at_the_model() {
        let (walls, mut camera, held) = shoe();
        (camera.yaw, camera.pitch) = (std::f32::consts::FRAC_PI_2, 0.0);
        camera.target = Vec3::new(9.0, -30.0, 50.0);
        let goal = Camera { target: Vec3::new(9.0, 60.0, 50.0), distance: camera.distance, ..camera };
        camera.move_among(&goal, held, &walls);
        assert!(!camera.is_inside(&walls));
        camera.target = Vec3::new(-40.0, -30.0, 50.0);
        let goal = Camera { target: Vec3::new(-40.0, 60.0, 60.0), ..camera };
        camera.move_among(&goal, held, &walls);
        assert!(!camera.is_inside(&walls));
        assert!(camera.target.y < 0.0 && camera.target.z > 59.0, "{}", camera.target);
    }

    #[test]
    fn an_eye_inside_gets_out_on_the_near_side() {
        let (walls, mut camera, held) = shoe();
        camera.turn_to(3.14, 0.5, held);
        camera.back_off(-20.0, held);
        assert!(camera.is_inside(&walls));
        camera.leave(held, &walls);
        assert!(!camera.is_inside(&walls));
    }
}
