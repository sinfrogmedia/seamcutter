mod common;
use common::*;
use glam::DVec3;
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use seamcutter::files::*;
use seamcutter::mesh::{Mesh, signed_volume};
use std::io::Write;
use std::path::PathBuf;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("seamcutter-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn part(name: &str, solid: &Manifold) -> Part {
    Part::new(name, Mesh::from_solid(solid))
}

fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

const TETRA: &str = r#"<mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/></vertices><triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/><triangle v1="0" v2="3" v3="2"/><triangle v1="1" v2="2" v3="3"/></triangles></mesh>"#;

#[test]
fn stl_round_trip() {
    let solid = Manifold::sphere(12.0, 48).translate(Vec3::new(5.0, 6.0, 7.0));
    let path = temp("ball.stl");
    write_stl(&path, &Mesh::from_solid(&solid)).unwrap();
    let mut loaded = load(&path).unwrap();
    let (back, notes) = loaded.parts.remove(0).mesh.into_solid().unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    near(back.volume(), solid.volume(), 0.01);
}

#[test]
fn text_stl_and_misleading_binary_header() {
    let mesh = Mesh::from_solid(&cube(10.0, 10.0, 10.0));
    let mut text = String::from("solid box\n");
    for t in &mesh.tris {
        text += "facet normal 0 0 0\nouter loop\n";
        for i in t {
            let v = mesh.verts[*i as usize];
            text += &format!("vertex {:e} {} {}\n", v.x, v.y, v.z);
        }
        text += "endloop\nendfacet\n";
    }
    text += "endsolid box\n";
    let (solid, _) = read_stl(text.as_bytes()).unwrap().into_solid().unwrap();
    near(solid.volume(), 1000.0, 1e-3);

    let path = temp("header.stl");
    write_stl(&path, &mesh).unwrap();
    let mut data = std::fs::read(&path).unwrap();
    data[..5].copy_from_slice(b"solid");
    assert_eq!(read_stl(&data).unwrap().tris.len(), 12);
}

#[test]
fn damaged_files_give_errors() {
    for bad in [&b""[..], b"hello", b"solid x\nvertex 1 2", b"PK\x03\x04nope"] {
        let path = temp("bad.stl");
        std::fs::write(&path, bad).unwrap();
        assert!(load(&path).is_err());
    }
    let path = temp("cut-off.stl");
    write_stl(&path, &Mesh::from_solid(&cube(1.0, 1.0, 1.0))).unwrap();
    let data = std::fs::read(&path).unwrap();
    assert!(read_stl(&data[..300]).is_err());
}

#[test]
fn threemf_round_trip_keeps_names_and_parts() {
    let path = temp("two.3mf");
    let parts = [part("Left & <right>", &cube(10.0, 20.0, 30.0)), part("Ball", &Manifold::sphere(5.0, 32))];
    write_3mf(&path, &parts, &[]).unwrap();
    let back = load(&path).unwrap();
    assert_eq!(back.parts[0].name, "Left & <right>");
    assert_eq!(back.parts[1].name, "Ball");
    for (a, b) in back.parts.iter().zip(&parts) {
        assert!(watertight(&a.mesh));
        let v = |m: &Mesh| m.clone().into_solid().unwrap().0.volume();
        near(v(&a.mesh), v(&b.mesh), 1e-3);
    }
}

#[test]
fn threemf_units_transforms_and_mirroring() {
    let model = format!(
        r#"<model unit="inch" xmlns="x"><resources><object id="1" type="model">{TETRA}</object>
        <object id="9" type="support">{TETRA}</object></resources>
        <build><item objectid="1" transform="-1 0 0 0 1 0 0 0 1 2 0 0"/><item objectid="9"/></build></model>"#
    );
    let data = zip_of(&[("3D/model.model", &model)]);
    let mut out = read_3mf(&data, "thing").unwrap();
    assert_eq!(out.parts.len(), 1);
    assert_eq!(out.parts[0].name, "thing");
    assert_eq!(out.notes.len(), 1);
    let mesh = out.parts.remove(0).mesh;
    let (lo, hi) = mesh.bounds();
    assert!((lo - DVec3::new(-8.0, 0.0, 0.0) * 25.4).length() < 1e-9);
    assert!((hi - DVec3::new(2.0, 10.0, 10.0) * 25.4).length() < 1e-9);
    // Mirroring must not turn the solid inside out.
    let (solid, notes) = mesh.into_solid().unwrap();
    assert!(notes.is_empty());
    near(signed_volume(&solid), 1000.0 / 6.0 * 25.4f64.powi(3), 1.0);
}

