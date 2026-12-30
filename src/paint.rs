//! Colors painted onto a surface in a slicer.
//!
//! Slicers store paint as text on each triangle: hexadecimal digits, read from
//! the last to the first, that say how the triangle is divided into smaller
//! ones and which filament each of those has.

use crate::mesh::{Lists, Mesh};
use crate::pick::Picker;
use crate::stop;
use crate::thin::thin;
use glam::DVec3;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error, OpType, WindingRule};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Highest filament number that paint can hold.
pub const MOST: u8 = 63;

#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    /// Filament number, or 0 for the part's own.
    Plain(u8),
    /// Divided at one, two or three sides, counted from `corner`.
    Split { corner: usize, children: Vec<Paint> },
}

impl Paint {
    /// `None` when the text is damaged.
    pub fn parse(text: &str) -> Option<Paint> {
        let mut digits = text.chars().rev().map(|c| c.to_digit(16));
        let paint = Self::read(&mut digits, 0)?;
        // Slicers may pad with zeros.
        digits.all(|d| d == Some(0)).then_some(paint)
    }

    fn read(digits: &mut impl Iterator<Item = Option<u32>>, depth: usize) -> Option<Paint> {
        if depth > 40 {
            return None;
        }
        let digit = digits.next()??;
        let sides = digit as usize & 3;
        if sides > 0 {
            let mut children = Vec::with_capacity(sides + 1);
            for _ in 0..=sides {
                children.push(Self::read(digits, depth + 1)?);
            }
            // They are written last to first.
            children.reverse();
            let corner = digit as usize >> 2;
            return (corner < 3).then_some(Paint::Split { corner, children });
        }
        let mut filament = digit >> 2;
        if filament == 3 {
            loop {
                let more = digits.next()??;
                filament += more;
                if more < 15 {
                    break;
                }
            }
        }
        (filament <= MOST as u32).then_some(Paint::Plain(filament as u8))
    }
}

/// The text for a triangle painted all over with one filament.
pub fn text(filament: u8) -> String {
    match filament {
        0 => String::new(),
        1 | 2 => format!("{:X}", filament * 4),
        _ => {
            let mut rest = filament - 3;
            let mut out = String::from("C");
            while rest >= 15 {
                out.insert(0, 'F');
                rest -= 15;
            }
            out.insert_str(0, &format!("{rest:X}"));
            out
        }
    }
}

/// Divides triangles where their paint does, so that each has one color, and
/// their neighbours where they share an edge, so that the surface stays closed.
pub fn divide(mesh: Mesh, paints: Vec<Paint>) -> Mesh {
    let mut d = Divider { verts: mesh.verts, middles: HashMap::new(), leaves: Vec::new() };
    for (t, paint) in mesh.tris.iter().zip(&paints) {
        d.split(*t, paint);
    }
    let mut out = Mesh::default();
    for (t, filament) in std::mem::take(&mut d.leaves) {
        d.close(t, filament, &mut out);
    }
    out.verts = d.verts;
    out
}

struct Divider {
    verts: Vec<DVec3>,
    /// The point halfway along each divided edge.
    middles: HashMap<(u32, u32), u32>,
    leaves: Vec<([u32; 3], u8)>,
}

impl Divider {
    fn middle(&mut self, a: u32, b: u32) -> u32 {
        *self.middles.entry((a.min(b), a.max(b))).or_insert_with(|| {
            self.verts.push((self.verts[a as usize] + self.verts[b as usize]) / 2.0);
            self.verts.len() as u32 - 1
        })
    }

    fn split(&mut self, t: [u32; 3], paint: &Paint) {
        let (corner, children) = match paint {
            Paint::Plain(filament) => return self.leaves.push((t, *filament)),
            Paint::Split { corner, children } => (*corner, children),
        };
        let [a, b, c] = [0, 1, 2].map(|k| t[(corner + k) % 3]);
        let parts = match children.len() {
            2 => {
                let m = self.middle(b, c);
                vec![[a, b, m], [m, c, a]]
            }
            3 => {
                let (m, n) = (self.middle(a, b), self.middle(c, a));
                vec![[a, m, n], [m, b, n], [b, c, n]]
            }
            _ => {
                let (m, n, o) = (self.middle(a, b), self.middle(b, c), self.middle(c, a));
                vec![[a, m, o], [m, b, n], [n, c, o], [m, n, o]]
            }
        };
        for (part, child) in parts.into_iter().zip(children) {
            self.split(part, child);
        }
    }

