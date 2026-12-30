//! The screen that shows the projects there are, to choose one from.

use super::export::{Glance, glance};
use super::look::*;
use super::*;
use eframe::egui::{ColorImage, Popup, PopupCloseBehavior, Rect, RichText, Sense, Stroke, StrokeKind};
use eframe::egui::{TextureHandle, TextureOptions, pos2};
use seamcutter::shot;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::time::{Duration, SystemTime};

/// The most folders that are looked through.
const FOLDERS: usize = 30;
/// Cards are at least this wide, and share what is left of a row.
const CARD_WIDTH: f32 = 230.0;
const GAP: f32 = 14.0;

/// What a project file is known by. Saving it again makes it another one.
#[derive(Clone, PartialEq, Hash)]
struct Print {
    path: PathBuf,
    when: SystemTime,
    size: u64,
}

struct Entry {
    print: Print,
    /// Nothing until it was looked at.
    glance: Option<Result<Glance, String>>,
    picture: Option<TextureHandle>,
}

enum Found {
    /// All files, newest first.
    Files(Vec<Print>),
    Glance(Print, Result<Glance, String>),
    End,
}

#[derive(Default)]
pub(super) struct Shelf {
    /// Whether the screen shows.
    pub open: bool,
    /// Where to look for projects.
    pub folders: Vec<PathBuf>,
    list: Vec<Entry>,
    /// Something is still on its way.
    news: Option<Receiver<Found>>,
    /// The files are known, though maybe not yet what is in them.
    known: bool,
    search: String,
}

/// The switch at the top.
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Projects,
    /// None of those to choose from.
    Export,
    In(Section),
}

impl Shelf {
    pub fn new(folders: Vec<PathBuf>) -> Self {
        Self { folders, ..Default::default() }
    }

    #[cfg(debug_assertions)]
    pub fn busy(&self) -> bool {
        self.news.is_some()
    }

    /// Looks in the folder of this file from now on.
    pub fn learn(&mut self, file: &Path) {
        if let Some(folder) = file.parent().filter(|f| f.is_dir()) {
            self.add(folder.to_owned());
        }
    }

    fn add(&mut self, folder: PathBuf) {
        // Either slash may be used, so the parts are what is compared.
        self.folders.retain(|f| *f != folder);
        self.folders.insert(0, folder);
        self.folders.truncate(FOLDERS);
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        self.open = true;
        self.search.clear();
        self.look(ctx);
    }

    pub fn close(&mut self) {
        self.open = false;
        // This also stops the search, after the file it is at.
        self.news = None;
    }

    /// Finds the projects, and then what is in each, one after the other: large
    /// ones take a lot of memory for a moment.
    fn look(&mut self, ctx: &egui::Context) {
        let (sender, news) = channel();
        self.news = Some(news);
        let (folders, ctx) = (self.folders.clone(), ctx.clone());
        let seen: Vec<_> =
            self.list.iter().filter(|e| e.glance.is_some()).map(|e| e.print.clone()).collect();
        spawn(move || {
            let send = |found| {
                let sent = sender.send(found).is_ok();
                ctx.request_repaint();
                sent
            };
            let files = files(&folders);
            if !send(Found::Files(files.clone())) {
                return;
            }
            let store = pictures();
            for print in files.iter().filter(|p| !seen.contains(p)) {
                let look = || {
                    let kept = store.as_ref().map(|s| s.join(kept_name(print)));
                    glance(&print.path, kept.as_deref())
                };
                let look = std::panic::catch_unwind(std::panic::AssertUnwindSafe(look));
                let look = look.unwrap_or_else(|_| Err("This project can't be read.".into()));
                if !send(Found::Glance(print.clone(), look)) {
                    return;
                }
            }
            if let Some(store) = store {
                forget_old(&store, &files);
            }
            send(Found::End);
        });
    }

    pub fn receive(&mut self) {
        let Some(news) = &self.news else { return };
        let mut end = false;
        for found in news.try_iter() {
            match found {
                Found::Files(files) => {
                    let mut old = std::mem::take(&mut self.list);
                    let entry = |print: Print| match old.iter().position(|e| e.print == print) {
                        Some(i) => old.swap_remove(i),
                        None => Entry { print, glance: None, picture: None },
                    };
                    self.list = files.into_iter().map(entry).collect();
                    self.known = true;
                }
                Found::Glance(print, glance) => {
                    if let Some(entry) = self.list.iter_mut().find(|e| e.print == print) {
                        entry.glance = Some(glance);
                    }
                }
                Found::End => end = true,
            }
        }
        if end {
            self.news = None;
        }
    }
}

