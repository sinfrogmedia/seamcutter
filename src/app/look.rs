//! Colors, icons and controls, so that every part of the window looks alike.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Rect, Response, RichText, Sense,
    Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use std::ops::RangeInclusive;
use std::sync::Arc;

pub(super) const BACK: Color32 = Color32::from_rgb(38, 42, 49);
pub(super) const CARD: Color32 = Color32::from_rgb(27, 30, 36);
pub(super) const RAISED: Color32 = Color32::from_rgb(44, 49, 58);
pub(super) const EDGE: Color32 = Color32::from_rgb(58, 64, 74);
pub(super) const TEXT: Color32 = Color32::from_rgb(233, 235, 238);
pub(super) const MUTED: Color32 = Color32::from_rgb(169, 176, 186);
pub(super) const ACCENT: Color32 = Color32::from_rgb(255, 150, 50);
pub(super) const ON_ACCENT: Color32 = Color32::from_rgb(27, 18, 6);
/// Behind something that is chosen.
pub(super) const CHOSEN: Color32 = Color32::from_rgb(58, 42, 23);
pub(super) const GOOD: Color32 = Color32::from_rgb(110, 200, 130);
pub(super) const BAD: Color32 = Color32::from_rgb(244, 112, 100);

pub(super) const CARD_WIDTH: f32 = 372.0;
/// Space between the cards and the window's edge.
pub(super) const MARGIN: f32 = 16.0;
/// Up to this width of the window, not everything fits side by side at the top.
pub(super) const NARROW: f32 = 1260.0;

fn strong_family() -> FontFamily {
    FontFamily::Name("strong".into())
}

pub(super) fn strong(size: f32) -> FontId {
    FontId::new(size, strong_family())
}

pub(super) fn plain(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Sets up fonts and colors once.
pub(super) fn dress(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let folder = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let folder = std::path::Path::new(&folder).join("Fonts");
    let base = fonts.families[&FontFamily::Proportional].clone();
    for (name, file, family) in [
        ("segoe", "segoeui.ttf", FontFamily::Proportional),
        ("segoe strong", "seguisb.ttf", strong_family()),
    ] {
        let mut list = base.clone();
        // Windows' own font, as the rest of the desktop. The built-in one
        // stands in for it where it is missing.
        if let Ok(data) = std::fs::read(folder.join(file)) {
            fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(data)));
            list.insert(0, name.into());
        }
        fonts.families.insert(family, list);
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.interact_size = vec2(36.0, 30.0);
        style.spacing.menu_margin = egui::Margin::same(8);
        style.spacing.icon_width = 18.0;
        style.text_styles.insert(egui::TextStyle::Body, plain(14.5));
        style.text_styles.insert(egui::TextStyle::Button, plain(14.5));
        style.text_styles.insert(egui::TextStyle::Small, plain(12.5));
        style.text_styles.insert(egui::TextStyle::Heading, strong(19.0));
        let v = &mut style.visuals;
        v.override_text_color = None;
        v.weak_text_color = Some(MUTED);
        v.window_fill = CARD;
        v.panel_fill = CARD;
        v.window_stroke = Stroke::new(1.0, EDGE);
        v.menu_corner_radius = CornerRadius::same(12);
        v.window_corner_radius = CornerRadius::same(14);
        v.extreme_bg_color = Color32::from_rgb(17, 19, 23);
        v.selection.bg_fill = Color32::from_rgb(196, 108, 26);
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        v.slider_trailing_fill = true;
        v.hyperlink_color = ACCENT;
        let w = &mut v.widgets;
        for (state, fill, edge, text) in [
            (&mut w.noninteractive, CARD, EDGE, TEXT),
            (&mut w.inactive, RAISED, Color32::TRANSPARENT, TEXT),
            (&mut w.hovered, Color32::from_rgb(56, 62, 73), EDGE, Color32::WHITE),
            (&mut w.active, Color32::from_rgb(66, 73, 86), ACCENT, Color32::WHITE),
            (&mut w.open, Color32::from_rgb(56, 62, 73), EDGE, Color32::WHITE),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, edge);
            state.fg_stroke = Stroke::new(1.0, text);
            state.corner_radius = CornerRadius::same(8);
            state.expansion = 0.0;
        }
    });
}