    /// Adds a triangle, divided wherever a neighbour divided its edges.
    fn close(&self, t: [u32; 3], filament: u8, out: &mut Mesh) {
        for k in 0..3 {
            let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            if let Some(&m) = self.middles.get(&(a.min(b), a.max(b))) {
                self.close([a, m, c], filament, out);
                self.close([m, b, c], filament, out);
                return;
            }
        }
        out.tris.push(t);
        out.paint.push(filament);
    }
}

/// One of the parts to split by color.
pub struct Colored {
    pub solid: Manifold,
    /// The filament of everything that isn't painted.
    pub own: u8,
}

/// Turns parts into one solid for each filament, largest first. Paint goes
/// `depth` into the model, or halfway where it is thinner than that.
pub fn split(parts: &[Colored], depth: f64) -> Vec<(u8, Manifold)> {
    split_meshes(parts.iter().map(|p| (Arc::new(Mesh::from_solid(&p.solid)), p.own)).collect(), depth)
}

/// Cuts through more triangles than this take several times the memory of the
/// model, so anything too fine to print is left out.
pub(crate) const LARGE: usize = 1_200_000;
/// How far off that may be. Printers can't do a tenth of a line's width.
const UNSEEN: f64 = 0.01;
/// What is below the paint needs no more triangles than this to follow it.
const ENOUGH: usize = 300_000;

/// With less detail, if there is too much. It has to make a good solid.
fn lighter(mesh: &Mesh, far: f64, most: usize) -> Option<Mesh> {
    if mesh.tris.len() <= most {
        return None;
    }
    let less = thin(mesh, far, most);
    let solid = solid_of(less.clone());
    (solid.status() == Error::NoError && !solid.is_empty()).then_some(less)
}

/// Does something with each item, side by side unless that takes too much
/// memory.
fn each<T: Send, R: Send>(items: Vec<T>, large: bool, job: impl Fn(T) -> R + Sync) -> Vec<R> {
    if large {
        let count = items.len() as f32;
        let one = |(i, item)| stop::within(i as f32 / count, (i + 1) as f32 / count, || job(item));
        return items.into_iter().enumerate().map(one).collect();
    }
    let place = stop::here();
    std::thread::scope(|s| {
        let (job, place) = (&job, &place);
        let jobs: Vec<_> =
            items.into_iter().map(|i| s.spawn(move || stop::at(place, || job(i)))).collect();
        let end = |j: std::thread::ScopedJoinHandle<R>| {
            j.join().unwrap_or_else(|e| std::panic::resume_unwind(e))
        };
        jobs.into_iter().map(end).collect()
    })
}

/// The same for the meshes of solids and the filaments of what isn't painted.
pub fn split_meshes(parts: Vec<(Arc<Mesh>, u8)>, depth: f64) -> Vec<(u8, Manifold)> {
    let large = parts.iter().map(|p| p.0.tris.len()).sum::<usize>() > LARGE;
    let mut found: Vec<(u8, Vec<Manifold>)> = Vec::new();
    // Parts don't affect each other, so they are worked out side by side.
    let split = stop::within(0.0, 0.9, || {
        each(parts, large, |(mesh, own)| split_part(mesh, own, depth))
    });
    for (filament, solid) in split.into_iter().flatten().filter(|(_, s)| !s.is_empty()) {
        match found.iter_mut().find(|(f, _)| *f == filament) {
            Some((_, list)) => list.push(solid),
            None => found.push((filament, vec![solid])),
        }
    }
    let finish = |(f, mut list): (u8, Vec<Manifold>)| {
        stop::check(0.0);
        let whole = if list.len() == 1 { list.remove(0) } else { Manifold::batch_boolean(&list, OpType::Add) };
        drop(list);
        (f, tidy(whole))
    };
    let mut out = stop::within(0.9, 1.0, || each(found, large, finish));
    out.sort_by(|a, b| b.1.volume().total_cmp(&a.1.volume()));
    out.retain(|(_, s)| !s.is_empty());
    out
}

/// Square millimetres; smaller spots of paint take the color around them.
const SPECK: f64 = 1.0;

