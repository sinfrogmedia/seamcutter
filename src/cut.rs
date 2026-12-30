//! Cutting a solid along a seam and adding joints.
//!
//! All the work happens in the seam's own coordinates. "Above" is +z, the way
//! the pieces pull apart. A flat seam is the plane z = 0; a drawn one rises and
//! falls around it.

use crate::line::{self, DrawnSeam, Path};
use crate::mesh::{Mesh, dv, mv, signed_volume, sweep};
use crate::pick::Picker;
use crate::stop;
use serde::{Deserialize, Serialize};
use glam::{DMat3, DQuat, DVec2, DVec3};
use manifold_rust::cross_section::CrossSection;
use manifold_rust::linalg::{Mat3x4, Vec2, Vec3};
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error, OpType, Polygons};
use std::ops::Deref;
use std::f64::consts::TAU;

pub type Outline = Vec<Vec<DVec2>>;

/// A flat seam: a point on it and its rotation from the XY plane.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Seam {
    pub origin: DVec3,
    pub rotation: DQuat,
}

impl Seam {
    pub fn normal(&self) -> DVec3 {
        self.rotation * DVec3::Z
    }

    pub fn to_world(&self, p: DVec3) -> DVec3 {
        self.origin + self.rotation * p
    }

    fn into_local(self, solid: &Manifold) -> Manifold {
        let r = DMat3::from_quat(self.rotation).transpose();
        solid.transform(&mat(r, -(r * self.origin)))
    }

    fn into_world(self, solid: &Manifold) -> Manifold {
        solid.transform(&mat(DMat3::from_quat(self.rotation), self.origin))
    }
}

/// Grows an outline, or shrinks it when negative, with finely rounded corners.
/// Left alone, the library cuts corners on small distances.
fn grow(section: &CrossSection, by: f64) -> CrossSection {
    const ROUND: i32 = 1;
    section.offset_with_params(by, ROUND, 2.0, 48)
}

pub(crate) fn mat(r: DMat3, t: DVec3) -> Mat3x4 {
    let v = |c: DVec3| Vec3::new(c.x, c.y, c.z);
    Mat3x4::from_cols(v(r.x_axis), v(r.y_axis), v(r.z_axis), v(t))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum JointKind {
    /// Older projects can hold dovetails, which are gone.
    #[serde(alias = "Dovetail")]
    Plain,
    Pegs,
    Dowels,
}

/// Joint sizes in millimetres and degrees.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Joint {
    pub kind: JointKind,
    /// Swaps which side gets the pegs.
    pub flip: bool,
    /// Space left all round between the two halves of a joint.
    pub gap: f64,
    pub diameter: f64,
    /// How far a peg or dowel reaches into each side.
    pub depth: f64,
    /// Joints per separate area of the seam.
    pub count: usize,
    /// Least material to leave around a peg hole.
    pub wall: f64,
}

impl Default for Joint {
    fn default() -> Self {
        Self {
            kind: JointKind::Pegs,
            flip: false,
            gap: 0.15,
            diameter: 5.0,
            depth: 6.0,
            count: 2,
            wall: 1.2,
        }
    }
}

impl Joint {
    fn hole_radius(&self) -> f64 {
        self.diameter / 2.0 + self.gap
    }

    fn hole_depth(&self) -> f64 {
        self.depth + self.gap
    }

    /// How far a peg is sunk into its own side so the two fuse.
    fn root(&self) -> f64 {
        (self.depth * 0.25).min(0.5)
    }

    /// +1 when the holes for pegs are above the seam, -1 when below.
    fn socket_side(&self) -> f64 {
        if self.flip { -1.0 } else { 1.0 }
    }
}

/// Either kind of seam.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Flat(Seam),
    Drawn(DrawnSeam),
}

impl From<&Seam> for Shape {
    fn from(seam: &Seam) -> Self {
        Shape::Flat(*seam)
    }
}

impl From<&DrawnSeam> for Shape {
    fn from(seam: &DrawnSeam) -> Self {
        Shape::Drawn(seam.clone())
    }
}

impl From<&Shape> for Shape {
    fn from(shape: &Shape) -> Self {
        shape.clone()
    }
}

