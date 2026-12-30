//! The card at the right: settings of the current tool, and the button that
//! does it.

use super::look::*;
use super::*;
use eframe::egui::{FontId, Rect, Sense, Stroke, pos2};
use seamcutter::around::Loop;
use seamcutter::cut::JointKind;

impl App {
    /// Switches to another card.
    pub(super) fn show_panel(&mut self, panel: Panel) {
        if self.section == Section::Paint && !self.project.pieces.is_empty() {
            self.paint.wish = Some(if panel == Panel::Export { After::Export } else { After::Cut });
            return;
        }
        if self.panel == panel || self.project.pieces.is_empty() {
            return;
        }
        let was_plate = self.panel == Panel::Export;
        if panel == Panel::Export && self.editing.is_some() {
            self.stop_editing();
        }
        self.panel = panel;
        self.warnings.clear();
        (self.stroke, self.hover) = (None, None);
        match panel {
            Panel::Slice(tool) => {
                if self.setup.tool != tool {
                    self.setup.tool = tool;
                    self.setup.manual = None;
                    // Keys belong to the seam they were put on.
                    self.setup.keys.clear();
                    self.setup.keyed = false;
                    self.chosen_key = None;
                }
                let kind = &mut self.setup.joint.kind;
                if tool == Tool::Around && *kind == JointKind::Dowels {
                    *kind = JointKind::Pegs;
                }
                self.pen =
                    (tool == Tool::Draw && self.setup.line.is_none()).then(Pen::default);
            }
            Panel::Key => {
                if self.setup.tool == Tool::Plug {
                    self.setup.tool = Tool::Flat;
                }
                self.setup.keyed = true;
                self.pen = None;
                self.face_seam();
            }
            Panel::Export => {
                self.pen = None;
                self.plate.forget();
                self.plate_moved = true;
            }
        }
        if was_plate && let Some((lo, hi)) = bounds(&self.project.pieces) {
            self.camera.frame(lo, hi);
        }
    }

