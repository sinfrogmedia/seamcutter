mod common;
use common::*;
use glam::{DQuat, DVec2, DVec3};
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use seamcutter::cut::*;
use seamcutter::mesh::{Mesh, loose_parts};

fn run(solid: &Manifold, seam: &Seam, j: &Joint) -> CutResult {
    let p = preview(solid, seam, j, None);
    let r = cut(solid, seam, j, &p.joints).unwrap();
    for body in [&r.above, &r.below].into_iter().chain(&r.dowels) {
        assert!(watertight(&Mesh::from_solid(body)));
    }
    near(overlap(&r.above, &r.below), 0.0, 1e-6);
    r
}

#[test]
fn plain_cut_keeps_all_material() {
    let r = run(&cube(40.0, 30.0, 20.0), &flat(4.0), &joint(JointKind::Plain));
    near(r.above.volume(), 40.0 * 30.0 * 6.0, 1e-6);
    near(r.below.volume(), 40.0 * 30.0 * 14.0, 1e-6);
}

#[test]
fn tilted_cut_far_from_the_origin() {
    let solid = Manifold::sphere(25.0, 96).translate(Vec3::new(300.0, -200.0, 120.0));
    let seam = Seam {
        origin: DVec3::new(300.0, -200.0, 120.0),
        rotation: DQuat::from_rotation_x(0.6) * DQuat::from_rotation_y(-0.9),
    };
    let r = run(&solid, &seam, &joint(JointKind::Plain));
    near(r.above.volume() + r.below.volume(), solid.volume(), 1e-3);
    near(r.above.volume(), r.below.volume(), 1.0);
    // Every point of the upper half really is on the normal's side.
    for v in Mesh::from_solid(&r.above).verts {
        assert!((v - seam.origin).dot(seam.normal()) > -1e-6);
    }
}

#[test]
fn pegs_fit_their_sockets_with_the_requested_gap() {
    for flip in [false, true] {
        let j = Joint { flip, ..joint(JointKind::Pegs) };
        let solid = cube(40.0, 30.0, 40.0);
        let r = run(&solid, &flat(0.0), &j);
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        let (socket, peg) = if flip { (&r.below, &r.above) } else { (&r.above, &r.below) };
        assert!(socket.volume() < 24000.0 && peg.volume() > 24000.0);
        // Pull the halves apart until only the pegs could touch: the closest
        // approach is then the gap around the peg, minus the 48-gon's facets.
        let lift = if flip { -1.0 } else { 1.0 };
        let gap = socket.translate(Vec3::new(0.0, 0.0, lift)).min_gap(peg, 5.0);
        near(gap, 0.15, 0.01);
        // Peg reaches the requested depth.
        let b = peg.bounding_box();
        near(if flip { -b.min.z } else { b.max.z }, 6.0, 1e-6);
    }
}

#[test]
fn each_separate_area_gets_its_own_pegs() {
    let table = cube(15.0, 15.0, 60.0)
        .translate(Vec3::new(-30.0, 0.0, 0.0))
        .union(&cube(15.0, 15.0, 60.0).translate(Vec3::new(30.0, 0.0, 0.0)))
        .union(&cube(75.0, 15.0, 10.0).translate(Vec3::new(0.0, 0.0, 30.0)));
    let j = Joint { count: 1, ..joint(JointKind::Pegs) };
    let p = preview(&table, &flat(-5.0), &j, None);
    assert_eq!(p.joints.len(), 2);
    let mut x: Vec<f64> = p.joints.iter().map(|p| p.x).collect();
    x.sort_by(f64::total_cmp);
    near(x[0], -30.0, 0.5);
    near(x[1], 30.0, 0.5);
}