/// A drawn seam worked out for one model.
struct Curve {
    seam: DrawnSeam,
    path: Path,
    /// Coordinates for joints: Z is the way the pieces pull apart and Y runs
    /// straight into the view.
    frame: Seam,
    /// The line as height over X in `frame`; empty when nothing pulls apart.
    profile: Vec<DVec2>,
    /// X and Z of `frame` within the drawing plane.
    along: DVec2,
    pull: DVec2,
    reach: f64,
}

impl Curve {
    fn new(seam: DrawnSeam, solid: &Manifold) -> Result<Self, String> {
        let b = solid.bounding_box();
        let reach = line::reach(dv(b.min), dv(b.max), seam.view.origin);
        let path = seam.path(reach)?;
        let pull = path.pull.unwrap_or(DVec2::Y);
        let along = -pull.perp();
        let axes = DMat3::from_cols(along.extend(0.0), DVec3::NEG_Z, pull.extend(0.0));
        let rotation = (seam.view.rotation * DQuat::from_mat3(&axes)).normalize();
        let frame = Seam { origin: seam.view.origin, rotation };
        let profile = match path.pull {
            Some(_) => {
                path.points.iter().map(|p| DVec2::new(p.dot(along), p.dot(pull))).collect()
            }
            None => vec![],
        };
        Ok(Self { seam, path, frame, profile, along, pull, reach })
    }

    /// The "above" side as a solid in `frame`, grown by `gap`.
    fn cutter(&self, gap: f64) -> Manifold {
        let ring = self.path.region.iter().map(|p| Vec2::new(p.x, p.y)).collect();
        let mut section = CrossSection::new(vec![ring]);
        if gap > 0.0 {
            section = grow(&section, gap);
        }
        let depth = self.reach * 2.0 + 10.0;
        let prism =
            Manifold::extrude(&section.to_polygons(), depth * 2.0, 0, 0.0, Vec2::new(1.0, 1.0))
                .translate(Vec3::new(0.0, 0.0, -depth));
        self.frame.into_local(&self.seam.view.into_world(&prism))
    }

    /// The solid as the viewer sees it. Lines of sight run along an axis then.
    /// Others are slow, as the library looks at all that is in the box around
    /// a line.
    fn seen(&self, solid: &Manifold) -> Manifold {
        self.seam.view.into_local(solid)
    }

    /// Where a line of sight through `at` is inside the solid, as Y in `frame`.
    /// `seen` is what the function of that name makes of it.
    fn sight(&self, seen: &Manifold, at: DVec2) -> Vec<(f64, f64)> {
        let depth = self.reach * 1.1 + 1.0;
        let end = |z: f64| mv(at.extend(z));
        let mut inside = 0;
        let mut spans = Vec::new();
        let mut from = 0.0;
        // Travel away from the viewer, which is +Y in `frame`.
        for hit in seen.ray_cast(end(depth), end(-depth)) {
            let y = depth * (2.0 * hit.distance - 1.0);
            let before = inside;
            inside += if hit.normal.z > 0.0 { 1 } else { -1 };
            if before <= 0 && inside > 0 {
                from = y;
            } else if before > 0 && inside <= 0 && y > from {
                spans.push((from, y));
            }
        }
        spans
    }