/// Whether a recording shows only the model.
pub(super) fn bare() -> bool {
    bare_part() > 0
}

pub(super) fn bare_part() -> u8 {
    #[cfg(debug_assertions)]
    return crate::autopilot::BARE.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(debug_assertions))]
    0
}

/// Lets scripted runs find a control by its name.
pub(super) fn spot(ui: &Ui, name: &str, r: &Response) {
    spot_at(ui, name, r.rect);
}

/// The same for a place that is part of something else.
pub(super) fn spot_at(ui: &Ui, name: &str, rect: Rect) {
    #[cfg(debug_assertions)]
    {
        // Asked first, because the context is locked while its data changes.
        let now = ui.ctx().cumulative_pass_nr();
        let id = egui::Id::unique(("spot", name.to_owned()));
        ui.ctx().data_mut(|d| d.insert_temp(id, (rect, now)));
    }
    #[cfg(not(debug_assertions))]
    let _ = (ui, name, rect);
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Icon {
    Flat,
    Draw,
    Around,
    Colors,
    Folder,
    Undo,
    Redo,
    Check,
    Warn,
    Eye,
    EyeOff,
    More,
    Close,
    List,
    Turn,
    Fill,
    Brush,
    Pick,
    Erase,
    Smooth,
    Outline,
    Lock,
    Home,
    Help,
    Size,
}

/// Draws an icon from lines on a 24 by 24 grid.
pub(super) fn icon(painter: &egui::Painter, which: Icon, at: Rect, color: Color32) {
    let scale = at.width().min(at.height()) / 24.0;
    let to = |x: f32, y: f32| at.center() + vec2(x - 12.0, y - 12.0) * scale;
    let stroke = Stroke::new(1.8 * scale.max(0.7), color);
    let path = |points: &[[f32; 2]], closed: bool| {
        let list: Vec<_> = points.iter().map(|p| to(p[0], p[1])).collect();
        painter.add(if closed { Shape::closed_line(list, stroke) } else { Shape::line(list, stroke) });
    };
    let oval = |x: f32, y: f32, rx: f32, ry: f32, from: f32, to_: f32| {
        let list: Vec<_> = (0..=28)
            .map(|i| {
                let a = (from + (to_ - from) * i as f32 / 28.0).to_radians();
                to(x + rx * a.cos(), y + ry * a.sin())
            })
            .collect();
        painter.add(Shape::line(list, stroke));
    };
    match which {
        Icon::Flat => {
            path(&[[3.0, 14.5], [10.5, 10.5], [21.0, 13.5], [13.5, 17.5]], true);
            path(&[[12.0, 3.0], [12.0, 8.0]], false);
            path(&[[12.0, 19.5], [12.0, 22.0]], false);
        }
        Icon::Draw => {
            path(&[[2.5, 17.0], [5.0, 12.0], [7.5, 11.5], [9.5, 14.0], [12.5, 11.0]], false);
            path(&[[13.0, 11.5], [18.5, 4.5], [21.0, 6.5], [15.5, 13.0], [12.5, 14.0]], true);
        }
        Icon::Around => {
            oval(12.0, 12.0, 9.0, 4.0, 0.0, 360.0);
            path(&[[7.0, 4.0], [17.0, 4.0]], false);
            path(&[[8.0, 20.0], [16.0, 20.0]], false);
        }
        Icon::Colors => {
            for [x, y] in [[8.0, 9.0], [16.0, 9.0], [12.0, 16.0]] {
                oval(x, y, 4.0, 4.0, 0.0, 360.0);
            }
        }
        Icon::Folder => {
            path(&[[3.0, 19.0], [3.0, 6.0], [9.0, 6.0], [11.0, 8.5], [21.0, 8.5], [21.0, 19.0]], true);
        }
        Icon::Undo | Icon::Redo => {
            let f = |x: f32| if which == Icon::Undo { x } else { 24.0 - x };
            path(&[[f(8.5), 4.5], [f(4.0), 9.0], [f(8.5), 13.5]], false);
            let mut list = vec![[f(4.0), 9.0]];
            for i in 0..=14 {
                let a = (-90.0 + 180.0 * i as f32 / 14.0_f32).to_radians();
                list.push([f(14.0 + 5.5 * a.cos()), 14.5 + 5.5 * a.sin()]);
            }
            list.push([f(11.0), 20.0]);
            path(&list, false);
        }
        Icon::Check => path(&[[5.0, 13.0], [9.5, 17.5], [19.0, 7.0]], false),
        Icon::Warn => {
            path(&[[12.0, 4.0], [21.0, 20.0], [3.0, 20.0]], true);
            path(&[[12.0, 10.0], [12.0, 14.5]], false);
            path(&[[12.0, 17.0], [12.0, 17.6]], false);
        }
        Icon::Eye | Icon::EyeOff => {
            for sign in [-1.0, 1.0] {
                let arc: Vec<[f32; 2]> = (0..=14)
                    .map(|i| {
                        let t = i as f32 / 14.0;
                        [2.0 + 20.0 * t, 12.0 + sign * 6.2 * (std::f32::consts::PI * t).sin()]
                    })
                    .collect();
                path(&arc, false);
            }
            oval(12.0, 12.0, 2.8, 2.8, 0.0, 360.0);
            if which == Icon::EyeOff {
                path(&[[4.0, 20.0], [20.0, 4.0]], false);
            }
        }
        Icon::More => {
            for x in [6.0, 12.0, 18.0] {
                painter.circle_filled(to(x, 12.0), 1.7 * scale, color);
            }
        }
        Icon::Home => {
            path(&[[3.0, 12.0], [12.0, 4.0], [21.0, 12.0]], false);
            path(&[[6.0, 10.0], [6.0, 20.0], [18.0, 20.0], [18.0, 10.0]], false);
        }
        Icon::Size => {
            path(&[[4.0, 20.0], [20.0, 4.0]], false);
            path(&[[12.5, 4.0], [20.0, 4.0], [20.0, 11.5]], false);
            path(&[[4.0, 12.5], [4.0, 20.0], [11.5, 20.0]], false);
        }
        Icon::Help => {
            oval(12.0, 12.0, 9.5, 9.5, 0.0, 360.0);
            painter.text(to(12.0, 12.0), Align2::CENTER_CENTER, "?", strong(14.0 * scale), color);
        }
        Icon::Close => {
            path(&[[6.0, 6.0], [18.0, 18.0]], false);
            path(&[[18.0, 6.0], [6.0, 18.0]], false);
        }
        Icon::List => {
            for y in [6.0, 12.0, 18.0] {
                path(&[[8.0, y], [20.0, y]], false);
                painter.circle_filled(to(4.0, y), 1.4 * scale, color);
            }
        }
        Icon::Fill => {
            path(&[[4.0, 12.5], [11.5, 5.0], [19.0, 12.5], [11.5, 20.0]], true);
            path(&[[4.0, 12.5], [19.0, 12.5]], false);
            path(&[[9.0, 2.5], [13.5, 7.0]], false);
            path(&[[21.0, 16.0], [21.0, 20.0]], false);
        }
        Icon::Brush => {
            path(&[[20.5, 3.5], [11.0, 13.0]], false);
            path(&[[9.0, 12.0], [12.5, 15.5], [9.5, 19.5], [3.5, 20.5], [6.0, 18.0], [6.0, 14.5]], true);
        }
        Icon::Pick => {
            path(&[[4.0, 20.0], [5.0, 16.0], [13.0, 8.0], [16.0, 11.0], [8.0, 19.0]], true);
            path(&[[11.5, 6.5], [17.5, 12.5]], false);
            path(&[[14.5, 9.5], [19.5, 4.5]], false);
        }
        Icon::Erase => {
            path(&[[3.5, 14.5], [13.5, 4.5], [20.5, 11.5], [12.0, 20.0], [9.0, 20.0]], true);
            path(&[[8.5, 9.5], [15.5, 16.5]], false);
            path(&[[13.0, 20.0], [20.5, 20.0]], false);
        }
        Icon::Smooth => {
            path(&[[3.0, 9.0], [6.0, 5.0], [9.0, 9.0], [12.0, 5.0], [15.0, 9.0], [18.0, 5.0], [21.0, 9.0]], false);
            let wave = |i| [3.0 + i as f32 * 0.75, 17.0 - (i as f32 / 24.0 * std::f32::consts::PI).sin() * 3.0];
            path(&(0..=24).map(wave).collect::<Vec<_>>(), false);
        }
        Icon::Outline => {
            path(&[[5.0, 15.0], [4.0, 8.5], [10.5, 4.5], [19.0, 7.0], [19.5, 14.0], [13.0, 19.5]], false);
            for [x, y] in [[4.0, 8.5], [10.5, 4.5], [19.0, 7.0], [19.5, 14.0], [13.0, 19.5], [5.0, 15.0]] {
                painter.circle_filled(to(x, y), 2.0 * scale, color);
            }
        }
        Icon::Lock => {
            path(&[[5.0, 11.0], [19.0, 11.0], [19.0, 21.0], [5.0, 21.0]], true);
            oval(12.0, 11.0, 4.5, 7.5, 180.0, 360.0);
        }
        Icon::Turn => {
            oval(12.0, 12.0, 8.0, 8.0, -60.0, 220.0);
            path(&[[12.0, 1.5], [16.5, 5.0], [12.5, 9.0]], false);
        }
    }
}

/// Gets the logo ready to be shown at any size.
pub(super) fn logo(ctx: &egui::Context) -> egui::TextureHandle {
    let icon = eframe::icon_data::from_png_bytes(crate::LOGO).unwrap_or_default();
    let size = [icon.width as usize, icon.height as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
    let options = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
    ctx.load_texture("logo", image, options)
}

/// The logo with the name of the program next to it, in the middle.
pub(super) fn banner(ui: &mut Ui, logo: &egui::TextureHandle, size: f32) {
    let name = ui.painter().layout_no_wrap("SeamCutter".to_owned(), strong(size * 0.6), TEXT);
    let gap = size * 0.25;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), size), Sense::hover());
    let left = rect.center().x - (size + gap + name.size().x) / 2.0;
    let at = Rect::from_min_size(pos2(left, rect.top()), Vec2::splat(size));
    let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(logo.id(), at, all, Color32::WHITE);
    let text = pos2(at.right() + gap, rect.center().y - name.size().y / 2.0);
    ui.painter().galley(text, name, TEXT);
}

