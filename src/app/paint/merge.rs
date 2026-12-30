//! How much of the model each color covers, and making one color out of two.

use super::*;

#[derive(Default)]
pub(super) struct Merging {
    /// How much each color covers, and the version of the paint this is for.
    shares: Option<(u64, [f64; 256])>,
    /// The color to be merged into another one.
    from: Option<u8>,
    /// A merge to be shown while the pointer is on its button.
    pub preview: Option<(u8, u8)>,
}

/// How different two colors look.
fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    let warm = (a[0] + b[0]) / 2.0;
    let d = [0, 1, 2].map(|i| (a[i] - b[i]).powi(2));
    (2.0 + warm) * d[0] + 4.0 * d[1] + (3.0 - warm) * d[2]
}

fn percent(share: f64) -> String {
    match share * 100.0 {
        p if p < 0.1 => "under 0.1%".into(),
        p if p < 10.0 => format!("{p:.1}%"),
        p => format!("{p:.0}%"),
    }
}

impl App {
    pub(super) fn merge_card(&mut self, ui: &mut egui::Ui) {
        let before = self.paint.merging.preview.take();
        fold(ui, "Merge colors", |ui| self.merge_list(ui));
        if before != self.paint.merging.preview {
            ui.ctx().request_repaint();
        }
    }

    fn merge_list(&mut self, ui: &mut egui::Ui) {
        let room = &mut self.paint;
        let Some(canvas) = &room.canvas else { return };
        let old = room.merging.shares.as_ref().filter(|s| s.0 == canvas.edits());
        // Not while painting, as it looks at the whole model.
        if old.is_none() && (room.last.is_none() || room.merging.shares.is_none()) {
            room.merging.shares = Some(canvas.shares());
        }
        let Some((_, shares)) = room.merging.shares else { return };
        let mut used: Vec<u8> = (1..64).filter(|&n| shares[n as usize] > 0.0).collect();
        used.sort_by(|&a, &b| shares[b as usize].total_cmp(&shares[a as usize]));
        room.merging.from = room.merging.from.filter(|n| used.contains(n));
        let count = used.len();
        if count < 2 {
            note(ui, "There is only one color on the model.");
            return;
        }
        note(ui, format!("{count} colors on the model, and how much of its surface each covers."));
        let mut chosen = None;
        for &n in &used {
            self.merge_row(ui, n, shares[n as usize], &used, &mut chosen);
        }
        if let Some((from, to)) = chosen {
            self.merge(ui.ctx(), from, to);
        }
    }

    fn merge_row(
        &mut self,
        ui: &mut egui::Ui,
        n: u8,
        share: f64,
        used: &[u8],
        chosen: &mut Option<(u8, u8)>,
    ) {
        let color = |n: u8| self.project.filament_color(n);
        let kept = self.paint.locked & bit(n) != 0;
        let open = self.paint.merging.from == Some(n);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(24.0, 30.0), Sense::hover());
            let shade = to_color32(color(n));
            dot(ui.painter(), rect.center(), 11.0, shade);
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, self.project.number(n), strong(12.0), ink_on(shade));
            let name = self.project.filament_name(n);
            ui.label(name.split(" (").next().unwrap_or(&name)).on_hover_text(&name);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let text = if open { "Cancel" } else { "Merge" };
                let hint = if kept {
                    "This color is protected"
                } else {
                    "Turns this color into another one everywhere"
                };
                let r = ui.add_enabled(!kept, egui::Button::new(text).min_size(vec2(66.0, 28.0)));
                spot(ui, &format!("merge {n}"), &r);
                if r.on_hover_text(hint).on_disabled_hover_text(hint).clicked() {
                    self.paint.merging.from = if open { None } else { Some(n) };
                }
                ui.label(RichText::new(percent(share)).color(MUTED));
            });
        });
        if !open {
            return;
        }
        let mut others: Vec<u8> = used.iter().copied().filter(|&o| o != n).collect();
        others.sort_by(|&a, &b| apart(color(a), color(n)).total_cmp(&apart(color(b), color(n))));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            ui.label(RichText::new("Into").color(MUTED));
            for (i, &to) in others.iter().enumerate() {
                let (rect, r) = ui.allocate_exact_size(egui::Vec2::splat(34.0), Sense::click());
                spot(ui, &format!("into {to}"), &r);
                let shade = to_color32(color(to));
                ui.painter().rect_filled(rect.shrink(4.0), 7.0, shade);
                let number = self.project.number(to);
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, number, strong(13.0), ink_on(shade));
                // The most similar one comes first and has a ring.
                if i == 0 || r.hovered() {
                    let edge = Stroke::new(2.0, if r.hovered() { ACCENT } else { MUTED });
                    ui.painter().rect_stroke(rect, 9.0, edge, StrokeKind::Inside);
                }
                if r.hovered() {
                    self.paint.merging.preview = Some((n, to));
                }
                let name = self.project.filament_name(to);
                let more = if i == 0 { "\nThe closest color" } else { "" };
                if r.on_hover_text(format!("{name}{more}")).clicked() {
                    *chosen = Some((n, to));
                }
            }
        });
    }

    fn merge(&mut self, ctx: &egui::Context, from: u8, to: u8) {
        let room = &mut self.paint;
        room.begin();
        room.put(Op::Merge { from, to });
        room.end();
        room.merging = Merging::default();
        if room.color == from {
            room.color = to;
        }
        // So that the slicer doesn't ask for a filament that isn't used.
        self.setup.close_gaps = true;
        let short = |n: u8| {
            let name = self.project.filament_name(n);
            format!("{} ({})", name.split(" (").next().unwrap_or(&name), self.project.number(n))
        };
        let text = format!("{} is now {}. Ctrl+Z takes it back.", short(from), short(to).to_lowercase());
        self.say(ctx, text, GOOD);
    }
}
