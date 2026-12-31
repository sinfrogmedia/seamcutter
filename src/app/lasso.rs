//! Lines over the model's surface: along the edge of a color, through points,
//! around a limb with one stroke, or as a circle. The Around tool slices along
//! them; the Plug-in tool takes out what is inside them.

use super::look::*;
use super::stage::line;
use super::steps::{SMOOTH, join_of};
use super::*;
use crate::view::{Projector, Scene, vertex};
use eframe::egui::{Pos2, Rect, Sense, Stroke, Vec2};
use seamcutter::apart;
use seamcutter::around::{self, Film, Ghost, Join};
use seamcutter::plug::{self, Plug};

/// The pieces, the points and whether they close.
pub(super) type TrailKey = (Vec<u64>, Vec<DVec3>, bool);
pub(super) type FilmKey = (Vec<u64>, Vec<DVec3>);
pub(super) type GhostKey = (Vec<u64>, Vec<DVec3>, Join);
/// One for each line.
pub(super) type GhostView = Vec<Ghost>;
pub(super) type PlugKey = (Vec<u64>, Vec<DVec3>, Plug);

/// The sheet that a line spans, to be shown.
pub(super) struct FilmView {
    pub tris: Vec<[DVec3; 3]>,
    /// The middle of each line, and which way is up there.
    pub ends: Vec<(DVec3, DVec3)>,
}

pub(super) struct PlugView {
    lines: Vec<[DVec3; 2]>,
    way: DVec3,
    middle: DVec3,
}

pub(super) const SNAP: f32 = 12.0;

fn middle(points: &[DVec3]) -> DVec3 {
    points.iter().sum::<DVec3>() / points.len().max(1) as f64
}

impl App {
    /// What is known about the selected object, once that has been worked out.
    pub(super) fn known(&self) -> Option<&Arc<Around>> {
        let ids: Vec<u64> = self.object().iter().map(|p| p.id).collect();
        self.around.get(&ids)
    }

    pub(super) fn too_complex(&self) -> bool {
        let ids: Vec<u64> = self.object().iter().map(|p| p.id).collect();
        self.around.failed(&ids)
    }

    /// The finished line of the current tool. While a point is dragged it may
    /// lag a little behind.
    pub(super) fn lasso_line(&self) -> Option<&Loop> {
        let lasso = self.setup.lasso()?;
        match &lasso.border {
            Some(border) => Some(border),
            None if lasso.done() => {
                self.trail.last().filter(|(k, _)| k.2).map(|(_, line)| &**line)
            }
            None => None,
        }
    }

    pub(super) fn refresh_lasso(&mut self, ctx: &egui::Context) {
        let wanted = match self.panel {
            Panel::Slice(tool) => matches!(tool, Tool::Around | Tool::Plug),
            Panel::Key => self.setup.tool == Tool::Around,
            _ => false,
        };
        // It takes most of the processor, so it waits for other work.
        if !wanted || self.busy.is_some() {
            return;
        }
        // Splitting colors takes all the memory it can get, and no lines.
        if self.spots_ticked() {
            self.forget_parts();
            return;
        }
        let set = self.object();
        if set.is_empty() {
            return;
        }
        let ids: Vec<u64> = set.iter().map(|p| p.id).collect();
        self.around.ask(ctx, &ids, move || Around::new(&set));
        let Some(around) = self.around.get(&ids).cloned() else { return };
        let tool = self.setup.tool;
        if self.panel != Panel::Key {
            self.refresh_search(ctx, &ids, &around);
        }
        let Some(lasso) = self.setup.lasso_mut() else { return };
        if lasso.way == Way::Border && lasso.border.is_none() && lasso.knots.is_empty() {
            match (&around.loops[..], tool) {
                // With only one there is nothing to choose.
                ([only], Tool::Around) => lasso.border = Some(only.clone()),
                ([], Tool::Around) => lasso.way = Way::Part,
                ([], Tool::Plug) => lasso.way = Way::Circle,
                _ => {}
            }
        }
        if lasso.border.is_none() && lasso.knots.len() > 1 {
            let key = (ids.clone(), lasso.knots.clone(), lasso.done());
            let (k, a) = (key.clone(), around.clone());
            self.trail.ask(ctx, &key, move || a.paths.trace(&k.1, k.2));
        }
        let Some(line) = self.lasso_line().cloned() else { return };
        if self.setup.tool == Tool::Around {
            if let Some(join) = join_of(&self.setup) {
                let key = (ids.clone(), line.trail(), join);
                let (a, line) = (around.clone(), line.clone());
                self.ghost.ask(ctx, &key, move || {
                    let show = |line: Loop| match join {
                        Join::Recess(r) if line.exact() => {
                            apart::preview(&a.skin, &line, &r).unwrap_or_default()
                        }
                        _ => around::ghost(&a.skin, &Film::new(&a.skin, &line, SMOOTH), &join),
                    };
                    line.each().map(show).collect()
                });
            }
            let key = (ids, line.trail());
            self.film.ask(ctx, &key, move || {
                let film = Film::new(&around.skin, &line, SMOOTH);
                let mut tris = film.triangles();
                let mut ends = vec![(tris[0][0], film.up)];
                for l in &line.apart {
                    let film = Film::new(&around.skin, l, SMOOTH);
                    let more = film.triangles();
                    ends.push((more[0][0], film.up));
                    tris.extend(more);
                }
                FilmView { ends, tris }
            });
        } else {
            let plug = self.setup.plug;
            let key = (ids, line.points.clone(), plug);
            self.plug_view.ask(ctx, &key, move || PlugView {
                lines: plug::outline(&around.skin, &line, &plug),
                way: plug::way_in(&around.skin, &line),
                middle: middle(&line.points),
            });
        }
    }