    /// The cut face as (X, spans in Y). X is the distance along the line when
    /// the pieces don't pull apart.
    fn columns(&self, seen: &Manifold) -> Vec<(f64, Vec<(f64, f64)>)> {
        const COLUMNS: usize = 120;
        let mut points = self.profile.clone();
        let flat = !points.is_empty();
        if !flat {
            let mut ring = self.path.points.clone();
            if self.seam.closed {
                ring.push(ring[0]);
            }
            let mut s = 0.0;
            points = ring
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    s += if i > 0 { p.distance(ring[i - 1]) } else { 0.0 };
                    DVec2::new(s, i as f64)
                })
                .collect();
        }
        let at = |x: f64| -> DVec2 {
            let v = height(&points, x);
            if flat {
                return self.along * x + self.pull * v;
            }
            let n = self.path.points.len();
            let i = v.floor() as usize;
            self.path.points[i % n].lerp(self.path.points[(i + 1) % n], v.fract())
        };
        let (mut lo, mut hi) = (points[0].x, points[points.len() - 1].x);
        if flat {
            (lo, hi) = (lo.max(-self.reach), hi.min(self.reach));
        }
        let sample = |lo: f64, hi: f64| -> Vec<(f64, Vec<(f64, f64)>)> {
            (0..COLUMNS)
                .map(|i| {
                    let x = lo + (hi - lo) * (i as f64 + 0.5) / COLUMNS as f64;
                    (x, self.sight(seen, at(x)))
                })
                .collect()
        };
        // Look coarsely first, then closely where the model is.
        let rough = sample(lo, hi);
        let step = (hi - lo) / COLUMNS as f64;
        let first = rough.iter().find(|c| !c.1.is_empty());
        let last = rough.iter().rfind(|c| !c.1.is_empty());
        match (first, last) {
            (Some(a), Some(b)) => sample((a.0 - step).max(lo), (b.0 + step).min(hi)),
            _ => vec![],
        }
    }

    /// Lowest and highest the seam gets within `radius` of X.
    fn span(&self, x: f64, radius: f64) -> (f64, f64) {
        profile_span(&self.profile, x, radius)
    }

    /// Like [`joint_room`], for a seam that isn't flat.
    fn room(&self, seen: &Manifold, columns: &[(f64, Vec<(f64, f64)>)], joint: &Joint) -> CrossSection {
        let radius = joint.hole_radius() + joint.wall;
        let reach = joint.hole_depth() + joint.wall;
        let side = joint.socket_side();
        let room = columns
            .iter()
            .map(|(x, face)| {
                let (lo, hi) = self.span(*x, radius);
                // Too steep here for a joint to hold.
                if face.is_empty() || hi - lo > radius * 2.0 {
                    return (*x, vec![]);
                }
                let base = |side: f64| if side > 0.0 { hi } else { lo };
                let mut heights: Vec<f64> =
                    [0.0, 0.33, 0.67, 1.0].map(|k| base(side) + side * reach * k).to_vec();
                if joint.kind == JointKind::Dowels {
                    heights.extend([0.0, 0.33, 0.67, 1.0].map(|k| base(-side) - side * reach * k));
                } else {
                    heights.push(base(-side) - side * joint.root());
                }
                let mut allowed = vec![(f64::MIN, f64::MAX)];
                for k in -3..=3 {
                    let dx = radius * k as f64 / 3.0;
                    let inset = (radius * radius - dx * dx).max(0.0).sqrt();
                    let surface = height(&self.profile, x + dx);
                    for h in heights.iter().copied().chain([surface]) {
                        if allowed.is_empty() {
                            return (*x, allowed);
                        }
                        let at = self.along * (x + dx) + self.pull * h;
                        let spans = self.sight(seen, at);
                        allowed = overlap(&allowed, &spans, inset);
                    }
                }
                (*x, allowed)
            })
            .collect::<Vec<_>>();
        section_of(&room)
    }
}

/// Height of a line of (x, height) points at `x`.
fn height(points: &[DVec2], x: f64) -> f64 {
    let i = points.partition_point(|p| p.x <= x).clamp(1, points.len() - 1);
    let (a, b) = (points[i - 1], points[i]);
    if b.x - a.x < 1e-12 {
        return b.y;
    }
    a.y + (b.y - a.y) * ((x - a.x) / (b.x - a.x)).clamp(0.0, 1.0)
}

fn profile_span(profile: &[DVec2], x: f64, radius: f64) -> (f64, f64) {
    if profile.is_empty() {
        return (0.0, 0.0);
    }
    let ends = [height(profile, x - radius), height(profile, x + radius)];
    profile
        .iter()
        .filter(|p| (p.x - x).abs() < radius)
        .map(|p| p.y)
        .chain(ends)
        .fold((f64::MAX, f64::MIN), |(lo, hi), h| (lo.min(h), hi.max(h)))
}

/// What two lists of spans share, after shrinking the second by `inset`.
fn overlap(a: &[(f64, f64)], b: &[(f64, f64)], inset: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for &(a0, a1) in a {
        for &(b0, b1) in b {
            let (lo, hi) = (a0.max(b0 + inset), a1.min(b1 - inset));
            if lo < hi {
                out.push((lo, hi));
            }
        }
    }
    out
}

