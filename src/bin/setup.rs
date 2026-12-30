//! The window that installs SeamCutter, and removes it again: installed it is
//! `Uninstall.exe`. The files to install come at the end of the program.
//!
//! `--install folder desktop` and `--remove folder` do it without a window,
//! which is how it runs itself as an administrator. `--update folder` puts this
//! version in the place of the one that is there.
#![windows_subsystem = "windows"]

use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, vec2};
use seamcutter::setup::{self, Choice, Package, UNINSTALLER};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

const BACK: Color32 = Color32::from_rgb(27, 30, 36);
const RAISED: Color32 = Color32::from_rgb(44, 49, 58);
const MUTED: Color32 = Color32::from_rgb(169, 176, 186);
const ACCENT: Color32 = Color32::from_rgb(255, 150, 50);
const BAD: Color32 = Color32::from_rgb(244, 112, 100);
const LOGO: &[u8] = include_bytes!("../../assets/logo.png");
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn own_program() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| e.to_string())
}

fn put(choice: &Choice) -> Result<(), String> {
    let data = std::fs::read(own_program()?).map_err(|e| e.to_string())?;
    Package::read(&data)?.unpack(&choice.folder)?;
    setup::register(choice, VERSION)
}

/// Runs this program again as an administrator. That one shows what went wrong.
fn as_admin(words: &[&str]) -> Result<(), String> {
    match setup::run_as_admin(&own_program()?, words) {
        Some(0) => Ok(()),
        Some(_) => Err("It didn't work. Nothing else was changed.".into()),
        None => Err("Windows needs your OK to change this folder. Try again and choose Yes, or pick another folder.".into()),
    }
}

fn install(folder: &Path, desktop: bool) -> Result<(), String> {
    if let Some(trouble) = setup::trouble(folder) {
        return Err(trouble.into());
    }
    if setup::writable(folder) {
        return put(&Choice { folder: folder.to_owned(), desktop, everyone: false });
    }
    as_admin(&["--install", &folder.to_string_lossy(), if desktop { "1" } else { "0" }])
}

fn remove(folder: &Path) -> Result<(), String> {
    if setup::writable(folder) {
        return setup::remove(folder, false);
    }
    as_admin(&["--remove", &folder.to_string_lossy()])
}

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    // A folder that a program works in can't be removed.
    let _ = std::env::set_current_dir(std::env::temp_dir());
    let done = match words[..] {
        ["--install", folder, desktop] => {
            let folder = PathBuf::from(folder);
            match setup::trouble(&folder) {
                Some(trouble) => Err(trouble.into()),
                None => put(&Choice { folder, desktop: desktop == "1", everyone: true }),
            }
        }
        ["--remove", folder] => setup::remove(Path::new(folder), true),
        ["--update", folder] if setup::is_installed(Path::new(folder)) => {
            install(Path::new(folder), setup::on_desktop(Path::new(folder)))
        }
        _ => {
            window(None);
            return;
        }
    };
    if let Err(error) = done {
        // The one that asked for this shows its own words.
        if words[0] != "--update" {
            window(Some(error));
        }
        std::process::exit(1);
    }
}

enum State {
    Asking,
    Working(Receiver<Result<(), String>>),
    Done,
    Failed(String),
}

struct Window {
    logo: egui::TextureHandle,
    folder: String,
    desktop: bool,
    /// Taking it away instead.
    removing: bool,
    /// Only tells about an error.
    telling: bool,
    state: State,
}

fn window(error: Option<String>) {
    let program = own_program().unwrap_or_default();
    let removing = program.file_name().is_some_and(|n| n.eq_ignore_ascii_case(UNINSTALLER));
    let folder = if removing { program.parent().unwrap_or(&program).to_owned() } else { setup::usual_folder() };
    let title = if removing { "Remove SeamCutter" } else { "SeamCutter Setup" };
    let view = egui::ViewportBuilder::default()
        .with_title(title)
        .with_icon(eframe::icon_data::from_png_bytes(LOGO).unwrap_or_default())
        .with_inner_size([540.0, 430.0])
        .with_resizable(false)
        .with_maximize_button(false);
    let options = eframe::NativeOptions { viewport: view, centered: true, persist_window: false, ..Default::default() };
    let _ = eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            dress(&cc.egui_ctx);
            let picture = eframe::icon_data::from_png_bytes(LOGO)?;
            let size = [picture.width as usize, picture.height as usize];
            let picture = egui::ColorImage::from_rgba_unmultiplied(size, &picture.rgba);
            let logo = cc.egui_ctx.load_texture("logo", picture, egui::TextureOptions::LINEAR);
            Ok(Box::new(Window {
                logo,
                folder: folder.to_string_lossy().into_owned(),
                desktop: true,
                removing,
                telling: error.is_some(),
                state: error.map_or(State::Asking, State::Failed),
            }))
        }),
    );
}

