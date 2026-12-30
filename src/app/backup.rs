//! Saving unsaved work by itself every few minutes, apart from the user's own
//! files, and offering it again if the app closed before it was saved.

use super::look::*;
use super::piece::{Action, Step};
use super::work::Done;
use super::*;
use seamcutter::painter::Op;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const EVERY: Duration = Duration::from_secs(5 * 60);
/// How many projects that were never saved are kept.
const MOST: usize = 5;

/// What a backup has besides the project.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Extra {
    /// Where the project itself is saved.
    pub home: Option<PathBuf>,
    /// Paint that isn't on the pieces yet, and the step that it is for, which
    /// may be one after the last.
    pub paint: Option<(usize, Vec<Op>)>,
}

/// Tells one state of the work from another: the project and its paint.
type State = (u64, u64);

struct Lost {
    path: PathBuf,
    title: String,
    when: SystemTime,
}

pub(super) struct Backup {
    folder: Option<PathBuf>,
    /// Tells the files of this window from those of others.
    session: String,
    /// Goes up with every project that is opened.
    turn: u32,
    /// Nobody else can open this file while the app runs, however it ends.
    lock: Option<File>,
    every: Duration,
    due: Instant,
    /// What is in the file, and since when.
    written: Option<(State, Instant)>,
    /// What is being written, and for which project.
    running: Option<(u32, State)>,
    answers: (Sender<Result<(), String>>, Receiver<Result<(), String>>),
    /// Problems are only told once.
    failed: bool,
    /// The file that the current project was brought back from.
    from: Option<PathBuf>,
    lost: Vec<Lost>,
    news: Receiver<Vec<Lost>>,
}

impl Backup {
    pub fn new(ctx: &egui::Context) -> Self {
        let folder = eframe::storage_dir(crate::storage_name()).map(|f| f.join("autosave"));
        let folder = folder.filter(|f| std::fs::create_dir_all(f).is_ok());
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        let session = format!("{now}_{}", std::process::id());
        let lock = folder.as_ref().and_then(|f| hold(&f.join(format!("{session}.lock")), true).ok());
        let (sender, news) = channel();
        if let Some(folder) = folder.clone() {
            let ctx = ctx.clone();
            spawn(move || {
                let _ = sender.send(leftovers(&folder));
                ctx.request_repaint();
            });
        }
        let every = seconds().unwrap_or(EVERY);
        Self {
            folder,
            session,
            turn: 0,
            lock,
            every,
            due: Instant::now() + every,
            written: None,
            running: None,
            answers: channel(),
            failed: false,
            from: None,
            lost: vec![],
            news,
        }
    }

    fn file(&self) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join(format!("{}-{}.{}", self.session, self.turn, project::EXTENSION)))
    }

    /// Another project was opened. The file of an unsaved one stays.
    pub fn new_project(&mut self) {
        self.turn += 1;
        (self.written, self.from) = (None, None);
        self.due = Instant::now() + self.every;
    }

    /// Whether there is something to choose from.
    pub fn asks(&self) -> bool {
        !self.lost.is_empty()
    }

    /// How long ago the work was saved this way, in words.
    pub fn ago(&self) -> Option<String> {
        let minutes = self.written?.1.elapsed().as_secs() / 60;
        Some(match minutes {
            0 => "less than a minute ago".into(),
            1 => "a minute ago".into(),
            n => format!("{n} minutes ago"),
        })
    }

    /// The work is safe elsewhere.
    fn drop_files(&mut self) {
        if self.written.take().is_some()
            && let Some(file) = self.file()
        {
            let _ = std::fs::remove_file(file);
        }
        if let Some(file) = self.from.take() {
            let _ = std::fs::remove_file(file);
        }
    }

    /// The app closes as it should.
    pub fn end(&mut self) {
        if self.lock.take().is_some()
            && let Some(folder) = &self.folder
        {
            let _ = std::fs::remove_file(folder.join(format!("{}.lock", self.session)));
        }
    }
}

/// For testing: other times between two backups.
fn seconds() -> Option<Duration> {
    let text = std::env::var("SEAMCUTTER_AUTOSAVE").ok().filter(|_| cfg!(debug_assertions))?;
    text.parse().ok().map(Duration::from_secs)
}

