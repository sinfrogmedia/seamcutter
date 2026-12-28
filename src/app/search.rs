//! Lines that the app finds: around a part that was clicked, around what was
//! brushed over, or between colors. And slicing the other side the same way.

use super::look::*;
use super::steps::{Search, middles};
use super::*;
use crate::view::{DrawMesh, DrawPiece, Projector, Scene};
use eframe::egui::{Pos2, Sense, Stroke};
use glam::Vec3;
use seamcutter::find::{Dab, Finder, Found, Mirror, Spot};

/// The pieces, the brush strokes and whether they stand for a whole part.
pub(super) type BrushKey = (Vec<u64>, Vec<Dab>, bool);
pub(super) type SortKey = (Vec<u64>, Vec<(u8, bool)>);
/// The pieces and the place that was clicked.
pub(super) type SpotKey = (Vec<u64>, DVec3);

/// Where the brush has been, on the triangles of the finder.
pub(super) struct Painted {
    ids: Vec<u64>,
    dabs: Vec<Dab>,
    marks: Arc<Vec<bool>>,
    shown: Option<(u64, Arc<DrawMesh>)>,
}

/// What finding lines needs to remember between frames.
pub(super) struct Searches {
    pub known: Latest<Vec<u64>, Search>,
    pub spots: Latest<SpotKey, Vec<Spot>>,
    /// The part that was clicked, until its places are known.
    pub clicked: Option<DVec3>,
    pub brushed: Latest<BrushKey, Result<Found, String>>,
    pub sorted: Latest<SortKey, Result<Found, String>>,
    pub middles: Latest<Vec<u64>, [(Mirror, f64); 2]>,
    painted: Option<Painted>,
    pub erase: bool,
}

impl Searches {
    pub fn new() -> Self {
        Self {
            known: Latest::new(),
            spots: Latest::new(),
            clicked: None,
            brushed: Latest::new(),
            sorted: Latest::new(),
            middles: Latest::new(),
            painted: None,
            erase: false,
        }
    }

    pub fn receive(&mut self) {
        self.known.receive();
        self.spots.receive();
        self.brushed.receive();
        self.sorted.receive();
        self.middles.receive();
    }

    /// Forgets what was found on pieces that aren't there any more. The middles
    /// are small, and of the first pieces anyway.
    pub fn keep(&mut self, all: impl Fn(&[u64]) -> bool) {
        self.known.keep(|k| all(k));
        self.spots.keep(|k| all(&k.0));
        self.brushed.keep(|k| all(&k.0));
        self.sorted.keep(|k| all(&k.0));
        if self.painted.as_ref().is_some_and(|p| !all(&p.ids)) {
            self.painted = None;
        }
    }

    #[cfg(debug_assertions)]
    pub fn busy(&self) -> bool {
        self.known.busy()
            || self.spots.busy()
            || self.brushed.busy()
            || self.sorted.busy()
            || self.middles.busy()
            || self.clicked.is_some()
    }
}

/// Paints one more dab, after any that are missing.
fn catch_up(painted: &mut Painted, finder: &Finder, dabs: &[Dab], most: usize) {
    if !dabs.starts_with(&painted.dabs) {
        painted.dabs.clear();
        painted.marks = Arc::new(finder.no_marks());
        painted.shown = None;
    }
    let from = painted.dabs.len();
    if from == dabs.len() {
        return;
    }
    let marks = Arc::make_mut(&mut painted.marks);
    for dab in dabs[from..].iter().take(most) {
        finder.mark(marks, dab);
        painted.dabs.push(*dab);
    }
    painted.shown = None;
}

impl App {
    /// Moves on whatever is being looked for. `around` is what is known about
    /// the pieces with these numbers.
    pub(super) fn refresh_search(
        &mut self,
        ctx: &egui::Context,
        ids: &[u64],
        around: &Arc<Around>,
    ) {
        let ids = ids.to_vec();
        let a = around.clone();
        self.search.known.ask(ctx, &ids, move || Search::new(a));
        let Some(known) = self.search.known.get(&ids).cloned() else { return };
        let Some(way) = self.setup.lasso().map(|l| l.way) else { return };
        if way == Way::Part {
            self.refresh_part(ctx, ids, known);
        } else if way == Way::Brush {
            self.refresh_brush(ctx, ids, known);
        } else if way == Way::Sort {
            let sides = self.setup.sorted.clone();
            let both = [true, false].iter().all(|s| sides.iter().any(|c| c.1 == *s));
            let mut line = None;
            if both {
                let key = (ids, sides);
                let k = key.clone();
                self.search.sorted.ask(ctx, &key, move || {
                    known.finder.between_colors(&known.around.skin, &known.trials, &k.1)
                });
                line = self.search.sorted.get(&key).and_then(|r| (**r).as_ref().ok());
            }
            let line = line.map(|f| f.line.clone());
            if let Some(lasso) = self.setup.lasso_mut()
                // Or else an area may have been clicked.
                && (both || lasso.border.as_ref().is_none_or(|l| l.area.is_none()))
            {
                lasso.border = line;
            }
        }
    }

