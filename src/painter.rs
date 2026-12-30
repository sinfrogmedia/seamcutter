//! Painting a model: finds the edges of its shape, so that a click fills all
//! of a boot and a brush stops at the edge of a belt.

mod outline;

pub use outline::Wire;

use crate::find::Mirror;
use crate::mesh::Mesh;
use crate::pick::Picker;
use glam::{DVec3, Vec3};
use manifold_rust::manifold::Manifold;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

const NONE: u32 = u32::MAX;
/// Bends below this are part of a soft shape, not an edge.
const EDGE: f32 = 0.10;
/// The largest spread of a fill. At 1 it stops at right-angled folds.
pub const MOST_SPREAD: f64 = 1.4;
/// Set on triangles that are lit up, above the number of the color.
pub const LIT: u8 = 0x80;

/// Something painted, kept so that it can be done again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Op {
    /// The area around a point, up to its edges. `spread` goes from 0 to 1.
    Fill {
        at: DVec3,
        spread: f64,
        color: u8,
        /// Not in projects from before version 1.0, whose fills went by
        /// coarser edges and have to stay what they were.
        #[serde(default)]
        fine: bool,
        /// Only what has the color of that point and hangs together.
        #[serde(default)]
        within: bool,
    },
    /// One touch of the brush, which may stop at edges.
    Dab { at: DVec3, radius: f64, edges: bool, color: u8 },
    /// Takes specks away and evens out borders.
    Clean,
    All { color: u8 },
    /// One touch of the eraser, which brings back what was there before. A spot
    /// goes back once for each stroke, whatever number that has.
    Erase { at: DVec3, radius: f64, edges: bool, stroke: u32 },
    /// What is inside a line through these points, which follows creases if it
    /// is to `snap`. With `flip` it is what's outside.
    Outline { points: Vec<DVec3>, snap: bool, flip: bool, color: u8 },
    /// Gives everything of one color another one, as if it had always been that.
    Merge { from: u8, to: u8 },
    /// Evens out the borders under the brush.
    Smooth { at: DVec3, radius: f64 },
    /// Something that leaves some colors alone, a bit for each.
    Beside { colors: u64, op: Box<Op> },
}

impl Op {
    /// The same on the other side of the model.
    pub fn mirrored(&self, mirror: &Mirror) -> Self {
        let mut new = self.clone();
        match &mut new {
            Op::Fill { at, .. }
            | Op::Dab { at, .. }
            | Op::Erase { at, .. }
            | Op::Smooth { at, .. } => *at = mirror.point(*at),
            Op::Outline { points, .. } => points.iter_mut().for_each(|p| *p = mirror.point(*p)),
            Op::Beside { op, .. } => **op = op.mirrored(mirror),
            Op::Clean | Op::All { .. } | Op::Merge { .. } => {}
        }
        new
    }

    /// The number of the stroke, if this is the eraser.
    pub fn stroke(&self) -> u32 {
        match self {
            Op::Erase { stroke, .. } => *stroke,
            Op::Beside { op, .. } => op.stroke(),
            _ => 0,
        }
    }
}

/// Colors that a triangle had before, the last one first.
type Under = [u8; 3];

/// Triangles that changed, with the color they had and those before it.
pub type Change = Vec<(u32, u8, Under)>;

/// The bit of a color in a set of them.
pub fn bit(color: u8) -> u64 {
    1_u64.checked_shl(color as u32 & 0x7f).unwrap_or(0)
}

/// An area, made of two smaller ones or as it was first found.
#[derive(Clone, Copy)]
struct Area {
    parent: u32,
    /// How strong the edge was that its halves met at.
    height: f32,
    /// Its place in `members`.
    from: u32,
    to: u32,
}

/// The surface divided along its edges, into areas within larger areas.
#[derive(Default)]
struct Areas {
    /// The smallest area each triangle is in.
    leaf: Vec<u32>,
    list: Vec<Area>,
    /// Triangles, in such an order that those of any area are in a row.
    members: Vec<u32>,
}

/// The triangles and corners of a solid, and the filament it is made of.
type Place = (Range<usize>, Range<usize>, u8);

/// The surface of some solids, ready to be painted.
pub struct Canvas {
    mesh: Arc<Mesh>,
    /// The triangles and corners of each solid.
    parts: Vec<Place>,
    next: Vec<[u32; 3]>,
    middle: Vec<Vec3>,
    area: Vec<f32>,
    /// How sharply the surface bends at each triangle.
    bend: Vec<f32>,
    picker: Arc<Picker>,
    size: f64,
    areas: Areas,
    /// The coarser ones for fills from old projects, once there is one.
    coarse: Option<Areas>,
    /// The color of each triangle, and whether it is lit up.
    shown: Arc<Vec<u8>>,
    lit: Vec<u32>,
    /// The area that this is in, and whether only one color of it.
    lit_for: (u32, bool),
    /// What the eraser brings back.
    under: Vec<Under>,
    /// Where the eraser was during a stroke, and the number of that.
    erased: (u32, HashSet<u32>),
    /// Colors that stay as they are, a bit for each.
    guard: u64,
    /// Places in a list during a search, `NONE` between searches.
    place: Vec<u32>,
    /// Counts up when `shown` changes.
    version: u64,
    /// Counts up when the colors change, but not for what lights up.
    edits: u64,
    /// The distance to triangles during a search, infinite between searches.
    far: Vec<f32>,
}

/// Works out one value for each place, on all processors.
fn each<T: Send + Default + Clone>(count: usize, job: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let mut out = vec![T::default(); count];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let share = count.div_ceil(threads).max(4096);
    if count <= share {
        return (0..count).map(job).collect();
    }
    std::thread::scope(|s| {
        for (n, some) in out.chunks_mut(share).enumerate() {
            let job = &job;
            s.spawn(move || {
                some.iter_mut().enumerate().for_each(|(i, v)| *v = job(n * share + i));
            });
        }
    });
    out
}

