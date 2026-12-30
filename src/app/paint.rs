//! Seam Painter: giving a model its colors before it is sliced.

mod merge;
mod outline;

use merge::Merging;
use outline::Outline;

use super::look::*;
use super::stage::{RAIL_WIDTH, clear_part};
use super::*;
use crate::view::{DrawMesh, DrawPiece, Paint, Projector, Scene};
use crate::walls::Walls;
use eframe::egui::{Pos2, Rect, RichText, Sense, Stroke, StrokeKind, pos2};
use eframe::egui_glow;
use glam::{DQuat, Vec3};
use manifold_rust::manifold::Manifold;
use seamcutter::find::Mirror;
use seamcutter::painter::{Canvas, Change, Op, PaintJob, MOST_SPREAD, bit};

/// Sizes that a brush can have, in millimeters.
const SIZES: std::ops::RangeInclusive<f64> = 0.1..=20.0;

/// What the window is for at the moment.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Section {
    Paint,
    Cut,
}

/// Where to go once the colors are on the model.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum After {
    Cut,
    Export,
    /// Saving, and whether to ask where.
    Save(bool),
}

#[derive(Clone, Copy, PartialEq)]
enum PaintTool {
    Brush,
    Fill,
    Outline,
    Erase,
    Smooth,
    Pick,
}

impl PaintTool {
    /// Whether it is a round thing that is dragged over the model.
    fn is_round(self) -> bool {
        matches!(self, Self::Brush | Self::Erase | Self::Smooth)
    }
}

/// Everything from pressing the button to letting go.
struct Touch {
    ops: Vec<Op>,
    changes: Vec<Change>,
}

type Ready = Mutex<Option<(Canvas, DrawMesh)>>;

pub(super) struct PaintRoom {
    canvas: Option<Canvas>,
    draw: Arc<DrawMesh>,
    id: u64,
    /// The pieces that the canvas shows.
    ids: Vec<u64>,
    making: Latest<Vec<u64>, Ready>,
    mirrors: Latest<Vec<u64>, [(Mirror, f64); 2]>,
    /// The middle of this model, once it is known.
    middle: Option<(Mirror, f64)>,
    /// To be painted as soon as the canvas is there.
    ahead: Vec<Op>,
    touches: Vec<Touch>,
    redo: Vec<Touch>,
    /// The step that these touches are kept in already.
    step: Option<u64>,
    /// Whether something isn't on the model yet.
    pub changed: bool,
    /// Another number after each change.
    pub edits: u64,
    pub after: Option<After>,
    /// To be left for this in the next frame.
    pub wish: Option<After>,

    tool: PaintTool,
    /// What to go on with after picking a color.
    back: PaintTool,
    /// Colors that nothing paints over, a bit for each.
    locked: u64,
    /// Whether the eraser only takes off the color that it starts on.
    only: bool,
    /// The color that the current touch started on.
    from: u8,
    /// Counts the touches.
    stroke: u32,
    color: u8,
    spread: f64,
    /// Steps by which the area under the pointer is to grow, or to shrink.
    grow: f32,
    /// Whether the pointer is on the model.
    pointing: bool,
    radius: f64,
    edges: bool,
    /// Whether fills stay within the color that they start on.
    within: bool,
    /// Whether outlines follow creases.
    snap: bool,
    outline: Outline,
    merging: Merging,
    both: bool,
    /// Where the pointer was while painting.
    last: Option<Pos2>,
    /// The color that is dragged to another place, and which place that is.
    moving: Option<(u8, usize)>,
}

impl PaintRoom {
    pub fn new() -> Self {
        Self {
            canvas: None,
            draw: Arc::new(DrawMesh { verts: vec![], tris: vec![], runs: vec![] }),
            id: 0,
            ids: vec![],
            making: Latest::new(),
            mirrors: Latest::new(),
            middle: None,
            ahead: vec![],
            touches: vec![],
            redo: vec![],
            step: None,
            changed: false,
            edits: 0,
            after: None,
            wish: None,
            tool: PaintTool::Brush,
            back: PaintTool::Brush,
            locked: 0,
            only: true,
            from: 0,
            stroke: 0,
            color: 2,
            spread: 0.85,
            grow: 0.0,
            pointing: false,
            radius: 3.0,
            edges: true,
            within: false,
            snap: true,
            outline: Outline::default(),
            merging: Merging::default(),
            both: false,
            last: None,
            moving: None,
        }
    }

    pub fn receive(&mut self) {
        self.making.receive();
        self.mirrors.receive();
    }

    #[cfg(debug_assertions)]
    pub fn busy(&self) -> bool {
        self.making.busy() || self.mirrors.busy() || self.after.is_some()
    }

    /// Another model was opened.
    pub fn new_model(&mut self) {
        self.clear();
        self.both = false;
        self.locked = 0;
    }

    /// Lets go of the model if it isn't this one any more, as it takes a lot
    /// of memory.
    pub fn tidy(&mut self, pieces: &[Piece]) {
        let same = || paintable(pieces).map(|p| p.id).eq(self.ids.iter().copied());
        if self.canvas.is_some() && !self.changed && !same() {
            self.clear();
        }
    }

