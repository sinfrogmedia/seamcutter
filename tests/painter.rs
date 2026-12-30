//! Seam Painter: fills and brushes that keep to the edges of the shape.

use glam::DVec3;
use manifold_rust::manifold::Manifold;
use manifold_rust::linalg::Vec3;
use seamcutter::find::Mirror;
use seamcutter::mesh::Mesh;
use seamcutter::painter::{Canvas, MOST_SPREAD, Op, bit};
use std::sync::Arc;

/// A block with a knob on top of it.
fn block() -> Arc<Manifold> {
    let base = Manifold::cube(Vec3::new(60.0, 40.0, 20.0), true);
    let knob = Manifold::cube(Vec3::new(16.0, 16.0, 16.0), true).translate(Vec3::new(0.0, 0.0, 16.0));
    Arc::new(&base + &knob)
}

fn canvas() -> Canvas {
    Canvas::new(&[(block(), 1)])
}

fn at(c: &Canvas, x: f64, y: f64, z: f64) -> u8 {
    let p = DVec3::new(x, y, z);
    c.color(c.hit(p, DVec3::new(x, y, -100.0)).unwrap().0)
}

/// How long the borders between colors are.
fn borders(mesh: &Mesh, colors: &[u8]) -> f64 {
    borders_until(mesh, colors, f64::INFINITY)
}

/// The same, up to this far along x.
fn borders_until(mesh: &Mesh, colors: &[u8], end: f64) -> f64 {
    let next = mesh.neighbours();
    let mut sum = 0.0;
    for (t, tri) in mesh.tris.iter().enumerate() {
        for k in 0..3 {
            if next[t][k] != usize::MAX && colors[next[t][k]] != colors[t] {
                let [a, b] = [tri[k], tri[(k + 1) % 3]].map(|i| mesh.verts[i as usize]);
                sum += if a.x < end { a.distance(b) / 2.0 } else { 0.0 };
            }
        }
    }
    sum
}

#[test]
fn a_fill_stops_at_edges_and_can_be_undone() {
    let mut c = canvas();
    let before = c.shown().1.to_vec();
    let mut change = c.run(&Op::Fill { at: DVec3::new(0.0, 0.0, 24.0), spread: 0.5, color: 3, fine: true, within: false });
    assert_eq!(at(&c, 2.0, 3.0, 50.0), 3);
    assert_eq!(at(&c, 20.0, 0.0, 50.0), 1, "the block below stays as it was");
    // The top of the knob is 256 of 9824 square millimeters.
    let share = c.share(3);
    assert!((0.02..0.17).contains(&share), "{share}");
    let after = c.shown().1.to_vec();
    c.swap(&mut change);
    assert_eq!(*c.shown().1, before);
    c.swap(&mut change);
    assert_eq!(*c.shown().1, after);
}

#[test]
fn everything_is_one_area_at_the_largest_spread() {
    let mut c = Canvas::new(&[(Arc::new(Manifold::sphere(20.0, 64)), 1)]);
    c.run(&Op::Fill { at: DVec3::new(0.0, 0.0, 20.0), spread: 1.0, color: 2, fine: true, within: false });
    assert!(c.share(2) > 0.999);
}

#[test]
fn the_brush_stays_on_its_side_of_an_edge() {
    // Next to the knob, so that it would reach up its side.
    let touch = |edges| Op::Dab { at: DVec3::new(10.0, 0.0, 10.0), radius: 5.0, edges, color: 2 };
    let up_the_side = |c: &Canvas| {
        let from = DVec3::new(40.0, 0.0, 12.5);
        c.color(c.hit(from, DVec3::new(0.0, 0.0, 12.5)).unwrap().0)
    };
    let mut c = canvas();
    c.run(&touch(true));
    assert_eq!((at(&c, 11.0, 1.0, 50.0), up_the_side(&c)), (2, 1));
    let mut c = canvas();
    c.run(&touch(false));
    assert_eq!((at(&c, 11.0, 1.0, 50.0), up_the_side(&c)), (2, 2));
}