fn root(up: &mut [u32], mut i: u32) -> u32 {
    while up[i as usize] != i {
        up[i as usize] = up[up[i as usize] as usize];
        i = up[i as usize];
    }
    i
}

impl Canvas {
    /// Each solid comes with the filament that it is made of.
    pub fn new(solids: &[(Arc<Manifold>, u8)]) -> Self {
        Self::of(solids.to_vec())
    }

    /// The same, but lets go of each solid as soon as its surface is known.
    pub fn of(solids: Vec<(Arc<Manifold>, u8)>) -> Self {
        let mut mesh = Mesh::default();
        let mut parts = Vec::new();
        let boxes: Vec<_> = solids.iter().map(|s| s.0.bounding_box()).collect();
        let size = boxes
            .iter()
            .map(|b| (b.max.x - b.min.x).max(b.max.y - b.min.y).max(b.max.z - b.min.z))
            .fold(1.0, f64::max);
        // Large flat faces have too few triangles to paint a part of them.
        // Large ones aren't divided as finely, so that they stay quick.
        const MOST: f64 = 2_500_000.0;
        let surface: f64 = solids.iter().map(|s| s.0.surface_area()).sum();
        let long = (size / 280.0).clamp(0.3, 1.5).max((surface / 0.43 / MOST).sqrt());
        for (solid, own) in solids {
            let mut part = Mesh::from_solid(&solid);
            if part.tris.len() < 1_500_000 {
                part = Mesh::from_solid(&solid.refine_to_length(long));
            }
            drop(solid);
            part.paint.resize(part.tris.len(), 0);
            part.paint.iter_mut().filter(|p| **p == 0).for_each(|p| *p = own);
            let (t, v) = (mesh.tris.len(), mesh.verts.len());
            parts.push((t..t + part.tris.len(), v..v + part.verts.len(), own));
            mesh.tris.extend(part.tris.iter().map(|t| t.map(|i| i + v as u32)));
            mesh.verts.append(&mut part.verts);
            mesh.paint.append(&mut part.paint);
        }
        let count = mesh.tris.len();
        let (picker, next) = std::thread::scope(|s| {
            let picker = s.spawn(|| Picker::new(&mesh));
            let next = mesh.neighbours();
            (picker.join().unwrap(), next)
        });
        let next = each(count, |t| next[t].map(|n| if n == usize::MAX { NONE } else { n as u32 }));
        let corners = |t: usize| mesh.tris[t].map(|i| mesh.verts[i as usize]);
        let middle = each(count, |t| (corners(t).iter().sum::<DVec3>() / 3.0).as_vec3());
        let push = each(count, |t| {
            let [a, b, c] = corners(t);
            ((b - a).cross(c - a) / 2.0).as_vec3()
        });
        let area = each(count, |t| push[t].length());
        let scale = (size * 0.004).clamp(0.2, 1.0) as f32;
        let [fine, bend] = bends(&next, &middle, &push, &area, [(scale * 0.6, 3), (scale, 4)]);
        let shown = Arc::new(std::mem::take(&mut mesh.paint));
        // What was there from the start stays there.
        let under = each(count, |t| [shown[t]; 3]);
        let mut canvas = Self {
            parts,
            next,
            middle,
            area,
            bend,
            picker: Arc::new(picker),
            size,
            areas: Areas::default(),
            coarse: None,
            shown,
            lit: vec![],
            lit_for: (NONE, false),
            under,
            erased: (0, HashSet::new()),
            guard: 0,
            place: vec![NONE; count],
            version: 1,
            edits: 1,
            far: vec![f32::INFINITY; count],
            mesh: Arc::new(mesh),
        };
        canvas.areas = canvas.find_areas(&fine, 0.01);
        canvas
    }

    fn long(&self, t: usize, k: usize) -> f32 {
        let t = self.mesh.tris[t];
        let [a, b] = [t[k], t[(k + 1) % 3]].map(|i| self.mesh.verts[i as usize]);
        a.distance(b) as f32
    }

    // ------------------------------------------------------------ areas

    /// Divides the surface along its edges, and works out in which order the
    /// areas belong together. Those with a weaker edge than `soft` between
    /// them are one from the start.
    fn find_areas(&self, bend: &[f32], soft: f32) -> Areas {
        let count = self.next.len();
        let speck = (self.size * 0.002).powi(2) as f32;
        // Like water that rises from the lowest places: where two pools meet
        // is an edge.
        let level = |t: usize| (bend[t].min(1.9) * 32000.0) as u32;
        let mut order: Vec<u64> = each(count, |t| (level(t) as u64) << 32 | t as u64);
        order.sort_unstable();
        let mut pool = vec![NONE; count];
        let (mut up, mut low, mut wet) = (Vec::new(), Vec::new(), Vec::new());
        for t in order.into_iter().map(|o| o as u32 as usize) {
            let mut around: [u32; 3] = [NONE; 3];
            let mut own = (f32::INFINITY, NONE);
            for (k, slot) in around.iter_mut().enumerate() {
                let n = self.next[t][k];
                if n != NONE && pool[n as usize] != NONE {
                    *slot = root(&mut up, pool[n as usize]);
                    if bend[n as usize] < own.0 {
                        own = (bend[n as usize], *slot);
                    }
                }
            }
            if own.1 == NONE {
                own.1 = up.len() as u32;
                up.push(own.1);
                low.push(bend[t]);
                wet.push(0.0_f32);
            }
            pool[t] = own.1;
            wet[own.1 as usize] += self.area[t];
            for other in around {
                let own = root(&mut up, own.1);
                if other == NONE || root(&mut up, other) == own {
                    continue;
                }
                let (a, b) = (own as usize, root(&mut up, other) as usize);
                let shallow = bend[t] - low[a].max(low[b]);
                if shallow < soft || wet[a].min(wet[b]) < speck {
                    let (a, b) = if wet[a] < wet[b] { (b, a) } else { (a, b) };
                    up[b] = a as u32;
                    low[a] = low[a].min(low[b]);
                    wet[a] += wet[b];
                }
            }
        }
        let mut number = vec![NONE; up.len()];
        let mut sizes: Vec<f64> = Vec::new();
        let mut leaf = pool;
        for t in 0..count {
            let r = root(&mut up, leaf[t]) as usize;
            if number[r] == NONE {
                number[r] = sizes.len() as u32;
                sizes.push(0.0);
            }
            leaf[t] = number[r];
            sizes[number[r] as usize] += self.area[t] as f64;
        }
        self.join_areas(bend, leaf, sizes)
    }