/// Cubic millimetres; anything smaller won't print.
const CRUMB: f64 = 0.5;

/// Drops crumbs, and paint that a piece of a single color doesn't need.
fn tidy(solid: Manifold) -> Manifold {
    let mut mesh = Mesh::from_solid(&solid);
    drop(solid);
    mesh.paint.clear();
    // Splitting leaves many tiny faces that add nothing but size. Removing
    // them can pinch off new crumbs.
    sifted(solid_of(sift(&mesh).0).simplify(0.002)).0
}

/// A solid without its crumbs, and those that are bodies.
fn sifted(solid: Manifold) -> (Manifold, Manifold) {
    let mesh = Mesh::from_solid(&solid);
    let (big, crumbs) = sift(&mesh);
    // Making a solid takes longer than looking at it.
    let whole = big.tris.len() == mesh.tris.len();
    (if whole { solid } else { solid_of(big) }, solid_of(crumbs))
}

/// Splits off all closed surfaces, bodies and hollows alike, that enclose less
/// than a crumb. Returns what is left, then the bodies among the crumbs.
pub(crate) fn sift(mesh: &Mesh) -> (Mesh, Mesh) {
    let mut group = vec![usize::MAX; mesh.tris.len()];
    let mut volumes: Vec<f64> = Vec::new();
    let next = mesh.neighbours();
    for start in 0..mesh.tris.len() {
        if group[start] != usize::MAX {
            continue;
        }
        let id = volumes.len();
        group[start] = id;
        let base = mesh.verts[mesh.tris[start][0] as usize];
        let (mut stack, mut volume) = (vec![start], 0.0);
        while let Some(t) = stack.pop() {
            let [a, b, c] = mesh.tris[t].map(|i| mesh.verts[i as usize] - base);
            volume += a.dot(b.cross(c)) / 6.0;
            for &n in next[t].iter().filter(|&&n| n != usize::MAX) {
                if group[n] == usize::MAX {
                    group[n] = id;
                    stack.push(n);
                }
            }
        }
        volumes.push(volume);
    }
    let (mut big, mut crumbs) = (Mesh::default(), Mesh::default());
    let mut index = vec![u32::MAX; mesh.verts.len()];
    for (i, t) in mesh.tris.iter().enumerate() {
        let volume = volumes[group[i]];
        let to = if volume.abs() > CRUMB {
            &mut big
        } else if volume > 0.01 {
            &mut crumbs
        } else {
            continue;
        };
        to.tris.push(t.map(|v| {
            // Separate surfaces never share corners.
            let slot = &mut index[v as usize];
            if *slot == u32::MAX {
                *slot = to.verts.len() as u32;
                to.verts.push(mesh.verts[v as usize]);
            }
            *slot
        }));
        to.paint.extend(mesh.paint.get(i));
    }
    (big, crumbs)
}

pub(crate) fn solid_of(mesh: Mesh) -> Manifold {
    if mesh.tris.is_empty() { Manifold::empty() } else { Manifold::from_mesh_gl64(&mesh.to_gl()) }
}

