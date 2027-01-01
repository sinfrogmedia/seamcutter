//! What the app works on: the pieces, the settings of the tools and the steps
//! that led there.

use super::body::Body;
use super::lasso::SNAP;
use eframe::egui::Pos2;
use glam::{DQuat, DVec2, DVec3};
use manifold_rust::manifold::Manifold;
use seamcutter::around::{Loop, Recess};
use seamcutter::cut::{Joint, JointKind, Seam, Shape};
use seamcutter::files::{Group, Settings};
use seamcutter::find::{Dab, Mirror, Spot};
use seamcutter::key::{Key, KeyShape};
use seamcutter::line::DrawnSeam;
use seamcutter::mesh::Mesh;
use seamcutter::paint;
use seamcutter::painter::Op;
use seamcutter::plug::Plug;
use serde::{Deserialize, Serialize};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) const PALETTE: [[f32; 3]; 8] = [
    [0.55, 0.70, 0.86],
    [0.60, 0.80, 0.62],
    [0.87, 0.72, 0.50],
    [0.78, 0.62, 0.84],
    [0.50, 0.80, 0.80],
    [0.88, 0.62, 0.64],
    [0.80, 0.81, 0.50],
    [0.72, 0.74, 0.78],
];

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub(super) fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// Keeps new numbers clear of ones that came out of a file.
pub(super) fn skip_ids(used: u64) {
    NEXT_ID.fetch_max(used.saturating_add(1), Ordering::Relaxed);
}

#[derive(Clone)]
pub(super) struct Piece {
    /// Changes with the shape.
    pub id: u64,
    /// Stays the same when the steps that made the piece are done again.
    pub mark: u64,
    /// Name shared by everything cut from the same original.
    pub base: String,
    pub name: String,
    pub body: Arc<Body>,
    pub lo: DVec3,
    pub hi: DVec3,
    pub color: usize,
    pub visible: bool,
    /// Loose dowels and keys are exported but never cut.
    pub dowel: bool,
    /// The object it is printed in, together with other pieces.
    pub group: Option<Group>,
    pub settings: Settings,
}

impl Piece {
    pub fn new(base: String, name: String, solid: Manifold, color: usize) -> Self {
        let mesh = Mesh::from_solid(&solid);
        Self::of(base, name, Body::new(solid, &mesh), &mesh, color)
    }

    /// `mesh` is that of the body.
    pub fn of(base: String, name: String, body: Body, mesh: &Mesh, color: usize) -> Self {
        let (lo, hi) = mesh.bounds();
        Self {
            id: next_id(),
            mark: 0,
            base,
            name,
            body: Arc::new(body),
            lo,
            hi,
            color,
            visible: true,
            dowel: false,
            group: None,
            settings: vec![],
        }
    }

    /// The same piece with a new shape.
    pub fn reshaped(&self, solid: Manifold) -> Self {
        let new = Self::new(self.base.clone(), self.name.clone(), solid, self.color);
        Self {
            visible: self.visible,
            dowel: self.dowel,
            mark: self.mark,
            group: self.group.clone(),
            settings: self.settings.clone(),
            ..new
        }
    }

    pub fn size(&self) -> DVec3 {
        self.hi - self.lo
    }

    /// The filament everything unpainted is printed with.
    pub fn filament(&self) -> u8 {
        filament_of(&self.settings)
    }

    pub fn set_filament(&mut self, filament: u8) {
        match self.settings.iter_mut().find(|(key, _)| key == "extruder") {
            Some(slot) => slot.1 = filament.to_string(),
            None => self.settings.push(("extruder".into(), filament.to_string())),
        }
    }

    pub fn painted(&self) -> bool {
        self.body.runs().iter().any(|(p, _)| *p != 0 && *p != self.filament())
    }

    /// The filaments that show on it.
    pub fn filaments(&self) -> Vec<u8> {
        let own = self.filament();
        let mut used: Vec<u8> =
            self.body.runs().iter().map(|(n, _)| if *n == 0 { own } else { *n }).collect();
        used.sort_unstable();
        used.dedup();
        used
    }

    /// About how much memory it takes in the undo list.
    fn weight(&self) -> usize {
        self.body.packed_weight()
    }
}