    /// Joins the two areas with the weakest edge between them, again and again.
    fn join_areas(&self, bend: &[f32], leaf: Vec<u32>, mut sizes: Vec<f64>) -> Areas {
        let first = sizes.len();
        // Length of each border, and how sharp it is along that length.
        let mut borders: Vec<HashMap<u32, (f64, f64)>> = vec![HashMap::new(); first];
        for t in 0..self.next.len() {
            for k in 0..3 {
                let n = self.next[t][k];
                if n == NONE || leaf[n as usize] == leaf[t] {
                    continue;
                }
                let long = self.long(t, k) as f64;
                let sharp = bend[t].max(bend[n as usize]).min(1.0) as f64;
                let b = borders[leaf[t] as usize].entry(leaf[n as usize]).or_default();
                (b.0, b.1) = (b.0 + long, b.1 + sharp * long);
            }
        }
        // Small areas are details of what is around them, so they go first.
        let whole = (self.size * 0.1).powi(2);
        let cost = |a: f64, b: f64, border: (f64, f64)| {
            let sharp = border.1 / border.0.max(1e-9);
            (sharp + 0.01) * (a.min(b) / whole).powf(0.3)
        };
        #[derive(PartialEq, PartialOrd)]
        struct Next(f64, u32, u32);
        impl Eq for Next {}
        impl Ord for Next {
            fn cmp(&self, other: &Self) -> std::cmp::Ordering {
                self.0.total_cmp(&other.0).then((self.1, self.2).cmp(&(other.1, other.2)))
            }
        }
        let mut open = BinaryHeap::new();
        for (a, list) in borders.iter().enumerate() {
            for (&b, border) in list.iter().filter(|b| *b.0 > a as u32) {
                let cost = cost(sizes[a], sizes[b as usize], *border);
                open.push(Reverse(Next(cost, a as u32, b)));
            }
        }
        // `at` is where the borders of an area are; an area joined into another
        // one has none.
        let mut parent = vec![NONE; first];
        let mut height = vec![0.0_f64; first];
        let mut halves: Vec<[u32; 2]> = Vec::new();
        let mut at: Vec<u32> = (0..first as u32).collect();
        while let Some(Reverse(Next(was, a, b))) = open.pop() {
            if parent[a as usize] != NONE || parent[b as usize] != NONE {
                continue;
            }
            let (ha, hb) = (at[a as usize] as usize, at[b as usize] as usize);
            let Some(&border) = borders[ha].get(&b) else { continue };
            let now = cost(sizes[a as usize], sizes[b as usize], border);
            if now > was * 1.0001 {
                open.push(Reverse(Next(now, a, b)));
                continue;
            }
            // The one with fewer borders moves into the other.
            let (big, small, keep, gone) =
                if borders[ha].len() < borders[hb].len() { (hb, ha, b, a) } else { (ha, hb, a, b) };
            let new = parent.len() as u32;
            let moved = std::mem::take(&mut borders[small]);
            let mut mine = std::mem::take(&mut borders[big]);
            mine.remove(&gone);
            let mut changed: Vec<u32> = Vec::new();
            for (n, border) in moved.into_iter().filter(|(n, _)| *n != keep) {
                let slot = mine.entry(n).or_default();
                (slot.0, slot.1) = (slot.0 + border.0, slot.1 + border.1);
                changed.push(n);
            }
            sizes.push(sizes[a as usize] + sizes[b as usize]);
            parent.push(NONE);
            height.push(was.max(height[a as usize]).max(height[b as usize]));
            (parent[a as usize], parent[b as usize]) = (new, new);
            halves.push([a, b]);
            at.push(big as u32);
            // Neighbours know it by its new number.
            for (&n, border) in &mine {
                let theirs = &mut borders[at[n as usize] as usize];
                theirs.remove(&a);
                theirs.remove(&b);
                theirs.insert(new, *border);
                let cost = cost(sizes[new as usize], sizes[n as usize], *border);
                open.push(Reverse(Next(cost, n.min(new), n.max(new))));
            }
            borders[big] = mine;
        }
        // From the top down, so that the halves of an area are in a row.
        let mut place = vec![0_u32; first];
        let mut spans = vec![(0_u32, 0_u32); parent.len()];
        let mut leaves = 0;
        for top in (0..parent.len()).filter(|&i| parent[i] == NONE) {
            let mut stack = vec![(top as u32, false)];
            while let Some((i, done)) = stack.pop() {
                let i = i as usize;
                if i < first {
                    place[i] = leaves;
                    leaves += 1;
                    spans[i] = (leaves - 1, leaves);
                } else if done {
                    let [a, b] = halves[i - first].map(|h| spans[h as usize]);
                    spans[i] = (a.0.min(b.0), a.1.max(b.1));
                } else {
                    stack.push((i as u32, true));
                    stack.extend(halves[i - first].map(|h| (h, false)));
                }
            }
        }
        let mut starts = vec![0_u32; first + 1];
        leaf.iter().for_each(|&l| starts[place[l as usize] as usize + 1] += 1);
        (0..first).for_each(|i| starts[i + 1] += starts[i]);
        let mut slot = starts.clone();
        let mut members = vec![0; leaf.len()];
        for (t, &l) in leaf.iter().enumerate() {
            let s = &mut slot[place[l as usize] as usize];
            members[*s as usize] = t as u32;
            *s += 1;
        }
        let list = (0..parent.len())
            .map(|i| Area {
                parent: parent[i],
                height: height[i] as f32,
                from: starts[spans[i].0 as usize],
                to: starts[spans[i].1 as usize],
            })
            .collect();
        Areas { leaf, list, members }
    }
}

