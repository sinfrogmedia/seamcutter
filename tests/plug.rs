//! Pieces that plug into the model.

mod common;
use common::*;
use glam::{DVec2, DVec3};
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use seamcutter::around::{Loop, Paths, Skin, join};
use seamcutter::files;
use seamcutter::mesh::{Mesh, dv, mv, sweep};
use seamcutter::paint::Colored;
use seamcutter::plug::*;
use std::f64::consts::{PI, TAU};

const PLUG: Plug = Plug { depth: 4.0, taper: 0.8, gap: 0.15, flip: false };

fn ball(r: f64) -> Skin {
    Skin::new(Manifold::sphere(r, 128))
}

fn at(x: f64, y: f64, z: f64) -> DVec3 {
    DVec3::new(x, y, z)
}

/// Places on the surface straight below the points of a flat shape.
fn on_top(skin: &Skin, shape: &[DVec2]) -> Vec<DVec3> {
    shape.iter().map(|p| skin.hit(p.extend(500.0), p.extend(0.0)).unwrap().0).collect()
}

/// Cuts, and checks what has to be true of every result.
#[track_caller]
fn sound(skin: &Skin, line: &Loop, plug: &Plug) -> Plugged {
    let made = cut(skin, line, plug).unwrap();
    let whole = skin.solid.volume();
    let (piece, body) = (made.piece.volume(), made.body.volume());
    assert!(piece > 1.0 && piece < body, "{piece} {body}");
    near(overlap(&made.piece, &made.body), 0.0, 1e-3);
    for half in [&made.piece, &made.body] {
        assert!(watertight(&Mesh::from_solid(half)));
        near(half.difference(&skin.solid).volume(), 0.0, whole * 1e-6 + 1e-3);
        assert!(!half.has_self_intersections());
    }
    // All that is gone is the space around the peg.
    let gone = skin.solid.difference(&made.piece).difference(&made.body).volume();
    near(piece + body + gone, whole, whole * 1e-6 + 1e-2);
    let side = line.length() * plug.depth * plug.gap * 1.6 + 1.0;
    let floor = {
        let way = way_in(skin, line);
        let (u, v) = way.any_orthonormal_pair();
        let n = line.points.len();
        let flat = |i: usize| DVec2::new(line.points[i % n].dot(u), line.points[i % n].dot(v));
        (0..n).map(|i| flat(i).perp_dot(flat(i + 1))).sum::<f64>().abs() / 2.0 * plug.gap * 1.3
    };
    assert!(gone < side + floor, "{gone} is lost, not {side} + {floor}");
    if plug.taper <= 1.0 {
        assert!(made.warnings.is_empty(), "{:?}", made.warnings);
        slides(&made, -way_in(skin, line));
    }
    made
}

/// Nothing is in the way of the piece while it moves out.
#[track_caller]
fn slides(made: &Plugged, out: DVec3) {
    near(sweep(&made.piece, out * 60.0).intersection(&made.body).volume(), 0.0, 0.05);
}

fn filaments(solid: &Manifold) -> Vec<u8> {
    let mut used = Mesh::from_solid(solid).paint;
    used.sort_unstable();
    used.dedup();
    used
}

fn load(name: &str) -> Skin {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name);
    let parts: Vec<Colored> = files::load(&path)
        .unwrap()
        .parts
        .into_iter()
        .enumerate()
        .map(|(i, p)| Colored { solid: p.mesh.into_solid().unwrap().0, own: i as u8 + 1 })
        .collect();
    Skin::new(join(&parts))
}

#[test]
fn an_eye_comes_out_of_a_ball() {
    let skin = ball(20.0);
    let out = at(0.3, -1.0, 0.4).normalize();
    let ring = circle(&skin, out * 20.0, out, 6.0, 48).unwrap();
    assert_eq!(ring.len(), 48);
    for p in &ring {
        near(p.length(), 20.0, 0.05);
        near(p.cross(out).length(), 6.0, 0.1);
    }
    let line = lay(&skin, &ring);
    near(line.length(), TAU * 6.0, 0.3);
    near(way_in(&skin, &line).dot(-out), 1.0, 1e-3);
    for taper in [1.0, 0.8, 0.3] {
        let made = sound(&skin, &line, &Plug { taper, ..PLUG });
        // A cap, and a frustum below it.
        let high = 20.0 - (400.0f64 - 36.0).sqrt();
        let cap = PI * high * high * (60.0 - high) / 3.0;
        let r = 6.0 * taper;
        let peg = PI * 4.0 / 3.0 * (36.0 + 6.0 * r + r * r);
        near(made.piece.volume(), cap + peg, (cap + peg) * 0.03);
    }
}