/// The filament that a piece with these settings is printed with.
pub(super) fn filament_of(settings: &Settings) -> u8 {
    let set = settings.iter().find(|(key, _)| key == "extruder");
    set.and_then(|(_, n)| n.parse().ok()).unwrap_or(1).clamp(1, paint::MOST)
}

/// The pieces that belong with this one: the parts printed as one object.
pub(super) fn object_of(pieces: &[Piece], piece: &Piece) -> Vec<Piece> {
    let same = |p: &&Piece| {
        !p.dowel && (p.id == piece.id || (piece.group.is_some() && p.group == piece.group))
    };
    pieces.iter().filter(same).cloned().collect()
}

/// The filaments used by a set of pieces.
pub(super) fn colors_in(set: &[Piece]) -> Vec<u8> {
    let mut used: Vec<u8> = set.iter().flat_map(Piece::filaments).collect();
    used.sort_unstable();
    used.dedup();
    used
}

pub(super) fn bounds<'a>(pieces: impl IntoIterator<Item = &'a Piece>) -> Option<(DVec3, DVec3)> {
    pieces.into_iter().map(|p| (p.lo, p.hi)).reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug, Default)]
pub(super) enum Axis {
    X,
    Y,
    #[default]
    Z,
}

impl Axis {
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn base(self) -> DQuat {
        // Each keeps the seam's local "up" (Y) pointing up on screen.
        match self {
            Axis::X => DQuat::from_mat3(&glam::DMat3::from_cols(DVec3::Y, DVec3::Z, DVec3::X)),
            Axis::Y => DQuat::from_mat3(&glam::DMat3::from_cols(-DVec3::X, DVec3::Z, DVec3::Y)),
            Axis::Z => DQuat::IDENTITY,
        }
    }

    pub fn unit(self) -> DVec3 {
        DVec3::AXES[self.index()]
    }
}

/// The flat seam as the user steers it.
#[derive(Clone, PartialEq, Serialize, Deserialize, Default)]
pub(super) struct SeamTool {
    pub axis: Axis,
    pub pivot: DVec3,
    pub tilt: [f64; 2],
}

impl SeamTool {
    pub fn seam(&self) -> Seam {
        let [a, b] = self.tilt.map(f64::to_radians);
        let rotation = self.axis.base() * DQuat::from_rotation_x(a) * DQuat::from_rotation_y(b);
        Seam { origin: self.pivot, rotation }
    }

    /// The same seam on the other side, and whether what was above it is
    /// below now.
    pub fn mirrored(&self, mirror: &Mirror) -> (Self, bool) {
        let [a, b] = self.tilt;
        let swapped = self.axis.index() == mirror.axis;
        let tilt = match (swapped, self.axis, mirror.axis) {
            (true, ..) => [-a, -b],
            (_, Axis::Z, 1) => [-a, b],
            _ => [a, -b],
        };
        (Self { axis: self.axis, pivot: mirror.point(self.pivot), tilt }, swapped)
    }

    /// Whether the seam on the other side is this one again.
    pub fn is_its_mirror(&self, mirror: &Mirror) -> bool {
        let (a, b) = (self.seam(), self.mirrored(mirror).0.seam());
        a.normal().dot(b.normal()).abs() > 0.9999
            && (a.origin - b.origin).dot(a.normal()).abs() < 0.5
    }
}

/// The ways to slice.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Debug, Default)]
pub(super) enum Tool {
    #[default]
    Flat,
    Draw,
    Around,
    Plug,
}

/// How a line on the surface is put there.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug, Default)]
pub(super) enum Way {
    /// Picking the edge of a color.
    #[default]
    Border,
    Points,
    /// One stroke across a limb.
    Stroke,
    Circle,
    /// A click on what should come off.
    Part,
    /// Painting over what should come off.
    Brush,
    /// Sending colors to one side or the other.
    Sort,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub(super) struct Circle {
    pub center: DVec3,
    pub out: DVec3,
    pub radius: f64,
}

/// A line around something on the surface, while it is made and after.
#[derive(Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub(super) struct Lasso {
    pub way: Way,
    /// The points it runs through; none when it follows a color.
    pub knots: Vec<DVec3>,
    pub closed: bool,
    pub border: Option<Loop>,
    /// Set until a point is moved by hand.
    pub circle: Option<Circle>,
    /// Places where the clicked part could come off, which of them it is, and
    /// how far the line was moved from there.
    pub spots: Vec<Spot>,
    pub spot: usize,
    pub shift: f64,
    pub dabs: Vec<Dab>,
    /// Colored areas that were clicked: a point on each, and its color.
    pub picks: Vec<(DVec3, u8)>,
    /// Those of them whose part gets plain faces for glue.
    pub glue: Vec<(DVec3, u8)>,
}

