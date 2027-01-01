//! Making the whole model larger or smaller, in millimeters or inches.

use super::look::*;
use super::*;

/// Millimeters in an inch.
const INCH: f64 = 25.4;
/// Sizes that make sense, in millimeters.
const LEAST: f64 = 1.0;
const MOST: f64 = 3000.0;

/// What the user has set, until they take it or leave it.
pub(super) struct Resize {
    /// The size that the percentages count from.
    size: DVec3,
    by: DVec3,
    /// How it was when the window opened.
    was: DVec3,
    /// All three sides change alike.
    even: bool,
}

/// A length for people.
pub(super) fn length(mm: f64, inches: bool) -> String {
    if inches { format!("{:.2}", mm / INCH) } else { format!("{mm:.0}") }
}

/// A size for people.
pub(super) fn size_text(size: DVec3, inches: bool) -> String {
    let [x, y, z] = size.to_array().map(|v| length(v, inches));
    format!("{x} × {y} × {z} {}", if inches { "in" } else { "mm" })
}

impl Resize {
    /// Resizing twice in a row counts from before the first time.
    pub fn new(project: &Project) -> Option<Self> {
        let (before, by) = match project.steps.last() {
            Some(Step { action: Action::Resize { by, .. }, before, .. }) => (&before[..], *by),
            _ => (&project.pieces[..], DVec3::ONE),
        };
        let (lo, hi) = bounds(before)?;
        let even = by.max_element() - by.min_element() < 1e-9;
        Some(Self { size: (hi - lo).max(DVec3::splat(1e-3)), by, was: by, even })
    }

    fn now(&self) -> DVec3 {
        self.size * self.by
    }

    /// Makes one side this long, and the others along with it if they are to.
    fn set(&mut self, side: usize, mm: f64) {
        let by = mm / self.size[side];
        if self.even {
            self.all(by / self.by[side]);
        } else {
            self.by[side] = by.clamp(LEAST / self.size[side], MOST / self.size[side]);
        }
    }

    /// Changes all sides by as much, as far as their sizes make sense.
    fn all(&mut self, by: f64) {
        let now = self.now();
        let (least, most) = (LEAST / now.max_element(), MOST / now.max_element());
        self.by *= by.clamp(least.min(1.0), most.max(1.0));
    }
}

/// The pieces in another size. `about` stays where it is.
pub(super) fn resized(pieces: &[Piece], by: DVec3, about: DVec3) -> Result<Vec<Piece>, String> {
    use manifold_rust::linalg::Vec3;
    let vec = |v: DVec3| Vec3::new(v.x, v.y, v.z);
    if !(by.is_finite() && by.cmpgt(DVec3::ZERO).all()) {
        return Err("This size doesn't work.".into());
    }
    let mut new = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        seamcutter::stop::check(i as f32 / pieces.len() as f32);
        let solid = p.body.solid().translate(vec(-about)).scale(vec(by)).translate(vec(about));
        p.body.settle();
        if solid.status() != manifold_rust::types::Error::NoError {
            return Err(format!("{} can't get this size.", p.name));
        }
        new.push(p.reshaped(solid));
    }
    Ok(new)
}

impl App {
    /// Whether the last step can be taken as the start of a new size.
    pub(super) fn can_resize(&self) -> bool {
        self.busy.is_none() && self.editing.is_none() && !self.project.pieces.is_empty()
    }

    /// Asks for the new size. The painter's colors go onto the model first.
    pub(super) fn ask_size(&mut self) {
        if !self.can_resize() {
            return;
        }
        if self.section == Section::Paint {
            self.paint.wish = Some(After::Cut);
        } else if self.panel == Panel::Export {
            self.show_panel(Panel::Slice(self.setup.tool));
        }
        self.wants_size = true;
    }

    pub(super) fn resize_window(&mut self, ctx: &egui::Context) {
        if self.wants_size && self.busy.is_none() && self.section == Section::Cut {
            self.wants_size = false;
            self.resize = Resize::new(&self.project);
        }
        let Some(mut resize) = self.resize.take() else { return };
        let joined = self.project.steps.iter().any(|s| s.action == Action::Slice);
        let (mut go, mut stay) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("resize")).show(ctx, |ui| {
            ui.set_width(360.0);
            title(ui, "Resize the model");
            let units = [(false, "Millimeters", "Sizes in mm"), (true, "Inches", "Sizes in inches")];
            choices(ui, &mut self.inches, &units);
            ui.add_space(4.0);
            let (unit, per) = if self.inches { (" in", INCH) } else { (" mm", 1.0) };
            let sides = [("Width", "From side to side"), ("Depth", "From front to back"), ("Height", "How tall it is")];
            // The height is what people know, so it comes first.
            for side in [2, 0, 1] {
                let (name, hint) = sides[side];
                let mut value = resize.now()[side] / per;
                let range = LEAST / per..=MOST / per;
                if number(ui, name, hint, unit, range, value * 0.005, &mut value) {
                    resize.set(side, value * per);
                }
            }
            if resize.even {
                let mut percent = resize.by.x * 100.0;
                let hint = "100% is the size it had before";
                if number(ui, "Scale", hint, "%", 0.1..=100_000.0, 0.5, &mut percent) {
                    resize.all(percent / 100.0 / resize.by.x);
                }
            }
            let hint = "All sides change alike. Without it, you can make it only taller or only wider.";
            if tick(ui, &mut resize.even, "Keep proportions", hint) && resize.even {
                // The height says how large it is now.
                resize.by = DVec3::splat(resize.by.z);
            }
            ui.add_space(4.0);
            thin_line(ui);
            let was = size_text(resize.size * resize.was, self.inches);
            note(ui, format!("It is {was} now."));
            let whole = self.project.pieces.len() == 1;
            match cut::bed_fit(resize.now(), self.bed) {
                cut::BedFit::TooBig if whole => {
                    note(ui, "In the new size it is too big for your printer in one piece. You can slice it.");
                }
                _ if !whole => note(ui, "All pieces change together, so they still fit each other."),
                _ => {}
            }
            if joined {
                note(ui, "The space in the joints changes with it. For a small size, undo the slices, resize, \
                          and slice again.");
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                stay = button(ui, "Cancel", true).clicked();
                let other = (resize.by - resize.was).abs().max_element() > 1e-6;
                go = main_button(ui, "Resize", other).clicked();
            });
        });
        if go {
            self.apply_size(ctx, resize.by);
        } else if !(stay || modal.should_close()) {
            self.resize = Some(resize);
        }
    }

    fn apply_size(&mut self, ctx: &egui::Context, by: DVec3) {
        let mut project = self.project.clone();
        // Another size right after one takes its place.
        if matches!(project.steps.last(), Some(s) if matches!(s.action, Action::Resize { .. })) {
            let step = project.steps.pop().unwrap();
            project.pieces = step.before.to_vec();
            keep_looks(&mut project.pieces, &self.project.pieces);
        }
        let Some((lo, hi)) = bounds(&project.pieces) else { return };
        // It stays on the ground.
        let about = ((lo + hi) / 2.0).truncate().extend(lo.z);
        self.act_on(ctx, "Resizing…", Action::Resize { by, about }, project, None);
    }
}

