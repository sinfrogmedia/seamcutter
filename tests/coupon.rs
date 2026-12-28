mod common;
use common::*;
use glam::{DQuat, DVec3};
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use seamcutter::check::inspect;
use seamcutter::coupon::{Fit, fit_test};
use seamcutter::mesh::Mesh;

const GAPS: [f64; 5] = [0.05, 0.1, 0.15, 0.2, 0.3];

fn bounds(s: &Manifold) -> (DVec3, DVec3) {
    Mesh::from_solid(s).bounds()
}

#[track_caller]
fn printable(made: &[(String, Manifold)]) {
    assert_eq!(made.len(), 2);
    let mut volume = 0.0;
    for (name, solid) in made {
        let mesh = Mesh::from_solid(solid);
        let r = inspect(&mesh, DQuat::IDENTITY, DVec3::splat(256.0), 0.4);
        near(mesh.bounds().0.z, 0.0, 1e-9);
        assert!(r.closed && watertight(&mesh), "{name}");
        assert_eq!(r.bodies, 1, "{name}");
        assert!(r.support < 1e-6, "{name} needs support: {}", r.support);
        assert!(r.contact > 40.0, "{name} hardly stands: {}", r.contact);
        assert!(r.size.max_element() < 180.0, "{name} is {}", r.size);
        // The thinnest pegs can't be helped.
        let tiny = r.size.min_element() < 2.0 || name.starts_with("Fit test p");
        assert!(r.thin < 1.0 || tiny, "{name} has thin walls: {}", r.thin);
        volume += solid.volume();
    }
    assert!(volume * 1.24e-3 < 15.0, "{} g", volume * 1.24e-3);
    near(overlap(&made[0].1, &made[1].1), 0.0, 1e-9);
}

/// Puts the piece in each socket, and pushes it sideways by a bit less and a
/// bit more than the gap.
#[track_caller]
fn slides_by_its_gap(plate: &Manifold, piece: &Manifold, places: &[DVec3], push: DVec3) {
    for (&place, &gap) in places.iter().zip(&GAPS) {
        let put = |by: f64| {
            let p = place + push * by;
            overlap(plate, &piece.translate(Vec3::new(p.x, p.y, p.z)))
        };
        assert!(put(0.0) < 1e-6 && put(gap * 0.97) < 1e-6, "{gap}: {} {}", put(0.0), put(gap * 0.97));
        assert!(put(gap + 0.03) > 1e-3, "{gap}: {}", put(gap + 0.03));
    }
}

/// Middles of the evenly spaced sockets along X.
fn middles(plate: &Manifold, edge: f64) -> Vec<f64> {
    let (lo, hi) = bounds(plate);
    let pitch = (hi.x - lo.x - edge) / GAPS.len() as f64;
    (0..GAPS.len()).map(|i| lo.x + edge / 2.0 + pitch * (i as f64 + 0.5)).collect()
}

fn over(piece: &Manifold) -> Manifold {
    // Upside down, middle over the origin and its foot's face at 0.
    let (lo, hi) = bounds(piece);
    piece
        .translate(Vec3::new(-(lo.x + hi.x) / 2.0, -(lo.y + hi.y) / 2.0, -2.0))
        .rotate(180.0, 0.0, 0.0)
}

#[test]
fn pegs() {
    let made = fit_test(&Fit::Peg { diameter: 5.0, depth: 6.0 }, &GAPS).unwrap();
    printable(&made);
    assert!(made[0].0.contains("0.05, 0.1, 0.15, 0.2, 0.3"), "{}", made[0].0);
    let top = bounds(&made[0].1).1.z;
    let places: Vec<_> = middles(&made[0].1, 2.0).iter().map(|x| DVec3::new(*x, 0.0, top)).collect();
    slides_by_its_gap(&made[0].1, &over(&made[1].1), &places, DVec3::X);
}

#[test]
fn recesses() {
    for slope in [0.0, 45.0, 60.0] {
        let made = fit_test(&Fit::Recess { depth: 2.0, slope }, &GAPS).unwrap();
        printable(&made);
        let top = bounds(&made[0].1).1.z;
        let places: Vec<_> =
            middles(&made[0].1, 2.0).iter().map(|x| DVec3::new(*x, 0.0, top)).collect();
        slides_by_its_gap(&made[0].1, &over(&made[1].1), &places, DVec3::X);
    }
}

#[test]
fn each_socket_has_its_dots() {
    let gaps = [0.1; 8];
    let plate = &fit_test(&Fit::Peg { diameter: 3.0, depth: 4.0 }, &gaps).unwrap()[0].1;
    let (lo, hi) = bounds(plate);
    // Just under the top, holes and dots are islands of nothing.
    let rings = plate.slice(hi.z - 0.3).to_polygons();
    let pitch = (hi.x - lo.x - 2.0) / 8.0;
    let mut dots = [0; 8];
    for ring in rings {
        let size = ring.iter().map(|p| p.x).fold(f64::MIN, f64::max)
            - ring.iter().map(|p| p.x).fold(f64::MAX, f64::min);
        if size < 2.0 {
            let x = ring.iter().map(|p| p.x).sum::<f64>() / ring.len() as f64;
            dots[((x - lo.x - 1.0) / pitch) as usize] += 1;
        }
    }
    assert_eq!(dots, [1, 2, 3, 4, 5, 6, 7, 8]);
}

#[test]
fn every_size_the_app_offers_makes_a_small_print() {
    let one = [0.15];
    let many = [0.0, 0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.4];
    for gaps in [&one[..], &GAPS, &many] {
        for (a, b) in [(0.5, 0.5), (1.0, 200.0), (20.0, 5.0), (100.0, 200.0)] {
            printable(&fit_test(&Fit::Peg { diameter: a, depth: b }, gaps).unwrap());
        }
        for depth in [0.5, 5.0, 50.0] {
            for slope in [0.0, 30.0, 60.0] {
                printable(&fit_test(&Fit::Recess { depth, slope }, gaps).unwrap());
            }
        }
    }
}

#[test]
fn more_than_a_small_print_can_hold() {
    let wide = [0.5, 0.6, 0.8, 1.0, 1.2, 1.5, 1.8, 2.0];
    printable(&fit_test(&Fit::Peg { diameter: 5.0, depth: 6.0 }, &wide).unwrap());
    let error = fit_test(&Fit::Recess { depth: 2.0, slope: 60.0 }, &wide).err().unwrap();
    assert!(error.contains("fewer or smaller gaps"), "{error}");
}

#[test]
fn nonsense_is_refused() {
    let peg = Fit::Peg { diameter: 5.0, depth: 6.0 };
    for gaps in [&[][..], &[0.1; 9], &[-0.1], &[f64::NAN], &[5.0]] {
        assert!(fit_test(&peg, gaps).is_err());
    }
    for fit in [
        Fit::Peg { diameter: 0.0, depth: 6.0 },
        Fit::Peg { diameter: 5.0, depth: f64::INFINITY },
        Fit::Recess { depth: 2.0, slope: 90.0 },
        Fit::Recess { depth: f64::NAN, slope: 10.0 },
    ] {
        assert!(fit_test(&fit, &GAPS).is_err());
    }
}