#[test]
fn cleaning_up_drops_specks_and_smooths_borders() {
    let mut c = canvas();
    // A ragged stripe on the flat top, and a speck beside it.
    for i in 0..40 {
        let (x, y) = (-28.0 + i as f64 * 0.4, 14.0 + (i % 2) as f64 * 0.9);
        c.run(&Op::Dab { at: DVec3::new(x, y, 10.0), radius: 1.6, edges: true, color: 2 });
    }
    c.run(&Op::Dab { at: DVec3::new(25.0, -15.0, 10.0), radius: 0.35, edges: true, color: 3 });
    assert!(c.share(3) > 0.0);
    let (long, share) = (borders(c.mesh(), &c.shown().1), c.share(2));
    c.run(&Op::Clean);
    assert_eq!(c.share(3), 0.0, "the speck is gone");
    let (now, left) = (borders(c.mesh(), &c.shown().1), c.share(2));
    assert!(now < long * 0.95, "{long} -> {now}");
    assert!((left / share - 1.0).abs() < 0.2, "{share} -> {left}");
}

#[test]
fn both_sides_can_be_painted() {
    let mirror = Mirror { axis: 0, at: 0.0 };
    let op = Op::Dab { at: DVec3::new(20.0, 5.0, 10.0), radius: 2.0, edges: true, color: 4 };
    let mut c = canvas();
    c.run(&op);
    c.run(&op.mirrored(&mirror));
    assert_eq!((at(&c, 20.0, 5.0, 50.0), at(&c, -20.0, 5.0, 50.0)), (4, 4));
}

#[test]
fn painted_solids_keep_their_shape_and_colors() {
    let other = Arc::new(Manifold::cube(Vec3::new(10.0, 10.0, 10.0), true).translate(Vec3::new(80.0, 0.0, 0.0)));
    let mut c = Canvas::new(&[(block(), 1), (other, 2)]);
    c.run(&Op::Fill { at: DVec3::new(0.0, 0.0, 24.0), spread: 0.5, color: 3, fine: true, within: false });
    // Pointing at something must not end up as paint.
    let tri = c.hit(DVec3::new(20.0, 0.0, 50.0), DVec3::new(20.0, 0.0, 0.0)).unwrap().0;
    c.light(Some((tri, 0.5, false)));
    let solids = c.job().solids();
    assert_eq!(solids.len(), 2);
    assert!((solids[0].volume() - (48000.0 + 16.0 * 16.0 * 14.0)).abs() < 0.1);
    assert!((solids[1].volume() - 1000.0).abs() < 0.01);
    let colors = |s: &Manifold| {
        let mut all = Mesh::from_solid(s).paint;
        all.sort_unstable();
        all.dedup();
        all
    };
    assert_eq!(colors(&solids[0]), [0, 3]);
    assert!(colors(&solids[1]).iter().all(|c| *c == 0));
}

fn dab(x: f64, y: f64, radius: f64, color: u8) -> Op {
    Op::Dab { at: DVec3::new(x, y, 10.0), radius, edges: true, color }
}

fn erase(x: f64, stroke: u32) -> Op {
    Op::Erase { at: DVec3::new(x, 14.0, 10.0), radius: 3.0, edges: true, stroke }
}

#[test]
fn the_eraser_brings_back_what_was_there() {
    let mut c = canvas();
    c.run(&dab(20.0, 14.0, 3.0, 2));
    c.run(&dab(20.0, 14.0, 3.0, 3));
    // Once more with the same color changes nothing.
    c.run(&dab(20.0, 14.0, 3.0, 3));
    let painted = c.shown().1.to_vec();
    let mut first = c.run(&erase(20.0, 1));
    assert_eq!(at(&c, 20.0, 14.0, 50.0), 2);
    // Rubbing on with the button down takes no more off.
    assert!(c.run(&erase(20.0, 1)).is_empty());
    let mut second = c.run(&erase(20.0, 2));
    assert_eq!(at(&c, 20.0, 14.0, 50.0), 1);
    assert!(c.run(&erase(20.0, 3)).is_empty(), "nothing is left to take off");
    c.swap(&mut second);
    c.swap(&mut first);
    assert_eq!(*c.shown().1, painted);
    c.run(&erase(20.0, 4));
    assert_eq!(at(&c, 20.0, 14.0, 50.0), 2, "it still knows after an undo");
}