impl Lasso {
    pub fn clear(&mut self) {
        *self = Self { way: self.way, ..Self::default() };
    }

    pub fn done(&self) -> bool {
        self.border.is_some() || (self.closed && self.knots.len() > 2)
    }

    /// Whether `at` is on the first point. `place` says where a point is on the
    /// screen, if it can be seen.
    pub fn at_start(&self, at: Pos2, place: impl Fn(DVec3) -> Option<Pos2>) -> bool {
        self.knots.first().and_then(|p| place(*p)).is_some_and(|p| p.distance(at) < SNAP)
    }

    /// Closes the line. A last point right on the first one is left out.
    pub fn close(&mut self, place: impl Fn(DVec3) -> Option<Pos2>) {
        let last = self.knots.last().and_then(|p| place(*p));
        if self.knots.len() > 3 && last.is_some_and(|at| self.at_start(at, place)) {
            self.knots.pop();
        }
        self.closed = true;
    }
}

/// Where a color goes when the seam is cut; `None` is cut like the rest.
pub(super) type Sides = Vec<(u8, bool)>;

/// Everything that decides what a cut does.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Setup {
    pub tool: Tool,
    /// The mark of the piece it is for.
    pub selected: Option<u64>,
    pub flat: SeamTool,
    pub line: Option<DrawnSeam>,
    pub around: Lasso,
    pub plugged: Lasso,
    pub joint: Joint,
    /// For seams around the model: a step in a pocket instead of the joint.
    pub recessed: bool,
    pub recess: Recess,
    pub plug: Plug,
    /// Keys placed by hand instead of the joint.
    pub keyed: bool,
    pub keys: Vec<Key>,
    /// What the next key looks like.
    pub key: Key,
    /// Joint centres placed by hand; `None` spreads them automatically.
    pub manual: Option<Vec<DVec2>>,
    /// Cutting every visible piece, not only the selected one.
    pub everything: bool,
    /// Pieces left whole by a cut through everything, on the side above if true.
    pub keeps: Vec<(u64, bool)>,
    /// Cutting colors rather than parts, where there are several.
    pub by_color: bool,
    /// Colors that stay whole, on the side above if true.
    pub sides: Sides,
    /// Whether files number the filaments in use without leaving any out.
    pub close_gaps: bool,
    /// Space around parts that are kept whole.
    pub keep_gap: f64,
    /// How far paint goes into the model when it is split by color.
    pub paint_depth: f64,
    /// The two pieces that colors are sorted into; others go with either.
    pub sorted: Vec<(u8, bool)>,
    /// Slicing the other side of the model in the same way, too.
    pub mirrored: bool,
    /// The middle of the model, once that is known.
    pub mirror: Option<Mirror>,
    /// Radius of the brush.
    pub brush: f64,
    /// Painting what is behind, too.
    pub through: bool,
    /// Taking the brush for a hint at a whole part.
    pub whole_part: bool,
    /// Points on lines made with a stroke or as a circle.
    pub corners: usize,
    /// Corners of a circle; with many it is round.
    pub circle_corners: usize,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            tool: Tool::Flat,
            selected: None,
            flat: SeamTool::default(),
            line: None,
            around: Lasso::default(),
            plugged: Lasso { way: Way::Circle, ..Default::default() },
            joint: Joint::default(),
            recessed: false,
            recess: Recess { depth: 2.0, rim: 3.0, slope: 45.0, gap: 0.15, flip: false, taper: Recess::taper() },
            plug: Plug { depth: 4.0, taper: 0.9, gap: 0.15, flip: false },
            keyed: false,
            keys: vec![],
            key: Key {
                shape: KeyShape::Box,
                at: DVec3::ZERO,
                up: DVec3::Z,
                turn: 0.0,
                size: [5.0, 8.0],
                depth: 5.0,
                taper: 0.9,
                gap: 0.15,
                flip: false,
                loose: false,
            },
            manual: None,
            everything: false,
            keeps: vec![],
            by_color: false,
            sides: vec![],
            close_gaps: false,
            keep_gap: 0.15,
            paint_depth: 2.0,
            sorted: vec![],
            mirrored: false,
            mirror: None,
            brush: 6.0,
            through: true,
            whole_part: true,
            corners: 10,
            circle_corners: 36,
        }
    }
}