/// A card that floats over the model.
pub(super) fn card<R>(
    ctx: &egui::Context,
    name: &str,
    pivot: Align2,
    at: egui::Pos2,
    margin: Vec2,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let margin = egui::Margin::symmetric(margin.x as i8, margin.y as i8);
    card_with(ctx, name, pivot, at, margin, add)
}

pub(super) fn card_with<R>(
    ctx: &egui::Context,
    name: &str,
    pivot: Align2,
    at: egui::Pos2,
    margin: egui::Margin,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let frame = egui::Frame::new().fill(CARD).corner_radius(14).inner_margin(margin);
    egui::Area::new(egui::Id::unique(name.to_owned()))
        .order(egui::Order::Middle)
        .pivot(pivot)
        .fixed_pos(at)
        .fade_in(false)
        .constrain(false)
        .show(ctx, |ui| frame.show(ui, add).inner)
}

/// A square button with only an icon.
pub(super) fn icon_button(ui: &mut Ui, which: Icon, name: &str, enabled: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(36.0), sense);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    if enabled && (r.hovered() || r.has_focus()) {
        ui.painter().rect_filled(rect, 9.0, RAISED);
    }
    let color = if enabled { TEXT } else { Color32::from_rgb(96, 103, 114) };
    icon(ui.painter(), which, Rect::from_center_size(rect.center(), Vec2::splat(20.0)), color);
    spot(ui, name, &r);
    r.on_hover_text(name)
}