/// Joins evenly spaced columns of spans into an area.
fn section_of(columns: &[(f64, Vec<(f64, f64)>)]) -> CrossSection {
    let mut shapes: Polygons = Vec::new();
    let mut quad = |x0: f64, a: (f64, f64), x1: f64, b: (f64, f64)| {
        shapes.push(vec![
            Vec2::new(x0, a.0),
            Vec2::new(x1, b.0),
            Vec2::new(x1, b.1),
            Vec2::new(x0, a.1),
        ]);
    };
    for pair in columns.windows(2) {
        let [(x0, a), (x1, b)] = pair else { continue };
        if a.len() == b.len() {
            a.iter().zip(b).for_each(|(a, b)| quad(*x0, *a, *x1, *b));
        } else {
            let middle = (x0 + x1) / 2.0;
            a.iter().for_each(|a| quad(*x0, *a, middle, *a));
            b.iter().for_each(|b| quad(middle, *b, *x1, *b));
        }
    }
    CrossSection::new(shapes)
}

/// What a seam would look like. Positions are in the coordinates of `frame`.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub outline: Outline,
    /// Where the centre of a peg or dowel fits.
    pub room: Outline,
    pub joints: Vec<DVec2>,
    pub frame: Option<Seam>,
    /// A drawn seam's height over X; empty when it is flat.
    pub profile: Vec<DVec2>,
    /// The pieces interlock, so they slide together instead of pulling apart.
    pub slides: bool,
    /// Why the seam can't be used.
    pub problem: Option<String>,
}

impl Preview {
    pub fn fits(&self, p: DVec2) -> bool {
        inside(&self.room, p)
    }

    pub fn bounds(&self) -> Option<(DVec2, DVec2)> {
        bounds(&self.outline)
    }

    /// Heights where a joint at `p` starts reaching into the lower and the
    /// upper side.
    pub fn span(&self, p: DVec2, joint: &Joint) -> (f64, f64) {
        profile_span(&self.profile, p.x, joint.hole_radius() + joint.wall)
    }
}

fn bounds(outline: &Outline) -> Option<(DVec2, DVec2)> {
    let mut points = outline.iter().flatten();
    let first = *points.next()?;
    Some(points.fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p))))
}

fn outline(section: &CrossSection) -> Outline {
    section
        .to_polygons()
        .iter()
        .map(|ring| ring.iter().map(|p| DVec2::new(p.x, p.y)).collect())
        .collect()
}

/// Even-odd test, so holes in the outline count as outside.
pub fn inside(outline: &Outline, p: DVec2) -> bool {
    let mut odd = false;
    for ring in outline {
        for (i, a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                odd = !odd;
            }
        }
    }
    odd
}

/// Works out the seam's outline and where its joints go. `manual` holds joint
/// positions chosen by the user; without it they are spread out automatically.
pub fn preview(
    solid: &Manifold,
    shape: impl Into<Shape>,
    joint: &Joint,
    manual: Option<&[DVec2]>,
) -> Preview {
    let round = matches!(joint.kind, JointKind::Pegs | JointKind::Dowels);
    match shape.into() {
        Shape::Flat(seam) => {
            let local = seam.into_local(solid);
            let section = local.slice(0.0);
            let mut out = Preview {
                outline: outline(&section),
                frame: Some(seam),
                ..Default::default()
            };
            if out.outline.is_empty() {
            } else if round {
                let room = joint_room(&local, &section, joint);
                place(&mut out, &section, &room, joint, manual);
            }
            out
        }
        Shape::Drawn(seam) => {
            let curve = match Curve::new(seam, solid) {
                Ok(curve) => curve,
                Err(problem) => return Preview { problem: Some(problem), ..Default::default() },
            };
            let seen = curve.seen(solid);
            let columns = curve.columns(&seen);
            let section = section_of(&columns);
            let mut out = Preview {
                outline: outline(&section),
                frame: Some(curve.frame),
                profile: curve.profile.clone(),
                slides: curve.profile.is_empty(),
                ..Default::default()
            };
            if round && !out.slides && !out.outline.is_empty() {
                let room = curve.room(&seen, &columns, joint);
                place(&mut out, &section, &room, joint, manual);
            }
            out
        }
    }
}

