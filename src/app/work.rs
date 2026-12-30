//! Work off the window's thread, so that the app never freezes.

use super::paint::After;
use super::piece::{Piece, Project, Setup};
use eframe::egui;
use seamcutter::stop::Job;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

/// What a job came to.
pub(super) enum Done {
    Loaded { title: String, pieces: Vec<Piece>, notes: Vec<String>, filaments: Vec<[u8; 3]> },
    /// Something has to be chosen before it opens.
    Asks(Box<super::import::Import>),
    /// A saved project.
    Resumed { project: Project, setup: Setup, path: std::path::PathBuf },
    /// Work that was never saved, from the backup in `file`.
    Recovered {
        project: Project,
        setup: Setup,
        home: Option<std::path::PathBuf>,
        file: std::path::PathBuf,
        warnings: Vec<String>,
    },
    Changed { project: Project, message: String, warnings: Vec<String>, whole: bool, select: Option<u64> },
    /// Written to a file. `version` is the state that is safe now.
    Saved { message: String, version: Option<u64>, path: Option<std::path::PathBuf> },
    /// Shapes are unpacked, so this can go on.
    Awake(Wake),
    Failed(String),
    /// By the user.
    Stopped,
}

/// The job that everything waits for.
pub(super) struct Busy {
    pub label: String,
    pub job: Arc<Job>,
    pub since: std::time::Instant,
    /// Files aren't left half written.
    pub can_stop: bool,
}

impl Done {
    /// The pieces that will be shown.
    pub fn pieces(&self) -> &[Piece] {
        match self {
            Done::Loaded { pieces, .. } => pieces,
            Done::Resumed { project, .. }
            | Done::Recovered { project, .. }
            | Done::Changed { project, .. } => &project.pieces,
            _ => &[],
        }
    }
}

/// What waits for shapes to be unpacked.
#[derive(Clone, Copy)]
pub(super) enum Wake {
    /// Undo, or else redo.
    Step(bool),
    Edit(usize),
    Leave(After),
}

/// Geometry code recurses deeply on large models, so give it a roomy stack.
pub(super) fn spawn(work: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(work)
        .expect("Windows refused to start a background task");
}

/// Something worked out in the background from `K`, one at a time. While a new
/// one is on its way the last one stays.
pub(super) struct Latest<K, V> {
    running: Option<K>,
    value: Option<(K, Option<Arc<V>>)>,
    answers: (Sender<Option<V>>, Receiver<Option<V>>),
}

impl<K: PartialEq + Clone, V: Send + Sync + 'static> Latest<K, V> {
    pub fn new() -> Self {
        Self { running: None, value: None, answers: channel() }
    }

    pub fn receive(&mut self) {
        while let Ok(value) = self.answers.1.try_recv() {
            if let Some(key) = self.running.take() {
                self.value = Some((key, value.map(Arc::new)));
            }
        }
    }

    /// Starts on `key`, unless it is known already or something else is still
    /// being worked out. Asked every frame, so it gets its turn.
    pub fn ask(&mut self, ctx: &egui::Context, key: &K, work: impl FnOnce() -> V + Send + 'static) {
        if self.running.is_some() || self.value.as_ref().is_some_and(|(k, _)| k == key) {
            return;
        }
        self.running = Some(key.clone());
        let (sender, ctx) = (self.answers.0.clone(), ctx.clone());
        spawn(move || {
            let value = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).ok();
            let _ = sender.send(value);
            ctx.request_repaint();
        });
    }

    /// The answer for exactly this.
    pub fn get(&self, key: &K) -> Option<&Arc<V>> {
        self.value.as_ref().filter(|(k, _)| k == key)?.1.as_ref()
    }

    /// The last answer, which may be for something slightly different.
    pub fn last(&self) -> Option<(&K, &Arc<V>)> {
        self.value.as_ref().and_then(|(k, v)| Some((k, v.as_ref()?)))
    }

    /// It was tried and didn't work.
    pub fn failed(&self, key: &K) -> bool {
        self.value.as_ref().is_some_and(|(k, v)| k == key && v.is_none())
    }

    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    pub fn forget(&mut self) {
        self.value = None;
    }

    /// Forgets the answer unless it is for something that is still wanted.
    pub fn keep(&mut self, wanted: impl Fn(&K) -> bool) {
        if self.value.as_ref().is_some_and(|(k, _)| !wanted(k)) {
            self.value = None;
        }
    }

    /// The last answer, to be used up.
    pub fn take(&mut self) -> Option<V> {
        self.value.take().and_then(|(_, v)| Arc::into_inner(v?))
    }
}