#[test]
fn pegs_stay_out_of_thin_places() {
    // A cone narrows above the seam, so sockets must move in from the rim.
    let cone = Manifold::cylinder(30.0, 20.0, 2.0, 96);
    let j = Joint { count: 4, ..joint(JointKind::Pegs) };
    let r = run(&cone, &flat(8.0), &j);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    // A shell too thin for any peg gets none, and says so.
    let shell = Manifold::sphere(30.0, 64).difference(&Manifold::sphere(28.0, 64));
    let r = run(&shell, &flat(3.0), &j);
    assert_eq!(r.warnings.len(), 1);
}

#[test]
fn a_badly_placed_peg_is_reported() {
    let solid = cube(40.0, 40.0, 40.0);
    let j = joint(JointKind::Pegs);
    let edge = DVec2::new(19.5, 0.0);
    let p = preview(&solid, &flat(0.0), &j, Some(&[edge]));
    assert!(!p.fits(edge) && p.fits(DVec2::ZERO));
    let r = cut(&solid, &flat(0.0), &j, &[edge]).unwrap();
    assert!(!r.warnings.is_empty());
}

#[test]
fn dowels_are_loose_pins_that_fit_both_holes() {
    let r = run(&cube(40.0, 30.0, 40.0), &flat(0.0), &joint(JointKind::Dowels));
    assert_eq!(r.dowels.len(), 2);
    for d in &r.dowels {
        near(overlap(d, &r.above) + overlap(d, &r.below), 0.0, 1e-6);
        near(d.min_gap(&r.above, 5.0), 0.15, 0.01);
        near(d.min_gap(&r.below, 5.0), 0.15, 0.01);
        near(d.bounding_box().max.z - d.bounding_box().min.z, 12.0, 1e-6);
    }
    near(r.above.volume(), r.below.volume(), 1e-3);
}

#[test]
fn a_seam_outside_the_model_is_an_error() {
    let solid = cube(10.0, 10.0, 10.0);
    assert!(cut(&solid, &flat(9.0), &joint(JointKind::Plain), &[]).is_err());
    assert!(preview(&solid, &flat(9.0), &joint(JointKind::Pegs), None).outline.is_empty());
}

#[test]
fn loose_parts_keep_their_hollows() {
    let hollow = cube(20.0, 20.0, 20.0).difference(&cube(10.0, 10.0, 10.0));
    let both = hollow.union(&cube(5.0, 5.0, 5.0).translate(Vec3::new(40.0, 0.0, 0.0)));
    let parts = loose_parts(&both);
    assert_eq!(parts.len(), 2);
    near(parts[0].volume(), 7000.0, 1e-6);
    near(parts[1].volume(), 125.0, 1e-6);
}

#[test]
fn cutting_the_pieces_again() {
    let first = run(&cube(80.0, 40.0, 40.0), &flat(0.0), &joint(JointKind::Pegs));
    let seam = Seam { origin: DVec3::ZERO, rotation: DQuat::from_rotation_y(1.5707963267948966) };
    let r = run(&first.above, &seam, &joint(JointKind::Dowels));
    assert!(r.above.volume() > 1000.0 && r.below.volume() > 1000.0);
}

#[test]
fn bed_check() {
    let bed = DVec3::new(220.0, 200.0, 250.0);
    assert_eq!(bed_fit(DVec3::new(200.0, 220.0, 50.0), bed), BedFit::Fits);
    assert_eq!(bed_fit(DVec3::new(240.0, 50.0, 50.0), bed), BedFit::FitsTurned);
    assert_eq!(bed_fit(DVec3::new(260.0, 50.0, 50.0), bed), BedFit::TooBig);
}