/// Where the middle of the tools on the left is, up to six, and how tall each is.
/// In a low window they are smaller and stay below what is at the top.
pub(super) fn rail_place(whole: Rect) -> (egui::Pos2, f32) {
    let (top, middle) = (whole.top() + 124.0, whole.center().y - 6.0);
    let tall = if whole.height() < 720.0 { 53.0 } else { 62.0 };
    let half = (tall * 6.0 + 3.0 * 5.0 + 16.0) / 2.0;
    (egui::pos2(whole.left() + MARGIN, middle.max(top + half)), tall)
}

/// The big buttons at the left that pick what to do.
pub(super) fn tool_button(
    ui: &mut Ui,
    tall: f32,
    which: Icon,
    name: &str,
    hint: &str,
    on: bool,
) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(72.0, tall), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    let fill = match (on, r.hovered() || r.has_focus()) {
        (true, _) => ACCENT,
        (_, true) => RAISED,
        _ => CARD,
    };
    ui.painter().rect_filled(rect, 10.0, fill);
    let color = if on { ON_ACCENT } else { TEXT };
    let at = Rect::from_center_size(rect.center() - vec2(0.0, 10.0), Vec2::splat(23.0));
    icon(ui.painter(), which, at, color);
    let font = if on { strong(13.0) } else { plain(13.0) };
    ui.painter().text(rect.center() + vec2(0.0, 17.0), Align2::CENTER_CENTER, name, font, color);
    spot(ui, name, &r);
    r.on_hover_text_at_pointer(hint)
}

