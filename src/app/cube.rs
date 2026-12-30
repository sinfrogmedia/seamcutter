//! The cube in the corner that turns with the model. It is dragged to turn the
//! view, and a click on a side, an edge or a corner looks from there.

use super::look::*;
use super::steer::Hand;
use super::*;
use eframe::egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2, vec2};
use glam::{IVec3, Vec3};
use std::f32::consts::{FRAC_PI_2, TAU};

/// Half as long as a side of the cube, in points.
const HALF: f32 = 27.0;
/// How wide and tall the place for the cube is.
const ROOM: f32 = 118.0;
/// From here on, as a part of `HALF`, a side counts as its edge.
const RIM: f32 = 0.6;
/// Seconds that it takes to turn to another side.
const TIME: f64 = 0.28;
/// How much faster the view turns than by dragging beside the model, so that
/// the cube stays under the pointer.
const SPEED: f32 = 2.5;

/// Each side with where it is, and which way its name runs and stands.
const SIDES: [(&str, [Vec3; 3]); 6] = [
    ("Front", [Vec3::NEG_Y, Vec3::X, Vec3::Z]),
    ("Back", [Vec3::Y, Vec3::NEG_X, Vec3::Z]),
    ("Left", [Vec3::NEG_X, Vec3::NEG_Y, Vec3::Z]),
    ("Right", [Vec3::X, Vec3::Y, Vec3::Z]),
    ("Top", [Vec3::Z, Vec3::X, Vec3::Y]),
    ("Bottom", [Vec3::NEG_Z, Vec3::X, Vec3::NEG_Y]),
];

/// The view on its way to another side.
struct Turn {
    from: [f32; 2],
    to: [f32; 2],
    /// Where it was put last. Anything else that moves the view stops this.
    last: [f32; 2],
    start: f64,
    around: DVec3,
}

#[derive(Default)]
pub(super) struct Cube {
    turn: Option<Turn>,
    /// How large the picture with the letters was.
    letters: [usize; 2],
}

/// Where a spot of the cube is on the screen, from its middle.
fn flat(p: Vec3, [right, up]: [Vec3; 2]) -> Vec2 {
    vec2(p.dot(right), -p.dot(up))
}

/// What is at a spot, given from the middle in points: a side, or an edge or a
/// corner as the sum of the sides that meet there.
fn part_at(at: Vec2, view: [Vec3; 2], back: Vec3) -> Option<IVec3> {
    SIDES.iter().filter(|(_, s)| s[0].dot(back) > 0.01).find_map(|(_, [out, along, up])| {
        let (o, a, b) = (flat(*out, view), flat(*along, view), flat(*up, view));
        let q = at / HALF - o;
        let det = a.x * b.y - a.y * b.x;
        let (u, v) = ((q.x * b.y - q.y * b.x) / det, (a.x * q.y - a.y * q.x) / det);
        let rim = |t: f32| if t.abs() < RIM { 0.0 } else { t.signum() };
        (u.abs() <= 1.0 && v.abs() <= 1.0)
            .then(|| (*out + *along * rim(u) + *up * rim(v)).round().as_ivec3())
    })
}