impl Areas {
    /// The largest area around a triangle without an edge stronger than
    /// `spread` allows.
    fn at(&self, tri: usize, spread: f64) -> u32 {
        let limit = 0.004 * 250.0_f64.powf(spread.clamp(0.0, MOST_SPREAD)) as f32;
        let mut i = self.leaf[tri];
        while self.list[i as usize].parent != NONE {
            let up = self.list[i as usize].parent;
            if self.list[up as usize].height > limit {
                break;
            }
            i = up;
        }
        i
    }

    /// The spread at which a fill here is clearly larger than at this one, or
    /// clearly smaller, if there is one.
    fn next_spread(&self, tri: usize, spread: f64, larger: bool) -> Option<f64> {
        /// Smaller changes would hardly be noticed.
        const CLEAR: f64 = 1.25;
        let size = |i: u32| self.members(i).len() as f64;
        let now = size(self.at(tri, spread));
        let end = 0.004 * 250.0_f64.powf(MOST_SPREAD);
        let mut i = self.leaf[tri];
        let mut best = None;
        loop {
            let up = self.list[i as usize].parent;
            // Halfway between where this area starts and the next one does.
            let from = (self.list[i as usize].height as f64).clamp(0.004, end);
            let to = if up == NONE { end } else { self.list[up as usize].height as f64 };
            let there = ((from * to.clamp(0.004, end)).sqrt() / 0.004).ln() / 250.0_f64.ln();
            if self.at(tri, there) == i {
                if larger && size(i) > now * CLEAR {
                    return Some(there);
                }
                if !larger && size(i) * CLEAR < now {
                    best = Some(there);
                }
            }
            if up == NONE {
                return best;
            }
            i = up;
        }
    }

    fn members(&self, area: u32) -> &[u32] {
        let a = self.list[area as usize];
        &self.members[a.from as usize..a.to as usize]
    }

    fn has(&self, area: u32, tri: usize) -> bool {
        let (a, l) = (self.list[area as usize], self.list[self.leaf[tri] as usize]);
        (a.from..a.to).contains(&l.from)
    }
}

impl Canvas {
    /// The spread at which a fill here is clearly larger than at this one, or
    /// clearly smaller, if there is one.
    pub fn next_spread(&self, tri: usize, spread: f64, larger: bool) -> Option<f64> {
        self.areas.next_spread(tri, spread, larger)
    }

    /// What a fill in this area gets: all of it, or with `within` only what
    /// has the color of a triangle and hangs together with that.
    fn poured(&self, areas: &Areas, area: u32, tri: usize, within: bool) -> Vec<u32> {
        let all = areas.members(area);
        let color = self.color(tri);
        if !within || all.iter().all(|&t| self.color(t as usize) == color) {
            return all.to_vec();
        }
        let mut seen = vec![false; self.shown.len()];
        seen[tri] = true;
        let (mut list, mut at) = (vec![tri as u32], 0);
        while at < list.len() {
            for n in self.next[list[at] as usize].into_iter().filter(|&n| n != NONE) {
                let i = n as usize;
                if !seen[i] && self.color(i) == color && areas.has(area, i) {
                    seen[i] = true;
                    list.push(n);
                }
            }
            at += 1;
        }
        list
    }

    // ------------------------------------------------------------ painting

    /// Where a line first meets the model.
    pub fn hit(&self, from: DVec3, to: DVec3) -> Option<(usize, DVec3)> {
        let to = from + (to - from).normalize_or_zero() * (self.picker.farthest(from) + 1.0);
        self.picker.hit(from, to).map(|h| (h.tri, h.point))
    }

    /// The whole surface, to find what a line meets.
    pub fn picker(&self) -> Arc<Picker> {
        self.picker.clone()
    }

    /// A circle around a point, laid onto the surface as seen from `from`.
    pub fn ring(&self, tri: usize, at: DVec3, radius: f64, from: DVec3) -> Vec<DVec3> {
        const POINTS: usize = 48;
        // A single triangle can face anywhere, so ask those around it as well.
        let (mut list, mut done) = (vec![tri as u32], 0);
        let mut way = DVec3::ZERO;
        while done < list.len().min(80) {
            let t = list[done] as usize;
            done += 1;
            let [a, b, c] = self.mesh.tris[t].map(|i| self.mesh.verts[i as usize]);
            way += (b - a).cross(c - a);
            for n in self.next[t] {
                if n != NONE && !list.contains(&n) {
                    list.push(n);
                }
            }
        }
        let up = way.normalize_or(DVec3::Z);
        let up = if up.dot(from - at) < 0.0 { -up } else { up };
        let (x, y) = up.any_orthonormal_pair();
        let lift = up * radius * 0.8;
        let heights: Vec<f64> = (0..POINTS)
            .map(|i| {
                let (s, c) = (std::f64::consts::TAU * i as f64 / POINTS as f64).sin_cos();
                let p = at + (x * c + y * s) * radius;
                let high = self.picker.hit(p + lift, p - lift).map(|h| (h.point - at).dot(up));
                // Neither up a wall nor down a cliff.
                high.unwrap_or(0.0).clamp(-0.5 * radius, 0.5 * radius)
            })
            .collect();
        (0..POINTS)
            .map(|i| {
                let (s, c) = (std::f64::consts::TAU * i as f64 / POINTS as f64).sin_cos();
                let near = |d: usize| heights[(i + POINTS + d - 4) % POINTS];
                let high = (0..9).map(near).sum::<f64>() / 9.0;
                at + (x * c + y * s) * radius + up * high
            })
            .collect()
    }

