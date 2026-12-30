//! Slicing along lines that go around the model.

mod common;
use common::*;
use glam::DVec3;
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use seamcutter::around::*;
use seamcutter::mesh::Mesh;
use seamcutter::paint::Colored;

/// A post of 20 x 20 x 40 mm, painted with another filament above `z` 5.
fn post() -> Skin {
    let solid = Manifold::cube(Vec3::new(20.0, 20.0, 40.0), true).refine_to_length(1.0);
    let mut mesh = Mesh::from_solid(&solid);
    let middle = |t: &[u32; 3]| t.iter().map(|&i| mesh.verts[i as usize].z).sum::<f64>() / 3.0;
    let paint = mesh.tris.iter().map(|t| if middle(t) > 5.0 { 3 } else { 0 }).collect();
    mesh.paint = paint;
    let solid = Manifold::from_mesh_gl64(&mesh.to_gl());
    Skin::new(join(&[Colored { solid, own: 1 }]))
}

fn filaments(solid: &Manifold) -> Vec<u8> {
    let mut used = Mesh::from_solid(solid).paint;
    used.sort_unstable();
    used.dedup();
    used.retain(|n| *n != 0);
    used
}

const PEGS: Pegs = Pegs { count: 2, diameter: 4.0, depth: 5.0, gap: 0.15, wall: 1.0, flip: false };

#[test]
fn slices_at_a_color_border() {
    let skin = post();
    let lines = slices(&skin, 20.0, 1.0);
    // The two colors share it, so it is offered once.
    assert_eq!(lines.len(), 1);
    let halves = cut(&skin, &Film::new(&skin, &lines[0], 1.0), None).unwrap();
    near(halves.above.volume(), 400.0 * 15.0, 120.0);
    near(halves.below.volume(), 400.0 * 25.0, 120.0);
    near(halves.above.volume() + halves.below.volume(), 16000.0, 6.0);
    near(halves.above.intersection(&halves.below).volume(), 0.0, 1e-3);
    // Each keeps its own color, and none of the other's.
    assert_eq!(filaments(&halves.above), [3]);
    assert_eq!(filaments(&halves.below), [1]);
    assert!([halves.above, halves.below].iter().all(|h| watertight(&Mesh::from_solid(h))));
}

#[test]
fn small_details_keep_their_color() {
    // The lower color shows again in one small spot far above the seam, like a
    // beard on a figure with trousers of the same color.
    let solid = post().solid;
    let mut painted = Mesh::from_solid(&solid);
    let spot = |t: &[u32; 3]| {
        let at = t.iter().map(|&i| painted.verts[i as usize]).sum::<DVec3>() / 3.0;
        at.y < -9.9 && at.x.abs() < 1.5 && (at.z - 15.0).abs() < 1.5
    };
    let spots: Vec<bool> = painted.tris.iter().map(spot).collect();
    painted.paint.iter_mut().zip(&spots).filter(|(_, s)| **s).for_each(|(n, _)| *n = 1);
    assert!(spots.contains(&true));
    let mesh = Manifold::from_mesh_gl64(&painted.to_gl());
    let skin = Skin::new(mesh);
    let line = slices(&skin, 20.0, 1.0).remove(0);
    let halves = cut(&skin, &Film::new(&skin, &line, 1.0), None).unwrap();
    assert_eq!(filaments(&halves.above), [1, 3]);
    let above = Mesh::from_solid(&halves.above);
    let area = |m: &Mesh| (0..m.tris.len()).filter(|&t| m.paint[t] == 1).map(|t| m.area(t)).sum::<f64>();
    let whole = (0..spots.len()).filter(|&t| spots[t]).map(|t| painted.area(t)).sum::<f64>();
    near(area(&above), whole, 0.01);
    assert_eq!(filaments(&halves.below), [1]);
}

#[test]
fn pegs_fit_their_holes() {
    let skin = post();
    let film = Film::new(&skin, &slices(&skin, 20.0, 1.0)[0], 1.0);
    let plain = cut(&skin, &film, None).unwrap();
    for flip in [false, true] {
        let made = cut(&skin, &film, Some(Join::Pegs(Pegs { flip, ..PEGS }))).unwrap();
        assert_eq!(made.pegs, 2);
        near(made.above.intersection(&made.below).volume(), 0.0, 1e-3);
        let (has, had) =
            if flip { (&made.above, &plain.above) } else { (&made.below, &plain.below) };
        // Two pegs of 4 mm, 5 mm long.
        near(has.volume() - had.volume(), 2.0 * 62.8, 6.0);
    }
    // One that is too thick is left out.
    let made = cut(&skin, &film, Some(Join::Pegs(Pegs { diameter: 19.0, ..PEGS }))).unwrap();
    assert_eq!(made.pegs, 0);
}

#[test]
fn slices_along_a_traced_line() {
    let skin = post();
    // One click on each side, higher at the back.
    let clicks = [
        DVec3::new(0.0, -10.0, -8.0),
        DVec3::new(10.0, 0.0, -5.0),
        DVec3::new(0.0, 10.0, -2.0),
        DVec3::new(-10.0, 0.0, -5.0),
    ];
    let line = Paths::new(&skin.solid).trace(&clicks, true);
    let halves = cut(&skin, &Film::new(&skin, &line, 1.0), None).unwrap();
    near(halves.below.volume(), 400.0 * 15.0, 300.0);
    assert_eq!(filaments(&halves.above), [1, 3]);
    assert_eq!(filaments(&halves.below), [1]);
}

