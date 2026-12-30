//! What a model with a picture on it asks before it opens: which filaments its
//! colors turn into, and how tall it is.

use super::look::*;
use super::*;
use eframe::egui::{ColorImage, Rect, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, pos2};
use seamcutter::files::Loaded;
use seamcutter::skin::{self, MOST, Skin, Sorted, VIEW};

/// Heights that make sense to print, in millimeters.
const TALL: std::ops::RangeInclusive<f64> = 5.0..=1000.0;

pub(super) struct Import {
    title: String,
    loaded: Loaded,
    /// Its size as the file has it.
    size: DVec3,
    tall: f64,
    colors: Option<Colors>,
}

struct Colors {
    skin: Skin,
    filaments: Vec<[u8; 3]>,
    sorted: Sorted,
    /// The user chose some of them, so they aren't thrown away.
    mine: bool,
    tidy: bool,
    /// As it came from the front and the back, then the same in filaments.
    shown: Vec<TextureHandle>,
}

impl Import {
    pub fn new(title: String, loaded: Loaded) -> Self {
        let ends = loaded.parts.iter().map(|p| p.mesh.bounds());
        let (lo, hi) = ends.fold((DVec3::MAX, DVec3::MIN), |a, b| (a.0.min(b.0), a.1.max(b.1)));
        let colors = Skin::new(&loaded.parts, &loaded.skins).map(|skin| {
            let filaments = skin.idea(skin.good()).to_vec();
            let sorted = skin.sort(&filaments);
            Colors { skin, filaments, sorted, mine: false, tidy: true, shown: vec![] }
        });
        Self { title, loaded, size: hi - lo, tall: hi.z - lo.z, colors }
    }

    /// Many programs leave models at any size, such as one meter.
    pub fn fit(mut self, bed: DVec3) -> Self {
        let largest = self.size.max_element();
        if !self.size.cmple(bed).all() || largest < 10.0 {
            self.tall = 150.0_f64.min(bed.z * 0.9) * self.size.z / largest.max(1e-9);
        }
        self.tall = self.tall.clamp(*TALL.start(), *TALL.end());
        self
    }

    fn scale(&self) -> f64 {
        self.tall / self.size.z.max(1e-9)
    }
}

impl Colors {
    fn sort(&mut self) {
        self.sorted = self.skin.sort(&self.filaments);
        self.shown.truncate(2);
    }