    /// Whether the line is finished and has been laid over the model.
    pub(super) fn lasso_ready(&self) -> bool {
        self.known().is_some() && self.lasso_line().is_some()
    }

    /// What is wrong with the joint's size, once that is known.
    pub(super) fn joint_trouble(&self) -> Option<String> {
        let line = self.lasso_line()?;
        if line.area.is_none() {
            return self.trouble_at(0);
        }
        // Those are told in the list of what comes off.
        let glued: Vec<bool> = line.each().map(|l| l.glue).collect();
        let count = (0..glued.len()).filter(|&i| !glued[i] && self.trouble_at(i).is_some()).count();
        match count {
            0 => None,
            1 => Some("One part has a problem with this. See the list above.".into()),
            n => Some(format!("{n} parts have a problem with this. See the list above.")),
        }
    }

    /// The same for one of the lines, in a few words.
    pub(super) fn trouble_short(&self, index: usize) -> Option<String> {
        self.trouble_at(index)?;
        let ghost = self.ghost.last()?.1.get(index)?;
        Some(match (ghost.fits, ghost.only) {
            (true, Some(deep)) if deep >= 0.5 => format!("Only {deep:.1} mm fit"),
            (true, _) => "No flat end fits".into(),
            _ if self.setup.recessed => "No room for it".into(),
            _ => "Not all pegs fit".into(),
        })
    }

    /// The same for one of the lines.
    pub(super) fn trouble_at(&self, index: usize) -> Option<String> {
        let join = join_of(&self.setup)?;
        let (key, ghosts) = self.ghost.last()?;
        let same = key.2 == join && self.lasso_line().is_some_and(|l| l.trail() == key.1);
        let ghost = ghosts.get(index).filter(|_| same)?;
        match (ghost.fits, ghost.only) {
            (true, None) => None,
            (true, Some(deep)) if deep < 0.5 => {
                Some("There is no room for a flat end here. Part of it follows the seam.".into())
            }
            (true, Some(deep)) => Some(format!("Only {deep:.1} mm of this depth fit into the model.")),
            _ if self.setup.recessed => {
                Some("There is no room for this inside the model. Try less depth, or glue.".into())
            }
            _ => Some("Not all pegs fit inside the model. Try thinner or shorter ones, or glue.".into()),
        }
    }

