//! Keys placed by hand on the face of the seam.

use super::look::*;
use super::stage::{line, knob};
use super::*;
use crate::view::{Projector, Scene};
use eframe::egui::{Pos2, Rect, Sense, Vec2};
use glam::DQuat;
use seamcutter::key::{self, KeyShape};
use seamcutter::line::reach;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::OpType;

/// Least material left around a key.
const WALL: f64 = 0.8;

impl App {
    /// The point on the seam under a line of sight, and the way the pieces
    /// come apart there.
    fn seam_hit(&self, from: DVec3, to: DVec3) -> Option<(DVec3, DVec3)> {
        let way = to - from;
        match self.setup.tool {
            Tool::Flat => {
                let seam = self.setup.flat.seam();
                let normal = seam.normal();
                let t = (seam.origin - from).dot(normal) / way.dot(normal);
                (0.0..=1.0).contains(&t).then(|| (from + way * t, normal))
            }
            Tool::Draw => {
                let drawn = self.setup.line.as_ref()?;
                let up = self.current_preview().filter(|p| !p.slides)?.frame?.normal();
                let (lo, hi) = self.seam_bounds()?;
                let path = drawn.path(reach(lo, hi, drawn.view.origin)).ok()?;
                let back = drawn.view.rotation.inverse();
                let a = (back * (from - drawn.view.origin)).truncate();
                let d = (back * way).truncate();
                let mut points = path.points;
                if drawn.closed {
                    points.push(points[0]);
                }
                let cross = |p: &[DVec2]| {
                    let (e, s) = (p[1] - p[0], p[0] - a);
                    let det = d.perp_dot(e);
                    let (t, u) = (s.perp_dot(e) / det, s.perp_dot(d) / det);
                    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then_some(t)
                };
                let t = points.windows(2).filter_map(cross).min_by(f64::total_cmp)?;
                Some((from + way * t, up))
            }
            Tool::Around => {
                let (_, film) = self.film.last()?;
                let cross = |[a, b, c]: &[DVec3; 3]| {
                    let (e, f) = (b - a, c - a);
                    let p = way.cross(f);
                    let det = e.dot(p);
                    let s = (from - a) / det;
                    let u = s.dot(p);
                    let q = s.cross(e);
                    let v = way.dot(q);
                    (det != 0.0 && u >= 0.0 && v >= 0.0 && u + v <= 1.0).then(|| f.dot(q))
                };
                let t = film.tris.iter().filter_map(cross).min_by(f64::total_cmp)?;
                Some((from + way * t, film.ends[0].1))
            }
            Tool::Plug => None,
        }
    }

    /// Whether there is a seam that keys can go on.
    pub(super) fn can_key(&self) -> bool {
        match self.setup.tool {
            Tool::Flat => true,
            Tool::Draw => self.setup.line.is_some(),
            Tool::Around => self.setup.around.done(),
            Tool::Plug => false,
        }
    }

    /// Turns the view to look down on the seam.
    pub(super) fn face_seam(&mut self) {
        let up = match self.setup.tool {
            Tool::Flat => self.setup.flat.seam().normal(),
            Tool::Draw => {
                let Some(f) = self.current_preview().and_then(|p| p.frame) else { return };
                f.normal()
            }
            _ => match self.film.last() {
                Some((_, film)) => film.ends[0].1,
                None => return,
            },
        };
        if self.camera.back().as_dvec3().dot(up) > 0.55 {
            return;
        }
        // Slanted, so that the depth of the keys shows as well.
        let side = if up.z.abs() > 0.9 { DVec3::NEG_Y } else { DVec3::Z };
        let back = (up + side * 0.65).normalize();
        let right = DVec3::Z.cross(back).normalize();
        let axes = glam::DMat3::from_cols(right, back.cross(right), back);
        self.camera.face(DQuat::from_mat3(&axes));
    }

    /// Finds keys that would stick out of the model.
    pub(super) fn refresh_keys(&mut self, ctx: &egui::Context) {
        if !self.setup.keyed || self.setup.keys.is_empty() || self.busy.is_some() {
            return;
        }
        let set: Vec<Piece> = if self.setup.tool == Tool::Around {
            self.object()
        } else {
            self.targets().cloned().collect()
        };
        let ids: Vec<u64> = set.iter().map(|p| p.id).collect();
        let asked = (ids, self.setup.keys.clone());
        let keys = asked.1.clone();
        self.key_checks.ask(ctx, &asked, move || {
            let solids: Vec<Manifold> = set.iter().map(|p| (*p.body.solid()).clone()).collect();
            let whole = match &solids[..] {
                [one] => one.clone(),
                _ => Manifold::batch_boolean(&solids, OpType::Add),
            };
            keys.iter().map(|k| key::problem(&whole, k, WALL)).collect()
        });
    }

