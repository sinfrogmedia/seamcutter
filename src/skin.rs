//! Turning the many colors of a picture into a few filaments.

use crate::files::Part;
use crate::painter::{Canvas, Op};
use crate::shot;
use glam::{DQuat, DVec3, Vec3};
use manifold_rust::manifold::Manifold;
use std::sync::Arc;

/// The most filaments to sort colors into.
pub const MOST: usize = 12;
/// Lightness counts for less than hue, as pictures come with shadows in them.
const LIGHT: f32 = 0.25;
/// Colors closer than this look much the same, shadows aside.
const ALIKE: f32 = 0.04;

/// A color as the eye tells them apart (Oklab).
fn seen(c: [u8; 3]) -> Vec3 {
    let [r, g, b] = c.map(|c| {
        let c = c as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    });
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    Vec3::new(
        (0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s) * LIGHT,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    )
}

/// Colors that are nearly the same.
struct Bin {
    seen: Vec3,
    color: Vec3,
    area: f32,
}

/// Which bin a color goes in.
fn slot(c: [u8; 3]) -> usize {
    c.iter().fold(0, |n, c| n << 6 | (*c >> 2) as usize)
}

/// Which filament each color of a model gets.
pub struct Sorted {
    /// By slot.
    of: Vec<u8>,
    /// How much of the surface each filament has.
    pub shares: Vec<f32>,
}

/// The colors of a model, which can be sorted into any filaments.
pub struct Skin {
    slots: Vec<usize>,
    bins: Vec<Bin>,
    /// Good colors for one filament, for two, and so on.
    ideas: Vec<Vec<[u8; 3]>>,
    good: usize,
    views: [View; 2],
}

/// The model from the front or the back.
struct View {
    /// For each pixel its color and how much light it gets.
    dots: Vec<Option<([u8; 3], f32)>>,
}

/// How large the pictures of a model are.
pub const VIEW: [usize; 2] = [200, 280];

impl Skin {
    /// Nothing, if the parts have no colors.
    pub fn new(parts: &[Part], skins: &[Vec<[u8; 3]>]) -> Option<Self> {
        // Millions of small numbers add up here.
        let mut bins: Vec<Option<(DVec3, f64)>> = Vec::new();
        bins.resize_with(1 << 18, || None);
        for (part, skin) in parts.iter().zip(skins) {
            for (t, c) in skin.iter().enumerate() {
                let bin = bins[slot(*c)].get_or_insert_default();
                let area = part.mesh.area(t);
                bin.0 += DVec3::from(c.map(f64::from)) * area;
                bin.1 += area;
            }
        }
        let (slots, bins): (Vec<usize>, Vec<Bin>) = bins
            .into_iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let (sum, area) = b.filter(|b| b.1 > 0.0)?;
                let color = (sum / area).as_vec3();
                let seen = seen(color.to_array().map(|c| c.round() as u8));
                Some((i, Bin { seen, color, area: area as f32 }))
            })
            .unzip();
        if bins.is_empty() {
            return None;
        }
        let all: f32 = bins.iter().map(|b| b.area).sum();
        let mut middles: Vec<Vec3> = Vec::new();
        let mut near = vec![0u8; bins.len()];
        let mut ideas: Vec<Vec<[u8; 3]>> = Vec::new();
        let mut good = None;
        while middles.len() < MOST {
            // One more, where the most is left that looks different. Small
            // things count too: eyes matter more than their size.
            let left = |i: usize| match middles.get(near[i] as usize) {
                Some(m) => m.distance_squared(bins[i].seen),
                None => 1.0,
            };
            let mut cells = std::collections::BTreeMap::<[i32; 3], (f32, Vec3, f32)>::new();
            for (i, b) in bins.iter().enumerate() {
                let cell = (b.seen / 0.06).floor().as_ivec3().to_array();
                let c = cells.entry(cell).or_default();
                *c = (c.0 + b.area, c.1 + b.seen * b.area, c.2 + left(i) * b.area);
            }
            let score = |c: &(f32, Vec3, f32)| c.2 / c.0 * (c.0 / all).sqrt();
            let next = cells.values().max_by(|a, b| score(a).total_cmp(&score(b))).unwrap();
            if !middles.is_empty() && score(next) < 1e-6 {
                break;
            }
            middles.push(next.1 / next.0);
            for _ in 0..24 {
                let mut sums = vec![(Vec3::ZERO, 0.0_f32); middles.len()];
                for (b, n) in bins.iter().zip(&mut near) {
                    let far = |m: &Vec3| m.distance_squared(b.seen);
                    let best = (0..middles.len()).min_by(|x, y| far(&middles[*x]).total_cmp(&far(&middles[*y])));
                    *n = best.unwrap() as u8;
                    // What lies far off, like the blur along a border, pulls less.
                    let pull = b.area / (1.0 + far(&middles[*n as usize]) / (ALIKE * ALIKE));
                    let sum = &mut sums[*n as usize];
                    *sum = (sum.0 + b.seen * pull, sum.1 + pull);
                }
                let mut moved = 0.0_f32;
                for (m, (sum, weight)) in middles.iter_mut().zip(sums) {
                    if weight > 0.0 {
                        moved = moved.max(m.distance(sum / weight));
                        *m = sum / weight;
                    }
                }
                if moved < 1e-4 {
                    break;
                }
            }
            let off: f32 = bins.iter().zip(&near).map(|(b, n)| b.seen.distance(middles[*n as usize]) * b.area).sum();
            ideas.push(idea(&bins, &near, &middles));
            if off / all < ALIKE * 0.6 {
                good.get_or_insert(ideas.len());
            }
        }
        let good = good.unwrap_or(ideas.len()).min(8);
        let views = [false, true].map(|back| view(parts, skins, back));
        Some(Self { slots, bins, ideas, good, views })
    }

    /// The most filaments that make a difference.
    pub fn most(&self) -> usize {
        self.ideas.len()
    }

    /// As many as it takes to look much like the picture.
    pub fn good(&self) -> usize {
        self.good
    }

    /// The best colors for so many filaments, those with the most surface first.
    pub fn idea(&self, count: usize) -> &[[u8; 3]] {
        &self.ideas[count.clamp(1, self.ideas.len()) - 1]
    }

    /// Gives every color the filament that is most like it.
    pub fn sort(&self, filaments: &[[u8; 3]]) -> Sorted {
        let list: Vec<Vec3> = filaments.iter().map(|c| seen(*c)).collect();
        let mut out = Sorted { of: vec![0; 1 << 18], shares: vec![0.0; list.len()] };
        let mut all = 0.0;
        for (slot, bin) in self.slots.iter().zip(&self.bins) {
            let far = |i: &usize| list[*i].distance_squared(bin.seen);
            let Some(best) = (0..list.len()).min_by(|a, b| far(a).total_cmp(&far(b))) else { break };
            out.of[*slot] = best as u8;
            out.shares[best] += bin.area;
            all += bin.area;
        }
        out.shares.iter_mut().for_each(|s| *s /= all);
        out
    }

    /// The color at a pixel of a picture, as the model came.
    pub fn at(&self, back: bool, x: usize, y: usize) -> Option<[u8; 3]> {
        let dot = self.views[back as usize].dots.get(y * VIEW[0] + x).filter(|_| x < VIEW[0])?;
        dot.map(|d| d.0)
    }

    /// What the model looks like, as red, green, blue and alpha: from the front
    /// or the back, as it came or with some filaments.
    pub fn picture(&self, back: bool, with: Option<(&[[u8; 3]], &Sorted)>) -> Vec<u8> {
        let dots = self.views[back as usize].dots.iter();
        dots.flat_map(|dot| {
            let Some((color, light)) = dot else { return [0; 4] };
            let color = with.map_or(*color, |(list, sorted)| list[sorted.of[slot(*color)] as usize]);
            let [r, g, b] = color.map(|c| (c as f32 * light) as u8);
            [r, g, b, 255]
        })
        .collect()
    }
}