#[test]
fn a_traced_line_works_too() {
    let skin = ball(20.0);
    let ring = circle(&skin, at(0.0, 0.0, 20.0), DVec3::Z, 7.0, 24).unwrap();
    let line = Paths::new(&skin.solid).trace(&ring, true);
    sound(&skin, &line, &PLUG);
}

#[test]
fn a_badge_comes_off_a_flat_side() {
    let skin = Skin::new(cube(60.0, 40.0, 20.0));
    // Straight sides, and too few triangles below it to tell its sides apart.
    let square = circle(&skin, at(5.0, 0.0, 10.0), DVec3::Z, 8.0, 4).unwrap();
    let line = lay(&skin, &square);
    near(way_in(&skin, &line).z, -1.0, 1e-6);
    for (taper, share) in [(1.0, 1.0), (0.5, 7.0 / 12.0)] {
        let made = sound(&skin, &line, &Plug { taper, ..PLUG });
        near(made.piece.volume(), 128.0 * 4.0 * share, 128.0 * 4.0 * share * 0.06);
        // It shows the whole badge at the top.
        near(made.piece.bounding_box().max.z, 10.0, 1e-6);
        near(made.piece.bounding_box().min.z, 6.0, 1e-6);
        near(made.body.volume() + made.piece.volume(), 48000.0, 130.0);
    }
}

#[test]
fn the_gap_is_all_round() {
    let skin = Skin::new(cube(60.0, 40.0, 20.0));
    let line = lay(&skin, &circle(&skin, at(0.0, 0.0, 10.0), DVec3::Z, 8.0, 64).unwrap());
    for taper in [1.0, 0.6] {
        let made = sound(&skin, &line, &Plug { gap: 0.4, taper, ..PLUG });
        near(made.piece.min_gap(&made.body, 2.0), 0.4, 0.03);
        // Moved by the gap it touches at the bottom, and no sooner.
        let down = |by: f64| made.piece.translate(Vec3::new(0.0, 0.0, -by));
        near(overlap(&down(0.36), &made.body), 0.0, 1e-3);
        assert!(overlap(&down(0.5), &made.body) > 5.0);
    }
}

#[test]
fn lines_that_are_not_convex() {
    let plate = Skin::new(cube(70.0, 70.0, 16.0));
    let round = ball(45.0);
    let star: Vec<DVec2> = (0..10)
        .map(|i| DVec2::from_angle(TAU * i as f64 / 10.0) * if i % 2 == 0 { 16.0 } else { 8.0 })
        .collect();
    // A crescent, whose middle is not even inside it.
    let mut moon: Vec<DVec2> =
        (0..=16).map(|i| DVec2::from_angle(PI * i as f64 / 12.0) * 16.0).collect();
    moon.extend((0..=16).rev().map(|i| DVec2::from_angle(PI * i as f64 / 12.0) * 8.0));
    for skin in [&plate, &round] {
        for shape in [&star, &moon] {
            let line = lay(skin, &on_top(skin, shape));
            for taper in [1.0, 0.5] {
                sound(skin, &line, &Plug { taper, ..PLUG });
            }
        }
    }
}

/// A head on a neck, with a hat that is wider than the head.
fn hatted() -> Skin {
    let head = Manifold::sphere(15.0, 96);
    let neck = Manifold::cylinder(30.0, 7.0, 7.0, 64).translate(Vec3::new(0.0, 0.0, -40.0));
    let brim = Manifold::cylinder(2.0, 22.0, 22.0, 96).translate(Vec3::new(0.0, 0.0, 7.0));
    let top = Manifold::cylinder(14.0, 12.0, 10.0, 96).translate(Vec3::new(0.0, 0.0, 8.0));
    Skin::new(head.union(&neck).union(&brim).union(&top))
}