    /// Lets go of the model.
    pub fn clear(&mut self) {
        *self = Self {
            tool: self.tool,
            back: self.back,
            locked: self.locked,
            only: self.only,
            spread: self.spread,
            radius: self.radius,
            edges: self.edges,
            within: self.within,
            snap: self.snap,
            both: self.both,
            color: self.color,
            // What is on its way is for the old model, and is dropped later.
            making: std::mem::replace(&mut self.making, Latest::new()),
            mirrors: std::mem::replace(&mut self.mirrors, Latest::new()),
            ..Self::new()
        };
        self.making.forget();
    }

    /// Starts over with what an earlier step painted.
    pub fn again(&mut self, ops: Vec<Op>) {
        self.clear();
        self.ahead = ops;
    }

    /// What was painted, if some of it isn't on the model yet.
    pub fn loose(&self) -> Option<Vec<Op>> {
        let ops = || self.touches.iter().flat_map(|t| t.ops.iter().cloned()).collect();
        self.changed.then(ops)
    }

    /// The step that this paint is kept in already.
    pub fn kept_in(&self) -> Option<u64> {
        self.step
    }

    fn can(&self, back: bool) -> bool {
        if back { !self.touches.is_empty() } else { !self.redo.is_empty() }
    }

    fn step(&mut self, back: bool) {
        let Some(canvas) = &mut self.canvas else { return };
        let (from, to) = if back {
            (&mut self.touches, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.touches)
        };
        let Some(mut touch) = from.pop() else { return };
        if back {
            touch.changes.iter_mut().rev().for_each(|c| canvas.swap(c));
        } else {
            touch.changes.iter_mut().for_each(|c| canvas.swap(c));
        }
        to.push(touch);
        self.changed = true;
        self.edits = next_id();
    }

    fn begin(&mut self) {
        self.stroke += 1;
        self.touches.push(Touch { ops: vec![], changes: vec![] });
    }

    /// Paints as part of the current touch, on both sides if wanted.
    fn put(&mut self, op: Op) {
        // The eraser leaves other colors alone than the one it started on.
        let beside = match op {
            Op::Erase { .. } if self.only => self.locked | !bit(self.from),
            _ => self.locked,
        };
        let op = match beside {
            0 => op,
            colors => Op::Beside { colors, op: Box::new(op) },
        };
        let other = self.mirror().map(|m| op.mirrored(&m));
        let (Some(canvas), Some(touch)) = (&mut self.canvas, self.touches.last_mut()) else { return };
        // What was protected before may not be any more.
        canvas.protect(self.locked);
        for op in std::iter::once(op).chain(other) {
            let change = canvas.run(&op);
            if !change.is_empty() {
                self.redo.clear();
                touch.ops.push(op);
                touch.changes.push(change);
                self.changed = true;
                self.edits = next_id();
            }
        }
    }

    /// Paints a list of steps as one touch, for recordings.
    #[cfg(debug_assertions)]
    pub fn paint(&mut self, ops: Vec<Op>) {
        self.begin();
        ops.into_iter().for_each(|op| self.put(op));
        self.end();
    }

    /// Forgets the touch if it did nothing.
    fn end(&mut self) {
        self.last = None;
        if self.touches.last().is_some_and(|t| t.ops.is_empty()) {
            self.touches.pop();
        }
    }

    fn choose(&mut self, tool: PaintTool) {
        // A stroke ends where the tool changes.
        self.end();
        // Picking a color makes sense for what paints with it.
        if matches!(tool, PaintTool::Brush | PaintTool::Fill | PaintTool::Outline) {
            self.back = tool;
        }
        if tool != PaintTool::Outline {
            self.outline = Outline::default();
        }
        self.tool = tool;
    }

    fn resize(&mut self, by: f64) {
        self.radius = (self.radius * by).clamp(*SIZES.start(), *SIZES.end());
    }

    fn mirror(&self) -> Option<Mirror> {
        self.middle.filter(|_| self.both).map(|m| m.0)
    }
}

/// Black or white, whichever can be read on a color.
fn ink_on(color: Color32) -> Color32 {
    let bright = color.r() as u32 * 3 + color.g() as u32 * 6 + color.b() as u32 > 1300;
    if bright { Color32::BLACK } else { Color32::WHITE }
}

/// The pieces that are painted together.
fn paintable(pieces: &[Piece]) -> impl Iterator<Item = &Piece> {
    pieces.iter().filter(|p| p.visible && !p.dowel)
}

/// Puts the colors onto the pieces. `ready` saves painting them again.
pub(super) fn paint_pieces(
    ops: &[Op],
    setup: &Setup,
    pieces: &[Piece],
    ready: Option<&(Vec<u64>, PaintJob)>,
) -> Result<steps::Outcome, String> {
    let ids: Vec<u64> = paintable(pieces).map(|p| p.id).collect();
    if ids.is_empty() {
        return Err("there is nothing to paint.".into());
    }
    let solids = match ready.filter(|r| r.0 == ids) {
        Some((_, job)) => job.solids(),
        None => {
            // Large models would otherwise be in memory many times at once.
            let list = paintable(pieces).map(|p| {
                let solid = p.body.solid();
                p.body.settle();
                (solid, p.filament())
            });
            let mut canvas = Canvas::of(list.collect());
            ops.iter().for_each(|op| drop(canvas.run(op)));
            let job = canvas.job();
            drop(canvas);
            job.solids()
        }
    };
    if solids.iter().any(|s| s.status() != manifold_rust::types::Error::NoError) {
        return Err("The colors didn't stay on this model.".into());
    }
    let mut solids = solids.into_iter();
    let new = pieces.iter().map(|p| {
        if ids.contains(&p.id) { p.reshaped(solids.next().unwrap()) } else { p.clone() }
    });
    Ok(steps::Outcome {
        pieces: new.collect(),
        message: "Your colors are on the model.".into(),
        warnings: vec![],
        whole: true,
        select: setup.selected,
    })
}