#[test]
fn protected_colors_stay_as_they_are() {
    let mut c = canvas();
    c.run(&dab(20.0, 14.0, 3.0, 2));
    let share = c.share(2);
    let keep = |op| Op::Beside { colors: bit(2), op: Box::new(op) };
    c.run(&keep(dab(18.0, 14.0, 3.0, 3)));
    assert!(c.share(3) > 0.0);
    c.run(&keep(erase(20.0, 1)));
    c.run(&keep(Op::Smooth { at: DVec3::new(18.0, 14.0, 10.0), radius: 4.0 }));
    c.run(&keep(Op::Clean));
    c.run(&keep(Op::All { color: 4 }));
    assert_eq!(c.share(2), share);
    assert!((c.share(4) - (1.0 - share)).abs() < 1e-6);
    // That was only for those.
    c.run(&Op::All { color: 5 });
    assert_eq!(c.share(2), 0.0);
}

#[test]
fn smoothing_only_evens_out_what_is_under_it() {
    let mut c = canvas();
    for i in 0..60 {
        c.run(&dab(-28.0 + i as f64 * 0.95, 14.0 + (i % 2) as f64 * 1.4, 1.6, 2));
    }
    let before = c.shown().1.to_vec();
    let (long, share) = (borders_until(c.mesh(), &before, -8.0), c.share(2));
    for i in 0..10 {
        for y in [12.0, 17.0] {
            c.run(&Op::Smooth { at: DVec3::new(-26.0 + i as f64 * 2.0, y, 10.0), radius: 3.0 });
        }
    }
    let after = c.shown().1.to_vec();
    let now = borders_until(c.mesh(), &after, -8.0);
    assert!(now < long * 0.92, "{long} -> {now}");
    assert!((c.share(2) / share - 1.0).abs() < 0.1);
    let mesh = c.mesh();
    for (t, tri) in mesh.tris.iter().enumerate().filter(|(t, _)| before[*t] != after[*t]) {
        assert!(mesh.verts[tri[0] as usize].x < -4.0, "triangle {t} is far from the brush");
    }
}

#[test]
fn a_ring_lies_on_the_surface() {
    let c = canvas();
    let eye = DVec3::new(20.0, 10.0, 90.0);
    let (tri, point) = c.hit(eye, DVec3::new(20.0, 10.0, 0.0)).unwrap();
    for p in c.ring(tri, point, 4.0, eye) {
        assert!((p.z - 10.0).abs() < 1e-3 && (p.distance(point) - 4.0).abs() < 1e-3, "{p}");
    }
}

#[test]
fn the_eraser_leaves_no_crumbs() {
    let mut c = canvas();
    c.run(&dab(20.0, 14.0, 3.0, 2));
    c.run(&dab(-20.0, 14.0, 3.0, 2));
    // A little smaller than what was painted, so that bits are left around it.
    c.run(&Op::Erase { at: DVec3::new(20.0, 14.0, 10.0), radius: 2.85, edges: true, stroke: 1 });
    let mesh = c.mesh();
    let left = |t: &usize| c.color(*t) == 2 && mesh.verts[mesh.tris[*t][0] as usize].x > 0.0;
    let left = (0..mesh.tris.len()).filter(left).count();
    assert_eq!(at(&c, -20.0, 14.0, 50.0), 2, "another patch stays");
    println!("{left} left");
    assert_eq!(left, 0);
}

#[test]
fn the_eraser_leaves_colors_from_before_alone() {
    let mut c = canvas();
    c.run(&dab(20.0, 14.0, 6.0, 2));
    let mut c = Canvas::new(&[(Arc::new(c.job().solids().remove(0)), 1)]);
    let before = c.shown().1.to_vec();
    assert!(c.run(&erase(20.0, 1)).is_empty());
    c.run(&dab(20.0, 14.0, 3.0, 3));
    c.run(&Op::Erase { at: DVec3::new(20.0, 14.0, 10.0), radius: 5.0, edges: true, stroke: 2 });
    assert_eq!(*c.shown().1, before);
}