    pub(super) fn tool_card(&mut self, ctx: &egui::Context, frame: &eframe::Frame, whole: Rect) {
        let top = whole.top() + 76.0;
        let room = whole.height() - 76.0 - MARGIN - 40.0;
        let at = pos2(whole.right() - MARGIN, top);
        let width = CARD_WIDTH - 40.0;
        // The scroll bar runs in the margin at the right.
        const BAR: f32 = 14.0;
        let margin = egui::Margin { left: 20, right: 20 - BAR as i8, top: 18, bottom: 18 };
        card_with(ctx, "tool card", Align2::RIGHT_TOP, at, margin, |ui| {
            ui.set_width(width + BAR);
            if let Some(editing) = &self.editing {
                let label = format!("Changing: {}", editing.label);
                let later = editing.later.len();
                ui.allocate_ui(vec2(width, 0.0), |ui| {
                    ui.horizontal(|ui| {
                        let left = egui::Layout::left_to_right(egui::Align::Center);
                        ui.allocate_ui_with_layout(vec2(width - 78.0, 32.0), left, |ui| {
                            ui.set_min_width(width - 78.0);
                            let text = egui::RichText::new(label).color(ACCENT);
                            ui.add(egui::Label::new(text).truncate());
                        });
                        if button(ui, "Cancel", self.busy.is_none()).clicked() {
                            self.stop_editing();
                        }
                    });
                    if later > 0 {
                        let s = if later == 1 { "step is" } else { "steps are" };
                        note(ui, format!("The {later} later {s} done again afterwards."));
                    }
                    thin_line(ui);
                });
            }
            let button_room = if self.panel == Panel::Export { 0.0 } else { 62.0 };
            let above = ui.min_rect().height();
            let height = (room - button_room - above).max(120.0);
            egui::ScrollArea::vertical()
                .max_height(height)
                // Or it would stay as small as the card was before.
                .min_scrolled_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_width(width);
                    match self.panel {
                        Panel::Slice(tool) => self.slice_panel(ui, tool),
                        Panel::Key => self.key_panel(ui),
                        Panel::Export => self.export_panel(ui, frame),
                    }
                });
            if self.panel != Panel::Export {
                ui.add_space(4.0);
                ui.allocate_ui(vec2(width, 0.0), |ui| self.slice_button(ui));
            }
        });
    }

    fn slice_panel(&mut self, ui: &mut egui::Ui, tool: Tool) {
        let Some(piece) = self.selected().cloned() else {
            note(ui, "Pick a piece at the bottom to slice it.");
            return;
        };
        if piece.dowel {
            title(ui, &piece.name);
            note(ui, "Loose dowels and keys can't be sliced. Pick another piece.");
            return;
        }
        match tool {
            Tool::Flat => {
                title(ui, "Flat seam");
                self.flat_panel(ui, &piece);
            }
            Tool::Draw => {
                title(ui, "Drawn seam");
                self.drawn_panel(ui);
            }
            Tool::Around => {
                title(ui, "Detach a part");
                self.lasso_panel(ui);
                if self.lasso_ready() {
                    thin_line(ui);
                    self.around_joints(ui);
                    self.mirror_panel(ui);
                }
                return;
            }
            Tool::Plug => {
                title(ui, "Plug-in piece");
                self.lasso_panel(ui);
                if self.lasso_ready() {
                    thin_line(ui);
                    self.plug_settings(ui);
                    self.mirror_panel(ui);
                }
                return;
            }
        }
        if self.project.pieces.iter().filter(|p| !p.dowel).count() > 1 {
            let before = self.setup.everything;
            choices(
                ui,
                &mut self.setup.everything,
                &[
                    (true, "Everything", "Slices every visible piece that the seam crosses"),
                    (false, "Only this piece", "Slices the piece picked at the bottom"),
                ],
            );
            if self.setup.everything != before {
                self.setup.manual = None;
                self.apart = if self.setup.everything { 0.0 } else { self.apart };
                self.center_seam();
            }
        }
        if self.setup.everything {
            self.whole_parts(ui);
        }
        if self.setup.shape().is_none() || self.pen.is_some() {
            return;
        }
        if tool == Tool::Flat {
            self.mirror_panel(ui);
        }
        thin_line(ui);
        let mut kind = (self.setup.keyed, self.setup.joint.kind);
        let list = [
            ((false, JointKind::Plain), "Glue", "Plain, matching faces to glue"),
            ((false, JointKind::Pegs), "Pegs", "Pegs on one side, holes in the other"),
            ((false, JointKind::Dowels), "Dowels", "Loose pins, with holes in both sides"),
        ];
        if kind.0 {
            // Any kind of joint takes the place of the keys.
            kind.1 = JointKind::Plain;
        }
        if joints(ui, &mut kind, &list) {
            (self.setup.keyed, self.setup.joint.kind) = kind;
            self.setup.manual = None;
        }
        if self.setup.keyed {
            self.keys_note(ui);
            return;
        }
        self.joint_settings(ui);
        let round = matches!(self.setup.joint.kind, JointKind::Pegs | JointKind::Dowels);
        if round {
            fold(ui, "See the face of the seam", |ui| self.seam_face(ui, &piece));
        }
    }

    fn keys_note(&mut self, ui: &mut egui::Ui) {
        let n = self.setup.keys.len();
        let s = if n == 1 { "" } else { "s" };
        note(ui, format!("Joined with {n} key{s} that you placed."));
        if button(ui, "Change the keys", true).clicked() {
            self.show_panel(Panel::Key);
        }
    }

    fn flat_panel(&mut self, ui: &mut egui::Ui, piece: &Piece) {
        let mut axis = self.setup.flat.axis;
        let list = [
            (Axis::Z, "Level", "Splits top from bottom"),
            (Axis::X, "Left / right", "An upright seam between left and right"),
            (Axis::Y, "Front / back", "An upright seam between front and back"),
        ];
        if choices(ui, &mut axis, &list) {
            self.setup.flat = SeamTool { axis, ..Default::default() };
            self.center_seam();
        }
        let i = axis.index();
        let (lo, hi) = self.seam_bounds().unwrap_or((piece.lo, piece.hi));
        let flat = &mut self.setup.flat;
        let hint = "Drag the arrow on the model, or double-click it where the seam should be";
        let mut place = flat.pivot[i] - lo[i];
        let r = Row { name: "Position", hint, unit: " mm", range: 0.0..=(hi[i] - lo[i]).max(0.01) };
        if row(ui, r, &mut place) {
            flat.pivot[i] = lo[i] + place;
        }
        for (n, name) in ["Tilt", "Turn"].into_iter().enumerate() {
            let r = Row { name, hint: "Slants the seam", unit: "°", range: -80.0..=80.0 };
            row(ui, r, &mut flat.tilt[n]);
        }
        if flat.tilt != [0.0; 2] && button(ui, "Straighten", true).clicked() {
            flat.tilt = [0.0; 2];
        }
    }

    /// Lets parts or colors the seam passes through stay whole.
    fn whole_parts(&mut self, ui: &mut egui::Ui) {
        let several = colors_in(&self.object()).len() > 1;
        if self.project.pieces.len() < 2 && !several {
            return;
        }
        fold(ui, "Keep parts or colors whole", |ui| {
            if several {
                choices(
                    ui,
                    &mut self.setup.by_color,
                    &[
                        (true, "By color", "Choose which colors stay whole"),
                        (false, "By part", "Choose which parts stay whole"),
                    ],
                );
            }
            if self.setup.lists_colors(&self.project.pieces) {
                self.color_sides(ui);
            } else {
                self.part_sides(ui);
            }
        });
    }

    fn part_sides(&mut self, ui: &mut egui::Ui) {
        let [above, below] = self.side_names();
        let seam = self.setup.flat.seam();
        let drawn = self.setup.tool == Tool::Draw;
        let crossed = |p: &&Piece| {
            let half = p.size() / 2.0;
            let away = ((p.lo + p.hi) / 2.0 - seam.origin).dot(seam.normal()).abs();
            p.visible && !p.dowel && (drawn || away < seam.normal().abs().dot(half))
        };
        let list: Vec<(u64, String, Option<bool>)> = self
            .project
            .pieces
            .iter()
            .filter(crossed)
            .map(|p| (p.mark, p.name.clone(), self.setup.keep_of(p)))
            .collect();
        for (piece, name, now) in list {
            let mut keep = now;
            ui.horizontal(|ui| {
                let left = egui::Layout::left_to_right(egui::Align::Center);
                ui.allocate_ui_with_layout(vec2(150.0, 28.0), left, |ui| {
                    ui.set_min_width(150.0);
                    ui.add(egui::Label::new(name).truncate());
                });
                let text = match keep {
                    None => "Cut".to_owned(),
                    Some(true) => format!("Whole, {above}"),
                    Some(false) => format!("Whole, {below}"),
                };
                egui::ComboBox::from_id_salt(piece).width(150.0).selected_text(text).show_ui(
                    ui,
                    |ui| {
                        ui.selectable_value(&mut keep, None, "Cut");
                        ui.selectable_value(&mut keep, Some(true), format!("Whole, {above}"));
                        ui.selectable_value(&mut keep, Some(false), format!("Whole, {below}"));
                    },
                );
            });
            if keep != now {
                self.setup.keeps.retain(|k| k.0 != piece);
                self.setup.keeps.extend(keep.map(|side| (piece, side)));
            }
        }
        if !self.setup.keeps.is_empty() {
            self.room_row(ui);
        }
    }

    /// What the two sides of the seam are called.
    pub(super) fn side_names(&self) -> [&'static str; 2] {
        if self.setup.level() { ["on top", "below"] } else { ["bright side", "dark side"] }
    }

    pub(super) fn room_row(&mut self, ui: &mut egui::Ui) {
        let hint = "Space cut around whole parts, so that the other side can slide off";
        let r = Row { name: "Clearance", hint, unit: " mm", range: 0.0..=1.0 };
        row(ui, r, &mut self.setup.keep_gap);
    }

    /// The fit gap, with a way to find out what the printer needs.
    pub(super) fn gap_row(&mut self, ui: &mut egui::Ui, gap: &mut f64) {
        let hint = "Space left all round so that printed parts slide together";
        row(ui, Row { name: "Fit gap", hint, unit: " mm", range: 0.0..=0.6 }, gap);
        ui.horizontal(|ui| {
            ui.add_space(92.0);
            let link = egui::Link::new(egui::RichText::new("Not sure? Print a fit test").size(13.0));
            let r = ui.add(link).on_hover_text("Saves a small print with sockets of five gaps");
            spot(ui, "fit test", &r);
            if r.clicked() {
                self.save_fit_test(ui.ctx());
            }
        });
    }

    fn joint_settings(&mut self, ui: &mut egui::Ui) {
        let mut j = self.setup.joint;
        let mm = |name, hint, range| Row { name, hint, unit: " mm", range };
        match j.kind {
            JointKind::Plain => note(ui, "The faces match exactly, ready for glue."),
            JointKind::Pegs | JointKind::Dowels => {
                row(ui, mm("Thickness", "Across each peg", 1.0..=30.0), &mut j.diameter);
                row(ui, mm("Depth", "How far it reaches into each side", 1.0..=60.0), &mut j.depth);
                row(ui, mm("Wall", "Least material around each hole", 0.4..=10.0), &mut j.wall);
                self.gap_row(ui, &mut j.gap);
                if stepper(ui, "How many", "In each separate area of the seam", &mut j.count, 1..=20) {
                    self.setup.manual = None;
                }
            }
        }
        if j.kind == JointKind::Pegs {
            let hint = "Swaps the two sides of the joint";
            tick(ui, &mut j.flip, "Pegs on the other side", hint);
        }
        self.setup.joint = j;
    }

    /// The joints that work along any line.
    fn around_joints(&mut self, ui: &mut egui::Ui) {
        let s = &self.setup;
        let recess = (true, JointKind::Pegs);
        let mut kind = if s.recessed { recess } else { (false, s.joint.kind) };
        if s.keyed {
            // None of those in the list.
            kind = (true, JointKind::Dowels);
        }
        let list = [
            ((false, JointKind::Plain), "Glue", "Plain, matching faces to glue"),
            ((false, JointKind::Pegs), "Pegs", "Pegs on one side, holes in the other"),
            (recess, "Recess", "A step on one side that sits in a pocket of the other"),
        ];
        if joints(ui, &mut kind, &list) {
            self.setup.keyed = false;
            (self.setup.recessed, self.setup.joint.kind) = kind;
        }
        if let Some(text) = self.joint_trouble() {
            ui.colored_label(BAD, text);
        }
        if self.setup.keyed {
            self.keys_note(ui);
        } else if !self.setup.recessed {
            self.joint_settings(ui);
        } else {
            let mm = |name, hint, range| Row { name, hint, unit: " mm", range };
            let exact = self.lasso_line().is_some_and(Loop::exact);
            let picked = self.lasso_line().is_some_and(|l| l.area.is_some());
            let r = &mut self.setup.recess;
            row(ui, mm("Depth", "How far one part sinks into the other", 0.5..=30.0), &mut r.depth);
            if picked {
                let hint = "How much it narrows on its way in, so that it finds its place";
                row(ui, Row { name: "Taper", hint, unit: "°", range: 0.0..=30.0 }, &mut r.taper);
                note(ui, "What you clicked gets a body with a flat end that prints well. It goes into a pocket in the rest.");
            } else if exact {
                note(ui, "One piece gets a solid body with straight sides and a flat back, and slides into the other.");
            } else {
                row(ui, mm("Rim", "Flat edge left around it", 1.0..=20.0), &mut r.rim);
                let hint = "How far the walls lean in. At 45° and more they print without support";
                row(ui, Row { name: "Slope", hint, unit: "°", range: 0.0..=60.0 }, &mut r.slope);
            }
            let mut gap = self.setup.joint.gap;
            self.gap_row(ui, &mut gap);
            self.setup.joint.gap = gap;
            let hint = "Swaps the two sides of the joint";
            tick(ui, &mut self.setup.joint.flip, "Step on the other side", hint);
        }
    }

    fn plug_settings(&mut self, ui: &mut egui::Ui) {
        let mut p = self.setup.plug;
        let hint = "How far its body goes into the model. You can drag the arrow, too";
        row(ui, Row { name: "Depth", hint, unit: " mm", range: 0.5..=50.0 }, &mut p.depth);
        let mut percent = p.taper * 100.0;
        let hint = "Width at the bottom compared with the top. Below 100% it slides in easily";
        row(ui, Row { name: "Taper", hint, unit: "%", range: 20.0..=120.0 }, &mut percent);
        p.taper = percent / 100.0;
        self.gap_row(ui, &mut p.gap);
        let hint = "The peg stays on the model and the pocket goes into the piece";
        tick(ui, &mut p.flip, "Peg on the model instead", hint);
        self.setup.plug = p;
    }

    fn slice_button(&mut self, ui: &mut egui::Ui) {
        if self.selected().is_none_or(|p| p.dowel) {
            return;
        }
        if self.every_spot() {
            self.spots_button(ui);
            return;
        }
        let tool = self.setup.tool;
        let crosses = self.setup.everything
            || self.current_preview().is_none_or(|p| !p.outline.is_empty());
        let sorted = self.setup.cuts_colors(&self.project.pieces)
            && self.setup.all_sorted(&self.project.pieces);
        let ready = match tool {
            Tool::Around | Tool::Plug => self.lasso_ready() && !self.trail.busy(),
            _ => self.pen.is_none() && (sorted || self.setup.shape().is_some()) && crosses,
        } && self.targets().next().is_some()
            && !(self.setup.mirrored && self.setup.mirror.is_none());
        let many;
        let text = match (self.editing.is_some(), tool, sorted) {
            (true, ..) => "Do it again like this",
            (_, _, true) => "Separate the two groups",
            (_, Tool::Plug, _) => "Make the piece",
            (_, Tool::Draw, _) => "Slice into 2",
            _ if self.setup.mirrored => "Slice both sides",
            _ => match self.lasso_line().map_or(0, |l| l.apart.len()) {
                n @ 1.. if self.setup.tool == Tool::Around => {
                    many = format!("Slice into {}", n + 2);
                    &many
                }
                _ => "Slice into 2",
            },
        };
        if !crosses && self.setup.shape().is_some() && self.pen.is_none() {
            note(ui, "The seam doesn't reach this piece. Move it, or pick another one.");
        }
        if main_button(ui, text, ready && self.busy.is_none()).clicked() {
            let ctx = ui.ctx().clone();
            self.slice(&ctx);
        }
    }

    /// A flat picture of the seam where joints can be added and moved.
    fn seam_face(&mut self, ui: &mut egui::Ui, piece: &Piece) {
        let Some(preview) = self.current_preview() else { return };
        if preview.problem.is_some() {
            return;
        }
        let joint = self.setup.joint;
        let round = matches!(joint.kind, JointKind::Pegs | JointKind::Dowels) && !preview.slides;
        let what = if joint.kind == JointKind::Pegs { "peg" } else { "dowel" };
        if self.setup.everything && self.project.pieces.len() > 1 {
            note(ui, format!("Through {}:", piece.name));
        }
        let size = vec2(ui.available_width(), 200.0);
        let (response, painter) = ui.allocate_painter(size, Sense::click_and_drag());
        let rect = response.rect;
        spot(ui, "seam face", &response);
        painter.rect_filled(rect, 9.0, Color32::from_rgb(17, 19, 23));
        let Some((lo, hi)) = preview.bounds() else {
            let font = FontId::proportional(13.0);
            let text = format!("The seam doesn't cross {}.", piece.name);
            painter.text(rect.center(), Align2::CENTER_CENTER, text, font, MUTED);
            return;
        };
        let span = (hi - lo).max(DVec2::splat(1e-6));
        let scale =
            ((rect.width() as f64 - 24.0) / span.x).min((rect.height() as f64 - 24.0) / span.y);
        let middle = (lo + hi) / 2.0;
        let to_screen = |p: DVec2| {
            let d = (p - middle) * scale;
            pos2(rect.center().x + d.x as f32, rect.center().y - d.y as f32)
        };
        let to_seam = |p: egui::Pos2| {
            let d = p - rect.center();
            middle + DVec2::new(d.x as f64, -d.y as f64) / scale
        };
        let painter = painter.with_clip_rect(rect);
        let ring = |points: &[DVec2], stroke: Stroke| {
            // Points on top of each other would draw as long spikes.
            let mut ring: Vec<egui::Pos2> = points.iter().map(|p| to_screen(*p)).collect();
            ring.dedup_by(|a, b| a.distance(*b) < 0.6);
            for (i, a) in ring.iter().enumerate() {
                painter.line_segment([*a, ring[(i + 1) % ring.len()]], stroke);
            }
        };
        for r in &preview.outline {
            ring(r, Stroke::new(1.5, Color32::from_gray(210)));
        }
        if preview.slides {
            note(ui, if self.setup.line.as_ref().is_some_and(|l| l.closed) {
                "What is inside the loop slides out the way you drew from. Loops don't get pegs."
            } else {
                "This line hooks back on itself, so the pieces slide together the way you drew \
                 from, and lock. They don't need pegs."
            });
        }
        if !round {
            return;
        }
        for r in &preview.room {
            ring(r, Stroke::new(1.0, GOOD.gamma_multiply(0.45)));
        }

        let mut joints = self.joints();
        let radius = joint.diameter / 2.0;
        let grab = radius.max(9.0 / scale);
        let under = |p: egui::Pos2, joints: &[DVec2]| {
            let at = to_seam(p);
            (0..joints.len())
                .filter(|&i| joints[i].distance(at) <= grab)
                .min_by(|&a, &b| joints[a].distance(at).total_cmp(&joints[b].distance(at)))
        };
        if let Some(at) = response.interact_pointer_pos() {
            if response.drag_started_by(egui::PointerButton::Primary) {
                let start = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
                self.dragged_joint = under(start, &joints);
            }
            if response.clicked() && under(at, &joints).is_none() {
                joints.push(to_seam(at));
                self.setup.manual = Some(joints.clone());
            } else if response.secondary_clicked() {
                if let Some(i) = under(at, &joints) {
                    joints.remove(i);
                    self.setup.manual = Some(joints.clone());
                }
            } else if response.dragged_by(egui::PointerButton::Primary)
                && let Some(joint) = self.dragged_joint.and_then(|i| joints.get_mut(i))
            {
                *joint = to_seam(at);
                self.setup.manual = Some(joints.clone());
            }
        }
        if response.drag_stopped() {
            self.dragged_joint = None;
        }

        let mut poor = 0;
        for &p in &joints {
            let fits = preview.fits(p);
            poor += !fits as usize;
            let color = if fits { ACCENT } else { BAD };
            let r = (radius * scale) as f32;
            painter.circle(to_screen(p), r, color.gamma_multiply(0.45), Stroke::new(1.5, color));
        }
        if preview.room.is_empty() && joints.is_empty() {
            let text = format!("No room for {what}s this size. Try them thinner or shorter.");
            ui.colored_label(BAD, text);
        } else if poor > 0 {
            let text = format!("{poor} {what}(s) in red may break through the surface.");
            ui.colored_label(BAD, text);
        } else {
            note(ui, "Click to add, drag to move, right-click to remove.");
        }
        if self.setup.manual.is_some() && button(ui, "Place them automatically", true).clicked() {
            self.setup.manual = None;
        }
    }
}