    /// The triangle closest to a point, if there is one nearby.
    fn nearest(&self, p: DVec3) -> Option<usize> {
        for reach in [0.02, 0.3, 1.5, 5.0] {
            let mut best: Option<(f64, usize)> = None;
            for i in 14..27 {
                let way = DVec3::new((i / 9) as f64, (i / 3 % 3) as f64, (i % 3) as f64) - 1.0;
                // A little askew, as straight lines like to run along edges.
                let way = (way + DVec3::new(0.0137, 0.0291, 0.0073)).normalize() * reach;
                // Through the point, as it is mostly right on the surface.
                for end in [way, -way] {
                    if let Some(h) = self.picker.hit(p - end, p + end) {
                        let far = h.point.distance(p);
                        if best.is_none_or(|b| far < b.0) {
                            best = Some((far, h.tri));
                        }
                    }
                }
            }
            if let Some((_, tri)) = best {
                return Some(tri);
            }
        }
        None
    }

    #[doc(hidden)]
    pub fn bend_of(&self, tri: usize) -> f32 {
        self.bend[tri]
    }

    pub fn color(&self, tri: usize) -> u8 {
        self.shown[tri] & !LIT
    }

    /// Paints, and tells what changed.
    pub fn run(&mut self, op: &Op) -> Change {
        self.light(None);
        match *op {
            Op::Fill { at, spread, color, fine, within } => {
                let Some(tri) = self.nearest(at) else { return vec![] };
                if !fine && self.coarse.is_none() {
                    self.coarse = Some(self.find_areas(&self.bend, 0.02));
                }
                let areas = self.coarse.as_ref().filter(|_| !fine).unwrap_or(&self.areas);
                let list = self.poured(areas, areas.at(tri, spread), tri, within);
                self.set(list, |_| color)
            }
            Op::Dab { at, radius, edges, color } => {
                let Some(tri) = self.nearest(at) else { return vec![] };
                let list = self.reach(tri, at.as_vec3(), radius as f32, edges);
                self.set(list, |_| color)
            }
            Op::Clean => self.clean(),
            Op::All { color } => self.set((0..self.shown.len() as u32).collect(), |_| color),
            Op::Erase { at, radius, edges, stroke } => {
                if self.erased.0 != stroke {
                    self.erased = (stroke, HashSet::new());
                }
                let Some(tri) = self.nearest(at) else { return vec![] };
                let list = self.reach(tri, at.as_vec3(), radius as f32, edges);
                let list = self.with_crumbs(list, radius as f32);
                self.erase(list)
            }
            Op::Outline { ref points, snap, flip, color } => {
                let list = self.inside(points, snap, flip);
                self.set(list, |_| color)
            }
            Op::Merge { from, to } => self.merge(from, to),
            Op::Smooth { at, radius } => {
                let Some(tri) = self.nearest(at) else { return vec![] };
                let list = self.reach(tri, at.as_vec3(), radius as f32, false);
                self.smooth(list, radius as f32)
            }
            Op::Beside { colors, ref op } => {
                let before = std::mem::replace(&mut self.guard, colors);
                let change = self.run(op);
                self.guard = before;
                change
            }
        }
    }

    fn set(&mut self, list: Vec<u32>, color: impl Fn(usize) -> u8) -> Change {
        let shown = Arc::make_mut(&mut self.shown);
        let mut change = Vec::new();
        for (i, t) in list.into_iter().enumerate() {
            let old = shown[t as usize];
            if old != color(i) && self.guard & bit(old) == 0 {
                shown[t as usize] = color(i);
                let under = &mut self.under[t as usize];
                change.push((t, old, *under));
                *under = [old, under[0], under[1]];
            }
        }
        self.version += !change.is_empty() as u64;
        self.edits += !change.is_empty() as u64;
        change
    }

    /// Adds the bits of the same colors that would be left over beside a list,
    /// too small to be there on purpose.
    fn with_crumbs(&self, mut list: Vec<u32>, radius: f32) -> Vec<u32> {
        const MOST: usize = 60;
        let least = (radius * 0.2).powi(2);
        let mut under: HashSet<u32> = list.iter().copied().collect();
        let mut seen = under.clone();
        for i in 0..list.len() {
            let color = self.color(list[i] as usize);
            if self.guard & bit(color) != 0 {
                continue;
            }
            let near = |t: u32| {
                self.next[t as usize].into_iter().filter(|&n| n != NONE && self.color(n as usize) == color)
            };
            for start in near(list[i]) {
                if !seen.insert(start) {
                    continue;
                }
                let (mut bits, mut at, mut area) = (vec![start], 0, 0.0);
                // What meets a larger patch that was looked at is part of that.
                let mut small = true;
                while small && at < bits.len() {
                    area += self.area[bits[at] as usize];
                    small = area < least && bits.len() < MOST;
                    for n in near(bits[at]) {
                        if seen.insert(n) {
                            bits.push(n);
                        } else if !bits.contains(&n) && !list.contains(&n) {
                            small = false;
                        }
                    }
                    at += 1;
                }
                if small {
                    under.extend(&bits);
                    list.extend(bits);
                }
            }
        }
        list
    }

