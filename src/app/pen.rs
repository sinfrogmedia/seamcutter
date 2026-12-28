//! Drawing and editing a seam by hand in the 3D view.

use super::look::*;
use super::*;
use crate::view::{Projector, Scene, vertex};
use eframe::egui::{Sense, Stroke, Vec2};
use seamcutter::cut::Seam;
use seamcutter::line::{self, DrawnSeam};

/// A line being drawn.
#[derive(Default)]
pub(super) struct Pen {
    /// The view it is drawn on, set by its first point.
    view: Option<Seam>,
    points: Vec<DVec2>,
    /// Following a drag, rather than placing points one by one.
    freehand: bool,
}

/// Most points kept from a freehand line, so it stays easy to edit.
const FREEHAND_POINTS: usize = 32;
/// Screen pixels within which the line snaps to its own start.
const SNAP: f32 = 12.0;

impl App {

    fn on_plane(&self, projector: &Projector, view: &Seam, offset: DVec3, at: egui::Pos2) -> DVec2 {
        let (from, to) = projector.ray(at);
        let from = view.rotation.inverse() * (from - offset - view.origin);
        let to = view.rotation.inverse() * (to - offset - view.origin);
        from.lerp(to, from.z / (from.z - to.z)).truncate()
    }

    /// Whether the view looks along the drawn seam, so its points can be moved.
    fn facing(&self, view: &Seam) -> bool {
        self.camera.rotation().angle_between(view.rotation) < 0.03
    }