#[test]
fn hollows_are_not_offered() {
    // A cup whose rim is painted: that border goes around thin air inside.
    let cup = Manifold::cube(Vec3::new(30.0, 30.0, 30.0), true)
        .difference(&Manifold::cube(Vec3::new(24.0, 24.0, 40.0), true).translate(Vec3::new(0.0, 0.0, 8.0)));
    let mut mesh = Mesh::from_solid(&cup.refine_to_length(1.0));
    let inner = |t: &[u32; 3]| {
        let m = t.iter().map(|&i| mesh.verts[i as usize]).sum::<DVec3>() / 3.0;
        m.x.abs() < 12.1 && m.y.abs() < 12.1 && m.z > -12.5 && m.z < 14.9
    };
    mesh.paint = mesh.tris.iter().map(|t| if inner(t) { 2 } else { 0 }).collect();
    let solid = Manifold::from_mesh_gl64(&mesh.to_gl());
    let skin = Skin::new(join(&[Colored { solid, own: 1 }]));
    assert!(!borders(&skin.solid, 20.0, 1.0).is_empty());
    assert!(slices(&skin, 20.0, 1.0).is_empty());
}

#[test]
fn a_step_sits_in_its_pocket() {
    let skin = post();
    let film = Film::new(&skin, &slices(&skin, 20.0, 1.0)[0], 1.0);
    let plain = cut(&skin, &film, None).unwrap();
    for flip in [false, true] {
        let recess = Recess { depth: 2.0, rim: 3.0, slope: 45.0, gap: 0.15, flip, taper: 10.0 };
        let made = cut(&skin, &film, Some(Join::Recess(recess))).unwrap();
        assert_eq!(made.rim, Some(3.0));
        near(made.above.intersection(&made.below).volume(), 0.0, 1e-3);
        let sides = [(&made.above, &plain.above), (&made.below, &plain.below)];
        let [(has, had), (takes, took)] = if flip { sides } else { [sides[1], sides[0]] };
        // About 14 mm wide at the bottom and 10 mm at the top.
        let step = has.volume() - had.volume();
        assert!((220.0..310.0).contains(&step), "{step}");
        assert!(took.volume() - takes.volume() > step);
        assert!([has, takes].iter().all(|h| watertight(&Mesh::from_solid(h))));
        // It lifts straight out.
        let up = film.up * if flip { -1.0 } else { 1.0 };
        for lift in [0.5, 1.0, 2.0] {
            let v = up * lift;
            let moved = takes.translate(Vec3::new(v.x, v.y, v.z));
            near(moved.intersection(has).volume(), 0.0, 1e-3);
        }
    }
}

#[test]
fn a_survey_finds_the_same() {
    let skin = post();
    let parts = [Colored { solid: skin.solid.clone(), own: 1 }];
    let (all, paths, lines) = survey(&parts, 20.0, 1.0);
    near(all.solid.volume(), skin.solid.volume(), 1e-6);
    assert_eq!(lines.len(), 1);
    near(lines[0].length(), slices(&skin, 20.0, 1.0)[0].length(), 1e-6);
    let clicks = [DVec3::new(0.0, -10.0, 0.0), DVec3::new(10.0, 0.0, 0.0)];
    assert!(paths.trace(&clicks, false).length() > 14.0);
}

#[test]
fn a_loop_on_one_side_does_not_come_off() {
    // A ring standing up: slicing it once leaves it in one piece.
    let hole = Manifold::cylinder(30.0, 12.0, 12.0, 96).translate(Vec3::new(0.0, 0.0, -10.0));
    let ring = Manifold::cylinder(10.0, 20.0, 20.0, 96).difference(&hole);
    let mut mesh = Mesh::from_solid(&ring.refine_to_length(1.0));
    let half = |t: &[u32; 3]| {
        let m = t.iter().map(|&i| mesh.verts[i as usize]).sum::<DVec3>() / 3.0;
        m.y > 0.0
    };
    mesh.paint = mesh.tris.iter().map(|t| if half(t) { 2 } else { 0 }).collect();
    let solid = Manifold::from_mesh_gl64(&mesh.to_gl());
    let skin = Skin::new(join(&[Colored { solid, own: 1 }]));
    let border = borders(&skin.solid, 20.0, 1.0).remove(0).smoothed(1.0);
    let problem = cut(&skin, &Film::new(&skin, &border, 1.0), None).err().unwrap();
    assert!(problem.contains("hang together"), "{problem}");
    assert!(slices(&skin, 20.0, 1.0).is_empty());
}

#[test]
fn a_traced_line_runs_straight_between_its_points() {
    let limb = Manifold::cylinder(60.0, 12.0, 12.0, 48);
    let paths = Paths::new(&limb);
    // On the flats of the cylinder, off every corner of its mesh.
    let click = |i: usize| {
        let angle = std::f64::consts::TAU * (i as f64 * 6.0 + 0.5) / 48.0;
        let reach = 12.0 * (std::f64::consts::PI / 48.0).cos();
        DVec3::new(angle.cos() * reach, angle.sin() * reach, 30.37)
    };
    let clicks: Vec<DVec3> = (0..8).map(click).collect();
    let line = paths.trace(&clicks, true);
    assert_eq!(line.points.len(), line.out.len());
    for c in &clicks {
        assert!(line.points.iter().any(|p| p.distance(*c) < 1e-9), "it misses {c}");
    }
    for p in &line.points {
        assert!((p.z - 30.37).abs() < 0.12, "it wanders off to {p}");
        assert!((p.truncate().length() - 12.0).abs() < 0.05, "{p} is not on the surface");
    }
}