    fn refresh_part(&mut self, ctx: &egui::Context, ids: Vec<u64>, known: Arc<Search>) {
        let Some(click) = self.search.clicked else { return };
        let key = (ids, click);
        let k = known.clone();
        self.search.spots.ask(ctx, &key, move || k.finder.spots(&k.around.skin, click));
        if self.search.spots.failed(&key) {
            self.search.clicked = None;
        }
        let Some(spots) = self.search.spots.get(&key).cloned() else { return };
        self.search.clicked = None;
        let Some(lasso) = self.setup.lasso_mut() else { return };
        lasso.clear();
        if let Some(first) = spots.first() {
            lasso.border = known.finder.line_at(first, 0.0);
            lasso.spots = spots.to_vec();
        } else {
            let text = "There is no narrow place to slice there. Click a part that sticks out, or \
                        use the brush.";
            self.say(ctx, text, BAD);
        }
    }

    fn refresh_brush(&mut self, ctx: &egui::Context, ids: Vec<u64>, known: Arc<Search>) {
        let dabs = self.setup.lasso().map_or(vec![], |l| l.dabs.clone());
        let painted = self.search.painted.get_or_insert_with(|| Painted {
            ids: ids.clone(),
            dabs: vec![],
            marks: Arc::new(known.finder.no_marks()),
            shown: None,
        });
        if painted.ids != ids {
            painted.ids.clone_from(&ids);
            painted.dabs.clear();
            painted.marks = Arc::new(known.finder.no_marks());
            painted.shown = None;
        }
        // After undoing there can be many, so not all at once.
        catch_up(painted, &known.finder, &dabs, 24);
        if painted.shown.is_none() {
            // Raised just enough to show in front of the model.
            let raise = self.camera.distance as f64 * 0.0006;
            let verts = known.finder.shown(&painted.marks, raise);
            let tris: Vec<[u32; 3]> =
                (0..verts.len() as u32 / 3).map(|i| [i * 3, i * 3 + 1, i * 3 + 2]).collect();
            let mesh = DrawMesh { runs: vec![(0, tris.len())], verts, tris };
            painted.shown = Some((next_id(), Arc::new(mesh)));
        }
        if painted.dabs.len() < dabs.len() {
            ctx.request_repaint();
            return;
        }
        // Not before the brush is lifted.
        if self.stroke.is_some() {
            return;
        }
        let marks = painted.marks.clone();
        let mut line = None;
        if marks.contains(&true) {
            let widest = dabs.iter().map(|d| d.radius).fold(0.0, f64::max);
            // What is painted for a plug-in piece is closer to what is meant.
            let plug = self.setup.tool == Tool::Plug;
            let reach = if plug { (widest * 0.3).clamp(0.6, 2.0) } else { widest.clamp(1.5, 8.0) };
            let whole = self.setup.whole_part && self.setup.tool == Tool::Around;
            let key = (ids, dabs, whole);
            self.search.brushed.ask(ctx, &key, move || {
                let skin = &known.around.skin;
                let part = |most| {
                    if whole { known.finder.whole_part(skin, &marks, most) } else { None }
                };
                // All but stray strokes are on the part.
                if let Some(found) = part(0.93) {
                    return Ok(found);
                }
                // Where it is joined twice, it may still come off further out.
                known.finder.around_marks(&marks, reach).or_else(|why| part(0.4).ok_or(why))
            });
            line = self.search.brushed.get(&key).and_then(|r| (**r).as_ref().ok());
        }
        let line = line.map(|f| f.line.clone());
        if let Some(lasso) = self.setup.lasso_mut() {
            lasso.border = line;
        }
    }

    /// The settings of the part, the brush or the colors.
    pub(super) fn search_panel(&mut self, ui: &mut egui::Ui) {
        let ids: Vec<u64> = self.object().iter().map(|p| p.id).collect();
        let Some(known) = self.search.known.get(&ids).cloned() else {
            if self.search.known.failed(&ids) {
                note(ui, "This model is too complex for that. Try a stroke or points.");
            } else {
                waiting(ui, "Getting to know the shape…");
            }
            return;
        };
        match self.setup.lasso().map(|l| l.way) {
            Some(Way::Part) => self.part_panel(ui, &known),
            Some(Way::Brush) => self.brush_panel(ui, ids),
            Some(Way::Sort) => self.sort_panel(ui, ids),
            _ => {}
        }
    }