fn canvas_of(pieces: &[Piece]) -> Canvas {
    let list: Vec<(Arc<Manifold>, u8)> =
        paintable(pieces).map(|p| (p.body.solid(), p.filament())).collect();
    Canvas::new(&list)
}

impl App {
    pub(super) fn open_painter(&mut self) {
        if self.editing.is_some() {
            self.stop_editing();
        }
        self.section = Section::Paint;
        self.forget_marks();
        self.give_colors();
    }

    /// A model without colors gets some to start with.
    fn give_colors(&mut self) {
        const START: [[u8; 3]; 4] = [[236, 236, 232], [28, 28, 30], [205, 60, 45], [40, 110, 200]];
        let used = colors_in(&self.project.pieces).last().copied().unwrap_or(1) as usize;
        let list = &mut self.project.filaments;
        for i in list.len()..used.max(if list.is_empty() { START.len() } else { 0 }) {
            list.push(START.get(i).copied().unwrap_or([150, 150, 150]));
        }
        self.paint.color = self.paint.color.clamp(1, list.len() as u8);
    }

    /// Leaves the painter, first putting the colors onto the model.
    pub(super) fn leave_painter(&mut self, ctx: &egui::Context, after: After) {
        if self.busy.is_some() {
            return;
        }
        self.paint.after = Some(after);
        self.paint.end();
        self.paint.outline = Outline::default();
        let room = &mut self.paint;
        let Some(canvas) = room.canvas.as_mut().filter(|_| room.changed) else { return };
        canvas.light(None);
        let ops: Vec<Op> = room.touches.iter().flat_map(|t| t.ops.iter().cloned()).collect();
        let job = canvas.job();
        let mut project = self.project.clone();
        // More paint goes into the step that is there already.
        let last = project.steps.last().filter(|s| Some(s.uid) == room.step);
        if let Some(before) = last.filter(|_| self.editing.is_none()).map(|s| s.before.clone()) {
            // Without any colors left, those are the pieces to show.
            if ops.is_empty() && self.wake(ctx, before.to_vec(), Wake::Leave(after)) {
                return;
            }
            project.steps.pop();
            project.pieces = before.to_vec();
            // They may have been renamed since.
            keep_looks(&mut project.pieces, &self.project.pieces);
        }
        if ops.is_empty() && self.editing.is_none() {
            // All of it was undone, so there is no step.
            if project.steps.len() < self.project.steps.len() {
                project.version = next_id();
                self.remember((self.project.clone(), self.setup.clone()));
                self.project = project;
                self.setup.by_color = self.project.pieces.iter().any(Piece::painted);
            }
            let room = &mut self.paint;
            (room.step, room.changed) = (None, false);
            room.ids = paintable(&self.project.pieces).map(|p| p.id).collect();
            return;
        }
        let ids = paintable(&project.pieces).map(|p| p.id).collect();
        let ready = Some((ids, job));
        self.act_on(ctx, "Putting the colors on…", Action::Paint(ops), project, ready);
    }

    /// Goes on with what was to come after painting.
    pub(super) fn after_painting(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.busy.is_some() {
            return;
        }
        if let Some(wish) = self.paint.wish.take() {
            self.leave_painter(ctx, wish);
            return;
        }
        if self.paint.after.is_none() {
            return;
        }
        let after = self.paint.after.take();
        if self.paint.changed {
            // It didn't work, so nothing should be lost.
            return;
        }
        if self.editing.is_some() {
            self.stop_editing();
        }
        match after {
            Some(After::Save(ask)) => self.save_project(ctx, frame, ask),
            Some(After::Export) => {
                self.show_tool();
                self.show_panel(Panel::Export);
            }
            _ => self.show_tool(),
        }
    }

    /// The colors are on the pieces now, which got new numbers by that.
    pub(super) fn painted(&mut self, edited: bool) {
        if edited {
            // Later steps may have changed the shape since.
            let after = self.paint.after;
            self.paint.clear();
            self.paint.after = after;
        } else {
            self.paint.step = self.project.steps.last().map(|s| s.uid);
            self.paint.ids = paintable(&self.project.pieces).map(|p| p.id).collect();
            self.paint.changed = false;
        }
        let by_color = self.project.pieces.iter().any(Piece::painted);
        self.setup.by_color = by_color;
        self.setup.everything |= by_color;
    }

    pub(super) fn paint_step(&mut self, back: bool) {
        self.paint.end();
        if back && !self.paint.outline.is_empty() {
            self.paint.outline.back();
            return;
        }
        self.paint.step(back);
    }

    pub(super) fn paint_can(&self, back: bool) -> bool {
        self.paint.can(back) || back && !self.paint.outline.is_empty()
    }

