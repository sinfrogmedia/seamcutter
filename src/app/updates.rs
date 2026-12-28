//! The version and updates, at the right of the status bar.

use super::look::{ACCENT, ON_ACCENT};
use super::*;
use eframe::egui::RichText;
use seamcutter::update::{self, Release, Source};

const VERSION: &str = env!("CARGO_PKG_VERSION");

enum State {
    Idle,
    Checking,
    Found(Release),
    Installing(Release),
    /// Takes effect at the next start.
    Installed(String),
    Said(String, Color32),
}

enum Answer {
    Checked(Result<Option<Release>, String>),
    Installed(Result<(), String>),
}

pub(super) struct Updates {
    state: State,
    /// Look for a new version at every start.
    pub(super) at_start: bool,
    /// The user asked, and wants to hear about it when there is nothing new.
    asked: bool,
    answers: (Sender<Answer>, Receiver<Answer>),
}

impl Updates {
    pub(super) fn new(ctx: &egui::Context, at_start: bool) -> Self {
        let mut out = Self { state: State::Idle, at_start, asked: false, answers: channel() };
        if !cfg!(any(debug_assertions, feature = "staging")) {
            if let Ok(program) = std::env::current_exe() {
                update::tidy(&program);
            }
            if at_start {
                out.check(ctx, false);
            }
        }
        out
    }

    fn run(&self, ctx: &egui::Context, work: impl FnOnce() -> Answer + Send + 'static) {
        let (send, ctx) = (self.answers.0.clone(), ctx.clone());
        spawn(move || {
            let _ = send.send(work());
            ctx.request_repaint();
        });
    }

    fn check(&mut self, ctx: &egui::Context, asked: bool) {
        self.asked = asked;
        self.state = State::Checking;
        self.run(ctx, || Answer::Checked(update::newer(&Source::github(), VERSION)));
    }

    fn install(&mut self, ctx: &egui::Context, release: Release) {
        self.state = State::Installing(release.clone());
        self.run(ctx, move || {
            let program = std::env::current_exe().map_err(|e| e.to_string());
            Answer::Installed(program.and_then(|p| update::install(&release, &p)))
        });
    }

    fn receive(&mut self) {
        while let Ok(answer) = self.answers.1.try_recv() {
            let state = std::mem::replace(&mut self.state, State::Idle);
            self.state = match (answer, state) {
                (Answer::Checked(Ok(Some(release))), _) => State::Found(release),
                (Answer::Checked(_), _) if !self.asked => State::Idle,
                (Answer::Checked(Ok(None)), _) => {
                    State::Said("This is the newest version.".into(), GOOD)
                }
                (Answer::Installed(Ok(())), State::Installing(r)) => State::Installed(r.version),
                (Answer::Checked(Err(e)) | Answer::Installed(Err(e)), _) => State::Said(e, BAD),
                (Answer::Installed(Ok(())), state) => state,
            };
        }
    }

    /// Laid out from right to left.
    pub(super) fn show(&mut self, ui: &mut egui::Ui) {
        self.receive();
        if cfg!(feature = "staging") {
            let text = RichText::new("Staging").color(ACCENT);
            ui.label(text).on_hover_text("A copy for trying new things. It doesn't update itself.");
            return;
        }
        let ctx = ui.ctx().clone();
        let menu = ui.menu_button(format!("v{VERSION}"), |ui| {
            let busy = matches!(self.state, State::Checking | State::Installing(_));
            let done = matches!(self.state, State::Installed(_));
            if ui.add_enabled(!busy && !done, egui::Button::new("Check for updates")).clicked() {
                self.check(&ctx, true);
                ui.close();
            }
            ui.checkbox(&mut self.at_start, "Check when SeamCutter starts");
            ui.hyperlink_to("All versions on GitHub", Source::github().page);
        });
        menu.response.on_hover_text("Version and updates");
        let mut wanted = None;
        match &self.state {
            State::Idle => {}
            State::Checking if !self.asked => {}
            State::Checking => {
                ui.label("Checking for updates…");
            }
            State::Found(release) => {
                let text = RichText::new(format!("Update to {}", release.version)).color(ON_ACCENT);
                let button = egui::Button::new(text);
                let hint = "Downloads it from GitHub. Your open work stays as it is.";
                if ui.add(button.fill(ACCENT)).on_hover_text(hint).clicked() {
                    wanted = Some(release.clone());
                }
            }
            State::Installing(release) => {
                ui.label(format!("Downloading {}…", release.version));
                ui.spinner();
            }
            State::Installed(version) => {
                let text = format!("{version} is ready. It starts the next time you open SeamCutter.");
                ui.label(RichText::new(text).color(GOOD));
            }
            State::Said(text, color) => {
                ui.label(RichText::new(text).color(*color));
            }
        }
        if let Some(release) = wanted {
            self.install(&ctx, release);
        }
    }
}