/// A number with its name, to drag or type over.
fn number(
    ui: &mut egui::Ui,
    name: &str,
    hint: &str,
    unit: &str,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
    value: &mut f64,
) -> bool {
    ui.horizontal(|ui| {
        label_cell(ui, name, hint);
        let field = egui::DragValue::new(value).suffix(unit).speed(speed).range(range).max_decimals(2);
        // Typing "15" is not meant as 1 first.
        let field = field.update_while_editing(false);
        let r = ui.add_sized(vec2(130.0, 30.0), field).on_hover_text(hint);
        spot(ui, name, &r);
        r.changed()
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use manifold_rust::linalg::Vec3;
    use manifold_rust::manifold::Manifold;

    fn project() -> Project {
        let cube = |x: f64| {
            let solid = Manifold::cube(Vec3::new(10.0, 20.0, 40.0), false).translate(Vec3::new(x, 0.0, 5.0));
            Piece::new("Box".into(), format!("Box {x}"), solid, 0)
        };
        Project { pieces: vec![cube(0.0), cube(10.0)], ..Project::default() }
    }

    #[test]
    fn sides_change_together_or_alone() {
        let mut resize = Resize::new(&project()).unwrap();
        assert!(resize.even && resize.now().distance(DVec3::new(20.0, 20.0, 40.0)) < 1e-9);
        resize.set(2, 4.0 * INCH);
        assert!(resize.now().distance(DVec3::new(50.8, 50.8, 101.6)) < 1e-9);
        resize.even = false;
        resize.set(2, 203.2);
        assert!(resize.now().distance(DVec3::new(50.8, 50.8, 203.2)) < 1e-9);
        // Nothing gets out of hand.
        resize.set(0, 0.0);
        assert!((resize.now().x - LEAST).abs() < 1e-9);
        resize.all(1e9);
        assert!(resize.now().max_element() <= MOST + 1e-6);
        assert_eq!(size_text(DVec3::new(25.4, 50.8, 150.0), true), "1.00 × 2.00 × 5.91 in");
        assert_eq!(size_text(DVec3::new(25.4, 50.8, 150.0), false), "25 × 51 × 150 mm");
    }

    #[test]
    fn pieces_keep_their_place_to_each_other_and_their_colors() {
        let mut project = project();
        let mut mesh = seamcutter::mesh::Mesh::clone(&project.pieces[0].body.mesh());
        mesh.paint = (0..mesh.tris.len()).map(|t| 1 + (t % 3) as u8).collect();
        project.pieces[0] = project.pieces[0].reshaped(Manifold::from_mesh_gl64(&mesh.to_gl()));
        project.pieces[1].visible = false;
        project.pieces[1].mark = 77;
        let about = DVec3::new(10.0, 10.0, 5.0);
        let new = resized(&project.pieces, DVec3::new(0.5, 0.5, 2.0), about).unwrap();
        assert!(new[0].lo.distance(DVec3::new(5.0, 5.0, 5.0)) < 1e-6, "{:?}", new[0].lo);
        assert!(new[1].hi.distance(DVec3::new(15.0, 15.0, 85.0)) < 1e-6, "{:?}", new[1].hi);
        assert!((new[0].hi.x - new[1].lo.x).abs() < 1e-9);
        assert_eq!(new[0].filaments(), [1, 2, 3]);
        assert!(!new[1].visible && new[1].mark == 77 && new[1].name == "Box 10");
        assert!(resized(&project.pieces, DVec3::new(0.0, 1.0, 1.0), about).is_err());
        // The next size counts from the first one.
        let before = Arc::new(std::mem::replace(&mut project.pieces, new));
        let action = Action::Resize { by: DVec3::splat(0.5), about };
        let text = serde_json::to_string(&action).unwrap();
        assert!(serde_json::from_str::<Action>(&text).unwrap() == action);
        project.steps.push(Step { uid: 2, label: String::new(), action, setup: Setup::default(), before });
        let resize = Resize::new(&project).unwrap();
        assert!(resize.size.distance(DVec3::new(20.0, 20.0, 40.0)) < 1e-6 && resize.by.x == 0.5);
    }
}
