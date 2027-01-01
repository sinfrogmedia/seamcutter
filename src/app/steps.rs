//! Doing the steps: every way of slicing, and doing them again after one of
//! them was changed. Nothing here touches the window, so it runs in the
//! background.

use super::{describe, keep_looks};
use super::lasso::spread;
use super::body::Body;
use super::import::Import;
use super::names::{across, dressed, unused};
use super::piece::*;
use super::work::Done;
use glam::DVec3;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::OpType;
use seamcutter::apart;
use seamcutter::thin::thin;
use seamcutter::around::{self, Film, Join, Loop, Paths, Pegs, Recess, Skin, Whole};
use seamcutter::cut::{self, JointKind};
use seamcutter::files::{self, Group};
use seamcutter::find::{Finder, Mirror, Trial, onto};
use seamcutter::painter::PaintJob;
use seamcutter::key::{self, Key};
use seamcutter::mesh::{self, Mesh};
use seamcutter::paint;
use seamcutter::plug;
use seamcutter::stop::{self, Job};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError};

/// Millimetres that lines around the model are evened out over.
pub(super) const SMOOTH: f64 = 1.5;
/// Borders shorter than this are too small to slice along.
const SHORTEST: f64 = 25.0;

/// What is known about an object that a line goes around.
pub(super) struct Around {
    /// The pieces it was worked out for.
    pub ids: Vec<u64>,
    pub skin: Skin,
    /// `skin` has less detail than the pieces, so it isn't for cutting.
    pub light: bool,
    pub paths: Paths,
    /// The borders of its colors, evened out.
    pub loops: Vec<Loop>,
}

/// What it takes to find lines by a click, the brush or colors.
pub(super) struct Search {
    pub finder: Finder,
    pub around: Arc<Around>,
    trials: OnceLock<Vec<Trial>>,
}

impl Search {
    pub fn new(around: Arc<Around>) -> Self {
        Self { finder: Finder::new(&around.skin), trials: OnceLock::new(), around }
    }

    /// What slicing along each border would do. It takes a while the first
    /// time, and only sorting whole colors needs it.
    pub fn trials(&self) -> &[Trial] {
        self.trials.get_or_init(|| Trial::all(&self.around.skin, &self.around.loops))
    }
}

/// The middle of the model from side to side and from front to back, and how
/// much its two sides differ there.
pub(super) fn middles(pieces: &[Piece]) -> [(Mirror, f64); 2] {
    let set: Vec<Piece> = pieces.iter().filter(|p| !p.dowel).cloned().collect();
    Mirror::find(&for_looking(&set).0)
}

fn join(set: &[Piece]) -> Manifold {
    let part = |p: &Piece| {
        let mesh = p.body.mesh();
        p.body.rest(&mesh);
        (mesh, p.filament())
    };
    around::join_meshes(set.iter().map(part).collect())
}

fn joined(set: &[Piece]) -> Skin {
    Skin::new(join(set))
}

/// The same for finding lines on it. Detail far finer than any line only makes
/// that slow, so it is left out. Tells whether something was.
fn for_looking(set: &[Piece]) -> (Skin, bool) {
    let (solid, light) = looking_solid(set);
    (Skin::new(solid), light)
}

fn looking_solid(set: &[Piece]) -> (Manifold, bool) {
    const FINE: usize = 600_000;
    /// A solid of more than this is too much only to make a simpler one of.
    const MOST: usize = 1_200_000;
    let far = |size: f64| (size * 2e-4).clamp(0.01, 0.05);
    let mut thinned = None;
    // Parts that touch each other have to be joined first.
    if let [piece] = set {
        let mesh = piece.body.mesh();
        if mesh.tris.len() > MOST {
            piece.body.rest(&mesh);
            let (lo, hi) = mesh.bounds();
            let less = Arc::new(thin(&mesh, far((hi - lo).max_element()) * 0.3, MOST));
            drop(mesh);
            let solid = around::join_meshes(vec![(less, piece.filament())]);
            // It is only a shortcut, so it may fail.
            thinned = Some(solid).filter(|s| {
                s.status() == manifold_rust::types::Error::NoError && s.num_tri() > 0
            });
        }
    }
    let was_thinned = thinned.is_some();
    let solid = thinned.unwrap_or_else(|| join(set));
    if solid.num_tri() > FINE {
        let b = solid.bounding_box();
        let size = (b.max.x - b.min.x).max(b.max.y - b.min.y).max(b.max.z - b.min.z);
        let less = solid.simplify(far(size));
        if less.status() == manifold_rust::types::Error::NoError && less.num_tri() > 0 {
            return (less, true);
        }
    }
    (solid, was_thinned)
}

impl Around {
    pub fn new(set: &[Piece]) -> Self {
        let (skin, light) = for_looking(set);
        let (loops, paths) = std::thread::scope(|s| {
            let paths = s.spawn(|| Paths::new(&skin.solid));
            (around::slices(&skin, SHORTEST, SMOOTH), paths.join().unwrap())
        });
        Self { ids: set.iter().map(|p| p.id).collect(), skin, light, paths, loops }
    }

    /// The line that a lasso stands for.
    pub fn line(&self, lasso: &Lasso) -> Option<Loop> {
        match &lasso.border {
            Some(border) => Some(border.clone()),
            None if lasso.closed && lasso.knots.len() > 2 => {
                Some(self.paths.trace(&lasso.knots, true))
            }
            None => None,
        }
    }
}

/// What a step makes of the pieces.
pub(super) struct Outcome {
    pub pieces: Vec<Piece>,
    pub message: String,
    pub warnings: Vec<String>,
    /// They are still one model to slice through.
    pub whole: bool,
    /// The mark of the piece to go on with.
    pub select: Option<u64>,
}

/// New pieces for old ones: `None` says that a piece goes away.
type Changes = Vec<(u64, Vec<Piece>)>;

struct Made {
    changes: Changes,
    message: String,
    warnings: Vec<String>,
    whole: bool,
}

/// What the steps need to know besides the pieces.
#[derive(Clone)]
pub(super) struct Help {
    /// What the filaments are called.
    pub names: Vec<String>,
    /// Work done already, used if it is for the same pieces.
    pub known: Option<Arc<Around>>,
    /// Colors that were painted already, and on which pieces.
    pub painted: Option<(Vec<u64>, PaintJob)>,
}