impl Setup {
    /// The flat or drawn seam as it stands; `None` until a line is drawn.
    pub fn shape(&self) -> Option<Shape> {
        match self.tool {
            Tool::Flat => Some(Shape::Flat(self.flat.seam())),
            Tool::Draw => self.line.clone().map(Shape::Drawn),
            _ => None,
        }
    }

    /// The line on the surface that this tool uses.
    pub fn lasso(&self) -> Option<&Lasso> {
        match self.tool {
            Tool::Around => Some(&self.around),
            Tool::Plug => Some(&self.plugged),
            _ => None,
        }
    }

    pub fn lasso_mut(&mut self) -> Option<&mut Lasso> {
        match self.tool {
            Tool::Around => Some(&mut self.around),
            Tool::Plug => Some(&mut self.plugged),
            _ => None,
        }
    }

    /// The joint that is cut; keys take its place.
    pub fn real_joint(&self) -> Joint {
        let kind = if self.keyed { JointKind::Plain } else { self.joint.kind };
        Joint { kind, ..self.joint }
    }

    pub fn keep_of(&self, piece: &Piece) -> Option<bool> {
        self.keeps.iter().find(|k| k.0 == piece.mark).map(|k| k.1)
    }

    pub fn side_of(&self, filament: u8) -> Option<bool> {
        self.sides.iter().find(|s| s.0 == filament).map(|s| s.1)
    }

    /// Whether the seam is level, so its sides are an upper and a lower one.
    pub fn level(&self) -> bool {
        self.tool == Tool::Flat && self.flat.axis == Axis::Z
    }

    /// Colors that can be kept whole, if whole colors are what is wanted.
    fn choosable(&self, pieces: &[Piece]) -> Vec<u8> {
        if !(self.everything && self.by_color && matches!(self.tool, Tool::Flat | Tool::Draw)) {
            return vec![];
        }
        let picked = pieces.iter().find(|p| Some(p.mark) == self.selected && !p.dowel);
        picked.map_or(vec![], |p| colors_in(&object_of(pieces, p)))
    }

    /// Whether to choose among colors, not parts.
    pub fn lists_colors(&self, pieces: &[Piece]) -> bool {
        self.choosable(pieces).len() > 1
    }

    /// Whether some colors stay whole, so that the seam has to treat colors,
    /// not parts, as the things to cut.
    pub fn cuts_colors(&self, pieces: &[Piece]) -> bool {
        let used = self.choosable(pieces);
        used.len() > 1 && used.iter().any(|n| self.side_of(*n).is_some())
    }

    /// Whether every color goes wholly to one side, so that no seam is needed.
    pub fn all_sorted(&self, pieces: &[Piece]) -> bool {
        let Some(piece) = pieces.iter().find(|p| Some(p.mark) == self.selected) else {
            return false;
        };
        let used = colors_in(&object_of(pieces, piece));
        let sides: Vec<_> = used.iter().map(|n| self.side_of(*n)).collect();
        !sides.contains(&None) && sides.contains(&Some(true)) && sides.contains(&Some(false))
    }

