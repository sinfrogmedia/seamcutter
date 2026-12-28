//! The window: the model fills it, with tools at the left, a card for the
//! current one at the right and the pieces along the bottom.

mod bars;
mod body;
mod card;
mod colors;
mod export;
mod keys;
mod lasso;
mod look;
mod paint;
mod pen;
mod piece;
mod search;
mod stage;
mod steps;
mod updates;
mod work;

use crate::view::{Camera, Renderer};
use eframe::egui::{self, Align2, Color32, vec2};
use glam::{DVec2, DVec3};
use lasso::{FilmKey, FilmView, PlugKey, PlugView, TrailKey};
use look::{BAD, GOOD, MUTED};
use body::Body;
use paint::{After, PaintRoom, Section};
use pen::Pen;
use piece::*;
use seamcutter::around::Loop;
use seamcutter::cut::{self, Joint, Preview, Shape};
use seamcutter::key::Key;
use seamcutter::painter::PaintJob;
use seamcutter::project;
use seamcutter::slicer::{self, Slicer};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use steps::{Around, Help};
use updates::Updates;
use work::{Done, Latest, Wake, spawn};

/// The most memory that states to go back to may take, in bytes.
const UNDO_ROOM: usize = 1 << 30;
/// How much memory shapes of older states may take to be there at once.
const OPEN_ROOM: usize = 400 << 20;

/// What the card at the right is about.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Panel {
    Slice(Tool),
    Key,
    Colors,
    Export,
}

/// An earlier step that is being changed.
struct Editing {
    uid: u64,
    label: String,
    /// The steps after it, to be done again.
    later: Vec<Step>,
    back: (Project, Setup),
}

struct Toast {
    text: String,
    color: Color32,
    /// When it goes away by itself, in the window's time.
    until: f64,
}

#[derive(Clone, PartialEq)]
struct PreviewKey {
    piece: u64,
    shape: Shape,
    joint: Joint,
}

pub struct App {
    project: Project,
    setup: Setup,
    undo: Vec<(Project, Setup)>,
    redo: Vec<(Project, Setup)>,
    /// Shapes of older states on their way to being packed.
    packing: Latest<Vec<u64>, body::Packed>,
    /// The state that was last exported or saved.
    saved: u64,
    /// Where the project was last saved.
    path: Option<PathBuf>,
    recent: Vec<PathBuf>,
    confirm_close: bool,
    /// Opening something else would lose unsaved work.
    confirm_open: Option<PathBuf>,
    editing: Option<Editing>,

    section: Section,
    paint: PaintRoom,
    panel: Panel,
    pen: Option<Pen>,
    /// Colors ticked in the list.
    picked: Vec<u8>,
    dragged_joint: Option<usize>,
    search: search::Searches,
    /// The key whose settings show, by its place in the list.
    chosen_key: Option<usize>,
    /// A stroke or circle being dragged on the model: where it began.
    stroke: Option<egui::Pos2>,
    /// The border under the pointer.
    hover: Option<usize>,

    previews: Latest<PreviewKey, Preview>,
    around: Latest<Vec<u64>, Around>,
    trail: Latest<TrailKey, Loop>,
    film: Latest<FilmKey, FilmView>,
    plug_view: Latest<PlugKey, PlugView>,
    key_checks: Latest<(Vec<u64>, Vec<Key>), Vec<Option<String>>>,
    /// Colors being split ahead of the cut that will need them.
    splits: Latest<steps::SplitKey, ()>,
    plate: Latest<export::PlateKey, export::Plate>,
    /// The view is to be fitted to the plate once that is ready.
    plate_moved: bool,
    ways: export::Ways,

    done: (Sender<Done>, Receiver<Done>),
    busy: Option<String>,
    toast: Option<Toast>,
    warnings: Vec<String>,
    updates: Updates,