    pub(super) fn lasso_hint(&self) -> &'static str {
        let Some(lasso) = self.setup.lasso() else { return "" };
        match lasso.way {
            Way::Part => return "Click an arm, a head or anything that sticks out · Drag to turn · Scroll to zoom",
            Way::Brush => return "Drag over the model to paint · Right-drag to turn · Scroll to zoom",
            _ => {}
        }
        if lasso.done() {
            return if lasso.border.is_some() || lasso.circle.is_some() {
                "Drag to turn · Shift-drag to move · Scroll to zoom"
            } else {
                "Drag a point to move it · Click the line to add one · Right-click a point to remove it"
            };
        }
        match lasso.way {
            Way::Border => "Click the edge of a color · Drag to turn · Scroll to zoom",
            Way::Points if lasso.knots.is_empty() => {
                "Click points on the model · Drag to turn it as you go"
            }
            Way::Points => "Click the first point again, or press Enter, to close the line",
            Way::Stroke => "Drag one stroke across the part to go around · Right-drag to turn",
            Way::Circle => "Press on the middle and drag outward · Drag beside the model to turn",
            Way::Sort => "Click a colored area · Ctrl+click to add more · Drag to turn · Scroll to zoom",
            _ => "Drag to turn · Shift-drag to move · Scroll to zoom",
        }
    }

    /// Controls for how the line is made.
    pub(super) fn lasso_panel(&mut self, ui: &mut egui::Ui) {
        let around = self.known().cloned();
        if let Some(around) = &around {
            self.search.edges = !around.loops.is_empty();
        } else if !self.spots_ticked() {
            if self.too_complex() {
                note(ui, "This model is too complex to find parts on. Try a flat or drawn seam.");
                self.only_spots(ui);
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Looking for the edges of colors…");
                });
            }
            return;
        }
        let around_tool = self.setup.tool == Tool::Around;
        let corners = self.setup.corners;
        let several = colors_in(&self.object()).len() > 1;
        let Some(lasso) = self.setup.lasso_mut() else { return };
        let mut way = lasso.way;
        let border = (Way::Border, "Border", "Along the edge of a painted color");
        let part = (Way::Part, "Part", "Click a part, and the seam goes where it is narrowest");
        let brush = (Way::Brush, "Brush", "Paint roughly over what should come off");
        let sort = (Way::Sort, "Colors", "Say which colors go to which piece");
        let points = (Way::Points, "Points", "Click points where the line should run");
        let stroke = (Way::Stroke, "Stroke", "One stroke across a limb goes all the way around it");
        let circle = (Way::Circle, "Circle", "An even circle on the surface");
        let edges = self.search.edges;
        let rows = match (around_tool, several, edges) {
            (true, true, true) => vec![vec![part, brush, sort], vec![border, stroke, points]],
            (true, true, false) => vec![vec![part, brush, sort], vec![stroke, points]],
            (true, false, _) => vec![vec![part, brush], vec![stroke, points]],
            (false, _, true) => vec![vec![circle, brush], vec![border, points]],
            (false, _, false) => vec![vec![circle, brush, points]],
        };
        let mut changed = false;
        for list in &rows {
            changed |= choices(ui, &mut way, list);
        }
        if changed {
            lasso.way = way;
            lasso.clear();
        }
        let text = match (lasso.done(), lasso.way) {
            (_, Way::Brush) if lasso.dabs.is_empty() => {
                "Paint over what should come off. It doesn't have to be neat."
            }
            (true, Way::Sort) if !lasso.picks.is_empty() => {
                "What is lit up comes off. Ctrl+click adds an area or takes it out again."
            }
            (true, _) if around_tool => "The green sheet shows where it comes apart.",
            (true, _) => "The green outline shows the body that goes into the model.",
            (_, Way::Border) => "Click one of the white edges between two colors.",
            (_, Way::Points) if lasso.knots.is_empty() => {
                "Click points all the way around. Turn the model as you go."
            }
            (_, Way::Points) => "Go on until you are back at the first point.",
            (_, Way::Stroke) => "Draw one stroke across an arm, neck or leg.",
            (_, Way::Circle) => "Press on the middle of an eye or a badge and drag outward.",
            (_, Way::Part) => "Click the part that should come off, such as an arm or a head.",
            (_, Way::Brush) => "Go on painting, or let the app find the edge.",
            (_, Way::Sort) => {
                "Click a colored area to take it off. Ctrl+click others to take them off, too."
            },
        };
        let found = matches!(lasso.way, Way::Part | Way::Brush | Way::Sort);
        note(ui, text);
        if found {
            self.search_panel(ui);
        }
        let Some(lasso) = self.setup.lasso_mut() else { return };
        let mut recount = false;
        if let Some(c) = &mut lasso.circle {
            let r = Row { name: "Radius", hint: "Size of the circle", unit: " mm", range: 0.5..=60.0 };
            recount = row(ui, r, &mut c.radius);
        }
        let (circle, done) = (lasso.circle.is_some(), lasso.done());
        if circle {
            let hint = "3 makes a triangle, 6 a hexagon, and more than 12 a round shape";
            recount |= stepper(ui, "Corners", hint, &mut self.setup.circle_corners, 3..=40);
        } else if done && lasso.way == Way::Stroke {
            let hint = "Points on the line. More follow the shape more closely";
            let mut n = corners;
            if stepper(ui, "Points", hint, &mut n, 3..=40) {
                self.setup.corners = n;
                if let Some(around) = &around {
                    self.recount(around, n);
                }
            }
        }
        if let Some(around) = around.filter(|_| recount) {
            self.lay_circle(&around);
        }
        let sorting = !self.setup.sorted.is_empty();
        let ticked = self.every_spot() && !self.picked.is_empty();
        let mut again = false;
        let Some(lasso) = self.setup.lasso_mut() else { return };
        ui.horizontal(|ui| {
            let sorting = lasso.way == Way::Sort && sorting;
            let some = lasso.border.is_some()
                || !lasso.knots.is_empty()
                || !lasso.dabs.is_empty()
                || !lasso.picks.is_empty()
                || ticked
                || sorting;
            if button(ui, "Start over", some).clicked() {
                lasso.clear();
                again = true;
            }
            if !lasso.done()
                && lasso.way == Way::Points
                && button(ui, "Remove last point", some).clicked()
            {
                lasso.knots.pop();
            }
            let line = match (&lasso.border, &lasso.circle) {
                // Points only make one line.
                (Some(border), _) if border.also.is_empty() && border.apart.is_empty() => Some(&border.points),
                (_, Some(_)) if lasso.closed => Some(&lasso.knots),
                _ => None,
            };
            if let Some(line) = line
                && button(ui, "Adjust by hand", true)
                    .on_hover_text("Turns the line into points that you can drag")
                    .clicked()
            {
                let length: f64 =
                    (0..line.len()).map(|i| line[i].distance(line[(i + 1) % line.len()])).sum();
                let count = (length / 12.0).round().clamp(8.0, 40.0) as usize;
                (lasso.knots, lasso.closed) = (spread(line, count), true);
                (lasso.border, lasso.circle, lasso.way) = (None, None, Way::Points);
                lasso.dabs.clear();
                lasso.spots.clear();
                lasso.picks.clear();
                lasso.glue.clear();
            }
        });
        if again {
            self.setup.sorted.clear();
            self.picked.clear();
            self.search.clicked = None;
        }
    }

    /// Puts another number of points on a line made with a stroke.
    fn recount(&mut self, around: &Around, count: usize) {
        let Some(lasso) = self.setup.lasso_mut() else { return };
        if let Some(line) = around.line(lasso)
        {
            lasso.knots = spread(&line.points, count);
        }
    }

    fn lay_circle(&mut self, around: &Around) {
        let corners = self.setup.circle_corners;
        let Some(lasso) = self.setup.lasso_mut() else { return };
        let Some(c) = lasso.circle else { return };
        // Where it doesn't fit on the surface, the last one that did stays.
        if let Ok(knots) = plug::circle(&around.skin, c.center, c.out, c.radius, corners) {
            (lasso.knots, lasso.closed) = (knots, true);
        }
    }

    /// Handles the pointer over the model. Returns whether a drag is taken,
    /// and whether a click is.
    pub(super) fn lasso_pointer(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        projector: &Projector,
        piece: &Piece,
    ) -> (bool, bool) {
        self.hover = None;
        let Some(around) = self.known().cloned() else { return (false, false) };
        let offset = self.offset(piece);
        let hit = |at: Pos2| {
            let (from, to) = projector.ray(at);
            around.skin.hit(from - offset, to - offset)
        };
        let mut taken = self.lasso_sizes(ui, projector, offset);
        if self.setup.lasso().is_some_and(|l| matches!(l.way, Way::Part | Way::Brush)) {
            if taken && self.stroke.is_none() {
                return (true, false);
            }
            return self.search_pointer(ui, response, projector, offset, &around);
        }
        taken |= self.move_knots(ui, projector, offset, &around);
        let pointer = response.hover_pos();
        let primary = egui::PointerButton::Primary;
        let corners = self.setup.corners;
        let trail: Vec<DVec3> = self.lasso_line().map_or(vec![], |l| l.points.clone());
        let Some(lasso) = self.setup.lasso_mut() else { return (taken, false) };
        let clicked = response.interact_pointer_pos().filter(|_| response.clicked());

        if lasso.way == Way::Sort {
            let found = pointer.and_then(|at| {
                let (from, to) = projector.ray(at);
                apart::color_at(&around.skin, from - offset, to - offset)
            });
            let Some((tri, point, color)) = found else { return (taken, false) };
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if clicked.is_some() {
                // Clicking an area once more takes it out again.
                let key = (around.ids.clone(), lasso.picks.clone());
                let known = self.search.picked.get(&key).and_then(|v| v.what.owner.get(tri));
                let on = known.filter(|n| **n > 0).map(|n| *n as usize - 1);
                if !ui.input(|i| i.modifiers.command) {
                    lasso.picks = vec![(point, color)];
                } else if let Some(i) = on {
                    lasso.picks.remove(i);
                } else {
                    lasso.picks.push((point, color));
                }
                lasso.border = None;
                self.search.fold = Some(false);
                self.search.each_spot = false;
                self.picked.clear();
                self.setup.sorted.clear();
            }
            return (taken, true);
        }
        if lasso.done() {
            // A click on the line adds a point to it.
            if let (Some(at), None, None) = (clicked, &lasso.border, &lasso.circle)
                && let Some((point, _)) = hit(at)
                && let Some(i) = place_on(&lasso.knots, &trail, point, self.camera.distance as f64)
            {
                lasso.knots.insert(i, point);
                lasso.circle = None;
                return (taken, true);
            }
            return (taken, false);
        }
        match lasso.way {
            Way::Border => {
                let Some((point, _)) = pointer.and_then(hit) else { return (taken, false) };
                let far = |l: &Loop| {
                    l.points.iter().map(|p| p.distance(point)).fold(f64::INFINITY, f64::min)
                };
                let nearest =
                    around.loops.iter().map(far).enumerate().min_by(|a, b| a.1.total_cmp(&b.1));
                self.hover = nearest.filter(|n| n.1 < 12.0).map(|n| n.0);
                if let Some(i) = self.hover {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if clicked.is_some() {
                        lasso.border = Some(around.loops[i].clone());
                    }
                }
                (taken, self.hover.is_some())
            }
            Way::Points => {
                if pointer.and_then(hit).is_some() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                }
                // One behind the model isn't what was clicked.
                let place = |p: DVec3| {
                    let at = projector.to_screen(p + offset)?;
                    shows(&around, projector, offset, at, p).then_some(at)
                };
                let near = |at: Pos2| lasso.at_start(at, place);
                let typing = ui.ctx().egui_wants_keyboard_input();
                let enter = !typing && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if lasso.knots.len() > 2 && (enter || clicked.is_some_and(near)) {
                    lasso.close(place);
                } else if let Some((point, _)) = clicked.and_then(hit) {
                    lasso.knots.push(point);
                }
                (taken, true)
            }
            Way::Stroke | Way::Circle => {
                let circle = lasso.way == Way::Circle;
                if pointer.is_some() && (!circle || pointer.and_then(hit).is_some()) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                }
                if response.drag_started_by(primary) && !taken {
                    let start = ui.input(|i| i.pointer.press_origin());
                    self.stroke = start.filter(|at| !circle || hit(*at).is_some());
                }
                let Some(start) = self.stroke else { return (taken, false) };
                let Some(end) = ui.input(|i| i.pointer.latest_pos()) else { return (true, true) };
                let done = !response.dragged_by(primary);
                if done {
                    self.stroke = None;
                }
                if circle {
                    let Some((center, out)) = hit(start) else { return (true, true) };
                    let pixel = self.camera.pixel(response.rect.height()) as f64;
                    let radius = start.distance(end) as f64 * pixel;
                    if radius > 0.8 {
                        lasso.circle = Some(Circle { center, out, radius });
                        self.lay_circle(&around);
                        // Not finished until let go, so that it keeps growing.
                        if let Some(lasso) = self.setup.lasso_mut() {
                            lasso.closed = done && !lasso.knots.is_empty();
                            if done && lasso.knots.is_empty() {
                                lasso.clear();
                                let text = "The circle doesn't fit on the surface there.";
                                self.say(ui.ctx(), text, BAD);
                            }
                        }
                    }
                } else if done && start.distance(end) > 8.0 {
                    let look = projector.ray(start.lerp(end, 0.5));
                    let look = (look.1 - look.0).normalize();
                    // The limb is what the stroke crosses halfway, or at the
                    // first place where it crosses anything.
                    let places = [0.5, 0.4, 0.6, 0.3, 0.7, 0.2, 0.8];
                    let on = places.iter().find_map(|t| hit(start.lerp(end, *t)));
                    let level = |at: Pos2| {
                        let (from, to) = projector.ray(at);
                        let way = (to - from).normalize();
                        let from = from - offset;
                        on.map(|(p, _)| from + way * ((p - from).dot(look) / way.dot(look)))
                    };
                    let result = match (level(start), level(end)) {
                        (Some(a), Some(b)) => plug::around_limb(&around.skin, a, b, look, corners),
                        _ => Err("The stroke has to cross the model.".into()),
                    };
                    match result {
                        Ok(knots) => (lasso.knots, lasso.closed) = (knots, true),
                        Err(why) => self.say(ui.ctx(), why, BAD),
                    }
                }
                (true, true)
            }
            Way::Part | Way::Brush | Way::Sort => (taken, false),
        }
    }

    /// The depth arrows of a recess or a plug-in piece.
    fn lasso_sizes(&mut self, ui: &mut egui::Ui, projector: &Projector, offset: DVec3) -> bool {
        let Some((at, way)) = self.depth_arrow(offset) else { return false };
        let mut value = if self.setup.tool == Tool::Plug {
            self.setup.plug.depth
        } else {
            self.setup.recess.depth
        };
        let on = self.size_handle(ui, projector, "depth", (at, way), &mut value, 0.5..=50.0);
        if self.setup.tool == Tool::Plug {
            self.setup.plug.depth = value;
        } else {
            self.setup.recess.depth = value;
        }
        on
    }

    /// Where the arrow for the depth starts and points, when there is one.
    fn depth_arrow(&self, offset: DVec3) -> Option<(DVec3, DVec3)> {
        if self.lasso_line().is_none() || !matches!(self.panel, Panel::Slice(_)) {
            return None;
        }
        if self.setup.tool == Tool::Plug {
            let (_, view) = self.plug_view.last()?;
            return Some((view.middle + offset, view.way));
        }
        if !self.setup.recessed || self.setup.keyed {
            return None;
        }
        let (_, film) = self.film.last()?;
        // At the first part that gets the joint.
        let index = self.lasso_line()?.each().position(|l| !l.glue)?;
        let &(middle, up) = film.ends.get(index)?;
        let mut way = if self.setup.joint.flip { -up } else { up };
        // Where it goes in is known once it has been worked out.
        if let Some((key, ghosts)) = self.ghost.last()
            && let Some(ghost) = ghosts.get(index)
            && self.lasso_line().is_some_and(|l| l.trail() == key.1)
            && matches!(key.2, Join::Recess(r) if r.flip == self.setup.joint.flip)
        {
            way = ghost.way.unwrap_or(way);
        }
        Some((middle + offset, way))
    }

    /// Lets the points of a line be dragged over the surface and removed.
    fn move_knots(
        &mut self,
        ui: &mut egui::Ui,
        projector: &Projector,
        offset: DVec3,
        around: &Around,
    ) -> bool {
        let Some(lasso) = self.setup.lasso() else { return false };
        // While a circle is being drawn its points aren't there to grab.
        if self.stroke.is_some() || lasso.border.is_some() || lasso.circle.is_some() {
            return false;
        }
        let (closed, count) = (lasso.closed, lasso.knots.len());
        let mut busy = false;
        for (n, p) in lasso.knots.clone().into_iter().enumerate() {
            let Some(at) = projector.to_screen(p + offset) else { continue };
            if !shows(around, projector, offset, at, p) {
                continue;
            }
            let area = Rect::from_center_size(at, Vec2::splat(20.0));
            // It has to take clicks as well, as they don't reach what is below.
            let id = ui.scope_id().with(("knot", n));
            let r = ui.interact(area, id, Sense::click_and_drag());
            spot(ui, &format!("knot {n}"), &r);
            if r.hovered() || r.dragged() {
                busy = true;
                let closes = !closed && n == 0 && count > 2 && !r.dragged();
                let hand = if closes { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Grab };
                ui.ctx().set_cursor_icon(hand);
            }
            let Some(lasso) = self.setup.lasso_mut() else { break };
            // A click on the first point closes the line, and so does pulling
            // the last one onto it.
            let place = |p: DVec3| {
                let at = projector.to_screen(p + offset)?;
                shows(around, projector, offset, at, p).then_some(at)
            };
            let let_go = r.drag_stopped_by(egui::PointerButton::Primary) && n + 1 == count;
            if !closed && count > 2 + let_go as usize && (r.clicked() || let_go) {
                let to = r.interact_pointer_pos().or(ui.input(|i| i.pointer.latest_pos()));
                if to.is_some_and(|to| lasso.at_start(to, place)) {
                    lasso.close(place);
                    break;
                }
            }
            if r.dragged_by(egui::PointerButton::Primary) {
                let to = r.interact_pointer_pos().and_then(|at| {
                    let (from, to) = projector.ray(at);
                    around.skin.hit(from - offset, to - offset)
                });
                if let Some((point, _)) = to {
                    lasso.knots[n] = point;
                    lasso.circle = None;
                }
            } else if r.secondary_clicked() && lasso.knots.len() > 3 {
                lasso.knots.remove(n);
                lasso.circle = None;
                break;
            }
        }
        busy
    }

    pub(super) fn lasso_scene(&self, scene: &mut Scene, piece: &Piece) {
        let offset = self.offset(piece);
        self.search_scene(scene, offset);
        if self.lasso_line().is_some() {
            if self.setup.tool == Tool::Around {
                if let Some((_, film)) = self.film.last() {
                    // It lies inside the model, so it is seen through it.
                    let alpha = if self.panel == Panel::Key { 0.30 } else { 0.16 };
                    let glass = [0.25, 1.0, 0.4, alpha];
                    let tris = film.tris.iter().flatten().map(|p| vertex(*p + offset, glass));
                    scene.top_glass.extend(tris);
                }
                // While its size changes the last one stays until the next is there.
                if let (Some(join), Some((key, ghosts))) = (join_of(&self.setup), self.ghost.last())
                    && std::mem::discriminant(&key.2) == std::mem::discriminant(&join)
                    && let Some(own) = self.lasso_line().filter(|l| l.trail() == key.1)
                {
                    let glued = std::iter::once(own.glue).chain(own.apart.iter().map(|l| l.glue));
                    for (ghost, _) in ghosts.iter().zip(glued).filter(|(_, glued)| !glued) {
                        let [r, g, b] = if ghost.fits { [1.0, 0.72, 0.3] } else { [1.0, 0.3, 0.25] };
                        let tris = ghost.tris.iter().flatten();
                        scene.top_glass.extend(tris.map(|p| vertex(*p + offset, [r, g, b, 0.13])));
                        for [a, b2] in &ghost.lines {
                            line(&mut scene.top_lines, *a + offset, *b2 + offset, [r, g, b, 0.95]);
                        }
                    }
                }
            } else if let Some((_, view)) = self.plug_view.last() {
                for [a, b] in &view.lines {
                    line(&mut scene.top_lines, *a + offset, *b + offset, [0.35, 1.0, 0.45, 0.6]);
                }
            }
        }
    }

    /// The line, bold where it faces the viewer and faint on the far side.
    fn trace_lines(
        &self,
        painter: &egui::Painter,
        projector: &Projector,
        offset: DVec3,
        lasso: &Lasso,
        around: &Around,
    ) {
        let eye = self.camera.eye().as_dvec3() - offset;
        let draw = |l: &Loop, closed: bool, color: Color32, width: f32| {
            let n = l.points.len();
            let at: Vec<Option<Pos2>> =
                l.points.iter().map(|p| projector.to_screen(*p + offset)).collect();
            let front = |i: usize| l.out[i].dot(eye - l.points[i]) > 0.0;
            let spans = |near: bool| {
                let last = if closed { n } else { n - 1 };
                (0..last).filter(move |&i| front(i) == near)
            };
            let stroke = |i: usize, stroke: Stroke| {
                if let (Some(a), Some(b)) = (at[i], at[(i + 1) % n]) {
                    painter.line_segment([a, b], stroke);
                }
            };
            spans(false).for_each(|i| stroke(i, Stroke::new(1.2, color.gamma_multiply(0.35))));
            let edge = Stroke::new(width + 2.0, Color32::from_black_alpha(150));
            spans(true).for_each(|i| stroke(i, edge));
            spans(true).for_each(|i| stroke(i, Stroke::new(width, color)));
        };
        let green = Color32::from_rgb(90, 255, 115);
        if let Some(l) = self.lasso_line() {
            for l in std::iter::once(l).chain(&l.apart) {
                std::iter::once(l).chain(&l.also).for_each(|l| draw(l, true, green, 3.0));
            }
        } else if !lasso.knots.is_empty() {
            if let Some((_, trail)) = self.trail.last().filter(|(k, _)| k.1.len() > 1) {
                draw(trail, false, green, 3.0);
            }
        } else if lasso.way == Way::Border {
            for (i, l) in around.loops.iter().enumerate() {
                let hovered = self.hover == Some(i);
                let color = if hovered { green } else { Color32::WHITE };
                draw(l, true, color, if hovered { 4.0 } else { 2.0 });
            }
        }
    }

    /// The points, the stroke and the arrows over the view.
    pub(super) fn draw_lasso(&self, painter: &egui::Painter, projector: &Projector, piece: &Piece) {
        let offset = self.offset(piece);
        if let Some(start) = self.stroke
            && self.setup.lasso().is_some_and(|l| l.way == Way::Stroke)
            && let Some(end) = painter.ctx().input(|i| i.pointer.latest_pos())
        {
            painter.line_segment([start, end], Stroke::new(5.0, Color32::from_black_alpha(130)));
            painter.line_segment([start, end], Stroke::new(2.5, ACCENT));
        }
        if let Some(arrow) = self.depth_arrow(offset) {
            let depth = if self.setup.tool == Tool::Plug {
                self.setup.plug.depth
            } else {
                self.setup.recess.depth
            };
            self.draw_size(painter, projector, arrow, depth, &format!("{depth:.1} mm"));
        }
        self.draw_brush(painter);
        let (Some(lasso), Some(around)) = (self.setup.lasso(), self.known()) else { return };
        self.trace_lines(painter, projector, offset, lasso, around);
        if let Some(line) = self.lasso_line() {
            let mirror = self.setup.mirror.filter(|_| self.setup.mirrored && lasso.way == Way::Border);
            match mirror.and_then(|m| m.twin(&around.loops, line).map(|t| (m, t))) {
                // It is drawn mirrored, so this puts it back where it is.
                Some((m, twin)) => {
                    let points: Vec<DVec3> = twin.points.iter().map(|p| m.point(*p)).collect();
                    self.draw_mirrored(painter, projector, &points, offset);
                }
                None => {
                    for l in std::iter::once(line).chain(&line.apart) {
                        self.draw_mirrored(painter, projector, &l.points, offset);
                    }
                }
            }
        }
        // The points of a circle are its own business.
        if lasso.border.is_some() || lasso.circle.is_some() {
            return;
        }
        for (i, p) in lasso.knots.iter().enumerate() {
            let Some(at) = projector.to_screen(*p + offset) else { continue };
            if !shows(around, projector, offset, at, *p) {
                painter.circle_filled(at, 3.5, Color32::from_white_alpha(70));
            } else if i == 0 && !lasso.closed {
                painter.circle(at, 8.0, GOOD, Stroke::new(1.5, Color32::from_black_alpha(160)));
            } else {
                let near = painter.ctx().input(|i| i.pointer.hover_pos());
                let on = near.is_some_and(|q| q.distance(at) < 10.0);
                let edge = Stroke::new(1.5, Color32::from_black_alpha(170));
                painter.circle(at, if on { 7.5 } else { 5.0 }, Color32::WHITE, edge);
            }
        }
    }
}

