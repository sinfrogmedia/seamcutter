//! Checking whether the pieces will print, and saving them: as models for a
//! slicer, or as a project to come back to.

use super::backup::Extra;
use super::look::*;
use super::work::Done;
use super::*;
use crate::view::{DrawMesh, DrawPiece, Scene};
use glam::{DQuat, Vec3};
use manifold_rust::manifold::Manifold;
use manifold_rust::types::Error;
use seamcutter::check::{self, Report};
use seamcutter::coupon::{self, Fit};
use seamcutter::cut::BedFit;
use seamcutter::files::{self, Group, Part, Settings};
use seamcutter::mesh::Mesh;
use seamcutter::orient::{self, Way as Pose};
use seamcutter::shot;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// Thickness of the line that most printers lay down.
const NOZZLE: f64 = 0.4;
/// Space between pieces on the plate.
const APART: f64 = 5.0;

/// Turned for the least support, kept in place, numbered without gaps, and
/// what was turned by hand.
pub(super) type Laid = (bool, bool, bool, Vec<(u64, usize)>);

/// The pieces, and how they are to be laid out.
#[derive(Clone, PartialEq)]
pub(super) struct PlateKey {
    ids: Vec<u64>,
    groups: Vec<Option<Group>>,
    names: Vec<String>,
    bed: DVec3,
    keep_place: bool,
    best: bool,
    turns: Vec<(u64, usize)>,
}

/// Good ways up for objects, by their pieces, kept because finding them is slow.
pub(super) type Ways = Arc<Mutex<HashMap<Vec<u64>, Arc<Vec<Pose>>>>>;

struct Object {
    name: String,
    /// The mark of its first piece.
    mark: u64,
    report: Report,
    /// How many ways up there are to choose from.
    ways: usize,
}

/// The pieces as they will be exported.
pub(super) struct Plate {
    parts: Vec<Part>,
    pub poses: HashMap<u64, (DQuat, DVec3)>,
    objects: Vec<Object>,
    /// Places that need support.
    overhangs: Vec<(u64, Arc<DrawMesh>, DQuat, DVec3)>,
}

/// All the meshes of an object as one.
fn together(meshes: &[&Mesh]) -> Mesh {
    let mut out = Mesh { verts: vec![], tris: vec![], paint: vec![] };
    for m in meshes {
        let first = out.verts.len() as u32;
        out.verts.extend(&m.verts);
        out.tris.extend(m.tris.iter().map(|t| t.map(|i| i + first)));
    }
    out
}

