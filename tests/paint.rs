mod common;
use common::*;
use glam::DVec3;
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use seamcutter::cut::{Joint, JointKind, Seam, cut};
use seamcutter::files::*;
use seamcutter::mesh::Mesh;
use seamcutter::paint::*;

fn plain(n: u8) -> Paint {
    Paint::Plain(n)
}

/// A box with a filament on every triangle that `choose` picks.
fn painted(solid: &Manifold, choose: impl Fn(DVec3) -> u8) -> Manifold {
    let mut mesh = Mesh::from_solid(solid);
    mesh.paint = mesh
        .tris
        .iter()
        .map(|t| choose(t.map(|i| mesh.verts[i as usize]).iter().sum::<DVec3>() / 3.0))
        .collect();
    mesh.into_solid().unwrap().0
}

fn area(mesh: &Mesh, filament: u8) -> f64 {
    let of = |i: usize| mesh.paint.get(i).copied().unwrap_or(0);
    (0..mesh.tris.len()).filter(|&i| of(i) == filament).map(|i| mesh.area(i)).sum()
}

#[test]
fn paint_text() {
    assert_eq!(Paint::parse("4"), Some(plain(1)));
    assert_eq!(Paint::parse("8"), Some(plain(2)));
    assert_eq!(Paint::parse("2C"), Some(plain(5)));
    for n in 1..=MOST {
        assert_eq!(Paint::parse(&text(n)), Some(plain(n)), "{n}");
    }
    let children = vec![plain(5), plain(2), plain(2)];
    assert_eq!(Paint::parse("2C882"), Some(Paint::Split { corner: 0, children }));
    for bad in ["", "C", "3", "x", "882F"] {
        assert_eq!(Paint::parse(bad), None, "{bad}");
    }
}

#[test]
fn divided_triangles_stay_closed() {
    let solid = cube(10.0, 10.0, 10.0);
    let mesh = Mesh::from_solid(&solid);
    let deep = Paint::Split {
        corner: 1,
        children: vec![
            plain(3),
            Paint::Split { corner: 2, children: vec![plain(0), plain(3), plain(0)] },
            Paint::Split { corner: 0, children: vec![plain(3), plain(0)] },
            plain(0),
        ],
    };
    let mut paints = vec![plain(0); mesh.tris.len()];
    paints[0] = deep;
    paints[5] = Paint::Split { corner: 0, children: vec![plain(3), plain(0)] };
    let out = divide(mesh, paints);
    assert!(watertight(&out));
    near(out.signed_volume(), 1000.0, 1e-9);
    // A quarter, half a quarter's half and half a quarter; then half the other.
    near(area(&out, 3), 50.0 * (0.25 + 0.0625 + 0.125) + 25.0, 1e-9);
    let (solid, notes) = out.into_solid().unwrap();
    assert!(notes.is_empty());
    near(area(&Mesh::from_solid(&solid), 3), 46.875, 1e-9);
}

#[test]
fn cutting_keeps_paint() {
    let solid = painted(&cube(20.0, 20.0, 20.0), |p| if p.x > 9.9 { 4 } else { 0 });
    near(area(&Mesh::from_solid(&solid), 4), 400.0, 1e-9);
    let seam = Seam { origin: DVec3::Z * 5.0, rotation: glam::DQuat::IDENTITY };
    let joint = Joint { kind: JointKind::Pegs, ..Default::default() };
    let made = cut(&solid, &seam, &joint, &[glam::DVec2::ZERO]).unwrap();
    let areas = [&made.above, &made.below].map(|s| area(&Mesh::from_solid(s), 4));
    near(areas[0].min(areas[1]), 100.0, 1e-6);
    near(areas[0].max(areas[1]), 300.0, 1e-6);
}

#[test]
fn files_keep_paint_and_read_filaments() {
    let solid = painted(&cube(10.0, 10.0, 10.0), |p| if p.z > 4.9 { 5 } else { 0 });
    let path = std::env::temp_dir().join(format!("seamcutter-paint-{}.3mf", std::process::id()));
    let mut part = Part::new("Box", Mesh::from_solid(&solid));
    part.settings.push(("extruder".into(), "2".into()));
    write_3mf(&path, &[part], &[]).unwrap();
    let back = load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(back.notes.is_empty(), "{:?}", back.notes);
    assert!(back.filaments.is_empty());
    near(area(&back.parts[0].mesh, 5), 100.0, 1e-9);
}

#[test]
fn split_by_color() {
    let solid = painted(&cube(20.0, 20.0, 20.0), |p| if p.z > 9.9 { 5 } else { 0 });
    let block = |own| Colored { solid: solid.clone(), own };
    let made = split(&[block(4)], 2.0);
    assert_eq!(made.iter().map(|m| m.0).collect::<Vec<_>>(), [4, 5]);
    // Thinning the mesh moves surfaces by up to 0.002 mm.
    near(made[0].1.volume() + made[1].1.volume(), 8000.0, 0.5);
    // Its sides slope in at the edges, where the two colors meet.
    let v = made[1].1.volume();
    assert!((600.0..800.0).contains(&v), "{v}");
    assert!(made.iter().all(|m| watertight(&Mesh::from_solid(&m.1))));
    near(made[0].1.intersection(&made[1].1).volume(), 0.0, 0.1);

    // The same filament in two parts becomes one piece.
    let beside = cube(20.0, 20.0, 20.0).translate(Vec3::new(20.0, 0.0, 0.0));
    let made = split(&[block(4), Colored { solid: beside, own: 5 }], 2.0);
    assert_eq!(made.len(), 2);
    assert_eq!(made[0].0, 5);
}

#[test]
fn thin_walls_keep_both_colors() {
    let wall = Manifold::cube(Vec3::new(40.0, 40.0, 1.0), true).refine_to_length(2.0);
    let wall = painted(&wall, |p| if p.z > 0.49 { 2 } else { 0 });
    let made = split(&[Colored { solid: wall, own: 1 }], 3.0);
    let part = made[1].1.volume() / 1600.0;
    assert!((0.4..0.55).contains(&part), "{part}");
}