#[test]
fn bambu_style_threemf() {
    let rels = r#"<Relationships><Relationship Target="/3D/3dmodel.model" Id="r" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#;
    let root = r#"<model unit="millimeter" xmlns:p="p"><resources><object id="5" type="model"><components>
        <component p:path="/3D/Objects/a.model" objectid="1" transform="1 0 0 0 1 0 0 0 1 0 0 0"/>
        <component p:path="/3D/Objects/a.model" objectid="2" transform="1 0 0 0 1 0 0 0 1 50 0 0"/>
        <component p:path="/3D/Objects/a.model" objectid="3"/></components></object></resources>
        <build><item objectid="5" transform="1 0 0 0 1 0 0 0 1 0 0 7"/></build></model>"#;
    let object = format!(
        r#"<model><resources><object id="1" type="model">{TETRA}</object><object id="2" type="model">{TETRA}</object><object id="3" type="model">{TETRA}</object></resources><build/></model>"#
    );
    let config = r#"<config><object id="5"><metadata key="name" value="Robot"/>
        <part id="1" subtype="normal_part"><metadata key="name" value="Head"/></part>
        <part id="2" subtype="normal_part"><metadata key="name" value="Body"/></part>
        <part id="3" subtype="modifier_part"><metadata key="name" value="Dense"/></part></object></config>"#;
    let data = zip_of(&[
        ("_rels/.rels", rels),
        ("3D/Objects/a.model", &object),
        ("3D/3dmodel.model", root),
        ("Metadata/model_settings.config", config),
    ]);
    let out = read_3mf(&data, "x").unwrap();
    let names: Vec<_> = out.parts.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Head", "Body"]);
    assert_eq!(out.parts[1].mesh.bounds().0, DVec3::new(50.0, 0.0, 7.0));
}

#[test]
fn repairs_common_damage() {
    let solid = Manifold::sphere(10.0, 48);
    let good = Mesh::from_solid(&solid);

    let mut holed = good.clone();
    holed.tris.remove(100);
    holed.tris.truncate(holed.tris.len() - 3);
    let (fixed, notes) = holed.into_solid().unwrap();
    assert!(!notes.is_empty());
    near(fixed.volume(), solid.volume(), 5.0);

    let mut flipped = good.clone();
    flipped.tris.iter_mut().step_by(3).for_each(|t| t.swap(0, 1));
    near(signed_volume(&flipped.into_solid().unwrap().0), solid.volume(), 0.01);

    let mut inverted = good.clone();
    inverted.tris.iter_mut().for_each(|t| t.swap(0, 1));
    near(signed_volume(&inverted.into_solid().unwrap().0), solid.volume(), 0.01);

    // Two overlapping shells in one file become one body, not double-counted.
    let mut double = Mesh::from_solid(&cube(10.0, 10.0, 10.0));
    let other = Mesh::from_solid(&cube(10.0, 10.0, 10.0).translate(Vec3::new(5.0, 3.0, 2.0)));
    let base = double.verts.len() as u32;
    double.verts.extend(other.verts);
    double.tris.extend(other.tris.iter().map(|t| t.map(|i| i + base)));
    near(signed_volume(&double.into_solid().unwrap().0), 2000.0 - 5.0 * 7.0 * 8.0, 1e-3);

    // An open box missing its whole lid.
    let mut open = Mesh::from_solid(&cube(10.0, 10.0, 10.0));
    let verts = open.verts.clone();
    open.tris.retain(|t| !t.iter().all(|&i| verts[i as usize].z > 4.9));
    assert_eq!(open.tris.len(), 10);
    near(signed_volume(&open.into_solid().unwrap().0), 1000.0, 1e-3);

    // One inverted box beside a good box, and a real hollow that must survive.
    let hollow = cube(20.0, 20.0, 20.0).difference(&cube(10.0, 10.0, 10.0));
    let mut mixed = Mesh::from_solid(&hollow);
    let side = Mesh::from_solid(&cube(4.0, 4.0, 4.0).translate(Vec3::new(30.0, 0.0, 0.0)));
    let base = mixed.verts.len() as u32;
    mixed.verts.extend(side.verts);
    mixed.tris.extend(side.tris.iter().map(|t| [t[1] + base, t[0] + base, t[2] + base]));
    near(signed_volume(&mixed.into_solid().unwrap().0), 7000.0 + 64.0, 1e-3);

    let sheet = Mesh {
        verts: vec![DVec3::ZERO, DVec3::X, DVec3::Y],
        tris: vec![[0, 1, 2]],
        ..Default::default()
    };
    assert!(sheet.into_solid().is_err());
}