fn dress(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    if let Ok(data) = std::fs::read(Path::new(&windows).join(r"Fonts\segoeui.ttf")) {
        fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(data).into());
        fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().insert(0, "segoe".into());
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        for text in [egui::TextStyle::Body, egui::TextStyle::Button] {
            style.text_styles.insert(text, egui::FontId::proportional(15.0));
        }
        style.spacing.item_spacing = vec2(10.0, 10.0);
        style.spacing.button_padding = vec2(16.0, 8.0);
        let v = &mut style.visuals;
        v.panel_fill = BACK;
        v.extreme_bg_color = Color32::from_rgb(17, 19, 23);
        v.override_text_color = Some(Color32::from_rgb(233, 235, 238));
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
            w.weak_bg_fill = RAISED;
            w.bg_fill = RAISED;
            w.corner_radius = CornerRadius::same(8);
            w.expansion = 0.0;
        }
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    });
}

fn main_button(ui: &mut egui::Ui, text: &str) -> bool {
    let text = RichText::new(text).size(17.0).strong().color(Color32::from_rgb(27, 18, 6));
    ui.add_sized([ui.available_width(), 46.0], egui::Button::new(text).fill(ACCENT)).clicked()
}

impl Window {
    fn start(&mut self, ctx: &egui::Context) {
        let (send, news) = channel();
        let (folder, desktop, removing) = (PathBuf::from(self.folder.trim()), self.desktop, self.removing);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(if removing { remove(&folder) } else { install(&folder, desktop) });
            ctx.request_repaint();
        });
        self.state = State::Working(news);
    }

    fn ask(&mut self, ui: &mut egui::Ui) {
        if self.removing {
            ui.label("This removes SeamCutter from this computer.");
            ui.label(RichText::new("Your saved projects stay where they are.").color(MUTED));
            ui.add_space(12.0);
            if main_button(ui, "Remove SeamCutter") {
                self.start(&ui.ctx().clone());
            }
            return;
        }
        ui.label("Install it here:");
        ui.horizontal(|ui| {
            let field = egui::TextEdit::singleline(&mut self.folder).margin(vec2(10.0, 8.0));
            ui.add(field.desired_width(ui.available_width() - 120.0));
            if ui.button("Browse…").clicked()
                && let Some(folder) = rfd::FileDialog::new().set_title("Choose a folder").pick_folder()
            {
                // Its own folder in there, unless that is already it.
                let own = folder.file_name().is_some_and(|n| n.eq_ignore_ascii_case("SeamCutter"));
                let folder = if own { folder } else { folder.join("SeamCutter") };
                self.folder = folder.to_string_lossy().into_owned();
            }
        });
        ui.label(RichText::new("Your projects are saved in its Projects folder, unless you pick another place.").color(MUTED).size(13.5));
        ui.checkbox(&mut self.desktop, "Put a shortcut on the desktop");
        ui.add_space(8.0);
        let trouble = setup::trouble(Path::new(self.folder.trim()));
        ui.add_enabled_ui(trouble.is_none(), |ui| {
            if main_button(ui, "Install") {
                self.start(&ui.ctx().clone());
            }
        });
        if let Some(trouble) = trouble {
            ui.label(RichText::new(trouble).color(BAD).size(13.5));
        }
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        if let State::Working(news) = &self.state
            && let Ok(done) = news.try_recv()
        {
            self.state = done.map_or_else(State::Failed, |()| State::Done);
        }
        let frame = egui::Frame::new().fill(BACK).inner_margin(28);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.image((self.logo.id(), vec2(72.0, 72.0)));
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new("SeamCutter").size(30.0).strong());
                    ui.label(RichText::new(format!("Version {VERSION}, free and open source")).color(MUTED));
                });
            });
            ui.add_space(18.0);
            let close = |ui: &egui::Ui| ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            match &self.state {
                State::Asking => self.ask(ui),
                State::Working(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(if self.removing { "Removing…" } else { "Installing…" });
                    });
                    ui.label(RichText::new("Windows may ask whether this program may make changes. Choose Yes.").color(MUTED));
                }
                State::Done if self.removing => {
                    ui.label("SeamCutter was removed.");
                    if main_button(ui, "Close") {
                        close(ui);
                    }
                }
                State::Done => {
                    ui.label("SeamCutter is installed. You find it in the start menu.");
                    ui.add_space(12.0);
                    if main_button(ui, "Open SeamCutter") {
                        let program = Path::new(self.folder.trim()).join(setup::PROGRAM);
                        let _ = std::process::Command::new(program).spawn();
                        close(ui);
                    }
                    if ui.button("Close").clicked() {
                        close(ui);
                    }
                }
                State::Failed(error) => {
                    ui.label(RichText::new(error).color(BAD));
                    ui.add_space(12.0);
                    if self.telling {
                        if main_button(ui, "Close") {
                            close(ui);
                        }
                    } else if main_button(ui, "Back") {
                        self.state = State::Asking;
                    }
                }
            }
        });
    }
}