fn split_part(whole: Arc<Mesh>, own: u8, depth: f64) -> Vec<(u8, Manifold)> {
    /// Starting just outside keeps the two surfaces from coinciding.
    const ABOVE: f64 = 0.02;
    /// How closely the paint is followed on models with much detail.
    const FINE: f64 = 0.02;
    let whole = lighter(&whole, UNSEEN, LARGE).map_or(whole, Arc::new);
    // The layers below the paint need points often enough to follow its shape.
    let (lo, hi) = whole.bounds();
    let long = depth.max((hi - lo).max_element() / 150.0);
    let less = if whole.tris.len() > ENOUGH * 2 { lighter(&whole, FINE, ENOUGH) } else { None };
    let above = if less.is_some() { ABOVE + FINE * 3.0 } else { ABOVE };
    let less = less.unwrap_or_else(|| Mesh::clone(&whole));
    let mut mesh = Mesh::from_solid(&solid_of(less).refine_to_length(long));
    mesh.paint.iter_mut().filter(|p| **p == 0).for_each(|p| *p = own);
    mesh.paint.resize(mesh.tris.len(), own);
    clean(&mut mesh, SPECK);
    let mut areas: Vec<(u8, f64)> = Vec::new();
    for (i, &p) in mesh.paint.iter().enumerate() {
        match areas.iter_mut().find(|(f, _)| *f == p) {
            Some((_, area)) => *area += mesh.area(i),
            None => areas.push((p, mesh.area(i))),
        }
    }
    // The color that covers most is what the part is made of. Small areas
    // would lose to large ones, so they are taken from it first.
    areas.sort_by(|a, b| a.1.total_cmp(&b.1));
    let Some((bulk, _)) = areas.pop() else { return vec![] };
    let whole = move || solid_of(Arc::unwrap_or_clone(whole));
    if areas.is_empty() {
        return vec![(bulk, whole())];
    }
    let normals = smooth_normals(&mesh);
    let depths = depths(&mesh, &normals, |p| p != bulk, depth);
    stop::check(0.12);
    let (made, count) = (AtomicUsize::new(0), areas.len() as f32);
    let layers = each(areas, false, |(f, _)| {
        let layer = under(&mesh, &normals, &depths, above, |p| p == f);
        let made = made.fetch_add(1, Ordering::Relaxed) + 1;
        stop::check(0.12 + 0.38 * made as f32 / count);
        (f, layer)
    });
    drop((mesh, normals, depths));
    let mut rest = whole();
    let mut out = Vec::new();
    for (i, (filament, layer)) in layers.into_iter().enumerate() {
        stop::check(0.55 + 0.45 * i as f32 / count);
        let layer = sifted(stop::boolean(&rest, &layer, OpType::Intersect)).0;
        if layer.is_empty() {
            continue;
        }
        let (left, bits) = sifted(stop::boolean(&rest, &layer, OpType::Subtract));
        if left.is_empty() {
            continue;
        }
        rest = left;
        // Bits that this cuts off go with the color that cut them off.
        out.push((filament, if bits.is_empty() { layer } else { layer.union(&bits) }));
    }
    out.push((bulk, rest));
    out
}

/// Gives specks of paint the color of what surrounds them.
pub(crate) fn clean(mesh: &mut Mesh, speck: f64) {
    let next = mesh.neighbours();
    let mut patch = vec![usize::MAX; mesh.tris.len()];
    let mut areas = Vec::new();
    let mut members: Vec<Vec<usize>> = Vec::new();
    for start in 0..mesh.tris.len() {
        if patch[start] != usize::MAX {
            continue;
        }
        let id = areas.len();
        patch[start] = id;
        let (mut stack, mut list, mut area) = (vec![start], vec![], 0.0);
        while let Some(t) = stack.pop() {
            area += mesh.area(t);
            list.push(t);
            for &n in &next[t] {
                if n != usize::MAX && patch[n] == usize::MAX && mesh.paint[n] == mesh.paint[t] {
                    patch[n] = id;
                    stack.push(n);
                }
            }
        }
        areas.push(area);
        members.push(list);
    }
    let mut order: Vec<usize> = (0..areas.len()).filter(|&i| areas[i] < speck).collect();
    order.sort_by(|&a, &b| areas[a].total_cmp(&areas[b]));
    for id in order {
        // The color it shares the longest border with.
        let mut borders: Vec<(u8, f64)> = Vec::new();
        for &t in &members[id] {
            for k in 0..3 {
                let n = next[t][k];
                if n == usize::MAX || patch[n] == id {
                    continue;
                }
                let [a, b] = [mesh.tris[t][k], mesh.tris[t][(k + 1) % 3]];
                let length = mesh.verts[a as usize].distance(mesh.verts[b as usize]);
                match borders.iter_mut().find(|(f, _)| *f == mesh.paint[n]) {
                    Some((_, sum)) => *sum += length,
                    None => borders.push((mesh.paint[n], length)),
                }
            }
        }
        if let Some((filament, _)) = borders.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)) {
            members[id].iter().for_each(|&t| mesh.paint[t] = filament);
        }
    }
}

/// The corners each corner is joined to.
pub(crate) fn joined(mesh: &Mesh) -> Lists<u32> {
    let sides = mesh.tris.iter().flat_map(|t| [0, 1, 2].map(|k| (t[k], t[(k + 1) % 3])));
    Lists::new(mesh.verts.len(), sides)
}