    fn merge(&mut self, from: u8, to: u8) -> Change {
        let shown = Arc::make_mut(&mut self.shown);
        let mut change = Vec::new();
        for (t, (mark, under)) in shown.iter_mut().zip(&mut self.under).enumerate() {
            if *mark == from || under.contains(&from) {
                change.push((t as u32, *mark, *under));
                *mark = if *mark == from { to } else { *mark };
                // The eraser shouldn't bring it back.
                *under = under.map(|c| if c == from { to } else { c });
            }
        }
        self.version += !change.is_empty() as u64;
        self.edits += !change.is_empty() as u64;
        change
    }

    /// Takes the last color off, down to what it is made of.
    fn erase(&mut self, list: Vec<u32>) -> Change {
        let shown = Arc::make_mut(&mut self.shown);
        let mut change = Vec::new();
        for t in list {
            let (old, under) = (shown[t as usize], &mut self.under[t as usize]);
            if self.guard & bit(old) != 0 || !self.erased.1.insert(t) {
                continue;
            }
            // The same color twice looks as if nothing happened.
            let Some(n) = under.iter().position(|c| *c != old) else { continue };
            change.push((t, old, *under));
            shown[t as usize] = under[n];
            let own = under[2];
            *under = [n + 1, n + 2, n + 3].map(|i| under.get(i).copied().unwrap_or(own));
        }
        self.version += !change.is_empty() as u64;
        self.edits += !change.is_empty() as u64;
        change
    }

    /// Colors to leave alone when showing what a fill would do.
    pub fn protect(&mut self, colors: u64) {
        if self.guard != colors {
            self.light(None);
            self.guard = colors;
        }
    }

    /// Puts back what a change replaced. `change` is then the way forth again.
    pub fn swap(&mut self, change: &mut Change) {
        self.light(None);
        let shown = Arc::make_mut(&mut self.shown);
        for (t, old, under) in change {
            std::mem::swap(&mut shown[*t as usize], old);
            std::mem::swap(&mut self.under[*t as usize], under);
        }
        self.version += 1;
        self.edits += 1;
    }

    /// The triangles within a distance along the surface. With `edges`, it is
    /// far to the other side of an edge.
    fn reach(&mut self, start: usize, at: Vec3, radius: f32, edges: bool) -> Vec<u32> {
        let steep = |b: f32| (b - EDGE).max(0.0);
        let wall = if edges { radius * 5.0 } else { 0.0 };
        let mut open = BinaryHeap::new();
        let mut list = vec![start as u32];
        self.far[start] = 0.0;
        // Bits of numbers above zero are in the same order as the numbers.
        open.push(Reverse((0_u32, start as u32)));
        while let Some(Reverse((far, t))) = open.pop() {
            let (far, t) = (f32::from_bits(far), t as usize);
            if far > self.far[t] {
                continue;
            }
            for n in self.next[t].into_iter().filter(|&n| n != NONE).map(|n| n as usize) {
                // Up to the edge costs nothing extra, and down behind it a lot.
                let down = steep(self.bend[t]) - steep(self.bend[n]);
                let new = far + self.middle[t].distance(self.middle[n]) + down.max(0.0) * wall;
                // Round, though ways along the triangles are longer.
                if new < self.far[n]
                    && new < radius * 1.5
                    && self.middle[n].distance_squared(at) < radius * radius
                {
                    if self.far[n] == f32::INFINITY {
                        list.push(n as u32);
                    }
                    self.far[n] = new;
                    open.push(Reverse((new.to_bits(), n as u32)));
                }
            }
        }
        list.iter().for_each(|&t| self.far[t as usize] = f32::INFINITY);
        list
    }

    /// Lights up what a fill at this triangle would paint, as far as its
    /// spread goes and maybe only within its color. Returns whether that is
    /// something else than before.
    pub fn light(&mut self, at: Option<(usize, f64, bool)>) -> bool {
        let area = at.map_or(NONE, |(tri, spread, _)| self.areas.at(tri, spread));
        let within = at.is_some_and(|a| a.2);
        // Within one color, another place in the area may be another patch.
        let same = match at {
            Some((tri, ..)) if within => self.lit.contains(&(tri as u32)),
            Some(_) => true,
            None => self.lit.is_empty(),
        };
        if same && self.lit_for == (area, within) {
            return false;
        }
        self.lit_for = (area, within);
        let new = at.map_or(vec![], |(tri, ..)| self.poured(&self.areas, area, tri, within));
        let shown = Arc::make_mut(&mut self.shown);
        self.lit.iter().for_each(|&t| shown[t as usize] &= !LIT);
        for &t in &new {
            let mark = &mut shown[t as usize];
            *mark |= if self.guard & bit(*mark) == 0 { LIT } else { 0 };
        }
        self.lit = new;
        self.version += 1;
        true
    }

    fn clean(&mut self) -> Change {
        let before = self.shown.clone();
        let mut colors = self.shown.to_vec();
        self.drop_specks(&mut colors);
        self.even_out(&mut colors);
        self.drop_specks(&mut colors);
        let guard = self.guard;
        let differs = |t: &u32| {
            let (new, old) = (colors[*t as usize], before[*t as usize]);
            new != old && guard & bit(new) == 0
        };
        let list: Vec<u32> = (0..colors.len() as u32).filter(differs).collect();
        drop(before);
        let new: Vec<u8> = list.iter().map(|&t| colors[t as usize]).collect();
        self.set(list, |i| new[i])
    }