fn place(
    out: &mut Preview,
    section: &CrossSection,
    room: &CrossSection,
    joint: &Joint,
    manual: Option<&[DVec2]>,
) {
    out.room = outline(room);
    out.joints = match manual {
        Some(points) => points.to_vec(),
        None => section
            .decompose()
            .iter()
            .flat_map(|island| {
                let room = room.intersection(island);
                // Stay well inside when there is space to.
                let b = island.bounds();
                let extra = (b.max.x - b.min.x).min(b.max.y - b.min.y) * 0.12;
                let deep = grow(&room, -extra);
                spread(if deep.is_empty() { &room } else { &deep }, joint)
            })
            .collect(),
    };
}

/// The area where a hole keeps a wall of material around it at every depth.
fn joint_room(local: &Manifold, section: &CrossSection, joint: &Joint) -> CrossSection {
    let side = joint.socket_side();
    let reach = joint.hole_depth() + joint.wall;
    let mut heights = vec![reach * 0.25, reach * 0.5, reach * 0.75, reach].into_iter()
        .map(|h| h * side)
        .collect::<Vec<_>>();
    if joint.kind == JointKind::Dowels {
        heights.extend(heights.clone().iter().map(|h| -h));
    } else {
        heights.push(-side * joint.root());
    }
    let inset = -(joint.hole_radius() + joint.wall);
    let mut room = grow(section, inset);
    for h in heights {
        if room.is_empty() {
            break;
        }
        room = room.intersection(&grow(&local.slice(h), inset));
    }
    room
}