fn make_plate(pieces: Vec<Piece>, key: &PlateKey, ways: &Ways) -> Plate {
    let part = |p: &Piece| Part {
        name: p.name.clone(),
        mesh: Arc::unwrap_or_clone(p.body.mesh()),
        group: p.group.clone(),
        settings: p.settings.clone(),
    };
    let mut parts: Vec<Part> = pieces.iter().map(part).collect();
    let starts: Vec<DVec3> =
        parts.iter().map(|p| p.mesh.verts.first().copied().unwrap_or_default()).collect();
    let mut sets: Vec<Vec<usize>> = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        let same = |s: &&mut Vec<usize>| p.group.is_some() && pieces[s[0]].group == p.group;
        match sets.iter_mut().find(same) {
            Some(set) => set.push(i),
            None => sets.push(vec![i]),
        }
    }
    let mut turns = vec![DQuat::IDENTITY; parts.len()];
    let found: Vec<(DQuat, usize, Report, DrawMesh)> = std::thread::scope(|s| {
        let jobs: Vec<_> = sets
            .iter()
            .map(|set| {
                let (parts, pieces) = (&parts, &pieces);
                let work = move || {
                    let mesh = together(&set.iter().map(|&i| &parts[i].mesh).collect::<Vec<_>>());
                    let ids: Vec<u64> = set.iter().map(|&i| pieces[i].id).collect();
                    let mark = pieces[set[0]].mark;
                    let chosen = key.turns.iter().find(|t| t.0 == mark).map(|t| t.1);
                    let mut count = 0;
                    let mut turn = DQuat::IDENTITY;
                    if !key.keep_place && (key.best || chosen.is_some()) {
                        let known = ways.lock().unwrap_or_else(|e| e.into_inner()).get(&ids).cloned();
                        let list = known.unwrap_or_else(|| {
                            let list = Arc::new(orient::ways(&mesh, key.bed, 6));
                            let mut all = ways.lock().unwrap_or_else(|e| e.into_inner());
                            all.insert(ids, list.clone());
                            list
                        });
                        count = list.len();
                        if let Some(way) = list.get(chosen.unwrap_or(0) % count.max(1)) {
                            turn = way.rotation;
                        }
                    }
                    let report = check::inspect(&mesh, turn, key.bed, NOZZLE);
                    let corner = |t: &u32| mesh.tris[*t as usize].map(|i| mesh.verts[i as usize]);
                    let verts: Vec<[f32; 3]> = report
                        .support_tris
                        .iter()
                        .flat_map(corner)
                        .map(|v| v.as_vec3().to_array())
                        .collect();
                    let tris: Vec<[u32; 3]> =
                        (0..verts.len() as u32 / 3).map(|i| [i * 3, i * 3 + 1, i * 3 + 2]).collect();
                    let red = DrawMesh { runs: vec![(0, tris.len())], verts, tris };
                    (turn, count, report, red)
                };
                std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work).unwrap()
            })
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    for (set, (turn, ..)) in sets.iter().zip(&found) {
        set.iter().for_each(|&i| turns[i] = *turn);
    }
    if !key.keep_place {
        files::lay_out_turned(&mut parts, &turns, key.bed.x, APART);
    }
    files::center(&mut parts, key.bed);
    let mut poses = HashMap::new();
    for (i, p) in pieces.iter().enumerate() {
        let now = parts[i].mesh.verts.first().copied().unwrap_or_default();
        poses.insert(p.id, (turns[i], now - turns[i] * starts[i]));
    }
    let (mut objects, mut overhangs) = (Vec::new(), Vec::new());
    for (set, (_, ways, report, red)) in sets.iter().zip(found) {
        let first = &pieces[set[0]];
        let (turn, offset) = poses[&first.id];
        if !red.tris.is_empty() {
            overhangs.push((next_id(), Arc::new(red), turn, offset));
        }
        let name = first.group.as_ref().map_or(&first.name, |g| &g.name).clone();
        objects.push(Object { name, mark: first.mark, report, ways });
    }
    Plate { parts, poses, objects, overhangs }
}

impl App {
    fn plate_key(&self) -> PlateKey {
        let pieces = &self.project.pieces;
        PlateKey {
            ids: pieces.iter().map(|p| p.id).collect(),
            groups: pieces.iter().map(|p| p.group.clone()).collect(),
            names: pieces.iter().map(|p| p.name.clone()).collect(),
            bed: self.bed,
            keep_place: self.keep_place,
            best: self.turn_best,
            turns: self.turns.clone(),
        }
    }

    pub(super) fn refresh_plate(&mut self, ctx: &egui::Context) {
        if self.busy.is_some() {
            return;
        }
        let key = self.plate_key();

        let (pieces, k, ways) = (self.project.pieces.clone(), key.clone(), self.ways.clone());
        self.plate.ask(ctx, &key, move || make_plate(pieces, &k, &ways));
        if self.plate_moved && let Some(plate) = self.plate.get(&key) {
            self.plate_moved = false;
            if let Some((lo, hi)) = plate_bounds(plate) {
                self.camera.frame(lo, hi);
            }
        }
    }

    pub(super) fn plate_scene(&self, scene: &mut Scene) {
        let Some((_, plate)) = self.plate.last() else {
            self.add_bed(&mut scene.lines, bounds(&self.project.pieces));
            return;
        };
        self.add_bed(&mut scene.lines, plate_bounds(plate));
        for (id, mesh, turn, offset) in &plate.overhangs {
            scene.pieces.push(DrawPiece {
                id: *id,
                mesh: mesh.clone(),
                offset: offset.as_vec3(),
                turn: turn.as_quat(),
                colors: vec![Vec3::new(1.0, 0.30, 0.24)],
                selected: false,
                seam: false,
                ghost: false,
                paint: None,
            });
        }

    }

