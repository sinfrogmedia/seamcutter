//! The outline tool: a line that is clicked or drawn over the model, clings to
//! its creases, and is filled once it closes.

use super::*;
use seamcutter::painter::Wire;

/// How close to the first point the pointer has to be to close the line.
const CLOSE: f32 = 14.0;
/// How far the pointer goes between points while drawing.
const STRIDE: f32 = 28.0;

#[derive(Default)]
pub(super) struct Outline {
    /// The triangles that it goes through.
    points: Vec<usize>,
    /// The line from each point to the next one.
    legs: Vec<Vec<DVec3>>,
    /// Knows the ways from the last point.
    wire: Option<Wire>,
    /// The line to the pointer, and where that is.
    live: Option<(usize, Vec<DVec3>)>,
    /// The line that would close it from the last point.
    closing: Option<Vec<DVec3>>,
    /// Where the pointer was at the last point while drawing.
    drawing: Option<Pos2>,
}

impl Outline {
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    fn can_close(&self) -> bool {
        self.points.len() > 2
    }

    /// Takes the last point away.
    pub fn back(&mut self) {
        self.points.pop();
        self.legs.truncate(self.points.len().saturating_sub(1));
        (self.live, self.closing) = (None, None);
        self.drawing = None;
    }

    fn wire(&mut self, canvas: &Canvas, snap: bool) -> Option<&mut Wire> {
        let last = *self.points.last()?;
        if self.wire.as_ref().is_none_or(|w| w.start() != last || w.snaps() != snap) {
            (self.live, self.closing) = (None, None);
            // The old one goes first, as they are large.
            self.wire = None;
            self.wire = Some(canvas.wire(last, snap));
        }
        self.wire.as_mut()
    }

    /// Goes on to another triangle. Returns whether there is a way.
    fn add(&mut self, canvas: &Canvas, tri: usize, snap: bool) -> bool {
        if self.points.last() == Some(&tri) {
            return true;
        }
        if let Some(wire) = self.wire(canvas, snap) {
            let Some(way) = canvas.way(wire, tri, usize::MAX) else { return false };
            self.legs.push(canvas.drawn(&way));
        }
        self.points.push(tri);
        (self.live, self.closing) = (None, None);
        true
    }

    /// Lets the line follow the pointer. Returns whether it has yet to get there.
    fn follow(&mut self, canvas: &Canvas, tri: usize, snap: bool) -> bool {
        // As much as fits between two frames.
        const STEPS: usize = 120_000;
        let Some(wire) = self.wire(canvas, snap) else { return false };
        let way = canvas.way(wire, tri, STEPS);
        let late = way.is_none() && !wire.is_done();
        if self.live.as_ref().is_none_or(|l| l.0 != tri) {
            match way {
                Some(way) => self.live = Some((tri, canvas.drawn(&way))),
                None if !late => self.live = None,
                None => {}
            }
        }
        late
    }

    /// Finds the line back to the first point. Returns whether that goes on.
    fn look_back(&mut self, canvas: &Canvas, snap: bool) -> bool {
        if !self.can_close() || self.drawing.is_some() {
            return false;
        }
        let first = self.points[0];
        self.wire(canvas, snap);
        if self.closing.is_none()
            && let Some(wire) = &mut self.wire
        {
            self.closing = canvas.way(wire, first, 60_000).map(|w| canvas.drawn(&w));
            return self.closing.is_none() && !wire.is_done();
        }
        false
    }
}

/// The outline that a touch filled, if it did.
fn filled(touch: &Touch) -> Option<Op> {
    let mut op = touch.ops.first()?;
    while let Op::Beside { op: inner, .. } = op {
        op = inner;
    }
    matches!(op, Op::Outline { .. }).then(|| op.clone())
}