/// The way out of the surface at each corner, smoothed so that neighbours
/// don't cross on their way down.
pub(crate) fn smooth_normals(mesh: &Mesh) -> Vec<DVec3> {
    let mut normals = vec![DVec3::ZERO; mesh.verts.len()];
    for t in &mesh.tris {
        let [a, b, c] = t.map(|i| mesh.verts[i as usize]);
        t.iter().for_each(|&i| normals[i as usize] += (b - a).cross(c - a));
    }
    normals.iter_mut().for_each(|v| *v = v.normalize_or_zero());
    let joined = joined(mesh);
    for _ in 0..6 {
        normals = (0..normals.len())
            .map(|i| {
                let near = joined.of(i);
                let sum: DVec3 = near.iter().map(|&j| normals[j as usize]).sum();
                (normals[i] + sum / near.len().max(1) as f64).normalize_or(normals[i])
            })
            .collect();
    }
    normals
}

/// How far paint goes in below each corner: `depth`, or halfway through where
/// it is thinner than that.
fn depths(mesh: &Mesh, normals: &[DVec3], wanted: impl Fn(u8) -> bool, depth: f64) -> Vec<f64> {
    let picker = Picker::new(mesh);
    let mut facing = vec![DVec3::ZERO; mesh.verts.len()];
    for (t, _) in mesh.tris.iter().zip(&mesh.paint).filter(|(_, p)| wanted(**p)) {
        let [a, b, c] = t.map(|i| mesh.verts[i as usize]);
        t.iter().for_each(|&i| facing[i as usize] += (b - a).cross(c - a));
    }
    let mut most = vec![depth; mesh.verts.len()];
    for i in (0..most.len()).filter(|&i| facing[i] != DVec3::ZERO) {
        // At an edge the way down leans over, so it takes longer to get there.
        let lean = facing[i].normalize().dot(normals[i]).clamp(0.5, 1.0);
        let from = mesh.verts[i] - normals[i] * 1e-3;
        let limit = depth * 2.0 / lean;
        let far = picker.way_out(from, -normals[i], limit).unwrap_or(limit);
        most[i] = (far / 2.0).max(0.05);
    }
    let joined = joined(mesh);
    let mut depths = most.clone();
    for _ in 0..4 {
        depths = (0..depths.len())
            .map(|i| {
                let near = joined.of(i);
                let sum: f64 = near.iter().map(|&j| depths[j as usize]).sum();
                ((depths[i] + sum) / (near.len() + 1) as f64).min(most[i])
            })
            .collect();
    }
    depths
}

/// The space below the faces whose paint is `chosen`.
fn under(
    mesh: &Mesh,
    normals: &[DVec3],
    depths: &[f64],
    above: f64,
    chosen: impl Fn(u8) -> bool,
) -> Manifold {
    let picked = mesh.tris.iter().zip(&mesh.paint).filter(|(_, p)| chosen(**p));
    let faces: Vec<[u32; 3]> = picked.map(|(t, _)| *t).collect();
    if faces.is_empty() {
        return Manifold::empty();
    }
    let mut index = HashMap::new();
    let mut verts = Vec::new();
    for &i in faces.iter().flatten() {
        index.entry(i).or_insert_with(|| {
            let (at, normal) = (mesh.verts[i as usize], normals[i as usize]);
            verts.push(at + normal * above);
            verts.push(at - normal * depths[i as usize]);
            verts.len() as u32 - 2
        });
    }
    let edges = |t: &[u32; 3]| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])];
    let inner: HashSet<(u32, u32)> = faces.iter().flat_map(edges).collect();
    let mut tris = Vec::with_capacity(faces.len() * 2);
    for t in &faces {
        let [a, b, c] = t.map(|i| index[&i]);
        tris.push([a, b, c]);
        tris.push([a + 1, c + 1, b + 1]);
        for (a, b) in edges(t) {
            if !inner.contains(&(b, a)) {
                let (a, b) = (index[&a], index[&b]);
                tris.push([b, a, a + 1]);
                tris.push([b, a + 1, b + 1]);
            }
        }
    }
    let shell = Mesh { verts, tris, ..Default::default() };
    stop::rebuild_solid(&Manifold::from_mesh_gl64_robust(&shell.to_gl()), WindingRule::Positive)
}