/// The one thing to do next.
pub(super) fn main_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let button = egui::Button::new(RichText::new(text).font(strong(16.5)).color(ON_ACCENT))
        .fill(ACCENT)
        .corner_radius(11);
    let size = vec2(ui.available_width(), 46.0);
    let r = ui.add_enabled_ui(enabled, |ui| ui.add_sized(size, button)).inner;
    spot(ui, text, &r);
    r
}

pub(super) fn button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let r = ui.add_enabled(enabled, egui::Button::new(text).min_size(vec2(0.0, 32.0)));
    spot(ui, text, &r);
    r
}

/// Choices side by side. Returns whether another one was picked.
pub(super) fn choices<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    list: &[(T, &str, &str)],
) -> bool {
    choices_with(ui, value, list, 0.0, |_, _, _| {})
}

/// The same for joints, each with a picture of it from the side.
pub(super) fn joints<K: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut K,
    list: &[(K, &str, &str)],
) -> bool {
    choices_with(ui, value, list, 46.0, |painter, at, name| joint(painter, at, name))
}

/// Two parts with what joins them, a bit apart, on a grid of 60 by 40.
fn joint(painter: &egui::Painter, at: Rect, name: &str) {
    let scale = (at.width() / 60.0).min(at.height() / 40.0);
    let to = |p: &[f32; 2]| at.center() + vec2(p[0] - 30.0, p[1] - 20.0) * scale;
    let fill = |points: &[[f32; 2]], color: Color32| {
        let list = points.iter().map(to).collect();
        painter.add(Shape::convex_polygon(list, color, Stroke::NONE));
    };
    let block = |x: [f32; 2], y: [f32; 2], color: Color32| {
        painter.rect_filled(Rect::from_min_max(to(&[x[0], y[0]]), to(&[x[1], y[1]])), 1.5, color);
    };
    let (upper, lower, hole) = (ACCENT, Color32::from_rgb(120, 146, 184), Color32::from_rgb(24, 27, 32));
    let pin = Color32::from_rgb(226, 230, 236);
    match name {
        "Glue" => {
            block([8.0, 52.0], [2.0, 18.5], upper);
            block([8.0, 52.0], [21.5, 38.0], lower);
        }
        "Pegs" | "Dowels" => {
            block([8.0, 52.0], [2.0, 15.0], upper);
            block([8.0, 52.0], [22.0, 38.0], lower);
            let loose = name == "Dowels";
            for x in [19.0, 41.0] {
                block([x - 4.0, x + 4.0], [21.9, 34.0], hole);
                if loose {
                    block([x - 4.0, x + 4.0], [6.0, 15.1], hole);
                    block([x - 2.8, x + 2.8], [8.0, 30.0], pin);
                } else {
                    block([x - 2.8, x + 2.8], [14.0, 30.0], upper);
                }
            }
        }
        _ => {
            block([8.0, 52.0], [2.0, 14.0], upper);
            block([8.0, 52.0], [20.0, 38.0], lower);
            fill(&[[15.0, 19.9], [45.0, 19.9], [41.5, 33.0], [18.5, 33.0]], hole);
            fill(&[[17.0, 13.5], [43.0, 13.5], [39.5, 26.5], [20.5, 26.5]], upper);
        }
    }
}