impl App {
    /// Returns whether the pointer is used for the line.
    pub(super) fn outline_pointer(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        projector: &Projector,
        height: f32,
    ) -> bool {
        let primary = egui::PointerButton::Primary;
        let reach = (self.camera.pixel(height) as f64 * 12.0).min(4.0);
        let room = &mut self.paint;
        let (snap, line) = (room.snap, &mut room.outline);
        let Some(canvas) = &mut room.canvas else { return false };
        canvas.light(None);
        let canvas = &*canvas;
        let first = line.points.first().and_then(|&t| projector.to_screen(canvas.spot(t)));
        let ends = |line: &Outline, at: Pos2, near: f32| {
            line.can_close() && first.is_some_and(|f| f.distance(at) < near)
        };
        let place = |at: Pos2| {
            let (from, to) = projector.ray(at);
            let tri = canvas.hit(from, to)?.0;
            Some(if snap { canvas.crease(tri, reach, from) } else { tri })
        };
        let mut close = false;
        let mut lost = false;
        let shift = ui.input(|i| i.modifiers.shift);
        let pressed = ui.input(|i| i.pointer.press_origin()).or(response.interact_pointer_pos());
        let clicked = response.clicked_by(primary) && !shift;
        let starts = response.drag_started_by(primary) && !shift;
        let mut taken = false;
        if let Some(at) = pressed.filter(|_| clicked || starts) {
            if clicked && ends(line, at, CLOSE) {
                (close, taken) = (true, true);
            } else if let Some(tri) = place(at) {
                lost |= !line.add(canvas, tri, snap);
                line.drawing = starts.then_some(at);
                taken = true;
            }
        }
        if response.double_clicked_by(primary) && line.can_close() {
            close = true;
        }
        if let (Some(last), Some(now)) = (line.drawing, response.interact_pointer_pos()) {
            taken = true;
            let done = !response.dragged_by(primary);
            if done && ends(line, now, CLOSE * 1.7) {
                close = true;
            } else if now.distance(last) > if done { 4.0 } else { STRIDE }
                && let Some(tri) = place(now)
            {
                lost |= !line.add(canvas, tri, snap);
                line.drawing = Some(now);
            }
            if done {
                line.drawing = None;
            }
        }
        if let Some(at) = response.hover_pos().filter(|_| !close) {
            let end = ends(line, at, CLOSE).then(|| line.points[0]);
            if let Some(tri) = end.or_else(|| place(at)) {
                if line.follow(canvas, tri, snap) {
                    ui.ctx().request_repaint();
                }
                let icon =
                    if end.is_some() { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Crosshair };
                ui.ctx().set_cursor_icon(icon);
            } else if line.drawing.is_none() {
                line.live = None;
            }
        }
        if !close && line.look_back(canvas, snap) {
            ui.ctx().request_repaint();
        }
        if lost {
            let text = "That is a separate part. Keep the outline on one part of the model.";
            self.say(ui.ctx(), text, TEXT);
        }
        if close {
            self.close_outline(ui.ctx());
        }
        taken
    }

    /// Fills what is inside the line.
    pub(super) fn close_outline(&mut self, ctx: &egui::Context) {
        let room = &mut self.paint;
        let Some(canvas) = room.canvas.as_ref().filter(|_| room.outline.can_close()) else { return };
        let points = room.outline.points.iter().map(|&t| canvas.spot(t)).collect();
        let op = Op::Outline { points, snap: room.snap, flip: false, color: room.color };
        room.begin();
        room.put(op);
        let nothing = room.touches.last().is_some_and(|t| t.ops.is_empty());
        room.end();
        if nothing {
            let text = "Nothing changed. The line has to go around an area that isn't this color yet.";
            self.say(ctx, text, TEXT);
        } else {
            room.outline = Outline::default();
        }
    }

    /// Changes which side of the last outline is filled.
    fn flip_outline(&mut self) {
        let room = &mut self.paint;
        let Some(mut op) = room.touches.last().and_then(filled) else { return };
        room.step(true);
        if let Op::Outline { flip, .. } = &mut op {
            *flip = !*flip;
        }
        room.begin();
        room.put(op);
        room.end();
    }