    pub(super) fn drawn_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            for (name, back) in [
                ("Front", DVec3::NEG_Y),
                ("Back", DVec3::Y),
                ("Left", DVec3::NEG_X),
                ("Right", DVec3::X),
                ("Top", DVec3::Z),
            ] {
                let up = if back == DVec3::Z { DVec3::Y } else { DVec3::Z };
                if button(ui, name, !self.pen_down()).on_hover_text("Look from here").clicked() {
                    let axes = glam::DMat3::from_cols(up.cross(back), up, back);
                    self.camera.face(glam::DQuat::from_mat3(&axes));
                }
            }
        });
        if self.pen.is_some() {
            note(ui, "Turn the model the way you want to cut through it. Then drag across it, or \
                      click points. End where you began to cut out a shape.");
            return;
        }
        let mut again = false;
        let mut look = None;
        match &mut self.setup.line {
            None => again = button(ui, "Draw a line", true).clicked(),
            Some(line) => {
                ui.horizontal(|ui| {
                    again = button(ui, "Draw again", true).clicked();
                    if button(ui, "Look along the seam", true).clicked() {
                        look = Some(line.view.rotation);
                    }
                });
                tick(ui, &mut line.smooth, "Smooth curve", "Rounds the line between its points");
                let hint = "Space left between the two faces so that printed parts go together";
                let r = Row { name: "Face gap", hint, unit: " mm", range: 0.0..=1.0 };
                row(ui, r, &mut line.gap);
            }
        }
        if let Some(rotation) = look {
            self.camera.face(rotation);
        }
        if again {
            self.pen = Some(Pen::default());
        }
        if let Some(problem) = self.current_preview().and_then(|p| p.problem.clone()) {
            ui.colored_label(BAD, problem);
        }
    }

    pub(super) fn pen_down(&self) -> bool {
        self.pen.as_ref().is_some_and(|p| p.view.is_some())
    }

    /// Handles the pointer while a line is being drawn.
    pub(super) fn draw_with_pen(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        projector: &Projector,
        piece: &Piece,
        view_height: f32,
    ) {
        use egui::{CursorIcon, Key, PointerButton};
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        let Some(mut pen) = self.pen.take() else { return };
        let typing = ui.ctx().egui_wants_keyboard_input();
        if !typing && ui.input(|i| i.key_pressed(Key::Escape)) {
            // The first press drops the points, the next puts the pen away.
            self.pen = (!pen.points.is_empty()).then(Pen::default);
            return;
        }
        let offset = self.offset(piece);
        let pixel = self.camera.pixel(view_height) as f64;
        let (lo, hi) = self.seam_bounds().unwrap_or((piece.lo, piece.hi));
        let view = pen
            .view
            .unwrap_or(Seam { origin: (lo + hi) / 2.0, rotation: self.camera.rotation() });
        let place = |at| self.on_plane(projector, &view, offset, at);
        let mut finish = !typing && ui.input(|i| i.key_pressed(Key::Enter));
        let mut closed = false;

        let primary = PointerButton::Primary;
        if response.drag_started_by(primary) && pen.points.is_empty() {
            pen.freehand = true;
            pen.view = Some(view);
            pen.points.extend(ui.input(|i| i.pointer.press_origin()).map(place));
        }
        let pointer = response.interact_pointer_pos().or(ui.input(|i| i.pointer.latest_pos()));
        if let Some(at) = pointer.map(place) {
            let near = |p: Option<&DVec2>| p.is_some_and(|p| p.distance(at) < SNAP as f64 * pixel);
            if pen.freehand {
                if pen.points.last().is_none_or(|p| p.distance(at) > pixel * 1.5) {
                    pen.points.push(at);
                }
                if response.drag_stopped_by(primary) {
                    let length: f64 =
                        pen.points.windows(2).map(|w| w[0].distance(w[1])).sum();
                    closed = near(pen.points.first()) && length > SNAP as f64 * pixel * 5.0;
                    pen.points = line::simplify(&pen.points, pixel * 1.5, FREEHAND_POINTS);
                    finish = true;
                }
            } else if response.clicked_by(primary) || response.drag_stopped_by(primary) {
                if pen.points.len() >= 3 && near(pen.points.first()) {
                    closed = true;
                    finish = true;
                } else if response.double_clicked() && near(pen.points.last()) {
                    finish = true;
                } else if pen.points.len() < line::MAX_POINTS - 10 {
                    pen.view = Some(view);
                    pen.points.push(at);
                }
            }
        }

        if finish {
            if closed && pen.points.len() > 3 && pen.freehand {
                pen.points.pop();
            }
            if pen.points.len() >= 2 {
                let gap = self.setup.line.as_ref().map_or(0.1, |l| l.gap);
                let smooth = pen.freehand;
                self.setup.line =
                    Some(DrawnSeam { view, points: pen.points, closed, smooth, gap });
                self.setup.manual = None;
                return;
            }
            pen = Pen::default();
        }
        self.pen = Some(pen);
    }

    /// Lets the drawn line's points be moved and removed. Returns whether the
    /// pointer is on one.
    pub(super) fn line_handles(
        &mut self,
        ui: &mut egui::Ui,
        projector: &Projector,
        piece: &Piece,
        area: egui::Rect,
    ) -> bool {
        let Some(line) = self.setup.line.clone().filter(|l| self.facing(&l.view)) else {
            return false;
        };
        let offset = self.offset(piece);
        let mut busy = false;
        for (n, p) in line.points.iter().enumerate() {
            let at = projector.to_screen(line.view.to_world(p.extend(0.0)) + offset);
            let Some(at) = at.filter(|p| area.contains(*p)) else { continue };
            let spot = egui::Rect::from_center_size(at, Vec2::splat(18.0));
            let r = ui.interact(spot, ui.scope_id().with(("point", n)), Sense::click_and_drag());
            if r.hovered() || r.dragged() {
                busy = true;
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
            let Some(line) = self.setup.line.as_mut() else { break };
            if r.dragged_by(egui::PointerButton::Primary) {
                let pixel = self.camera.pixel(area.height()) as f64;
                let d = r.drag_delta();
                line.points[n] += DVec2::new(d.x as f64, -d.y as f64) * pixel;
                self.setup.manual = None;
            } else if r.secondary_clicked() && line.points.len() > 2 + line.closed as usize {
                line.points.remove(n);
                self.setup.manual = None;
                break;
            }
        }
        busy
    }

    /// Adds a point where the line was clicked.
    pub(super) fn add_line_point(
        &mut self,
        projector: &Projector,
        piece: &Piece,
        at: egui::Pos2,
        view_height: f32,
    ) -> bool {
        let Some(mut line) = self.setup.line.clone().filter(|l| self.facing(&l.view)) else {
            return false;
        };
        let p = self.on_plane(projector, &line.view, self.offset(piece), at);
        let added = line.insert(p, self.camera.pixel(view_height) as f64 * 7.0);
        if added {
            self.setup.line = Some(line);
            self.setup.manual = None;
        }
        added
    }

    /// Draws the line and its points over the view.
    pub(super) fn draw_line(&self, painter: &egui::Painter, projector: &Projector, piece: &Piece) {
        let offset = self.offset(piece);
        let screen = |view: &Seam, points: &[DVec2]| -> Vec<egui::Pos2> {
            points
                .iter()
                .filter_map(|p| projector.to_screen(view.to_world(p.extend(0.0)) + offset))
                .collect()
        };
        let outline = Stroke::new(5.0, Color32::from_black_alpha(130));
        let stroke = Stroke::new(2.5, ACCENT);
        let edge = Stroke::new(1.5, Color32::from_black_alpha(160));
        let pale = Color32::from_rgb(255, 214, 150);
        let pointer = painter.ctx().input(|i| i.pointer.hover_pos());
        if let Some(pen) = &self.pen {
            let Some(view) = &pen.view else { return };
            let points = screen(view, &pen.points);
            let mut path = points.clone();
            path.extend(pointer.filter(|_| !pen.freehand));
            painter.add(egui::Shape::line(path.clone(), outline));
            painter.add(egui::Shape::line(path, stroke));
            if !pen.freehand {
                for p in &points {
                    painter.circle(*p, 5.0, pale, edge);
                }
            }
            if let (Some(first), Some(at)) = (points.first(), pointer)
                && points.len() >= 3
                && first.distance(at) < SNAP
            {
                painter.circle_stroke(*first, 11.0, Stroke::new(2.0, GOOD));
            }
            return;
        }
        let Some(line) = self.setup.line.as_ref().filter(|l| self.facing(&l.view)) else { return };
        let mut path = screen(&line.view, &line.curve());
        if line.closed {
            path.extend(path.first().copied());
        }
        painter.add(egui::Shape::line(path.clone(), outline));
        painter.add(egui::Shape::line(path, stroke));
        for p in screen(&line.view, &line.points) {
            let near = pointer.is_some_and(|q| q.distance(p) < 9.0);
            painter.circle(p, if near { 7.0 } else { 5.0 }, pale, edge);
        }
    }

    /// Marks the seam on the model and adds the sheet it cuts along.
    pub(super) fn line_scene(&self, scene: &mut Scene, piece: &Piece) {
        let Some(line) = &self.setup.line else { return };
        let (lo, hi) = self.seam_bounds().unwrap_or((piece.lo, piece.hi));
        let Ok(path) = line.path(line::reach(lo, hi, line.view.origin)) else { return };
        let view = &line.view;
        let axis = |v: DVec3| {
            let v = view.rotation * v;
            v.as_vec3().extend(-v.dot(view.origin) as f32)
        };
        scene.seam = crate::view::SeamPaint::Line {
            x: axis(DVec3::X),
            y: axis(DVec3::Y),
            region: path.region.iter().map(|p| p.as_vec2().to_array()).collect(),
            edges: if line.closed { path.points.len() } else { path.points.len() - 1 },
        };

        let middle = view.rotation.inverse() * ((lo + hi) / 2.0 - view.origin);
        let half = (hi - lo) / 2.0;
        let margin = half.length() * 0.08;
        let extent = |v: DVec3| (view.rotation * v).abs().dot(half) + margin;
        let size = DVec2::new(extent(DVec3::X), extent(DVec3::Y));
        let depth = extent(DVec3::Z);
        let offset = self.offset(piece);
        let at = |p: DVec2, z: f64| view.to_world((p + middle.truncate()).extend(middle.z + z)) + offset;
        let glass = [1.0, 0.58, 0.20, 0.13];
        let edge = [1.0, 0.62, 0.25, 0.7];
        let mut points = path.points;
        if line.closed {
            points.push(points[0]);
        }
        let mut last: Option<DVec2> = None;
        for pair in points.windows(2) {
            let (a, b) = (pair[0] - middle.truncate(), pair[1] - middle.truncate());
            let Some((a, b)) = line::clip(a, b, size) else { continue };
            let c = [at(a, -depth), at(b, -depth), at(b, depth), at(a, depth)];
            scene.glass.extend([0, 1, 2, 0, 2, 3].map(|i| vertex(c[i], glass)));
            super::stage::line(&mut scene.lines, c[0], c[1], edge);
            super::stage::line(&mut scene.lines, c[3], c[2], edge);
            // Close the sheet off where it enters and leaves the box.
            if last.is_none_or(|l| l.distance(a) > 1e-6) {
                super::stage::line(&mut scene.lines, c[0], c[3], edge);
                if let Some(l) = last {
                    super::stage::line(&mut scene.lines, at(l, -depth), at(l, depth), edge);
                }
            }
            last = Some(b);
        }
        if let Some(l) = last {
            super::stage::line(&mut scene.lines, at(l, -depth), at(l, depth), edge);
        }
    }
}
