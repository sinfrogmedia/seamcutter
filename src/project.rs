//! Saving work and coming back to it.
//!
//! A project is a zip with `project.json`, which has the app's own state and the
//! size of each mesh, and `meshes/0`, `meshes/1`... with their numbers. Those are
//! kept bit for bit, so a cut made after opening is the same as one made before.
//! To get solids back use `Manifold::from_mesh_gl64(&mesh.to_gl())`. All that
//! does is tidy up needles too thin to have a direction, if there are any.
//! `picture.png` shows what is in the project; older ones don't have it.
//!
//! `Mesh::into_solid` is for models from elsewhere: it repairs, which is slow and
//! may merge or turn surfaces.

use crate::files::replace;
use crate::mesh::Mesh;
use crate::paint;
use glam::DVec3;
use serde_json::{Value, json};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;

pub const EXTENSION: &str = "seamcut";

/// Goes up when older versions of the app can't read the files any more.
const FORMAT: u64 = 1;
/// Far more than anyone works with, to stop damaged files from filling up the
/// memory.
const MOST_MESHES: usize = 10_000;
const MOST_NUMBERS: usize = 160_000_000;
const MOST_STATE: u64 = 64 << 20;
const MOST_PICTURE: u64 = 8 << 20;

const DAMAGED: &str = "This project file is damaged.";

/// `state` is any JSON owned by the app; it refers to meshes by index.
pub fn write(path: &Path, state: &Value, meshes: &[&Mesh], picture: Option<&[u8]>) -> Result<(), String> {
    // Nothing is written that couldn't be read back.
    let mut left = MOST_NUMBERS;
    let mut sizes = Vec::with_capacity(meshes.len());
    for mesh in meshes {
        let (verts, tris, paint) = (mesh.verts.len(), mesh.tris.len(), mesh.paint.len());
        left = left.checked_sub(verts.saturating_add(tris)).ok_or("This project is too large.")?;
        check(mesh).map_err(|e| format!("Couldn't save the project: {e}."))?;
        sizes.push(json!({ "corners": verts, "triangles": tris, "painted": paint > 0 }));
    }
    let info = json!({ "format": FORMAT, "meshes": sizes, "state": state });
    let info = serde_json::to_vec(&info).map_err(|e| format!("Couldn't save the project: {e}"))?;
    let readable = serde_json::from_slice::<Value>(&info).is_ok();
    if meshes.len() > MOST_MESHES || info.len() as u64 > MOST_STATE || !readable {
        return Err("This project is too large.".into());
    }
    replace(path, |out| {
        let mut zip = zip::ZipWriter::new(out);
        // More effort hardly makes these smaller.
        let options = SimpleFileOptions::default().compression_level(Some(3)).large_file(true);
        zip.start_file("project.json", options)?;
        zip.write_all(&info)?;
        if let Some(picture) = picture {
            zip.start_file("picture.png", options)?;
            zip.write_all(picture)?;
        }
        for (i, mesh) in meshes.iter().enumerate() {
            zip.start_file(format!("meshes/{i}"), options)?;
            for axis in 0..3 {
                let bits = mesh.verts.iter().map(|v| v[axis].to_bits());
                zip.write_all(&pack(bits, |b| b.to_le_bytes()))?;
            }
            let corners = mesh.tris.iter().flatten().copied();
            zip.write_all(&pack(corners, |c| c.to_le_bytes()))?;
            zip.write_all(&mesh.paint)?;
        }
        Ok(zip.finish()?)
    })
}

pub fn read(path: &Path) -> Result<(Value, Vec<Mesh>), String> {
    read_some(path, |_, _| true)
}

/// Only the state and the picture, which is quick.
pub fn peek(path: &Path) -> Result<(Value, Option<Vec<u8>>), String> {
    let (mut zip, mut info) = open(path)?;
    let mut picture = Vec::new();
    let found = zip.by_name("picture.png").is_ok_and(|entry| {
        entry.take(MOST_PICTURE).read_to_end(&mut picture).is_ok()
    });
    Ok((info["state"].take(), found.then_some(picture)))
}

type Archive = zip::ZipArchive<BufReader<File>>;

