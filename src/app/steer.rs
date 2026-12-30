//! Turning, moving and zooming the view. All of it goes by the spot under the
//! pointer, so that the model follows the hand however near it is.

use super::*;
use crate::view::Projector;
use crate::walls::Walls;
use eframe::egui::{PointerButton, Pos2, Rect, Response};

/// Seconds without scrolling after which another spot may be zoomed to.
const PAUSE: f64 = 0.25;

/// What the pointer holds on to.
#[derive(Default)]
pub(super) struct Grip {
    /// While the button is down.
    drag: Option<DVec3>,
    /// While the wheel turns: the spot, where the pointer was, and when.
    wheel: Option<(DVec3, Pos2, f64)>,
    /// What was done to the view, until the eye was kept out of the model.
    moved: Option<Moved>,
    /// How far the eye is from what it turns around where there is room.
    far: f64,
    /// How many times closer than that it had to come. The next turn goes back.
    pressed: f64,
}

/// How the view is changed by hand.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Hand {
    Turn,
    Pan,
    Zoom,
    /// Going to a side of the cube, which it has to reach.
    Side,
}

struct Moved {
    how: Hand,
    before: Camera,
    held: DVec3,
}

impl App {
    /// The spot under the pointer. Beside the model it is as far away as that.
    fn spot_at(&self, projector: &Projector, at: Pos2, hit: Option<DVec3>) -> DVec3 {
        if let Some(hit) = hit {
            return hit;
        }
        let target = self.camera.target.as_dvec3();
        let near = bounds(self.project.pieces.iter().filter(|p| p.visible))
            .map_or(target, |(lo, hi)| target.clamp(lo, hi));
        let (from, to) = projector.ray(at);
        let back = self.camera.back().as_dvec3();
        let way = (to - from).normalize_or(-back);
        // Nearly beside or behind the eye there is nothing to hold on to.
        let deep = self.camera.depth(near).max(self.camera.distance as f64 * 0.05);
        let start = self.camera.depth(from);
        from + way * ((deep - start) / -way.dot(back)).max(0.0)
    }

    /// Turns the view while it is dragged, if `turning`, or moves it with the
    /// middle button or Shift. `hit` finds the model under a point.
    pub(super) fn drag_view(
        &mut self,
        response: &Response,
        projector: &Projector,
        (rect, clear): (Rect, Rect),
        (turning, shift): (bool, bool),
        hit: impl Fn(&Self, Pos2) -> Option<DVec3>,
    ) {
        let moving = response.dragged_by(PointerButton::Middle) || (response.dragged() && shift);
        if !moving && !turning {
            self.grip.drag = None;
            return;
        }
        let d = response.drag_delta();
        let held = self.grip.drag.filter(|_| !response.drag_started());
        let spot = match (held, response.interact_pointer_pos()) {
            (Some(spot), _) => spot,
            (None, Some(at)) => {
                let at = at - d;
                let found = hit(self, at);
                // Beside the model, it turns around what is in the middle.
                let middle = if found.is_none() && !moving { hit(self, clear.center()) } else { None };
                let spot = middle.unwrap_or_else(|| {
                    let at = if moving || found.is_some() { at } else { clear.center() };
                    self.spot_at(projector, at, found)
                });
                self.camera.look_as_far_as(spot);
                spot
            }
            (None, None) => return,
        };
        self.grip.drag = Some(spot);
        self.hand(if moving { Hand::Pan } else { Hand::Turn }, spot, held.is_none());
        if moving {
            self.camera.pan(d.x, d.y, rect.height(), spot);
        } else {
            self.camera.orbit(d.x, d.y, spot);
        }
    }