/// Paints the parts with filaments that their colors were sorted into.
pub fn paint(parts: &mut [Part], skins: &[Vec<[u8; 3]>], sorted: &Sorted) {
    for (part, skin) in parts.iter_mut().zip(skins) {
        // The first filament is what parts are made of anyway.
        let filament = |n: u8| if n == 0 { 0 } else { n + 1 };
        part.mesh.paint = skin.iter().map(|c| filament(sorted.of[slot(*c)])).collect();
    }
}

/// The colors to use for what was found, by how much there is of it.
fn idea(bins: &[Bin], near: &[u8], middles: &[Vec3]) -> Vec<[u8; 3]> {
    let mut sums = vec![(Vec3::ZERO, 0.0_f32, 0.0_f32); middles.len()];
    for (b, n) in bins.iter().zip(near) {
        let sum = &mut sums[*n as usize];
        let off = b.seen.distance_squared(middles[*n as usize]) / (ALIKE * ALIKE);
        // A filament should look like the color in the light, not in the shade.
        let pull = b.area / (1.0 + off) * b.color.length_squared().max(1.0);
        *sum = (sum.0 + b.color * pull, sum.1 + pull, sum.2 + b.area);
    }
    sums.retain(|s| s.1 > 0.0);
    sums.sort_by(|a, b| b.2.total_cmp(&a.2));
    sums.iter().map(|s| (s.0 / s.1).to_array().map(|c| c.round() as u8)).collect()
}

/// Looks at the parts from the front, or from the back.
fn view(parts: &[Part], skins: &[Vec<[u8; 3]>], back: bool) -> View {
    let turn = DQuat::from_rotation_z(if back { std::f64::consts::PI } else { 0.0 });
    let list: Vec<_> = parts.iter().zip(skins).map(|(p, s)| (&p.mesh, |t: usize| s[t])).collect();
    View { dots: shot::draw(&list, VIEW, turn) }
}

/// Takes away the specks and frayed borders that a picture leaves.
pub fn tidy(solids: Vec<Arc<Manifold>>) -> Vec<Manifold> {
    let mut canvas = Canvas::of(solids.into_iter().map(|s| (s, 1)).collect());
    canvas.run(&Op::Clean);
    let job = canvas.job();
    drop(canvas);
    job.solids()
}