    /// Gives patches too small to print the color around them.
    fn drop_specks(&self, colors: &mut [u8]) {
        let least = (self.size * 0.008).powi(2).clamp(0.5, 4.0) as f32;
        let mut seen = vec![false; colors.len()];
        for start in 0..colors.len() {
            if seen[start] {
                continue;
            }
            seen[start] = true;
            let own = colors[start];
            let (mut list, mut at, mut area) = (vec![start as u32], 0, 0.0);
            let mut around: Vec<(u8, f32)> = Vec::new();
            while at < list.len() {
                let t = list[at] as usize;
                at += 1;
                area += self.area[t];
                for k in 0..3 {
                    let n = self.next[t][k];
                    if n == NONE {
                        continue;
                    }
                    let color = colors[n as usize];
                    if color != own {
                        // Large patches stay, so what is next to them is no matter.
                        if area < least {
                            let long = self.long(t, k);
                            match around.iter_mut().find(|c| c.0 == color) {
                                Some(c) => c.1 += long,
                                None => around.push((color, long)),
                            }
                        }
                    } else if !seen[n as usize] {
                        seen[n as usize] = true;
                        list.push(n);
                    }
                }
            }
            let most = around.iter().max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((color, _)) = most.filter(|_| area < least) {
                list.iter().for_each(|&t| colors[t as usize] = *color);
            }
        }
    }

    /// Makes borders smooth where the shape has no edge that holds them.
    fn even_out(&self, colors: &mut [u8]) {
        let wide = (self.size * 0.006).clamp(0.4, 1.5) as f32;
        let mut place = vec![NONE; colors.len()];
        let all = 0..colors.len() as u32;
        let (band, new) = self.evened(colors, all, (wide, EDGE * 1.5), &mut place, |_| true);
        band.iter().zip(new).for_each(|(&t, c)| colors[t as usize] = c);
    }

    /// Evens out the borders within a list of triangles.
    fn smooth(&mut self, list: Vec<u32>, radius: f32) -> Change {
        let wide = (radius * 0.5).clamp(0.3, 2.5);
        let mut place = std::mem::take(&mut self.place);
        let inside: HashSet<u32> = list.iter().copied().collect();
        let within = |t: u32| inside.contains(&t);
        let shown = self.shown.clone();
        // Only a sharp crease holds a border where it is, not the grain of cloth.
        let (band, new) = self.evened(&shown, list.into_iter(), (wide, EDGE * 6.0), &mut place, within);
        band.iter().for_each(|&t| place[t as usize] = NONE);
        self.place = place;
        // A color that is to stay as it is doesn't grow either.
        let free = |i: &usize| self.guard & bit(new[*i]) == 0;
        let list: Vec<usize> = (0..band.len()).filter(free).collect();
        drop(shown);
        self.set(list.iter().map(|&i| band[i]).collect(), |i| new[list[i]])
    }

    /// The triangles of a list that are near a border, and the colors that make
    /// it smooth. `place` is all `NONE`, and then tells where they are in there.
    fn evened(
        &self,
        colors: &[u8],
        list: impl Iterator<Item = u32>,
        (wide, hold): (f32, f32),
        place: &mut [u32],
        within: impl Fn(u32) -> bool,
    ) -> (Vec<u32>, Vec<u8>) {
        // Only what is near a border can change.
        let mut band: Vec<u32> = Vec::new();
        let mut far: Vec<f32> = Vec::new();
        for t in list {
            let own = colors[t as usize];
            let differs = |n: &u32| *n != NONE && colors[*n as usize] != own;
            if self.next[t as usize].iter().any(differs) {
                place[t as usize] = band.len() as u32;
                band.push(t);
                far.push(0.0);
            }
        }
        let mut at = 0;
        while at < band.len() {
            let t = band[at] as usize;
            for n in self.next[t].into_iter().filter(|&n| n != NONE) {
                let new = far[at] + self.middle[t].distance(self.middle[n as usize]);
                if place[n as usize] == NONE && new < wide * 2.0 && within(n) {
                    place[n as usize] = band.len() as u32;
                    band.push(n);
                    far.push(new);
                }
            }
            at += 1;
        }
        if band.is_empty() {
            return (band, vec![]);
        }
        let place = &*place;
        // Each color spreads like heat, but hardly across an edge.
        let links = each(band.len(), |i| {
            let t = band[i] as usize;
            [0, 1, 2].map(|k| {
                let n = self.next[t][k];
                if n == NONE {
                    return (NONE, 0.0);
                }
                let apart = self.middle[t].distance(self.middle[n as usize]).max(1e-3);
                let b = self.bend[t].max(self.bend[n as usize]) / hold;
                (n, self.long(t, k) / apart / (1.0 + b * b * b))
            })
        });
        let mean = band.iter().map(|&t| self.area[t as usize]).sum::<f32>() / band.len() as f32;
        // Under a brush it has to keep up with the hand.
        let most = if band.len() < colors.len() / 50 { 4_000_000 / band.len() } else { 120 };
        let rounds = ((wide * wide / mean) as usize).clamp(8, most.clamp(30, 300));
        let mut used: Vec<u8> = band.iter().map(|&t| colors[t as usize]).collect();
        used.sort_unstable();
        used.dedup();
        let mut best = vec![(0.0_f32, 0_u8); band.len()];
        for color in used {
            let own = |t: u32| (colors[t as usize] == color) as u8 as f32;
            let mut heat: Vec<f32> = band.iter().map(|&t| own(t)).collect();
            for _ in 0..rounds {
                heat = each(band.len(), |i| {
                    let (mut sum, mut all) = (heat[i], 1.0);
                    for (n, link) in links[i].iter().filter(|l| l.0 != NONE) {
                        let p = place[*n as usize];
                        let h = if p == NONE { own(*n) } else { heat[p as usize] };
                        (sum, all) = (sum + h * link, all + link);
                    }
                    sum / all
                });
            }
            for (b, h) in best.iter_mut().zip(heat) {
                if h > b.0 {
                    *b = (h, color);
                }
            }
        }
        (band, best.into_iter().map(|b| b.1).collect())
    }

