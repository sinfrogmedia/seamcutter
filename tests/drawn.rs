mod common;
use common::*;
use glam::{DMat3, DQuat, DVec2, DVec3};
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use seamcutter::cut::*;
use seamcutter::line::*;
use seamcutter::mesh::{Mesh, loose_parts};

/// A line seen from the front: X to the right, Z up.
fn front(points: &[(f64, f64)]) -> DrawnSeam {
    let axes = DMat3::from_cols(DVec3::X, DVec3::Z, DVec3::NEG_Y);
    DrawnSeam {
        view: Seam { origin: DVec3::ZERO, rotation: DQuat::from_mat3(&axes) },
        points: points.iter().map(|&(x, y)| DVec2::new(x, y)).collect(),
        closed: false,
        smooth: false,
        gap: 0.0,
    }
}

fn run(solid: &Manifold, seam: &DrawnSeam, j: &Joint) -> (Preview, CutResult) {
    let p = preview(solid, seam, j, None);
    assert_eq!(p.problem, None);
    let r = cut(solid, seam, j, &p.joints).unwrap();
    for body in [&r.above, &r.below].into_iter().chain(&r.dowels) {
        assert!(watertight(&Mesh::from_solid(body)));
    }
    near(overlap(&r.above, &r.below), 0.0, 1e-6);
    (p, r)
}

const ZIGZAG: [(f64, f64); 6] =
    [(-50.0, 0.0), (-30.0, 6.0), (-10.0, -6.0), (10.0, 6.0), (30.0, -6.0), (50.0, 0.0)];

#[test]
fn zigzag_cut_keeps_all_material_and_the_right_shape() {
    let solid = cube(80.0, 30.0, 40.0);
    let (p, r) = run(&solid, &front(&ZIGZAG), &joint(JointKind::Plain));
    near(r.above.volume() + r.below.volume(), 80.0 * 30.0 * 40.0, 1e-3);
    // Below reaches the peaks, above reaches the valleys.
    near(r.below.bounding_box().max.z, 6.0, 1e-6);
    near(r.above.bounding_box().min.z, -6.0, 1e-6);
    // Seen flat, the cut face is the full 80 x 30 rectangle.
    let (lo, hi) = p.bounds().unwrap();
    near(hi.x - lo.x, 80.0, 1.0);
    near(hi.y - lo.y, 30.0, 1e-6);
    assert!(!p.slides);
}

#[test]
fn a_straight_line_matches_the_flat_cut() {
    let solid = Manifold::sphere(30.0, 96);
    let (_, r) = run(&solid, &front(&[(-40.0, 7.0), (40.0, 7.0)]), &joint(JointKind::Plain));
    let f = cut(&solid, &flat(7.0), &joint(JointKind::Plain), &[]).unwrap();
    near(r.above.volume(), f.above.volume(), 1e-3);
    // Drawn the other way, the sides swap.
    let (_, r) = run(&solid, &front(&[(40.0, 7.0), (-40.0, 7.0)]), &joint(JointKind::Plain));
    near(r.below.volume(), f.above.volume(), 1e-3);
}

#[test]
fn a_line_drawn_from_an_angle_cuts_along_the_view() {
    let solid = Manifold::sphere(30.0, 64).translate(Vec3::new(100.0, 50.0, -20.0));
    let mut seam = front(&ZIGZAG);
    seam.smooth = true;
    seam.view.origin = DVec3::new(100.0, 50.0, -20.0);
    seam.view.rotation = DQuat::from_euler(glam::EulerRot::ZYX, 0.7, 0.4, 1.1);
    let (_, r) = run(&solid, &seam, &joint(JointKind::Pegs));
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    // Without joints, sliding along the viewing direction never collides.
    let (_, r) = run(&solid, &seam, &joint(JointKind::Plain));
    let way = seam.view.normal() * 15.0;
    let slid = r.above.translate(Vec3::new(way.x, way.y, way.z));
    near(overlap(&slid, &r.below), 0.0, 1e-2);
}