/// Picks up to `joint.count` well separated points inside `room`.
fn spread(room: &CrossSection, joint: &Joint) -> Vec<DVec2> {
    const ROWS: usize = 100;
    let area = outline(room);
    let Some((lo, hi)) = bounds(&area) else { return vec![] };
    let step = ((hi - lo).max_element() / ROWS as f64).max(1e-6);
    let mut points = Vec::new();
    // Half-step rows avoid running exactly along edges.
    let rows = (((hi.y - lo.y) / step).ceil() as usize).max(1);
    for row in 0..rows {
        let y = lo.y + (hi.y - lo.y) * (row as f64 + 0.5) / rows as f64;
        let mut xs: Vec<f64> = Vec::new();
        for ring in &area {
            for (i, a) in ring.iter().enumerate() {
                let b = ring[(i + 1) % ring.len()];
                if (a.y > y) != (b.y > y) {
                    xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        for span in xs.chunks_exact(2) {
            let n = ((span[1] - span[0]) / step).ceil().max(1.0) as usize;
            for i in 0..n {
                let x = span[0] + (span[1] - span[0]) * (i as f64 + 0.5) / n as f64;
                points.push(DVec2::new(x, y));
            }
        }
    }
    if points.is_empty() || joint.count == 0 {
        return vec![];
    }
    let middle = points.iter().sum::<DVec2>() / points.len() as f64;
    let by_distance =
        |a: &&DVec2, b: &&DVec2| a.distance_squared(middle).total_cmp(&b.distance_squared(middle));
    if joint.count == 1 {
        return points.iter().min_by(by_distance).copied().into_iter().collect();
    }
    // Start at the edge, then keep adding the point farthest from the rest.
    let mut chosen = vec![*points.iter().max_by(by_distance).unwrap()];
    let mut nearest: Vec<f64> = points.iter().map(|p| p.distance(chosen[0])).collect();
    let min_spacing = 2.0 * joint.hole_radius() + joint.wall;
    while chosen.len() < joint.count {
        let (best, distance) = nearest
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        if distance < min_spacing {
            break;
        }
        chosen.push(points[best]);
        for (d, p) in nearest.iter_mut().zip(&points) {
            *d = d.min(p.distance(points[best]));
        }
    }
    chosen
}

/// A round pin through the given (height, radius) steps.
fn pin(centre: DVec2, steps: &[(f64, f64)]) -> Manifold {
    const SEGMENTS: usize = 48;
    let points: Vec<Vec3> = steps
        .iter()
        .flat_map(|&(z, r)| {
            (0..SEGMENTS).map(move |i| {
                let p = centre + DVec2::from_angle(TAU * i as f64 / SEGMENTS as f64) * r;
                Vec3::new(p.x, p.y, z)
            })
        })
        .collect();
    Manifold::hull(&points)
}

pub struct CutResult {
    pub above: Manifold,
    pub below: Manifold,
    pub dowels: Vec<Manifold>,
    pub warnings: Vec<String>,
}

/// Cuts `solid` along a seam. `joints` are peg or dowel centres in seam
/// coordinates, normally taken from [`preview`].
pub fn cut(
    solid: &Manifold,
    shape: impl Into<Shape>,
    joint: &Joint,
    joints: &[DVec2],
) -> Result<CutResult, String> {
    cut_held(solid, shape, joint, joints)
}

/// Like `Manifold::batch_boolean`, without a copy of the first one.
fn one_by_one(first: Manifold, others: &[Manifold], op: OpType) -> Manifold {
    others.iter().fold(first, |body, other| stop::boolean(&body, other, op))
}

/// The same as `cut`, but lets go of the solid early on, as large ones take a
/// lot of memory. For the same reason nothing here is kept for longer than it
/// is needed.
pub fn cut_held(
    solid: impl Deref<Target = Manifold>,
    shape: impl Into<Shape>,
    joint: &Joint,
    joints: &[DVec2],
) -> Result<CutResult, String> {
    // A drawn seam brings its "above" side as a solid, and the same grown by
    // the gap to cut away from what's below.
    let (seam, profile, cutters, slides, face_gap) = match shape.into() {
        Shape::Flat(seam) => (seam, vec![], None, false, 0.0),
        Shape::Drawn(drawn) => {
            let gap = drawn.gap.max(0.0);
            let curve = Curve::new(drawn, &solid)?;
            let cutters = (curve.cutter(0.0), curve.cutter(gap));
            let slides = curve.profile.is_empty();
            (curve.frame, curve.profile, Some(cutters), slides, gap)
        }
    };
    let up = Vec3::new(0.0, 0.0, 1.0);
    let local = seam.into_local(&solid);
    drop(solid);
    stop::check(0.2);
    let (mut above, mut below) = match &cutters {
        None => local.split_by_plane(up, 0.0),
        Some((exact, grown)) => {
            let above = stop::boolean(&local, exact, OpType::Intersect);
            stop::check(0.45);
            (above, stop::boolean(&local, grown, OpType::Subtract))
        }
    };
    stop::check(0.7);
    let tiny = local.volume().abs() * 1e-9;
    if above.volume() <= tiny || below.volume() <= tiny {
        return Err("The seam doesn't pass through this piece.".into());
    }
    drop(local);
    let mut dowels = Vec::new();
    let mut warnings = Vec::new();
    let side = joint.socket_side();

    match joint.kind {
        _ if slides => {}
        JointKind::Plain => {}
        JointKind::Pegs | JointKind::Dowels => {
            let r = joint.diameter / 2.0;
            let tip = (r * 0.25).min(joint.depth * 0.25);
            let hr = joint.hole_radius();
            let root = joint.root() + face_gap * 2.0;
            // Where a joint starts reaching into the side it points towards,
            // and where it is safely inside the other.
            let base = |c: DVec2, side: f64| {
                let (lo, hi) = profile_span(&profile, c.x, hr + joint.wall);
                if side > 0.0 { (hi, lo - root) } else { (lo, hi + root) }
            };
            // The part of a hole that ought to be solid material.
            let within = |hole: &Manifold, side: f64| match &cutters {
                None => hole.trim_by_plane(Vec3::new(0.0, 0.0, side), 0.0),
                Some((exact, _)) if side > 0.0 => hole.intersection(exact),
                Some((_, grown)) => hole.difference(grown),
            };
            // Drill, and check no hole broke through the outside.
            let mut drill = |body: &mut Manifold, side: f64| {
                let holes: Vec<Manifold> = joints
                    .iter()
                    .map(|&c| {
                        let (start, back) = base(c, side);
                        pin(c, &[(back, hr), (start + side * joint.hole_depth(), hr)])
                    })
                    .collect();
                let expected: f64 = holes.iter().map(|h| within(h, side).volume()).sum();
                let before = body.volume();
                let drilled = one_by_one(std::mem::take(body), &holes, OpType::Subtract);
                if before - drilled.volume() < expected * 0.995 {
                    warnings.push(
                        "At least one hole breaks through the surface or overlaps another.".into(),
                    );
                }
                *body = drilled;
            };
            if joints.is_empty() {
                warnings.push("No joints were added, so the faces are plain.".into());
            } else if joint.kind == JointKind::Pegs {
                let (socket, owner) =
                    if side > 0.0 { (&mut above, &mut below) } else { (&mut below, &mut above) };
                drill(socket, side);
                let pegs: Vec<Manifold> = joints
                    .iter()
                    .map(|&c| {
                        let (start, back) = base(c, side);
                        let end = start + side * joint.depth;
                        pin(c, &[(back, r), (end - side * tip, r), (end, r - tip)])
                    })
                    .collect();
                *owner = one_by_one(std::mem::take(owner), &pegs, OpType::Add);
            } else {
                drill(&mut above, 1.0);
                drill(&mut below, -1.0);
                dowels = joints
                    .iter()
                    .map(|&c| {
                        let (top, bottom) =
                            (base(c, 1.0).0 + joint.depth, base(c, -1.0).0 - joint.depth);
                        pin(
                            c,
                            &[
                                (bottom, r - tip),
                                (bottom + tip, r),
                                (top - tip, r),
                                (top, r - tip),
                            ],
                        )
                    })
                    .collect();
            }
        }
    }

    for body in [&above, &below].into_iter().chain(&dowels) {
        if body.status() != Error::NoError || body.is_empty() {
            return Err("The cut failed on this shape. Try moving the seam slightly.".into());
        }
    }
    let back = |body: Manifold| seam.into_world(&body);
    Ok(CutResult {
        above: back(above),
        below: back(below),
        dowels: dowels.iter().map(|d| seam.into_world(d)).collect(),
        warnings,
    })
}

/// How a piece fits a printer's build volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BedFit {
    Fits,
    FitsTurned,
    TooBig,
}

pub fn bed_fit(size: DVec3, bed: DVec3) -> BedFit {
    let ok = |s: DVec3| s.cmple(bed + 1e-6).all();
    let DVec3 { x, y, z } = size;
    if ok(size) || ok(DVec3::new(y, x, z)) {
        BedFit::Fits
    } else if [(x, z, y), (z, x, y), (y, z, x), (z, y, x)]
        .into_iter()
        .any(|(a, b, c)| ok(DVec3::new(a, b, c)))
    {
        BedFit::FitsTurned
    } else {
        BedFit::TooBig
    }
}

// ---------------------------------------------------------------- parts kept whole

/// Which side of the seam most of a solid is on: true for above.
pub fn mostly_above(solid: &Manifold, shape: &Shape) -> bool {
    let verts = Mesh::from_solid(solid).verts;
    let step = (verts.len() / 4000).max(1);
    let sample = || verts.iter().step_by(step);
    let above: Box<dyn Fn(DVec3) -> bool> = match shape {
        Shape::Flat(seam) => {
            let (n, o) = (seam.normal(), seam.origin);
            Box::new(move |p| (p - o).dot(n) > 0.0)
        }
        Shape::Drawn(line) => {
            let b = solid.bounding_box();
            let reach = line::reach(dv(b.min), dv(b.max), line.view.origin);
            let Ok(path) = line.path(reach) else { return false };
            let view = line.view;
            let region = vec![path.region];
            Box::new(move |p| {
                inside(&region, (view.rotation.inverse() * (p - view.origin)).truncate())
            })
        }
    };
    let count = sample().filter(|p| above(**p)).count();
    count * 2 > sample().count()
}

/// The direction in which the "above" side leaves the other one.
pub fn way_apart(solid: &Manifold, shape: &Shape) -> Result<DVec3, String> {
    match shape {
        Shape::Flat(seam) => Ok(seam.normal()),
        Shape::Drawn(line) => {
            let b = solid.bounding_box();
            let path = line.path(line::reach(dv(b.min), dv(b.max), line.view.origin))?;
            let pull = path.pull.map_or(DVec3::Z, |p| p.extend(0.0));
            Ok(line.view.rotation * pull)
        }
    }
}

/// Cuts away whatever of `body` would touch `kept`, a part left whole on the
/// other side, or would catch on it while `body` moves off along `away`.
pub fn make_room(body: &Manifold, kept: &Manifold, away: DVec3, gap: f64) -> Manifold {
    carve(body, &room_for(kept, &[body], away, gap))
}

/// The space that `bodies` have to leave free for `make_room`.
pub fn room_for(kept: &Manifold, bodies: &[&Manifold], away: DVec3, gap: f64) -> Manifold {
    let away = away.normalize();
    let ends = |solid: &Manifold| {
        let b = solid.bounding_box();
        let (lo, hi) = (dv(b.min), dv(b.max));
        let (middle, half) = (((lo + hi) / 2.0).dot(away), away.abs().dot((hi - lo) / 2.0));
        (middle - half, middle + half)
    };
    let start = bodies.iter().map(|b| ends(b).0).fold(f64::INFINITY, f64::min);
    let (_, end) = ends(kept);
    if end + gap <= start {
        return Manifold::empty();
    }
    // Only the stretch beside the bodies matters.
    // Upright, as long slanted faces have large boxes around them, which makes
    // looking for those that cross slow.
    let turn = if away.abs().max_element() > 1.0 - 1e-12 {
        DQuat::IDENTITY
    } else {
        DQuat::from_rotation_arc(away, DVec3::Z)
    };
    let turned = |solid: &Manifold, by: DQuat| {
        if by == DQuat::IDENTITY {
            return solid.clone();
        }
        solid.transform(&mat(DMat3::from_quat(by), DVec3::ZERO))
    };
    let up = turn * away;
    let tool = turned(&kept.trim_by_plane(mv(away), start - gap), turn);
    // Drag it back past the bodies. What ends up behind them is of no use, but
    // full of folds, so a flat face takes its place.
    const SPARE: f64 = 0.5;
    let back = up * (start - end - gap * 2.0 - SPARE * 2.0);
    let mut room = shadow(&tool.translate(mv(up * gap)), back)
        .trim_by_plane(mv(up), start - gap - SPARE);
    if gap > 0.0 {
        // Moving along four lines in turn grows it by an octagon. This comes
        // last, as dragging hid most of the surface.
        let u = turn * away.any_orthonormal_vector();
        let v = up.cross(u);
        let step = gap / (1.0 + std::f64::consts::SQRT_2);
        for k in 0..4 {
            let (s, c) = (TAU / 8.0 * k as f64).sin_cos();
            let d = (u * c + v * s) * step;
            room = sweep(&room.translate(mv(-d)), d * 2.0);
        }
    }
    turned(&room, turn.inverse())
}

/// Like `sweep`, but only good up to where the solid is once it has moved. It
/// takes just the faces that can be seen from where it goes away from, which
/// saves working out all the folds that they hide.
fn shadow(solid: &Manifold, back: DVec3) -> Manifold {
    let mesh = Mesh::from_solid(solid);
    let picker = Picker::new(&mesh);
    let up = -back.normalize();
    let seen = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| mesh.verts[i as usize]);
        if (b - a).cross(c - a).dot(up) <= 0.0 {
            return false;
        }
        // Looking up from its middle, and from close to its corners and sides.
        let middle = (a + b + c) / 3.0;
        [middle, a, b, c, (a + b) / 2.0, (b + c) / 2.0, (c + a) / 2.0].into_iter().any(|p| {
            let from = middle.lerp(p, 0.95) + up * 1e-5;
            picker.first(from, up, back.length()).is_none()
        })
    };
    let faces: Vec<[u32; 3]> = mesh.tris.iter().filter(|t| seen(t)).copied().collect();
    let found = Mesh { verts: mesh.verts, tris: faces, ..Default::default() }.dropped(back);
    // Faces that only peek out between those places are made up for.
    let left = solid.difference(&found);
    if left.volume() < 1e-6 {
        return found;
    }
    found.union(&sweep(&left, back))
}

/// Takes `room` out of `body`.
pub fn carve(body: &Manifold, room: &Manifold) -> Manifold {
    /// Cubic millimetres; anything smaller won't print.
    const CRUMB: f64 = 1.0;
    if room.is_empty() {
        return body.clone();
    }
    let out = body.difference(room);
    // Carving can leave crumbs too small to print.
    let bodies = crate::mesh::loose_parts(&out);
    let big: Vec<Manifold> =
        bodies.iter().filter(|p| signed_volume(p) > CRUMB).cloned().collect();
    if big.len() == bodies.len() || big.is_empty() {
        return out;
    }
    Manifold::batch_boolean(&big, OpType::Add)
}
