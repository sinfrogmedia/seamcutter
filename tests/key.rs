//! Keys placed by hand on a seam.

mod common;
use common::*;
use glam::DVec3;
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use seamcutter::cut::{Joint, JointKind, cut};
use seamcutter::key::*;
use seamcutter::mesh::{Mesh, sweep};
use std::f64::consts::PI;

const KEY: Key = Key {
    shape: KeyShape::Box,
    at: DVec3::ZERO,
    up: DVec3::Z,
    turn: 0.0,
    size: [6.0, 10.0],
    depth: 5.0,
    taper: 1.0,
    gap: 0.2,
    flip: false,
    loose: false,
};

/// A block of 40 x 40 x 40 mm, cut in half.
fn halves() -> (Manifold, Manifold) {
    let plain = Joint { kind: JointKind::Plain, ..Default::default() };
    let made = cut(&cube(40.0, 40.0, 40.0), &flat(0.0), &plain, &[]).unwrap();
    (made.above, made.below)
}

fn add(key: Key) -> Keyed {
    let (above, below) = halves();
    apply(vec![above], vec![below], &[key]).unwrap()
}

#[track_caller]
fn sound(made: &Keyed) {
    for a in made.above.iter().chain(&made.below).chain(&made.loose) {
        assert!(watertight(&Mesh::from_solid(a)));
    }
    for a in &made.above {
        for b in made.below.iter().chain(&made.loose) {
            near(overlap(a, b), 0.0, 1e-3);
        }
    }
    for l in &made.loose {
        made.below.iter().for_each(|b| near(overlap(l, b), 0.0, 1e-3));
    }
}

#[test]
fn each_shape_has_its_volume() {
    let areas = [
        (KeyShape::Box, 60.0),
        (KeyShape::Round, PI * 3.0 * 5.0),
        // Six corners over the width, two flats along the length.
        (KeyShape::Hex, 0.75 * 6.0 * 10.0),
    ];
    for (shape, area) in areas {
        for taper in [1.0, 0.5] {
            let made = add(Key { shape, taper, turn: 30.0, ..KEY });
            sound(&made);
            assert!(made.warnings.is_empty(), "{:?}", made.warnings);
            let whole = area * 5.0 / 3.0 * (1.0 + taper + taper * taper);
            near(made.below[0].volume() - 32000.0, whole, whole * 0.01);
            assert!(32000.0 - made.above[0].volume() > whole);
            let up = made.above[0].translate(Vec3::new(0.0, 0.0, 0.2));
            near(made.below[0].min_gap(&up, 1.0), 0.2, 0.05);
            // The other half lifts straight off.
            let lifted = sweep(&made.above[0], DVec3::Z * 20.0);
            near(overlap(&lifted, &made.below[0]), 0.0, 1e-3);
        }
    }
}

#[test]
fn a_flipped_key_stands_above() {
    let made = add(Key { flip: true, ..KEY });
    sound(&made);
    near(made.above[0].volume(), 32300.0, 0.1);
    near(made.above[0].bounding_box().min.z, -5.0, 1e-9);
    near(made.below[0].volume(), 32000.0 - 6.4 * 10.4 * 5.2, 0.1);
}

#[test]
fn a_loose_key_goes_into_both() {
    let made = add(Key { loose: true, taper: 0.8, ..KEY });
    sound(&made);
    assert_eq!(made.loose.len(), 1);
    let b = made.loose[0].bounding_box();
    near(b.max.z - b.min.z, 10.0, 1e-9);
    near(b.max.x - b.min.x, 6.0, 1e-9);
    near(made.above[0].volume(), made.below[0].volume(), 0.1);
    assert!(made.above[0].volume() < 32000.0 - made.loose[0].volume() / 2.0);
}

#[test]
fn it_fuses_on_a_curved_seam() {
    // A ball in a block: the seam falls away below the key.
    let ball = Manifold::sphere(15.0, 96);
    let shell = cube(50.0, 50.0, 50.0).difference(&ball);
    let key = Key { at: DVec3::Z * 15.0, size: [10.0, 10.0], ..KEY };
    let made = apply(vec![shell], vec![ball.clone()], &[key]).unwrap();
    sound(&made);
    assert_eq!(made.below[0].decompose().len(), 1);
    // No space is left under its corners.
    let foot = cube(9.9, 9.9, 3.0).translate(Vec3::new(0.0, 0.0, 14.5));
    near(foot.difference(&made.below[0]).volume(), 0.0, 1e-3);
}