/// How to turn to look from a side, going the short way. From above and below
/// the nearest quarter turn is kept, unless `upright`.
fn way_to(part: IVec3, yaw: f32, upright: bool) -> [f32; 2] {
    let back = part.as_vec3().normalize();
    let to = if part.x != 0 || part.y != 0 {
        back.x.atan2(-back.y)
    } else if upright {
        0.0
    } else {
        (yaw / FRAC_PI_2).round() * FRAC_PI_2
    };
    [yaw + (to - yaw + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0, back.z.clamp(-1.0, 1.0).asin()]
}

impl App {
    /// The cube, next to the card.
    pub(super) fn cube(&mut self, ctx: &egui::Context, whole: Rect) {
        self.go_on_turning(ctx);
        let at = pos2(stage::clear_part(whole).right() - 8.0, whole.top() + 112.0);
        egui::Area::new(egui::Id::unique("cube"))
            .order(egui::Order::Middle)
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(at)
            .fade_in(false)
            .constrain(false)
            .show(ctx, |ui| self.cube_in(ui));
    }

    fn cube_in(&mut self, ui: &mut egui::Ui) {
        let (room, r) = ui.allocate_exact_size(Vec2::splat(ROOM), Sense::click_and_drag());
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, "Rotation cube. Drag it to turn the view")
        });
        spot(ui, "cube", &r);
        if r.dragged() {
            self.cube.turn = None;
            let around = self.middle();
            let d = r.drag_delta() * SPEED;
            self.hand(Hand::Turn, around, r.drag_started());
            self.camera.orbit(d.x, d.y, around);
        }
        let middle = room.center();
        let back = self.camera.back();
        let view = [self.camera.right(), self.camera.up()];
        let over = r.hover_pos().filter(|_| !r.dragged()).and_then(|p| part_at(p - middle, view, back));
        // The side that the view looks at squarely.
        let square = SIDES.iter().find(|(_, s)| s[0].dot(back) > 0.99999).map(|(_, s)| s[0]);

        let mut to = None;
        if let Some(part) = over.filter(|_| r.clicked()) {
            to = Some((part, square == Some(part.as_vec3())));
        }
        let corner = |p: Vec3| middle + flat(p, view) * HALF;
        let light = (view[1] * 0.8 - view[0] * 0.35 + back * 0.6).normalize();
        for (name, [out, along, up]) in SIDES {
            if out.dot(back) <= 0.01 {
                continue;
            }
            let quad = |a: [f32; 2], b: [f32; 2]| {
                [(a[0], b[0]), (a[1], b[0]), (a[1], b[1]), (a[0], b[1])]
                    .map(|(u, v)| corner(out + along * u + up * v))
                    .to_vec()
            };
            let bright = 0.72 + 0.28 * out.dot(light).max(0.0);
            let shade = |c: f32| (c * bright) as u8;
            let fill = Color32::from_rgb(shade(92.0), shade(101.0), shade(116.0));
            let line = Stroke::new(1.0, CARD);
            ui.painter().add(Shape::convex_polygon(quad([-1.0, 1.0], [-1.0, 1.0]), fill, line));
            // What a click would look at, on every side that it is a part of.
            let zones = [(-1.0, [-1.0, -RIM]), (0.0, [-RIM, RIM]), (1.0, [RIM, 1.0])];
            for (u, a) in zones {
                for (v, b) in zones {
                    if over == Some((out + along * u + up * v).round().as_ivec3()) {
                        ui.painter().add(Shape::convex_polygon(quad(a, b), ACCENT, Stroke::NONE));
                    }
                }
            }
            if square == Some(out) {
                let line = Stroke::new(2.0, ACCENT);
                ui.painter().add(Shape::closed_line(quad([-1.0, 1.0], [-1.0, 1.0]), line));
            }
            let color = if over == Some(out.as_ivec3()) { ON_ACCENT } else { TEXT };
            self.side_name(ui, name, color, |p| corner(out + along * p.x - up * p.y));
            if out.dot(back) > 0.2 {
                spot_at(ui, name, Rect::from_center_size(corner(out), Vec2::splat(4.0)));
            }
        }

        // Seen squarely the cube hides the other sides, so arrows go there.
        if square.is_some() {
            let ways = [("right", vec2(1.0, 0.0), view[0]), ("left", vec2(-1.0, 0.0), -view[0])];
            let more = [("up", vec2(0.0, -1.0), view[1]), ("down", vec2(0.0, 1.0), -view[1])];
            for (name, way, side) in ways.into_iter().chain(more) {
                let tip = middle + way * (HALF + 21.0);
                let hit = Rect::from_center_size(middle + way * (HALF + 15.0), Vec2::splat(22.0));
                let a = ui.interact(hit, r.id.with(name), Sense::click());
                let hint = format!("Look at the next side: {name}");
                a.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &hint));
                let color = if a.hovered() || a.has_focus() { ACCENT } else { MUTED };
                let (foot, wide) = (tip - way * 9.0, way.rot90() * 7.0);
                let points = vec![tip, foot + wide, foot - wide];
                ui.painter().add(Shape::convex_polygon(points, color, Stroke::NONE));
                spot(ui, &format!("view {name}"), &a);
                // The view may be turned to between two sides from above.
                let next = side.round().as_ivec3();
                if a.clicked() && next.abs().element_sum() == 1 {
                    to = Some((next, false));
                }
            }
        }

        let home = Rect::from_min_size(room.min, Vec2::splat(28.0));
        let h = ui.interact(home, r.id.with("home"), Sense::click());
        h.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Show the whole model"));
        let on = h.hovered() || h.has_focus();
        if on {
            ui.painter().rect_filled(home, 8.0, RAISED);
        }
        icon(ui.painter(), Icon::Home, home.shrink(5.0), if on { TEXT } else { MUTED });
        spot(ui, "All", &h);
        if h.on_hover_text("Show the whole model (Home)").clicked() {
            self.cube.turn = None;
            self.show_all();
        }

        if let Some((part, upright)) = to {
            let from = [self.camera.yaw, self.camera.pitch];
            let start = ui.input(|i| i.time);
            let to = way_to(part, from[0], upright);
            self.cube.turn = Some(Turn { from, to, last: from, start, around: self.middle() });
            ui.ctx().request_repaint();
        }
        if r.dragged() {
            ui.set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if over.is_some() {
            ui.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        r.on_hover_text("Drag to turn the view.\nClick a side, an edge or a corner to look from there.");
    }

    /// Writes on a side of the cube, slanted as that is. `place` gives the spot
    /// on the screen, with the side going from -1 to 1.
    fn side_name(&mut self, ui: &egui::Ui, name: &str, color: Color32, place: impl Fn(Pos2) -> Pos2) {
        let text = ui.painter().layout_no_wrap(name.to_uppercase(), strong(26.0), color);
        // As wide as the longest name needs, so that all are alike.
        let scale = 1.0 / 60.0;
        let middle = text.rect.center();
        let letters = ui.fonts(|f| f.font_image_resolution());
        if letters != self.cube.letters {
            // It grew, and may again before this is drawn.
            self.cube.letters = letters;
            ui.ctx().request_repaint();
        }
        for row in &text.rows {
            let mut mesh = row.visuals.mesh.clone();
            for v in &mut mesh.vertices {
                let p = (row.pos + v.pos.to_vec2() - middle) * scale;
                v.pos = place(p.to_pos2());
                v.uv = pos2(v.uv.x / letters[0] as f32, v.uv.y / letters[1] as f32);
                v.color = color;
            }
            ui.painter().add(Shape::mesh(mesh));
        }
    }

    /// What the view turns around: what it looks at, or the model's nearest part.
    fn middle(&self) -> DVec3 {
        let target = self.camera.target.as_dvec3();
        bounds(self.project.pieces.iter().filter(|p| p.visible))
            .map_or(target, |(lo, hi)| target.clamp(lo, hi))
    }

    fn go_on_turning(&mut self, ctx: &egui::Context) {
        let Some(turn) = &mut self.cube.turn else { return };
        if turn.last != [self.camera.yaw, self.camera.pitch] {
            self.cube.turn = None;
            return;
        }
        let t = ((ctx.input(|i| i.time) - turn.start) / TIME).clamp(0.0, 1.0) as f32;
        let soft = t * t * (3.0 - 2.0 * t);
        let at = |i: usize| if t < 1.0 { turn.from[i] + (turn.to[i] - turn.from[i]) * soft } else { turn.to[i] };
        turn.last = [at(0), at(1)];
        let (to, around) = (turn.last, turn.around);
        self.hand(Hand::Side, around, true);
        self.camera.turn_to(to[0], to[1], around);
        if t < 1.0 {
            ctx.request_repaint();
        } else {
            self.cube.turn = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::Camera;

    /// Looks from every side, edge and corner, and finds that in the middle.
    #[test]
    fn a_click_looks_from_what_was_clicked() {
        for n in (0..27).filter(|&n| n != 13) {
            let part = IVec3::new(n % 3 - 1, n / 3 % 3 - 1, n / 9 - 1);
            for start in [-7.0, -0.7, 0.4, 3.0, 9.0] {
                let [yaw, pitch] = way_to(part, start, false);
                assert!((yaw - start).abs() < TAU / 2.0 + 1e-3);
                let camera = Camera { yaw, pitch, ..Default::default() };
                let back = camera.back();
                assert!(back.dot(part.as_vec3().normalize()) > 0.9999, "{part} {back}");
                let view = [camera.right(), camera.up()];
                assert_eq!(part_at(flat(part.as_vec3(), view) * HALF * 0.99, view, back), Some(part));
            }
        }
    }

    #[test]
    fn names_read_from_left_to_right_and_beside_the_cube_is_nothing() {
        for (name, [out, along, up]) in SIDES {
            assert_eq!(along.cross(up), out, "{name}");
            let [yaw, pitch] = way_to(out.as_ivec3(), 0.3, true);
            let camera = Camera { yaw, pitch, ..Default::default() };
            assert!(camera.right().dot(along) > 0.999 && camera.up().dot(up) > 0.999, "{name}");
            let view = [camera.right(), camera.up()];
            assert_eq!(part_at(vec2(HALF * 1.1, 0.0), view, camera.back()), None);
        }
    }
}
