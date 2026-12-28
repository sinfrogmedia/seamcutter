//! Choosing by color instead of by part: which colors go to which side of the
//! seam, and which come off as an object of their own.

use super::look::*;
use super::*;
use eframe::egui::Sense;

impl App {
    /// The colors of the object with a tick for each.
    fn color_list(&mut self, ui: &mut egui::Ui, used: &[u8], sides: bool) {
        self.picked.retain(|n| used.contains(n));
        let names = self.side_names();
        for &n in used {
            let name = self.project.filament_name(n);
            let color = to_color32(self.project.filament_color(n));
            let mut on = self.picked.contains(&n);
            let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &name));
            spot(ui, &format!("color {n}"), &r);
            if r.hovered() || on {
                ui.painter().rect_filled(rect, 8.0, if on { CHOSEN } else { RAISED });
            }
            let mut inner = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect.shrink2(vec2(8.0, 0.0)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            let mut changed = inner.checkbox(&mut on, "").changed();
            let (spot, _) = inner.allocate_exact_size(egui::Vec2::splat(16.0), Sense::hover());
            dot(inner.painter(), spot.center(), 8.0, color);
            inner.add(egui::Label::new(name).selectable(false));
            if sides {
                let text = match self.setup.side_of(n) {
                    None => "cut",
                    Some(true) => names[0],
                    Some(false) => names[1],
                };
                let layout = egui::Layout::right_to_left(egui::Align::Center);
                inner.with_layout(layout, |ui| {
                    let color = if text == "cut" { MUTED } else { ACCENT };
                    ui.add(egui::Label::new(egui::RichText::new(text).color(color)).selectable(false));
                });
            }
            if r.clicked() {
                on = !on;
                changed = true;
            }
            if changed {
                self.picked.retain(|p| *p != n);
                if on {
                    self.picked.push(n);
                }
            }
        }
    }

    /// Which colors stay whole when the seam is cut, within the seam's card.
    pub(super) fn color_sides(&mut self, ui: &mut egui::Ui) {
        let used = colors_in(&self.object());
        self.color_list(ui, &used, true);
        let some = !self.picked.is_empty();
        note(ui, if some { "Send the ticked colors to:" } else { "Tick colors, then choose where they go." });
        let [above, below] = self.side_names();
        ui.horizontal(|ui| {
            for (side, name) in [(Some(true), above), (Some(false), below), (None, "cut")] {
                let name = name[..1].to_uppercase() + &name[1..];
                if button(ui, &name, some).clicked() {
                    self.setup.sides.retain(|s| !self.picked.contains(&s.0));
                    if let Some(above) = side {
                        self.setup.sides.extend(self.picked.iter().map(|n| (*n, above)));
                    }
                    self.picked.clear();
                }
            }
        });
        if used.iter().any(|n| self.setup.side_of(*n).is_some()) {
            self.room_row(ui);
        }
        self.depth_row(ui);
    }

    fn depth_row(&mut self, ui: &mut egui::Ui) {
        let hint = "How far each color goes into the model. Walls thinner than twice this are \
                    shared between the colors on their two sides";
        let r = Row { name: "Paint depth", hint, unit: " mm", range: 0.4..=10.0 };
        row(ui, r, &mut self.setup.paint_depth);
    }

    /// The card for taking colors apart without a seam.
    pub(super) fn colors_panel(&mut self, ui: &mut egui::Ui) {
        title(ui, "Separate by color");
        let set = self.object();
        let used = colors_in(&set);
        if set.is_empty() {
            note(ui, "Pick a piece at the bottom first.");
            return;
        }
        if used.len() < 2 {
            note(ui, "This piece has only one color. Pick another one at the bottom.");
        } else {
            note(ui, "Tick the colors that should come off as an object of their own.");
            self.color_list(ui, &used, false);
            self.depth_row(ui);
            let idle = self.busy.is_none();
            let ready = !self.picked.is_empty() && self.picked.len() < used.len() && idle;
            let ctx = ui.ctx().clone();
            if main_button(ui, "Take off ticked colors", ready).clicked() {
                let picked = std::mem::take(&mut self.picked);
                let rest = used.iter().copied().filter(|n| !picked.contains(n)).collect();
                let short = |n: &u8| {
                    let name = self.project.filament_name(*n);
                    name.split(" (").next().unwrap_or_default().to_owned()
                };
                let name = picked.iter().map(short).collect::<Vec<_>>().join(" + ");
                let groups = vec![(name, picked), ("rest".to_owned(), rest)];
                self.act(&ctx, "Separating colors…", Action::SeparateColors(groups));
            }
            let can = idle && set.iter().any(Piece::painted);
            let split = button(ui, "Make one piece of each color", can);
            if split
                .on_hover_text("They stay one object, so a slicer keeps them in place")
                .on_disabled_hover_text("Each color is a piece of its own already")
                .clicked()
            {
                self.act(&ctx, "Splitting by color…", Action::SplitColors);
            }
        }
        thin_line(ui);
        let hint = "Off: every piece gets a color of its own";
        tick(ui, &mut self.true_colors, "Show filament colors", hint);
    }
}