    pub(super) fn outline_card(&mut self, ui: &mut egui::Ui) {
        let room = &mut self.paint;
        let count = room.outline.points.len();
        note(ui, match count {
            0 => "Click around an area, or draw around it. What is inside gets the color.",
            1 | 2 => "Go on around the area. Backspace takes the last point back.",
            _ => "Click the first point or press Enter to fill. The dashes show how it closes from the last point.",
        });
        let hint = "The line clings to creases near it. Switch it off for straight lines";
        tick(ui, &mut room.snap, "Follow creases", hint);
        // Outside of one side and outside of the other would be everything.
        let flips = count == 0 && !room.both && room.touches.last().and_then(filled).is_some();
        ui.horizontal(|ui| {
            if flips {
                let hint = "Fills what is outside the line instead of what is inside";
                if button(ui, "Fill the other side", true).on_hover_text(hint).clicked() {
                    self.flip_outline();
                }
                return;
            }
            let hint = "Closes the line and fills it (Enter)";
            if button(ui, "Close and fill", count > 2).on_hover_text(hint).clicked() {
                self.close_outline(&ui.ctx().clone());
            }
            if button(ui, "Start over", count > 0).on_hover_text("Esc").clicked() {
                self.paint.outline = Outline::default();
            }
        });
    }

    pub(super) fn draw_outline(
        &self,
        painter: &egui::Painter,
        response: &egui::Response,
        projector: &Projector,
    ) {
        let room = &self.paint;
        let (line, Some(canvas)) = (&room.outline, &room.canvas) else { return };
        if room.tool != PaintTool::Outline {
            return;
        }
        // What is behind the model shows faintly.
        let place = |p: DVec3| {
            let at = projector.to_screen(p)?;
            let (from, to) = projector.ray(at);
            let front = canvas.hit(from, to).is_none_or(|h| h.1.distance(from) > p.distance(from) - 1.0);
            Some((at, front))
        };
        let live = line.live.as_ref().map(|l| &l.1);
        let legs: Vec<Vec<(Pos2, bool)>> = line
            .legs
            .iter()
            .chain(live)
            .map(|leg| leg.iter().filter_map(|p| place(*p)).collect())
            .collect();
        let edge = Color32::from_black_alpha(170);
        // How it would close from here, in dashes.
        if let Some(back) = &line.closing {
            let back: Vec<(Pos2, bool)> = back.iter().filter_map(|p| place(*p)).collect();
            for some in back.windows(2).step_by(3) {
                let faint = if some[0].1 { 0.9 } else { 0.25 };
                let ends = [some[0].0, some[1].0];
                painter.line_segment(ends, Stroke::new(4.0, edge.gamma_multiply(faint)));
                painter.line_segment(ends, Stroke::new(2.0, Color32::WHITE.gamma_multiply(faint)));
            }
        }
        for (wide, color) in [(5.0, edge), (2.5, ACCENT)] {
            for leg in &legs {
                for some in leg.windows(2) {
                    let shown = some[0].1 && some[1].1;
                    let color = if shown { color } else { color.gamma_multiply(0.25) };
                    painter.line_segment([some[0].0, some[1].0], Stroke::new(wide, color));
                }
            }
        }
        for (i, &t) in line.points.iter().enumerate() {
            let Some((at, front)) = place(canvas.spot(t)) else { continue };
            let faint = if front { 1.0 } else { 0.25 };
            let big = i == 0 && line.can_close();
            let near = big && response.hover_pos().is_some_and(|h| h.distance(at) < CLOSE);
            let size = if near { 9.0 } else if big { 7.0 } else { 4.0 };
            painter.circle_filled(at, size + 1.5, edge.gamma_multiply(faint));
            let fill = if big { ACCENT } else { Color32::WHITE };
            painter.circle_filled(at, size, fill.gamma_multiply(faint));
        }
        // Where a click would put the next point.
        if let Some(at) = live.and_then(|l| l.last()).and_then(|p| place(*p)) {
            painter.circle_stroke(at.0, 4.5, Stroke::new(1.5, Color32::WHITE));
        }
    }
}