#[test]
fn a_hat_comes_off_with_all_of_it() {
    let skin = hatted();
    // Just below the brim.
    let ring: Vec<DVec3> = (0..24)
        .map(|i| DVec2::from_angle(TAU * i as f64 / 24.0))
        .map(|d| {
            let way = at(d.x, d.y, 0.0);
            skin.hit(way * 100.0 + DVec3::Z * 6.0, DVec3::Z * 6.0).unwrap().0
        })
        .collect();
    let line = lay(&skin, &ring);
    near(way_in(&skin, &line).z, -1.0, 1e-3);
    let made = sound(&skin, &line, &PLUG);
    let b = made.piece.bounding_box();
    near(b.max.x, 22.0, 0.1);
    near(b.max.z, 22.0, 0.01);
    near(b.min.z, 2.0, 0.1);
    // The other way round the peg stands on the head.
    let made = sound(&skin, &line, &Plug { flip: true, ..PLUG });
    near(made.piece.bounding_box().min.z, 5.8, 0.1);
    near(made.body.bounding_box().max.z, 10.0, 0.1);
}

#[test]
fn a_straight_post_keeps_a_wall() {
    let skin = Skin::new(Manifold::cylinder(60.0, 10.0, 10.0, 96));
    let loops = around_limb(&skin, at(-15.0, -10.0, 45.0), at(15.0, -10.0, 45.0), DVec3::Y, 32);
    let line = lay(&skin, &loops.unwrap());
    for flip in [false, true] {
        let made = sound(&skin, &line, &Plug { taper: 1.0, flip, ..PLUG });
        assert!(way_in(&skin, &line).z < -0.999);
        // The pocket leaves 0.8 mm at the side, and the gap.
        let (has, z) = if flip { (&made.body, 47.0) } else { (&made.piece, 43.0) };
        near(has.slice(z).area(), PI * 9.05 * 9.05, 8.0);
        let (has, z) = if flip { (&made.piece, 47.0) } else { (&made.body, 43.0) };
        near(has.slice(z).area(), PI * (100.0 - 9.2 * 9.2), 8.0);
    }
}

#[test]
fn a_hollow_place_and_a_bulging_eye() {
    // An eyeball in a socket: the line runs along the crease.
    let head = Manifold::sphere(30.0, 128)
        .difference(&Manifold::sphere(9.0, 96).translate(Vec3::new(0.0, 0.0, 31.0)));
    let eye = Manifold::sphere(7.0, 96).translate(Vec3::new(0.0, 0.0, 27.0));
    let skin = Skin::new(head.union(&eye));
    let shape: Vec<DVec2> =
        (0..32).map(|i| DVec2::from_angle(TAU * i as f64 / 32.0) * 6.3).collect();
    let line = lay(&skin, &on_top(&skin, &shape));
    let made = sound(&skin, &line, &PLUG);
    near(made.piece.bounding_box().max.z, 34.0, 0.01);
    // A line across a bowl, where the surface is far below the film.
    let bowl = Skin::new(
        cube(50.0, 50.0, 30.0)
            .difference(&Manifold::sphere(20.0, 128).translate(Vec3::new(0.0, 0.0, 25.0))),
    );
    let shape: Vec<DVec2> =
        (0..32).map(|i| DVec2::from_angle(TAU * i as f64 / 32.0) * 9.0).collect();
    let line = lay(&bowl, &on_top(&bowl, &shape));
    let made = sound(&bowl, &line, &PLUG);
    // It is as thick in the middle as at the sides.
    let up = made.piece.ray_cast(mv(at(0.1, 0.1, -20.0)), mv(at(0.1, 0.1, 20.0)));
    near((dv(up[1].position) - dv(up[0].position)).z, 4.0, 0.5);
}

#[test]
fn too_deep_says_what_fits() {
    let skin = Skin::new(cube(60.0, 40.0, 6.0));
    let line = lay(&skin, &circle(&skin, at(0.0, 0.0, 3.0), DVec3::Z, 8.0, 48).unwrap());
    let deep = |depth: f64| cut(&skin, &line, &Plug { depth, taper: 1.0, ..PLUG });
    let error = deep(8.0).err().unwrap();
    // 6 mm, less the wall, the gap and the sag of the film.
    let most: f64 = error.split(' ').find_map(|w| w.parse().ok()).expect(&error);
    assert!((4.5..=5.1).contains(&most), "{error}");
    sound(&skin, &line, &Plug { depth: most, taper: 1.0, ..PLUG });
    assert!(deep(most + 0.2).is_err());
    // Nothing fits in a sheet, nor a pocket in a flat badge.
    let sheet = Skin::new(cube(60.0, 40.0, 1.2));
    let line = lay(&sheet, &circle(&sheet, at(0.0, 0.0, 0.6), DVec3::Z, 8.0, 48).unwrap());
    assert!(cut(&sheet, &line, &PLUG).err().unwrap().contains("too thin"));
    let line = lay(&skin, &circle(&skin, at(0.0, 0.0, 3.0), DVec3::Z, 8.0, 48).unwrap());
    let error = cut(&skin, &line, &Plug { depth: 2.0, flip: true, ..PLUG }).err().unwrap();
    assert!(error.contains("too thin"), "{error}");
}