/// Does a step, and the same on the other side of the model if that is wanted.
pub(super) fn perform(
    action: &Action,
    setup: &Setup,
    pieces: &[Piece],
    uid: u64,
    help: &Help,
) -> Result<Outcome, String> {
    if let Action::Paint(ops) = action {
        return super::paint::paint_pieces(ops, setup, pieces, help.painted.as_ref());
    }
    if let Action::Resize { by, about } = action {
        return Ok(Outcome {
            pieces: super::resize::resized(pieces, *by, *about)?,
            message: "Changed the size.".into(),
            warnings: vec![],
            whole: setup.everything,
            select: setup.selected,
        });
    }
    let first = perform_once(action, setup, pieces, uid, help)?;
    let wanted = *action == Action::Slice && setup.mirrored && setup.tool != Tool::Draw;
    let Some(mirror) = setup.mirror.filter(|_| wanted) else { return Ok(first) };
    // Pieces that the first cut left as they were can't be mistaken for new.
    let again = uid ^ (1 << 52);
    let second = other_side(setup, &mirror, pieces, &first.pieces, help)?
        .into_iter()
        .map(|s| perform_once(action, &s, &first.pieces, again, help))
        .reduce(|a, b| a.or(b))
        .unwrap_or(Err("there is nothing to slice there.".into()))
        .map_err(|why| format!("The other side didn't work: {why}"))?;
    let mut second = second;
    for i in 0..second.pieces.len() {
        let piece = &second.pieces[i];
        let new = !first.pieces.iter().any(|p| p.mark == piece.mark);
        let used = |name: &str| {
            second.pieces.iter().enumerate().any(|(n, p)| n != i && p.name == name)
        };
        if new && used(&piece.name) {
            let end = |c: char| c.is_ascii_digit() || c == ' ';
            let base = piece.name.trim_end_matches(end).to_owned();
            let free = (2..).map(|n| format!("{base} {n}")).find(|name| !used(name));
            second.pieces[i].name = free.unwrap_or(base);
        }
    }
    let mut warnings = first.warnings;
    warnings.extend(second.warnings);
    let kept = |mark: &u64| second.pieces.iter().any(|p| p.mark == *mark);
    Ok(Outcome {
        message: "Sliced, and did the same on the other side.".into(),
        warnings,
        whole: first.whole && second.whole,
        select: first.select.filter(kept).or(second.select),
        pieces: second.pieces,
    })
}

/// Setups for the same cut on the other side, the likeliest first.
fn other_side(
    setup: &Setup,
    mirror: &Mirror,
    before: &[Piece],
    now: &[Piece],
    help: &Help,
) -> Result<Vec<Setup>, String> {
    const SAME: &str = "This seam is the same on both sides already. Turn off the other side.";
    let mut new = Setup { mirrored: false, manual: None, ..setup.clone() };
    for key in &mut new.keys {
        (key.at, key.up, key.turn) = (mirror.point(key.at), mirror.way(key.up), -key.turn);
    }
    if setup.tool == Tool::Flat {
        if setup.flat.is_its_mirror(mirror) {
            return Err(SAME.into());
        }
        let (flat, swapped) = setup.flat.mirrored(mirror);
        new.flat = flat;
        if swapped {
            new.joint.flip = !new.joint.flip;
            new.keeps.iter_mut().for_each(|k| k.1 = !k.1);
            new.sides.iter_mut().for_each(|s| s.1 = !s.1);
        }
        // One of the pieces that the first cut made, or the same one again.
        let mut list: Vec<&Piece> = now
            .iter()
            .filter(|p| !p.dowel)
            .filter(|p| setup.everything || !before.iter().any(|b| b.id == p.id))
            .collect();
        list.sort_by(|a, b| b.body.solid().volume().total_cmp(&a.body.solid().volume()));
        return Ok(list.iter().map(|p| Setup { selected: Some(p.mark), ..new.clone() }).collect());
    }

    let lasso = setup.lasso().ok_or("There is no line to slice along.")?;
    let traced;
    let line = match &lasso.border {
        Some(border) => border,
        None => {
            let piece = before.iter().find(|p| Some(p.mark) == setup.selected);
            let set = object_of(before, piece.ok_or("The piece isn't there any more.")?);
            let ids: Vec<u64> = set.iter().map(|p| p.id).collect();
            traced = match help.known.as_ref().filter(|k| k.ids == ids) {
                Some(known) => known.line(lasso),
                None => Some(Paths::new(&looking_solid(&set).0).trace(&lasso.knots, true)),
            };
            traced.as_ref().ok_or("The line around the model isn't closed yet.")?
        }
    };
    // The edge of a color has one of its own there, which fits better than a
    // copy of this one: torn sleeves are never quite alike.
    let fresh;
    let area;
    let twin = if line.area.is_some() {
        let piece = before.iter().find(|p| Some(p.mark) == setup.selected);
        let set = object_of(before, piece.ok_or("The piece isn't there any more.")?);
        let picks: Vec<(DVec3, u8)> =
            line.each().flat_map(|l| l.picks()).map(|(at, color)| (mirror.point(at), color)).collect();
        let skin = for_looking(&set).0;
        // What was picked on both sides has nothing left to do there.
        let own: Vec<(DVec3, u8)> = line.each().flat_map(|l| l.picks()).collect();
        let picks = apart::others(&skin, &own, &picks);
        if picks.is_empty() {
            return Err(SAME.into());
        }
        let glue: Vec<(DVec3, u8)> = line
            .each()
            .filter(|l| l.glue)
            .flat_map(|l| l.picks())
            .map(|(at, color)| (mirror.point(at), color))
            .collect();
        let whole = bounds(before.iter().filter(|p| !p.dowel)).unwrap_or_default();
        let mut found = dressed(&apart::picked(&skin, &picks), &picks, &glue, whole)?;
        // Poses differ, but the other of two arms is still an arm.
        if found.name.is_empty() && found.apart.is_empty() && line.apart.is_empty() {
            found.name = across(&line.name);
        }
        area = found;
        Some(&area)
    } else if lasso.way == Way::Border && lasso.border.is_some() {
        let piece = before.iter().find(|p| Some(p.mark) == setup.selected);
        let set = object_of(before, piece.ok_or("The piece isn't there any more.")?);
        let ids: Vec<u64> = set.iter().map(|p| p.id).collect();
        let lines = match help.known.as_ref().filter(|k| k.ids == ids) {
            Some(known) => &known.loops,
            None => {
                fresh = around::slices(&for_looking(&set).0, SHORTEST, SMOOTH);
                &fresh
            }
        };
        mirror.twin(lines, line)
    } else {
        None
    };
    let count = (line.length() / 1.5).clamp(24.0, 120.0) as usize;
    let points: Vec<DVec3> =
        spread(&line.points, count).into_iter().map(|p| mirror.point(p)).collect();
    let points = twin.map_or(points, |t| spread(&t.points, count));
    let far = |p: &DVec3| {
        line.points.iter().map(|q| q.distance(*p)).fold(f64::INFINITY, f64::min)
    };
    if points.iter().map(far).sum::<f64>() / (count as f64) < 1.5 {
        return Err(SAME.into());
    }
    // The object that the points are on.
    let mut best: Option<(f64, Vec<DVec3>, u64)> = None;
    let mut seen: Vec<u64> = Vec::new();
    for piece in now.iter().filter(|p| !p.dowel) {
        if seen.contains(&piece.id) {
            continue;
        }
        let set = object_of(now, piece);
        seen.extend(set.iter().map(|p| p.id));
        let solid = looking_solid(&set).0;
        let Ok(on) = onto(&solid, &points, 4.0) else { continue };
        let off = on.iter().zip(&points).map(|(a, b)| a.distance(*b)).sum::<f64>();
        if best.as_ref().is_none_or(|b| off < b.0) {
            best = Some((off, on, piece.mark));
        }
    }
    let (_, knots, mark) =
        best.ok_or("The model has a different shape on the other side, so the seam doesn't fit there.")?;
    // A line's sides are told by the way its film faces, which always counts
    // along the same axis. Across the mirror that may be the other side.
    // What was picked is told by itself.
    if line.area.is_none() && mirror.swaps(line, twin.map_or(&knots, |t| &t.points)) {
        new.joint.flip = !new.joint.flip;
    }
    let lasso = match twin {
        Some(twin) => Lasso { way: Way::Border, border: Some(twin.clone()), ..Default::default() },
        None => Lasso { way: Way::Points, knots, closed: true, ..Default::default() },
    };
    new.selected = Some(mark);
    match new.lasso_mut() {
        Some(slot) => *slot = lasso,
        None => return Err("There is no line to slice along.".into()),
    }
    Ok(vec![new])
}

