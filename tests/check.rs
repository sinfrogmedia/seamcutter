mod common;
use common::*;
use glam::{DQuat, DVec3};
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use seamcutter::check::{Report, inspect};
use seamcutter::cut::BedFit;
use seamcutter::files::load;
use seamcutter::mesh::Mesh;
use std::f64::consts::FRAC_PI_2;

const BED: DVec3 = DVec3::splat(200.0);

fn look(solid: &Manifold) -> Report {
    inspect(&Mesh::from_solid(solid), DQuat::IDENTITY, BED, 0.4)
}

fn at(solid: Manifold, x: f64, y: f64, z: f64) -> Manifold {
    solid.translate(Vec3::new(x, y, z))
}

#[test]
fn a_block_just_prints() {
    let r = look(&cube(20.0, 30.0, 10.0));
    assert!((r.size - DVec3::new(20.0, 30.0, 10.0)).length() < 1e-9);
    assert!(r.closed && r.fit == BedFit::Fits);
    assert_eq!((r.bodies, r.crumbs), (1, 0));
    near(r.contact, 600.0, 1e-6);
    assert!(r.support == 0.0 && r.support_tris.is_empty() && r.thin == 0.0);
}

#[test]
fn turning_changes_the_size_and_what_touches_the_bed() {
    let mesh = Mesh::from_solid(&cube(20.0, 30.0, 250.0));
    assert_eq!(inspect(&mesh, DQuat::IDENTITY, BED, 0.4).fit, BedFit::TooBig);
    let mesh = Mesh::from_solid(&cube(20.0, 30.0, 150.0));
    let r = inspect(&mesh, DQuat::from_rotation_x(FRAC_PI_2), BED, 0.4);
    assert!((r.size - DVec3::new(20.0, 150.0, 30.0)).length() < 1e-9);
    near(r.contact, 3000.0, 1e-3);
    // On its edge it hardly touches.
    let r = inspect(&mesh, DQuat::from_rotation_y(0.3), BED, 0.4);
    assert!(r.contact < 20.0, "{}", r.contact);
}

#[test]
fn overhangs_need_support_and_gentle_slopes_do_not() {
    // A table: the underside of the top hangs over, except above its leg.
    let table = at(cube(10.0, 10.0, 20.0), 0.0, 0.0, 10.0).union(&at(cube(40.0, 40.0, 4.0), 0.0, 0.0, 22.0));
    let mesh = Mesh::from_solid(&table);
    let r = look(&table);
    near(r.support, 1500.0, 1e-6);
    near(r.contact, 100.0, 1e-6);
    let marked: f64 = r.support_tris.iter().map(|&t| mesh.area(t as usize)).sum();
    near(marked, 1500.0, 1e-6);
    for &t in &r.support_tris {
        assert!(mesh.tris[t as usize].iter().all(|&v| (mesh.verts[v as usize].z - 20.0).abs() < 1e-9));
    }
    // Upside down it needs none.
    let over = inspect(&mesh, DQuat::from_rotation_x(std::f64::consts::PI), BED, 0.4);
    near(over.support, 0.0, 1e-6);
    near(over.contact, 1600.0, 1e-3);
    // Exactly 45 degrees prints, 50 doesn't.
    let cone = |top: f64| look(&Manifold::cylinder(10.0, 5.0, top, 64));
    assert_eq!(cone(15.0).support, 0.0);
    assert!(cone(5.0 + 10.0 * 50f64.to_radians().tan()).support > 100.0);
}

#[test]
fn walls_thinner_than_two_lines_are_found() {
    // Two sides of 30 x 30, and next to nothing else.
    let wall = |thick: f64| look(&cube(30.0, thick, 30.0)).thin;
    near(wall(0.5), 1800.0, 60.0);
    assert_eq!(wall(1.0), 0.0);
    // A thin fin on a solid block.
    let both = cube(30.0, 30.0, 10.0).union(&at(cube(20.0, 0.6, 10.0), 0.0, 0.0, 9.9));
    near(look(&both).thin, 2.0 * 20.0 * 9.9, 40.0);
    // A thick shape is fine however sharp its edges and round its sides.
    assert_eq!(look(&Manifold::sphere(20.0, 128)).thin, 0.0);
    assert_eq!(look(&Manifold::cylinder(20.0, 10.0, 0.0, 3)).thin, 0.0);
}

#[test]
fn bodies_hollows_and_crumbs() {
    let hollow = cube(20.0, 20.0, 20.0).difference(&cube(10.0, 10.0, 10.0));
    let all = Manifold::compose(&[
        hollow,
        at(cube(10.0, 10.0, 10.0), 40.0, 0.0, 0.0),
        at(cube(0.5, 0.5, 0.5), 60.0, 0.0, 0.0),
        at(cube(0.001, 0.001, 0.001), 70.0, 0.0, 0.0),
    ]);
    let r = look(&all);
    assert!(r.closed);
    assert_eq!((r.bodies, r.crumbs), (3, 1));
}

#[test]
fn holes_in_the_surface_are_noticed() {
    let mut mesh = Mesh::from_solid(&cube(10.0, 10.0, 10.0));
    mesh.tris.pop();
    let r = inspect(&mesh, DQuat::IDENTITY, BED, 0.4);
    assert!(!r.closed);
    assert_eq!(r.bodies, 1);
    let r = inspect(&Mesh::default(), DQuat::IDENTITY, BED, 0.4);
    assert!(!r.closed && r.bodies == 0 && r.support == 0.0);
}

#[test]
fn the_sample_figure() {
    // Straight from an STL file, where no triangle knows its neighbours.
    let mesh = load("samples/figure.stl".as_ref()).unwrap().parts.remove(0).mesh;
    let r = inspect(&mesh, DQuat::IDENTITY, DVec3::splat(256.0), 0.4);
    assert!(r.closed);
    assert_eq!((r.bodies, r.crumbs), (1, 0));
    assert_eq!(r.fit, BedFit::TooBig);
    // Two round feet of 26 mm.
    near(r.contact, 2.0 * std::f64::consts::PI * 26.0 * 26.0, 40.0);
    assert!(r.support > 500.0);
    assert!(r.thin < 100.0, "{}", r.thin);
}