/// Whether a point on the surface isn't hidden behind the model.
fn shows(around: &Around, projector: &Projector, offset: DVec3, at: Pos2, p: DVec3) -> bool {
    let (from, to) = projector.ray(at);
    let (from, to) = (from - offset, to - offset);
    let way = (to - from).normalize();
    around.skin.hit(from, to).is_none_or(|(q, _)| (q - from).dot(way) > (p - from).dot(way) - 0.8)
}

/// `count` points at even distances along a closed line.
pub(super) fn spread(points: &[DVec3], count: usize) -> Vec<DVec3> {
    let n = points.len();
    let length: f64 = (0..n).map(|i| points[i].distance(points[(i + 1) % n])).sum();
    let (mut out, mut gone) = (Vec::with_capacity(count), 0.0);
    for i in 0..n {
        let (a, b) = (points[i], points[(i + 1) % n]);
        let step = a.distance(b);
        while out.len() < count && out.len() as f64 * length / count as f64 <= gone + step {
            let t = (out.len() as f64 * length / count as f64 - gone) / step.max(1e-12);
            out.push(a.lerp(b, t.clamp(0.0, 1.0)));
        }
        gone += step;
    }
    out
}

/// Where in the list a new point on the line belongs, if it is near the line.
fn place_on(knots: &[DVec3], line: &[DVec3], point: DVec3, view: f64) -> Option<usize> {
    let nearest = |p: DVec3| {
        let far = |i: &usize| line[*i].distance_squared(p);
        (0..line.len()).min_by(|a, b| far(a).total_cmp(&far(b)))
    };
    let at = nearest(point)?;
    if line[at].distance(point) > view * 0.012 {
        return None;
    }
    let mut places: Vec<usize> = knots.iter().filter_map(|k| nearest(*k)).collect();
    if places.len() < 3 {
        return None;
    }
    let n = line.len();
    let ahead = |from: usize, x: usize| (x + n - from) % n;
    // The line may run against the order of its points.
    let mut at = at;
    if ahead(places[0], places[1]) > ahead(places[0], places[2]) {
        places.iter_mut().chain([&mut at]).for_each(|p| *p = n - 1 - *p);
    }
    // The first stretch between two neighbouring points that holds it.
    (0..places.len())
        .find(|&i| {
            let (a, b) = (places[i], places[(i + 1) % places.len()]);
            ahead(a, at) < ahead(a, b)
        })
        .map(|i| i + 1)
}