fn open(path: &Path) -> Result<(Archive, Value), String> {
    let file = File::open(path).map_err(|e| format!("Couldn't open the project: {e}"))?;
    let mut zip = zip::ZipArchive::new(BufReader::new(file))
        .map_err(|_| "This is not a SeamCutter project, or it is damaged.")?;
    let info = {
        let entry = zip.by_name("project.json");
        let entry = entry.map_err(|_| "This is not a SeamCutter project, or it is damaged.")?;
        let mut data = Vec::new();
        entry.take(MOST_STATE + 1).read_to_end(&mut data).map_err(|_| DAMAGED)?;
        if data.len() as u64 > MOST_STATE {
            return Err(DAMAGED.into());
        }
        data
    };
    let info: Value = serde_json::from_slice(&info).map_err(|_| DAMAGED)?;
    match info["format"].as_u64() {
        Some(1..=FORMAT) => {}
        Some(n) if n > FORMAT => {
            return Err("This project was saved by a newer version of SeamCutter. \
                        Update SeamCutter to open it."
                .into());
        }
        _ => return Err(DAMAGED.into()),
    }
    Ok((zip, info))
}

/// Leaves meshes empty that aren't wanted, going by the state and their index.
pub fn read_some(
    path: &Path,
    want: impl Fn(&Value, usize) -> bool,
) -> Result<(Value, Vec<Mesh>), String> {
    let (mut zip, mut info) = open(path)?;
    let sizes = info["meshes"].as_array().filter(|m| m.len() <= MOST_MESHES).ok_or(DAMAGED)?;
    let mut left = MOST_NUMBERS;
    let mut meshes = Vec::with_capacity(sizes.len());
    for (i, size) in sizes.iter().enumerate() {
        if !want(&info["state"], i) {
            meshes.push(Mesh::default());
            continue;
        }
        let count = |key: &str| {
            size[key].as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| *n <= MOST_NUMBERS)
        };
        let (verts, tris) = count("corners").zip(count("triangles")).ok_or(DAMAGED)?;
        let painted = size["painted"].as_bool().ok_or(DAMAGED)?;
        left = left.checked_sub(verts + tris).ok_or(DAMAGED)?;
        let mut entry = zip.by_name(&format!("meshes/{i}")).map_err(|_| DAMAGED)?;
        let mesh = read_mesh(&mut entry, verts, tris, painted)?;
        // Reading on to the end also checks that the contents are intact.
        if !matches!(entry.read(&mut [0]), Ok(0)) {
            return Err(DAMAGED.into());
        }
        check(&mesh).map_err(|_| DAMAGED)?;
        meshes.push(mesh);
    }
    Ok((info["state"].take(), meshes))
}

fn read_mesh(from: &mut impl Read, verts: usize, tris: usize, painted: bool) -> Result<Mesh, String> {
    // Memory is only taken for what is really in the file.
    let mut part = |size: usize| {
        let mut data = Vec::new();
        match from.by_ref().take(size as u64).read_to_end(&mut data) {
            Ok(n) if n == size => Ok(data),
            _ => Err(DAMAGED),
        }
    };
    let mut axis = || part(verts * 8).map(|d| unpack(&d, u64::from_le_bytes));
    let (x, y, z) = (axis()?, axis()?, axis()?);
    let c = f64::from_bits;
    let verts = x.iter().zip(&y).zip(&z).map(|((x, y), z)| DVec3::new(c(*x), c(*y), c(*z)));
    let verts = verts.collect();
    let corners = unpack(&part(tris * 12)?, u32::from_le_bytes);
    let tris_list = corners.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let paint = part(if painted { tris } else { 0 })?;
    Ok(Mesh { verts, tris: tris_list, paint })
}

fn check(mesh: &Mesh) -> Result<(), &'static str> {
    if mesh.verts.iter().any(|v| !v.is_finite()) {
        return Err("a piece has invalid coordinates");
    }
    if mesh.tris.iter().flatten().any(|&i| i as usize >= mesh.verts.len()) {
        return Err("a piece has a triangle with a missing corner");
    }
    let painted = mesh.paint.len() == mesh.tris.len() || mesh.paint.is_empty();
    if !painted || mesh.paint.iter().any(|&p| p > paint::MOST) {
        return Err("a piece has invalid colors");
    }
    Ok(())
}

/// Numbers next to each other in a mesh are alike. Storing how each differs from
/// the one before, all first bytes together, then all second bytes, and so on,
/// makes them much easier to compress.
fn pack<T, const N: usize>(values: impl Iterator<Item = T>, bytes: impl Fn(T) -> [u8; N]) -> Vec<u8> {
    let mut last = [0; N];
    let mut planes = vec![Vec::with_capacity(values.size_hint().0); N];
    for value in values {
        let now = bytes(value);
        for k in 0..N {
            planes[k].push(now[k] ^ last[k]);
        }
        last = now;
    }
    planes.concat()
}

fn unpack<T, const N: usize>(data: &[u8], value: impl Fn([u8; N]) -> T) -> Vec<T> {
    let count = data.len() / N;
    let mut last = [0; N];
    (0..count)
        .map(|i| {
            for k in 0..N {
                last[k] ^= data[k * count + i];
            }
            value(last)
        })
        .collect()
}
