#![allow(dead_code)]
use glam::{DQuat, DVec3};
use manifold_rust::{linalg::Vec3, manifold::Manifold};
use seamcutter::cut::{Joint, JointKind, Seam};
use seamcutter::mesh::Mesh;

pub fn cube(x: f64, y: f64, z: f64) -> Manifold {
    Manifold::cube(Vec3::new(x, y, z), true)
}

pub fn flat(z: f64) -> Seam {
    Seam { origin: DVec3::new(0.0, 0.0, z), rotation: DQuat::IDENTITY }
}

pub fn joint(kind: JointKind) -> Joint {
    Joint { kind, ..Default::default() }
}

pub fn overlap(a: &Manifold, b: &Manifold) -> f64 {
    a.intersection(b).volume()
}

/// Every edge must be walked once in each direction.
pub fn watertight(mesh: &Mesh) -> bool {
    let mut edges = std::collections::HashMap::new();
    for t in &mesh.tris {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_insert(0i32) += if a < b { 1 } else { -1 };
        }
    }
    !mesh.tris.is_empty() && edges.values().all(|n| *n == 0)
}

#[track_caller]
pub fn near(a: f64, b: f64, tolerance: f64) {
    assert!((a - b).abs() <= tolerance, "{a} is not within {tolerance} of {b}");
}
