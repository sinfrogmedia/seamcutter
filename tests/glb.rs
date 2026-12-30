//! Reading GLB files and turning their pictures into filaments.
use seamcutter::files::{Loaded, load};
use seamcutter::glb;
use seamcutter::skin::{self, Skin};
use serde_json::{Value, json};

/// Puts a GLB file together from its description and its bytes.
fn pack(mut info: Value, bytes: &[u8]) -> Vec<u8> {
    info["buffers"] = json!([{ "byteLength": bytes.len() }]);
    let mut text = serde_json::to_vec(&info).unwrap();
    text.resize(text.len().next_multiple_of(4), b' ');
    let mut bytes = bytes.to_vec();
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend((28 + text.len() as u32 + bytes.len() as u32).to_le_bytes());
    for (kind, part) in [(0x4E4F534Au32, &text), (0x004E4942, &bytes)] {
        out.extend((part.len() as u32).to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(part);
    }
    out
}

/// A box of 0.02 × 0.1 × 0.04 m whose sides each have corners of their own, as
/// is usual. The picture is red on the left half and blue on the right.
fn boxed() -> (Value, Vec<u8>) {
    let (mut places, mut uvs, mut corners) = (vec![], vec![], vec![]);
    let size = [0.02_f32, 0.1, 0.04];
    for axis in 0..3 {
        for end in [0.0_f32, 1.0] {
            let from = (places.len() / 3) as u16;
            for (u, v) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                let mut p = [0.0; 3];
                p[axis] = end * size[axis];
                p[(axis + 1) % 3] = u * size[(axis + 1) % 3];
                p[(axis + 2) % 3] = v * size[(axis + 2) % 3];
                places.extend(p);
                // Red below half the height, blue above.
                uvs.extend([p[1] / size[1], 0.5_f32]);
            }
            let quad = if end > 0.0 { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] };
            corners.extend(quad.map(|i| i + from));
        }
    }
    let picture = image::RgbImage::from_fn(64, 8, |x, _| {
        image::Rgb(if x < 32 { [200, 30, 30] } else { [30, 40, 200] })
    });
    let mut png = std::io::Cursor::new(vec![]);
    picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let mut bytes: Vec<u8> = vec![];
    let mut views = vec![];
    let floats = |l: &[f32]| l.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let list = corners.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>();
    for part in [floats(&places), floats(&uvs), list, png.into_inner()] {
        views.push(json!({ "buffer": 0, "byteOffset": bytes.len(), "byteLength": part.len() }));
        bytes.extend(part);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    let info = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0, "name": "node_1234" }],
        "meshes": [{ "primitives": [{
            "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }, "indices": 2, "material": 0
        }] }],
        "materials": [{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } }],
        "textures": [{ "source": 0 }],
        "images": [{ "bufferView": 3, "mimeType": "image/png" }],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 24, "type": "VEC3" },
            { "bufferView": 1, "componentType": 5126, "count": 24, "type": "VEC2" },
            { "bufferView": 2, "componentType": 5123, "count": 36, "type": "SCALAR" },
        ],
        "bufferViews": views,
    });
    (info, bytes)
}

fn read(info: &Value, bytes: &[u8]) -> Loaded {
    glb::read(&pack(info.clone(), bytes), "box").unwrap()
}

#[test]
fn a_box_stands_up_in_millimeters() {
    let (info, bytes) = boxed();
    let out = read(&info, &bytes);
    assert_eq!(out.parts.len(), 1);
    assert_eq!(out.parts[0].name, "box");
    let (lo, hi) = out.parts[0].mesh.bounds();
    assert!((hi - lo - glam::DVec3::new(20.0, 40.0, 100.0)).length() < 1e-3, "{lo} {hi}");
    // Large triangles are split without opening the shape.
    assert!(out.parts[0].mesh.tris.len() > 10_000);
    let part = out.parts.into_iter().next().unwrap();
    let (solid, repairs) = part.mesh.into_solid().unwrap();
    assert!(repairs.is_empty(), "{repairs:?}");
    assert!((solid.volume() - 80_000.0).abs() < 1.0);
}

