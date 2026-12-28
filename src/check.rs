//! Will it print? Measures what decides that, before the slicer does.

use crate::cut::{BedFit, bed_fit};
use crate::mesh::Mesh;
use glam::{DMat3, DQuat, DVec3};
use std::collections::HashMap;

/// Cubic millimetres; a body smaller than this won't print.
const CRUMB: f64 = 1.0;
/// Repairs can leave invisible specks behind, which no slicer would notice.
const SPECK: f64 = 1e-6;
/// What is this close to the bed gets pressed onto it by the first layer.
pub(crate) const FIRST_LAYER: f64 = 0.1;
/// A face needs support when it looks down more steeply than this. Just past 45
/// degrees, so that faces made to be printable don't count.
pub(crate) const STEEP: f64 = 0.7111;

pub struct Report {
    pub size: DVec3,
    pub fit: BedFit,
    /// The surface has no holes or loose edges.
    pub closed: bool,
    /// Separate bodies, crumbs included. Hollows and invisible specks don't count.
    pub bodies: usize,
    /// Bodies too small to print.
    pub crumbs: usize,
    /// Square millimetres that touch the bed.
    pub contact: f64,
    /// Square millimetres of overhang that need support.
    pub support: f64,
    /// The triangles that need support.
    pub support_tris: Vec<u32>,
    /// Square millimetres of surface where the wall is thinner than two lines
    /// from the nozzle. An estimate from samples.
    pub thin: f64,
}

/// As the mesh stands, once turned by `rotation`.
pub fn inspect(mesh: &Mesh, rotation: DQuat, bed: DVec3, nozzle: f64) -> Report {
    std::thread::scope(|s| {
        let shells = s.spawn(|| shells(mesh));
        let thin = s.spawn(|| thin(mesh, nozzle * 2.0));
        let stands = stand(mesh, rotation);
        let (closed, bodies, crumbs) = shells.join().unwrap();
        Report {
            size: stands.size,
            fit: bed_fit(stands.size, bed),
            closed,
            bodies,
            crumbs,
            contact: stands.contact,
            support: stands.support,
            support_tris: stands.support_tris,
            thin: thin.join().unwrap(),
        }
    })
}

/// The part of a report that depends on the way up.
pub(crate) struct Stand {
    pub size: DVec3,
    pub contact: f64,
    pub support: f64,
    pub support_tris: Vec<u32>,
}

pub(crate) fn stand(mesh: &Mesh, rotation: DQuat) -> Stand {
    let m = DMat3::from_quat(rotation);
    let verts = mesh.verts.iter().map(|v| m * *v).collect();
    let turned = Mesh { verts, tris: mesh.tris.clone(), ..Default::default() };
    let (lo, hi) = turned.bounds();
    let mut out = Stand { size: hi - lo, contact: 0.0, support: 0.0, support_tris: vec![] };
    for i in 0..turned.tris.len() {
        let (touching, hanging) = underside(&turned, i, lo.z);
        out.contact += touching;
        if hanging > 0.0 {
            out.support += hanging;
            out.support_tris.push(i as u32);
        }
    }
    out
}

/// How much of a triangle touches a bed at `floor`, and how much of it needs
/// support, in square millimetres.
fn underside(mesh: &Mesh, tri: usize, floor: f64) -> (f64, f64) {
    let [a, b, c] = mesh.tris[tri].map(|i| mesh.verts[i as usize]);
    let cross = (b - a).cross(c - a) / 2.0;
    if cross.z >= 0.0 {
        return (0.0, 0.0);
    }
    let area = cross.length();
    let on = share_below([a.z, b.z, c.z], floor + FIRST_LAYER);
    let hangs = cross.z < -STEEP * area && on < 1.0;
    (-cross.z * on, if hangs { area * (1.0 - on) } else { 0.0 })
}

/// The share of a triangle's area that is below `level`, from its corners'
/// heights.
pub(crate) fn share_below(mut z: [f64; 3], level: f64) -> f64 {
    z.sort_by(f64::total_cmp);
    let [lo, mid, hi] = z;
    if hi <= level {
        1.0
    } else if lo >= level {
        0.0
    } else if mid >= level {
        (level - lo).powi(2) / ((mid - lo) * (hi - lo))
    } else {
        1.0 - (hi - level).powi(2) / ((hi - lo) * (hi - mid))
    }
}