    pub(super) fn export_panel(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        let before = self.laid();
        self.plate_card(ui, frame);
        if self.laid() != before {
            self.plate_undo[0].push(before);
            self.plate_undo[1].clear();
        }
    }

    /// How things are set to lie on the plate.
    fn laid(&self) -> Laid {
        (self.turn_best, self.keep_place, self.setup.close_gaps, self.turns.clone())
    }

    /// Undo and redo for the plate alone.
    pub(super) fn plate_step(&mut self, ctx: &egui::Context, back: bool) {
        let now = self.laid();
        let Some(laid) = self.plate_undo[!back as usize].pop() else {
            if back {
                let text = "Nothing to undo on this page. Your model and its paint are unchanged.";
                self.say(ctx, text, MUTED);
            }
            return;
        };
        self.plate_undo[back as usize].push(now);
        (self.turn_best, self.keep_place, self.setup.close_gaps, self.turns) = laid;
        self.plate_moved = true;
        self.say(ctx, if back { "Undone." } else { "Redone." }, MUTED);
    }

    fn plate_card(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        title(ui, "Will it print?");
        let key = self.plate_key();
        let fresh = self.plate.get(&key).cloned();
        let plate = fresh.clone().or(self.plate.last().map(|(_, p)| p.clone()));
        let Some(plate) = plate else {
            if self.plate.failed(&key) {
                note(ui, "The check didn't work for this model. You can still export it as it is.");
                self.keep_place = true;
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Checking the pieces…");
                });
            }
            return;
        };
        let n = plate.objects.len();
        let s = if n == 1 { "" } else { "s" };
        let b = self.bed;
        note(ui, format!("{n} object{s} for a {:.0} × {:.0} × {:.0} mm printer.", b.x, b.y, b.z));
        for object in &plate.objects {
            thin_line(ui);
            self.object_row(ui, object);
        }
        if !plate.overhangs.is_empty() {
            note(ui, "Red shows where support is needed.");
        }
        thin_line(ui);
        let hint = "Lays each object on the side that needs the least support";
        let mut best = self.turn_best && !self.keep_place;
        if tick(ui, &mut best, "Turn for the least support", hint) {
            (self.turn_best, self.keep_place) = (best, false);
            self.turns.clear();
            self.plate_moved = true;
        }
        let hint = "Leaves every piece where it was in the model, instead of on the plate";
        if tick(ui, &mut self.keep_place, "Keep the assembled position", hint) {
            self.plate_moved = true;
        }
        // Numbers that aren't used, before the last one that is.
        let used = colors_in(&self.project.pieces);
        if used.iter().any(|n| self.project.number(*n) as usize > used.len()) {
            let n = used.len();
            let hint = "The slicer then only needs as many filaments as there are colors. Load them \
                        in the order they have here";
            tick(ui, &mut self.setup.close_gaps, &format!("Number the {n} colors from 1 to {n}"), hint);
        }
        ui.add_space(4.0);
        let ready = self.busy.is_none() && fresh.is_some();
        let ctx = ui.ctx().clone();
        if main_button(ui, "Save as one 3MF", ready).clicked() {
            self.export(&ctx, frame, false);
        }
        self.slicer_row(ui, ready);
        ui.horizontal(|ui| {
            if button(ui, "Separate STL files", ready).clicked() {
                self.export(&ctx, frame, true);
            }
            if button(ui, "Save project", self.busy.is_none())
                .on_hover_text("Keeps everything, to go on later (Ctrl+S)")
                .clicked()
            {
                self.save_project(&ctx, frame, false);
            }
        });
    }

    /// Opens the pieces in a slicer without saving them by hand first.
    fn slicer_row(&mut self, ui: &mut egui::Ui, ready: bool) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            match self.slicers.first().cloned() {
                Some(slicer) => {
                    let r = button(ui, &format!("Open in {}", slicer.name), ready);
                    if r.on_hover_text("Hands the pieces over, with their colors").clicked() {
                        self.hand_over(&ctx, slicer);
                    }
                }
                None => {
                    if button(ui, "Open in a slicer…", ready).clicked()
                        && let Some(slicer) = pick_slicer()
                    {
                        self.slicers.insert(0, slicer.clone());
                        self.hand_over(&ctx, slicer);
                    }
                    return;
                }
            }
            let menu = ui.menu_button("Other…", |ui| {
                for i in 1..self.slicers.len() {
                    if ui.button(&self.slicers[i].name).clicked() {
                        let slicer = self.slicers.remove(i);
                        self.slicers.insert(0, slicer);
                        ui.close();
                        break;
                    }
                }
                if ui.button("Choose a program…").clicked() {
                    ui.close();
                    if let Some(slicer) = pick_slicer() {
                        self.slicers.retain(|s| s.path != slicer.path);
                        self.slicers.insert(0, slicer);
                    }
                }
            });
            menu.response.on_hover_text("Use another program");
        });
    }

    fn hand_over(&mut self, ctx: &egui::Context, slicer: Slicer) {
        let title = self.project.title.clone();
        let key = self.plate_key();
        let ready = self.plate.get(&key).cloned();
        let (pieces, ways) = (self.project.pieces.clone(), self.ways.clone());
        let (filaments, close) = (self.project.filaments.clone(), self.setup.close_gaps);
        let order = self.project.ordered();
        self.start_sure(ctx, "Opening the slicer…", move || {
            let plate = ready.unwrap_or_else(|| Arc::new(make_plate(pieces, &key, &ways)));
            let path = slicer::handover(&title)?;
            files::write_3mf_as(&path, &plate.parts, &filaments, &order, close)?;
            slicer.open(&path)?;
            // The file is only passed on, so the work still counts as unsaved.
            let message = format!("Opened the pieces in {}.", slicer.name);
            Ok(Done::Saved { message, version: None, path: None })
        });
    }

    fn object_row(&mut self, ui: &mut egui::Ui, object: &Object) {
        let r = &object.report;
        let mut bad = Vec::new();
        let mut warn = Vec::new();
        match r.fit {
            BedFit::Fits => {}
            BedFit::FitsTurned => warn.push("Fits only when it is turned.".to_owned()),
            BedFit::TooBig => bad.push("Too big for the printer. Slice it again.".to_owned()),
        }
        if !r.closed {
            bad.push("Has holes in its surface.".to_owned());
        }
        if r.crumbs > 0 {
            let s = if r.crumbs == 1 { "bit" } else { "bits" };
            warn.push(format!("Has {} loose {s} too small to print.", r.crumbs));
        }
        if r.support > 20.0 {
            warn.push(format!("Needs support under {:.1} cm².", r.support / 100.0));
        }
        if r.contact < 12.0 {
            warn.push("Stands on very little. Print it with a brim.".to_owned());
        }
        if r.thin > 15.0 {
            warn.push(format!("Has walls thinner than {:.1} mm.", NOZZLE * 2.0));
        }
        let (which, color) = match (bad.is_empty(), warn.is_empty()) {
            (false, _) => (Icon::Warn, BAD),
            (_, false) => (Icon::Warn, ACCENT),
            _ => (Icon::Check, GOOD),
        };
        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), egui::Sense::hover());
            icon(ui.painter(), which, rect, color);
            let turns = object.ways > 1;
            let width = ui.available_width() - if turns { 46.0 } else { 0.0 };
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 3.0;
                let name = egui::RichText::new(&object.name).font(strong(15.0)).color(TEXT);
                ui.add(egui::Label::new(name).truncate());
                let s = r.size;
                note(ui, format!("{:.0} × {:.0} × {:.0} mm", s.x, s.y, s.z));
                for text in bad {
                    ui.add(egui::Label::new(egui::RichText::new(text).size(13.5).color(BAD)).wrap());
                }
                for text in warn {
                    note(ui, text);
                }
            });
            if turns {
                let r = icon_button(ui, Icon::Turn, "Another way up", self.busy.is_none());
                spot(ui, &format!("turn {}", object.name), &r);
                if r.clicked() {
                    match self.turns.iter_mut().find(|t| t.0 == object.mark) {
                        Some(turn) => turn.1 = (turn.1 + 1) % object.ways,
                        None => self.turns.push((object.mark, 1)),
                    }
                }
            }
        });
    }

    fn export(&mut self, ctx: &egui::Context, frame: &eframe::Frame, stl: bool) {
        let title = files::safe_name(&self.project.title);
        let dialog = self.save_dialog().set_parent(frame);
        let picked = if stl {
            dialog.set_title("Choose where to put the folder of STL files").pick_folder()
        } else {
            dialog
                .add_filter("3MF model", &["3mf"])
                .set_file_name(format!("{title} pieces.3mf"))
                .save_file()
        };
        if let Some(path) = picked {
            self.export_to(ctx, path, stl);
        }
    }

    /// `path` is a 3MF file, or for STLs the folder that gets a new subfolder.
    pub(super) fn export_to(&mut self, ctx: &egui::Context, path: PathBuf, stl: bool) {
        let title = self.project.title.clone();
        // The whole model with its paint and steps isn't in there, so a project
        // or a painted model has yet to be saved.
        let enough = self.path.is_none() && !self.project.pieces.iter().any(Piece::painted);
        let version = enough.then_some(self.project.version);
        let key = self.plate_key();
        let ready = self.plate.get(&key).cloned();
        let (pieces, ways) = (self.project.pieces.clone(), self.ways.clone());
        let (filaments, close) = (self.project.filaments.clone(), self.setup.close_gaps);
        let order = self.project.ordered();
        self.start_sure(ctx, "Saving…", move || {
            let plate = ready.unwrap_or_else(|| Arc::new(make_plate(pieces, &key, &ways)));
            let place = if stl {
                files::export_stls(&path, &title, &plate.parts)?
            } else {
                files::write_3mf_as(&path, &plate.parts, &filaments, &order, close)?;
                path
            };
            let n = plate.parts.len();
            let s = if n == 1 { "" } else { "s" };
            let message = format!("Saved {n} piece{s} to {}", place.display());
            Ok(Done::Saved { message, version, path: None })
        });
    }

    /// Saves a small print for finding the gap that suits a printer.
    pub(super) fn save_fit_test(&mut self, ctx: &egui::Context) {
        let s = &self.setup;
        let j = &s.joint;
        let fit = if s.tool == Tool::Around && s.recessed && !s.keyed {
            Fit::Recess { depth: s.recess.depth, slope: s.recess.slope }
        } else {
            Fit::Peg { diameter: j.diameter, depth: j.depth }
        };
        let picked = rfd::FileDialog::new()
            .add_filter("3MF model", &["3mf"])
            .set_file_name("fit test.3mf")
            .save_file();
        let Some(path) = picked else { return };
        let width = self.bed.x;
        self.start_sure(ctx, "Making the fit test…", move || {
            let gaps = [0.05, 0.1, 0.15, 0.2, 0.3];
            let made = coupon::fit_test(&fit, &gaps)?;
            let part = |(name, solid)| Part::new(name, Mesh::from_solid(&solid));
            let mut parts: Vec<Part> = made.into_iter().map(part).collect();
            files::lay_out(&mut parts, width, APART);
            files::write_3mf(&path, &parts, &[])?;
            let message = "Saved the fit test. Its sockets have 1 to 5 dots, for gaps of 0.05, \
                           0.1, 0.15, 0.2 and 0.3 mm. Use the smallest that goes together."
                .into();
            Ok(Done::Saved { message, version: None, path: None })
        });
    }

    // ------------------------------------------------------------ projects

    /// Starts next to the open project. New ones go to the program's own folder
    /// for them, if it was installed; else Windows knows the last place.
    fn save_dialog(&self) -> rfd::FileDialog {
        let near = self.path.as_ref().and_then(|p| p.parent()).filter(|f| f.is_dir());
        let folder = near.map(PathBuf::from).or_else(seamcutter::setup::projects);
        let dialog = rfd::FileDialog::new();
        folder.iter().fold(dialog, |dialog, folder| dialog.set_directory(folder))
    }

    pub(super) fn save_project(&mut self, ctx: &egui::Context, frame: &eframe::Frame, ask: bool) {
        if self.project.pieces.is_empty() || self.busy.is_some() {
            return;
        }
        if self.paint.changed {
            self.leave_painter(ctx, After::Save(ask));
            return;
        }
        let known = self.path.clone().filter(|_| !ask);
        let path = known.or_else(|| {
            self.save_dialog()
                .set_parent(frame)
                .add_filter("SeamCutter project", &[project::EXTENSION])
                .set_file_name(format!(
                    "{}.{}",
                    files::safe_name(&self.project.title),
                    project::EXTENSION
                ))
                .save_file()
        });
        if let Some(path) = path {
            self.save_to(ctx, path);
        }
    }

    pub(super) fn save_to(&mut self, ctx: &egui::Context, path: PathBuf) {
        let (project, setup) = match &self.editing {
            Some(e) => e.back.clone(),
            None => (self.project.clone(), self.setup.clone()),
        };
        self.start_sure(ctx, "Saving…", move || {
            let version = Some(project.version);
            store(&path, project, setup, None)?;
            let message = format!("Saved the project to {}", path.display());
            Ok(Done::Saved { message, version, path: Some(path) })
        });
    }

    /// For scripted runs: tells about the state in words.
    #[cfg(debug_assertions)]
    pub(super) fn print_state(&self) {
        println!("section {:?}, filaments {:?}, order {:?}", self.section, self.project.filaments, self.project.order);
        println!("panel {:?}, steps {:?}", self.panel, self.project.steps.iter().map(|s| &s.label).collect::<Vec<_>>());
        for p in &self.project.pieces {
            println!(
                "  {} | group {:?} | {:.3} mm3 | colors {:?} | visible {} dowel {}",
                p.name, p.group.as_ref().map(|g| &g.name), p.body.solid().volume(), p.filaments(), p.visible, p.dowel
            );
        }
        println!("  toast {:?}, warnings {:?}, unsaved {}", self.toast.as_ref().map(|t| &t.text), self.warnings, self.unsaved());
        let l = self.setup.lasso();
        println!("  lasso {:?} knots, keys {}, undo {}", l.map(|l| l.knots.len()), self.setup.keys.len(), self.undo.len());
    }
}

