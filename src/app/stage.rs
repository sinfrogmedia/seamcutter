//! The 3D view that fills the window, and what can be grabbed in it.

use super::look::*;
use super::*;
use crate::view::{DrawPiece, Projector, Scene, SeamPaint, Vertex, vertex};
use crate::walls::Walls;
use eframe::egui::{FontId, Pos2, Rect, Sense, Stroke, Vec2};
use eframe::egui_glow;
use glam::{DQuat, Vec3};
use seamcutter::cut::JointKind;
use std::f64::consts::TAU;

pub(super) const RAIL_WIDTH: f32 = 88.0;
pub(super) const TRAY_HEIGHT: f32 = 96.0;
const PALE: Color32 = Color32::from_rgb(255, 214, 150);

#[derive(Clone, Copy, PartialEq)]
enum Handle {
    Move,
    Tilt(usize),
}

/// Where the handles of a flat seam are, measured from its middle and turned
/// with it: where the arrow starts, then its head and the two knobs.
#[derive(Clone, Copy, Debug)]
pub(super) struct Places {
    base: DVec3,
    spots: [Option<DVec3>; 3],
}

/// How long the arrow is on the screen at least, if it has to be moved.
const SHORTEST: f32 = 70.0;
/// And at most, so that its head stays near the seam.
const LONGEST: f32 = 260.0;

/// The part of the view where a handle can be grabbed.
fn free_part(clear: Rect) -> Rect {
    let mut free = clear.shrink(30.0);
    let whole = clear.width() + 2.0 * MARGIN + RAIL_WIDTH + CARD_WIDTH;
    if whole < NARROW {
        // There is a second row at the top.
        free.min.y += 50.0;
    }
    free
}

/// The end of an arrow, or as far along it as can be grabbed.
fn in_reach(projector: &Projector, from: DVec3, tip: DVec3) -> DVec3 {
    let seen = projector.visible(&[from, tip], free_part(projector.clear), 0.01).into_iter();
    seen.max_by(|a, b| a.distance_squared(from).total_cmp(&b.distance_squared(from))).unwrap_or(tip)
}

impl Places {
    /// Brings the handles to where they show in `view`. `place` turns what is
    /// measured on the seam into where that is, `half` is half its size, and
    /// `up` how long the arrow is.
    fn new(
        projector: &Projector,
        (view, near): (Rect, f64),
        place: impl Fn(DVec3) -> DVec3,
        half: DVec2,
        up: f64,
    ) -> Self {
        let back = |list: Vec<DVec3>| {
            let (o, x, y, z) = (place(DVec3::ZERO), place(DVec3::X), place(DVec3::Y), place(DVec3::Z));
            list.into_iter().map(move |p| DVec3::new((x - o).dot(p - o), (y - o).dot(p - o), (z - o).dot(p - o)))
        };
        // The farthest that shows on the way from one point to another.
        let farthest = |from: DVec3, to: DVec3| {
            let seen = back(projector.visible(&[place(from), place(to)], view, near));
            seen.max_by(|a, b| a.distance_squared(from).total_cmp(&b.distance_squared(from)))
        };
        // The same, but not too far from where it begins to show.
        let arrow = |from: DVec3, to: DVec3| {
            let mut end = farthest(from, to)?;
            let start = farthest(to, from)?;
            let first = projector.to_screen(place(start))?;
            let fits = |p: DVec3| projector.to_screen(place(p)).is_some_and(|q| q.distance(first) <= LONGEST);
            if !fits(end) {
                let (mut near, mut far) = (start, end);
                for _ in 0..30 {
                    let half = (near + far) / 2.0;
                    if fits(half) { near = half } else { far = half }
                }
                end = near;
            }
            Some(end)
        };
        let long = |from: DVec3, to: Option<DVec3>| {
            let ends = projector.to_screen(place(from)).zip(projector.to_screen(place(to?)));
            ends.map(|(a, b)| a.distance(b))
        };
        let knob = |to: DVec3| farthest(DVec3::ZERO, to).filter(|p| p.length() > to.length() * 0.1);
        let knobs = [knob(DVec3::Y * half.y), knob(DVec3::X * half.x)];
        let tip = DVec3::Z * up;
        let head = arrow(DVec3::ZERO, tip);
        let whole = head.is_some_and(|p| p.distance(tip) < up * 1e-6);
        let mut out = Self { base: DVec3::ZERO, spots: [head, knobs[0], knobs[1]] };
        if whole || long(DVec3::ZERO, head).is_some_and(|l| l >= SHORTEST) {
            return out;
        }
        // Too close for that. It starts from the middle of what shows of the
        // seam instead, and goes to the side with more room.
        let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        let sheet = corners.map(|(x, y)| place(DVec3::new(x * half.x, y * half.y, 0.0)));
        let seen: Vec<DVec3> = back(projector.visible(&sheet, view, near)).collect();
        if seen.is_empty() {
            return out;
        }
        let base = seen.iter().sum::<DVec3>() / seen.len() as f64;
        let ways = [tip, -tip].map(|way| arrow(base, base + way));
        let [above, below] = ways.map(|end| long(base, end).unwrap_or(0.0));
        let head = if above >= SHORTEST || above >= below { ways[0] } else { ways[1] };
        if head.is_some() {
            (out.base, out.spots[0]) = (base, head);
        }
        out
    }
}