/// Whether the surface is closed, the number of bodies, and how many of those
/// are crumbs.
fn shells(mesh: &Mesh) -> (bool, usize, usize) {
    let found = shells_of(&mesh.verts, &mesh.tris);
    if found.0 || mesh.tris.is_empty() {
        return found;
    }
    // STL files don't say which corners are shared, so go by position.
    let mut seen: HashMap<[u64; 3], u32> = HashMap::with_capacity(mesh.verts.len());
    let index: Vec<u32> = mesh
        .verts
        .iter()
        .enumerate()
        // `+ 0.0` makes -0.0 and 0.0 the same key.
        .map(|(i, v)| *seen.entry(v.to_array().map(|c| (c + 0.0).to_bits())).or_insert(i as u32))
        .collect();
    let tris: Vec<[u32; 3]> = mesh
        .tris
        .iter()
        .map(|t| t.map(|i| index[i as usize]))
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0])
        .collect();
    shells_of(&mesh.verts, &tris)
}

fn shells_of(verts: &[DVec3], tris: &[[u32; 3]]) -> (bool, usize, usize) {
    // Every edge is listed under its lower corner, which is much faster than a
    // hash map.
    let mut starts = vec![0u32; verts.len() + 1];
    let edges = |t: &[u32; 3]| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])];
    for (a, b) in tris.iter().flat_map(edges) {
        starts[a.min(b) as usize + 1] += 1;
    }
    for i in 1..starts.len() {
        starts[i] += starts[i - 1];
    }
    let mut next = starts.clone();
    // The other corner, the triangle, and whether it goes up.
    let mut list = vec![(0u32, 0u32, false); tris.len() * 3];
    for (i, t) in tris.iter().enumerate() {
        for (a, b) in edges(t) {
            let slot = &mut next[a.min(b) as usize];
            list[*slot as usize] = (a.max(b), i as u32, a < b);
            *slot += 1;
        }
    }
    let mut group: Vec<u32> = (0..tris.len() as u32).collect();
    fn root(group: &mut [u32], mut i: u32) -> u32 {
        while group[i as usize] != i {
            group[i as usize] = group[group[i as usize] as usize];
            i = group[i as usize];
        }
        i
    }
    let mut closed = !tris.is_empty();
    let mut open = vec![false; tris.len()];
    for v in 0..verts.len() {
        let around = &mut list[starts[v] as usize..starts[v + 1] as usize];
        around.sort_unstable();
        for same in around.chunk_by(|a, b| a.0 == b.0) {
            let up = same.iter().filter(|e| e.2).count();
            if up * 2 != same.len() {
                closed = false;
                open[same[0].1 as usize] = true;
            }
            for pair in same.windows(2) {
                let (a, b) = (root(&mut group, pair[0].1), root(&mut group, pair[1].1));
                group[a.max(b) as usize] = a.min(b);
            }
        }
    }
    let mut volumes = vec![0.0; tris.len()];
    for (i, t) in tris.iter().enumerate() {
        let r = root(&mut group, i as u32) as usize;
        let base = verts[tris[r][0] as usize];
        let [a, b, c] = t.map(|i| verts[i as usize] - base);
        volumes[r] += a.dot(b.cross(c)) / 6.0;
        open[r] |= open[i];
    }
    let (mut bodies, mut crumbs) = (0, 0);
    for i in (0..tris.len()).filter(|&i| group[i] == i as u32) {
        // Hollows are inside out. For open surfaces that says nothing.
        let volume = if open[i] { volumes[i].abs() } else { volumes[i] };
        if volume > SPECK {
            bodies += 1;
            crumbs += (volume < CRUMB) as usize;
        }
    }
    (closed, bodies, crumbs)
}