    // ------------------------------------------------------------ results

    /// What it takes to make painted solids, for another thread.
    pub fn job(&self) -> PaintJob {
        PaintJob { mesh: self.mesh.clone(), parts: self.parts.clone(), shown: self.shown.clone() }
    }

    pub fn mesh(&self) -> &Mesh {
        &self.mesh
    }

    /// The color of each triangle, plus `LIT`, and which version of it this is.
    pub fn shown(&self) -> (u64, Arc<Vec<u8>>) {
        (self.version, self.shown.clone())
    }

    /// Areas and their triangles at a spread, the largest first.
    pub fn split(&self, spread: f64) -> Vec<Vec<u32>> {
        let mut tops: Vec<u32> = Vec::new();
        let mut t = 0;
        let areas = &self.areas;
        while t < areas.members.len() {
            let top = areas.at(areas.members[t] as usize, spread);
            tops.push(top);
            t = areas.list[top as usize].to as usize;
        }
        let mut out: Vec<Vec<u32>> = tops.iter().map(|&a| areas.members(a).to_vec()).collect();
        let size = |l: &Vec<u32>| l.iter().map(|&t| self.area[t as usize]).sum::<f32>();
        out.sort_by_cached_key(|l| Reverse(size(l).to_bits()));
        out
    }

    /// How much of the surface each color has, and which version of it this is.
    pub fn shares(&self) -> (u64, [f64; 256]) {
        let mut sums = [0.0; 256];
        self.shown.iter().zip(&self.area).for_each(|(c, a)| sums[(c & !LIT) as usize] += *a as f64);
        let all = sums.iter().sum::<f64>().max(1e-9);
        (self.edits, sums.map(|s| s / all))
    }

    pub fn edits(&self) -> u64 {
        self.edits
    }

    /// How much of the surface has a color.
    pub fn share(&self, color: u8) -> f64 {
        let sum = |all: bool| {
            let on = |t: &usize| all || self.color(*t) == color;
            (0..self.area.len()).filter(on).map(|t| self.area[t] as f64).sum::<f64>()
        };
        sum(false) / sum(true).max(1e-9)
    }
}

/// Makes the painted solids, which takes a while.
#[derive(Clone)]
pub struct PaintJob {
    mesh: Arc<Mesh>,
    parts: Vec<Place>,
    shown: Arc<Vec<u8>>,
}

impl PaintJob {
    /// In the order the canvas got them.
    pub fn solids(&self) -> Vec<Manifold> {
        let Self { mesh, parts, shown } = self;
        crate::around::side_by_side(parts, |(tris, verts, filament)| {
            // What has the color of the whole stays plain, so that the file is
            // small and another filament for the piece changes it.
            let color = |c: &u8| if c & !LIT == *filament { 0 } else { c & !LIT };
        let own = |t: &[u32; 3]| t.map(|i| i - verts.start as u32);
        let part = Mesh {
            verts: mesh.verts[verts.clone()].to_vec(),
            tris: mesh.tris[tris.clone()].iter().map(own).collect(),
            paint: shown[tris.clone()].iter().map(color).collect(),
        };
        let gl = part.to_gl();
        drop(part);
        Manifold::from_mesh_gl64(&gl)
        })
    }
}

/// How sharply the surface bends at each triangle, looking at what is within
/// about some scales of it, the smallest first. Each comes with how often the
/// result is evened out. A right-angled fold comes to about 1. Folds count for
/// more than ridges, as things lie on each other in a fold.
fn bends<const N: usize>(
    next: &[[u32; 3]],
    middle: &[Vec3],
    push: &[Vec3],
    area: &[f32],
    scales: [(f32, usize); N],
) -> [Vec<f32>; N] {
    let count = next.len();
    let around = |t: usize| next[t].into_iter().filter(|&n| n != NONE).map(|n| n as usize);
    let mean = area.iter().map(|&a| a as f64).sum::<f64>() / count.max(1) as f64;
    // Each round spreads by about the size of a triangle.
    let rounds = |scale: f32| ((scale * scale) as f64 / mean.max(1e-9) * 0.75) as usize;
    let mut out = push.to_vec();
    let mut done = 0;
    scales.map(|(scale, even)| {
        let rounds = rounds(scale).clamp(2, 90);
        for _ in done..rounds {
            out = each(count, |t| {
                let sum: Vec3 = around(t).map(|n| out[n]).sum::<Vec3>() + out[t];
                sum / (1 + around(t).count()) as f32
            });
        }
        done = rounds;
        let facing = each(count, |t| out[t].normalize_or_zero());
        let mut bend = each(count, |t| {
            let (mut fold, mut ridge) = (0.0_f32, 0.0_f32);
            for n in around(t) {
                let way = middle[n] - middle[t];
                let turn = (facing[t] - facing[n]).dot(way) / way.length_squared().max(1e-6) * scale;
                fold = fold.max(turn);
                ridge = ridge.max(-turn);
            }
            (fold + 0.4 * ridge).min(2.0)
        });
        for _ in 0..even {
            bend = each(count, |t| {
                let sum = around(t).map(|n| bend[n]).sum::<f32>() + bend[t];
                sum / (1 + around(t).count()) as f32
            });
        }
        bend
    })
}