fn outline(points: &[[f64; 3]], snap: bool, flip: bool) -> Op {
    let points = points.iter().map(|p| DVec3::from_array(*p)).collect();
    Op::Outline { points, snap, flip, color: 4 }
}

#[test]
fn an_outline_is_filled_with_straight_lines() {
    let square = [[12.0, -14.0, 10.0], [26.0, -14.0, 10.0], [26.0, 14.0, 10.0], [12.0, 14.0, 10.0]];
    let mut c = canvas();
    let all = 2.0 * (60.0 * 40.0 + 60.0 * 20.0 + 40.0 * 20.0) + 4.0 * 16.0 * 14.0;
    c.run(&outline(&square, false, false));
    let share = c.share(4) * all;
    assert!((14.0 * 28.0 * 0.98..14.0 * 28.0 * 1.12).contains(&share), "{share}");
    assert_eq!((at(&c, 20.0, 0.0, 50.0), at(&c, 0.0, 0.0, 50.0)), (4, 1));
    // Slanted lines are straight as well.
    let mut c = canvas();
    c.run(&outline(&[[10.0, -17.0, 10.0], [28.0, 3.0, 10.0], [13.0, 17.0, 10.0]], false, false));
    let long = borders(c.mesh(), &c.shown().1);
    let share = c.share(4) * all;
    assert!((270.0..345.0).contains(&share), "{share} with a border of {long}");
    let mut c = canvas();
    c.run(&outline(&square, false, true));
    assert_eq!((at(&c, 20.0, 0.0, 50.0), at(&c, 0.0, 0.0, 50.0)), (1, 4), "the other side");
}

#[test]
fn an_outline_follows_creases() {
    // Points beside the foot of the knob, whose edge goes around corners.
    let c = canvas();
    let find = |x: f64, y: f64| {
        let (tri, _) = c.hit(DVec3::new(x, y, 50.0), DVec3::new(x, y, 0.0)).unwrap();
        c.crease(tri, 2.0, DVec3::new(x, y, 50.0))
    };
    let stops = [find(9.0, 0.0), find(-0.5, 9.0), find(-9.0, 0.5), find(0.0, -9.0)];
    for t in stops {
        let p = c.spot(t);
        assert!(p.truncate().abs().max_element() < 9.0 && p.z < 12.0, "{p}");
    }
    let points = stops.map(|t| c.spot(t).to_array());
    let mut c = c;
    c.run(&outline(&points, true, false));
    assert_eq!(at(&c, 0.0, 0.0, 50.0), 4);
    for (x, y) in [(7.0, 7.0), (-7.0, 7.0), (-7.0, -7.0), (7.0, -7.0)] {
        assert_eq!(at(&c, x, y, 50.0), 4, "the corner at {x} {y} belongs to it");
        assert_eq!(at(&c, x * 1.4, y * 1.4, 50.0), 1);
    }
}

#[test]
fn a_line_that_closes_nothing_off_paints_nothing() {
    let mut c = canvas();
    let line = [[12.0, 0.0, 10.0], [20.0, 0.0, 10.0]];
    assert!(c.run(&outline(&line, false, false)).is_empty());
    // From one solid to another there is no way.
    let far = Manifold::cube(Vec3::new(10.0, 10.0, 10.0), true).translate(Vec3::new(80.0, 0.0, 0.0));
    let mut c = Canvas::new(&[(block(), 1), (Arc::new(far), 1)]);
    let line = [[12.0, 0.0, 10.0], [20.0, 9.0, 10.0], [80.0, 0.0, 5.0]];
    assert!(c.run(&outline(&line, false, false)).is_empty());
}