fn perform_once(
    action: &Action,
    setup: &Setup,
    pieces: &[Piece],
    uid: u64,
    help: &Help,
) -> Result<Outcome, String> {
    let piece = pieces
        .iter()
        .find(|p| Some(p.mark) == setup.selected && !p.dowel)
        .ok_or("The piece this was for isn't there any more.")?;
    let made = match action {
        Action::Slice => match setup.tool {
            Tool::Around | Tool::Plug => slice_around(setup, pieces, piece, help)?,
            _ if setup.cuts_colors(pieces) && setup.all_sorted(pieces) => {
                let used = colors_in(&object_of(pieces, piece));
                let on = |above| {
                    used.iter().copied().filter(|n| setup.side_of(*n) == Some(above)).collect()
                };
                let [a, b] = sides(setup);
                let groups = vec![(a.to_owned(), on(true)), (b.to_owned(), on(false))];
                separate_colors(setup, pieces, piece, &groups, help)?
            }
            _ if setup.cuts_colors(pieces) => cut_colors(setup, pieces, piece, help)?,
            _ => cut_pieces(setup, pieces)?,
        },
        Action::SplitColors => {
            let set = object_of(pieces, piece);
            let new = by_color(&set, piece, pieces, &help.names, setup.paint_depth)?;
            let message = format!("Split into {} colors.", new.len());
            Made { changes: instead_of(&set, new), message, warnings: vec![], whole: true }
        }
        Action::Paint(_) | Action::Resize { .. } => return Err("this is no cut.".into()),
        Action::SeparateColors(groups) => separate_colors(setup, pieces, piece, groups, help)?,
        Action::SeparateLoose => {
            let parts = mesh::loose_parts(&piece.body.solid());
            if parts.len() < 2 {
                return Err(format!("{} is already one solid part.", piece.name));
            }
            let message = format!("Separated {} into {} parts.", piece.name, parts.len());
            let new = Namer::new(pieces).name(piece, parts);
            Made { changes: vec![(piece.id, new)], message, warnings: vec![], whole: false }
        }
    };

    let (mut out, mut select) = (Vec::new(), None);
    let mut changes = made.changes;
    for p in pieces {
        let Some(at) = changes.iter().position(|c| c.0 == p.id) else {
            out.push(p.clone());
            continue;
        };
        let mut new = changes.swap_remove(at).1;
        // Marks follow the order things are made in, which doesn't change when
        // the same step is done with other sizes.
        for (i, n) in new.iter_mut().enumerate() {
            if !pieces.iter().any(|p| p.id == n.id) {
                n.mark = mark(uid, p.mark, i);
            }
        }
        if select.is_none() || Some(p.mark) == setup.selected {
            select = new.first().map(|n| n.mark).or(select);
        }
        out.extend(new);
    }
    // Several objects can have parts of the same color, but not of one name.
    let mut names = Namer::new(&out);
    for i in 1..out.len() {
        let (before, rest) = out.split_at_mut(i);
        let p = &mut rest[0];
        if !pieces.iter().any(|old| old.id == p.id) && before.iter().any(|b| b.name == p.name) {
            p.name = format!("{} {}", p.base, names.number(&p.base));
        }
    }
    // List the parts of each object one after the other.
    let mut order: Vec<u64> = Vec::new();
    for id in out.iter().filter_map(|p| p.group.as_ref().map(|g| g.id)) {
        if !order.contains(&id) {
            order.push(id);
        }
    }
    out.sort_by_key(|p| {
        let id = p.group.as_ref().map(|g| g.id);
        order.iter().position(|o| Some(*o) == id).unwrap_or(order.len())
    });
    let Made { message, warnings, whole, .. } = made;
    Ok(Outcome { pieces: out, message, warnings, whole, select })
}