fn pick_slicer() -> Option<Slicer> {
    let dialog = rfd::FileDialog::new().set_title("Choose your slicing program");
    dialog.add_filter("Programs", &["exe"]).pick_file().map(Slicer::at)
}

fn plate_bounds(plate: &Plate) -> Option<(DVec3, DVec3)> {
    let all = plate.parts.iter().map(|p| p.mesh.bounds());
    all.reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
}

#[derive(Serialize, Deserialize)]
struct SavedPiece {
    mark: u64,
    base: String,
    name: String,
    /// Which of the file's meshes it is.
    mesh: usize,
    color: usize,
    visible: bool,
    dowel: bool,
    group: Option<Group>,
    settings: Settings,
}

#[derive(Serialize, Deserialize)]
struct SavedStep {
    uid: u64,
    label: String,
    action: Action,
    setup: Setup,
    before: Vec<SavedPiece>,
}

#[derive(Serialize, Deserialize)]
struct SavedProject {
    title: String,
    filaments: Vec<[u8; 3]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    order: Vec<u8>,
    pieces: Vec<SavedPiece>,
    steps: Vec<SavedStep>,
    setup: Setup,
    /// Only in backups.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    extra: Option<Extra>,
}

/// Writes a project, or with `extra` a backup of one.
pub(super) fn store(
    path: &Path,
    project: Project,
    setup: Setup,
    extra: Option<Extra>,
) -> Result<(), String> {
    // Most pieces are the same in several steps, so each shape is kept once.
    let (mut places, mut meshes) = (HashMap::new(), Vec::new());
    let mut list = |pieces: &[Piece]| -> Vec<SavedPiece> {
        let mut save = |p: &Piece| SavedPiece {
            mark: p.mark,
            base: p.base.clone(),
            name: p.name.clone(),
            mesh: *places.entry(p.id).or_insert_with(|| {
                meshes.push(p.body.mesh());
                meshes.len() - 1
            }),
            color: p.color,
            visible: p.visible,
            dowel: p.dowel,
            group: p.group.clone(),
            settings: p.settings.clone(),
        };
        pieces.iter().map(&mut save).collect()
    };
    let steps = project.steps.iter().map(|s| SavedStep {
        uid: s.uid,
        label: s.label.clone(),
        action: s.action.clone(),
        setup: s.setup.clone(),
        before: list(&s.before),
    });
    let steps = steps.collect();
    let pieces = list(&project.pieces);
    let mut picture = None;
    let mut title = project.title;
    if extra.is_none() {
        let shapes: Vec<_> = pieces.iter().map(|p| &*meshes[p.mesh]).collect();
        picture = png(&portrait(&pieces, &shapes, &project.filaments));
        title = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    }
    let (filaments, order) = (project.filaments, project.order);
    let saved = SavedProject { title, filaments, order, pieces, steps, setup, extra };
    let state = serde_json::to_value(&saved).map_err(|e| format!("Couldn't save: {e}"))?;
    let meshes: Vec<_> = meshes.iter().map(|m| &**m).collect();
    project::write(path, &state, &meshes, picture.as_deref())
}

