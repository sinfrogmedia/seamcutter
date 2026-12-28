mod common;
use common::*;
use glam::{DMat3, DQuat, DVec3};
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use seamcutter::check::inspect;
use seamcutter::cut::{BedFit, Joint, JointKind, cut};
use seamcutter::files::load;
use seamcutter::mesh::{Mesh, mv};
use seamcutter::orient::{Way, ways};

const BED: DVec3 = DVec3::splat(200.0);

fn turned(solid: &Manifold, q: DQuat) -> Manifold {
    let m = DMat3::from_quat(q);
    solid.transform(&manifold_rust::linalg::Mat3x4::from_cols(
        mv(m.x_axis), mv(m.y_axis), mv(m.z_axis), Vec3::new(3.0, -8.0, 40.0),
    ))
}

fn down(way: &Way) -> DVec3 {
    way.rotation.inverse() * DVec3::NEG_Z
}

/// The area of the bottom that is level to a millionth of a millimetre.
fn exactly_flat(mesh: &Mesh, way: &Way) -> f64 {
    let z: Vec<f64> = mesh.verts.iter().map(|v| (way.rotation * *v).z).collect();
    let floor = z.iter().copied().fold(f64::MAX, f64::min);
    (0..mesh.tris.len())
        .filter(|&t| mesh.tris[t].iter().all(|&v| z[v as usize] - floor < 1e-6))
        .map(|t| mesh.area(t))
        .sum()
}

#[test]
fn a_table_goes_on_its_top_from_any_position() {
    let table = cube(10.0, 10.0, 40.0).union(&cube(60.0, 60.0, 5.0).translate(Vec3::new(0.0, 0.0, 22.0)));
    for q in [
        DQuat::IDENTITY,
        DQuat::from_rotation_x(1e-4),
        DQuat::from_rotation_x(1e-9),
        DQuat::from_rotation_x(std::f64::consts::PI - 1e-9),
        DQuat::from_euler(glam::EulerRot::XYZ, 0.4, 1.9, -2.2),
        DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2),
    ] {
        let mesh = Mesh::from_solid(&turned(&table, q));
        let way = ways(&mesh, BED, 4)[0];
        assert!((q.inverse() * down(&way)).z > 0.999, "{q}");
        assert!(way.support < 1e-3, "{}", way.support);
        near(way.contact, 3600.0, 0.1);
        near(way.height, 44.5, 1e-6);
        near(exactly_flat(&mesh, &way), 3600.0, 1e-3);
    }
}

#[test]
fn a_good_position_is_left_alone() {
    let mesh = Mesh::from_solid(&cube(30.0, 40.0, 20.0));
    let found = ways(&mesh, BED, 3);
    assert_eq!(found[0].rotation, DQuat::IDENTITY);
    assert_eq!(found.len(), 3);
    for (i, a) in found.iter().enumerate() {
        assert!((a.rotation.length() - 1.0).abs() < 1e-12);
        for b in &found[..i] {
            assert!(down(a).dot(down(b)) < 0.9);
        }
        // The numbers are those of the report.
        let r = inspect(&mesh, a.rotation, BED, 0.4);
        assert_eq!((r.support, r.contact, r.size.z), (a.support, a.contact, a.height));
    }
    assert!(ways(&mesh, BED, 0).is_empty());
    assert!(ways(&Mesh::default(), BED, 3).is_empty());
}

#[test]
fn never_on_a_point() {
    // A cone on its tip needs no support at 45 degrees, but would fall over.
    let cone = Manifold::cylinder(20.0, 1.0, 20.0, 64);
    let found = ways(&Mesh::from_solid(&cone), BED, 1);
    assert!(down(&found[0]).z > 0.999, "{:?}", found[0]);
    // A tall pole is better off lying down than standing.
    let pole = ways(&Mesh::from_solid(&cube(4.0, 4.0, 180.0)), BED, 1);
    near(pole[0].height, 4.0, 1e-9);
}

#[test]
fn cut_faces_go_down_and_pegs_go_up() {
    let solid = turned(&Manifold::sphere(30.0, 96), DQuat::from_rotation_x(0.7));
    let seam = seamcutter::cut::Seam {
        origin: DVec3::new(3.0, -8.0, 40.0),
        rotation: DQuat::from_euler(glam::EulerRot::XYZ, 0.5, 0.3, 0.0),
    };
    let plain = cut(&solid, &seam, &joint(JointKind::Plain), &[]).unwrap();
    for (half, way_down) in [(&plain.above, -seam.normal()), (&plain.below, seam.normal())] {
        let mesh = Mesh::from_solid(half);
        let way = ways(&mesh, BED, 1)[0];
        assert!(down(&way).dot(way_down) > 0.9999);
        assert!(exactly_flat(&mesh, &way) > 2700.0);
    }
    let pegs = Joint { count: 2, ..joint(JointKind::Pegs) };
    let at = [glam::DVec2::new(-12.0, 0.0), glam::DVec2::new(12.0, 0.0)];
    let pegged = cut(&solid, &seam, &pegs, &at).unwrap();
    let mesh = Mesh::from_solid(&pegged.below);
    let way = ways(&mesh, BED, 1)[0];
    let r = inspect(&mesh, way.rotation, BED, 0.4);
    // Not balancing on two pegs.
    assert!(down(&way).dot(seam.normal()) < 0.9, "{way:?} {}", r.contact);
}

#[test]
fn turned_on_the_spot_to_fit() {
    // Only fits from corner to corner.
    let bar = Mesh::from_solid(&cube(260.0, 10.0, 10.0));
    let found = ways(&bar, BED, 3);
    let r = inspect(&bar, found[0].rotation, BED, 0.4);
    assert_eq!(r.fit, BedFit::Fits, "{}", r.size);
    near(r.size.z, 10.0, 1e-6);
    // Standing up it is too tall, so that comes last.
    let fits = |w: &Way| inspect(&bar, w.rotation, BED, 0.4).fit == BedFit::Fits;
    let all = ways(&bar, BED, 10);
    let first_bad = all.iter().position(|w| !fits(w)).unwrap();
    assert!(first_bad > 0 && all[first_bad..].iter().all(|w| !fits(w)));
    // One that fits nowhere still gets an answer.
    assert!(!ways(&bar, DVec3::splat(20.0), 3).is_empty());
}

#[test]
fn the_sample_figure() {
    for file in ["samples/figure.stl", "samples/figure parts.3mf"] {
        for part in load(file.as_ref()).unwrap().parts {
            let mesh = Mesh::from_solid(&part.mesh.into_solid().unwrap().0);
            let found = ways(&mesh, DVec3::splat(256.0), 5);
            assert!(!found.is_empty());
            if part.name == "Body" {
                // On its feet, as it already stands.
                assert_eq!(found[0].rotation, DQuat::IDENTITY);
            }
            // With room for it, the whole figure stands on its feet too.
            let roomy = ways(&mesh, DVec3::splat(400.0), 5);
            assert!(part.name == "Head" || roomy[0].contact > 4000.0, "{}", part.name);
        }
    }
}

#[test]
fn flat_shapes_do_not_break_it() {
    let mesh = Mesh {
        verts: vec![DVec3::ZERO, DVec3::X * 10.0, DVec3::Y * 10.0],
        tris: vec![[0, 1, 2], [0, 2, 1]],
        ..Default::default()
    };
    assert!(!ways(&mesh, BED, 3).is_empty());
}