    /// Forgets what belonged to a seam that has been cut.
    pub fn used(&mut self, whole: bool) {
        self.line = None;
        self.around.clear();
        self.plugged.clear();
        self.keys.clear();
        self.keyed = false;
        self.manual = None;
        self.sorted.clear();
        self.mirrored = false;
        self.keeps.clear();
        if !whole {
            self.sides.clear();
        }
        self.everything = whole;
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) enum Action {
    /// Slicing with the tool in the setup.
    Slice,
    SplitColors,
    /// Colors taken off into objects of their own.
    SeparateColors(Vec<(String, Vec<u8>)>),
    /// Bodies that don't touch become pieces.
    SeparateLoose,
    /// Colors put on in the painter.
    Paint(Vec<Op>),
    /// Everything made larger or smaller. `about` stays where it is.
    Resize { by: DVec3, about: DVec3 },
}

/// Something done to the pieces, kept so that it can be changed later.
#[derive(Clone)]
pub(super) struct Step {
    pub uid: u64,
    pub label: String,
    pub action: Action,
    pub setup: Setup,
    /// The pieces it started from.
    pub before: Arc<Vec<Piece>>,
}

/// Everything undo brings back.
#[derive(Clone, Default)]
pub(super) struct Project {
    pub title: String,
    pub pieces: Vec<Piece>,
    /// The color of each filament.
    pub filaments: Vec<[u8; 3]>,
    /// The filaments in the order the user put them in, which numbers them on
    /// the screen and in files. The model itself keeps the numbers it has, so
    /// nothing has to be painted again. May leave out some.
    pub order: Vec<u8>,
    pub steps: Vec<Step>,
    /// Tells one state from another, to know what has been saved.
    pub version: u64,
}

impl Project {
    /// Whether there are filament colors to show.
    pub fn colored(&self) -> bool {
        !self.filaments.is_empty() || self.pieces.iter().any(Piece::painted)
    }

    pub fn filament_color(&self, filament: u8) -> [f32; 3] {
        let index = filament.max(1) as usize - 1;
        match self.filaments.get(index) {
            // Black would vanish into the background.
            Some(rgb) => rgb.map(|c| 0.13 + 0.87 * c as f32 / 255.0),
            None => PALETTE[index % PALETTE.len()],
        }
    }

    pub fn filament_name(&self, filament: u8) -> String {
        let number = self.number(filament);
        match self.filaments.get(filament.max(1) as usize - 1) {
            Some(rgb) => format!("{} (filament {number})", color_name(*rgb)),
            None => format!("Filament {number}"),
        }
    }

    /// The names of all filaments with a color.
    pub fn filament_names(&self) -> Vec<String> {
        (1..=self.count()).map(|n| self.filament_name(n)).collect()
    }

    fn count(&self) -> u8 {
        self.filaments.len().min(255) as u8
    }

    /// All filaments with a color, in the order the user wants.
    pub fn ordered(&self) -> Vec<u8> {
        ordered(&self.order, self.count())
    }

    /// The number that a filament has for the user.
    pub fn number(&self, filament: u8) -> u8 {
        let at = self.ordered().iter().position(|n| *n == filament);
        at.map_or(filament, |i| i as u8 + 1)
    }

    /// Sorts filaments the way the user did.
    pub fn sorted(&self, mut list: Vec<u8>) -> Vec<u8> {
        list.sort_by_key(|n| self.number(*n));
        list
    }

    /// Puts the filaments in another order. Pieces that are called after their
    /// filament get its new number.
    pub fn reorder(&mut self, order: Vec<u8>) {
        let old = self.filament_names();
        self.order = order;
        let new = self.filament_names();
        for p in &mut self.pieces {
            let at = p.filament() as usize - 1;
            if let (Some(old), Some(new)) = (old.get(at), new.get(at)) {
                for name in [&mut p.name, &mut p.base] {
                    if name == old {
                        name.clone_from(new);
                    }
                }
            }
        }
    }
}

/// Every filament once: first those in `order`, then the others.
pub(super) fn ordered(order: &[u8], count: u8) -> Vec<u8> {
    let mut list: Vec<u8> = Vec::new();
    for n in order.iter().copied().chain(1..=count) {
        if (1..=count).contains(&n) && !list.contains(&n) {
            list.push(n);
        }
    }
    list
}

/// How much memory the pieces of these states take beyond those of `now`.
pub(super) fn extra_weight<'a>(now: &Project, others: impl Iterator<Item = &'a Project>) -> usize {
    let all = |p: &'a Project| p.pieces.iter().chain(p.steps.iter().flat_map(|s| s.before.iter()));
    let mut seen: Vec<u64> = now.pieces.iter().map(|p| p.id).collect();
    seen.extend(now.steps.iter().flat_map(|s| s.before.iter()).map(|p| p.id));
    let mut seen: std::collections::HashSet<u64> = seen.into_iter().collect();
    others.flat_map(all).filter(|p| seen.insert(p.id)).map(Piece::weight).sum()
}