    camera: Camera,
    /// How far the pieces are pulled away from each other for viewing.
    apart: f64,
    bed: DVec3,
    /// Exporting pieces where they are instead of on the print plate.
    keep_place: bool,
    /// Turning pieces so that they need the least support.
    turn_best: bool,
    /// Programs to open the pieces with, the preferred one first.
    slicers: Vec<Slicer>,
    /// Other ways up, picked by hand for some objects.
    turns: Vec<(u64, usize)>,
    /// Showing filament colors instead of one color for each piece.
    true_colors: bool,
    /// Where the window was when it last had a usable size, as eframe saves it.
    window_place: Option<String>,
    renderer: Arc<Mutex<Renderer>>,
    #[cfg(debug_assertions)]
    autopilot: Option<crate::autopilot::Autopilot>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, file: Option<PathBuf>) -> Result<Self, String> {
        let gl = cc.gl.as_ref().ok_or("SeamCutter needs OpenGL.")?;
        let renderer = Renderer::new(gl)?;
        look::dress(&cc.egui_ctx);
        let stored = |key: &str| cc.storage.and_then(|s| s.get_string(key));
        let bed = stored("bed")
            .and_then(|s| {
                let n: Vec<f64> = s.split(' ').filter_map(|w| w.parse().ok()).collect();
                <[f64; 3]>::try_from(n).ok()
            })
            .map_or(DVec3::splat(256.0), DVec3::from_array);
        let recent = stored("recent").unwrap_or_default();
        let mut app = Self {
            project: Project::default(),
            setup: Setup::default(),
            undo: vec![],
            packing: Latest::new(),
            redo: vec![],
            saved: 0,
            path: None,
            recent: recent.lines().map(PathBuf::from).collect(),
            confirm_close: false,
            confirm_open: None,
            editing: None,
            section: Section::Cut,
            paint: PaintRoom::new(),
            panel: Panel::Slice(Tool::Flat),
            pen: None,
            picked: vec![],
            dragged_joint: None,
            search: search::Searches::new(),
            chosen_key: None,
            stroke: None,
            hover: None,
            previews: Latest::new(),
            around: Latest::new(),
            trail: Latest::new(),
            film: Latest::new(),
            plug_view: Latest::new(),
            key_checks: Latest::new(),
            splits: Latest::new(),
            plate: Latest::new(),
            plate_moved: false,
            ways: Default::default(),
            done: channel(),
            busy: None,
            toast: None,
            warnings: vec![],
            updates: Updates::new(&cc.egui_ctx, stored("updates").is_none_or(|s| s != "off")),
            camera: Camera::default(),
            apart: 0.0,
            bed,
            keep_place: false,
            turn_best: stored("turn").is_none_or(|s| s != "off"),
            slicers: slicers(stored("slicer")),
            turns: vec![],
            true_colors: true,
            window_place: stored("window").filter(|w| usable(w)),
            renderer: Arc::new(Mutex::new(renderer)),
            #[cfg(debug_assertions)]
            autopilot: crate::autopilot::Autopilot::from_env(),
        };
        let recording = cfg!(debug_assertions) && std::env::var_os("SEAMCUTTER_SIZE").is_some();
        if app.window_place.is_none() && !recording {
            let size = egui::ViewportCommand::InnerSize(vec2(1360.0, 860.0));
            cc.egui_ctx.send_viewport_cmd(size);
        }
        if let Some(path) = file {
            app.open(&cc.egui_ctx, path);
        }
        Ok(app)
    }

    // ------------------------------------------------------------ jobs

    fn say(&mut self, ctx: &egui::Context, text: impl Into<String>, color: Color32) {
        // Longer for what needs reading or doing something about.
        let stay = if color == BAD { 14.0 } else { 6.0 };
        let until = ctx.input(|i| i.time) + stay;
        self.toast = Some(Toast { text: text.into(), color, until });
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(stay + 0.1));
    }

    /// Runs `work` off the window's thread. One such job at a time.
    fn start(
        &mut self,
        ctx: &egui::Context,
        label: &str,
        work: impl FnOnce() -> Result<Done, String> + Send + 'static,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(label.to_owned());
        self.toast = None;
        self.warnings.clear();
        let (sender, ctx) = (self.done.0.clone(), ctx.clone());
        spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let done = match result {
                Ok(Ok(done)) => {
                    // The window never waits for a shape.
                    body::prepare(done.pieces());
                    done
                }
                Ok(Err(message)) => Done::Failed(message),
                Err(_) => Done::Failed("That didn't work: the shape was too complex.".into()),
            };
            let _ = sender.send(done);
            ctx.request_repaint();
        });
    }

    fn unsaved(&self) -> bool {
        // While a step is changed, the state before that counts.
        let now = self.editing.as_ref().map_or(&self.project, |e| &e.back.0);
        // Without any steps there is nothing to lose, unless a project file
        // still has some.
        let matters = !now.steps.is_empty() || self.path.is_some();
        self.paint.changed || (matters && now.version != self.saved)
    }

    /// Opens a file, after asking if that would lose work.
    fn open_or_ask(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.unsaved() {
            self.confirm_open = Some(path);
        } else {
            self.open(ctx, path);
        }
    }

    fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.busy.is_some() {
            return;
        }
        self.recent.retain(|p| *p != path);
        self.recent.insert(0, path.clone());
        self.recent.truncate(6);
        let title = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let saved = path.extension().is_some_and(|e| e.eq_ignore_ascii_case(project::EXTENSION));
        self.start(ctx, "Opening…", move || {
            if saved { export::resume(&path) } else { steps::load(&path, title) }
        });
    }

    /// Does something to the pieces, as a new step or in place of the one that
    /// is being changed.
    fn act(&mut self, ctx: &egui::Context, busy: &str, action: Action) {
        self.act_on(ctx, busy, action, self.project.clone(), None);
    }

    /// The same with another state to start from, and colors that are ready.
    fn act_on(
        &mut self,
        ctx: &egui::Context,
        busy: &str,
        action: Action,
        mut project: Project,
        painted: Option<(Vec<u64>, PaintJob)>,
    ) {
        let setup = self.setup.clone();
        let (uid, later) = match &self.editing {
            Some(e) => (e.uid, e.later.clone()),
            None => (next_step(&project), vec![]),
        };
        // What was there before the change isn't worked with meanwhile.
        let old: Vec<Piece> = match &self.editing {
            Some(e) if !e.later.is_empty() && matches!(action, Action::Paint(_)) => {
                e.back.0.pieces.iter().chain(&project.pieces).cloned().collect()
            }
            _ => vec![],
        };
        let help = Help {
            filaments: project.filaments.clone(),
            known: self.around.last().map(|(_, a)| a.clone()),
            painted,
        };
        self.start(ctx, busy, move || {
            old.into_iter().for_each(|p| p.body.settle());
            let before = Arc::new(std::mem::take(&mut project.pieces));
            let out = steps::perform(&action, &setup, &before, uid, &help)?;
            let label = describe(&action, &setup);
            project.steps.push(Step { uid, label, action, setup, before });
            let (mut message, mut warnings) = (out.message, out.warnings);
            let (mut whole, mut select) = (out.whole, out.select);
            project.pieces = out.pieces;
            if !later.is_empty() {
                let count = later.len();
                let pieces = std::mem::take(&mut project.pieces);
                let (pieces, done, more, last) = steps::replay(pieces, &later, &help);
                project.pieces = pieces;
                message = format!("Changed it and did {} of {count} later steps again.", done.len());
                project.steps.extend(done);
                warnings.extend(more);
                if let Some(last) = last {
                    (whole, select) = (last.whole, last.select);
                }
            }
            Ok(Done::Changed { project, message, warnings, whole, select })
        });
    }

    fn slice(&mut self, ctx: &egui::Context) {
        self.act(ctx, "Slicing…", Action::Slice);
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(done) = self.done.1.try_recv() {
            self.busy = None;
            match done {
                Done::Loaded { title, pieces, notes, filaments } => {
                    let count = pieces.len();
                    // A model made of several parts is normally sliced as one.
                    // Painted ones are more likely thought of by color.
                    let by_color = pieces.iter().any(Piece::painted);
                    let old = std::mem::take(&mut self.setup);
                    self.setup = Setup {
                        tool: old.tool,
                        selected: Some(pieces[0].mark),
                        by_color,
                        everything: by_color || pieces.iter().any(|p| p.group.is_some()),
                        joint: old.joint,
                        recessed: old.recessed,
                        recess: old.recess,
                        plug: old.plug,
                        key: old.key,
                        brush: old.brush,
                        through: old.through,
                        whole_part: old.whole_part,
                        ..Setup::default()
                    };
                    let version = next_id();
                    self.saved = version;
                    self.path = None;
                    let parts = if count == 1 { "".into() } else { format!(" ({count} parts)") };
                    self.say(ctx, format!("Opened {title}{parts}."), MUTED);
                    self.fresh(Project { title, pieces, filaments, steps: vec![], version });
                    self.warnings = notes;
                    self.center_seam();
                }
                Done::Resumed { project, setup, path } => {
                    self.saved = project.version;
                    self.say(ctx, format!("Opened {}.", project.title), MUTED);
                    self.setup = setup;
                    self.path = Some(path);
                    self.fresh(project);
                }
                Done::Changed { mut project, message, warnings, whole, select } => {
                    project.version = next_id();
                    let edited = self.editing.is_some();
                    let back = match self.editing.take() {
                        Some(editing) => {
                            // What the user called things or hid stays so.
                            keep_looks(&mut project.pieces, &editing.back.0.pieces);
                            editing.back
                        }
                        None => (self.project.clone(), self.setup.clone()),
                    };
                    self.remember(back);
                    self.project = project;
                    self.setup.used(whole);
                    // Keys go on a seam, so the next one comes first.
                    if self.panel == Panel::Key {
                        self.show_tool();
                    }
                    self.setup.selected = select;
                    if self.paint.after.is_some() {
                        self.painted(edited);
                    }
                    self.forget_marks();
                    self.warnings = warnings;
                    if whole {
                        self.apart = 0.0;
                    } else if self.apart == 0.0 {
                        self.apart = 0.25;
                    }
                    self.center_seam();
                    self.say(ctx, message, GOOD);
                }
                Done::Saved { message, version, path } => {
                    if let Some(version) = version {
                        self.saved = version;
                    }
                    if let Some(path) = path {
                        self.project.title =
                            path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                        self.recent.retain(|p| *p != path);
                        self.recent.insert(0, path.clone());
                        self.path = Some(path);
                    }
                    self.say(ctx, message, GOOD);
                }
                Done::Awake(wake) => match wake {
                    Wake::Step(back) => self.step(ctx, back),
                    Wake::Edit(index) => self.edit_step(ctx, index),
                    Wake::Leave(after) => self.leave_painter(ctx, after),
                },
                Done::Failed(message) => self.say(ctx, message, BAD),
            }
        }
        self.previews.receive();
        self.packing.receive();
        self.around.receive();
        self.trail.receive();
        self.film.receive();
        self.plug_view.receive();
        self.key_checks.receive();
        self.splits.receive();
        self.plate.receive();
        self.search.receive();
        self.paint.receive();
    }

    /// Shows a project that was just opened.
    fn fresh(&mut self, project: Project) {
        self.project = project;
        self.paint.new_model();
        self.undo.clear();
        self.redo.clear();
        self.editing = None;
        self.turns.clear();
        self.apart = 0.0;
        self.forget_marks();
        self.around.forget();
        self.ways = Default::default();
        if !matches!(self.panel, Panel::Slice(_)) {
            self.panel = Panel::Slice(self.setup.tool);
        }
        self.setup.tool = match self.panel {
            Panel::Slice(tool) => tool,
            _ => self.setup.tool,
        };
        if let Some((lo, hi)) = bounds(&self.project.pieces) {
            self.camera.frame(lo, hi);
        }
        self.pen = (self.setup.tool == Tool::Draw && self.setup.line.is_none()).then(Pen::default);
        if self.section == Section::Paint {
            self.open_painter();
        }
    }

    /// Drops everything that points at things that may be gone.
    fn forget_marks(&mut self) {
        self.pen = None;
        self.picked.clear();
        self.chosen_key = None;
        self.dragged_joint = None;
        self.stroke = None;
        self.hover = None;
        self.search.clicked = None;
        self.search.erase = false;
    }

    /// Keeps the previews up to date, one calculation at a time.
    fn refresh(&mut self, ctx: &egui::Context) {
        self.free_memory(ctx);
        if self.section == Section::Paint {
            self.refresh_paint(ctx);
            return;
        }
        if self.busy.is_none() {
            self.paint.tidy(&self.project.pieces);
        }
        self.refresh_lasso(ctx);
        self.refresh_mirror(ctx);
        self.refresh_keys(ctx);
        self.split_ahead(ctx);
        if self.panel == Panel::Export {
            self.refresh_plate(ctx);
            return;
        }
        let (Some(piece), Some(shape)) = (self.selected().filter(|p| !p.dowel), self.setup.shape())
        else {
            return;
        };
        let key = PreviewKey { piece: piece.id, shape, joint: self.setup.real_joint() };
        let (body, k) = (piece.body.clone(), key.clone());
        self.previews.ask(ctx, &key, move || cut::preview(&body.solid(), &k.shape, &k.joint, None));
    }

    /// Starts on the slow part of a cut by color once it is clear that one is
    /// wanted, so that it is mostly done by the time of the click.
    fn split_ahead(&mut self, ctx: &egui::Context) {
        let wanted = match self.panel {
            Panel::Slice(_) => self.setup.cuts_colors(&self.project.pieces),
            Panel::Colors => !self.picked.is_empty(),
            _ => false,
        };
        if !wanted || self.busy.is_some() || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let mut set = self.object();
        if self.panel != Panel::Colors {
            set.retain(|p| p.visible);
        }
        if !set.iter().any(Piece::painted) {
            return;
        }
        let depth = self.setup.paint_depth;
        self.splits.ask(ctx, &steps::split_key(&set, depth), move || {
            steps::split_colors(&set, depth);
        });
    }

    fn current_preview(&self) -> Option<Arc<Preview>> {
        let (key, preview) = self.previews.last()?;
        (Some(key.piece) == self.selected().map(|p| p.id)).then(|| preview.clone())
    }

    // ------------------------------------------------------------ project

    /// Unpacks shapes that are about to be shown, and then goes on with `then`.
    /// Tells whether that is needed at all.
    fn wake(&mut self, ctx: &egui::Context, pieces: Vec<Piece>, then: Wake) -> bool {
        if pieces.iter().all(|p| p.body.is_ready()) {
            return false;
        }
        self.start(ctx, "Getting it back…", move || {
            body::prepare(&pieces);
            Ok(Done::Awake(then))
        });
        true
    }

    /// Lets go of what only the pieces of older states need, and packs those
    /// that take much room. The latest of them stay as they are if they fit.
    fn free_memory(&mut self, ctx: &egui::Context) {
        if self.busy.is_some() {
            return;
        }
        let mut now: HashSet<u64> = self.project.pieces.iter().map(|p| p.id).collect();
        let all = |ids: &[u64]| ids.iter().all(|id| now.contains(id));
        self.around.keep(|k| all(k));
        self.trail.keep(|k| all(&k.0));
        self.film.keep(|k| all(&k.0));
        self.plug_view.keep(|k| all(&k.0));
        self.previews.keep(|k| now.contains(&k.piece));
        self.key_checks.keep(|k| all(&k.0));
        self.splits.keep(|k| all(&k.0));
        self.search.keep(all);
        steps::forget_split(all);

        // This one comes back at once when the change is given up.
        let edited = self.editing.as_ref();
        now.extend(edited.iter().flat_map(|e| &e.back.0.pieces).map(|p| p.id));
        if let Some(packed) = self.packing.take() {
            for (id, body, mesh) in packed {
                if !now.contains(&id) {
                    body.pack(mesh);
                }
            }
        }
        let before = |p: &Project| p.steps.iter().rev().map(|s| s.before.clone()).collect::<Vec<_>>();
        let last = self.undo.iter().rev().chain(self.redo.iter().rev());
        let edited = edited.map(|e| &e.back.0);
        let states: Vec<&Project> =
            [&self.project].into_iter().chain(edited).chain(last.map(|s| &s.0)).collect();
        let mut room = OPEN_ROOM;
        let mut old: Vec<(u64, Arc<Body>)> = Vec::new();
        let mut look = |p: &Piece| {
            if p.body.is_open() && now.insert(p.id) {
                match room.checked_sub(p.body.weight()) {
                    Some(left) => room = left,
                    None => old.push((p.id, p.body.clone())),
                }
            }
        };
        for state in states {
            state.pieces.iter().for_each(&mut look);
            before(state).iter().flat_map(|b| b.iter()).for_each(&mut look);
        }
        if let Some(later) = self.editing.as_ref().map(|e| &e.later) {
            later.iter().flat_map(|s| s.before.iter()).for_each(&mut look);
        }
        if !old.is_empty() {
            let ids = old.iter().map(|o| o.0).collect();
            self.packing.ask(ctx, &ids, move || {
                old.into_iter().map(|(id, body)| (id, body.clone(), body.mesh())).collect()
            });
        }
    }

    fn remember(&mut self, state: (Project, Setup)) {
        self.undo.push(state);
        self.redo.clear();
        // Large models are kept fewer times, but the last few always are.
        while self.undo.len() > 3
            && (self.undo.len() > 100
                || extra_weight(&self.project, self.undo.iter().map(|s| &s.0)) > UNDO_ROOM)
        {
            self.undo.remove(0);
        }
    }

    fn step(&mut self, ctx: &egui::Context, back: bool) {
        if self.busy.is_some() {
            return;
        }
        if self.section == Section::Paint {
            self.paint_step(back);
            return;
        }
        if self.editing.is_some() {
            if back {
                self.stop_editing();
            }
            return;
        }
        let from = if back { &mut self.undo } else { &mut self.redo };
        let pieces = from.last().map(|s| s.0.pieces.clone()).unwrap_or_default();
        if self.wake(ctx, pieces, Wake::Step(back)) {
            return;
        }
        let from = if back { &mut self.undo } else { &mut self.redo };
        let Some((project, setup)) = from.pop() else { return };
        let now = (std::mem::replace(&mut self.project, project), self.setup.clone());
        if back { self.redo.push(now) } else { self.undo.push(now) }
        // The seam comes back too, to adjust it and slice again.
        self.setup = Setup { close_gaps: self.setup.close_gaps, ..setup };
        self.forget_marks();
        self.warnings.clear();
        self.show_tool();
        self.say(ctx, if back { "Undone." } else { "Redone." }, MUTED);
    }

    /// Goes back to just before a step, with its settings, to change it.
    fn edit_step(&mut self, ctx: &egui::Context, index: usize) {
        self.stop_editing();
        let Some(step) = self.project.steps.get(index).cloned() else { return };
        if self.wake(ctx, step.before.to_vec(), Wake::Edit(index)) {
            return;
        }
        let later = self.project.steps[index + 1..].to_vec();
        let project = Project {
            pieces: step.before.to_vec(),
            steps: self.project.steps[..index].to_vec(),
            ..self.project.clone()
        };
        let back = (std::mem::replace(&mut self.project, project), self.setup.clone());
        // This is about the files, not about that step.
        self.setup = Setup { close_gaps: self.setup.close_gaps, ..step.setup };
        self.editing = Some(Editing { uid: step.uid, label: step.label, later, back });
        self.forget_marks();
        self.toast = None;
        self.warnings.clear();
        self.apart = 0.0;
        if let Action::Paint(ops) = &step.action {
            self.section = Section::Paint;
            self.paint.again(ops.clone());
        } else if step.action == Action::Slice {
            self.show_tool();
        } else {
            self.panel = Panel::Colors;
            self.pen = None;
        }
        if let Action::SeparateColors(groups) = &step.action {
            self.picked = groups.first().map_or(vec![], |g| g.1.clone());
        }
    }

    fn stop_editing(&mut self) {
        if let Some(editing) = self.editing.take() {
            (self.project, self.setup) = editing.back;
            self.paint.clear();
            self.forget_marks();
            self.show_tool();
        }
    }

    /// Takes a step out and does the ones after it again.
    fn remove_step(&mut self, ctx: &egui::Context, index: usize) {
        self.stop_editing();
        let mut project = self.project.clone();
        let help = Help { filaments: project.filaments.clone(), known: None, painted: None };
        let looks = project.pieces.clone();
        self.start(ctx, "Doing the later steps again…", move || {
            let later = project.steps.split_off(index);
            let count = later.len() - 1;
            let pieces = later[0].before.to_vec();
            let (pieces, done, warnings, last) = steps::replay(pieces, &later[1..], &help);
            let message = match count {
                0 => "Took the step out.".into(),
                _ => format!("Took it out and did {} of {count} later steps again.", done.len()),
            };
            project.steps.extend(done);
            project.pieces = pieces;
            keep_looks(&mut project.pieces, &looks);
            // What is as it was before any cut is sliced as one again.
            let whole = last.as_ref().map_or(project.steps.is_empty(), |l| l.whole);
            let select = last.and_then(|l| l.select).or(project.pieces.first().map(|p| p.mark));
            Ok(Done::Changed { project, message, warnings, whole, select })
        });
    }

    /// Opens the card that goes with the setup.
    fn show_tool(&mut self) {
        self.section = Section::Cut;
        self.panel = Panel::Slice(self.setup.tool);
        self.pen = (self.setup.tool == Tool::Draw && self.setup.line.is_none()).then(Pen::default);
    }

    fn selected(&self) -> Option<&Piece> {
        self.project.pieces.iter().find(|p| Some(p.mark) == self.setup.selected)
    }

    /// The selected piece and what is printed as one object with it.
    fn object(&self) -> Vec<Piece> {
        self.selected()
            .filter(|p| !p.dowel)
            .map_or_else(Vec::new, |p| object_of(&self.project.pieces, p))
    }

    /// Pieces the seam will cut.
    fn targets(&self) -> impl Iterator<Item = &Piece> {
        self.project.pieces.iter().filter(|p| {
            !p.dowel
                && if self.setup.everything {
                    p.visible
                } else {
                    Some(p.mark) == self.setup.selected
                }
        })
    }

    fn select(&mut self, mark: u64) {
        if self.setup.selected != Some(mark) {
            self.setup.selected = Some(mark);
            self.setup.manual = None;
            if !self.setup.everything {
                self.center_seam();
            }
        }
    }

    /// Bounds of what the seam is meant for.
    fn seam_bounds(&self) -> Option<(DVec3, DVec3)> {
        if self.setup.everything {
            bounds(self.project.pieces.iter().filter(|p| p.visible && !p.dowel))
        } else {
            self.selected().map(|p| (p.lo, p.hi))
        }
    }

    fn center_seam(&mut self) {
        if let Some((lo, hi)) = self.seam_bounds() {
            self.setup.flat.pivot = (lo + hi) / 2.0;
        }
    }

    /// Joint centres for the selected piece, placed by hand or automatically.
    fn joints(&self) -> Vec<DVec2> {
        use cut::JointKind::{Dowels, Pegs};
        if !matches!(self.setup.real_joint().kind, Pegs | Dowels) {
            return vec![];
        }
        match (&self.setup.manual, self.current_preview()) {
            (Some(manual), _) => manual.clone(),
            (None, Some(preview)) => preview.joints.clone(),
            _ => vec![],
        }
    }

    // ------------------------------------------------------------ questions

    fn questions(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && self.unsaved() && !self.confirm_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_close = true;
        }
        if !self.confirm_close && self.confirm_open.is_none() {
            return;
        }
        let (mut stay, mut go) = (false, false);
        let closing = self.confirm_close;
        let modal = egui::Modal::new(egui::Id::unique("lose work")).show(ctx, |ui| {
            ui.set_width(360.0);
            look::title(ui, if closing { "Close without saving?" } else { "Open another model?" });
            look::note(ui, "Your work hasn't been exported or saved, and will be lost.");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                stay = look::button(ui, "Keep working", true).clicked();
                let name = if closing { "Close anyway" } else { "Open anyway" };
                go = look::button(ui, name, true).clicked();
            });
        });
        if go {
            if closing {
                self.saved = self.editing.as_ref().map_or(&self.project, |e| &e.back.0).version;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if let Some(path) = self.confirm_open.take() {
                self.open(ctx, path);
            }
        }
        if go || stay || modal.should_close() {
            self.confirm_close = false;
            self.confirm_open = None;
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        if ctx.egui_wants_keyboard_input() || self.confirm_close || self.confirm_open.is_some() {
            return;
        }
        let pressed = |key, extra| {
            let shortcut = KeyboardShortcut::new(Modifiers::COMMAND | extra, key);
            ctx.input_mut(|i| i.consume_shortcut(&shortcut))
        };
        if pressed(Key::Y, Modifiers::NONE) || pressed(Key::Z, Modifiers::SHIFT) {
            self.step(ctx, false);
        }
        if pressed(Key::Z, Modifiers::NONE) {
            self.step(ctx, true);
        }
        if pressed(Key::O, Modifiers::NONE) {
            self.pick_file(ctx, frame);
        }
        if pressed(Key::S, Modifiers::SHIFT) {
            self.save_project(ctx, frame, true);
        }
        if pressed(Key::S, Modifiers::NONE) {
            self.save_project(ctx, frame, false);
        }
        if pressed(Key::E, Modifiers::NONE) {
            self.show_panel(Panel::Export);
        }
        if self.section == Section::Paint {
            self.paint_keys(ctx);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        self.refresh(&ctx);
        self.shortcuts(&ctx, frame);
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().next().map(|f| f.path().to_owned()));
        if let Some(path) = dropped {
            self.open_or_ask(&ctx, path);
        }

        let mut whole = egui::Rect::NOTHING;
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            whole = ui.max_rect();
            match self.section {
                Section::Paint => self.paint_stage(ui),
                Section::Cut => self.stage(ui),
            }
        });
        if self.project.pieces.is_empty() {
            self.welcome(&ctx, frame, whole);
        } else {
            self.top_bar(&ctx, frame, whole);
            self.sections(&ctx, whole);
            if self.section == Section::Paint {
                self.paint_rail(&ctx, whole);
                self.paint_card(&ctx, whole);
            } else {
                self.rail(&ctx, whole);
                self.tray(&ctx, whole);
                self.tool_card(&ctx, frame, whole);
            }
        }
        self.after_painting(&ctx, frame);
        self.messages(&ctx, whole);
        self.questions(&ctx);
        #[cfg(debug_assertions)]
        if let Some(autopilot) = &self.autopilot {
            autopilot.draw_pointer(&ctx);
        }
    }

    #[cfg(debug_assertions)]
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        use crate::autopilot::Request;
        let waits = self.around.busy()
            || self.previews.busy()
            || self.trail.busy()
            || self.film.busy()
            || self.plug_view.busy()
            || self.key_checks.busy()
            || self.splits.busy()
            || self.search.busy()
            || self.paint.busy()
            || self.packing.busy()
            || self.plate.busy();
        let busy = self.busy.is_some() || waits;
        let request = self.autopilot.as_mut().and_then(|a| a.step(ctx, input, busy));
        match request {
            Some(Request::Export { path, stl }) => self.export_to(ctx, path, stl),
            Some(Request::Open(path)) => self.open(ctx, path),
            Some(Request::Save(path)) => self.save_to(ctx, path),
            Some(Request::Print) => self.print_state(),
            Some(Request::Look([x, y, z, yaw, pitch, distance])) => {
                let target = glam::Vec3::new(x, y, z);
                self.camera = Camera { target, distance, yaw, pitch, flat: false };
            }
            Some(Request::Filaments(list)) => self.set_filaments(list),
            Some(Request::Paint(ops)) => self.paint.paint(ops),
            Some(Request::Quit) => {
                self.confirm_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            None => {}
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let bed = self.bed;
        let switch = |on: bool| if on { "on" } else { "off" }.to_owned();
        storage.set_string("bed", format!("{} {} {}", bed.x, bed.y, bed.z));
        storage.set_string("updates", switch(self.updates.at_start));
        storage.set_string("turn", switch(self.turn_best));
        if let Some(slicer) = self.slicers.first() {
            storage.set_string("slicer", slicer.path.to_string_lossy().into_owned());
        }
        let recent: Vec<_> = self.recent.iter().map(|p| p.to_string_lossy()).collect();
        storage.set_string("recent", recent.join("\n"));
        // eframe has just noted the window's place. While minimized that is a
        // tiny window, so put the last good one back.
        match storage.get_string("window").filter(|w| usable(w)) {
            Some(place) => self.window_place = Some(place),
            None => {
                if let Some(place) = &self.window_place {
                    storage.set_string("window", place.clone());
                }
            }
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let (Some(gl), Ok(mut renderer)) = (gl, self.renderer.lock()) {
            renderer.destroy(gl);
        }
    }
}

// ---------------------------------------------------------------- helpers

/// The slicing programs there are, with the one used last in front.
fn slicers(last: Option<String>) -> Vec<Slicer> {
    let mut list = slicer::installed();
    if let Some(path) = last.map(PathBuf::from).filter(|p| p.is_file()) {
        list.retain(|s| s.path != path);
        list.insert(0, Slicer::at(path));
    }
    list
}

/// Whether a saved window place has a sensible size.
fn usable(place: &str) -> bool {
    let width = || {
        let text = place.split_once("inner_size_points")?.1.split_once("x:")?.1;
        text.split(',').next()?.trim().parse::<f64>().ok()
    };
    width().is_some_and(|w| w >= 600.0)
}

/// Pieces made again are called and shown as they were.
fn keep_looks(new: &mut [Piece], old: &[Piece]) {
    for p in new {
        if let Some(o) = old.iter().find(|o| o.mark == p.mark) {
            p.name.clone_from(&o.name);
            p.visible = o.visible;
        }
    }
}

/// A number for a new step, unlike those of the other steps.
fn next_step(project: &Project) -> u64 {
    project.steps.iter().map(|s| s.uid).max().unwrap_or(1) + 1
}

fn describe(action: &Action, setup: &Setup) -> String {
    let both = if setup.mirrored && *action == Action::Slice && setup.tool != Tool::Draw {
        ", both sides"
    } else {
        ""
    };
    let name = match action {
        Action::Paint(_) => return "Painted".into(),
        Action::SplitColors => return "Split by color".into(),
        Action::SeparateColors(_) => return "Colors taken off".into(),
        Action::SeparateLoose => return "Loose parts separated".into(),
        Action::Slice => match setup.tool {
            Tool::Flat => "Flat cut",
            Tool::Draw => "Drawn cut",
            Tool::Around => "Cut around",
            Tool::Plug => {
                return format!("Plug-in piece, {:.1} mm deep{both}", setup.plug.depth);
            }
        },
    };
    use cut::JointKind::*;
    let joint = match (setup.keyed, setup.tool == Tool::Around && setup.recessed, setup.joint.kind) {
        (true, ..) => "keys",
        (_, true, _) => "recess",
        (_, _, Plain) => "glue",
        (_, _, Pegs) => "pegs",
        (_, _, Dowels) => "dowels",
    };
    format!("{name}, {joint}{both}")
}