    fn key_problem(&self, index: usize) -> Option<&str> {
        let ((_, keys), found) = self.key_checks.last()?;
        // An answer for a key that has moved since says nothing.
        let same = keys.get(index) == self.setup.keys.get(index);
        found.get(index).filter(|_| same)?.as_deref()
    }

    pub(super) fn key_pointer(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        projector: &Projector,
        piece: &Piece,
    ) -> (bool, bool) {
        let offset = self.offset(piece);
        let seam_at = |app: &Self, at: Pos2| {
            let (from, to) = projector.ray(at);
            app.seam_hit(from - offset, to - offset)
        };
        let mut taken = false;
        if let Some(i) = self.chosen_key.filter(|i| *i < self.setup.keys.len()) {
            let k = self.setup.keys[i];
            let way = if k.flip { -k.up } else { k.up };
            let mut depth = k.depth;
            taken = self.size_handle(ui, projector, "key", (k.at + offset, way), &mut depth, 0.5..=60.0);
            self.setup.keys[i].depth = depth;
        }
        for i in 0..self.setup.keys.len() {
            let Some(at) = projector.to_screen(self.setup.keys[i].at + offset) else { continue };
            let area = Rect::from_center_size(at, Vec2::splat(26.0));
            let r = ui.interact(area, ui.scope_id().with(("key", i)), Sense::click_and_drag());
            spot(ui, &format!("key {i}"), &r);
            taken |= r.hovered() || r.dragged();
            if r.hovered() || r.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
            if r.clicked() || r.drag_started() {
                self.chosen_key = Some(i);
            }
            if r.dragged_by(egui::PointerButton::Primary)
                && let Some((point, up)) =
                    r.interact_pointer_pos().and_then(|at| seam_at(self, at))
            {
                let k = &mut self.setup.keys[i];
                (k.at, k.up) = (point, up);
            }
            if r.secondary_clicked() {
                self.setup.keys.remove(i);
                self.chosen_key = None;
                break;
            }
        }
        if response.hovered() && !taken && self.can_key() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if let Some(at) = response.interact_pointer_pos().filter(|_| response.clicked() && !taken)
            && let Some((point, up)) = seam_at(self, at)
            && self.inside(point)
        {
            self.setup.keys.push(steps::key_at(&self.setup.key, point, up));
            self.chosen_key = Some(self.setup.keys.len() - 1);
        }
        // Clicks here are for keys, never for picking another piece.
        (taken, true)
    }

    /// Whether a point on the seam lies within what is cut.
    fn inside(&self, p: DVec3) -> bool {
        // Straight lines out of it cross the surface an odd number of times.
        let within = |piece: &Piece| {
            let far = (piece.hi - piece.lo).length() * 2.0 + 1.0;
            let ways = [DVec3::new(0.31, 0.27, 0.91), DVec3::new(-0.83, 0.42, -0.36), DVec3::new(0.2, -0.93, 0.3)];
            let votes = ways.iter().filter(|w| {
                let hit = piece.body.picker().hit(p, p + **w * far);
                hit.is_some_and(|h| h.normal.dot(**w) > 0.0)
            });
            votes.count() > 1
        };
        if self.setup.tool == Tool::Around {
            self.object().iter().any(within)
        } else {
            self.targets().any(within)
        }
    }

    pub(super) fn key_scene(&self, scene: &mut Scene, piece: &Piece) {
        let offset = self.offset(piece);
        for (i, k) in self.setup.keys.iter().enumerate() {
            let color = match (self.key_problem(i), self.chosen_key == Some(i)) {
                (Some(_), _) => [1.0, 0.38, 0.32, 1.0],
                (_, true) if self.panel == Panel::Key => [1.0, 0.62, 0.22, 1.0],
                _ => [1.0, 0.84, 0.55, 0.9],
            };
            for [a, b] in key::outline(k) {
                line(&mut scene.top_lines, a + offset, b + offset, color);
            }
        }
    }