#[test]
fn an_outline_can_go_all_the_way_around() {
    let limb = Manifold::cylinder(60.0, 10.0, 10.0, 64);
    let mut c = Canvas::new(&[(Arc::new(limb), 1)]);
    let mut points = vec![];
    for (x, y) in [(1.0, 0.1), (0.1, 1.0), (-1.0, 0.1), (0.1, -1.0)] {
        points.push([x * 10.0, y * 10.0, 40.0]);
    }
    // A look at something further down doesn't leave a mark.
    points.splice(1..1, [[10.0, 1.0, 20.0], points[0]]);
    c.run(&outline(&points, true, false));
    let side = |z: f64| c.color(c.hit(DVec3::new(50.0, 1.0, z), DVec3::new(0.0, 1.0, z)).unwrap().0);
    assert_eq!((side(50.0), side(30.0), side(21.0)), (4, 1, 1));
    // The upper third of the side, and the top.
    let all = std::f64::consts::TAU * 10.0 * 70.0;
    let share = c.share(4) * all / (std::f64::consts::TAU * 10.0 * 25.0);
    assert!((0.95..1.08).contains(&share), "{share}");
}

#[test]
fn colors_can_be_merged() {
    let mut c = canvas();
    c.run(&dab(20.0, 14.0, 3.0, 2));
    c.run(&dab(20.0, 14.0, 2.0, 3));
    let (edits, shares) = c.shares();
    assert!((shares[2] - c.share(2)).abs() < 1e-6 && (shares.iter().sum::<f64>() - 1.0).abs() < 1e-6);
    let before = c.shown().1.to_vec();
    let mut change = c.run(&Op::Merge { from: 2, to: 4 });
    assert_ne!(c.edits(), edits);
    let new = c.shares().1;
    assert_eq!((new[2], new[3]), (0.0, shares[3]));
    assert!((new[4] - shares[2]).abs() < 1e-9);
    // Below the last color it is gone as well.
    let mut taken = c.run(&erase(20.0, 1));
    assert_eq!(at(&c, 20.0, 14.0, 50.0), 4);
    c.swap(&mut taken);
    c.swap(&mut change);
    assert_eq!(*c.shown().1, before);
    c.run(&erase(20.0, 2));
    assert_eq!(at(&c, 20.0, 14.0, 50.0), 2);
}

#[test]
fn a_fill_grows_and_shrinks_in_clear_steps() {
    let c = canvas();
    let (tri, _) = c.hit(DVec3::new(2.0, 3.0, 50.0), DVec3::new(2.0, 3.0, 0.0)).unwrap();
    let share = |spread: f64| {
        let mut c = canvas();
        c.run(&Op::Fill { at: DVec3::new(2.0, 3.0, 24.0), spread, color: 3, fine: true, within: false });
        c.share(3)
    };
    let (mut spread, mut sizes) = (0.5, vec![share(0.5)]);
    while let Some(new) = c.next_spread(tri, spread, true) {
        assert!(new > spread && new <= MOST_SPREAD);
        spread = new;
        sizes.push(share(spread));
    }
    assert!(sizes.len() > 1 && sizes.windows(2).all(|s| s[1] > s[0] * 1.1), "{sizes:?}");
    // The same way back, and then no further than to something.
    let back = c.next_spread(tri, spread, false).unwrap();
    assert!((share(back) - sizes[sizes.len() - 2]).abs() < 0.02, "{sizes:?}");
    while let Some(new) = c.next_spread(tri, spread, false) {
        assert!(new < spread);
        spread = new;
    }
    assert!(share(spread) > 0.0 && share(spread) <= sizes[0]);
}

/// Numbers that look random but are the same every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % 100_000) as f64 / 100_000.0
    }

    fn color(&mut self) -> u8 {
        1 + (self.roll() * 5.0) as u8
    }
}