#[test]
fn the_picture_becomes_filaments() {
    let (info, bytes) = boxed();
    let mut out = read(&info, &bytes);
    let skin = Skin::new(&out.parts, &out.skins).unwrap();
    assert_eq!((skin.good(), skin.most()), (2, 2));
    let mut colors = skin.idea(2).to_vec();
    colors.sort();
    assert_eq!(colors, [[30, 40, 200], [200, 30, 30]]);
    let sorted = skin.sort(&colors);
    assert!(sorted.shares.iter().all(|s| (s - 0.5).abs() < 0.02));
    skin::paint(&mut out.parts, &out.skins, &sorted);
    let mesh = &out.parts[0].mesh;
    for (t, paint) in mesh.tris.iter().zip(&mesh.paint) {
        let z = t.iter().map(|&i| mesh.verts[i as usize].z).sum::<f64>() / 3.0;
        assert_eq!(*paint == 2, z < 50.0, "at {z}");
    }
    // A filament of one's own choice takes what is most like it.
    let mine = skin.sort(&[[40, 60, 160], [255, 90, 60], [250, 250, 250]]);
    assert!((mine.shares[1] - 0.5).abs() < 0.02 && mine.shares[2] == 0.0);
    // The pictures show both colors, upright.
    for back in [false, true] {
        let picture = skin.picture(back, Some((&colors, &sorted)));
        let [wide, high] = seamcutter::skin::VIEW;
        let at = |y: usize| &picture[(y * wide + wide / 2) * 4..][..4];
        assert!(at(high / 4)[2] > at(high / 4)[0] && at(high * 3 / 4)[0] > at(high * 3 / 4)[2]);
        assert_eq!(at(0)[3], 0);
        assert_eq!(skin.at(back, wide / 2, high / 4), Some([30, 40, 200]));
        assert_eq!(skin.at(back, wide, 0), None);
    }
}

#[test]
fn colors_come_from_tints_and_corners_too() {
    let (mut info, bytes) = boxed();
    info["materials"] = json!([{ "pbrMetallicRoughness": { "baseColorFactor": [1.0, 0.0, 0.0, 1.0] } }]);
    let out = read(&info, &bytes);
    assert_eq!(out.parts[0].mesh.tris.len(), 12);
    assert!(out.skins[0].iter().all(|c| *c == [255, 0, 0]));
    // No material at all leaves nothing to sort.
    info["meshes"][0]["primitives"][0].as_object_mut().unwrap().remove("material");
    let out = read(&info, &bytes);
    assert!(out.skins[0].is_empty() && Skin::new(&out.parts, &out.skins).is_none());
    // Places double as colors here: blue goes up along one axis.
    info["meshes"][0]["primitives"][0]["attributes"]["COLOR_0"] = json!(0);
    let out = read(&info, &bytes);
    assert_eq!(out.skins[0].len(), out.parts[0].mesh.tris.len());
}

#[test]
fn shapes_are_placed_and_mirrored() {
    let (mut info, bytes) = boxed();
    info["nodes"] = json!([
        { "children": [1, 2], "scale": [2.0, 2.0, 2.0] },
        { "mesh": 0, "name": "left", "scale": [-1.0, 1.0, 1.0] },
        { "mesh": 0, "name": "right", "translation": [0.05, 0.0, 0.0] },
    ]);
    let out = read(&info, &bytes);
    assert_eq!(out.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["left", "right"]);
    assert_eq!(out.parts[0].group, out.parts[1].group);
    assert!((out.parts[0].mesh.bounds().0.x + 40.0).abs() < 1e-3);
    assert!((out.parts[1].mesh.bounds().0.x - 100.0).abs() < 1e-3);
    for part in &out.parts {
        assert!((part.mesh.signed_volume() - 640_000.0).abs() < 10.0);
    }
}

#[test]
fn what_cant_be_read_says_so() {
    let (info, bytes) = boxed();
    let whole = pack(info.clone(), &bytes);
    let fails = |info: &Value| glb::read(&pack(info.clone(), &bytes), "x").err().unwrap();
    let mut packed = info.clone();
    packed["extensionsRequired"] = json!(["KHR_draco_mesh_compression"]);
    assert!(fails(&packed).contains("compressed"));
    let mut wrong = info.clone();
    wrong["accessors"][0]["count"] = json!(100_000);
    assert!(fails(&wrong).contains("damaged"));
    wrong["accessors"][0]["count"] = json!(4);
    assert!(fails(&wrong).contains("damaged"));
    let mut round = info.clone();
    round["nodes"][0]["children"] = json!([0]);
    assert!(fails(&round).contains("damaged"));
    for cut in (0..whole.len()).step_by(97) {
        let _ = glb::read(&whole[..cut], "x");
    }
    // A broken picture costs the colors, not the shape.
    let mut blind = info;
    blind["images"][0]["bufferView"] = json!(0);
    let out = read(&blind, &bytes);
    assert_eq!((out.parts.len(), out.notes.len()), (1, 1));
}

#[test]
fn files_are_told_by_content() {
    let (info, bytes) = boxed();
    let path = std::env::temp_dir().join(format!("seamcutter-{}.stl", std::process::id()));
    std::fs::write(&path, pack(info, &bytes)).unwrap();
    let out = load(&path);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(out.unwrap().skins.len(), 1);
}