pub(super) fn line(out: &mut Vec<Vertex>, a: DVec3, b: DVec3, color: [f32; 4]) {
    out.extend([vertex(a, color), vertex(b, color)]);
}

/// The part of the window that no card covers.
pub(super) fn clear_part(whole: Rect) -> Rect {
    if bare() {
        // Those parts are of a picture 9 wide and 16 tall.
        let by = [0.0, 0.0, 7.0, -7.0][bare_part() as usize] / 18.0;
        return whole.translate(egui::vec2(0.0, whole.height() * by));
    }
    let mut clear = whole;
    clear.min.x += MARGIN + RAIL_WIDTH;
    clear.max.x -= MARGIN + CARD_WIDTH;
    clear.min.y += 64.0;
    clear.max.y -= TRAY_HEIGHT;
    clear
}

impl App {
    /// Whether the pieces are shown away from where they belong, so that a
    /// seam through all of them can't be shown.
    fn scattered(&self) -> bool {
        self.setup.everything && self.apart > 0.0 && self.project.pieces.len() > 1
    }

    /// How far a piece is pulled away from the middle for viewing.
    pub(super) fn offset(&self, piece: &Piece) -> DVec3 {
        if self.apart == 0.0 || self.project.pieces.len() < 2 {
            return DVec3::ZERO;
        }
        let pieces = &self.project.pieces;
        let Some((lo, hi)) = bounds(pieces) else { return DVec3::ZERO };
        // Objects stay whole, unless there is only one.
        let group = |p: &Piece| p.group.as_ref().map(|g| g.id);
        let one = group(piece).is_some() && pieces.iter().all(|p| group(p) == group(piece));
        let alike = |p: &&Piece| !one && group(piece).is_some() && group(p) == group(piece);
        let (from, to) = bounds(pieces.iter().filter(alike)).unwrap_or((piece.lo, piece.hi));
        ((from + to) / 2.0 - (lo + hi) / 2.0) * self.apart
    }

    /// Where a piece is shown: turned, then moved.
    pub(super) fn pose(&self, piece: &Piece) -> (DQuat, DVec3) {
        if self.panel == Panel::Export
            && let Some((_, plate)) = self.plate.last()
            && let Some(pose) = plate.poses.get(&piece.id)
        {
            return *pose;
        }
        #[cfg(debug_assertions)]
        if let Some(i) = self.project.pieces.iter().position(|p| p.id == piece.id)
            && let Some([x, y, z, a, b, c]) = self.shifts.get(&i)
        {
            let turn = DQuat::from_euler(glam::EulerRot::ZXY, *a, *b, *c);
            let middle = (piece.lo + piece.hi) / 2.0;
            return (turn, middle - turn * middle + DVec3::new(*x, *y, *z));
        }
        (DQuat::IDENTITY, self.offset(piece))
    }