/// The projects in these folders, the one saved last first.
fn files(folders: &[PathBuf]) -> Vec<Print> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for entry in folders.iter().filter_map(|f| f.read_dir().ok()).flatten().flatten() {
        let path = entry.path();
        let fits = path.extension().is_some_and(|e| e.eq_ignore_ascii_case(project::EXTENSION));
        let Some(info) = entry.metadata().ok().filter(|m| fits && m.is_file()) else { continue };
        let Ok(when) = info.modified() else { continue };
        if seen.insert(path.to_string_lossy().to_lowercase().replace('/', "\\")) {
            out.push(Print { path, when, size: info.len() });
        }
    }
    out.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| a.path.cmp(&b.path)));
    out
}

/// Where pictures are kept of projects that were saved without one.
fn pictures() -> Option<PathBuf> {
    let folder = eframe::storage_dir(crate::storage_name())?.join("pictures");
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

fn kept_name(print: &Print) -> String {
    let mut hasher = DefaultHasher::new();
    print.hash(&mut hasher);
    format!("{:016x}.png", hasher.finish())
}

/// Takes away the pictures of projects that are gone or were saved again.
fn forget_old(store: &Path, files: &[Print]) {
    let names: HashSet<String> = files.iter().map(kept_name).collect();
    for file in store.read_dir().into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let ours = name.len() == 20 && name.ends_with(".png");
        if ours && !names.contains(&name) {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

pub(super) fn ago(when: SystemTime) -> String {
    let minutes = when.elapsed().unwrap_or(Duration::ZERO).as_secs() / 60;
    let say = |n: u64, what: &str| format!("{n} {what}{} ago", if n == 1 { "" } else { "s" });
    match minutes {
        0 => "just now".into(),
        1..60 => say(minutes, "minute"),
        60..1440 => say(minutes / 60, "hour"),
        1440..10_080 => say(minutes / 1440, "day"),
        10_080..43_200 => say(minutes / 10_080, "week"),
        43_200..525_600 => say(minutes / 43_200, "month"),
        _ => say(minutes / 525_600, "year"),
    }
}

fn show_in_folder(path: &Path) {
    use std::os::windows::process::CommandExt;
    let path = path.to_string_lossy().replace('/', "\\");
    // Explorer wants the quotes around the path only.
    let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{path}\"")).spawn();
}

enum Pick {
    Open,
    Folder,
}

impl Entry {
    fn name(&self) -> String {
        self.print.path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
    }

    fn card(&mut self, ui: &mut egui::Ui, width: f32, current: bool, idle: bool) -> Option<Pick> {
        let name = self.name();
        let picture = vec2(width, width * shot::SIZE[1] as f32 / shot::SIZE[0] as f32);
        let sense = if idle { Sense::click() } else { Sense::hover() };
        let (rect, r) = ui.allocate_exact_size(picture + vec2(0.0, 62.0), sense);
        if !ui.is_rect_visible(rect) {
            return None;
        }
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, idle, &name));
        spot(ui, &format!("project {name}"), &r);
        let lit = idle && (r.hovered() || r.has_focus());
        let edge = if current || lit { ACCENT } else { EDGE };
        let fill = if lit { RAISED } else { CARD };
        ui.painter().rect(rect, 12.0, fill, Stroke::new(1.5, edge), StrokeKind::Inside);

        let top = Rect::from_min_size(rect.min, picture).shrink(8.0);
        match &self.glance {
            None => egui::Spinner::new().paint_at(ui, Rect::from_center_size(top.center(), vec2(24.0, 24.0))),
            Some(Err(_)) => {
                let at = Rect::from_center_size(top.center(), vec2(28.0, 28.0));
                icon(ui.painter(), Icon::Warn, at, MUTED);
            }
            Some(Ok(glance)) => {
                let texture = self.picture.get_or_insert_with(|| {
                    let image = ColorImage::from_rgba_unmultiplied(shot::SIZE, &glance.picture);
                    ui.ctx().load_texture(&name, image, TextureOptions::LINEAR)
                });
                let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                ui.painter().image(texture.id(), top, all, Color32::WHITE);
                for (i, [red, green, blue]) in glance.filaments.iter().take(8).enumerate() {
                    let at = top.left_bottom() + vec2(8.0 + 13.0 * i as f32, -6.0);
                    let color = Color32::from_rgb(*red, *green, *blue);
                    ui.painter().circle(at, 6.0, color, Stroke::new(1.0, MUTED));
                }
            }
        }

        let about = match &self.glance {
            _ if current => "Open now".to_owned(),
            Some(Err(_)) => "Can't be read".to_owned(),
            Some(Ok(g)) if g.pieces != 1 => format!("{} pieces · {}", g.pieces, ago(self.print.when)),
            _ => ago(self.print.when),
        };
        let more = Rect::from_min_size(rect.right_bottom() + vec2(-42.0, -49.0), vec2(36.0, 36.0));
        let text = Rect::from_min_max(pos2(rect.left() + 12.0, top.bottom() + 8.0), more.left_bottom());
        let line = |ui: &mut egui::Ui, y: f32, text_: RichText| {
            let at = Rect::from_min_size(pos2(text.left(), y), vec2(text.width(), 20.0));
            let layout = egui::Layout::left_to_right(egui::Align::Center);
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(at).layout(layout));
            ui.add(egui::Label::new(text_).truncate().selectable(false).sense(Sense::empty()));
        };
        line(ui, text.top() + 4.0, RichText::new(&name).font(strong(15.0)).color(TEXT));
        let color = if current { ACCENT } else { MUTED };
        line(ui, text.top() + 25.0, RichText::new(about).size(13.0).color(color));

        let mut picked = None;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(more));
        let dots = icon_button(&mut child, Icon::More, "More", true);
        spot(ui, &format!("more {name}"), &dots);
        let mut menu = |ui: &mut egui::Ui| {
            ui.set_width(170.0);
            for (name, pick, on) in
                [("Open project", Pick::Open, idle), ("Show in folder", Pick::Folder, true)]
            {
                let button = egui::Button::new((name, egui::Atom::grow()));
                let r = ui.add_enabled(on, button.min_size(vec2(170.0, 32.0)));
                spot(ui, name, &r);
                if r.clicked() {
                    picked = Some(pick);
                }
            }
        };
        Popup::menu(&dots).show(&mut menu);
        Popup::context_menu(&r).show(&mut menu);
        let hint = match &self.glance {
            Some(Err(why)) => format!("{why}\n{}", self.print.path.display()),
            _ => self.print.path.to_string_lossy().into_owned(),
        };
        if r.on_hover_text(hint).clicked() {
            picked = Some(Pick::Open);
        }
        picked
    }
}