/// What the screen with all projects shows of one.
pub(super) struct Glance {
    pub pieces: usize,
    pub filaments: Vec<[u8; 3]>,
    /// Red, green, blue and alpha of `shot::SIZE`.
    pub picture: Vec<u8>,
}

/// Looks into a project without opening it. Those without a picture get one,
/// which is kept in the file `kept` as that takes a while.
pub(super) fn glance(path: &Path, kept: Option<&Path>) -> Result<Glance, String> {
    let damaged = || "This project is damaged.".to_owned();
    let (state, picture) = project::peek(path)?;
    let saved: SavedProject = serde_json::from_value(state).map_err(|_| damaged())?;
    let ready = picture.or_else(|| std::fs::read(kept?).ok()).and_then(|data| pixels(&data));
    let picture = match ready {
        Some(picture) => picture,
        None => {
            let used: Vec<usize> = shown(&saved.pieces).map(|p| p.mesh).collect();
            let (_, meshes) = project::read_some(path, |_, i| used.contains(&i))?;
            if saved.pieces.iter().any(|p| p.mesh >= meshes.len()) {
                return Err(damaged());
            }
            let shapes: Vec<_> = saved.pieces.iter().map(|p| &meshes[p.mesh]).collect();
            let picture = portrait(&saved.pieces, &shapes, &saved.filaments);
            if let Some((kept, data)) = kept.zip(png(&picture)) {
                let _ = std::fs::write(kept, data);
            }
            picture
        }
    };
    let pieces = saved.pieces.iter().filter(|p| !p.dowel).count();
    let order = ordered(&saved.order, saved.filaments.len().min(255) as u8);
    let filaments = order.iter().map(|n| saved.filaments[*n as usize - 1]).collect();
    Ok(Glance { pieces, filaments, picture })
}