#[test]
fn near_an_edge_the_peg_moves_in() {
    let skin = Skin::new(cube(60.0, 40.0, 20.0));
    // Its rim is 0.3 mm from the side.
    let line = lay(&skin, &circle(&skin, at(21.7, 0.0, 10.0), DVec3::Z, 8.0, 64).unwrap());
    let made = sound(&skin, &line, &Plug { taper: 1.0, ..PLUG });
    let low = made.piece.trim_by_plane(Vec3::new(0.0, 0.0, -1.0), -8.0);
    assert!(low.bounding_box().max.x < 30.0 - 0.85, "{:?}", low.bounding_box());
    near(low.bounding_box().min.x, 13.7, 0.1);
    // Over the edge there is no surface to lay it on.
    assert!(circle(&skin, at(25.0, 0.0, 10.0), DVec3::Z, 8.0, 64).is_err());
}

#[test]
fn a_wide_foot_warns() {
    let skin = Skin::new(cube(60.0, 40.0, 20.0));
    let line = lay(&skin, &circle(&skin, at(0.0, 0.0, 10.0), DVec3::Z, 8.0, 48).unwrap());
    let made = sound(&skin, &line, &Plug { taper: 1.2, ..PLUG });
    assert_eq!(made.warnings.len(), 1);
    near(made.piece.bounding_box().max.x, 9.6, 0.1);
}

#[test]
fn limbs_of_a_figure() {
    let skin = load("figure.stl");
    // Across the arm on the left, as seen from the front.
    let front = |x: f64, z: f64| at(x, -60.0, z);
    let ring = around_limb(&skin, front(-105.0, 130.0), front(-62.0, 130.0), DVec3::Y, 40).unwrap();
    assert_eq!(ring.len(), 40);
    assert!(ring.iter().all(|p| (-105.0..-62.0).contains(&p.x) && (p.z - 130.0).abs() < 1e-6));
    let line = lay(&skin, &ring);
    let made = sound(&skin, &line, &PLUG);
    assert!(made.piece.bounding_box().max.z < 135.0);
    // A leg, with the other one beside it.
    let ring = around_limb(&skin, front(-62.0, 40.0), front(-2.0, 40.0), DVec3::Y, 40).unwrap();
    assert!(ring.iter().all(|p| p.x < 0.0));
    // Seen from the side, the arm is in front of the body and the other arm.
    let side = |y: f64| at(-200.0, y, 130.0);
    let ring = around_limb(&skin, side(30.0), side(-30.0), DVec3::X, 40).unwrap();
    assert!(ring.iter().all(|p| p.x < -60.0), "{ring:?}");
    // The body is far wider than this stroke, and there is nothing up there.
    assert!(around_limb(&skin, front(-10.0, 150.0), front(10.0, 150.0), DVec3::Y, 40).is_err());
    assert!(around_limb(&skin, front(-10.0, 900.0), front(10.0, 900.0), DVec3::Y, 40).is_err());
}

#[test]
fn painted_parts_keep_their_colors() {
    let skin = load("figure parts.3mf");
    assert_eq!(filaments(&skin.solid), [1, 2]);
    // An ear, which is all of the head's color; the peg goes into the head.
    let center = skin.hit(at(0.0, -200.0, 258.0), at(0.0, 0.0, 258.0)).unwrap();
    let line = lay(&skin, &circle(&skin, center.0, center.1, 9.0, 48).unwrap());
    let made = sound(&skin, &line, &PLUG);
    // Inner faces have no filament of their own.
    assert_eq!(filaments(&made.piece), [0, 2]);
    assert_eq!(filaments(&made.body), [0, 1, 2]);
    // The outside has as much of each color as before.
    let areas = |solids: &[&Manifold], n: u8| -> f64 {
        solids
            .iter()
            .map(|s| Mesh::from_solid(s))
            .map(|m| (0..m.tris.len()).filter(|&t| m.paint[t] == n).map(|t| m.area(t)).sum::<f64>())
            .sum()
    };
    for n in [1, 2] {
        let before = areas(&[&skin.solid], n);
        near(areas(&[&made.piece, &made.body], n), before, 12.0);
    }
}