#[test]
fn a_part_kept_whole_gets_room_and_lets_go() {
    // A waist with a belt in a groove, hooked over at the top.
    let waist = Manifold::cylinder(60.0, 20.0, 20.0, 96)
        .difference(&Manifold::cylinder(12.0, 21.0, 21.0, 96)
            .difference(&Manifold::cylinder(12.0, 17.0, 16.0, 96))
            .translate(Vec3::new(0.0, 0.0, 24.0)));
    let belt = Manifold::cylinder(12.0, 21.0, 21.0, 96)
        .difference(&Manifold::cylinder(12.0, 17.0, 16.0, 96))
        .translate(Vec3::new(0.0, 0.0, 24.0));
    let shape = Shape::from(&flat(30.0));
    let r = cut(&waist, &shape, &joint(JointKind::Plain), &[]).unwrap();
    let away = way_apart(&waist, &shape).unwrap();
    near(away.z, 1.0, 1e-9);
    let upper = make_room(&r.above, &belt, away, 0.15);
    assert!(watertight(&Mesh::from_solid(&upper)));
    near(upper.min_gap(&belt, 2.0), 0.15, 0.02);
    for lift in [0.1, 1.0, 4.0, 9.0] {
        near(overlap(&upper.translate(Vec3::new(0.0, 0.0, lift)), &belt), 0.0, 1e-3);
    }
    // Only a skin is lost, and nothing where they never meet.
    assert!(r.above.volume() - upper.volume() < 700.0);
    near(upper.bounding_box().max.z, 60.0, 1e-9);
    let far = belt.translate(Vec3::new(0.0, 0.0, -20.0));
    near(make_room(&r.above, &far, away, 0.15).volume(), r.above.volume(), 1e-9);

    assert!(mostly_above(&r.above, &shape) && !mostly_above(&r.below, &shape));
}

#[test]
fn sweeping_covers_exactly_the_path() {
    // A box gains its three visible faces times the distance.
    let swept = seamcutter::mesh::sweep(&cube(2.0, 3.0, 4.0), glam::DVec3::new(1.0, 1.0, 1.0));
    near(swept.volume(), 24.0 + 12.0 + 8.0 + 6.0, 1e-6);
    // A ring moved along its axis is a longer ring, hole and all.
    let ring = Manifold::cylinder(5.0, 10.0, 10.0, 64)
        .difference(&Manifold::cylinder(5.0, 6.0, 6.0, 64).translate(Vec3::new(0.0, 0.0, 0.0)));
    let swept = seamcutter::mesh::sweep(&ring, glam::DVec3::Z * -7.0);
    near(swept.volume(), ring.volume() * 12.0 / 5.0, 1e-3);
    assert!(watertight(&Mesh::from_solid(&swept)));
}

#[test]
fn room_follows_a_slanted_way_out() {
    // A ball with a dent, so that dragging has folds to hide.
    let kept = Manifold::sphere(10.0, 64)
        .difference(&Manifold::sphere(5.0, 48).translate(Vec3::new(10.0, 0.0, 0.0)));
    let body = cube(40.0, 40.0, 40.0).difference(&kept);
    let away = DVec3::new(1.0, 2.0, 3.0).normalize();
    for gap in [0.0, 0.3] {
        let room = room_for(&kept, &[&body], away, gap);
        assert!(watertight(&Mesh::from_solid(&room)));
        near(kept.difference(&room).volume(), 0.0, 1e-3);
        let left = carve(&body, &room);
        if gap > 0.0 {
            near(left.min_gap(&kept, 2.0), gap, 0.05);
        }
        // Whatever is left of it slides off, all the way.
        for far in [0.0, 1.0, 5.0, 15.0, 40.0] {
            let v = away * far;
            near(overlap(&left.translate(Vec3::new(v.x, v.y, v.z)), &kept), 0.0, 1e-3);
        }
    }
}

#[test]
fn older_projects_with_dovetails_open_as_glue() {
    let old = r#"{"kind":"Dovetail","flip":true,"gap":0.2,"diameter":5.0,"depth":6.0,"count":2,
        "wall":1.2,"tail_width":12.0,"tail_depth":6.0,"tail_flare":15.0,"tail_turn":0.0,"tail_shift":0.0}"#;
    let j: Joint = serde_json::from_str(old).unwrap();
    assert!(j.kind == JointKind::Plain && j.flip && j.gap == 0.2);
    assert!(serde_json::to_string(&j).unwrap().contains("Plain"));
}