    fn part_panel(&mut self, ui: &mut egui::Ui, known: &Search) {
        if self.search.clicked.is_some() {
            waiting(ui, "Looking for the narrowest place…");
            return;
        }
        let Some(lasso) = self.setup.lasso_mut() else { return };
        if lasso.spots.is_empty() || lasso.border.is_none() {
            return;
        }
        let mut changed = false;
        if lasso.spots.len() > 1 {
            let n = lasso.spots.len();
            let mut place = lasso.spot + 1;
            let hint = "Other narrow places around this part, such as the wrist and the shoulder";
            if stepper(ui, &format!("Place of {n}"), hint, &mut place, 1..=n) {
                (lasso.spot, lasso.shift, changed) = (place - 1, 0.0, true);
            }
        }
        let hint = "Moves the line along the part. More to the right takes more off";
        let r = Row { name: "Move", hint, unit: " mm", range: -20.0..=20.0 };
        let mut shift = lasso.shift;
        changed |= row(ui, r, &mut shift);
        if changed
            && let Some(spot) = lasso.spots.get(lasso.spot)
            // Where the part ends, the last line stays.
            && let Some(line) = known.finder.line_at(spot, shift)
        {
            (lasso.border, lasso.shift) = (Some(line), shift);
        }
    }

    fn brush_panel(&mut self, ui: &mut egui::Ui, ids: Vec<u64>) {
        let list = [
            (false, "Paint", "Marks what should come off"),
            (true, "Erase", "Takes marks away again"),
        ];
        choices(ui, &mut self.search.erase, &list);
        let r = Row { name: "Size", hint: "Radius of the brush", unit: " mm", range: 1.0..=40.0 };
        row(ui, r, &mut self.setup.brush);
        if self.setup.tool == Tool::Around {
            let hint = "Paints the back of the part, too, so that you don't have to turn the model";
            tick(ui, &mut self.setup.through, "Paint right through", hint);
            let hint = "A few strokes over a head take off the whole head. Turn it off to follow \
                        the edge of the paint";
            tick(ui, &mut self.setup.whole_part, "Take the whole part", hint);
        }
        let dabs = self.setup.lasso().map_or(vec![], |l| l.dabs.clone());
        if dabs.is_empty() || self.stroke.is_some() {
            return;
        }
        let whole = self.setup.whole_part && self.setup.tool == Tool::Around;
        match self.search.brushed.get(&(ids, dabs, whole)).map(|r| (**r).clone()) {
            Some(Err(why)) => problem(ui, &why),
            Some(Ok(found)) if found.missed > 0.1 && whole => {
                note(ui, "It is joined in several places, so this is the nearest place to slice.");
            }
            Some(Ok(_)) => {}
            None if self.search.painted.as_ref().is_some_and(|p| p.marks.contains(&true)) => {
                waiting(ui, "Tidying up the edge…");
            }
            None => {}
        }
    }

    fn sort_panel(&mut self, ui: &mut egui::Ui, ids: Vec<u64>) {
        let used = colors_in(&self.object());
        for &n in &used {
            let name = self.project.filament_name(n);
            let short = name.split(" (").next().unwrap_or_default().to_owned();
            let color = to_color32(self.project.filament_color(n));
            let now = self.setup.sorted.iter().find(|s| s.0 == n).map(|s| s.1);
            let mut side = now;
            ui.horizontal(|ui| {
                let (rect, r) = ui.allocate_exact_size(vec2(92.0, 36.0), Sense::hover());
                dot(ui.painter(), rect.left_center() + vec2(9.0, 0.0), 8.0, color);
                let at = rect.left_center() + vec2(24.0, 0.0);
                ui.painter().text(at, Align2::LEFT_CENTER, short, plain(14.0), TEXT);
                r.on_hover_text(name);
                ui.push_id(n, |ui| {
                    let list = [
                        (Some(true), "1", "On the first piece only"),
                        (None, "Either", "On both pieces, or wherever it fits best"),
                        (Some(false), "2", "On the second piece only"),
                    ];
                    if color_side(ui, n, &mut side, &list) {
                        self.setup.sorted.retain(|s| s.0 != n);
                        self.setup.sorted.extend(side.map(|s| (n, s)));
                        if let Some(lasso) = self.setup.lasso_mut() {
                            lasso.border = None;
                        }
                    }
                });
            });
        }
        let sides = self.setup.sorted.clone();
        if ![true, false].iter().all(|s| sides.iter().any(|c| c.1 == *s)) {
            return;
        }
        match self.search.sorted.get(&(ids, sides)).map(|r| (**r).clone()) {
            None => waiting(ui, "Looking for the best seam…"),
            Some(Err(why)) => problem(ui, &why),
            Some(Ok(found)) => {
                if let Some(n) = found.shared {
                    let name = self.project.filament_name(n);
                    note(ui, format!("{name} is on both sides of the seam, so it is on both pieces."));
                }
                if found.missed > 0.05 {
                    let percent = found.missed * 100.0;
                    note(ui, format!("Up to {percent:.0}% of a piece's colors end up on the other one."));
                }
            }
        }
    }