/// The area of the surface that has another side closer than `limit`.
fn thin(mesh: &Mesh, limit: f64) -> f64 {
    const SAMPLES: usize = 40_000;
    let mut sums = Vec::with_capacity(mesh.tris.len());
    let mut total = 0.0;
    for i in 0..mesh.tris.len() {
        total += mesh.area(i);
        sums.push(total);
    }
    if !(total > 0.0 && total.is_finite() && limit > 0.0) {
        return 0.0;
    }
    let grid = Cells::new(mesh, limit);
    // Evenly spread over the area, so that large triangles get more samples.
    let each = total / SAMPLES as f64;
    let is_thin = |k: usize| {
        let i = sums.partition_point(|s| *s <= (k as f64 + 0.5) * each).min(sums.len() - 1);
        let [a, b, c] = mesh.tris[i].map(|i| mesh.verts[i as usize]);
        // A sequence that fills the triangle evenly.
        let (mut u, mut v) =
            ((k as f64 * 0.754877666246693).fract(), (k as f64 * 0.569840290998053).fract());
        if u + v > 1.0 {
            (u, v) = (1.0 - u, 1.0 - v);
        }
        let inward = -(b - a).cross(c - a).normalize_or_zero();
        grid.other_side(mesh, i, a + (b - a) * u + (c - a) * v, inward, limit)
    };
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    let count: usize = std::thread::scope(|s| {
        let is_thin = &is_thin;
        let jobs: Vec<_> = (0..workers)
            .map(|w| s.spawn(move || (w..SAMPLES).step_by(workers).filter(|&k| is_thin(k)).count()))
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap()).sum()
    });
    count as f64 * each
}

/// Triangles by the cells of a box around the mesh, in flat lists. Quicker to
/// build than one with a hash map.
struct Cells {
    lo: DVec3,
    size: f64,
    count: [usize; 3],
    starts: Vec<u32>,
    list: Vec<u32>,
}

impl Cells {
    fn new(mesh: &Mesh, least: f64) -> Self {
        const MOST: f64 = 4e6;
        let (lo, hi) = mesh.bounds();
        let span = hi - lo;
        let mut size = least.max(span.max_element() / 1000.0).max(1e-9);
        let count = |size: f64| (span / size).floor() + 1.0;
        while count(size).element_product() > MOST {
            size *= 1.2;
        }
        let count = count(size).to_array().map(|n| n as usize);
        let mut out = Self { lo, size, count, starts: vec![], list: vec![] };
        let mut starts = vec![0u32; count.iter().product::<usize>() + 1];
        let boxes = |i: usize| {
            let [a, b, c] = mesh.tris[i].map(|i| mesh.verts[i as usize]);
            (a.min(b).min(c), a.max(b).max(c))
        };
        for i in 0..mesh.tris.len() {
            let (lo, hi) = boxes(i);
            out.each(lo, hi, |cell| starts[cell + 1] += 1);
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut next = starts.clone();
        let mut list = vec![0; starts[starts.len() - 1] as usize];
        for i in 0..mesh.tris.len() {
            let (lo, hi) = boxes(i);
            out.each(lo, hi, |cell| {
                list[next[cell] as usize] = i as u32;
                next[cell] += 1;
            });
        }
        (out.starts, out.list) = (starts, list);
        out
    }

    fn each(&self, lo: DVec3, hi: DVec3, mut found: impl FnMut(usize)) {
        let at = |p: DVec3| {
            let c = ((p - self.lo) / self.size).to_array();
            [0, 1, 2].map(|k| (c[k].max(0.0) as usize).min(self.count[k] - 1))
        };
        let (a, b) = (at(lo), at(hi));
        for z in a[2]..=b[2] {
            for y in a[1]..=b[1] {
                for x in a[0]..=b[0] {
                    found((z * self.count[1] + y) * self.count[0] + x);
                }
            }
        }
    }

    /// Whether a straight line in from a point on triangle `own` comes out on
    /// a face that looks the other way within `limit`.
    fn other_side(&self, mesh: &Mesh, own: usize, from: DVec3, way: DVec3, limit: f64) -> bool {
        /// Two sides of a sharp edge aren't a wall: they lean apart by 45
        /// degrees or more.
        const FACING: f64 = 0.72;
        let mut best = (limit, false);
        let to = from + way * limit;
        self.each(from.min(to), from.max(to), |cell| {
            for &i in &self.list[self.starts[cell] as usize..self.starts[cell + 1] as usize] {
                let [a, b, c] = mesh.tris[i as usize].map(|i| mesh.verts[i as usize]);
                let (u, v) = (b - a, c - a);
                let p = way.cross(v);
                let det = u.dot(p);
                // Negative where the line leaves the solid.
                if det >= -1e-14 || i as usize == own {
                    continue;
                }
                let s = from - a;
                let x = s.dot(p) / det;
                let q = s.cross(u);
                let y = way.dot(q) / det;
                if x < 0.0 || y < 0.0 || x + y > 1.0 {
                    continue;
                }
                let far = v.dot(q) / det;
                if far > 1e-6 && far < best.0 {
                    best = (far, -det > FACING * u.cross(v).length());
                }
            }
        });
        best.1
    }
}
