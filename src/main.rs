// Without this, Windows opens a console window beside the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
#[cfg(debug_assertions)]
mod autopilot;
mod view;
mod walls;

use eframe::egui;

/// The window's title, and what the settings are kept under.
const NAME: &str = if cfg!(feature = "staging") { "SeamCutter Staging" } else { "SeamCutter" };

/// Scripted runs keep their own settings, apart from the user's.
fn storage_name() -> &'static str {
    if cfg!(debug_assertions) { "SeamCutter test" } else { NAME }
}

/// The logo, 256 pixels wide and high.
const LOGO: &[u8] = include_bytes!("../assets/logo.png");

fn main() -> eframe::Result {
    #[cfg_attr(not(debug_assertions), allow(unused_mut))]
    let mut window = egui::ViewportBuilder::default()
        .with_title(NAME)
        .with_icon(eframe::icon_data::from_png_bytes(LOGO).unwrap_or_default())
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([900.0, 600.0])
        .with_drag_and_drop(true);
    // For testing: SEAMCUTTER_POS="x y" picks where the window opens.
    #[cfg(debug_assertions)]
    if let Ok(text) = std::env::var("SEAMCUTTER_POS") {
        let n: Vec<f32> = text.split(' ').filter_map(|w| w.parse().ok()).collect();
        if let [x, y] = n[..] {
            window = window.with_position([x, y]);
        }
    }
    // Recording: SEAMCUTTER_SIZE="w h" gives a bare window of exactly that size.
    #[cfg(debug_assertions)]
    if let Ok(text) = std::env::var("SEAMCUTTER_SIZE") {
        let n: Vec<f32> = text.split(' ').filter_map(|w| w.parse().ok()).collect();
        if let [w, h] = n[..] {
            window = window
                .with_inner_size([w, h])
                .with_decorations(std::env::var_os("SEAMCUTTER_LIVE").is_some());
        }
    }
    let options = eframe::NativeOptions {
        viewport: window,
        depth_buffer: 24,
        multisampling: 4,
        persist_window: !(cfg!(debug_assertions) && std::env::var_os("SEAMCUTTER_SIZE").is_some()),
        ..Default::default()
    };
    // A file dropped on the program's icon arrives as the first argument.
    let file = std::env::args_os().nth(1).map(Into::into);
    eframe::run_native(
        storage_name(),
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc, file)?))),
    )
}