    pub(super) fn draw_keys(&self, painter: &egui::Painter, projector: &Projector, piece: &Piece) {
        let offset = self.offset(piece);
        for (i, k) in self.setup.keys.iter().enumerate() {
            if let Some(at) = projector.to_screen(k.at + offset) {
                knob(painter, at, "");
            }
            if self.chosen_key == Some(i) {
                let way = if k.flip { -k.up } else { k.up };
                let text = format!("{:.1} mm", k.depth);
                self.draw_size(painter, projector, (k.at + offset, way), k.depth, &text);
            }
        }
    }

    pub(super) fn key_panel(&mut self, ui: &mut egui::Ui) {
        title(ui, "Keys you place yourself");
        let name = match self.setup.tool {
            Tool::Flat => "They go on the flat seam.",
            Tool::Draw => "They go on the drawn seam.",
            _ => "They go on the seam around the model.",
        };
        note(ui, name);
        if !self.can_key() {
            ui.add_space(4.0);
            ui.label("Set up a flat, drawn or around seam first. Then come back to put keys on it.");
            return;
        }
        if self.setup.tool == Tool::Draw && self.current_preview().is_some_and(|p| p.slides) {
            ui.label("These pieces slide together and lock already, so they can't have keys.");
            return;
        }
        let chosen = self.chosen_key.filter(|i| *i < self.setup.keys.len());
        let mut k = chosen.map_or(self.setup.key, |i| self.setup.keys[i]);
        let before = k;
        choices(
            ui,
            &mut k.shape,
            &[
                (KeyShape::Box, "Box", "Keeps the pieces from turning"),
                (KeyShape::Round, "Round", "Easy to drill out or replace with a dowel"),
                (KeyShape::Hex, "Six sides", "Takes a key cut from a hex rod"),
            ],
        );
        let mm = |name, hint, range| Row { name, hint, unit: " mm", range };
        if k.shape == KeyShape::Box {
            row(ui, mm("Width", "Across the key", 1.0..=60.0), &mut k.size[0]);
            row(ui, mm("Length", "Along the key", 1.0..=60.0), &mut k.size[1]);
        } else {
            row(ui, mm("Width", "Across the key", 1.0..=60.0), &mut k.size[0]);
            k.size[1] = k.size[0];
        }
        row(ui, mm("Depth", "How far it reaches into the other side", 0.5..=60.0), &mut k.depth);
        let mut percent = k.taper * 100.0;
        let hint = "Size of the tip compared with the base. Below 100% it finds its way in";
        row(ui, Row { name: "Tip", hint, unit: "%", range: 30.0..=100.0 }, &mut percent);
        k.taper = percent / 100.0;
        if k.shape != KeyShape::Round {
            let hint = "Turns the key on the seam";
            row(ui, Row { name: "Turn", hint, unit: "°", range: -90.0..=90.0 }, &mut k.turn);
        }
        self.gap_row(ui, &mut k.gap);
        tick(ui, &mut k.loose, "Separate key", "A loose key, with a socket in both sides");
        if !k.loose {
            tick(ui, &mut k.flip, "Stand on the other side", "Swaps which side has the key");
        }
        if k != before {
            // The next key looks like the last one that was shaped.
            self.setup.key = k;
            if let Some(i) = chosen {
                self.setup.keys[i] = k;
            }
        }
        thin_line(ui);
        let count = self.setup.keys.len();
        let poor = (0..count).filter(|i| self.key_problem(*i).is_some()).count();
        if let Some(why) = chosen.and_then(|i| self.key_problem(i)) {
            ui.colored_label(BAD, why);
        } else if poor > 0 {
            ui.colored_label(BAD, format!("{poor} of {count} keys don't fit. They are red."));
        } else {
            note(ui, match count {
                0 if self.setup.tool == Tool::Around => {
                    "Click the green sheet where a key should go.".to_owned()
                }
                0 => "Click the gray face where a key should go.".to_owned(),
                1 => "1 key placed.".to_owned(),
                _ => format!("{count} keys placed."),
            });
        }
        ui.horizontal(|ui| {
            if button(ui, "Remove key", chosen.is_some()).clicked()
                && let Some(i) = chosen
            {
                self.setup.keys.remove(i);
                self.chosen_key = None;
            }
            if button(ui, "Remove all", count > 0).clicked() {
                self.setup.keys.clear();
                self.chosen_key = None;
            }
        });
    }
}