    /// Gets the canvas ready.
    pub(super) fn refresh_paint(&mut self, ctx: &egui::Context) {
        if self.busy.is_some() || self.project.pieces.is_empty() {
            return;
        }
        let ids: Vec<u64> = paintable(&self.project.pieces).map(|p| p.id).collect();
        if ids.is_empty() {
            return;
        }
        if self.paint.canvas.is_none() || self.paint.ids != ids {
            let pieces = self.project.pieces.clone();
            self.paint.making.ask(ctx, &ids, move || {
                let canvas = canvas_of(&pieces);
                let mesh = canvas.mesh();
                let draw = DrawMesh {
                    verts: mesh.verts.iter().map(|v| v.as_vec3().to_array()).collect(),
                    tris: mesh.tris.clone(),
                    runs: vec![(0, mesh.tris.len())],
                };
                Mutex::new(Some((canvas, draw)))
            });
            let room = &mut self.paint;
            let made = room.making.get(&ids).and_then(|m| m.lock().ok()?.take());
            if let Some((canvas, draw)) = made {
                (room.canvas, room.draw, room.id) = (Some(canvas), Arc::new(draw), next_id());
                room.ids = ids;
                room.outline = Outline::default();
                room.touches.clear();
                room.redo.clear();
                (room.step, room.changed) = (None, false);
                // It was given away, so a new one is needed next time.
                room.making.forget();
                if !room.ahead.is_empty() {
                    room.begin();
                    let both = std::mem::replace(&mut room.both, false);
                    let locked = std::mem::take(&mut room.locked);
                    let only = std::mem::take(&mut room.only);
                    for op in std::mem::take(&mut room.ahead) {
                        room.stroke = room.stroke.max(op.stroke());
                        room.put(op);
                    }
                    (room.both, room.locked, room.only) = (both, locked, only);
                    room.end();
                }
            }
        } else if self.paint.both {
            let key: Vec<u64> = self.project.pieces.iter().map(|p| p.mark).collect();
            let pieces = self.project.pieces.clone();
            self.paint.mirrors.ask(ctx, &key, move || steps::middles(&pieces));
            self.paint.middle = self.paint.mirrors.get(&key).map(|m| {
                let [x, y] = **m;
                if y.1 < x.1 * 0.5 { y } else { x }
            });
        }
    }

    // ------------------------------------------------------------ the view