/// A number that only depends on where a piece came from.
pub(super) fn mark(step: u64, from: u64, index: usize) -> u64 {
    let mut hasher = DefaultHasher::new();
    (step, from, index).hash(&mut hasher);
    // Files keep it in JSON, where numbers are only sure up to 53 bits.
    (hasher.finish() >> 11).max(1)
}

/// The name of one side of something, also when it was a side already.
pub(super) fn side_name(name: &str, side: &str, index: usize) -> String {
    let last = name.rsplit(' ').next().unwrap_or_default();
    let number = index + 1;
    if last.starts_with(|c: char| c.is_ascii_digit())
        && last.chars().all(|c| c.is_ascii_digit() || c == '.')
        && last != name
    {
        format!("{name}.{number}")
    } else if ["upper", "lower", "A", "B"].contains(&last) && last != name {
        format!("{name} {number}")
    } else {
        format!("{name} {side}")
    }
}

/// An everyday name for a color.
pub(super) fn color_name(rgb: [u8; 3]) -> &'static str {
    let [r, g, b] = rgb.map(|c| c as f32);
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let range = high - low;
    if high < 45.0 {
        return "Black";
    }
    if range < 22.0 {
        return if low > 225.0 { "White" } else { "Gray" };
    }
    let hue = 60.0
        * if high == r {
            ((g - b) / range).rem_euclid(6.0)
        } else if high == g {
            (b - r) / range + 2.0
        } else {
            (r - g) / range + 4.0
        };
    match hue {
        15.0..50.0 if range / high < 0.45 && high > 170.0 => "Beige",
        10.0..50.0 if high < 170.0 => "Brown",
        15.0..45.0 => "Orange",
        45.0..70.0 => "Yellow",
        70.0..165.0 => "Green",
        165.0..200.0 => "Teal",
        200.0..260.0 => "Blue",
        260.0..295.0 => "Purple",
        295.0..345.0 => "Pink",
        _ => "Red",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filaments_go_by_the_order_the_user_wants() {
        let colors = vec![[255, 255, 255], [0, 0, 0], [250, 20, 20]];
        let mut project = Project { filaments: colors, ..Default::default() };
        assert_eq!(project.ordered(), [1, 2, 3]);
        project.reorder(vec![3, 1, 2]);
        assert_eq!([1, 2, 3, 4].map(|n| project.number(n)), [2, 3, 1, 4]);
        assert_eq!(project.filament_name(3), "Red (filament 1)");
        assert_eq!(project.sorted(vec![1, 2, 3]), [3, 1, 2]);
        // A new color comes last, whatever a file says about the others.
        project.filaments.push([0, 0, 255]);
        assert_eq!(project.ordered(), [3, 1, 2, 4]);
        assert_eq!(ordered(&[9, 2, 2, 0], 3), [2, 1, 3]);
    }
}

#[cfg(test)]
mod line_tests {
    use super::*;

    #[test]
    fn a_line_closes_at_its_first_point() {
        let place = |p: DVec3| (p.z >= 0.0).then(|| Pos2::new(p.x as f32, p.y as f32));
        let knots = |list: &[[f64; 3]]| list.iter().map(|p| DVec3::from_array(*p)).collect();
        let round = [[0.0, 0.0, 1.0], [90.0, 0.0, 1.0], [90.0, 90.0, 1.0]];
        let mut lasso = Lasso { knots: knots(&round), ..Default::default() };
        assert!(lasso.at_start(Pos2::new(0.0, 0.0), place) && lasso.at_start(Pos2::new(6.0, 0.0), place));
        assert!(!lasso.at_start(Pos2::new(30.0, 0.0), place));
        lasso.close(place);
        assert!(lasso.done() && lasso.knots.len() == 3);
        // One that was put right beside the first point goes.
        let near = [round[0], round[1], round[2], [6.0, 0.0, 1.0]];
        let mut lasso = Lasso { knots: knots(&near), ..Default::default() };
        lasso.close(place);
        assert!(lasso.done() && lasso.knots.len() == 3);
        // The first point is behind the model.
        let lasso = Lasso { knots: knots(&[[0.0, 0.0, -1.0], round[1], round[2]]), ..Default::default() };
        assert!(!lasso.at_start(Pos2::new(0.0, 0.0), place));
    }
}