/// Opens a file so that nobody else can.
fn hold(path: &Path, create: bool) -> std::io::Result<File> {
    std::fs::OpenOptions::new().read(true).write(true).create(create).truncate(false).share_mode(0).open(path)
}

/// Backups of windows that are gone, the latest first. Also tidies up.
fn leftovers(folder: &Path) -> Vec<Lost> {
    let mut found = Vec::new();
    for entry in folder.read_dir().into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let session = name.split(['-', '.']).next().unwrap_or_default();
        let lock = folder.join(format!("{session}.lock"));
        let gone = match hold(&lock, false) {
            Ok(_) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        };
        if !gone {
            continue;
        }
        if path.extension().is_some_and(|e| e == project::EXTENSION) {
            // One that can't be read is of no use to anyone.
            let title = project::peek(&path).ok().map(|(state, _)| state);
            let title = title.and_then(|s| Some(s["title"].as_str()?.to_owned()));
            let when = entry.metadata().and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
            found.push(Lost { path, title: title.unwrap_or_else(|| "Untitled".into()), when });
        } else if name.ends_with(".part") || name.ends_with(".lock") {
            let _ = std::fs::remove_file(path);
        }
    }
    found.sort_by_key(|l| std::cmp::Reverse(l.when));
    for old in found.split_off(found.len().min(MOST)) {
        let _ = std::fs::remove_file(old.path);
    }
    found
}

/// Reads a backup, and does what was painted since the last step.
fn recover(path: PathBuf) -> Result<Done, String> {
    let (mut project, setup, extra) = export::read_back(&path)?;
    let mut warnings = vec![];
    if let Some((index, ops)) = extra.paint {
        let looks = project.pieces.clone();
        let mut later = project.steps.split_off(index.min(project.steps.len()));
        let mut pieces = later.first().map_or(looks.clone(), |s| s.before.to_vec());
        match later.first_mut() {
            // All of its paint was taken off again.
            Some(_) if ops.is_empty() => drop(later.remove(0)),
            Some(step) => step.action = Action::Paint(ops),
            None if ops.is_empty() => {}
            None => later.push(Step {
                uid: next_step(&project),
                label: describe(&Action::Paint(vec![]), &setup),
                action: Action::Paint(ops),
                setup: setup.clone(),
                before: Arc::new(pieces.clone()),
            }),
        }
        let help = Help { names: project.filament_names(), known: None, painted: None };
        let done;
        (pieces, done, warnings, _) = steps::replay(pieces, &later, &help);
        project.steps.extend(done);
        keep_looks(&mut pieces, &looks);
        project.pieces = pieces;
    }
    Ok(Done::Recovered { project, setup, home: extra.home, file: path, warnings })
}

