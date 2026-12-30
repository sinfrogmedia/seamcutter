mod common;
use common::*;
use glam::{DQuat, DVec3};
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::Error;
use seamcutter::cut::{JointKind, cut, preview};
use seamcutter::files::{Group, Part, lay_out, lay_out_turned, load};
use seamcutter::mesh::{Mesh, signed_volume};
use seamcutter::project::{EXTENSION, peek, read, read_some, write};
use seamcutter::shot;
use serde_json::json;
use std::io::Write;
use std::path::PathBuf;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("seamcutter-project-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(format!("{name}.{EXTENSION}"))
}

fn bits(m: &Mesh) -> Vec<[u64; 3]> {
    m.verts.iter().map(|v| v.to_array().map(f64::to_bits)).collect()
}

#[track_caller]
fn same(a: &Mesh, b: &Mesh) {
    assert!(bits(a) == bits(b) && a.tris == b.tris && a.paint == b.paint);
}

/// Real models, pieces with joints, paint and hollows.
fn models() -> Vec<Mesh> {
    let mut out = Vec::new();
    for file in ["samples/figure.stl", "samples/figure parts.3mf"] {
        for part in load(file.as_ref()).unwrap().parts {
            let solid = part.mesh.into_solid().unwrap().0;
            let (lo, hi) = Mesh::from_solid(&solid).bounds();
            let seam = seamcutter::cut::Seam {
                origin: lo.lerp(hi, 0.45),
                rotation: DQuat::from_rotation_x(0.2),
            };
            let joint = joint(JointKind::Pegs);
            let at = preview(&solid, &seam, &joint, None).joints;
            let halves = cut(&solid, &seam, &joint, &at).unwrap();
            out.extend([&solid, &halves.above, &halves.below].map(Mesh::from_solid));
        }
    }
    let mut painted = Mesh::from_solid(&Manifold::sphere(20.0, 64));
    painted.paint = (0..painted.tris.len()).map(|i| (i % 5) as u8).collect();
    // Through a solid, as the app has it, which sorts the triangles.
    out.push(Mesh::from_solid(&Manifold::from_mesh_gl64(&painted.to_gl())));
    out.push(Mesh::from_solid(&cube(20.0, 20.0, 20.0).difference(&cube(10.0, 10.0, 10.0))));
    out
}

#[test]
fn everything_comes_back_exactly() {
    let mut meshes = models();
    assert!(meshes.iter().any(|m| !m.paint.is_empty()));
    meshes.push(Mesh::default());
    let odd = [-0.0, f64::MIN_POSITIVE / 8.0, 1.0 / 3.0, f64::MAX, -1e-300, 0.1 + 0.2];
    meshes.push(Mesh {
        verts: odd.iter().map(|&x| DVec3::new(x, -x, x * 0.7)).collect(),
        tris: vec![[0, 1, 2], [5, 4, 3]],
        paint: vec![63, 0],
    });
    let state = json!({ "pieces": [{ "name": "Kopf \"ü\" 頭", "mesh": 1, "color": null }], "gap": 0.15 });
    let path = temp("all");
    let list: Vec<&Mesh> = meshes.iter().collect();
    write(&path, &state, &list, None).unwrap();
    let (back_state, back) = read(&path).unwrap();
    assert_eq!(back_state, state);
    assert_eq!(back.len(), meshes.len());
    back.iter().zip(&meshes).for_each(|(a, b)| same(a, b));
    // Saving again over it, and with nothing in it.
    write(&path, &json!(null), &[], None).unwrap();
    assert_eq!(read(&path).unwrap().1.len(), 0);
    assert!(!path.with_extension("seamcut.part").exists());
}