#[test]
fn exports_never_overwrite_and_lay_flat() {
    let parent = temp("exports");
    std::fs::create_dir_all(&parent).unwrap();
    let mut parts = vec![part("a/b", &cube(30.0, 10.0, 10.0)), part("c", &cube(30.0, 20.0, 5.0)), part("d", &cube(30.0, 5.0, 5.0))];
    lay_out(&mut parts, 70.0, 5.0);
    assert_eq!(parts[1].mesh.bounds().0, DVec3::new(35.0, 0.0, 0.0));
    assert_eq!(parts[2].mesh.bounds().0, DVec3::new(0.0, 25.0, 0.0));
    let one = export_stls(&parent, "model:1", &parts).unwrap();
    let two = export_stls(&parent, "model:1", &parts).unwrap();
    assert_ne!(one, two);
    assert!(one.join("01 a_b.stl").exists());
}

#[test]
fn grouped_parts_stay_together_with_their_filaments() {
    let path = temp("grouped.3mf");
    let mut parts = [
        part("Cloth", &cube(10.0, 20.0, 30.0)),
        part("Belt", &cube(12.0, 22.0, 4.0)),
        part("Other", &cube(5.0, 5.0, 5.0)),
    ];
    for (p, filament) in parts.iter_mut().zip(["1", "3", "2"]) {
        p.settings = vec![("extruder".into(), filament.into())];
    }
    for p in &mut parts[..2] {
        p.group = Some(Group { id: 7, name: "Lower".into() });
    }
    lay_out(&mut parts, 200.0, 5.0);
    // The belt keeps its place around the cloth, and the other part is clear of both.
    let middle = |p: &Part| (p.mesh.bounds().0 + p.mesh.bounds().1) / 2.0;
    assert!((middle(&parts[0]) - middle(&parts[1])).length() < 1e-9);
    near(parts[2].mesh.bounds().0.x - parts[1].mesh.bounds().1.x, 5.0, 1e-9);
    write_3mf(&path, &parts, &[]).unwrap();
    let back = load(&path).unwrap();
    assert_eq!(back.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Cloth", "Belt", "Other"]);
    let groups: Vec<_> = back.parts.iter().map(|p| p.group.as_ref().map(|g| g.name.as_str())).collect();
    assert_eq!(groups, [Some("Lower"), Some("Lower"), None]);
    for (a, b) in back.parts.iter().zip(&parts) {
        assert_eq!(a.settings, b.settings);
        assert!((a.mesh.bounds().0 - b.mesh.bounds().0).length() < 1e-5);
    }
}

#[test]
fn print_settings_are_left_to_the_slicer() {
    let model = format!(
        r#"<model unit="millimeter"><resources><object id="1" type="model">{TETRA}</object><object id="2" type="model"><components><component objectid="1"/></components></object></resources><build><item objectid="2"/></build></model>"#
    );
    let config = r#"<config><object id="2"><metadata key="extruder" value="1"/>
        <metadata key="sparse_infill_density" value="15%"/><metadata key="wall_loops" value="3"/>
        <part id="1" subtype="normal_part"><metadata key="extruder" value="4"/>
        <metadata key="top_shell_layers" value="9"/></part></object>
        <plate><metadata key="locked" value="false"/></plate></config>"#;
    let data =
        zip_of(&[("3D/3dmodel.model", &model), ("Metadata/model_settings.config", config)]);
    let mut out = read_3mf(&data, "x").unwrap();
    let filament = vec![("extruder".to_string(), "4".to_string())];
    assert_eq!(out.parts[0].settings, filament);
    // Nor does a setting from elsewhere get into the file.
    out.parts[0].settings.push(("wall_loops".into(), "3".into()));
    let path = temp("unlocked.3mf");
    write_3mf(&path, &out.parts, &[]).unwrap();
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let written =
        std::io::read_to_string(zip.by_name("Metadata/model_settings.config").unwrap()).unwrap();
    let mut keys: Vec<_> =
        written.split("key=\"").skip(1).map(|k| k.split('"').next().unwrap()).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["extruder", "name", "name"]);
    assert_eq!(load(&path).unwrap().parts[0].settings, filament);
}