#[test]
fn anything_painted_can_be_undone_redone_and_done_again() {
    for seed in 1..=6 {
        let mut dice = Dice(seed * 7919);
        let mut c = canvas();
        let first = c.shown().1.to_vec();
        let (mut ops, mut changes) = (Vec::new(), Vec::new());
        for n in 0..60 {
            let spot = |dice: &mut Dice| {
                let from = DVec3::new(dice.roll() * 56.0 - 28.0, dice.roll() * 36.0 - 18.0, 60.0);
                c.hit(from, from - DVec3::Z).unwrap().1
            };
            let at = spot(&mut dice);
            let (radius, edges) = (0.5 + dice.roll() * 7.0, dice.roll() < 0.5);
            let color = dice.color();
            let mut op = match (dice.roll() * 9.0) as u32 {
                0 => Op::Fill { at, spread: dice.roll() * 1.4, color, fine: true, within: false },
                1 | 2 => Op::Dab { at, radius, edges, color },
                3 | 4 => Op::Erase { at, radius, edges, stroke: n / 3 },
                5 => Op::Smooth { at, radius },
                6 => Op::Merge { from: dice.color(), to: color },
                7 => Op::Clean,
                _ => {
                    let points = (0..4).map(|_| spot(&mut dice)).collect();
                    let (snap, flip) = (dice.roll() < 0.5, dice.roll() < 0.2);
                    Op::Outline { points, snap, flip, color }
                }
            };
            let kept = dice.color();
            let guard = dice.roll() < 0.3 && !matches!(op, Op::Merge { .. });
            if guard {
                op = Op::Beside { colors: bit(kept), op: Box::new(op) };
            }
            let before = c.shown().1.to_vec();
            let change = c.run(&op);
            let after = c.shown().1;
            let touched = |t: usize| before[t] == kept && after[t] != kept;
            assert!(!guard || !(0..before.len()).any(touched), "{op:?} touched a protected color");
            if !change.is_empty() {
                ops.push(op);
                changes.push(change);
            }
        }
        let last = c.shown().1.to_vec();
        changes.iter_mut().rev().for_each(|change| c.swap(change));
        assert_eq!(*c.shown().1, first, "seed {seed} after undoing all");
        changes.iter_mut().for_each(|change| c.swap(change));
        assert_eq!(*c.shown().1, last, "seed {seed} after redoing all");
        // As when a step is changed, or a project is opened.
        let text = serde_json::to_string(&ops).unwrap();
        let ops: Vec<Op> = serde_json::from_str(&text).unwrap();
        let mut c = canvas();
        ops.iter().for_each(|op| drop(c.run(op)));
        assert_eq!(*c.shown().1, last, "seed {seed} done again");
    }
}

#[test]
fn a_fill_can_stay_within_one_color() {
    let fill = |fine, within| {
        Op::Fill { at: DVec3::new(18.0, 0.0, 10.0), spread: 0.8, color: 3, fine, within }
    };
    for fine in [true, false] {
        let mut c = canvas();
        // A ring of another color, which the fill starts inside of.
        for i in 0..80 {
            let (s, r) = (i as f64 / 80.0 * std::f64::consts::TAU).sin_cos();
            c.run(&Op::Dab { at: DVec3::new(18.0 + r * 5.0, s * 5.0, 10.0), radius: 1.2, edges: false, color: 2 });
        }
        let ring = c.share(2);
        let mut change = c.run(&fill(fine, true));
        assert_eq!((at(&c, 18.0, 0.0, 50.0), at(&c, 23.0, 0.0, 50.0)), (3, 2));
        assert_ne!(at(&c, 18.0, 9.0, 50.0), 3);
        assert_eq!(c.share(2), ring);
        // What lights up is what gets filled, also where it is another patch.
        c.swap(&mut change);
        let on = |c: &Canvas| c.shown().1.iter().filter(|m| **m & seamcutter::painter::LIT != 0).count();
        let tri = |c: &Canvas, y: f64| c.hit(DVec3::new(18.0, y, 50.0), DVec3::new(18.0, y, 0.0)).unwrap().0;
        assert!(c.light(Some((tri(&c, 0.0), 0.8, true))));
        assert!(!c.light(Some((tri(&c, 0.3), 0.8, true))));
        let inner = on(&c);
        assert!(!fine || inner == change.len(), "{inner} {}", change.len());
        assert!(c.light(Some((tri(&c, 9.0), 0.8, true))));
        assert_ne!(on(&c), inner);
        c.run(&fill(fine, false));
        assert_eq!((at(&c, 23.0, 0.0, 50.0), at(&c, 18.0, 9.0, 50.0)), (3, 3));
    }
}

#[test]
fn fills_from_old_projects_can_still_be_read() {
    let old = r#"{"Fill":{"at":[1.0,2.0,3.0],"spread":0.5,"color":4}}"#;
    let op: Op = serde_json::from_str(old).unwrap();
    assert!(matches!(op, Op::Fill { fine: false, within: false, color: 4, .. }));
}