#[test]
fn solids_come_back_unchanged() {
    for mesh in models() {
        let solid = Manifold::from_mesh_gl64(&mesh.to_gl());
        assert_eq!(solid.status(), Error::NoError);
        let back = Mesh::from_solid(&solid);
        assert!(watertight(&back));
        near(signed_volume(&solid), mesh.signed_volume(), mesh.signed_volume() * 1e-9);
        // No corner moved or went missing.
        let corners = |m: &Mesh| {
            let mut all = bits(m);
            all.sort_unstable();
            all
        };
        assert!(corners(&mesh) == corners(&back));
        let painted = |m: &Mesh| {
            let mut areas = [0.0; 5];
            m.paint.iter().enumerate().for_each(|(i, p)| areas[*p as usize] += m.area(i));
            areas
        };
        painted(&mesh).iter().zip(painted(&back)).for_each(|(a, b)| near(*a, b, 1e-6));
        // Triangles stay as they were, but for a few needles.
        let key = |m: &Mesh| {
            let bits = bits(m);
            let mut all: Vec<_> = m
                .tris
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    let mut c = t.map(|v| bits[v as usize]);
                    let first = (0..3).min_by_key(|&k| c[k]).unwrap();
                    c.rotate_left(first);
                    (c, m.paint.get(i).copied().unwrap_or(0))
                })
                .collect();
            all.sort_unstable();
            all
        };
        let (old, new) = (key(&mesh), key(&back));
        assert_eq!(old.len(), new.len());
        let changed = old.iter().filter(|t| new.binary_search(t).is_err()).count();
        assert!(changed * 1000 <= old.len(), "{changed}");
        // So saving again and again doesn't wear it down.
        let again = Mesh::from_solid(&Manifold::from_mesh_gl64(&back.to_gl()));
        assert!(key(&again) == new);
    }
}

#[test]
fn damaged_files_give_errors() {
    let path = temp("damaged");
    let ball = Mesh::from_solid(&Manifold::sphere(10.0, 32));
    write(&path, &json!({ "a": 1 }), &[&ball], None).unwrap();
    let good = std::fs::read(&path).unwrap();
    assert!(read(&temp("missing")).is_err());
    for cut in [0, 1, 30, good.len() / 2, good.len() - 1] {
        std::fs::write(&path, &good[..cut]).unwrap();
        assert!(read(&path).is_err(), "cut off at {cut}");
    }
    // Any changed byte is either noticed or makes no difference.
    let step = (good.len() / 400).max(1);
    for i in (0..good.len()).step_by(step).chain(good.len() - 200..good.len()) {
        for change in [0x01, 0xff] {
            let mut bad = good.clone();
            bad[i] ^= change;
            std::fs::write(&path, &bad).unwrap();
            if let Ok((state, meshes)) = read(&path) {
                assert_eq!(state, json!({ "a": 1 }), "byte {i}");
                same(&meshes[0], &ball);
            }
        }
    }
}

fn project(info: &str, meshes: &[&[u8]]) -> Result<(serde_json::Value, Vec<Mesh>), String> {
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = temp(&format!("made-{n}"));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("project.json", options).unwrap();
    zip.write_all(info.as_bytes()).unwrap();
    for (i, mesh) in meshes.iter().enumerate() {
        zip.start_file(format!("meshes/{i}"), options).unwrap();
        zip.write_all(mesh).unwrap();
    }
    zip.finish().unwrap();
    read(&path)
}