/// Does steps again from `pieces` on. Stops at the first that doesn't work any
/// more, and says so.
pub(super) fn replay(
    mut pieces: Vec<Piece>,
    steps: &[Step],
    help: &Help,
) -> (Vec<Piece>, Vec<Step>, Vec<String>, Option<Outcome>) {
    let (mut done, mut warnings, mut last) = (Vec::new(), Vec::new(), None);
    for (i, step) in steps.iter().enumerate() {
        let share = |i: usize| i as f32 / steps.len() as f32;
        keep_looks(&mut pieces, &step.before);
        let work = || {
            stop::within(share(i), share(i + 1), || {
                perform(&step.action, &step.setup, &pieces, step.uid, help)
            })
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
            .unwrap_or_else(|_| Err("the shape was too complex.".into()));
        // It may have failed only because it was stopped.
        stop::check(0.0);
        match result {
            Ok(outcome) => {
                let before = Arc::new(std::mem::take(&mut pieces));
                let label = describe(&step.action, &step.setup);
                if step.label.contains("dovetail") {
                    warnings.push(format!(
                        "\"{}\" has plain faces to glue now, as dovetails are gone.",
                        step.label
                    ));
                }
                done.push(Step { before, label, ..step.clone() });
                pieces = outcome.pieces.clone();
                warnings.extend(outcome.warnings.iter().cloned());
                last = Some(outcome);
            }
            Err(why) => {
                let left = steps.len() - done.len();
                let more = if left > 1 { format!(" and {} after it", left - 1) } else { "".into() };
                warnings.push(format!("Left out \"{}\"{more}: {why}", step.label));
                break;
            }
        }
    }
    (pieces, done, warnings, last)
}

/// Opens a model file.
pub(super) fn load(path: &Path, title: String) -> Result<Done, String> {
    let loaded = files::load(path)?;
    if !loaded.skins.is_empty() {
        return Ok(Done::Asks(Box::new(Import::new(title, loaded))));
    }
    finish(loaded, title, false)
}

/// Makes pieces of what was read. `tidy` cleans up their colors.
pub(super) fn finish(loaded: files::Loaded, title: String, tidy: bool) -> Result<Done, String> {
    let (mut notes, own) = (loaded.notes, loaded.own);
    // Fresh numbers, so that they never clash with those of other files.
    let mut ids = std::collections::HashMap::new();
    let parts: Vec<_> = loaded
        .parts
        .into_iter()
        .map(|part| {
            let group = part.group.map(|g| Group {
                id: *ids.entry(g.id).or_insert_with(next_id),
                name: g.name,
            });
            (part.name, part.mesh, group, part.settings)
        })
        .collect();
    let made: Vec<_> = std::thread::scope(|s| {
        let jobs: Vec<_> = parts
            .into_iter()
            .enumerate()
            .map(|(i, (name, mesh, group, settings))| {
                let make = move || {
                    let label = name.clone();
                    let ready = if own { mesh.as_made() } else { None };
                    let solid = match ready {
                        Some(solid) => Ok((solid, vec![])),
                        None => mesh.into_solid(),
                    };
                    let result = solid.map(|(solid, repairs)| {
                        let piece = Piece::new(name.clone(), name, solid, i);
                        (Piece { group, settings, mark: mark(0, 0, i), ..piece }, repairs)
                    });
                    (label, result)
                };
                std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, make).unwrap()
            })
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    let mut pieces = Vec::new();
    for (name, result) in made {
        match result {
            Ok((piece, repairs)) => {
                if !repairs.is_empty() {
                    notes.push(format!("Repaired {name}: {}.", repairs.join(", ")));
                }
                pieces.push(piece);
            }
            Err(why) => notes.push(format!("Left out {name}: {why}.")),
        }
    }
    if pieces.is_empty() {
        return Err(format!("Couldn't open {title}. {}", notes.join(" ")));
    }
    if tidy {
        let solids = pieces.iter().map(|p| p.body.solid()).collect();
        let new = seamcutter::skin::tidy(solids);
        pieces = pieces.iter().zip(new).map(|(p, solid)| p.reshaped(solid)).collect();
    }
    Ok(Done::Loaded { title, pieces, notes, filaments: loaded.filaments })
}

/// Hands out names and colors to new pieces.
/// Less than this, in mm³, is nothing that could be printed.
const SPECK: f64 = 0.05;

struct Namer {
    numbers: Vec<(String, usize)>,
    color: usize,
}

impl Namer {
    fn new(pieces: &[Piece]) -> Self {
        let mut numbers: Vec<(String, usize)> = vec![];
        for p in pieces {
            let used = p
                .name
                .strip_prefix(&p.base)
                .and_then(|n| n.trim().parse::<usize>().ok())
                .unwrap_or(0);
            match numbers.iter_mut().find(|(base, _)| *base == p.base) {
                Some((_, next)) => *next = (*next).max(used + 1),
                None => numbers.push((p.base.clone(), used + 1)),
            }
        }
        Self { numbers, color: next_color(pieces) }
    }

    fn number(&mut self, base: &str) -> usize {
        let next = match self.numbers.iter_mut().find(|(b, _)| b == base) {
            Some((_, next)) => next,
            None => {
                self.numbers.push((base.to_owned(), 1));
                &mut self.numbers.last_mut().unwrap().1
            }
        };
        *next += 1;
        *next - 1
    }

    /// The first part keeps the piece's color, and its name once numbered.
    fn name(&mut self, from: &Piece, parts: Vec<Manifold>) -> Vec<Piece> {
        let mut out = Vec::new();
        for (i, solid) in parts.into_iter().enumerate() {
            let keep = i == 0 && from.name != from.base;
            let name = if keep {
                from.name.clone()
            } else {
                format!("{} {}", from.base, self.number(&from.base))
            };
            let color = if i == 0 {
                from.color
            } else {
                self.color += 1;
                self.color - 1
            };
            let piece = Piece::new(from.base.clone(), name, solid, color);
            out.push(Piece { settings: from.settings.clone(), ..piece });
        }
        out
    }

    fn loose(&mut self, base: &str, solid: Manifold) -> Piece {
        let name = format!("{base} {}", self.number(base));
        Piece { dowel: true, ..Piece::new(base.to_owned(), name, solid, 7) }
    }
}

fn next_color(pieces: &[Piece]) -> usize {
    pieces.iter().map(|p| p.color + 1).max().unwrap_or(0)
}

fn sides(setup: &Setup) -> [&'static str; 2] {
    if setup.level() { ["upper", "lower"] } else { ["A", "B"] }
}

/// Puts `new` in the place of all of `old`.
fn instead_of(old: &[Piece], new: Vec<Piece>) -> Changes {
    let mut new = Some(new);
    old.iter().map(|p| (p.id, new.take().unwrap_or_default())).collect()
}

/// A piece after the cut; `above` is `None` for dowels.
struct Cut {
    old: u64,
    above: Option<bool>,
    whole: bool,
    piece: Piece,
}

fn cut_pieces(setup: &Setup, pieces: &[Piece]) -> Result<Made, String> {
    let shape = setup.shape().ok_or("Draw a line to cut along first.")?;
    let joint = setup.real_joint();
    let together = setup.everything;
    let keep = |p: &Piece| setup.keep_of(p).filter(|_| together && p.visible && !p.dowel);
    let target = |p: &&Piece| {
        !p.dowel && if together { p.visible } else { Some(p.mark) == setup.selected }
    };
    let mut names = Namer::new(pieces);
    let (mut made, mut warnings, mut problem) = (Vec::new(), Vec::new(), None);
    let mut objects: Vec<Group> = Vec::new();

    let wanted: Vec<&Piece> = pieces.iter().filter(target).filter(|p| keep(p).is_none()).collect();
    // Cutting is the slow part, so the pieces are cut side by side.
    let place = &stop::here();
    let results: Vec<Option<Result<cut::CutResult, String>>> = std::thread::scope(|s| {
        let jobs: Vec<_> = wanted
            .iter()
            .map(|piece| {
                let manual =
                    setup.manual.as_deref().filter(|_| Some(piece.mark) == setup.selected);
                let (shape, joint) = (&shape, &joint);
                let work = move || {
                    stop::check(0.0);
                    let solid = piece.body.solid();
                    let preview = cut::preview(&solid, shape, joint, manual);
                    match preview.problem {
                        Some(why) => Some(Err(why)),
                        None if preview.outline.is_empty() => None,
                        None => {
                            piece.body.settle();
                            Some(cut::cut_held(solid, shape, joint, &preview.joints))
                        }
                    }
                };
                let work = move || stop::at(place, work);
                std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work).unwrap()
            })
            .collect();
        jobs.into_iter()
            .map(|j| j.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    for (piece, result) in wanted.into_iter().zip(results) {
        let result = match result {
            None => continue,
            // A speck left on one side is no piece. The whole goes with the
            // side that it is on.
            Some(Ok(r)) if r.above.volume().min(r.below.volume()) < SPECK => {
                problem.get_or_insert(format!("The seam only grazes {}.", piece.name));
                continue;
            }
            Some(Ok(result)) => result,
            Some(Err(why)) => {
                problem.get_or_insert(format!("{}: {why}", piece.name));
                continue;
            }
        };
        warnings.extend(result.warnings.iter().map(|w| format!("{}: {w}", piece.name)));
        if let Some(group) = piece.group.as_ref().filter(|g| together && !objects.contains(g)) {
            objects.push(group.clone());
        }
        let halves = names.name(piece, vec![result.above, result.below]);
        for (half, above) in halves.into_iter().zip([true, false]) {
            made.push(Cut { old: piece.id, above: Some(above), whole: false, piece: half });
        }
        for dowel in result.dowels {
            let piece_ = names.loose(&format!("{} dowel", piece.base), dowel);
            made.push(Cut { old: piece.id, above: None, whole: false, piece: piece_ });
        }
    }
    if made.is_empty() {
        return Err(problem.unwrap_or("The seam doesn't cross any piece to cut.".into()));
    }
    warnings.extend(problem);
    let count = made.iter().filter(|m| m.above.is_some()).count();

    // Parts that weren't cut go with the side they are on.
    for piece in pieces {
        let grouped = piece.group.as_ref().is_some_and(|g| objects.contains(g));
        if made.iter().any(|m| m.old == piece.id)
            || piece.dowel
            || !(grouped || keep(piece).is_some())
        {
            continue;
        }
        let mut add = |above: bool, whole: bool, piece: Piece, old: u64| {
            made.push(Cut { old, above: Some(above), whole, piece });
        };
        if let Some(above) = keep(piece) {
            add(above, true, piece.clone(), piece.id);
            continue;
        }
        // One part can hold separate bodies on both sides.
        let (up, down): (Vec<Manifold>, Vec<Manifold>) = mesh::loose_parts(&piece.body.solid())
            .into_iter()
            .partition(|body| cut::mostly_above(body, &shape));
        if up.is_empty() || down.is_empty() {
            add(down.is_empty(), false, piece.clone(), piece.id);
            continue;
        }
        let join = |bodies: Vec<Manifold>| Manifold::batch_boolean(&bodies, OpType::Add);
        let halves = names.name(piece, vec![join(up), join(down)]);
        for (half, above) in halves.into_iter().zip([true, false]) {
            add(above, false, half, piece.id);
        }
    }

    // Let the other side slide off the parts that were kept whole.
    let kept: Vec<(u64, bool, Arc<Manifold>)> = made
        .iter()
        .filter(|m| m.whole)
        .map(|m| (m.old, m.above == Some(true), m.piece.body.solid()))
        .collect();
    let beside = |m: &Cut, above: bool| m.above == Some(!above) && !(m.whole && above);
    // Finding the space they need is slow, so it is done for all at once.
    let rooms: Vec<Result<Manifold, String>> = std::thread::scope(|s| {
        let jobs: Vec<_> = kept
            .iter()
            .map(|(_, above, solid)| {
                let bodies: Vec<Arc<Manifold>> = made
                    .iter()
                    .filter(|m| beside(m, *above))
                    .map(|m| m.piece.body.solid())
                    .collect();
                let (shape, gap) = (&shape, setup.keep_gap);
                let side = if *above { -1.0 } else { 1.0 };
                let work = move || {
                    let bodies: Vec<&Manifold> = bodies.iter().map(|b| &**b).collect();
                    let away = cut::way_apart(solid, shape)? * side;
                    Ok(cut::room_for(solid, &bodies, away, gap))
                };
                std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work).unwrap()
            })
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    for ((id, above, _), space) in kept.into_iter().zip(rooms) {
        let space = space?;
        for m in made.iter_mut().filter(|m| beside(m, above)) {
            let room = cut::carve(&m.piece.body.solid(), &space);
            if room.is_empty() {
                let name = pieces.iter().find(|p| p.id == id).map_or("", |p| &p.name);
                return Err(format!(
                    "Nothing of {} is left beside {name}. Keep it on the other side.",
                    m.piece.name
                ));
            }
            if room.volume() < m.piece.body.solid().volume() - 1e-6 {
                m.piece = m.piece.reshaped(room);
            }
        }
    }
    add_keys(setup, &mut made, &mut names, &mut warnings)?;

    // Each cut object becomes two.
    let halves: Vec<(u64, [Group; 2])> = objects
        .iter()
        .map(|g| {
            let side = |n: usize| Group {
                id: next_id(),
                name: side_name(&g.name, sides(setup)[n], n),
            };
            (g.id, [side(0), side(1)])
        })
        .collect();
    let mut changes: Changes = Vec::new();
    for mut m in made {
        let old = pieces.iter().find(|p| p.id == m.old).and_then(|p| p.group.as_ref());
        m.piece.group = old
            .and_then(|g| halves.iter().find(|s| s.0 == g.id))
            .zip(m.above)
            .map(|(s, above)| s.1[!above as usize].clone());
        match changes.iter_mut().find(|c| c.0 == m.old) {
            Some(change) => change.1.push(m.piece),
            None => changes.push((m.old, vec![m.piece])),
        }
    }
    let message = if objects.is_empty() {
        format!("Sliced into {count} pieces.")
    } else {
        "Sliced in two, with each side's parts kept together.".into()
    };
    Ok(Made { changes, message, warnings, whole: false })
}

/// Adds the keys placed by hand to the two sides of a cut.
fn add_keys(
    setup: &Setup,
    made: &mut Vec<Cut>,
    names: &mut Namer,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    if !setup.keyed || setup.keys.is_empty() {
        return Ok(());
    }
    let on = |above: bool| -> Vec<usize> {
        (0..made.len()).filter(|&i| made[i].above == Some(above)).collect()
    };
    let (up, down) = (on(true), on(false));
    let solids =
        |list: &[usize]| list.iter().map(|&i| (*made[i].piece.body.solid()).clone()).collect::<Vec<_>>();
    let keyed = key::apply(solids(&up), solids(&down), &setup.keys)?;
    let same = up.into_iter().zip(keyed.above).chain(down.into_iter().zip(keyed.below));
    for (i, solid) in same.collect::<Vec<_>>() {
        if (solid.volume() - made[i].piece.body.solid().volume()).abs() > 1e-9 {
            made[i].piece = made[i].piece.reshaped(solid);
        }
    }
    let (old, base) = (made[0].old, format!("{} key", made[0].piece.base));
    for solid in keyed.loose {
        let piece = names.loose(&base, solid);
        made.push(Cut { old, above: None, whole: false, piece });
    }
    warnings.extend(keyed.warnings);
    Ok(())
}

/// Cuts along the seam, with each color going where it was sent.
fn cut_colors(
    setup: &Setup,
    pieces: &[Piece],
    piece: &Piece,
    help: &Help,
) -> Result<Made, String> {
    let set = object_of(pieces, piece);
    let (seen, hidden): (Vec<Piece>, Vec<Piece>) = set.iter().cloned().partition(|p| p.visible);
    let like = if piece.visible { piece } else { seen.first().ok_or("Nothing is visible.")? };
    let mut parts = by_color(&seen, like, pieces, &help.names, setup.paint_depth)?;
    for (i, p) in parts.iter_mut().enumerate() {
        p.mark = mark(1, piece.mark, i);
    }
    let keeps =
        parts.iter().filter_map(|p| setup.side_of(p.filament()).map(|s| (p.mark, s))).collect();
    // Joints placed on a part go to its color.
    let same = parts.iter().find(|p| p.filament() == piece.filament()).map(|p| p.mark);
    // Hidden parts join in only to end up on the right side.
    let group = parts[0].group.clone();
    parts.extend(hidden.into_iter().map(|p| Piece { group: group.clone(), ..p }));
    let setup = Setup { keeps, selected: same.or(setup.selected), ..setup.clone() };
    let made = cut_pieces(&setup, &parts)?;
    let new = made.changes.into_iter().flat_map(|c| c.1).collect();
    let message = "Sliced in two by color.".into();
    Ok(Made { changes: instead_of(&set, new), message, warnings: made.warnings, whole: false })
}

fn separate_colors(
    setup: &Setup,
    pieces: &[Piece],
    piece: &Piece,
    groups: &[(String, Vec<u8>)],
    help: &Help,
) -> Result<Made, String> {
    let set = object_of(pieces, piece);
    let mut new = by_color(&set, piece, pieces, &help.names, setup.paint_depth)?;
    let name = piece.group.as_ref().map_or(&piece.name, |g| &g.name);
    for (label, colors) in groups {
        let group = Group { id: next_id(), name: format!("{name} {label}") };
        let mut any = false;
        for p in new.iter_mut().filter(|p| colors.contains(&p.filament())) {
            p.group = Some(group.clone());
            any = true;
        }
        if !any {
            return Err("Those colors are too thin or too small to separate.".into());
        }
    }
    let message = "Separated the colors.".into();
    Ok(Made { changes: instead_of(&set, new), message, warnings: vec![], whole: false })
}

/// Pieces and the depth of their paint.
pub(super) type SplitKey = (Vec<u64>, u64);
type Solids = Vec<(u8, Manifold)>;

pub(super) fn split_key(set: &[Piece], depth: f64) -> SplitKey {
    (set.iter().map(|p| p.id).collect(), depth.to_bits())
}

static LAST_SPLIT: Mutex<Option<(SplitKey, Arc<Solids>)>> = Mutex::new(None);
/// What tells how far the one that is being found has got.
static SPLITTING: Mutex<Option<Arc<Job>>> = Mutex::new(None);

/// Waits for its turn, unless it is stopped meanwhile.
fn last_split() -> MutexGuard<'static, Option<(SplitKey, Arc<Solids>)>> {
    loop {
        match LAST_SPLIT.try_lock() {
            Ok(last) => return last,
            // The one before was stopped halfway.
            Err(TryLockError::Poisoned(e)) => {
                LAST_SPLIT.clear_poison();
                return e.into_inner();
            }
            Err(TryLockError::WouldBlock) => {
                let other = SPLITTING.lock().unwrap_or_else(|e| e.into_inner()).clone();
                stop::check(other.map_or(0.0, |job| job.done()));
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        }
    }
}

/// Lets go of the last solids unless they are of pieces that are still there.
pub(super) fn forget_split(all: impl Fn(&[u64]) -> bool) {
    // While they are being found they are needed.
    if let Ok(mut last) = LAST_SPLIT.try_lock()
        && last.as_ref().is_some_and(|(k, _)| !all(&k.0))
    {
        *last = None;
    }
}

/// The solids of each color. Finding them is slow, so the last ones are kept,
/// and whoever asks for them while they are being found waits for those.
pub(super) fn split_colors(set: &[Piece], depth: f64) -> Arc<Solids> {
    let key = split_key(set, depth);
    let mut last = last_split();
    if let Some((_, solids)) = last.as_ref().filter(|(k, _)| *k == key) {
        return solids.clone();
    }
    // Those of other pieces only take up room now.
    *last = None;
    *SPLITTING.lock().unwrap_or_else(|e| e.into_inner()) = stop::here().map(|p| p.job());
    let part = |p: &Piece| {
        let mesh = p.body.mesh();
        p.body.rest(&mesh);
        (mesh, p.filament())
    };
    let solids = Arc::new(paint::split_meshes(set.iter().map(part).collect(), depth));
    *last = Some((key, solids.clone()));
    solids
}

/// One piece for each color of `set`, all in one object. `piece` is the one of
/// them that lends its settings to colors that no part is made of.
fn by_color(
    set: &[Piece],
    piece: &Piece,
    pieces: &[Piece],
    names: &[String],
    depth: f64,
) -> Result<Vec<Piece>, String> {
    let mut own: Vec<u8> = set.iter().map(Piece::filament).collect();
    own.sort_unstable();
    own.dedup();
    // Nothing to do after an earlier split.
    if own.len() == set.len() && set.len() > 1 && !set.iter().any(Piece::painted) {
        return Ok(set.to_vec());
    }
    let solids = split_colors(set, depth);
    // Large ones aren't kept besides the pieces that they become.
    if solids.iter().map(|s| s.1.num_tri()).sum::<usize>() > 1_000_000
        && let Ok(mut last) = LAST_SPLIT.lock()
    {
        *last = None;
    }
    let solids = Arc::unwrap_or_clone(solids);
    if solids.len() < 2 {
        return Err("There is only one color here to split.".into());
    }
    let first = next_color(pieces);
    // One object, so that a slicer keeps the colors in place.
    let group = piece
        .group
        .clone()
        .unwrap_or_else(|| Group { id: next_id(), name: piece.name.clone() });
    let mut out = Vec::new();
    for (i, (filament, solid)) in solids.into_iter().enumerate() {
        // Print settings come from a part that already used this filament.
        let like = set.iter().find(|p| p.filament() == filament).unwrap_or(piece);
        let name = names.get(filament.max(1) as usize - 1).cloned();
        let name = name.unwrap_or_else(|| format!("Filament {filament}"));
        let new = Piece::new(name.clone(), name, solid, first + i);
        let mut new =
            Piece { settings: like.settings.clone(), group: Some(group.clone()), ..new };
        new.set_filament(filament);
        out.push(new);
    }
    Ok(out)
}

/// A solid made from a whole object, with the filament that covers most as its
/// own.
fn half(name: String, solid: Manifold, set: &[Piece], piece: &Piece, color: usize) -> Piece {
    let mesh = Mesh::from_solid(&solid);
    let mut areas = [0.0; 256];
    (0..mesh.tris.len()).for_each(|t| {
        areas[mesh.paint.get(t).copied().unwrap_or(0) as usize] += mesh.area(t);
    });
    let most = (1..256).max_by(|&a, &b| areas[a].total_cmp(&areas[b])).unwrap_or(1) as u8;
    let like = set.iter().find(|p| p.filament() == most).unwrap_or(piece);
    let new = Piece::of(name.clone(), name, Body::new(solid, &mesh), &mesh, color);
    let mut new = Piece { settings: like.settings.clone(), ..new };
    if areas[most as usize] > 0.0 && new.filament() != most {
        new.set_filament(most);
    }
    new
}

fn slice_around(
    setup: &Setup,
    pieces: &[Piece],
    piece: &Piece,
    help: &Help,
) -> Result<Made, String> {
    let set = object_of(pieces, piece);
    let ids: Vec<u64> = set.iter().map(|p| p.id).collect();
    let lasso = setup.lasso().ok_or("There is no line to slice along.")?;
    let known = help.known.as_ref().filter(|k| k.ids == ids);
    let line = match (&lasso.border, known) {
        (Some(border), _) => Some(border.clone()),
        (None, Some(known)) => known.line(lasso),
        (None, None) if lasso.closed && lasso.knots.len() > 2 => {
            Some(Paths::new(&looking_solid(&set).0).trace(&lasso.knots, true))
        }
        (None, None) => None,
    };
    let line = line.ok_or("The line around the model isn't closed yet.")?;
    let known = known.filter(|k| !k.light);
    stop::check(0.05);
    let skin = match known {
        Some(known) => Whole::Lent(&known.skin),
        // A single piece can be cut along its colors just as it is.
        None if set.len() == 1 && line.exact() && setup.tool != Tool::Plug => {
            let own = piece.filament();
            let shared = piece.body.mesh();
            piece.body.rest(&shared);
            let mut mesh = Mesh::clone(&shared);
            drop(shared);
            mesh.paint.resize(mesh.tris.len(), 0);
            mesh.paint.iter_mut().filter(|n| **n == 0).for_each(|n| *n = own);
            Whole::Own(Box::new(Skin::of_mesh(mesh)))
        }
        None => Whole::Own(Box::new(joined(&set))),
    };
    stop::check(0.3);
    let name = piece.group.as_ref().map_or(&piece.name, |g| &g.name);
    let first = next_color(pieces);
    let mut names = Namer::new(pieces);
    if setup.tool == Tool::Plug {
        let made = plug::cut(&skin, &line, &setup.plug)?;
        let label = format!("{name} plug-in");
        let label = format!("{label} {}", names.number(&label));
        let new = vec![
            half(name.clone(), made.body, &set, piece, piece.color),
            half(label, made.piece, &set, piece, first),
        ];
        let message = "Made a plug-in piece and its pocket.".into();
        let (changes, warnings) = (instead_of(&set, new), made.warnings);
        return Ok(Made { changes, message, warnings, whole: false });
    }

    let join = join_of(setup).filter(|_| !line.glue || !line.apart.is_empty());
    if !line.apart.is_empty() {
        if setup.keyed {
            return Err("Keys work with one area at a time. Use pegs, a recess or glue.".into());
        }
        return stop::within(0.3, 1.0, || {
            each_apart(skin, &line, join, pieces, &set, piece, name, first)
        });
    }
    let film = Film::new(&skin, &line, SMOOTH);
    let halves = stop::within(0.3, 0.95, || {
        if line.exact() { apart::cut(skin, &line, join) } else { around::cut_whole(skin, &film, join) }
    })?;
    let mut warnings: Vec<String> = joint_warning(join, &halves)?.into_iter().collect();
    let labels = if film.up.z > 0.7 { ["upper", "lower"] } else { ["A", "B"] };
    let mut made = Vec::new();
    let off = if halves.second_up { 0 } else { 1 };
    for (i, solid) in [halves.above, halves.below].into_iter().enumerate() {
        let label = match line.name.as_str() {
            "" => side_name(name, labels[i], i),
            part if i == off => free_name(part, pieces, &[]),
            _ => name.to_owned(),
        };
        let piece = half(label, solid, &set, piece, first + i);
        made.push(Cut { old: set[0].id, above: Some(i == 0), whole: false, piece });
    }
    add_keys(setup, &mut made, &mut names, &mut warnings)?;
    let new = made.into_iter().map(|m| m.piece).collect();
    let message = "Sliced in two along the line.".into();
    Ok(Made { changes: instead_of(&set, new), message, warnings, whole: false })
}

/// What to know about the joint that was made.
fn joint_warning(join: Option<Join>, halves: &around::Halves) -> Result<Option<String>, String> {
    Ok(match join {
        Some(Join::Pegs(p)) if halves.pegs < p.count => Some(format!(
            "Only {} of {} pegs fit. Try thinner or shorter ones.",
            halves.pegs, p.count
        )),
        Some(Join::Recess(r)) => match halves.rim {
            None => return Err("There is no room for a recess here. Try less depth.".into()),
            Some(rim) if rim > r.rim => {
                Some(format!("The rim was widened to {rim:.1} mm where walls are thin."))
            }
            _ => None,
        },
        _ => None,
    })
}

/// Takes areas that don't touch off one after the other, each as a piece.
#[allow(clippy::too_many_arguments)]
fn each_apart(
    skin: Whole,
    line: &Loop,
    join: Option<Join>,
    pieces: &[Piece],
    set: &[Piece],
    piece: &Piece,
    name: &str,
    first: usize,
) -> Result<Made, String> {
    let count = line.apart.len() + 1;
    let mut skin = skin;
    // Slicing the same piece again goes on counting.
    let mut names = (1..)
        .map(|n| format!("{name} part {n}"))
        .filter(|n| !pieces.iter().any(|p| p.name == *n));
    let (mut parts, mut warnings) = (Vec::new(), Vec::new());
    for (i, line) in line.each().enumerate() {
        let share = |part: f32| (i as f32 + part) / count as f32;
        let label = match line.name.as_str() {
            "" => names.next().unwrap_or_default(),
            part => free_name(part, pieces, &parts),
        };
        let join = join.filter(|_| !line.glue);
        let of = |why: String| format!("part {} of {count} didn't work: {why}", i + 1);
        let cut = || apart::cut(Whole::Lent(&skin), &line, join);
        let made = stop::within(share(0.0), share(0.8), cut).and_then(|halves| {
            let warning = joint_warning(join, &halves)?;
            Ok((halves, warning))
        });
        stop::check(share(0.8));
        let (halves, warning) = match made {
            // One without room for a joint doesn't keep the others from theirs.
            Err(_) if join.is_some() => {
                let halves = apart::cut(Whole::Lent(&skin), &line, None).map_err(of)?;
                (halves, Some("There is no room for the joint, so its faces are plain, for glue.".into()))
            }
            made => made.map_err(of)?,
        };
        warnings.extend(warning.map(|w| format!("{label}: {w}")));
        let (part, rest) = match halves.second_up {
            true => (halves.above, halves.below),
            false => (halves.below, halves.above),
        };
        parts.push(half(label, part, set, piece, first + i));
        if i + 1 < count {
            skin = Whole::Own(Box::new(Skin::new(rest)));
        } else {
            parts.insert(0, half(name.to_owned(), rest, set, piece, piece.color));
        }
    }
    let message = format!("Took off {count} parts.");
    Ok(Made { changes: instead_of(set, parts), message, warnings, whole: false })
}

/// A name for a part that no other piece has.
fn free_name(part: &str, pieces: &[Piece], new: &[Piece]) -> String {
    let used: Vec<&str> = pieces.iter().chain(new).map(|p| p.name.as_str()).collect();
    unused(part, &used)
}

/// The joint for seams around the model.
pub(super) fn join_of(setup: &Setup) -> Option<Join> {
    let j = &setup.joint;
    match (setup.keyed, setup.recessed, j.kind) {
        (true, ..) => None,
        (_, true, _) => Some(Join::Recess(Recess { gap: j.gap, flip: j.flip, ..setup.recess })),
        (_, _, JointKind::Pegs) => Some(Join::Pegs(Pegs {
            count: j.count,
            diameter: j.diameter,
            depth: j.depth,
            gap: j.gap,
            wall: j.wall,
            flip: j.flip,
        })),
        _ => None,
    }
}

/// A key as it would be placed at a point on the seam.
pub(super) fn key_at(like: &Key, at: DVec3, up: DVec3) -> Key {
    Key { at, up, ..*like }
}

#[cfg(test)]
mod tests {
    use super::*;
    use manifold_rust::linalg::Vec3;

    #[test]
    fn parts_get_names_of_their_own_each_time() {
        let bar = Manifold::cube(Vec3::new(60.0, 10.0, 10.0), true).refine_to_length(1.0);
        let mut mesh = Mesh::from_solid(&bar);
        mesh.paint = (0..mesh.tris.len())
            .map(|t| {
                let x = mesh.tris[t].iter().map(|&i| mesh.verts[i as usize].x).sum::<f64>() / 3.0;
                [2, 1, 3, 1, 2][((x + 30.0) / 12.0).clamp(0.0, 4.0) as usize]
            })
            .collect();
        let solid = Manifold::from_mesh_gl64(&mesh.to_gl());
        let name = "Bar".to_owned();
        let mut pieces =
            vec![Piece::of(name.clone(), name, Body::new(solid, &mesh), &mesh, 0)];
        // Both ends, and then the middle and what is beside it.
        for picks in [vec![(-25.0, 2), (25.0, 2)], vec![(-15.0, 1), (15.0, 1)]] {
            let set = vec![pieces[0].clone()];
            let skin = Whole::Own(Box::new(joined(&set)));
            let picks: Vec<(DVec3, u8)> =
                picks.into_iter().map(|(x, c)| (DVec3::new(x, -5.0, 0.0), c)).collect();
            let line = apart::picked(&skin, &picks).line.unwrap();
            assert_eq!(line.apart.len(), 1);
            let made = each_apart(skin, &line, None, &pieces, &set, &set[0], "Bar", 1).unwrap();
            pieces.remove(0);
            pieces.splice(0..0, made.changes.into_iter().flat_map(|c| c.1));
        }
        let mut names: Vec<&str> = pieces.iter().map(|p| p.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["Bar", "Bar part 1", "Bar part 2", "Bar part 3", "Bar part 4"]);
    }

    #[test]
    fn one_of_several_parts_can_be_for_glue_only() {
        let bar = Manifold::cube(Vec3::new(60.0, 10.0, 10.0), true).refine_to_length(1.0);
        let mut mesh = Mesh::from_solid(&bar);
        mesh.paint = (0..mesh.tris.len())
            .map(|t| {
                let x = mesh.tris[t].iter().map(|&i| mesh.verts[i as usize].x).sum::<f64>() / 3.0;
                if x.abs() > 18.0 { 2 } else { 1 }
            })
            .collect();
        let solid = Manifold::from_mesh_gl64(&mesh.to_gl());
        let piece = Piece::of("Bar".into(), "Bar".into(), Body::new(solid, &mesh), &mesh, 0);
        let set = vec![piece];
        let picks = [(DVec3::new(-25.0, -5.0, 0.0), 2), (DVec3::new(25.0, -5.0, 0.0), 2)];
        let sizes = |glue: &[(DVec3, u8)]| {
            let skin = joined(&set);
            let found = apart::picked(&skin, &picks);
            assert_eq!(found.parts.len(), 2);
            assert_eq!(found.parts[1].picks, [1]);
            assert!((found.parts[0].hi.x + 18.0).abs() < 1.5);
            let whole = (set[0].lo, set[0].hi);
            let mut line = dressed(&found, &picks, glue, whole).unwrap();
            line.name = "Head".into();
            let join = Some(Join::Recess(Recess { depth: 2.0, ..Setup::default().recess }));
            let made =
                each_apart(Whole::Own(Box::new(skin)), &line, join, &set, &set, &set[0], "Bar", 1).unwrap();
            let pieces: Vec<Piece> = made.changes.into_iter().flat_map(|c| c.1).collect();
            assert_eq!(pieces[1].name, "Head");
            let mut list: Vec<(f64, f64)> =
                pieces[1..].iter().map(|p| (p.lo.x, p.hi.x - p.lo.x)).collect();
            list.sort_by(|a, b| a.0.total_cmp(&b.0));
            (list[0].1, list[1].1)
        };
        let (left, right) = sizes(&[]);
        assert!((left - right).abs() < 0.5, "{left} {right}");
        let (plain, joined) = sizes(&picks[..1]);
        assert!(plain < left - 1.0 && (joined - right).abs() < 0.1, "{plain} {left} {joined} {right}");
    }
}