/// `tall` is how much room the picture above each name has.
fn choices_with<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    list: &[(T, &str, &str)],
    tall: f32,
    picture: impl Fn(&egui::Painter, Rect, &str),
) -> bool {
    let gap = 5.0;
    let width = (ui.available_width() - gap * (list.len() - 1) as f32) / list.len() as f32;
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (item, name, hint) in list {
            let on = value == item;
            let (rect, r) = ui.allocate_exact_size(vec2(width, 36.0 + tall), Sense::click());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *name));
            let fill = match (on, r.hovered() || r.has_focus()) {
                (true, _) => CHOSEN,
                (_, true) => RAISED,
                _ => CARD,
            };
            let edge = Stroke::new(1.5, if on { ACCENT } else { EDGE });
            ui.painter().rect(rect, 9.0, fill, edge, StrokeKind::Inside);
            let font = if on { strong(14.0) } else { plain(14.0) };
            let mut above = rect.shrink(8.0);
            above.max.y = above.min.y + tall - 6.0;
            picture(ui.painter(), above, name);
            let middle = rect.center() + vec2(0.0, tall / 2.0);
            ui.painter().text(middle, Align2::CENTER_CENTER, name, font, TEXT);
            spot(ui, name, &r);
            if r.on_hover_text(*hint).clicked() && !on {
                *value = *item;
                changed = true;
            }
        }
    });
    changed
}

pub(super) struct Row<'a> {
    pub name: &'a str,
    pub hint: &'a str,
    pub unit: &'a str,
    pub range: RangeInclusive<f64>,
}

/// A setting with a slider, and a number that can be dragged or typed over.
pub(super) fn row(ui: &mut Ui, row: Row, value: &mut f64) -> bool {
    let Row { name, hint, unit, range } = row;
    let mut changed = false;
    ui.horizontal(|ui| {
        label_cell(ui, name, hint);
        let number = 80.0;
        ui.spacing_mut().button_padding.x = 4.0;
        ui.spacing_mut().slider_width = (ui.available_width() - number - 10.0).max(40.0);
        let slider = egui::Slider::new(value, range.clone())
            .show_value(false)
            .handle_shape(egui::style::HandleShape::Circle);
        changed |= ui.add(slider).on_hover_text(hint).changed();
        let speed = (range.end() - range.start()) / 400.0;
        let field = egui::DragValue::new(value)
            .suffix(unit)
            .speed(speed)
            .range(range)
            .max_decimals(2);
        let r = ui.add_sized(vec2(number, 28.0), field).on_hover_text(hint);
        spot(ui, name, &r);
        changed |= r.changed();
    });
    changed
}