#[test]
fn pegs_on_a_wavy_seam_fit_and_pull_apart() {
    for (flip, smooth) in [(false, false), (true, true), (false, true)] {
        let solid = cube(80.0, 30.0, 60.0);
        let seam = DrawnSeam { smooth, ..front(&ZIGZAG) };
        let j = Joint { flip, count: 3, ..joint(JointKind::Pegs) };
        let (p, r) = run(&solid, &seam, &j);
        assert_eq!(p.joints.len(), 3);
        assert!(p.joints.iter().all(|&c| p.fits(c)));
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        assert_eq!(loose_parts(&r.above).len() + loose_parts(&r.below).len(), 2);
        let up = p.frame.unwrap().normal();
        near(up.z, 1.0, 1e-9);
        for lift in [0.5, 2.0, 5.0, 12.0, 30.0] {
            let lifted = r.above.translate(Vec3::new(0.0, 0.0, lift));
            near(overlap(&lifted, &r.below), 0.0, 1e-6);
        }
        // Lifted until only the pegs are close, the gap is what was asked for.
        // The steepest wavy faces open by about 0.5 mm per mm lifted.
        let lifted = r.above.translate(Vec3::new(0.0, 0.0, 1.0));
        near(lifted.min_gap(&r.below, 5.0), 0.15, 0.01);
        // And the pegs really do hold it sideways.
        assert!(overlap(&lifted.translate(Vec3::new(0.0, 1.0, 0.0)), &r.below) > 1.0);
    }
}

#[test]
fn dowels_on_a_wavy_seam() {
    let solid = cube(80.0, 30.0, 60.0);
    let (p, r) = run(&solid, &front(&ZIGZAG), &joint(JointKind::Dowels));
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(r.dowels.len(), p.joints.len());
    assert!(!r.dowels.is_empty());
    for d in &r.dowels {
        near(overlap(d, &r.above) + overlap(d, &r.below), 0.0, 1e-6);
        near(d.min_gap(&r.above, 5.0), 0.15, 0.01);
        near(d.min_gap(&r.below, 5.0), 0.15, 0.01);
    }
}

#[test]
fn pegs_avoid_walls_and_thin_places() {
    // A tube seen from the front: joints may only go in its wall.
    let tube = Manifold::cylinder(60.0, 30.0, 30.0, 96)
        .difference(&Manifold::cylinder(60.0, 18.0, 18.0, 96))
        .translate(Vec3::new(0.0, 0.0, -30.0));
    let seam = front(&[(-40.0, -3.0), (0.0, 3.0), (40.0, -3.0)]);
    let j = Joint { count: 4, ..joint(JointKind::Pegs) };
    let (p, r) = run(&tube, &seam, &j);
    assert_eq!(p.joints.len(), 4);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    for c in &p.joints {
        assert!(c.length() > 18.0 && c.length() < 30.0, "{c}");
    }
    assert!(!p.fits(DVec2::ZERO));
}

#[test]
fn a_hooked_line_slides_instead_of_pulling_apart() {
    // An S with overhangs, like a jigsaw piece.
    let s = [(-50.0, 0.0), (-5.0, 0.0), (-12.0, 12.0), (12.0, 12.0), (5.0, 0.0), (50.0, 0.0)];
    let seam = DrawnSeam { gap: 0.2, ..front(&s) };
    let solid = cube(80.0, 30.0, 60.0);
    let (p, r) = run(&solid, &seam, &joint(JointKind::Pegs));
    assert!(p.slides && p.joints.is_empty());
    assert!(r.warnings.is_empty());
    near(r.above.min_gap(&r.below, 5.0), 0.2, 0.01);
    let moved = |y: f64, z: f64| overlap(&r.above.translate(Vec3::new(0.0, y, z)), &r.below);
    near(moved(20.0, 0.0), 0.0, 1e-6);
    assert!(moved(0.0, 3.0) > 1.0);
}

#[test]
fn a_loop_cuts_out_its_inside() {
    let square = [(-10.0, -10.0), (-10.0, 10.0), (10.0, 10.0), (10.0, -10.0)];
    let solid = cube(80.0, 30.0, 60.0);
    for points in [square.to_vec(), square.iter().rev().copied().collect()] {
        let seam = DrawnSeam { closed: true, ..front(&points) };
        let (p, r) = run(&solid, &seam, &joint(JointKind::Plain));
        assert!(p.slides && !p.outline.is_empty());
        near(r.above.volume(), 20.0 * 20.0 * 30.0, 1e-3);
        near(r.below.volume(), 144000.0 - 12000.0, 1e-3);
    }
    let round = DrawnSeam { closed: true, smooth: true, ..front(&square) };
    let (_, r) = run(&solid, &round, &joint(JointKind::Plain));
    assert!(r.above.volume() > 12000.0 && r.above.volume() < 20000.0);
}

