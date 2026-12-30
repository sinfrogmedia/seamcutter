//! The list of all keys and mouse moves, opened with F1. The guide and the
//! cheat sheet in `docs` have the same list, which a test makes sure of.

use super::look::*;
use super::*;
use eframe::egui::{Key, Modifiers, RichText, StrokeKind, Stroke};

const GUIDE: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/docs/GUIDE.md");

/// What to press or do, and what happens then.
type Entry = (&'static str, &'static str);

pub(super) const LIST: [(&str, &[Entry]); 4] = [
    (
        "Anywhere",
        &[
            ("F1 or ?", "Show this list"),
            ("Ctrl+O", "Open a model or project"),
            ("Ctrl+S", "Save the project"),
            ("Ctrl+Shift+S", "Save it under another name"),
            ("Ctrl+E", "Check and export the pieces"),
            ("Ctrl+Z", "Undo"),
            ("Ctrl+Y or Ctrl+Shift+Z", "Redo"),
        ],
    ),
    (
        "Looking around",
        &[
            ("Drag", "Turn the view"),
            ("Right-drag", "Turn it while you paint or draw"),
            ("Middle-drag or Shift+drag", "Move the view"),
            ("Scroll", "Zoom to the pointer"),
            ("Home", "Show the whole model"),
            ("Click the cube", "Look from that side"),
            ("Drag the cube", "Turn the view"),
        ],
    ),
    (
        "Seam Painter",
        &[
            ("B", "Brush"),
            ("F", "Fill"),
            ("O", "Outline"),
            ("E", "Eraser"),
            ("S", "Smooth"),
            ("P", "Pick a color from the model"),
            ("1 to 9", "Choose a color"),
            ("[ and ]", "Smaller or larger brush or fill"),
            ("Ctrl+scroll", "The same, over the model"),
            ("L", "Protect the chosen color"),
            ("Right-click a color", "Protect that color"),
            ("Drag a color", "Change the order"),
            ("Enter", "Close the outline and fill it"),
            ("Backspace", "Take back its last point"),
            ("Esc", "Start the outline over"),
        ],
    ),
    (
        "Seam Cutter",
        &[
            ("Double-click the model", "Flat: put the seam there"),
            ("Ctrl+click", "Colors: add or leave out an area"),
            ("Enter", "Draw and Points: finish the line"),
            ("Double-click", "Draw: finish the line"),
            ("Esc", "Draw: start over"),
            ("Drag a point", "Move it"),
            ("Click the line", "Add a point"),
            ("Right-click a point", "Take it out"),
            ("Shift, dragging an arrow", "Change a size in finer steps"),
            ("Double-click a piece", "Rename it"),
        ],
    ),
];

/// Keys as they look on a keyboard, with the words between them left plain.
fn keys(ui: &mut egui::Ui, text: &str) {
    ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
    for (i, part) in text.split(" or ").enumerate() {
        if i > 0 {
            ui.label(RichText::new("or").color(MUTED).size(13.0));
        }
        let line = ui.painter().layout_no_wrap(part.to_owned(), strong(12.5), TEXT);
        let (rect, _) = ui.allocate_exact_size(line.size() + vec2(14.0, 7.0), egui::Sense::hover());
        ui.painter().rect(rect, 6.0, RAISED, Stroke::new(1.0, EDGE), StrokeKind::Inside);
        ui.painter().galley(rect.center() - line.size() / 2.0, line, TEXT);
    }
}

fn group(ui: &mut egui::Ui, (name, list): (&str, &[Entry])) {
    const KEYS: f32 = 190.0;
    ui.label(RichText::new(name).font(strong(16.0)).color(ACCENT));
    for (press, does) in list {
        ui.horizontal_top(|ui| {
            let room = vec2(KEYS, 24.0);
            let wrap = egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true);
            ui.allocate_ui_with_layout(room, wrap, |ui| {
                ui.set_width(KEYS);
                keys(ui, press);
            });
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.add_space(3.0);
                ui.add(egui::Label::new(RichText::new(*does).color(TEXT).size(14.0)).wrap());
            });
        });
    }
    ui.add_space(12.0);
}

impl App {
    /// Opens and closes the list by its keys. While it is open, no other keys
    /// do anything. Returns whether it is.
    pub(super) fn help_keys(&mut self, ctx: &egui::Context) -> bool {
        let typing = ctx.egui_wants_keyboard_input();
        let asked = ctx.input_mut(|i| {
            let mut press = |with, key| i.consume_key(with, key);
            press(Modifiers::NONE, Key::F1)
                || !typing && press(Modifiers::NONE, Key::Questionmark)
        });
        if self.help {
            // Or it would start a line over that is being drawn.
            let away = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            self.help = !(asked || away);
            return true;
        }
        self.help = asked;
        self.help
    }

    pub(super) fn help_window(&mut self, ctx: &egui::Context) {
        if !self.help {
            return;
        }
        let room = ctx.content_rect().size() - vec2(80.0, 170.0);
        let columns = if room.x >= 1230.0 { 3 } else if room.x >= 830.0 { 2 } else { 1 };
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("help")).show(ctx, |ui| {
            ui.set_width([420.0, 820.0, 1220.0][columns - 1]);
            title(ui, "Keys and mouse");
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(room.y.max(150.0)).show(ui, |ui| {
                ui.columns(columns, |ui| {
                    for (i, part) in LIST.into_iter().enumerate() {
                        group(&mut ui[[0, 0, 1, 2][i] % columns], part);
                    }
                });
            });
            ui.horizontal(|ui| {
                close = button(ui, "Close", true).clicked();
                if button(ui, "Open the full guide", true).clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(GUIDE));
                }
            });
        });
        if close || modal.should_close() {
            self.help = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_and_the_cheat_sheet_have_every_key() {
        let guide = include_str!("../../docs/GUIDE.md");
        let sheet = include_str!("../../docs/cheat-sheet.html");
        for (name, list) in LIST {
            assert!(guide.contains(&format!("### {name}")) && sheet.contains(&format!("<h2>{name}</h2>")), "{name}");
            for (press, does) in list {
                assert!(guide.contains(&format!("| {press} | {does} |")), "guide: {press}, {does}");
                assert!(sheet.contains(&format!("<td>{press}</td><td>{does}</td>")), "sheet: {press}, {does}");
            }
        }
    }
}