#[test]
fn a_failed_export_keeps_the_old_file() {
    let path = temp("kept.3mf");
    let parts = [part("Box", &cube(10.0, 10.0, 10.0))];
    write_3mf(&path, &parts, &[]).unwrap();
    write_3mf(&path, &parts, &[]).unwrap();
    let before = std::fs::read(&path).unwrap();
    // Something in the way of the draft makes the export fail.
    let draft = path.with_file_name("kept.3mf.part");
    std::fs::create_dir(&draft).unwrap();
    assert!(write_3mf(&path, &parts, &[]).is_err());
    assert!(write_stl(&path, &parts[0].mesh).is_err());
    std::fs::remove_dir(&draft).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(load(&path).unwrap().parts.len(), 1);
}

#[test]
fn own_files_open_just_as_they_were() {
    let path = temp("own.3mf");
    let ball = Manifold::sphere(10.0, 48);
    write_3mf(&path, &[part("Ball", &ball)], &[]).unwrap();
    let mut loaded = load(&path).unwrap();
    assert!(loaded.own);
    let back = loaded.parts.remove(0).mesh.as_made().unwrap();
    assert_eq!(back.num_tri(), ball.num_tri());
    near(signed_volume(&back), signed_volume(&ball), 0.01);
    // Damaged meshes are left to the repair.
    let mut holed = Mesh::from_solid(&ball);
    holed.tris.pop();
    assert!(holed.as_made().is_none());
}

/// Long lists are read in stretches, short ones and odd ones in one go.
#[test]
fn long_and_unusual_lists_are_read_alike() {
    let mut mesh = Mesh::from_solid(&cube(20.0, 20.0, 20.0).refine(110));
    let own = |i: usize| (i / 1000 % 4) as u8;
    mesh.paint = (0..mesh.tris.len()).map(own).collect();
    let list = |ns: &str, note: &str, short: bool| {
        let end = |name: &str| if short { "/>".to_owned() } else { format!("></{ns}{name}>") };
        let mut t = format!("<model><resources><object id=\"1\"><{ns}mesh><{ns}vertices>{note}");
        for v in &mesh.verts {
            t += &format!("<{ns}vertex x=\"{}\" y=\"{}\" z=\"{}\"{}\n", v.x, v.y, v.z, end("vertex"));
        }
        t += &format!("</{ns}vertices><{ns}triangles>{note}");
        for ([a, b, c], p) in mesh.tris.iter().zip(&mesh.paint) {
            let paint = ["", "8", "0C", "1C"][*p as usize];
            t += &format!("<{ns}triangle v1=\"{a}\" v2=\"{b}\" v3=\"{c}\" paint_color=\"{paint}\"{}", end("triangle"));
        }
        t += &format!("</{ns}triangles></{ns}mesh></object></resources>");
        t + "<build><item objectid=\"1\"/></build></model>"
    };
    let texts = [
        list("", "", true),
        list("m:", "", false),
        list("", "<!-- <vertex x=\"1\"/> </vertices> </triangles> -->", true),
    ];
    assert!(texts[0].len() > 5 << 20, "long enough to be divided");
    for text in &texts {
        let loaded = read_3mf(&zip_of(&[("3D/3dmodel.model", text)]), "x").unwrap();
        let got = &loaded.parts[0].mesh;
        assert_eq!((&got.verts, &got.tris), (&mesh.verts, &mesh.tris));
        assert!(got.paint.iter().zip(&mesh.paint).all(|(a, b)| *a == [0, 2, 3, 4][*b as usize]));
    }
    // Damage in the middle of a long list is noticed.
    let bad = texts[0].replacen("<triangle v1=\"5000\"", "<triangle v1=\"oops\"", 1);
    assert_ne!(bad, texts[0]);
    assert!(read_3mf(&zip_of(&[("3D/3dmodel.model", &bad)]), "x").is_err());
}