    /// Handles the pointer for the ways that are found here. Returns whether a
    /// drag is taken, and whether a click is.
    pub(super) fn search_pointer(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        projector: &Projector,
        offset: DVec3,
        around: &Around,
    ) -> (bool, bool) {
        let Some(way) = self.setup.lasso().map(|l| l.way) else { return (false, false) };
        let hit = |at: Pos2| {
            let (from, to) = projector.ray(at);
            let (from, to) = (from - offset, to - offset);
            around.skin.hit(from, to).map(|(p, _)| (p, (to - from).normalize()))
        };
        let Some(known) = self.search.known.get(&around.ids).cloned() else { return (false, false) };
        let over = response.hover_pos().and_then(hit).is_some();
        if way == Way::Part {
            if over && !response.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let clicked = response.interact_pointer_pos().filter(|_| response.clicked());
            let on = clicked.and_then(hit);
            if let Some((p, _)) = on {
                self.search.clicked = Some(p);
            }
            return (false, on.is_some());
        }
        if way != Way::Brush {
            return (false, false);
        }
        let primary = egui::PointerButton::Primary;
        if over {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        let mut fresh = false;
        if response.drag_started_by(primary) || (response.clicked() && self.stroke.is_none()) {
            let start = ui.input(|i| i.pointer.press_origin()).or(response.interact_pointer_pos());
            self.stroke = start.filter(|at| hit(*at).is_some());
            fresh = self.stroke.is_some();
        }
        let Some(last) = self.stroke else { return (false, false) };
        let now = ui.input(|i| i.pointer.latest_pos()).unwrap_or(last);
        let through = self.setup.through && self.setup.tool == Tool::Around;
        let (radius, erase) = (self.setup.brush, self.search.erase);
        let pixel = self.camera.pixel(response.rect.height()) as f64;
        // Close enough together to make an even stroke.
        let gap = (radius / pixel * 0.4).max(2.0) as f32;
        let steps = (last.distance(now) / gap) as usize;
        let places = (0..=steps).skip(!fresh as usize).map(|i| {
            if steps == 0 { last } else { last + (now - last).normalized() * gap * i as f32 }
        });
        let mut at = last;
        for place in places {
            at = place;
            if let Some((p, way)) = hit(place)
                && let Some(lasso) = self.setup.lasso_mut()
            {
                let deep = if through { known.finder.depth(p, way) } else { 0.0 };
                lasso.dabs.push(Dab { at: p, way, radius, deep, erase });
                lasso.border = None;
            }
        }
        self.stroke = response.dragged_by(primary).then_some(at);
        (true, true)
    }

    pub(super) fn search_scene(&self, scene: &mut Scene, offset: DVec3) {
        let Some(lasso) = self.setup.lasso().filter(|l| l.way == Way::Brush) else { return };
        let Some(painted) = self.search.painted.as_ref().filter(|_| !lasso.dabs.is_empty()) else {
            return;
        };
        if let Some((id, mesh)) = painted.shown.as_ref().filter(|(_, m)| !m.tris.is_empty()) {
            scene.pieces.push(DrawPiece {
                id: *id,
                mesh: mesh.clone(),
                offset: offset.as_vec3(),
                turn: glam::Quat::IDENTITY,
                colors: vec![Vec3::new(0.93, 0.25, 0.85)],
                selected: false,
                seam: false,
                ghost: false,
                paint: None,
            });
        }
    }

    /// The brush around the pointer.
    pub(super) fn draw_brush(&self, painter: &egui::Painter) {
        if !self.setup.lasso().is_some_and(|l| l.way == Way::Brush) {
            return;
        }
        let Some(at) = painter.ctx().input(|i| i.pointer.hover_pos()) else { return };
        if painter.ctx().layer_id_at(at).is_some_and(|l| l.order != egui::Order::Background) {
            return;
        }
        let radius = self.setup.brush as f32 / self.camera.pixel(painter.clip_rect().height());
        painter.circle_stroke(at, radius, Stroke::new(3.0, Color32::from_black_alpha(120)));
        let color = if self.search.erase { Color32::WHITE } else { Color32::from_rgb(240, 90, 220) };
        painter.circle_stroke(at, radius, Stroke::new(1.5, color));
    }

    // -------------------------------------------------------- other side

    /// Finds the middle of the model when it is needed.
    pub(super) fn refresh_mirror(&mut self, ctx: &egui::Context) {
        if !self.setup.mirrored || self.busy.is_some() {
            return;
        }
        // Each of these takes a copy of the model, so they take turns.
        if self.around.busy() || self.search.known.busy() {
            return;
        }
        // As it was before anything was sliced off.
        let first = self.project.steps.first().map(|s| s.before.clone());
        let pieces = first.map_or_else(|| self.project.pieces.clone(), |p| p.to_vec());
        let ids: Vec<u64> = pieces.iter().map(|p| p.id).collect();
        self.search.middles.ask(ctx, &ids, move || middles(&pieces));
        if self.search.middles.failed(&ids) {
            self.setup.mirrored = false;
            self.say(ctx, "The middle of this model couldn't be found.", BAD);
        }
        if self.setup.mirror.is_none()
            && let Some([x, y]) = self.search.middles.get(&ids).map(|m| **m)
        {
            // Most things face the front, so left and right come first.
            let pick = if y.1 < x.1 * 0.5 && x.1 > SAME { y } else { x };
            self.setup.mirror = Some(pick.0);
        }
    }

    pub(super) fn mirror_panel(&mut self, ui: &mut egui::Ui) {
        if self.setup.tool == Tool::Flat && self.setup.level() && self.setup.flat.tilt == [0.0; 2] {
            return;
        }
        let hint = "Makes the same cut and joint on the other arm, leg or side";
        if tick(ui, &mut self.setup.mirrored, "Slice the other side, too", hint) {
            self.setup.mirror = None;
        }
        if !self.setup.mirrored {
            return;
        }
        let Some(mirror) = self.setup.mirror else {
            waiting(ui, "Looking for the middle of the model…");
            return;
        };
        let mut axis = mirror.axis;
        let list = [
            (0, "Left and right", "The other side is across from left to right"),
            (1, "Front and back", "The other side is across from front to back"),
        ];
        let known = self.search.middles.last().map(|(_, m)| **m);
        if choices(ui, &mut axis, &list) && let Some(known) = known {
            self.setup.mirror = Some(known[axis].0);
        }
        if known.is_some_and(|k| k[axis].1 > SAME) {
            note(ui, "The two sides of this model differ. Check that the pale line fits.");
        }
    }

    /// The seam on the other side, as lines on the view.
    pub(super) fn draw_mirrored(&self, painter: &egui::Painter, projector: &Projector, points: &[DVec3], offset: DVec3) {
        let Some(mirror) = self.setup.mirror.filter(|_| self.setup.mirrored) else { return };
        let at: Vec<Option<Pos2>> =
            points.iter().map(|p| projector.to_screen(mirror.point(*p) + offset)).collect();
        for i in 0..at.len() {
            if let (Some(a), Some(b)) = (at[i], at[(i + 1) % at.len()]) {
                painter.line_segment([a, b], Stroke::new(3.0, Color32::from_black_alpha(110)));
                painter.line_segment([a, b], Stroke::new(1.6, Color32::from_rgb(190, 255, 200)));
            }
        }
    }
}

/// Sides that differ by less than this share of the model's size are alike.
const SAME: f64 = 0.012;

fn waiting(ui: &mut egui::Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(text);
    });
}

fn problem(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).size(13.5).color(BAD)).wrap());
}

/// Which piece a color goes to.
fn color_side(ui: &mut egui::Ui, n: u8, side: &mut Option<bool>, list: &[(Option<bool>, &str, &str)]) -> bool {
    let changed = choices(ui, side, list);
    // The names repeat, so scripted runs get them with the color.
    let area = ui.min_rect();
    for (i, (_, name, _)) in list.iter().enumerate() {
        let w = area.width() / list.len() as f32;
        let min = area.min + vec2(w * i as f32, 0.0);
        let rect = egui::Rect::from_min_size(min, vec2(w, area.height()));
        spot_at(ui, &format!("color {n} {name}"), rect);
    }
    changed
}