    /// One more or one less.
    fn count(&mut self, count: usize) {
        if !self.mine {
            self.filaments = self.skin.idea(count).to_vec();
        } else if count < self.filaments.len() {
            let share = |i: &usize| self.sorted.shares[*i];
            let least = (0..self.filaments.len()).min_by(|a, b| share(a).total_cmp(&share(b)));
            self.filaments.remove(least.unwrap());
        } else {
            // Whatever is least like those that are there already.
            let far = |c: &[u8; 3]| {
                let apart = |o: &[u8; 3]| (0..3).map(|k| (c[k] as i32 - o[k] as i32).pow(2)).sum::<i32>();
                self.filaments.iter().map(apart).min()
            };
            let ideas = self.skin.idea(self.skin.most());
            self.filaments.extend(ideas.iter().max_by_key(|c| far(c)).copied());
        }
        self.sort();
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        while self.shown.len() < 4 {
            let n = self.shown.len();
            let with = (n >= 2).then_some((&self.filaments[..], &self.sorted));
            let image = ColorImage::from_rgba_unmultiplied(VIEW, &self.skin.picture(n % 2 == 1, with));
            let name = format!("import {n}");
            self.shown.push(ui.ctx().load_texture(name, image, TextureOptions::LINEAR));
        }
        let mut picked = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (n, name) in ["As it came", "", "In filaments", ""].into_iter().enumerate() {
                let size = vec2(150.0, 150.0 * VIEW[1] as f32 / VIEW[0] as f32);
                let sense = if n < 2 { Sense::click() } else { Sense::hover() };
                let (rect, r) = ui.allocate_exact_size(size, sense);
                ui.painter().rect_filled(rect, 9.0, BACK);
                let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                ui.painter().image(self.shown[n].id(), rect, all, Color32::WHITE);
                let corner = rect.left_top() + vec2(8.0, 6.0);
                ui.painter().text(corner, Align2::LEFT_TOP, name, plain(13.0), MUTED);
                spot(ui, ["front", "back", "new front", "new back"][n], &r);
                let Some(at) = r.hover_pos().filter(|_| n < 2) else { continue };
                let at = (at - rect.min) / size * vec2(VIEW[0] as f32, VIEW[1] as f32);
                let Some(color) = self.skin.at(n == 1, at.x as usize, at.y as usize) else { continue };
                // What a click would take.
                let spot = Rect::from_min_size(rect.right_top() + vec2(-36.0, 8.0), vec2(28.0, 28.0));
                let [red, green, blue] = color;
                let fill = Color32::from_rgb(red, green, blue);
                ui.painter().rect(spot, 8.0, fill, Stroke::new(1.5, TEXT), StrokeKind::Outside);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                if r.clicked() {
                    picked = Some(color);
                }
            }
        });
        if let Some(color) = picked.filter(|c| self.filaments.len() < MOST && !self.filaments.contains(c)) {
            self.filaments.push(color);
            self.mine = true;
            self.sort();
        }
        note(ui, "Click a spot on the left to use its color as a filament.");
        ui.add_space(4.0);

        let (mut changed, mut gone) = (false, None);
        let many = self.filaments.len() > 1;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            for (i, color) in self.filaments.iter_mut().enumerate() {
                let r = ui.color_edit_button_srgb(color);
                spot(ui, &format!("filament {}", i + 1), &r);
                changed |= r.on_hover_text("Change this color").changed();
                let share = self.sorted.shares[i] * 100.0;
                let text = if share > 0.0 && share < 1.0 { "<1%".into() } else { format!("{share:.0}%") };
                let button = egui::Button::new(format!("{text}  ×")).frame(false);
                let r = ui.add_enabled(many, button);
                spot(ui, &format!("drop {}", i + 1), &r);
                if r.on_hover_text("Leave this color out").clicked() {
                    gone = Some(i);
                }
                ui.add_space(4.0);
            }
        });
        if let Some(i) = gone {
            self.filaments.remove(i);
        }
        if changed || gone.is_some() {
            self.mine = true;
            self.sort();
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let mut count = self.filaments.len();
            let most = if self.mine { MOST } else { self.skin.most() }.max(count);
            if stepper(ui, "Colors", "How many filaments to use", &mut count, 1..=most) {
                self.count(count);
            }
            if self.mine && button(ui, "Start over", true).clicked() {
                self.mine = false;
                self.count(self.skin.good());
            }
        });
        let hint = "Takes away spots too small to print and evens out the borders. \
                    Switch it off if small details, like eyes, get lost.";
        tick(ui, &mut self.tidy, "Clean up specks and borders", hint);
    }
}

impl App {
    /// The questions about a model that was just read.
    pub(super) fn import_window(&mut self, ctx: &egui::Context) {
        let Some(import) = &mut self.import else { return };
        let (mut go, mut stay) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("import")).show(ctx, |ui| {
            ui.set_width(if import.colors.is_some() { 624.0 } else { 360.0 });
            title(ui, if import.colors.is_some() { "Turn its colors into filaments" } else { "How tall is it?" });
            match &mut import.colors {
                Some(colors) => colors.show(ui),
                None => note(ui, "This file has no colors. You can paint it in Seam Painter."),
            }
            let hint = "How tall the model will be. GLB files often come at any size.";
            let row_of = Row { name: "Height", hint, unit: " mm", range: TALL };
            row(ui, row_of, &mut import.tall);
            let [x, y, _] = (import.size * import.scale()).to_array();
            note(ui, &format!("It will be {x:.0} mm wide and {y:.0} mm deep."));
            ui.add_space(6.0);
            stay = button(ui, "Cancel", true).clicked();
            go = main_button(ui, "Open model", true).clicked();
        });
        if go && self.busy.is_none() {
            let import = self.import.take().unwrap();
            self.start(ctx, "Opening…", move || import.finish());
        } else if stay || modal.should_close() {
            self.import = None;
        }
    }
}

impl Import {
    fn finish(self) -> Result<Done, String> {
        let scale = self.scale();
        let Self { title, mut loaded, colors, .. } = self;
        for part in &mut loaded.parts {
            part.mesh.verts.iter_mut().for_each(|v| *v *= scale);
        }
        let mut tidy = false;
        if let Some(colors) = colors {
            skin::paint(&mut loaded.parts, &loaded.skins, &colors.sorted);
            loaded.filaments = colors.filaments;
            tidy = colors.tidy;
        }
        loaded.skins = vec![];
        steps::finish(loaded, title, tidy)
    }
}