#[test]
fn lies_in_a_file_are_caught() {
    let info = |v: &str, t: &str| {
        format!(r#"{{"format":1,"state":0,"meshes":[{{"corners":{v},"triangles":{t},"painted":false}}]}}"#)
    };
    // One corner, one triangle that uses it.
    let good = [0u8; 24 + 12];
    assert_eq!(project(&info("1", "1"), &[&good]).unwrap().1[0].tris, [[0, 0, 0]]);
    let huge = "18446744073709551615";
    for (v, t) in [("2", "1"), ("1", "2"), ("0", "0"), (huge, "1"), ("1", huge), ("-1", "1"),
        ("50000000", "1"), ("1.5", "1"), ("null", "1"), (huge, huge)]
    {
        assert!(project(&info(v, t), &[&good]).is_err(), "{v} {t}");
    }
    // Refers to a corner that isn't there.
    let mut bad = good;
    bad[24] = 1;
    assert!(project(&info("1", "1"), &[&bad]).is_err());
    // Not a number: the bytes of each value lie next to each other here.
    let mut bad = good;
    bad[6..8].copy_from_slice(&[0xf8, 0x7f]);
    assert!(project(&info("1", "1"), &[&bad]).is_err());
    // Missing mesh, wrong kinds of values, not JSON, far too deep.
    assert!(project(&info("1", "1"), &[]).is_err());
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    for text in ["", "[]", "{}", "7", r#"{"format":1}"#, r#"{"format":1,"meshes":[3]}"#,
        r#"{"format":0,"meshes":[]}"#, r#"{"format":"1","meshes":[]}"#, &deep]
    {
        assert!(project(text, &[]).is_err(), "{}", &text[..text.len().min(40)]);
    }
    // A colour that doesn't exist.
    let painted = info("1", "1").replace("false", "true");
    let mut data = good.to_vec();
    data.push(64);
    assert!(project(&painted, &[&data]).is_err());
}

#[test]
fn a_newer_version_is_named_as_the_reason() {
    let error = project(r#"{"format":2,"something":"else"}"#, &[]).err().unwrap();
    assert!(error.contains("newer version"), "{error}");
    // A 3MF file is a zip too.
    let error = read("samples/figure parts.3mf".as_ref()).err().unwrap();
    assert!(error.contains("not a SeamCutter project"), "{error}");
}

#[test]
fn what_could_not_be_read_is_not_written() {
    let path = temp("bad");
    let corner = |x: f64| Mesh { verts: vec![DVec3::splat(x)], tris: vec![[0, 0, 0]], paint: vec![] };
    write(&path, &json!(1), &[&corner(1.0)], None).unwrap();
    assert!(write(&path, &json!(2), &[&corner(f64::NAN)], None).is_err());
    let missing = Mesh { tris: vec![[0, 1, 0]], ..corner(1.0) };
    assert!(write(&path, &json!(2), &[&missing], None).is_err());
    let half_painted = Mesh { paint: vec![1, 2], ..corner(1.0) };
    assert!(write(&path, &json!(2), &[&half_painted], None).is_err());
    let mut deep = json!(0);
    (0..200).for_each(|_| deep = json!([deep]));
    assert!(write(&path, &deep, &[], None).is_err());
    // What was there is still there.
    assert_eq!(read(&path).unwrap().0, json!(1));
}

#[test]
fn a_million_triangles_in_seconds() {
    let solid = Manifold::sphere(80.0, 1416).warp(|p| {
        let k = 1.0 + 0.04 * (p.x * 0.31).sin() * (p.y * 0.27).sin();
        *p = Vec3::new(p.x * k, p.y * k, p.z * k);
    });
    let mesh = Mesh::from_solid(&solid);
    assert!(mesh.tris.len() > 990_000);
    let path = temp("large");
    let start = std::time::Instant::now();
    write(&path, &json!({}), &[&mesh], None).unwrap();
    let wrote = start.elapsed();
    let back = read(&path).unwrap().1;
    println!("wrote in {wrote:?}, read in {:?}", start.elapsed() - wrote);
    println!("{} bytes", std::fs::metadata(&path).unwrap().len());
    same(&back[0], &mesh);
    assert!(start.elapsed().as_secs() < 20);
    std::fs::remove_file(path).unwrap();
}

// ---------------------------------------------------------------- laying out turned

fn parts() -> Vec<Part> {
    let part = |x: f64, y: f64, z: f64, at: f64, group: Option<u64>| Part {
        group: group.map(|id| Group { id, name: "Both".into() }),
        ..Part::new("p", Mesh::from_solid(&cube(x, y, z).translate(Vec3::new(at, 7.0, 3.0))))
    };
    vec![
        part(10.0, 20.0, 30.0, 0.0, Some(1)),
        part(5.0, 5.0, 60.0, 50.0, None),
        part(10.0, 20.0, 30.0, 10.0, Some(1)),
    ]
}

#[test]
fn without_turns_nothing_differs() {
    let (mut a, mut b, mut c) = (parts(), parts(), parts());
    lay_out(&mut a, 40.0, 4.0);
    lay_out_turned(&mut b, &[DQuat::IDENTITY; 3], 40.0, 4.0);
    lay_out_turned(&mut c, &[], 40.0, 4.0);
    for (a, b) in a.iter().zip(&b).chain(a.iter().zip(&c)) {
        same(&a.mesh, &b.mesh);
    }
}

#[test]
fn turned_objects_lie_flat_and_groups_stay_together() {
    let mut p = parts();
    let over = DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2);
    // The last one is ignored: its group turns like its first part.
    lay_out_turned(&mut p, &[over, DQuat::from_rotation_x(std::f64::consts::FRAC_PI_2), DQuat::IDENTITY], 200.0, 4.0);
    let size = |p: &Part| p.mesh.bounds().1 - p.mesh.bounds().0;
    assert!((size(&p[0]) - DVec3::new(30.0, 20.0, 10.0)).length() < 1e-9);
    assert!((size(&p[2]) - DVec3::new(30.0, 20.0, 10.0)).length() < 1e-9);
    assert!((size(&p[1]) - DVec3::new(5.0, 60.0, 5.0)).length() < 1e-9);
    // They touched along X, so now they are on top of each other.
    let shift = p[2].mesh.bounds().0 - p[0].mesh.bounds().0;
    assert!((shift - DVec3::new(0.0, 0.0, -10.0)).length() < 1e-9, "{shift}");
    let low = p.iter().map(|p| p.mesh.bounds().0.z).fold(f64::MAX, f64::min);
    near(low, 0.0, 1e-12);
    near(p[1].mesh.bounds().0.z, 0.0, 1e-12);
    // And the two objects keep their distance.
    near(p[1].mesh.bounds().0.x - p[0].mesh.bounds().1.x, 4.0, 1e-9);
    assert!(p.iter().all(|p| p.mesh.signed_volume() > 0.0));
}

#[test]
fn a_look_inside() {
    let path = temp("peek");
    let ball = Mesh::from_solid(&Manifold::sphere(5.0, 32));
    let state = json!({ "a": [1, 2] });
    write(&path, &state, &[&ball, &ball], None).unwrap();
    assert_eq!(peek(&path).unwrap(), (state.clone(), None));
    write(&path, &state, &[&ball, &ball], Some(b"a picture")).unwrap();
    assert_eq!(peek(&path).unwrap(), (state.clone(), Some(b"a picture".to_vec())));
    // The picture changes nothing about the rest.
    let (all, meshes) = read(&path).unwrap();
    assert_eq!(all, state);
    same(&meshes[0], &ball);
    let (_, meshes) = read_some(&path, |s, i| *s == state && i == 1).unwrap();
    assert!(meshes[0].tris.is_empty());
    same(&meshes[1], &ball);
    std::fs::write(&path, b"nothing of the kind").unwrap();
    assert!(peek(&path).is_err());
}

#[test]
fn portrait_shows_what_is_in_front() {
    let cube = |at: f64| {
        let cube = Manifold::cube(Vec3::new(10.0, 2.0, 10.0), true);
        Mesh::from_solid(&cube.translate(Vec3::new(0.0, at, 0.0)))
    };
    let (front, back) = (cube(-10.0), cube(10.0));
    let red = |_: usize| [200, 0, 0];
    let blue = |_: usize| [0, 0, 200];
    let list: [(&Mesh, &dyn Fn(usize) -> [u8; 3]); 2] = [(&back, &blue), (&front, &red)];
    let [wide, high] = shot::SIZE;
    let front = shot::draw(&list, shot::SIZE, DQuat::IDENTITY);
    assert_eq!(front[high / 2 * wide + wide / 2].unwrap().0, [200, 0, 0]);
    assert!(front[0].is_none());
    let picture = shot::portrait(&list);
    assert_eq!(picture.len(), wide * high * 4);
    let count = |k: usize| picture.chunks(4).filter(|p| p[k] > 100 && p[3] == 255).count();
    // From the side some of the one behind shows as well.
    assert!(count(0) > count(2) && count(2) > 100, "{} {}", count(0), count(2));
    assert_eq!(picture[3], 0);
}
