//! Finding where a line meets a model.

mod common;
use common::*;
use glam::DVec3;
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use seamcutter::mesh::{Mesh, dv, mv};
use seamcutter::pick::Picker;

/// The same mix of directions every time.
fn numbers() -> impl FnMut() -> f64 {
    let mut state = 12345u64;
    move || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 40) as f64 / (1u64 << 24) as f64 * 2.0 - 1.0
    }
}

#[test]
fn hits_the_nearest_side_of_a_box() {
    let picker = Picker::new(&Mesh::from_solid(&cube(10.0, 20.0, 30.0)));
    let hit = picker.hit(DVec3::new(2.0, 3.0, 65.0), DVec3::new(2.0, 3.0, -35.0)).unwrap();
    near(hit.t, 0.5, 1e-12);
    near(hit.point.distance(DVec3::new(2.0, 3.0, 15.0)), 0.0, 1e-9);
    near(hit.normal.distance(DVec3::Z), 0.0, 1e-12);
    // From inside, the way out still points out.
    let hit = picker.hit(DVec3::new(1.0, 2.0, 3.0), DVec3::new(-9.0, 2.0, 3.0)).unwrap();
    near(hit.point.x, -5.0, 1e-9);
    near(hit.normal.x, -1.0, 1e-12);
    // Too short, past it, and no line at all.
    let p = DVec3::new(0.0, 0.0, 20.0);
    assert!(picker.hit(p, DVec3::new(0.0, 0.0, 16.0)).is_none());
    assert!(picker.hit(p, DVec3::new(50.0, 0.0, 20.0)).is_none());
    assert!(picker.hit(p, p).is_none());
    // Along an edge between two triangles, or right into a corner.
    for x in [-5.0, -2.5, 0.0, 2.5, 5.0] {
        let from = DVec3::new(x, x * 2.0, 40.0);
        near(picker.hit(from, from - DVec3::Z * 80.0).unwrap().point.z, 15.0, 1e-9);
    }
}

#[test]
fn an_empty_mesh_is_never_hit() {
    assert!(Picker::new(&Mesh::default()).hit(DVec3::ZERO, DVec3::X).is_none());
}

#[test]
fn agrees_with_the_geometry_library() {
    let solid = Manifold::sphere(10.0, 64)
        .difference(&Manifold::cylinder(40.0, 4.0, 4.0, 48).translate(Vec3::new(1.0, 2.0, -20.0)))
        .union(&cube(3.0, 30.0, 3.0));
    let mesh = Mesh::from_solid(&solid);
    let picker = Picker::new(&mesh);
    let mut next = numbers();
    let mut met = 0;
    for _ in 0..3000 {
        let mut point = || DVec3::new(next(), next(), next()) * 18.0;
        let (from, to) = (point(), point());
        let want = solid.ray_cast(mv(from), mv(to)).into_iter().next();
        let hit = picker.hit(from, to);
        assert_eq!(hit.is_some(), want.is_some(), "{from} {to}");
        if let (Some(hit), Some(want)) = (hit, want) {
            met += 1;
            near(hit.t, want.distance, 1e-9);
            near(hit.normal.distance(dv(want.normal)), 0.0, 1e-6);
            near(hit.point.distance(from.lerp(to, hit.t)), 0.0, 1e-9);
            let [a, b, c] = mesh.tris[hit.tri].map(|i| mesh.verts[i as usize]);
            near((hit.point - a).dot((b - a).cross(c - a).normalize()), 0.0, 1e-9);
        }
    }
    assert!(met > 500, "{met}");
}

#[test]
fn can_be_shared_between_threads() {
    fn shared<T: Send + Sync>() {}
    shared::<Picker>();
}