#[test]
fn the_drawing_shows_the_peg() {
    let skin = ball(20.0);
    let line = lay(&skin, &circle(&skin, at(0.0, 0.0, 20.0), DVec3::Z, 6.0, 48).unwrap());
    let lines = outline(&skin, &line, &PLUG);
    assert!(lines.len() > 50);
    let low = lines.iter().flatten().map(|p| p.z).fold(f64::INFINITY, f64::min);
    let made = cut(&skin, &line, &PLUG).unwrap();
    near(low, made.piece.bounding_box().min.z, 0.02);
    // A depth that is too much is still drawn.
    assert!(!outline(&skin, &line, &Plug { depth: 60.0, ..PLUG }).is_empty());
}

#[test]
fn lines_that_make_no_piece() {
    let skin = ball(20.0);
    let empty = Loop::default();
    assert!(cut(&skin, &empty, &PLUG).is_err());
    assert!(outline(&skin, &empty, &PLUG).is_empty());
    way_in(&skin, &empty);
    way_in(&skin, &lay(&skin, &[]));
    lay(&skin, &[DVec3::Z * 20.0; 5]);
    // Around a handle there is more than one way to hang on.
    let ring = Skin::new(Manifold::revolve(
        &vec![(0..32)
            .map(|i| DVec2::from_angle(TAU * i as f64 / 32.0) * 5.0)
            .map(|p| manifold_rust::linalg::Vec2::new(p.x + 20.0, p.y))
            .collect()],
        64,
        360.0,
    ));
    let around = around_limb(&ring, at(12.0, 0.5, 30.0), at(28.0, 0.5, 30.0), -DVec3::Z, 24);
    let error = cut(&ring, &lay(&ring, &around.unwrap()), &PLUG).err().unwrap();
    assert!(error.contains("hangs on"), "{error}");
}

#[test]
fn slanted_lines_and_creases() {
    // Slanted around a wide leg, where the peg has to be narrower than the line.
    let skin = Skin::new(Manifold::cylinder(110.0, 26.0, 20.0, 96));
    let ring = around_limb(&skin, at(-40.0, -40.0, 60.0), at(40.0, -40.0, 82.0), DVec3::Y, 40);
    sound(&skin, &lay(&skin, &ring.unwrap()), &Plug { taper: 1.0, ..PLUG });
    // Where two balls meet the line goes down into the crease and up again.
    let balls = Manifold::sphere(20.0, 96)
        .union(&Manifold::sphere(14.0, 96).translate(Vec3::new(24.0, 0.0, 6.0)));
    let skin = Skin::new(balls);
    let (from, to) = (at(26.0, -60.0, 24.0), at(10.0, 0.0, 4.0));
    let (center, _) = skin.hit(from, to).unwrap();
    let out = (from - to).normalize();
    for radius in [3.0, 6.0] {
        let line = lay(&skin, &circle(&skin, center, out, radius, 48).unwrap());
        for taper in [1.0, 0.6] {
            sound(&skin, &line, &Plug { depth: 3.0, taper, ..PLUG });
        }
    }
}

#[test]
fn slits_deep_inside_are_no_harm() {
    // Joined parts often leave such a sheet of air between them.
    let slit = cube(20.0, 20.0, 0.1).translate(Vec3::new(0.0, 0.0, 7.0));
    let skin = Skin::new(cube(60.0, 40.0, 20.0).difference(&slit));
    let line = lay(&skin, &circle(&skin, at(0.0, 0.0, 10.0), DVec3::Z, 6.0, 48).unwrap());
    let made = cut(&skin, &line, &PLUG).unwrap();
    near(made.piece.bounding_box().min.z, 6.0, 1e-6);
    near(overlap(&made.piece, &made.body), 0.0, 1e-3);
    // A real hollow would be broken into.
    let hollow = cube(20.0, 20.0, 3.0).translate(Vec3::new(0.0, 0.0, 5.0));
    let skin = Skin::new(cube(60.0, 40.0, 20.0).difference(&hollow));
    let error = cut(&skin, &line, &PLUG).err().unwrap();
    assert!(error.contains("2.5 mm"), "{error}");
}