#[test]
fn it_joins_the_part_it_stands_on_most() {
    let (above, below) = halves();
    let x = Vec3::new(1.0, 0.0, 0.0);
    let (right, left) = below.split_by_plane(x, -1.0);
    let (up_right, up_left) = above.split_by_plane(x, 2.0);
    let before = [&left, &right, &up_left, &up_right].map(|s| s.volume());
    let made = apply(vec![up_left, up_right], vec![left, right], &[KEY]).unwrap();
    sound(&made);
    let after = [&made.below, &made.above].map(|s| [s[0].volume(), s[1].volume()]).concat();
    near(after[0], before[0], 1e-6);
    near(after[1] - before[1], 300.0, 0.1);
    near(overlap(&made.below[0], &made.below[1]), 0.0, 1e-3);
    // Both parts above have some of the socket.
    assert!(after[2] < before[2] - 100.0 && after[3] < before[3] - 20.0);
}

#[test]
fn several_keys_and_colors() {
    let (above, below) = halves();
    let painted = |s: &Manifold, n: u8| {
        let mut mesh = Mesh::from_solid(s);
        mesh.paint = vec![n; mesh.tris.len()];
        Manifold::from_mesh_gl64(&mesh.to_gl())
    };
    let keys = [
        Key { at: DVec3::new(-10.0, 0.0, 0.0), ..KEY },
        Key { at: DVec3::new(10.0, 0.0, 0.0), flip: true, ..KEY },
        Key { at: DVec3::new(0.0, 12.0, 0.0), loose: true, ..KEY },
    ];
    let made = apply(vec![painted(&above, 3)], vec![painted(&below, 5)], &keys).unwrap();
    sound(&made);
    assert!(made.warnings.is_empty(), "{:?}", made.warnings);
    for (solid, n) in [(&made.above[0], 3), (&made.below[0], 5)] {
        let mesh = Mesh::from_solid(solid);
        assert!(mesh.paint.contains(&0) && mesh.paint.contains(&n));
        assert!(mesh.paint.iter().all(|p| [0, n].contains(p)));
    }
    // Too close together, and one that hangs in the air.
    let (above, below) = halves();
    let keys = [KEY, Key { at: DVec3::X * 4.0, ..KEY }, Key { at: DVec3::X * 90.0, ..KEY }];
    let made = apply(vec![above], vec![below], &keys).unwrap();
    assert_eq!(made.warnings.len(), 2, "{:?}", made.warnings);
}

#[test]
fn problems_are_found() {
    let solid = cube(40.0, 40.0, 20.0);
    let check = |key: Key| problem(&solid, &key, 1.0);
    assert_eq!(check(KEY), None);
    assert_eq!(check(Key { depth: 8.7, ..KEY }), None);
    assert!(check(Key { depth: 9.5, ..KEY }).unwrap().contains("8.8 mm"));
    assert!(check(Key { depth: 9.5, flip: true, ..KEY }).unwrap().contains("8.8 mm"));
    let high = Key { at: DVec3::Z * 5.0, ..KEY };
    assert!(check(high).unwrap().contains("3.8 mm"));
    // The other way there is room.
    assert_eq!(check(Key { flip: true, ..high }), None);
    assert!(check(Key { loose: true, ..high }).is_some());
    assert!(check(Key { at: DVec3::Z * 30.0, ..KEY }).unwrap().contains("inside"));
    // 3 mm wide on each side, with the gap and the wall.
    assert_eq!(check(Key { at: DVec3::X * 15.7, ..KEY }), None);
    assert!(check(Key { at: DVec3::X * 15.9, ..KEY }).unwrap().contains("close"));
    assert!(check(Key { at: DVec3::X * 15.7, turn: 90.0, ..KEY }).is_some());
    // A narrower tip fits where the solid tapers.
    let cone = Manifold::cylinder(20.0, 12.0, 6.0, 96);
    let key = Key { at: DVec3::Z * 2.0, size: [16.0, 16.0], shape: KeyShape::Round, ..KEY };
    let key = Key { depth: 10.0, ..key };
    assert!(problem(&cone, &key, 1.0).is_some());
    assert_eq!(problem(&cone, &Key { taper: 0.6, ..key }, 1.0), None);
}

#[test]
fn the_drawing_has_its_size() {
    for shape in [KeyShape::Box, KeyShape::Round, KeyShape::Hex] {
        let lines = outline(&Key { shape, at: DVec3::X, ..KEY });
        let points = || lines.iter().flatten();
        near(points().map(|p| p.z).fold(f64::MIN, f64::max), 5.0, 1e-9);
        near(points().map(|p| p.z).fold(f64::MAX, f64::min), 0.0, 1e-9);
        near(points().map(|p| p.x).fold(f64::MIN, f64::max), 1.0 + 3.0, 1e-9);
        near(points().map(|p| p.y).fold(f64::MIN, f64::max), 5.0, 1e-9);
        assert!((12..=60).contains(&lines.len()));
    }
}