    pub(super) fn paint_stage(&mut self, ui: &mut egui::Ui) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, BACK);
        if self.project.pieces.is_empty() {
            return;
        }
        let clear = clear_part(rect);
        self.camera.flat = false;
        let projector = self.camera.projector(rect, clear);
        let hit = |app: &Self, at: egui::Pos2| {
            let (from, to) = projector.ray(at);
            app.paint.canvas.as_ref()?.hit(from, to).map(|h| h.1)
        };
        let mut taken = false;
        if self.paint.canvas.is_some() && self.busy.is_none() {
            taken = self.paint_pointer(ui, &response, &projector, rect.height());
        }
        if !taken {
            let shift = ui.input(|i| i.modifiers.shift);
            let turning = response.dragged();
            self.drag_view(&response, &projector, (rect, clear), (turning, shift), hit);
        }
        if response.hover_pos().is_some() {
            // With Ctrl held it isn't scrolling for egui, but zooming.
            let grow = ui.input(|i| i.zoom_delta()) as f64;
            if grow != 1.0 && self.paint.tool.is_round() {
                self.paint.resize(grow);
            }
        }
        self.scroll_view(ui.ctx(), &response, &projector, hit);
        let whole = self.paint.canvas.iter().map(|c| (c.picker(), DQuat::IDENTITY, DVec3::ZERO));
        self.stay_outside(Walls(whole.collect()));
        let projector = self.camera.projector(rect, clear);
        let mut scene = Scene::default();
        let room = &self.paint;
        if let Some(canvas) = &room.canvas {
            let (version, marks) = canvas.shown();
            let color = |n: u8| Vec3::from_array(self.project.filament_color(n));
            let merged = |n: u8| room.merging.preview.filter(|p| p.0 == n).map_or(n, |p| p.1);
            let palette = (0..64).map(|n| color(merged(n))).collect();
            let paint = Paint { version, marks, palette, lit: color(room.color) };
            scene.pieces.push(DrawPiece {
                id: room.id,
                mesh: room.draw.clone(),
                offset: Vec3::ZERO,
                turn: glam::Quat::IDENTITY,
                colors: vec![Vec3::ONE],
                selected: false,
                seam: false,
                ghost: false,
                paint: Some(paint),
            });
        } else {
            scene = self.plain_scene();
        }
        let (renderer, eye, matrix) = (self.renderer.clone(), self.camera.eye(), projector.matrix);
        painter.add(egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_, painter| {
                let mut renderer = renderer.lock().unwrap_or_else(|e| e.into_inner());
                renderer.paint(painter, &scene, eye, matrix);
            })),
        });
        if bare() {
            return;
        }
        self.draw_paint_brush(&painter, &response, &projector);
        self.draw_outline(&painter, &response, &projector);
        let hint = match room.tool {
            PaintTool::Fill => {
                "Click an area to fill it, or drag across several · Ctrl + scroll to grow or shrink it · Drag beside the model or right-drag to turn · Scroll to zoom"
            }
            PaintTool::Brush => {
                "Drag over the model to paint · Ctrl + scroll for the size · Drag beside it or right-drag to turn · Scroll to zoom"
            }
            PaintTool::Outline => {
                "Click points or draw · Click the first point or press Enter to fill · Esc to start over · Right-drag to turn · Scroll to zoom"
            }
            PaintTool::Erase => {
                "Drag over paint to take it off · Ctrl + scroll for the size · Drag beside the model or right-drag to turn"
            }
            PaintTool::Smooth => {
                "Drag along a jagged edge between colors · Ctrl + scroll for the size · Drag beside the model or right-drag to turn"
            }
            PaintTool::Pick => "Click a color on the model to go on painting with it",
        };
        let at = pos2(rect.left() + 20.0, rect.bottom() - 14.0);
        // In a narrow window the last hints are left out.
        let mut hint = hint;
        let fits = |hint: &str| {
            let line = painter.layout_no_wrap(hint.to_owned(), plain(13.0), MUTED);
            line.size().x < clear.right() - at.x
        };
        while !fits(hint) && let Some((most, _)) = hint.rsplit_once(" · ") {
            hint = most;
        }
        painter.text(at, Align2::LEFT_BOTTOM, hint, plain(13.0), MUTED);
    }

    /// Returns whether the pointer is used for painting.
    fn paint_pointer(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        projector: &Projector,
        height: f32,
    ) -> bool {
        let primary = egui::PointerButton::Primary;
        if self.paint.tool == PaintTool::Outline {
            return self.outline_pointer(ui, response, projector, height);
        }
        let color = self.paint.color;
        let shift = ui.input(|i| i.modifiers.shift);
        let hit = |room: &PaintRoom, at: Pos2| {
            let (from, to) = projector.ray(at);
            room.canvas.as_ref()?.hit(from, to)
        };
        let over = response.hover_pos().and_then(|at| hit(&self.paint, at));
        let room = &mut self.paint;
        room.pointing = over.is_some();
        if room.tool == PaintTool::Fill {
            room.grow += ui.input(|i| {
                let turns = i.events.iter().map(|e| match e {
                    egui::Event::MouseWheel { unit, delta, modifiers, .. } if modifiers.command => {
                        let notch = if *unit == egui::MouseWheelUnit::Point { 40.0 } else { 1.0 };
                        delta.y / notch
                    }
                    _ => 0.0,
                });
                turns.sum::<f32>()
            });
            let steps = room.grow.trunc();
            room.grow -= steps;
            if let (Some(canvas), Some((tri, _)), None) = (&room.canvas, over, room.last) {
                for _ in 0..steps.abs() as usize {
                    let new = canvas.next_spread(tri, room.spread, steps > 0.0);
                    room.spread = new.unwrap_or(room.spread);
                }
            }
        }
        // What a click would fill lights up beforehand.
        let lit = over.filter(|_| {
            room.tool == PaintTool::Fill && !ui.input(|i| i.pointer.any_down()) && !shift
        });
        if let Some(canvas) = &mut room.canvas
            && room.last.is_none()
        {
            canvas.protect(room.locked);
            canvas.light(lit.map(|(tri, _)| (tri, room.spread, room.within)));
        }
        if let Some((tri, _)) = over {
            let on = room.canvas.as_ref().map_or(0, |c| bit(c.color(tri)));
            let kept = room.tool != PaintTool::Pick && room.locked & on != 0;
            let icon = if kept { egui::CursorIcon::NotAllowed } else { egui::CursorIcon::Crosshair };
            ui.ctx().set_cursor_icon(icon);
        }
        let mut fresh = false;
        let starts = response.drag_started_by(primary) || response.clicked();
        if starts && room.last.is_none() && !shift {
            let at = ui.input(|i| i.pointer.press_origin()).or(response.interact_pointer_pos());
            let found = at.and_then(|at| hit(room, at));
            if let (PaintTool::Pick, Some((tri, _))) = (room.tool, found) {
                room.color = room.canvas.as_ref().map_or(1, |c| c.color(tri));
                room.tool = room.back;
                return true;
            }
            if let Some((tri, _)) = found {
                room.from = room.canvas.as_ref().map_or(0, |c| c.color(tri));
                room.last = at;
                room.begin();
                fresh = true;
            }
        }
        let Some(mut last) = room.last else { return false };
        let now = ui.input(|i| i.pointer.latest_pos()).unwrap_or(last);
        let ends = !response.dragged_by(primary);
        // Everywhere the pointer was since the last frame, so that quick curves
        // stay round.
        let mut way: Vec<Pos2> = ui.input(|i| {
            let moves = i.events.iter().filter_map(|e| match e {
                egui::Event::PointerMoved(at) => Some(*at),
                _ => None,
            });
            moves.collect()
        });
        if room.tool.is_round() {
            // The brush trails a little behind, which takes the shaking out.
            let mut pen = last;
            if way.is_empty() {
                way.push(now);
            }
            for at in &mut way {
                pen += (*at - pen) * 0.55;
                *at = pen;
            }
            if ends {
                way.push(now);
            } else if pen.distance(now) > 0.5 {
                ui.ctx().request_repaint();
            }
        } else {
            way = vec![now];
        }
        let pixel = self.camera.pixel(height) as f64;
        let gap = match room.tool {
            // Close enough together for an even stroke.
            PaintTool::Brush | PaintTool::Erase => (room.radius / pixel * 0.2).max(2.0) as f32,
            PaintTool::Smooth => (room.radius / pixel * 0.4).max(3.0) as f32,
            _ => 5.0,
        };
        let mut stops = if fresh { vec![last] } else { vec![] };
        for to in way {
            let (from, long) = (last, last.distance(to));
            for i in 1..=(long / gap) as usize {
                last = from + (to - from) / long * gap * i as f32;
                stops.push(last);
            }
        }
        for (i, &at) in stops.iter().enumerate() {
            let Some((tri, point)) = hit(room, at) else { continue };
            match room.tool {
                PaintTool::Brush => {
                    let (radius, edges) = (room.radius, room.edges);
                    room.put(Op::Dab { at: point, radius, edges, color });
                }
                PaintTool::Erase => {
                    // Until there is something to take off, it looks for that.
                    if room.touches.last().is_some_and(|t| t.ops.is_empty()) {
                        room.from = room.canvas.as_ref().map_or(0, |c| c.color(tri));
                    }
                    let (radius, edges, stroke) = (room.radius, room.edges, room.stroke);
                    room.put(Op::Erase { at: point, radius, edges, stroke });
                }
                PaintTool::Smooth => room.put(Op::Smooth { at: point, radius: room.radius }),
                // Where a drag has been already there is nothing left to do,
                // but a click also fills what is around a spot of this color.
                _ if (fresh && i == 0)
                    || room.canvas.as_ref().is_some_and(|c| c.color(tri) != color) =>
                {
                    let (spread, within) = (room.spread, room.within);
                    room.put(Op::Fill { at: point, spread, color, fine: true, within });
                }
                _ => {}
            }
        }
        room.last = Some(last);
        if ends {
            let nothing = room.touches.last().is_some_and(|t| t.ops.is_empty());
            let kept = room.locked & bit(room.from) != 0;
            let idle = nothing && !kept && room.tool == PaintTool::Erase;
            room.end();
            if idle {
                let text = "There is no new paint here. The eraser leaves colors that were there before.";
                self.say(ui.ctx(), text, TEXT);
            }
        }
        true
    }

    /// Shows the size of the brush as a ring that lies on the model.
    fn draw_paint_brush(
        &self,
        painter: &egui::Painter,
        response: &egui::Response,
        projector: &Projector,
    ) {
        let room = &self.paint;
        let (Some(at), Some(canvas)) = (response.hover_pos(), &room.canvas) else { return };
        if !room.tool.is_round() {
            return;
        }
        let (from, to) = projector.ray(at);
        let Some((tri, point)) = canvas.hit(from, to) else { return };
        let ring = canvas.ring(tri, point, room.radius, from);
        let ring: Vec<Pos2> = ring.iter().filter_map(|p| projector.to_screen(*p)).collect();
        let shape = |wide, color| egui::Shape::closed_line(ring.clone(), Stroke::new(wide, color));
        painter.add(shape(5.0, Color32::from_black_alpha(150)));
        painter.add(shape(3.0, Color32::WHITE));
        if room.tool == PaintTool::Brush {
            painter.add(shape(1.5, to_color32(self.project.filament_color(room.color))));
            painter.circle_filled(at, 3.5, Color32::from_black_alpha(150));
            painter.circle_filled(at, 2.0, Color32::WHITE);
        }
    }

    // ------------------------------------------------------------ the cards

    pub(super) fn go_to(&mut self, ctx: &egui::Context, section: Section) {
        match section {
            _ if self.project.pieces.is_empty() => self.section = section,
            Section::Paint => self.open_painter(),
            Section::Cut => self.leave_painter(ctx, After::Cut),
        }
    }

    pub(super) fn paint_rail(&mut self, ctx: &egui::Context, whole: Rect) {
        let (at, tall) = rail_place(whole);
        card(ctx, "paint tools", Align2::LEFT_CENTER, at, vec2(8.0, 8.0), |ui| {
            ui.set_width(RAIL_WIDTH - 16.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            for (tool, icon, name, hint) in [
                (PaintTool::Brush, Icon::Brush, "Brush", "Paint by hand (B)"),
                (PaintTool::Fill, Icon::Fill, "Fill", "Fill an area up to its edges (F)"),
                (PaintTool::Outline, Icon::Outline, "Outline", "Draw around an area to fill it (O)"),
                (PaintTool::Erase, Icon::Erase, "Eraser", "Take paint off again (E)"),
                (PaintTool::Smooth, Icon::Smooth, "Smooth", "Smooth jagged edges between colors (S)"),
                (PaintTool::Pick, Icon::Pick, "Pick", "Take a color from the model (P)"),
            ] {
                if tool_button(ui, tall, icon, name, hint, self.paint.tool == tool).clicked() {
                    self.paint.choose(tool);
                }
            }
        });
    }

    pub(super) fn paint_card(&mut self, ctx: &egui::Context, whole: Rect) {
        let at = pos2(whole.right() - MARGIN, whole.top() + 76.0);
        // The scroll bar runs in the margin at the right.
        const BAR: f32 = 14.0;
        let width = CARD_WIDTH - 40.0;
        let margin = egui::Margin { left: 20, right: 20 - BAR as i8, top: 18, bottom: 18 };
        card_with(ctx, "paint card", Align2::RIGHT_TOP, at, margin, |ui| {
            ui.set_width(width + BAR);
            let height = (whole.height() - 76.0 - MARGIN - 40.0 - 58.0).max(120.0);
            egui::ScrollArea::vertical()
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_width(width);
                    self.paint_panel(ui);
                });
            if self.paint.canvas.is_some() {
                ui.add_space(4.0);
                ui.allocate_ui(vec2(width, 0.0), |ui| {
                    if main_button(ui, "Go to Seam Cutter", self.busy.is_none()).clicked() {
                        self.leave_painter(&ui.ctx().clone(), After::Cut);
                    }
                });
            }
        });
    }

    fn paint_panel(&mut self, ui: &mut egui::Ui) {
        title(ui, "Seam Painter");
        let ids: Vec<u64> = paintable(&self.project.pieces).map(|p| p.id).collect();
        if ids.is_empty() || self.paint.making.failed(&ids) {
            note(ui, "There is nothing here that can be painted. Hidden pieces are left out.");
            return;
        }
        if self.paint.canvas.is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Finding the edges of the model…");
            });
            return;
        }
        self.palette(ui);
        self.merge_card(ui);
        thin_line(ui);
        if self.paint.tool == PaintTool::Outline {
            self.outline_card(ui);
        }
        let room = &mut self.paint;
        match room.tool {
            PaintTool::Outline => {}
            PaintTool::Fill => {
                note(ui, "Point at the model to see what a click fills. Hold Ctrl and scroll to grow or shrink it.");
                let hint = "More to the right fills larger areas, across weaker edges. Hold Ctrl and scroll \
                            over the model, or use [ and ]";
                let mut spread = room.spread / MOST_SPREAD * 100.0;
                let r = Row { name: "Spread", hint, unit: "%", range: 0.0..=100.0 };
                if row(ui, r, &mut spread) {
                    room.spread = spread / 100.0 * MOST_SPREAD;
                }
                let hint = "Fills only the color you click, up to where another one begins, so it doesn't \
                            run over what you painted already";
                tick(ui, &mut room.within, "Stop at other colors", hint);
            }
            tool @ (PaintTool::Brush | PaintTool::Erase | PaintTool::Smooth) => {
                let hint = "Radius of the brush. Hold Ctrl and scroll over the model, or use [ and ]";
                row(ui, Row { name: "Size", hint, unit: " mm", range: SIZES }, &mut room.radius);
                if tool == PaintTool::Smooth {
                    note(ui, "Go along the edge between two colors, more than once if you like.");
                } else {
                    let hint = "Stays on this side of a crease, so it doesn't have to be neat. \
                                Switch it off to paint freely";
                    tick(ui, &mut room.edges, "Stop at creases", hint);
                }
                if tool == PaintTool::Erase {
                    let hint = "Takes off the color you touch first and leaves the ones beside it alone";
                    tick(ui, &mut room.only, "Only the color I touch first", hint);
                    note(ui, "Takes off what you painted and brings back what was there before.");
                }
            }
            PaintTool::Pick => note(ui, "Click a color on the model."),
        }
        let hint = "Paints the other arm, leg or side at the same time. Only for models that \
                    are the same on both sides";
        tick(ui, &mut room.both, "Paint both sides", hint);
        if room.both {
            match room.middle {
                None => note(ui, "Looking for the middle of the model…"),
                Some((_, off)) if off > 0.02 => {
                    note(ui, "The two sides of this model differ, so check the other one.");
                }
                _ => {}
            }
        }
        thin_line(ui);
        ui.horizontal(|ui| {
            let hint = "Takes specks away and smooths jagged borders";
            if button(ui, "Clean up", true).on_hover_text(hint).clicked() {
                room.begin();
                room.put(Op::Clean);
                room.end();
            }
            let hint = "Gives the whole model this color";
            if button(ui, "Fill everything", true).on_hover_text(hint).clicked() {
                room.begin();
                room.put(Op::All { color: room.color });
                room.end();
            }
        });
    }

    /// The filaments to paint with.
    fn palette(&mut self, ui: &mut egui::Ui) {
        const SIZE: f32 = 42.0;
        let count = self.project.filaments.len();
        let order = self.project.ordered();
        // While one is dragged, the others make room for it.
        let mut shown = order.clone();
        if let Some((n, to)) = self.paint.moving {
            shown.retain(|o| *o != n);
            shown.insert(to.min(shown.len()), n);
        }
        let mut places = Vec::new();
        let mut dragged = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            let corner = ui.max_rect().min;
            for (i, &n) in shown.iter().enumerate() {
                let color = to_color32(self.project.filament_color(n));
                let (place, _) = ui.allocate_exact_size(egui::Vec2::splat(SIZE), Sense::hover());
                places.push(place);
                // It stays the same control wherever it goes.
                let id = egui::Id::unique(("filament", n));
                let r = ui.interact(place, id, Sense::click_and_drag());
                spot(ui, &format!("paint {}", i + 1), &r);
                if r.drag_started_by(egui::PointerButton::Primary) {
                    self.paint.moving = Some((n, i));
                }
                let held = self.paint.moving.is_some_and(|m| m.0 == n);
                dragged |= held && r.dragged_by(egui::PointerButton::Primary);
                let pointer = ui.ctx().pointer_latest_pos().filter(|_| held);
                // The others slide to their places.
                let time = if self.paint.moving.is_some() && !held { 0.12 } else { 0.0 };
                let slide = |name: &str, to: f32| ui.ctx().animate_value_with_time(id.with(name), to, time);
                let off = place.min - corner;
                let rect = match pointer {
                    Some(at) => {
                        (slide("x", off.x), slide("y", off.y));
                        Rect::from_center_size(at, place.size() * 1.08)
                    }
                    None => Rect::from_min_size(corner + vec2(slide("x", off.x), slide("y", off.y)), place.size()),
                };
                let mut painter = ui.painter().clone();
                if pointer.is_some() {
                    ui.painter().rect_stroke(place.shrink(3.0), 8.0, Stroke::new(1.5, EDGE), StrokeKind::Inside);
                    painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, id));
                }
                painter.rect_filled(rect.shrink(3.0), 8.0, color);
                let on = self.paint.color == n;
                if on || r.hovered() || held {
                    let edge = Stroke::new(2.0, if on { ACCENT } else { MUTED });
                    painter.rect_stroke(rect, 10.0, edge, StrokeKind::Inside);
                }
                painter.text(rect.center(), Align2::CENTER_CENTER, i + 1, strong(14.0), ink_on(color));
                let kept = self.paint.locked & bit(n) != 0;
                if kept {
                    let at = Rect::from_center_size(rect.right_top() + vec2(-8.0, 8.0), vec2(17.0, 17.0));
                    painter.circle_filled(at.center(), 9.5, CARD);
                    icon(&painter, Icon::Lock, at.shrink(3.0), ACCENT);
                }
                if self.paint.moving.is_some() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    continue;
                }
                let name = self.project.filament_name(n);
                let hint = if kept { "Right-click to stop protecting it" } else { "Right-click to protect it" };
                let r = r.on_hover_text(format!("{name}\nDrag to change the order\n{hint}"));
                if r.clicked() {
                    self.paint.color = n;
                }
                if r.secondary_clicked() {
                    self.paint.locked ^= bit(n);
                }
            }
            if count < 16 {
                let add = egui::Button::new(RichText::new("+").size(18.0));
                let r = ui.add_sized(egui::Vec2::splat(SIZE), add);
                spot(ui, "add color", &r);
                if r.on_hover_text("Add a filament").clicked() {
                    const MORE: [[u8; 3]; 6] = [
                        [232, 184, 148], [46, 125, 62], [240, 200, 60],
                        [122, 82, 52], [130, 70, 160], [240, 130, 40],
                    ];
                    self.project.filaments.push(MORE[count % MORE.len()]);
                    self.paint.color = count as u8 + 1;
                    self.project.version = next_id();
                }
            }
        });
        self.move_color(ui.ctx(), order, shown, &places, dragged);
        let n = self.paint.color;
        let name = self.project.filament_name(n);
        if let Some(rgb) = self.project.filaments.get_mut(n as usize - 1) {
            ui.horizontal(|ui| {
                let r = ui.color_edit_button_srgb(rgb);
                spot(ui, "change color", &r);
                if r.changed() {
                    self.project.version = next_id();
                }
                r.on_hover_text("Change this color");
                ui.label(name);
            });
            let mut kept = self.paint.locked & bit(n) != 0;
            let hint = "Nothing paints over this color, erases it or smooths it away (L)";
            if tick(ui, &mut kept, "Protect this color", hint) {
                self.paint.locked ^= bit(n);
            }
        }
    }

    /// Follows a color that is dragged over the places of all of them, and lets
    /// it stay where it is dropped.
    fn move_color(&mut self, ctx: &egui::Context, order: Vec<u8>, shown: Vec<u8>, places: &[Rect], dragged: bool) {
        /// Farther away than this, it goes back to where it was.
        const NEAR: f32 = 70.0;
        let Some((n, _)) = self.paint.moving else { return };
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.paint.moving = None;
        } else if dragged {
            let Some(at) = ctx.pointer_latest_pos() else { return };
            let far = |i: &usize| places[*i].distance_to_pos(at);
            let best = (0..places.len()).min_by(|a, b| far(a).total_cmp(&far(b)));
            let home = order.iter().position(|o| *o == n).unwrap_or(0);
            let to = best.filter(|i| far(i) < NEAR).unwrap_or(home);
            self.paint.moving = Some((n, to));
            ctx.request_repaint();
        } else {
            self.paint.moving = None;
            if shown != order {
                self.project.reorder(shown);
                self.project.version = next_id();
            }
        }
    }

    pub(super) fn paint_keys(&mut self, ctx: &egui::Context) {
        use egui::Key::*;
        let (mut close, mut back) = (false, false);
        let numbers = [Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9];
        ctx.input(|i| {
            if i.modifiers.any() {
                return;
            }
            for (n, key) in numbers.into_iter().enumerate() {
                if i.key_pressed(key) && let Some(&n) = self.project.ordered().get(n) {
                    self.paint.color = n;
                }
            }
            for (key, up) in [(OpenBracket, false), (CloseBracket, true)] {
                let room = &mut self.paint;
                match room.tool {
                    _ if !i.key_pressed(key) => {}
                    tool if tool.is_round() => room.resize(if up { 1.25 } else { 0.8 }),
                    PaintTool::Fill if room.pointing => room.grow += if up { 1.0 } else { -1.0 },
                    PaintTool::Fill => {
                        let new = room.spread + if up { 0.05 } else { -0.05 };
                        room.spread = new.clamp(0.0, MOST_SPREAD);
                    }
                    _ => {}
                }
            }
            for (key, tool) in [
                (B, PaintTool::Brush),
                (F, PaintTool::Fill),
                (O, PaintTool::Outline),
                (E, PaintTool::Erase),
                (S, PaintTool::Smooth),
                (P, PaintTool::Pick),
            ] {
                if i.key_pressed(key) {
                    self.paint.choose(tool);
                }
            }
            if i.key_pressed(L) {
                self.paint.locked ^= bit(self.paint.color);
            }
            close = i.key_pressed(Enter);
            back = i.key_pressed(Backspace);
            if i.key_pressed(Escape) {
                self.paint.outline = Outline::default();
            }
        });
        if close {
            self.close_outline(ctx);
        }
        if back {
            self.paint.outline.back();
        }
    }

    #[cfg(debug_assertions)]
    pub(super) fn set_filaments(&mut self, list: Vec<[u8; 3]>) {
        self.project.filaments = list;
    }
}