pub(super) fn label_cell(ui: &mut Ui, name: &str, hint: &str) {
    let (rect, r) = ui.allocate_exact_size(vec2(84.0, 28.0), Sense::hover());
    ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, name, plain(14.5), MUTED);
    if !hint.is_empty() {
        r.on_hover_text(hint);
    }
}

/// A whole number with buttons for one less and one more.
pub(super) fn stepper(ui: &mut Ui, name: &str, hint: &str, value: &mut usize, range: RangeInclusive<usize>) -> bool {
    let before = *value;
    ui.horizontal(|ui| {
        label_cell(ui, name, hint);
        if ui.add_enabled(*value > *range.start(), egui::Button::new("−")).clicked() {
            *value -= 1;
        }
        let field = egui::DragValue::new(value).speed(0.05).range(range.clone());
        ui.add_sized(vec2(44.0, 30.0), field).on_hover_text(hint);
        if ui.add_enabled(*value < *range.end(), egui::Button::new("+")).clicked() {
            *value += 1;
        }
    });
    *value != before
}

pub(super) fn tick(ui: &mut Ui, value: &mut bool, name: &str, hint: &str) -> bool {
    let r = ui.checkbox(value, name);
    spot(ui, name, &r);
    r.on_hover_text(hint).changed()
}

pub(super) fn title(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).font(strong(19.0)).color(TEXT)).wrap());
}

pub(super) fn note(ui: &mut Ui, text: impl Into<String>) {
    ui.add(egui::Label::new(RichText::new(text).size(13.5).color(MUTED)).wrap());
}

pub(super) fn thin_line(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, EDGE);
}

/// Something less used, folded away until asked for.
pub(super) fn fold(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    let title = RichText::new(name).size(14.5).color(TEXT);
    let r = egui::CollapsingHeader::new(title).id_salt(name).show_unindented(ui, add);
    spot(ui, name, &r.header_response);
}

/// The same, but opened or folded away if `open` says so.
pub(super) fn fold_open(ui: &mut Ui, name: &str, open: Option<bool>, add: impl FnOnce(&mut Ui)) {
    let title = RichText::new(name).size(14.5).color(TEXT);
    let header = egui::CollapsingHeader::new(title).id_salt(name).open(open);
    let r = header.show_unindented(ui, add);
    spot(ui, name, &r.header_response);
}

/// A round spot of color, outlined so that black shows too.
pub(super) fn dot(painter: &egui::Painter, at: egui::Pos2, radius: f32, color: Color32) {
    painter.circle(at, radius, color, Stroke::new(1.0, Color32::from_white_alpha(90)));
}

pub(super) fn to_color32(rgb: [f32; 3]) -> Color32 {
    let [r, g, b] = rgb.map(|c| (c * 255.0) as u8);
    Color32::from_rgb(r, g, b)
}

/// Text on a dark plate, to be read over the model.
pub(super) fn tag(painter: &egui::Painter, at: egui::Pos2, text: &str) {
    let galley = painter.layout_no_wrap(text.to_owned(), strong(14.0), TEXT);
    let rect = Rect::from_min_size(at, galley.size()).expand2(vec2(9.0, 5.0));
    painter.rect_filled(rect, 7.0, CARD);
    painter.galley(at, galley, TEXT);
}

pub(super) fn corner(rect: Rect) -> egui::Pos2 {
    pos2(rect.left() + MARGIN, rect.top() + MARGIN)
}