impl App {
    /// Projects, the painter and the cutter, to switch between.
    pub(super) fn sections(&mut self, ctx: &egui::Context, whole: Rect) {
        let shelf = self.shelf.open;
        let (pivot, at) = if shelf || whole.width() > NARROW {
            (Align2::CENTER_TOP, pos2(whole.center().x, whole.top() + MARGIN))
        } else {
            (Align2::LEFT_TOP, pos2(whole.left() + MARGIN, whole.top() + 70.0))
        };
        let now = if shelf { Tab::Projects } else { Tab::In(self.section) };
        let export = !self.shelf.open && self.section == Section::Cut && self.panel == Panel::Export;
        let now = if export && !self.project.pieces.is_empty() { Tab::Export } else { now };
        let mut tab = now;
        card(ctx, "sections", pivot, at, vec2(5.0, 4.0), |ui| {
            ui.set_width(360.0);
            let idle = self.busy.is_none();
            ui.add_enabled_ui(idle, |ui| {
                let list = [
                    (Tab::Projects, "Projects", "Your saved projects"),
                    (Tab::In(Section::Paint), "Seam Painter", "Give the model its colors"),
                    (Tab::In(Section::Cut), "Seam Cutter", "Cut the model into pieces"),
                ];
                choices(ui, &mut tab, &list);
            });
        });
        match tab {
            _ if tab == now => {}
            Tab::Export => {}
            Tab::In(Section::Cut) if now == Tab::Export => {
                self.show_panel(Panel::Slice(self.setup.tool));
            }
            Tab::Projects => self.shelf.show(ctx),
            Tab::In(section) => {
                self.shelf.close();
                if section != self.section {
                    self.go_to(ctx, section);
                }
            }
        }
    }