    pub(super) fn stage(&mut self, ui: &mut egui::Ui) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, BACK);
        if self.project.pieces.is_empty() {
            return;
        }
        let clear = clear_part(rect);
        // A line drawn on the view cuts straight along it, so no perspective.
        self.camera.flat = self.panel == Panel::Slice(Tool::Draw);
        let mut projector = self.camera.projector(rect, clear);
        let target = self.selected().filter(|p| !p.dowel).cloned();
        if target.is_none() {
            self.pen = None;
        }
        let drawing = self.pen.is_some() && self.panel == Panel::Slice(Tool::Draw);
        let usable = target.as_ref().filter(|_| !self.scattered() && self.busy.is_none());

        // Handles sit on top of the view, so they get the pointer first.
        let mut taken = false;
        let mut used_click = false;
        if let Some(piece) = usable {
            match self.panel {
                Panel::Slice(Tool::Flat) => taken = self.handles(ui, &projector, piece, clear),
                Panel::Slice(Tool::Draw) if drawing => {
                    self.draw_with_pen(ui, &response, &projector, piece, rect.height());
                }
                Panel::Slice(Tool::Draw) => taken = self.line_handles(ui, &projector, piece, rect),
                Panel::Slice(Tool::Around | Tool::Plug) => {
                    (taken, used_click) = self.lasso_pointer(ui, &response, &projector, piece);
                }
                Panel::Key => {
                    (taken, used_click) = self.key_pointer(ui, &response, &projector, piece);
                }
                Panel::Export => {}
            }
        }

        if !taken {
            let shift = ui.input(|i| i.modifiers.shift) && !drawing;
            let turning = if drawing {
                response.dragged_by(egui::PointerButton::Secondary)
            } else {
                response.dragged()
            };
            let hit = |app: &Self, at: Pos2| app.shown_at(&projector, at);
            self.drag_view(&response, &projector, (rect, clear), (turning, shift), hit);
        }
        let hit = |app: &Self, at: Pos2| app.shown_at(&projector, at);
        self.scroll_view(ui.ctx(), &response, &projector, hit);
        let clicked = response
            .interact_pointer_pos()
            .filter(|_| (response.clicked() || response.double_clicked()) && !drawing && !used_click);
        if let Some(at) = clicked {
            let on_line = self.panel == Panel::Slice(Tool::Draw)
                && target
                    .as_ref()
                    .is_some_and(|p| self.add_line_point(&projector, p, at, rect.height()));
            if !on_line && let Some((mark, point)) = self.pick(&projector, at) {
                self.select(mark);
                // One click is enough to take a part off another piece, too.
                if self.panel == Panel::Slice(Tool::Around)
                    && self.setup.lasso().is_some_and(|l| l.way == Way::Part)
                {
                    self.search.clicked = Some(point);
                }
                if response.double_clicked() && self.panel == Panel::Slice(Tool::Flat) {
                    let i = self.setup.flat.axis.index();
                    self.setup.flat.pivot[i] = point[i];
                }
            }
        }
        let target = self.selected().filter(|p| !p.dowel).cloned();
        let scene = self.scene(target.as_ref());
        // Looking into an open cut is no mistake.
        let shown = self.project.pieces.iter().filter(|p| p.visible && !scene.open);
        let walls = shown.map(|p| {
            let (turn, at) = self.pose(p);
            (p.body.picker(), turn, at)
        });
        self.stay_outside(Walls(walls.collect()));
        projector = self.camera.projector(rect, clear);
        let (renderer, eye) = (self.renderer.clone(), self.camera.eye());
        let matrix = projector.matrix;
        painter.add(egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_, painter| {
                // A panic while drawing one frame shouldn't stop all others.
                let mut renderer = renderer.lock().unwrap_or_else(|e| e.into_inner());
                renderer.paint(painter, &scene, eye, matrix);
            })),
        });
        if let Some(piece) = target.as_ref().filter(|_| !self.scattered()) {
            match self.panel {
                Panel::Slice(Tool::Flat) => self.draw_handles(&painter, &projector, piece, clear),
                Panel::Slice(Tool::Draw) => self.draw_line(&painter, &projector, piece),
                Panel::Slice(_) => self.draw_lasso(&painter, &projector, piece),
                Panel::Key => self.draw_keys(&painter, &projector, piece),
                Panel::Export => {}
            }
        }
        if bare() {
            return;
        }
        let hint = self.hint(drawing);
        let at = pos(clear.left() + 14.0, rect.bottom() - TRAY_HEIGHT - 8.0);
        painter.text(at, Align2::LEFT_BOTTOM, hint, FontId::proportional(13.0), MUTED);
    }

    fn hint(&self, drawing: bool) -> &'static str {
        if self.scattered() {
            return "Put the pieces back together to see the seam. The slider is at the bottom right.";
        }
        match self.panel {
            Panel::Slice(Tool::Flat) => {
                "Drag to turn · Shift-drag to move · Scroll to zoom · Double-click the model to put the seam there"
            }
            Panel::Slice(Tool::Draw) if drawing => {
                "Drag to draw, or click points · Double-click or Enter to finish · Esc to start over · Right-drag to turn"
            }
            Panel::Slice(Tool::Draw) if self.setup.line.is_some() => {
                "Drag a point to move it · Click the line to add one · Right-click a point to remove it"
            }
            Panel::Slice(Tool::Around | Tool::Plug) => self.lasso_hint(),
            Panel::Key => {
                "Click the face to add a key · Drag it to move it · Right-click to remove it"
            }
            _ => "Drag to turn · Shift-drag to move · Scroll to zoom",
        }
    }

    /// The visible piece under the pointer and the point on it, unmoved.
    pub(super) fn pick(&self, projector: &Projector, at: Pos2) -> Option<(u64, DVec3)> {
        self.hit_at(projector, at).map(|(_, mark, point)| (mark, point))
    }

    /// The point under the pointer, where it is shown.
    fn shown_at(&self, projector: &Projector, at: Pos2) -> Option<DVec3> {
        let (from, to) = projector.ray(at);
        self.hit_at(projector, at).map(|(t, ..)| from + (to - from) * t)
    }

    fn hit_at(&self, projector: &Projector, at: Pos2) -> Option<(f64, u64, DVec3)> {
        let (from, to) = projector.ray(at);
        let hit = |p: &Piece| {
            let (turn, o) = self.pose(p);
            let back = turn.inverse();
            let hit = p.body.picker().hit(back * (from - o), back * (to - o))?;
            Some((hit.t, p.mark, hit.point))
        };
        let shown = self.project.pieces.iter().filter(|p| p.visible);
        shown.filter_map(hit).min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Middle and half-size of the flat seam, and the length of its arrow.
    fn sheet(&self, piece: &Piece) -> (DVec3, DVec2, f64) {
        let seam = self.setup.flat.seam();
        let (lo, hi) = self.seam_bounds().unwrap_or((piece.lo, piece.hi));
        let half = (hi - lo) / 2.0;
        let margin = half.length() * 0.12;
        let extent = |v: DVec3| (seam.rotation * v).abs().dot(half) + margin;
        let size = DVec2::new(extent(DVec3::X), extent(DVec3::Y));
        (seam.origin + self.offset(piece), size, half.length() * 0.6)
    }

    /// The handles of the flat seam, where they can be reached. They keep their
    /// places while one is dragged.
    fn places(&self, projector: &Projector, piece: &Piece, view: Rect) -> Places {
        self.held.unwrap_or_else(|| {
            let (middle, half, up) = self.sheet(piece);
            let rotation = self.setup.flat.seam().rotation;
            let near = self.camera.distance as f64 * 0.25;
            Places::new(projector, (free_part(view), near), |v| middle + rotation * v, half, up)
        })
    }

    /// Lets the seam be moved and tilted by its handles. Returns whether the
    /// pointer is on one.
    fn handles(
        &mut self,
        ui: &mut egui::Ui,
        projector: &Projector,
        piece: &Piece,
        view: Rect,
    ) -> bool {
        let seam = self.setup.flat.seam();
        let (middle, half, _) = self.sheet(piece);
        let places = self.places(projector, piece, view);
        let axis = self.setup.flat.axis;
        // The way each handle travels as its value grows.
        let base = axis.base() * DQuat::from_rotation_x(self.setup.flat.tilt[0].to_radians());
        let ways = [seam.normal(), base * DVec3::Z, -seam.normal()];
        let mut busy = false;
        let mut held = None;
        for (n, handle) in [Handle::Move, Handle::Tilt(0), Handle::Tilt(1)].into_iter().enumerate() {
            let Some(spot_at) = places.spots[n] else { continue };
            let point = middle + seam.rotation * spot_at;
            let Some(at) = projector.to_screen(point) else { continue };
            // Centre the grab area on the arrow head, which points past `at`.
            let nudge = match projector.to_screen(middle + seam.rotation * places.base) {
                Some(start) if n == 0 => (at - start).normalized() * 6.0,
                _ => Vec2::ZERO,
            };
            let area = Rect::from_center_size(at + nudge, Vec2::splat(36.0));
            let r = ui.interact(area, ui.scope_id().with(("handle", n)), Sense::drag());
            spot(ui, ["handle move", "handle tilt", "handle turn"][n], &r);
            if r.hovered() || r.dragged() {
                busy = true;
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
            if r.dragged() {
                held = Some(places);
            }
            let reach = if n == 0 { half.max_element() } else { spot_at.length() };
            let Some(moved) = drag_along(&r, projector, point, ways[n], reach) else { continue };
            let flat = &mut self.setup.flat;
            match handle {
                Handle::Move => {
                    let i = axis.index();
                    let along = seam.normal().dot(axis.unit()).max(0.1);
                    let next = flat.pivot[i] + moved / along;
                    let (lo, hi) = self.seam_bounds().unwrap_or((piece.lo, piece.hi));
                    self.setup.flat.pivot[i] = next.clamp(lo[i], hi[i]);
                }
                Handle::Tilt(t) => {
                    let turned = flat.tilt[t] + (moved / reach).to_degrees();
                    flat.tilt[t] = turned.clamp(-80.0, 80.0);
                }
            }
        }
        self.held = held;
        busy
    }

    fn draw_handles(&self, painter: &egui::Painter, projector: &Projector, piece: &Piece, view: Rect) {
        let (middle, half, _) = self.sheet(piece);
        let places = self.places(projector, piece, view);
        let offset = self.offset(piece);
        let seam = self.setup.flat.seam();
        let corner = |x: f64, y: f64| seam.origin + seam.rotation * DVec3::new(x * half.x, y * half.y, 0.0);
        let sheet = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
        self.draw_mirrored(painter, projector, &sheet, offset);
        let place = |v: DVec3| projector.to_screen(middle + seam.rotation * v);
        for (n, p) in places.spots.iter().enumerate() {
            let Some(at) = p.and_then(place) else { continue };
            if n == 0 {
                // A little below its head, if it starts behind the eye.
                let start = place(places.base).or_else(|| place(p.unwrap_or_default() * 0.9));
                arrow(painter, start, at, "Move");
            } else {
                knob(painter, at, ["", "Tilt", "Turn"][n]);
            }
        }
    }

    /// An arrow that a size can be dragged by. It starts at `from`, points
    /// `way`, and its head is a little past `value`. Returns whether the
    /// pointer is on it.
    pub(super) fn size_handle(
        &self,
        ui: &mut egui::Ui,
        projector: &Projector,
        name: &str,
        (from, way): (DVec3, DVec3),
        value: &mut f64,
        range: std::ops::RangeInclusive<f64>,
    ) -> bool {
        let tip = in_reach(projector, from, from + way * (*value + self.arrow_room()));
        let Some(at) = projector.to_screen(tip) else { return false };
        let area = Rect::from_center_size(at, Vec2::splat(34.0));
        let r = ui.interact(area, ui.scope_id().with(("size", name)), Sense::drag());
        spot(ui, &format!("handle {name}"), &r);
        if let Some(moved) = drag_along(&r, projector, tip, way, value.max(20.0)) {
            // Finer steps with Shift.
            let fine = if ui.input(|i| i.modifiers.shift) { 0.1 } else { 1.0 };
            *value = (*value + moved * fine).clamp(*range.start(), *range.end());
        }
        let on = r.hovered() || r.dragged();
        if on {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        on
    }

    /// Room for the arrow's shaft, so its head never covers what it changes.
    pub(super) fn arrow_room(&self) -> f64 {
        self.camera.distance as f64 * 0.045
    }

    pub(super) fn draw_size(
        &self,
        painter: &egui::Painter,
        projector: &Projector,
        (from, way): (DVec3, DVec3),
        value: f64,
        text: &str,
    ) {
        let tip = in_reach(projector, from, from + way * (value + self.arrow_room()));
        if let Some(at) = projector.to_screen(tip) {
            arrow(painter, projector.to_screen(from), at, "");
            tag(painter, at + vec2(22.0, -10.0), text);
        }
    }

    /// Whether the seam passes this piece by.
    fn stays_whole(&self, piece: &Piece) -> bool {
        if self.setup.cuts_colors(&self.project.pieces) {
            self.setup.side_of(piece.filament()).is_some()
        } else {
            self.setup.everything && self.setup.keep_of(piece).is_some()
        }
    }

    /// The model without anything around it.
    pub(super) fn plain_scene(&self) -> Scene {
        let mut scene = Scene::default();
        for p in self.project.pieces.iter().filter(|p| p.visible) {
            let color = |n: &(u8, usize)| {
                let n = if n.0 == 0 { p.filament() } else { n.0 };
                Vec3::from_array(self.project.filament_color(n))
            };
            let draw = p.body.draw();
            scene.pieces.push(DrawPiece {
                id: p.id,
                mesh: draw.clone(),
                offset: Vec3::ZERO,
                turn: glam::Quat::IDENTITY,
                colors: draw.runs.iter().map(color).collect(),
                selected: false,
                seam: false,
                ghost: false,
                paint: None,
            });
        }
        scene
    }

    fn scene(&self, target: Option<&Piece>) -> Scene {
        let mut scene = Scene::default();
        let whole = |p: &&Piece| !self.stays_whole(p);
        let cutting: Vec<u64> = self.targets().filter(whole).map(|p| p.id).collect();
        let true_colors = self.true_colors && self.project.colored();
        // Ticked colors stand out by dimming the others on that object.
        let dimmed: Vec<u64> = if self.spots_ticked() {
            self.object().iter().map(|p| p.id).collect()
        } else {
            vec![]
        };
        // Around the model there is no flat face to look at, so what the keys
        // go into is shown through the model instead.
        let ghosts: Vec<u64> =
            if self.panel == Panel::Key && self.setup.tool == Tool::Around && !self.scattered() {
                self.object().iter().map(|p| p.id).collect()
            } else {
                vec![]
            };
        for p in self.project.pieces.iter().filter(|p| p.visible) {
            let own = p.filament();
            let color = |paint: u8| {
                let filament = if paint == 0 { own } else { paint };
                let color = if true_colors {
                    self.project.filament_color(filament)
                } else {
                    PALETTE[p.color % PALETTE.len()]
                };
                let dim = dimmed.contains(&p.id) && !self.picked.contains(&filament);
                Vec3::from_array(if dim { color.map(|c| 0.2 + c * 0.12) } else { color })
            };
            let (turn, offset) = self.pose(p);
            let draw = p.body.draw();
            scene.pieces.push(DrawPiece {
                id: p.id,
                mesh: draw.clone(),
                offset: offset.as_vec3(),
                turn: turn.as_quat(),
                colors: draw.runs.iter().map(|(n, _)| color(*n)).collect(),
                selected: Some(p.mark) == self.setup.selected && self.project.pieces.len() > 1,
                seam: false,
                ghost: ghosts.contains(&p.id),
                paint: None,
            });
        }
        if self.panel == Panel::Export {
            self.plate_scene(&mut scene);
            return scene;
        }
        self.add_bed(&mut scene.lines, bounds(&self.project.pieces));
        let Some(piece) = target.filter(|_| !self.scattered()) else { return scene };
        let tool = match self.panel {
            Panel::Slice(tool) => tool,
            Panel::Key => self.setup.tool,
            _ => return scene,
        };
        match tool {
            Tool::Around | Tool::Plug => self.lasso_scene(&mut scene, piece),
            Tool::Draw if self.pen.is_some() => return scene,
            Tool::Draw => self.line_scene(&mut scene, piece),
            Tool::Flat => self.flat_scene(&mut scene, piece),
        }
        if !matches!(scene.seam, SeamPaint::None) {
            scene.pieces.iter_mut().for_each(|p| p.seam = cutting.contains(&p.id));
            if self.panel == Panel::Key {
                // The sheet would only be in the way of the open face.
                scene.open = true;
                scene.glass.clear();
            }
        }
        if self.setup.keyed {
            self.key_scene(&mut scene, piece);
        } else if matches!(tool, Tool::Flat | Tool::Draw) && !self.stays_whole(piece) {
            self.joint_scene(&mut scene, piece);
        }
        scene
    }

    /// Outlines of the pegs or dowels that will be made.
    fn joint_scene(&self, scene: &mut Scene, piece: &Piece) {
        let Some(preview) = self.current_preview() else { return };
        let Some(frame) = (match self.setup.tool {
            Tool::Flat => Some(self.setup.flat.seam()),
            _ => preview.frame,
        }) else {
            return;
        };
        let middle = frame.origin + self.offset(piece);
        let at = |x: f64, y: f64, z: f64| middle + frame.rotation * DVec3::new(x, y, z);
        let bright = [1.0, 0.80, 0.45, 0.9];
        let j = &self.setup.real_joint();
        for c in self.joints() {
            let color = if preview.fits(c) { bright } else { [1.0, 0.35, 0.3, 1.0] };
            let (low, high) = preview.span(c, j);
            let depths = match j.kind {
                JointKind::Dowels => [low - j.depth, high + j.depth],
                _ if j.flip => [high, low - j.depth],
                _ => [low, high + j.depth],
            };
            const N: usize = 24;
            let rim = |z: f64, i: usize| {
                let p = c + DVec2::from_angle(TAU * i as f64 / N as f64) * j.diameter / 2.0;
                at(p.x, p.y, z)
            };
            for i in 0..N {
                for &z in &depths {
                    line(&mut scene.top_lines, rim(z, i), rim(z, i + 1), color);
                }
                if i % 6 == 0 {
                    line(&mut scene.top_lines, rim(depths[0], i), rim(depths[1], i), color);
                }
            }
        }
    }

    fn flat_scene(&self, scene: &mut Scene, piece: &Piece) {
        let seam = self.setup.flat.seam();
        let normal = seam.normal();
        scene.seam = SeamPaint::Plane(normal.as_vec3().extend(normal.dot(seam.origin) as f32));
        let (middle, half, _) = self.sheet(piece);
        let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(x, y)| middle + seam.rotation * DVec3::new(x * half.x, y * half.y, 0.0));
        let glass = [1.0, 0.58, 0.20, 0.13];
        scene.glass = [0, 1, 2, 0, 2, 3].map(|i| vertex(corners[i], glass)).to_vec();
        let edge = [1.0, 0.62, 0.25, 0.7];
        for i in 0..4 {
            line(&mut scene.lines, corners[i], corners[(i + 1) % 4], edge);
        }
    }

    /// The printer bed under the model, for scale.
    pub(super) fn add_bed(&self, lines: &mut Vec<Vertex>, around: Option<(DVec3, DVec3)>) {
        if bare() {
            return;
        }
        let Some((lo, hi)) = around else { return };
        let corner =
            DVec3::new((lo.x + hi.x - self.bed.x) / 2.0, (lo.y + hi.y - self.bed.y) / 2.0, lo.z);
        let (w, d) = (self.bed.x, self.bed.y);
        let step = if w.max(d) > 1000.0 { 100.0 } else { 20.0 };
        let mut add = |along: DVec3, length: DVec3, size: f64| {
            let count = (size / step).ceil() as usize;
            for i in 0..=count {
                let t = (i as f64 * step).min(size);
                let alpha = if i == 0 || i == count { 0.45 } else { 0.13 };
                let a = corner + along * t;
                line(lines, a, a + length, [0.62, 0.68, 0.76, alpha]);
            }
        };
        add(DVec3::X, DVec3::Y * d, w);
        add(DVec3::Y, DVec3::X * w, d);
    }
}

fn pos(x: f32, y: f32) -> Pos2 {
    Pos2::new(x, y)
}

/// Millimetres that a handle at `at` was dragged along `way`, at most a fifth
/// of `reach` in one go.
fn drag_along(
    r: &egui::Response,
    projector: &Projector,
    at: DVec3,
    way: DVec3,
    reach: f64,
) -> Option<f64> {
    if !r.dragged() {
        return None;
    }
    // Screen pixels per millimetre along the handle's path.
    let step = reach * 0.01;
    let track = projector.to_screen(at + way * step)? - projector.to_screen(at)?;
    let length = track.length_sq();
    if length < 1e-6 {
        return None;
    }
    let moved = (r.drag_delta().dot(track) / length) as f64 * step;
    Some(moved.clamp(-reach * 0.2, reach * 0.2))
}

fn near(painter: &egui::Painter, at: Pos2, reach: f32) -> bool {
    painter.ctx().input(|i| i.pointer.hover_pos()).is_some_and(|q| q.distance(at) < reach)
}

fn name_at(painter: &egui::Painter, at: Pos2, name: &str) {
    if !name.is_empty() {
        tag(painter, at + vec2(18.0, -28.0), name);
    }
}

fn arrow(painter: &egui::Painter, start: Option<Pos2>, at: Pos2, name: &str) {
    let on = near(painter, at, 18.0);
    let size = if on { 9.0 } else { 7.0 };
    let edge = Stroke::new(1.5, Color32::from_black_alpha(160));
    if let Some(start) = start {
        painter.line_segment([start, at], Stroke::new(2.5, ACCENT));
        let d = (at - start).normalized();
        let side = vec2(-d.y, d.x) * size;
        let tip = vec![at + d * size * 1.6, at + side, at - side];
        painter.add(egui::Shape::convex_polygon(tip, ACCENT, edge));
    }
    if on {
        name_at(painter, at, name);
    }
}

pub(super) fn knob(painter: &egui::Painter, at: Pos2, name: &str) {
    let on = near(painter, at, 14.0);
    let edge = Stroke::new(1.5, Color32::from_black_alpha(160));
    painter.circle(at, if on { 9.0 } else { 7.0 }, PALE, edge);
    if on {
        name_at(painter, at, name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::Camera;

    #[test]
    fn the_arrow_stays_in_reach_when_zoomed_in() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(1500.0, 900.0));
        let clear = Rect::from_min_max(pos(104.0, 64.0), pos(1112.0, 804.0));
        let (half, up) = (DVec2::new(35.0, 30.0), 50.0);
        for tilt in [0.0, 0.5] {
            let turn = DQuat::from_rotation_x(tilt);
            let place = |v: DVec3| DVec3::Z * 60.0 + turn * v;
            for (yaw, pitch) in [(0.0, 0.0), (0.4, 0.15), (2.0, -0.2), (-1.0, 0.7), (0.3, 1.4)] {
                for distance in [400.0, 150.0, 60.0, 25.0, 8.0] {
                    // On the seam where it comes out of a model.
                    let target = place(DVec3::new(8.0, -12.0, 0.0)).as_vec3();
                    let camera = Camera { target, distance, yaw, pitch, flat: false };
                    let projector = camera.projector(rect, clear);
                    let near = distance as f64 * 0.25;
                    let places = Places::new(&projector, (free_part(clear), near), place, half, up);
                    let at = |v| projector.to_screen(place(v)).unwrap();
                    let head = at(places.spots[0].unwrap());
                    assert!(free_part(clear).expand(0.1).contains(head), "{yaw} {pitch} {distance}: {head:?}");
                    // Looking straight along it, there is no length to see.
                    if pitch < 1.0 {
                        let long = head.distance(at(places.base));
                        assert!(long >= 50.0, "{yaw} {pitch} {distance}: {long}");
                    }
                    for knob in places.spots[1..].iter().flatten() {
                        assert!(clear.contains(at(*knob)));
                    }
                    if distance == 400.0 {
                        let ends = [DVec3::Z * up, DVec3::Y * half.y, DVec3::X * half.x];
                        assert!(places.spots.iter().zip(ends).all(|(a, b)| a.unwrap().distance(b) < 1e-3));
                    }
                }
            }
        }
    }
}