impl App {
    /// Saves unsaved work once it is time, without anyone having to wait.
    pub(super) fn keep_backup(&mut self, ctx: &egui::Context) {
        if let Ok(lost) = self.backup.news.try_recv() {
            self.backup.lost = lost;
        }
        if let Ok(answer) = self.backup.answers.1.try_recv()
            && let Some((turn, state)) = self.backup.running.take()
            && turn == self.backup.turn
        {
            match answer {
                Ok(()) => {
                    self.backup.written = Some((state, Instant::now()));
                    self.backup.failed = false;
                    // This one is newer.
                    if let Some(old) = self.backup.from.take() {
                        let _ = std::fs::remove_file(old);
                    }
                    if self.toast.is_none() && self.busy.is_none() {
                        self.say(ctx, "Autosaved.", MUTED);
                    }
                }
                Err(why) if !self.backup.failed => {
                    self.backup.failed = true;
                    self.say(ctx, format!("Autosave didn't work. {why}"), BAD);
                }
                Err(_) => {}
            }
        }
        let now = Instant::now();
        if !self.unsaved() {
            if self.backup.running.is_none() {
                self.backup.drop_files();
            }
            self.backup.due = now + self.backup.every;
            return;
        }
        let version = self.editing.as_ref().map_or(&self.project, |e| &e.back.0).version;
        let state = (version, if self.paint.changed { self.paint.edits } else { 0 });
        if self.backup.written.is_some_and(|w| w.0 == state) {
            self.backup.due = now + self.backup.every;
            return;
        }
        if now < self.backup.due {
            ctx.request_repaint_after(self.backup.due - now);
            return;
        }
        let working = self.busy.is_some() || ctx.input(|i| i.pointer.any_down());
        if working || self.backup.running.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
            return;
        }
        let Some(file) = self.backup.file() else { return };
        let (project, setup) = match &self.editing {
            Some(e) => e.back.clone(),
            None => (self.project.clone(), self.setup.clone()),
        };
        let extra = Extra { home: self.path.clone(), paint: self.loose_paint(&project) };
        self.backup.running = Some((self.backup.turn, state));
        self.backup.due = now + self.backup.every;
        let (sender, ctx) = (self.backup.answers.0.clone(), ctx.clone());
        spawn(move || {
            let work = || export::store(&file, project, setup, Some(extra));
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let _ = sender.send(done.unwrap_or_else(|_| Err("The project is too complex.".into())));
            ctx.request_repaint();
        });
    }

    /// Paint that isn't on the pieces of `project` yet.
    fn loose_paint(&self, project: &Project) -> Option<(usize, Vec<Op>)> {
        let ops = self.paint.loose()?;
        let uid = self.editing.as_ref().map(|e| e.uid).or(self.paint.kept_in());
        let index = project.steps.iter().position(|s| Some(s.uid) == uid);
        // More paint only goes into a step if that is the last one.
        let index = index.filter(|i| self.editing.is_some() || i + 1 == project.steps.len());
        Some((index.unwrap_or(project.steps.len()), ops))
    }

    /// Asks what to do with work that was never saved.
    pub(super) fn lost_window(&mut self, ctx: &egui::Context) {
        if !self.backup.asks() || self.busy.is_some() || self.confirm_close || self.import.is_some() {
            return;
        }
        let (mut open, mut remove, mut later) = (None, None, false);
        let modal = egui::Modal::new(egui::Id::unique("lost work")).show(ctx, |ui| {
            ui.set_width(400.0);
            title(ui, "Bring back unsaved work?");
            note(ui, "SeamCutter closed before this was saved. Your own project files are as you left them.");
            for (i, lost) in self.backup.lost.iter().enumerate() {
                thin_line(ui);
                ui.add(egui::Label::new(egui::RichText::new(&lost.title).font(strong(15.0)).color(TEXT)).truncate());
                note(ui, format!("Autosaved {}", shelf::ago(lost.when)));
                ui.horizontal(|ui| {
                    if button(ui, "Bring it back", true).clicked() {
                        open = Some(i);
                    }
                    if button(ui, "Delete it", true).clicked() {
                        remove = Some(i);
                    }
                });
            }
            thin_line(ui);
            later = button(ui, "Ask me next time", true).clicked();
        });
        if let Some(i) = remove {
            let _ = std::fs::remove_file(self.backup.lost.remove(i).path);
        } else if let Some(i) = open {
            let path = self.backup.lost.remove(i).path;
            // The others are asked about again next time.
            self.backup.lost.clear();
            self.start_sure(ctx, "Bringing it back…", move || recover(path));
        } else if later || modal.should_close() {
            self.backup.lost.clear();
        }
    }

    /// Shows what was brought back.
    pub(super) fn recovered(
        &mut self,
        ctx: &egui::Context,
        (project, setup): (Project, Setup),
        home: Option<PathBuf>,
        file: PathBuf,
        warnings: Vec<String>,
    ) {
        self.say(ctx, format!("Brought back {}. Save it to keep it.", project.title), GOOD);
        self.setup = setup;
        let painted = project.pieces.iter().any(Piece::painted);
        self.setup.by_color = painted;
        self.setup.everything |= painted;
        self.path = home.filter(|p| p.is_file());
        self.fresh(project);
        self.warnings = warnings;
        // No state has this number, so it counts as unsaved.
        self.saved = 0;
        self.backup.from = Some(file);
    }
}