    pub(super) fn shelf_screen(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        let ctx = ui.ctx().clone();
        let whole = ui.max_rect();
        ui.painter().rect_filled(whole, 0.0, BACK);
        let wide = (whole.width() - 2.0 * 32.0).min(1500.0);
        let top = whole.top() + 84.0;
        let area = Rect::from_min_max(
            pos2(whole.center().x - wide / 2.0, top),
            pos2(whole.center().x + wide / 2.0, whole.bottom()),
        );
        let brand = Rect::from_min_size(pos2(area.left(), whole.top() + MARGIN), vec2(170.0, 40.0));
        banner(&mut ui.new_child(egui::UiBuilder::new().max_rect(brand)), &self.logo, 40.0);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(area));
        let ui = &mut ui;
        let idle = self.busy.is_none();
        let mut search = false;
        ui.horizontal(|ui| {
            title(ui, "Your projects");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if button(ui, "Open a file", idle).on_hover_text("A model or a project (Ctrl+O)").clicked() {
                    self.pick_file(&ctx, frame);
                }
                let folders = button(ui, "Folders", true);
                Popup::menu(&folders)
                    .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| search = self.folders_menu(ui, frame));
                let field = egui::TextEdit::singleline(&mut self.shelf.search).hint_text("Search");
                let r = ui.add(field.desired_width(200.0).margin(egui::Margin::symmetric(8, 7)));
                spot(ui, "search", &r);
            });
        });
        if search {
            self.shelf.look(&ctx);
        }
        ui.add_space(10.0);

        let words = self.shelf.search.to_lowercase();
        let fits = |e: &Entry| words.split_whitespace().all(|w| e.name().to_lowercase().contains(w));
        let shown: Vec<usize> =
            (0..self.shelf.list.len()).filter(|i| fits(&self.shelf.list[*i])).collect();
        if shown.is_empty() {
            match (self.shelf.known, self.shelf.list.is_empty()) {
                (false, _) => drop(ui.spinner()),
                (_, false) => note(ui, "No project has that name."),
                _ => note(
                    ui,
                    "No projects yet. Open a model and save it with Ctrl+S, and it shows up here. \
                     If you have some already, add their folder under Folders.",
                ),
            }
            return;
        }
        let here = self.path.clone().filter(|_| !self.project.pieces.is_empty());
        let mut picked = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            // The scroll bar lies over the edge.
            let room = ui.available_width() - 12.0;
            let columns = ((room + GAP) / (CARD_WIDTH + GAP)).floor().max(1.0);
            let width = ((room + GAP) / columns - GAP).min(340.0);
            ui.spacing_mut().item_spacing = vec2(GAP, GAP);
            for row in shown.chunks(columns as usize) {
                ui.horizontal(|ui| {
                    for i in row {
                        let entry = &mut self.shelf.list[*i];
                        let current = here.as_ref() == Some(&entry.print.path);
                        if let Some(pick) = entry.card(ui, width, current, idle) {
                            picked = Some((pick, entry.print.path.clone(), current));
                        }
                    }
                });
            }
            ui.add_space(20.0);
        });
        match picked {
            // Opening it again would lose what was done since.
            Some((Pick::Open, _, true)) => self.shelf.close(),
            Some((Pick::Open, path, false)) => self.open_or_ask(&ctx, path),
            Some((Pick::Folder, path, _)) => show_in_folder(&path),
            None => {}
        }
    }

    /// The folders that are looked through. Returns whether they changed.
    fn folders_menu(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) -> bool {
        ui.set_width(380.0);
        note(ui, "Projects in these folders show here. Folders you save to are added by themselves.");
        let mut gone = None;
        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            for (i, folder) in self.shelf.folders.iter().enumerate() {
                ui.horizontal(|ui| {
                    if icon_button(ui, Icon::Close, "Don't look here", true).clicked() {
                        gone = Some(i);
                    }
                    let name = folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy();
                    ui.add(egui::Label::new(name).truncate()).on_hover_text(folder.to_string_lossy());
                });
            }
        });
        let mut changed = false;
        if let Some(i) = gone {
            self.shelf.folders.remove(i);
            changed = true;
        }
        if button(ui, "Add a folder…", true).clicked() {
            if let Some(folder) = rfd::FileDialog::new().set_parent(frame).pick_folder() {
                self.shelf.add(folder);
                changed = true;
            }
        }
        changed
    }
}
