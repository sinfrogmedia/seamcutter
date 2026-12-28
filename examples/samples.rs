//! Writes sample models to try in SeamCutter, and optionally times the main
//! operations: `cargo run --release --example samples -- <folder> [detail]`
use glam::{DQuat, DVec3};
use manifold_rust::{linalg::Vec3, manifold::Manifold};
use seamcutter::cut::{Joint, Seam, cut, preview};
use seamcutter::files::{Group, Part, write_3mf, write_stl};
use seamcutter::mesh::Mesh;
use std::path::PathBuf;
use std::time::Instant;

fn ball(r: f64, at: [f64; 3]) -> Manifold {
    Manifold::sphere(r, 96).translate(Vec3::new(at[0], at[1], at[2]))
}

/// A simple standing figure, 300 mm tall: too big for most printers.
fn figure() -> (Manifold, Manifold) {
    let leg = |x: f64| Manifold::cylinder(110.0, 26.0, 20.0, 96).translate(Vec3::new(x, 0.0, 0.0));
    let arm = |s: f64| {
        Manifold::cylinder(110.0, 13.0, 17.0, 96)
            .rotate(0.0, s * 25.0, 0.0)
            .translate(Vec3::new(-s * 95.0, 0.0, 95.0))
    };
    let body = Manifold::batch_boolean(
        &[
            leg(-32.0),
            leg(32.0),
            ball(50.0, [0.0, 0.0, 0.0]).scale(Vec3::new(1.2, 0.85, 1.35)).translate(Vec3::new(0.0, 0.0, 145.0)),
            arm(1.0),
            arm(-1.0),
            Manifold::cylinder(30.0, 18.0, 18.0, 96).translate(Vec3::new(0.0, 0.0, 200.0)),
        ],
        manifold_rust::types::OpType::Add,
    );
    let head = Manifold::batch_boolean(
        &[ball(42.0, [0.0, 0.0, 258.0]), ball(14.0, [-30.0, 0.0, 290.0]), ball(14.0, [30.0, 0.0, 290.0])],
        manifold_rust::types::OpType::Add,
    );
    (body, head)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().expect("give an output folder"));
    std::fs::create_dir_all(&folder).unwrap();
    let (body, head) = figure();
    write_stl(&folder.join("figure.stl"), &Mesh::from_solid(&body.union(&head))).unwrap();
    // One object of two parts, each with a filament of its own.
    let part = |name: &str, filament: &str, s: &Manifold| Part {
        settings: vec![("extruder".into(), filament.into())],
        group: Some(Group { id: 1, name: "Figure".into() }),
        ..Part::new(name, Mesh::from_solid(s))
    };
    let parts = [part("Body", "1", &body.difference(&head)), part("Head", "2", &head)];
    write_3mf(&folder.join("figure parts.3mf"), &parts, &[]).unwrap();

    if let Some(detail) = args.next() {
        let n: i32 = detail.parse().unwrap();
        // A bumpy ball, so no large flat areas make the work easier.
        let bumpy = Manifold::sphere(80.0, n).warp(|p| {
            let k = 1.0 + 0.04 * (p.x * 0.31).sin() * (p.y * 0.27).sin() * (p.z * 0.29).cos();
            *p = Vec3::new(p.x * k, p.y * k, p.z * k);
        });
        let path = folder.join("large.stl");
        write_stl(&path, &Mesh::from_solid(&bumpy)).unwrap();
        let time = |what: &str, start: Instant| println!("{what}: {:.2} s", start.elapsed().as_secs_f64());
        let t = Instant::now();
        let mesh = seamcutter::files::load(&path).unwrap().parts.remove(0).mesh;
        println!("{} triangles", mesh.tris.len());
        time("read", t);
        let t = Instant::now();
        let (solid, _) = mesh.into_solid().unwrap();
        time("make solid", t);
        let seam = Seam { origin: DVec3::new(1.0, 2.0, 3.0), rotation: DQuat::from_rotation_x(0.3) };
        let joint = Joint::default();
        let t = Instant::now();
        let p = preview(&solid, &seam, &joint, None);
        time("preview", t);
        let t = Instant::now();
        cut(&solid, &seam, &joint, &p.joints).unwrap();
        time("cut", t);
        // The same as a wavy line drawn from the front.
        let drawn = seamcutter::line::DrawnSeam {
            view: Seam { origin: DVec3::ZERO, rotation: DQuat::from_rotation_x(std::f64::consts::FRAC_PI_2) },
            points: (-5..=5).map(|i| glam::DVec2::new(i as f64 * 18.0, (i % 2) as f64 * 6.0)).collect(),
            closed: false,
            smooth: true,
            gap: 0.1,
        };
        let t = Instant::now();
        let p = preview(&solid, &drawn, &joint, None);
        time("drawn preview", t);
        println!("{} joints", p.joints.len());
        let t = Instant::now();
        cut(&solid, &drawn, &joint, &p.joints).unwrap();
        time("drawn cut", t);
    }
}