#[test]
fn colors_reach_the_slicer_and_come_back() {
    let path = temp("colors.3mf");
    let mut one = part("One", &cube(10.0, 10.0, 10.0));
    one.mesh.paint = vec![0; one.mesh.tris.len()];
    one.mesh.paint[0] = 4;
    let colors = [[232, 180, 148], [38, 38, 40], [196, 80, 45], [46, 125, 62], [1, 2, 3]];
    write_3mf(&path, &[one], &colors).unwrap();
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let model = std::io::read_to_string(zip.by_name("3D/3dmodel.model").unwrap()).unwrap();
    // Only for the filaments in use, and nothing but the color.
    assert_eq!(model.matches("publish_color").count(), 2);
    for (slot, color) in [(0, "#E8B494"), (3, "#2E7D3E")] {
        let entry = format!(r#"{{"slot":{slot},"keys":[],"publish_color":true,"color":"{color}"}}"#);
        assert!(model.contains(&entry.replace('"', "&quot;")), "{entry}");
    }
    assert!(model.contains(">filament_colour = #E8B494;#262628;#C4502D;#2E7D3E\n<"));
    assert_eq!(load(&path).unwrap().filaments, colors[..4]);
    // Without known colors the slicer keeps its own.
    write_3mf(&path, &[part("One", &cube(10.0, 10.0, 10.0))], &[]).unwrap();
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let model = std::io::read_to_string(zip.by_name("3D/3dmodel.model").unwrap()).unwrap();
    assert!(!model.contains("orca_published"));
}

#[test]
fn pieces_land_in_the_middle_of_the_plate() {
    let mut parts = [part("A", &cube(10.0, 10.0, 10.0)), part("B", &cube(30.0, 20.0, 5.0))];
    lay_out(&mut parts, 200.0, 5.0);
    let apart = parts[1].mesh.bounds().0 - parts[0].mesh.bounds().0;
    center(&mut parts, DVec3::new(200.0, 100.0, 180.0));
    let (a, b) = (parts[0].mesh.bounds(), parts[1].mesh.bounds());
    assert!((a.0 - DVec3::new(77.5, 40.0, 0.0)).length() < 1e-9, "{a:?}");
    assert!((b.1 - DVec3::new(122.5, 60.0, 5.0)).length() < 1e-9, "{b:?}");
    assert!((b.0 - a.0 - apart).length() < 1e-9);
}

#[test]
fn filament_numbers_can_be_closed_up() {
    let path = temp("gaps.3mf");
    let mut one = part("One", &cube(10.0, 10.0, 10.0));
    one.mesh.paint = vec![6; one.mesh.tris.len()];
    one.mesh.paint[0] = 3;
    // Painted all over, so filament 4 isn't used by it.
    one.settings = vec![("extruder".into(), "4".into())];
    let mut two = part("Two", &cube(5.0, 5.0, 5.0));
    two.settings = vec![("extruder".into(), "6".into())];
    let colors = [[1, 1, 1], [2, 2, 2], [3, 3, 3], [4, 4, 4], [5, 5, 5], [6, 6, 6]];
    let parts = [one, two];
    write_3mf_as(&path, &parts, &colors, &[], true).unwrap();
    let got = read_3mf(&std::fs::read(&path).unwrap(), "x").unwrap();
    assert_eq!((got.parts[0].mesh.paint[0], got.parts[0].mesh.paint[1]), (1, 2));
    let own = |i: usize| got.parts[i].settings.iter().find(|s| s.0 == "extruder").unwrap().1.clone();
    assert_eq!((own(0), own(1)), ("1".into(), "2".into()));
    assert_eq!(got.filaments, [[3, 3, 3], [6, 6, 6]]);
    write_3mf(&path, &parts, &colors).unwrap();
    let got = read_3mf(&std::fs::read(&path).unwrap(), "x").unwrap();
    assert_eq!((got.parts[0].mesh.paint[0], got.parts[0].mesh.paint[1]), (3, 6));
}

#[test]
fn filaments_can_be_numbered_in_another_order() {
    let path = temp("order.3mf");
    let mut one = part("One", &cube(10.0, 10.0, 10.0));
    one.mesh.paint = vec![0; one.mesh.tris.len()];
    one.mesh.paint[0] = 3;
    let mut two = part("Two", &cube(5.0, 5.0, 5.0));
    two.settings = vec![("extruder".into(), "4".into())];
    let colors = [[1, 1, 1], [2, 2, 2], [3, 3, 3], [4, 4, 4]];
    let parts = [one, two];
    let own = |p: &Part| p.settings.iter().find(|s| s.0 == "extruder").unwrap().1.clone();
    for (close, [first, spot, last]) in [(false, [4, 1, 3]), (true, [3, 1, 2])] {
        write_3mf_as(&path, &parts, &colors, &[3, 2, 4, 1], close).unwrap();
        let got = read_3mf(&std::fs::read(&path).unwrap(), "x").unwrap();
        // It had no filament of its own, which stands for the first one.
        assert_eq!((own(&got.parts[0]), own(&got.parts[1])), (first.to_string(), last.to_string()));
        assert_eq!(got.parts[0].mesh.paint[0], spot);
        for (number, color) in [(first, 1), (spot, 3), (last, 4)] {
            assert_eq!(got.filaments[number as usize - 1], [color; 3]);
        }
    }
}