#[test]
fn unusable_lines_say_why() {
    let solid = cube(80.0, 30.0, 60.0);
    let j = joint(JointKind::Pegs);
    let crossed = front(&[(-50.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0), (0.0, -10.0)]);
    let short = front(&[(3.0, 3.0), (3.0, 3.0)]);
    let bow = DrawnSeam {
        closed: true,
        ..front(&[(-10.0, -10.0), (10.0, 10.0), (10.0, -10.0), (-10.0, 10.0)])
    };
    for seam in [crossed, short, bow] {
        assert!(preview(&solid, &seam, &j, None).problem.is_some());
        assert!(cut(&solid, &seam, &j, &[]).is_err());
    }
    let missed = front(&[(-50.0, 200.0), (50.0, 200.0)]);
    let p = preview(&solid, &missed, &j, None);
    assert!(p.problem.is_none() && p.outline.is_empty());
    assert!(cut(&solid, &missed, &j, &[]).is_err());
}

#[test]
fn steep_places_get_no_pegs() {
    // A tall step: joints belong on its flat parts, not on the riser.
    let step = front(&[(-50.0, -10.0), (-2.0, -10.0), (2.0, 10.0), (50.0, 10.0)]);
    let solid = cube(80.0, 30.0, 60.0);
    let j = Joint { count: 2, ..joint(JointKind::Pegs) };
    let (p, r) = run(&solid, &step, &j);
    assert!(!p.slides);
    assert_eq!(p.joints.len(), 2);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
}

#[test]
fn freehand_lines_are_simplified() {
    let wave: Vec<DVec2> =
        (0..2000).map(|i| DVec2::new(i as f64 * 0.05, (i as f64 * 0.02).sin() * 5.0)).collect();
    let s = simplify(&wave, 0.2, 60);
    assert!(s.len() > 10 && s.len() <= 60);
    assert_eq!((s[0], s[s.len() - 1]), (wave[0], wave[1999]));
    assert!(simplify(&wave, 1e-9, 25).len() <= 25);
}

#[test]
fn a_line_ending_inside_the_model_still_cuts_through() {
    let seam = front(&[(-10.0, 0.0), (0.0, 3.0), (10.0, 0.0)]);
    let (_, r) = run(&cube(80.0, 30.0, 60.0), &seam, &joint(JointKind::Plain));
    near(r.above.volume() + r.below.volume(), 144000.0, 1e-3);
}

#[test]
fn points_can_be_added_on_the_line() {
    let mut open = front(&ZIGZAG);
    assert!(!open.insert(DVec2::new(20.0, 30.0), 2.0));
    assert!(open.insert(DVec2::new(20.0, 0.5), 2.0));
    assert_eq!(open.points.len(), 7);
    near(open.points[4].distance(DVec2::new(20.0, 0.0)), 0.0, 0.5);
    let square = [(-10.0, -10.0), (-10.0, 10.0), (10.0, 10.0), (10.0, -10.0)];
    for smooth in [false, true] {
        let mut ring = DrawnSeam { closed: true, smooth, ..front(&square) };
        let at = if smooth { ring.curve()[42] } else { DVec2::new(0.0, -10.0) };
        assert!(ring.insert(at, 1.0));
        assert_eq!(ring.points[4], at);
    }
}

#[test]
fn straight_lines_never_cross_themselves() {
    // Their ends run on in the same direction, so rounding decides on which
    // side of each other the pieces seem to be.
    for i in 0..500 {
        let t = i as f64;
        let a = ((t * 7.13).sin() * 40.0 - 50.0, (t * 3.77).cos() * 40.0);
        let b = ((t * 5.31).cos() * 40.0 + 50.0, (t * 2.19).sin() * 40.0);
        assert!(front(&[a, b]).path(150.0).is_ok(), "{a:?} to {b:?}");
    }
    // What really crosses is still found.
    let knot = [(-20.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0), (0.0, -20.0)];
    assert!(front(&knot).path(150.0).is_err());
}