/// The pieces to show in a picture: those that aren't hidden, unless all are.
fn shown(pieces: &[SavedPiece]) -> impl Iterator<Item = &SavedPiece> {
    let any = pieces.iter().any(|p| p.visible && !p.dowel);
    pieces.iter().filter(move |p| !any || (p.visible && !p.dowel))
}

/// `shapes` are the meshes of the pieces.
fn portrait(pieces: &[SavedPiece], shapes: &[&Mesh], filaments: &[[u8; 3]]) -> Vec<u8> {
    let project = Project { filaments: filaments.to_vec(), ..Default::default() };
    let colored = !filaments.is_empty() || shapes.iter().any(|m| m.paint.iter().any(|p| *p != 0));
    let byte = |c: [f32; 3]| c.map(|c| (c * 255.0) as u8);
    let list: Vec<_> = shown(pieces)
        .map(|piece| {
            let index = pieces.iter().position(|p| std::ptr::eq(p, piece)).unwrap();
            let mesh = shapes[index];
            let own = filament_of(&piece.settings);
            let plain = byte(PALETTE[piece.color % PALETTE.len()]);
            let project = &project;
            (mesh, move |t: usize| match mesh.paint.get(t) {
                _ if !colored => plain,
                None | Some(0) => byte(project.filament_color(own)),
                Some(n) => byte(project.filament_color(*n)),
            })
        })
        .collect();
    shot::portrait(&list)
}