    /// What is under the pointer, or else the part of the model that shows
    /// closest to it.
    fn closest_spot(
        &self,
        at: Pos2,
        view: Rect,
        hit: &impl Fn(&Self, Pos2) -> Option<DVec3>,
    ) -> Option<DVec3> {
        const WAYS: usize = 24;
        let around = |far: f32| {
            (0..WAYS).filter_map(move |i| {
                let to = at + egui::Vec2::angled(std::f32::consts::TAU * i as f32 / WAYS as f32) * far;
                view.contains(to).then(|| hit(self, to)).flatten()
            })
        };
        let rings = std::iter::successors(Some(8.0_f32), |far| Some(far * 1.4));
        let mut rings = rings.take_while(|far| *far < view.size().length());
        hit(self, at).or_else(|| rings.find_map(|far| around(far).next()))
    }

    /// Zooms to or from what is under the pointer. Beside the model it is the
    /// nearest part of that, as the view would fly past it otherwise.
    pub(super) fn scroll_view(
        &mut self,
        ctx: &egui::Context,
        response: &Response,
        projector: &Projector,
        hit: impl Fn(&Self, Pos2) -> Option<DVec3>,
    ) {
        let Some(at) = response.hover_pos() else { return };
        let (scroll, now) = ctx.input(|i| (i.smooth_scroll_delta().y, i.time));
        if scroll == 0.0 {
            return;
        }
        // One turn of the wheel goes on for some frames, all to the same spot.
        let same = |g: &(DVec3, Pos2, f64)| g.1.distance(at) < 3.0 && now - g.2 < PAUSE;
        let spot = match self.grip.wheel.filter(same) {
            Some(g) => g.0,
            None => {
                let spot = self.spot_at(projector, at, self.closest_spot(at, response.rect, &hit));
                self.camera.look_as_far_as(spot);
                spot
            }
        };
        self.grip.wheel = Some((spot, at, now));
        if self.grip.moved.is_some() && !self.camera.flat {
            // Goes on from the turn, which then keeps to this distance.
            self.grip.far *= (-scroll as f64 * 0.0025).exp();
            return;
        }
        self.hand(Hand::Zoom, spot, true);
        self.camera.zoom(scroll, spot);
    }

    /// Notes that the view is about to be changed. `anew` if it doesn't go on
    /// from the last change.
    pub(super) fn hand(&mut self, how: Hand, held: DVec3, anew: bool) {
        if anew {
            if matches!(how, Hand::Zoom | Hand::Side) {
                self.grip.pressed = 1.0;
            }
            self.grip.far = self.camera.eye().as_dvec3().distance(held) * self.grip.pressed.max(1.0);
        }
        if self.grip.moved.is_none() {
            self.grip.moved = Some(Moved { how, before: self.camera, held });
        }
    }

    /// Makes the last change of the view again so that the eye doesn't go into
    /// the model, where it would look through its walls.
    pub(super) fn stay_outside(&mut self, walls: Walls) {
        let Some(Moved { how, before, held }) = self.grip.moved.take() else { return };
        if self.camera.flat || walls.0.is_empty() {
            return;
        }
        if how == Hand::Side || before.is_inside(&walls) {
            self.camera.leave(held, &walls);
            return;
        }
        let goal = std::mem::replace(&mut self.camera, before);
        match how {
            Hand::Pan => self.camera.move_among(&goal, held, &walls),
            Hand::Zoom => {
                let times = (goal.distance / before.distance) as f64;
                self.camera.zoom_among(times, held, &walls);
                if !self.camera.sees(held, &walls) {
                    // Zooming in again is to stop at what is in between now.
                    self.grip.wheel = None;
                }
            }
            _ => {
                let far = self.grip.far;
                self.camera.turn_among([goal.yaw, goal.pitch], held, far, &walls);
                self.grip.pressed = far / self.camera.eye().as_dvec3().distance(held).max(1e-3);
            }
        }
    }

    /// Shows the whole model again, from the same side.
    pub(super) fn show_all(&mut self) {
        let shown = || self.project.pieces.iter().filter(|p| p.visible);
        if let Some((lo, hi)) = bounds(shown()) {
            self.camera.frame(lo, hi);
            self.grip = Grip::default();
        }
    }
}
