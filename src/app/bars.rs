//! What lies around the model: the bar at the top, the tools at the left, the
//! pieces along the bottom, and messages.

use super::look::*;
use super::stage::RAIL_WIDTH;
use super::*;
use eframe::egui::{Popup, PopupCloseBehavior, Rect, RichText, Sense, Stroke, StrokeKind, pos2};
use seamcutter::cut::BedFit;

fn file_name(path: &std::path::Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// A line in a menu, as wide as the menu.
fn menu_item(ui: &mut egui::Ui, name: &str, enabled: bool) -> egui::Response {
    let gap = egui::Atom::grow();
    let button = egui::Button::new((name, gap)).min_size(vec2(ui.available_width(), 32.0));
    let r = ui.add_enabled(enabled, button);
    spot(ui, name, &r);
    r
}

impl App {
    pub(super) fn pick_file(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let picked = rfd::FileDialog::new()
            .set_parent(frame)
            .add_filter("Models and projects", &["stl", "3mf", project::EXTENSION])
            .pick_file();
        if let Some(path) = picked {
            self.open_or_ask(ctx, path);
        }
    }

    /// The window before anything is open.
    pub(super) fn welcome(&mut self, ctx: &egui::Context, frame: &eframe::Frame, whole: Rect) {
        if self.busy.is_some() {
            return;
        }
        let at = whole.center();
        card(ctx, "welcome", Align2::CENTER_CENTER, at, vec2(32.0, 28.0), |ui| {
            ui.set_width(360.0);
            let list = [
                (Section::Paint, "Seam Painter", "Give a model its colors, then cut it"),
                (Section::Cut, "Seam Cutter", "Cut a model into pieces"),
            ];
            choices(ui, &mut self.section, &list);
            ui.add_space(6.0);
            let paint = self.section == Section::Paint;
            title(ui, if paint { "Open a model to paint" } else { "Open a model to slice" });
            note(ui, "Drop an STL or 3MF file anywhere in this window, or pick one.");
            ui.add_space(6.0);
            if main_button(ui, "Open a file", true).clicked() {
                self.pick_file(ctx, frame);
            }
            let recent: Vec<_> = self.recent.iter().filter(|p| p.exists()).cloned().collect();
            if !recent.is_empty() {
                ui.add_space(10.0);
                note(ui, "Opened before");
                for path in recent {
                    let name = egui::Button::new(file_name(&path)).truncate();
                    let size = vec2(ui.available_width(), 32.0);
                    let r = ui.add_sized(size, name).on_hover_text(path.to_string_lossy());
                    if r.clicked() {
                        self.open(ctx, path);
                    }
                }
            }
        });
        let at = pos2(whole.right() - MARGIN, whole.top() + MARGIN);
        card(ctx, "version", Align2::RIGHT_TOP, at, vec2(8.0, 5.0), |ui| self.updates.show(ui));
    }

    pub(super) fn top_bar(&mut self, ctx: &egui::Context, frame: &eframe::Frame, whole: Rect) {
        let idle = self.busy.is_none();
        card(ctx, "file bar", Align2::LEFT_TOP, corner(whole), vec2(8.0, 6.0), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let folder = icon_button(ui, Icon::Folder, "File", true);
                Popup::menu(&folder).show(|ui| self.file_menu(ui, frame));
                ui.add_space(4.0);
                let star = if self.unsaved() { " •" } else { "" };
                let name = RichText::new(format!("{}{star}", self.project.title)).font(strong(16.0));
                let width = 230.0_f32;
                ui.scope(|ui| {
                    ui.set_max_width(width);
                    let label = egui::Label::new(name.color(TEXT)).truncate().selectable(false);
                    let r = ui.add(label);
                    if !star.is_empty() {
                        r.on_hover_text("Not exported or saved yet");
                    }
                });
                ui.add_space(8.0);
                let paint = self.section == Section::Paint;
                let back = !self.undo.is_empty() || self.editing.is_some();
                let back = idle && if paint { self.paint_can(true) } else { back };
                if icon_button(ui, Icon::Undo, "Undo", back).clicked() {
                    self.step(ctx, true);
                }
                let forth = !self.redo.is_empty() && self.editing.is_none();
                let forth = idle && if paint { self.paint_can(false) } else { forth };
                if icon_button(ui, Icon::Redo, "Redo", forth).clicked() {
                    self.step(ctx, false);
                }
                let steps = self.editing.as_ref().map_or(&self.project, |e| &e.back.0).steps.len();
                let list = icon_button(ui, Icon::List, "Steps so far", steps > 0 && !paint);
                if steps > 0 && !paint {
                    let at = list.rect.right_top() + vec2(-7.0, 9.0);
                    ui.painter().circle_filled(at, 8.0, ACCENT);
                    let n = steps.to_string();
                    ui.painter().text(at, Align2::CENTER_CENTER, n, strong(11.0), ON_ACCENT);
                }
                Popup::menu(&list)
                    .layout(egui::Layout::top_down(egui::Align::Min))
                    .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| self.steps_menu(ui));
            });
        });

        let at = pos2(whole.right() - MARGIN, whole.top() + MARGIN);
        card(ctx, "export bar", Align2::RIGHT_TOP, at, vec2(6.0, 6.0), |ui| {
            ui.horizontal(|ui| {
                ui.set_height(36.0);
                self.updates.show(ui);
                self.printer_menu(ui);
                let on = self.panel == Panel::Export && self.section == Section::Cut;
                let text = RichText::new(if on { "Back to slicing" } else { "Export" });
                let (fill, ink) = if on { (RAISED, TEXT) } else { (TEXT, CARD) };
                let button = egui::Button::new(text.font(strong(15.0)).color(ink))
                    .fill(fill)
                    .min_size(vec2(96.0, 36.0));
                let r = ui.add(button);
                spot(ui, "Export", &r);
                if r.on_hover_text("Checks the pieces and saves them (Ctrl+E)").clicked() {
                    let to = if on { Panel::Slice(self.setup.tool) } else { Panel::Export };
                    self.show_panel(to);
                }
            });
        });
    }

    fn printer_menu(&mut self, ui: &mut egui::Ui) {
        let b = self.bed;
        let size = format!("Printer {:.0} × {:.0} × {:.0} mm", b.x, b.y, b.z);
        let printer = ui.add(egui::Button::new(RichText::new(size).color(MUTED)).frame(false));
        spot(ui, "printer", &printer);
        Popup::menu(&printer).layout(egui::Layout::top_down(egui::Align::Min)).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(300.0);
            note(ui, "The largest model your printer can make");
            for (name, value) in [
                ("Width", &mut self.bed.x),
                ("Depth", &mut self.bed.y),
                ("Height", &mut self.bed.z),
            ] {
                let range = 50.0..=600.0;
                row(ui, Row { name, hint: "", unit: " mm", range }, value);
            }
        });
    }

    fn file_menu(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        let ctx = ui.ctx().clone();
        let idle = self.busy.is_none();
        ui.set_min_width(220.0);
        let item = |ui: &mut egui::Ui, name: &str, keys: &str| {
            let button = egui::Button::new(name).shortcut_text(keys).frame(false);
            let r = ui.add_enabled(idle, button.min_size(vec2(220.0, 32.0)));
            spot(ui, name, &r);
            r.clicked()
        };
        if item(ui, "Open…", "Ctrl+O") {
            self.pick_file(&ctx, frame);
        }
        if item(ui, "Save project", "Ctrl+S") {
            self.save_project(&ctx, frame, false);
        }
        if item(ui, "Save project as…", "Ctrl+Shift+S") {
            self.save_project(&ctx, frame, true);
        }
        if item(ui, "Export pieces", "Ctrl+E") {
            self.show_panel(Panel::Export);
        }
        let recent: Vec<_> = self.recent.iter().filter(|p| p.exists()).take(5).cloned().collect();
        if !recent.is_empty() {
            ui.separator();
            for path in recent {
                if item(ui, &file_name(&path), "") {
                    self.open_or_ask(&ctx, path);
                }
            }
        }
    }

    /// Everything done so far, to change or take out.
    fn steps_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_width(330.0);
        title(ui, "Steps so far");
        note(ui, "Change an earlier one, and the later ones are done again.");
        let editing = self.editing.as_ref().map(|e| e.uid);
        let project = self.editing.as_ref().map_or(&self.project, |e| &e.back.0);
        let list: Vec<_> = project.steps.iter().map(|s| (s.uid, s.label.clone())).collect();
        let idle = self.busy.is_none();
        let (mut change, mut remove) = (None, None);
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for (i, (uid, label)) in list.iter().enumerate() {
                ui.horizontal(|ui| {
                    let color = if editing == Some(*uid) { ACCENT } else { TEXT };
                    let text = RichText::new(format!("{}  {label}", i + 1)).color(color);
                    let left = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(vec2(186.0, 32.0), left, |ui| {
                        ui.set_min_width(186.0);
                        ui.add(egui::Label::new(text).truncate());
                    });
                    let r = ui.add_enabled(idle, egui::Button::new("Change"));
                    spot(ui, &format!("change {}", i + 1), &r);
                    if r.clicked() {
                        change = Some(i);
                    }
                    let r = icon_button(ui, Icon::Close, "Take it out", idle);
                    spot(ui, &format!("remove {}", i + 1), &r);
                    if r.clicked() {
                        remove = Some(i);
                    }
                });
            }
        });
        if let Some(i) = change {
            self.edit_step(&ui.ctx().clone(), i);
            ui.close();
        }
        if let Some(i) = remove {
            self.remove_step(&ui.ctx().clone(), i);
            ui.close();
        }
    }

    pub(super) fn rail(&mut self, ctx: &egui::Context, whole: Rect) {
        let (at, tall) = rail_place(whole);
        let mut wanted = None;
        card(ctx, "tools", Align2::LEFT_CENTER, at, vec2(8.0, 8.0), |ui| {
            ui.set_width(RAIL_WIDTH - 16.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            for (panel, icon, name, hint) in [
                (Panel::Slice(Tool::Flat), Icon::Flat, "Flat", "Slice straight through"),
                (Panel::Slice(Tool::Draw), Icon::Draw, "Draw", "Draw a line and slice along it"),
                (
                    Panel::Slice(Tool::Around),
                    Icon::Around,
                    "Around",
                    "Slice along the edge of a color, or around a limb",
                ),
                (
                    Panel::Slice(Tool::Plug),
                    Icon::Plug,
                    "Plug-in",
                    "Take out an eye, a badge or a hat as a piece that plugs in",
                ),
                (Panel::Key, Icon::Key, "Key", "Place keys on the seam by hand"),
                (Panel::Colors, Icon::Colors, "Colors", "Separate colors without a seam"),
            ] {
                if tool_button(ui, tall, icon, name, hint, self.panel == panel).clicked() {
                    wanted = Some(panel);
                }
            }
        });
        if let Some(panel) = wanted {
            self.show_panel(panel);
        }
    }

    /// The color that stands for a piece.
    fn dots(&self, piece: &Piece) -> Vec<Color32> {
        if self.true_colors && self.project.colored() {
            let color = |n: &u8| to_color32(self.project.filament_color(*n));
            piece.filaments().iter().take(5).map(color).collect()
        } else {
            vec![to_color32(PALETTE[piece.color % PALETTE.len()])]
        }
    }

    /// The pieces, one chip for each.
    pub(super) fn tray(&mut self, ctx: &egui::Context, whole: Rect) {
        let several = self.project.pieces.len() > 1;
        let slider = if several { 214.0 } else { 0.0 };
        let covered = CARD_WIDTH + MARGIN;
        // The card may reach down here, so the tray ends where that begins.
        let width = whole.width() - 2.0 * MARGIN - covered - slider;
        let at = pos2(whole.left() + MARGIN, whole.bottom() - MARGIN);
        let mut wanted = None;
        card(ctx, "pieces", Align2::LEFT_BOTTOM, at, vec2(8.0, 8.0), |ui| {
            ui.horizontal(|ui| {
                egui::ScrollArea::horizontal().max_width(width.max(200.0)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for i in 0..self.project.pieces.len() {
                            if self.chip(ui, i) {
                                wanted = Some(self.project.pieces[i].mark);
                            }
                        }
                    });
                });
                if several {
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.set_width(180.0);
                        note(ui, "Pull apart");
                        ui.spacing_mut().slider_width = 172.0;
                        let slider = egui::Slider::new(&mut self.apart, 0.0..=1.5)
                            .show_value(false)
                            .handle_shape(egui::style::HandleShape::Circle);
                        let r = ui.add_enabled(self.panel != Panel::Export, slider);
                        spot(ui, "pull apart", &r);
                        // Easy to put back exactly together.
                        if self.apart < 0.03 {
                            self.apart = 0.0;
                        }
                    });
                }
            });
        });
        if let Some(piece) = wanted {
            self.select(piece);
        }
    }

    /// Returns whether it was picked.
    fn chip(&mut self, ui: &mut egui::Ui, index: usize) -> bool {
        let piece = &self.project.pieces[index];
        let on = Some(piece.mark) == self.setup.selected;
        let s = piece.size();
        let (fit, color) = match cut::bed_fit(s, self.bed) {
            BedFit::Fits => ("fits", MUTED),
            BedFit::FitsTurned => ("fits on its side", MUTED),
            BedFit::TooBig => ("too big to print", BAD),
        };
        let size = format!("{:.0} × {:.0} × {:.0} mm, {fit}", s.x, s.y, s.z);
        let faded = if piece.visible { 1.0 } else { 0.45 };
        let painter = ui.painter();
        let name = painter.layout_no_wrap(piece.name.clone(), strong(14.5), TEXT);
        let size = painter.layout_no_wrap(size, plain(12.5), color);
        let dots = self.dots(piece);
        let left = 16.0 + dots.len() as f32 * 15.0;
        // Long names are cut off, and shown in full when pointed at.
        let text = name.size().x.max(size.size().x).min(260.0);
        let full = vec2(left + text + 52.0, 60.0);
        let (rect, r) = ui.allocate_exact_size(full, Sense::click());
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, true, on, &piece.name)
        });
        spot(ui, &format!("piece {index}"), &r);
        let painter = ui.painter();
        let fill = if r.hovered() || on { RAISED } else { CARD };
        let edge = Stroke::new(1.5, if on { ACCENT } else { EDGE });
        painter.rect(rect, 11.0, fill, edge, StrokeKind::Inside);
        for (i, c) in dots.iter().enumerate() {
            let at = pos2(rect.left() + 19.0 + i as f32 * 15.0, rect.center().y);
            dot(painter, at, 6.0, c.gamma_multiply(faded));
        }
        let clip = Rect::from_min_size(rect.min + vec2(left, 0.0), vec2(text + 4.0, rect.height()));
        let painter = painter.with_clip_rect(clip.intersect(ui.clip_rect()));
        let ink = |c: Color32| c.gamma_multiply(faded);
        painter.galley(rect.min + vec2(left, 10.0), name, ink(TEXT));
        painter.galley(rect.min + vec2(left, 32.0), size, ink(color));

        let menu_at = Rect::from_center_size(rect.right_center() - vec2(24.0, 0.0), vec2(32.0, 32.0));
        let more = ui.interact(menu_at, r.id.with("more"), Sense::click());
        spot(ui, &format!("more {index}"), &more);
        if more.hovered() {
            ui.painter().rect_filled(menu_at, 8.0, EDGE);
        }
        let which = if piece.visible { Icon::More } else { Icon::EyeOff };
        icon(ui.painter(), which, menu_at.shrink(6.0), MUTED);
        let mut picked = r.clicked();
        for popup in [Popup::menu(&more), Popup::context_menu(&r)] {
            popup
                .layout(egui::Layout::top_down(egui::Align::Min))
                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| picked |= self.piece_menu(ui, index));
        }
        let name = &self.project.pieces[index].name;
        r.on_hover_text(name);
        picked
    }

    fn piece_menu(&mut self, ui: &mut egui::Ui, index: usize) -> bool {
        ui.set_width(230.0);
        let idle = self.busy.is_none();
        let Some(piece) = self.project.pieces.get_mut(index) else { return false };
        note(ui, "Name");
        let margin = egui::Margin::symmetric(8, 7);
        ui.add(egui::TextEdit::singleline(&mut piece.name).desired_width(230.0).margin(margin));
        let mut picked = false;
        let name = if piece.visible { "Hide" } else { "Show" };
        let r = menu_item(ui, name, true);
        if r.clicked() {
            piece.visible = !piece.visible;
            ui.close();
        }
        let (mark_, dowel) = (piece.mark, piece.dowel);
        if self.project.pieces.len() > 1 {
            let alone = self.project.pieces.iter().filter(|p| p.visible).count() == 1;
            let name = if alone { "Show all" } else { "Show only this" };
            let r = menu_item(ui, name, true);
            if r.clicked() {
                for p in &mut self.project.pieces {
                    p.visible = alone || p.mark == mark_;
                }
                picked = true;
                ui.close();
            }
        }
        let r = menu_item(ui, "Separate loose parts", idle && !dowel);
        if r.on_hover_text("Splits it where its bodies don't touch").clicked() {
            self.select(mark_);
            self.act(&ui.ctx().clone(), "Separating…", Action::SeparateLoose);
            ui.close();
        }
        picked
    }

    /// What is going on, how the last thing went, and what to look out for.
    pub(super) fn messages(&mut self, ctx: &egui::Context, whole: Rect) {
        let now = ctx.input(|i| i.time);
        if self.toast.as_ref().is_some_and(|t| t.until < now) {
            self.toast = None;
        }
        if self.busy.is_none() && self.toast.is_none() && self.warnings.is_empty() {
            return;
        }
        let empty = self.project.pieces.is_empty();
        let middle = if empty { whole.center().x } else { stage::clear_part(whole).center().x };
        // Narrow windows have the sections there.
        let top = if whole.width() > 1180.0 || empty { 76.0 } else { 124.0 };
        let at = pos2(middle, whole.top() + top);
        card(ctx, "messages", Align2::CENTER_TOP, at, vec2(16.0, 10.0), |ui| {
            ui.set_max_width(480.0);
            if let Some(busy) = &self.busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(busy);
                });
                return;
            }
            if let Some(toast) = &self.toast {
                ui.add(egui::Label::new(RichText::new(&toast.text).color(toast.color)).wrap());
            }
            if self.warnings.is_empty() {
                return;
            }
            let warn = |ui: &mut egui::Ui| {
                let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(18.0), Sense::hover());
                icon(ui.painter(), Icon::Warn, rect, ACCENT);
            };
            let count = self.warnings.len();
            let long = count > 1 || self.warnings[0].len() > 60;
            let id = egui::Id::unique("notes open");
            let mut open = long && ui.data(|d| d.get_temp(id)).unwrap_or(false);
            ui.horizontal(|ui| {
                warn(ui);
                if long {
                    let s = if count == 1 { "thing" } else { "things" };
                    ui.label(format!("{count} {s} to know"));
                    if button(ui, if open { "Hide" } else { "Show" }, true).clicked() {
                        open = !open;
                        ui.data_mut(|d| d.insert_temp(id, open));
                    }
                } else {
                    ui.add(egui::Label::new(&self.warnings[0]).truncate());
                }
                if button(ui, "OK", true).clicked() {
                    self.warnings.clear();
                    self.toast = None;
                    ui.data_mut(|d| d.remove::<bool>(id));
                }
            });
            if open {
                egui::ScrollArea::vertical().max_height(170.0).show(ui, |ui| {
                    for warning in &self.warnings {
                        ui.horizontal_top(|ui| {
                            warn(ui);
                            ui.add(egui::Label::new(RichText::new(warning).color(TEXT)).wrap());
                        });
                    }
                });
            }
        });
    }
}