fn png(picture: &[u8]) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    let [wide, high] = shot::SIZE.map(|n| n as u32);
    let kind = image::ExtendedColorType::Rgba8;
    image::write_buffer_with_format(&mut out, picture, wide, high, kind, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn pixels(data: &[u8]) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(data), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    let [wide, high] = shot::SIZE.map(|n| n as u32);
    (limits.max_image_width, limits.max_image_height) = (Some(wide), Some(high));
    reader.limits(limits);
    let image = reader.decode().ok()?;
    (image.width() == wide && image.height() == high).then(|| image.into_rgba8().into_raw())
}

pub(super) fn resume(path: &Path) -> Result<Done, String> {
    let (project, setup, _) = read_back(path)?;
    Ok(Done::Resumed { project, setup, path: path.to_owned() })
}

/// Reads what `store` wrote.
pub(super) fn read_back(path: &Path) -> Result<(Project, Setup, Extra), String> {
    let damaged = || format!("{} is damaged and can't be opened.", path.display());
    let (state, meshes) = project::read(path)?;
    let saved: SavedProject = serde_json::from_value(state).map_err(|_| damaged())?;
    // Solids are made side by side, each shape only once.
    // Those of earlier steps stay packed until they are needed.
    let shown: Vec<usize> = saved.pieces.iter().map(|p| p.mesh).collect();
    let shapes: Vec<Result<Piece, String>> = std::thread::scope(|s| {
        let make = |(i, mesh): (usize, Mesh)| {
            let shown = shown.contains(&i);
            let work = move || {
                let closed = || mesh.neighbours().iter().flatten().all(|n| *n != usize::MAX);
                if !shown && closed() {
                    let body = Body::packed(mesh);
                    let mesh = body.mesh();
                    return Ok(Piece::of(String::new(), String::new(), body, &mesh, 0));
                }
                // Without the repairs for foreign files, which could change it.
                let solid = Manifold::from_mesh_gl64(&mesh.to_gl());
                if solid.status() != Error::NoError {
                    return Err("One of the shapes in the project is damaged.".to_owned());
                }
                Ok(Piece::new(String::new(), String::new(), solid, 0))
            };
            std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work).unwrap()
        };
        let jobs: Vec<_> = meshes.into_iter().enumerate().map(make).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| Err(damaged()))).collect()
    });
    let shapes = shapes.into_iter().collect::<Result<Vec<_>, _>>()?;
    let list = |saved: Vec<SavedPiece>| -> Result<Vec<Piece>, String> {
        let load = |s: SavedPiece| {
            if let Some(g) = &s.group {
                skip_ids(g.id);
            }
            let shape = shapes.get(s.mesh).ok_or_else(damaged)?.clone();
            Ok(Piece {
                mark: s.mark,
                base: s.base,
                name: s.name,
                color: s.color,
                visible: s.visible,
                dowel: s.dowel,
                group: s.group,
                settings: s.settings,
                ..shape
            })
        };
        saved.into_iter().map(load).collect()
    };
    let mut steps = Vec::new();
    for s in saved.steps {
        let before = Arc::new(list(s.before)?);
        steps.push(Step { uid: s.uid, label: s.label, action: s.action, setup: s.setup, before });
    }
    let pieces = list(saved.pieces)?;
    if pieces.is_empty() {
        return Err(damaged());
    }
    let project = Project {
        title: saved.title,
        pieces,
        filaments: saved.filaments,
        order: saved.order,
        steps,
        version: next_id(),
    };
    Ok((project, saved.setup, saved.extra.unwrap_or_default()))
}
