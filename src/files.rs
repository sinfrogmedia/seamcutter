//! Reading models, and writing STL and 3MF files.

use crate::glb;
use crate::mesh::Mesh;
use crate::paint::{self, Paint};
use serde::{Deserialize, Serialize};
use glam::{DAffine3, DMat3, DQuat, DVec3};
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;

/// Parts that are printed together as one object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: u64,
    pub name: String,
}

/// One separate body found in a file.
pub struct Part {
    pub name: String,
    pub mesh: Mesh,
    pub group: Option<Group>,
    /// The filament number, as slicers name it.
    pub settings: Settings,
}

pub type Settings = Vec<(String, String)>;

impl Part {
    pub fn new(name: impl Into<String>, mesh: Mesh) -> Self {
        Self { name: name.into(), mesh, group: None, settings: vec![] }
    }
}

#[derive(Default)]
pub struct Loaded {
    pub parts: Vec<Part>,
    pub notes: Vec<String>,
    /// The color of each filament, if the file says.
    pub filaments: Vec<[u8; 3]>,
    /// The color of each triangle of each part, if it came with a picture. It has
    /// yet to be turned into filaments. Shapes then come at any size.
    pub skins: Vec<Vec<[u8; 3]>>,
    /// SeamCutter wrote it, so its parts need no repair.
    pub own: bool,
}

/// Marks files as written by SeamCutter.
const MADE_BY: &str = "<metadata name=\"Application\">SeamCutter</metadata>";

pub fn load(path: &Path) -> Result<Loaded, String> {
    let data = fs::read(path).map_err(|e| format!("Couldn't open the file: {e}"))?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    // Go by content, since a wrong extension is common in downloads.
    if data.starts_with(b"PK") {
        read_3mf(&data, &stem)
    } else if glb::is_glb(&data) {
        glb::read(&data, &stem)
    } else {
        let mesh = read_stl(&data)?;
        Ok(Loaded { parts: vec![Part::new(stem, mesh)], ..Default::default() })
    }
}

// ---------------------------------------------------------------- STL

pub fn read_stl(data: &[u8]) -> Result<Mesh, String> {
    let count = data
        .get(80..84)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let binary_len = count.map(|n| 84 + n * 50);
    let text = data.trim_ascii_start().starts_with(b"solid");
    let points = match binary_len {
        // Some binary files also start with "solid", so an exact length wins.
        Some(len) if len == data.len() || (!text && len < data.len()) => {
            let mut points = Vec::with_capacity(count.unwrap() * 3);
            for tri in data[84..len].chunks_exact(50) {
                for corner in tri[12..48].chunks_exact(12) {
                    let c = |i: usize| {
                        f32::from_le_bytes(corner[i..i + 4].try_into().unwrap()) as f64
                    };
                    points.push(DVec3::new(c(0), c(4), c(8)));
                }
            }
            points
        }
        _ if text => read_ascii_stl(data)?,
        _ => return Err("This doesn't look like a complete STL, 3MF or GLB file.".into()),
    };
    if points.is_empty() {
        return Err("This STL file has no triangles in it.".into());
    }
    let tris = (0..points.len() as u32 / 3).map(|i| [i * 3, i * 3 + 1, i * 3 + 2]).collect();
    Ok(Mesh { verts: points, tris, ..Default::default() })
}

fn read_ascii_stl(data: &[u8]) -> Result<Vec<DVec3>, String> {
    let text = String::from_utf8_lossy(data);
    let mut words = text.split_ascii_whitespace();
    let mut points = Vec::new();
    while let Some(word) = words.next() {
        if word.eq_ignore_ascii_case("vertex") {
            let mut c = || words.next().and_then(|w| w.parse::<f64>().ok());
            match (c(), c(), c()) {
                (Some(x), Some(y), Some(z)) => points.push(DVec3::new(x, y, z)),
                _ => return Err("This STL file has a damaged coordinate in it.".into()),
            }
        }
    }
    if points.len() % 3 != 0 {
        return Err("This STL file ends partway through a triangle.".into());
    }
    Ok(points)
}

/// Writes a file through `fill`. One that is already there is only replaced
/// once the new one is complete.
pub(crate) fn replace(
    path: &Path,
    fill: impl FnOnce(BufWriter<File>) -> Result<BufWriter<File>, Box<dyn std::error::Error>>,
) -> Result<(), String> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".part");
    let draft = path.with_file_name(name);
    let run = || -> Result<(), Box<dyn std::error::Error>> {
        let out = fill(BufWriter::new(File::create(&draft)?))?;
        out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        Ok(fs::rename(&draft, path)?)
    };
    run().map_err(|e| {
        let _ = fs::remove_file(&draft);
        format!("Couldn't write {}: {e}", path.display())
    })
}

pub fn write_stl(path: &Path, mesh: &Mesh) -> Result<(), String> {
    replace(path, |mut out| {
        let mut header = [0u8; 80];
        header[..10].copy_from_slice(b"SeamCutter");
        out.write_all(&header)?;
        out.write_all(&(mesh.tris.len() as u32).to_le_bytes())?;
        for t in &mesh.tris {
            let p = t.map(|i| mesh.verts[i as usize]);
            let normal = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
            for v in [normal, p[0], p[1], p[2]] {
                for c in v.to_array() {
                    out.write_all(&(c as f32).to_le_bytes())?;
                }
            }
            out.write_all(&[0, 0])?;
        }
        Ok(out)
    })
}

// ---------------------------------------------------------------- 3MF

struct Component {
    path: Option<String>,
    id: String,
    transform: DAffine3,
}

#[derive(Default)]
struct Object {
    name: Option<String>,
    printable: bool,
    mesh: Mesh,
    components: Vec<Component>,
}

#[derive(Default)]
struct Model {
    scale: f64,
    objects: HashMap<String, Object>,
    items: Vec<Component>,
    /// Has colors in a form that isn't read, or that is damaged.
    unread: bool,
    /// The material of the first triangle that has one.
    material: Option<[Option<String>; 2]>,
}

/// Names and roles that Bambu Studio and OrcaSlicer store beside the model.
#[derive(Default)]
struct SlicerSettings {
    objects: HashMap<String, String>,
    parts: HashMap<(String, String), (Option<String>, bool)>,
    /// Print settings of an object, or of a part in it.
    print: HashMap<(String, Option<String>), Settings>,
}

/// Only the filament is kept. Slicers let settings such as the infill or the
/// number of walls in a file win over what the user picks for the whole print.
fn is_kept(key: &str) -> bool {
    key == "extruder"
}

type Zip<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

fn read_entry(zip: &mut Zip, name: &str) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    zip.by_name(name.trim_start_matches('/')).ok()?.read_to_end(&mut data).ok()?;
    Some(data)
}

fn attr(e: &BytesStart, name: &str) -> Option<String> {
    e.attributes().flatten().find_map(|a| {
        (a.key.local_name().as_ref() == name)
            .then(|| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned()))
            .flatten()
    })
}

fn number<T: std::str::FromStr>(e: &BytesStart, name: &str) -> Result<T, String> {
    attr(e, name)
        .and_then(|v| v.trim().parse().ok())
        .ok_or_else(|| format!("This 3MF file has a missing or damaged \"{name}\" value."))
}

fn component(e: &BytesStart) -> Result<Component, String> {
    let transform = match attr(e, "transform") {
        None => DAffine3::IDENTITY,
        Some(text) => {
            let n: Vec<f64> = text.split_whitespace().filter_map(|w| w.parse().ok()).collect();
            let cols: [f64; 12] =
                n.try_into().map_err(|_| "This 3MF file has a damaged position in it.")?;
            DAffine3::from_cols_array(&cols)
        }
    };
    Ok(Component {
        path: attr(e, "path"),
        id: attr(e, "objectid").ok_or("This 3MF file refers to an unnamed object.")?,
        transform,
    })
}

/// Corners or triangles from a stretch of a file.
#[derive(Default)]
struct Block {
    verts: Vec<DVec3>,
    tris: Vec<[u32; 3]>,
    paints: Vec<Paint>,
    unread: bool,
    material: Option<[Option<String>; 2]>,
}

impl Block {
    fn read(data: &[u8]) -> Result<Self, String> {
        let mut xml = quick_xml::Reader::from_reader(data);
        // The end of the last element may be in the next stretch.
        xml.config_mut().check_end_names = false;
        xml.config_mut().allow_unmatched_ends = true;
        let mut out = Self::default();
        loop {
            let event = xml.read_event().map_err(|e| format!("This 3MF file is damaged: {e}"))?;
            let e = match &event {
                Event::Start(e) | Event::Empty(e) => e,
                Event::Eof => return Ok(out),
                _ => continue,
            };
            match e.local_name().as_ref() {
                "vertex" => {
                    out.verts.push(DVec3::new(number(e, "x")?, number(e, "y")?, number(e, "z")?));
                }
                "triangle" => out.triangle(e)?,
                _ => {}
            }
        }
    }

    fn triangle(&mut self, e: &BytesStart) -> Result<(), String> {
        self.tris.push([number(e, "v1")?, number(e, "v2")?, number(e, "v3")?]);
        let text = attr(e, "paint_color").or_else(|| attr(e, "mmu_segmentation"));
        let paint = match text.as_deref() {
            None | Some("") => Some(Paint::Plain(0)),
            Some(text) => Paint::parse(text),
        };
        self.unread |= paint.is_none();
        self.paints.push(paint.unwrap_or(Paint::Plain(0)));
        // One material for everything says nothing worth a warning.
        if let Some(pid) = attr(e, "pid") {
            let own = [Some(pid), attr(e, "p1")];
            let other = |k| attr(e, k).is_some_and(|p| Some(p) != own[1]);
            self.unread |= other("p2") || other("p3");
            self.unread |= self.material.as_ref().is_some_and(|m| *m != own);
            self.material.get_or_insert(own);
        }
        Ok(())
    }
}

/// The length of a list of elements, up to the tag that ends it.
fn list_length(data: &[u8], name: &str) -> usize {
    for at in memchr::memmem::find_iter(data, name) {
        let rest = data.get(at + name.len()).copied().unwrap_or(b'>');
        let open = data[..at].iter().rposition(|&b| b == b'<').unwrap_or(0);
        let prefix = &data[open..at];
        let ends = prefix.starts_with(b"</") && (prefix.len() == 2 || prefix.ends_with(b":"));
        let last = |mark: &[u8]| memchr::memmem::rfind(&data[..open], mark);
        if ends && (rest == b'>' || rest.is_ascii_whitespace()) && last(b"<!--") <= last(b"-->") {
            return open;
        }
    }
    data.len()
}

/// Reads a long list of elements on all processors.
fn read_list(data: &[u8]) -> Result<Vec<Block>, String> {
    const SHARE: usize = 1 << 21;
    let mut stretches = Vec::new();
    let mut from = 0;
    // Comments and the like could have anything in them.
    let plain = memchr::memmem::find(data, b"<!").is_none();
    while plain && data.len() - from > SHARE {
        // Up to the start of an element.
        let starts = |i: &usize| data[i + from + SHARE + 1..].first().is_some_and(|b| *b != b'/');
        let Some(i) = memchr::memchr_iter(b'<', &data[from + SHARE..]).find(starts) else { break };
        stretches.push(&data[from..from + SHARE + i]);
        from += SHARE + i;
    }
    stretches.push(&data[from..]);
    crate::around::side_by_side(&stretches, |d| Block::read(d)).into_iter().collect()
}

fn read_model(data: &[u8]) -> Result<Model, String> {
    let mut left = data;
    let mut xml = quick_xml::Reader::from_reader(left);
    // Long lists are read apart from the rest, so their ends don't show up.
    xml.config_mut().check_end_names = false;
    xml.config_mut().allow_unmatched_ends = true;
    let mut model = Model { scale: 1.0, ..Default::default() };
    let mut current: Option<(String, Object)> = None;
    let mut paints: Vec<Paint> = Vec::new();
    loop {
        let event = xml
            .read_event()
            .map_err(|e| format!("This 3MF file is damaged: {e}"))?;
        let (e, empty) = match &event {
            Event::Start(e) => (e, false),
            Event::Empty(e) => (e, true),
            Event::End(e) => {
                if e.local_name().as_ref() == "object" {
                    let paints = std::mem::take(&mut paints);
                    if let Some((_, object)) = &mut current
                        && paints.iter().any(|p| *p != Paint::Plain(0))
                    {
                        object.mesh = paint::divide(std::mem::take(&mut object.mesh), paints);
                    }
                    model.objects.extend(current.take());
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        match e.local_name().as_ref() {
            "model" => {
                model.scale = match attr(e, "unit").as_deref() {
                    Some("micron") => 0.001,
                    Some("centimeter") => 10.0,
                    Some("inch") => 25.4,
                    Some("foot") => 304.8,
                    Some("meter") => 1000.0,
                    _ => 1.0,
                }
            }
            "object" => {
                let id = attr(e, "id").ok_or("This 3MF file has an object without an id.")?;
                let object = Object {
                    name: attr(e, "name").filter(|n| !n.trim().is_empty()),
                    printable: attr(e, "type").is_none_or(|t| t == "model"),
                    ..Default::default()
                };
                if empty {
                    model.objects.insert(id, object);
                } else {
                    current = Some((id, object));
                }
            }
            "vertices" | "triangles" if !empty => {
                let from = xml.buffer_position() as usize;
                let name = if e.local_name().as_ref() == "vertices" { "vertices" } else { "triangles" };
                let long = list_length(&left[from..], name);
                let list = read_list(&left[from..from + long])?;
                if let Some((_, object)) = &mut current {
                    for mut block in list {
                        object.mesh.verts.append(&mut block.verts);
                        let count = object.mesh.verts.len();
                        if block.tris.iter().flatten().any(|&i| i as usize >= count) {
                            return Err("This 3MF file has a triangle with a missing corner.".into());
                        }
                        object.mesh.tris.append(&mut block.tris);
                        paints.append(&mut block.paints);
                        model.unread |= block.unread;
                        if let Some(own) = block.material {
                            model.unread |= model.material.as_ref().is_some_and(|m| *m != own);
                            model.material.get_or_insert(own);
                        }
                    }
                }
                left = &left[from + long..];
                xml = quick_xml::Reader::from_reader(left);
                xml.config_mut().check_end_names = false;
                xml.config_mut().allow_unmatched_ends = true;
            }
            "component" => {
                if let Some((_, object)) = &mut current {
                    object.components.push(component(e)?);
                }
            }
            "item" => model.items.push(component(e)?),
            _ => {}
        }
    }
    Ok(model)
}

fn read_slicer_settings(data: &[u8]) -> SlicerSettings {
    let mut xml = quick_xml::Reader::from_reader(data);
    let mut out = SlicerSettings::default();
    let mut object = String::new();
    let mut part: Option<String> = None;
    while let Ok(event) = xml.read_event() {
        match &event {
            Event::Start(e) if e.local_name().as_ref() == "object" => {
                object = attr(e, "id").unwrap_or_default();
            }
            Event::Start(e) if e.local_name().as_ref() == "part" => {
                let id = attr(e, "id").unwrap_or_default();
                let solid = attr(e, "subtype").is_none_or(|s| s == "normal_part");
                out.parts.insert((object.clone(), id.clone()), (None, solid));
                part = Some(id);
            }
            Event::End(e) if e.local_name().as_ref() == "part" => part = None,
            Event::Empty(e)
                if e.local_name().as_ref() == "metadata"
                    && attr(e, "key").is_some_and(|k| is_kept(&k)) =>
            {
                if let (Some(key), Some(value)) = (attr(e, "key"), attr(e, "value")) {
                    out.print.entry((object.clone(), part.clone())).or_default().push((key, value));
                }
            }
            Event::Empty(e)
                if e.local_name().as_ref() == "metadata"
                    && attr(e, "key").as_deref() == Some("name") =>
            {
                let Some(name) = attr(e, "value").filter(|n| !n.trim().is_empty()) else {
                    continue;
                };
                match &part {
                    Some(id) => {
                        if let Some(p) = out.parts.get_mut(&(object.clone(), id.clone())) {
                            p.0 = Some(name);
                        }
                    }
                    None => {
                        out.objects.insert(object.clone(), name);
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

struct Collector<'a> {
    zip: Zip<'a>,
    models: HashMap<String, Model>,
    settings: SlicerSettings,
    out: Loaded,
    skipped: usize,
}

impl Collector<'_> {
    fn ensure_model(&mut self, path: &str) -> Result<(), String> {
        if !self.models.contains_key(path) {
            let data = read_entry(&mut self.zip, path)
                .ok_or("This 3MF file is missing one of its models.")?;
            self.models.insert(path.to_owned(), read_model(&data)?);
        }
        Ok(())
    }

    fn collect(
        &mut self,
        path: &str,
        id: &str,
        transform: DAffine3,
        name: Option<&str>,
        settings: Settings,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 32 {
            return Err("This 3MF file has objects that contain themselves.".into());
        }
        self.ensure_model(path)?;
        let model = &self.models[path];
        let Some(object) = model.objects.get(id) else {
            return Err("This 3MF file refers to an object that isn't there.".into());
        };
        if !object.printable {
            self.skipped += 1;
            return Ok(());
        }
        let own_name = object.name.as_deref().or(self.settings.objects.get(id).map(|n| n.as_str()));
        let name = name.or(own_name).map(str::to_owned);
        let own_settings = self.settings.print.get(&(id.to_owned(), None));
        let settings = overlay(settings, own_settings);
        if !object.mesh.tris.is_empty() {
            let mut mesh = object.mesh.clone();
            for v in &mut mesh.verts {
                *v = transform.transform_point3(*v) * model.scale;
            }
            if transform.matrix3.determinant() < 0.0 {
                mesh.tris.iter_mut().for_each(|t| t.swap(1, 2));
            }
            let name = name.clone().unwrap_or_else(|| format!("Part {}", self.out.parts.len() + 1));
            self.out.parts.push(Part { name, mesh, group: None, settings: settings.clone() });
        }
        let children: Vec<_> = object
            .components
            .iter()
            .map(|c| {
                (c.path.clone().unwrap_or_else(|| path.to_owned()), c.id.clone(), c.transform)
            })
            .collect();
        let several = children.len() > 1;
        for (child_path, child_id, child_transform) in children {
            let part = self.settings.parts.get(&(id.to_owned(), child_id.clone())).cloned();
            if part.as_ref().is_some_and(|p| !p.1) {
                self.skipped += 1;
                continue;
            }
            let part_name = part.and_then(|p| p.0);
            let part_settings = self.settings.print.get(&(id.to_owned(), Some(child_id.clone())));
            // A single child keeps its parent's name.
            let child_name = if several { part_name } else { name.clone().or(part_name) };
            self.collect(
                &child_path,
                &child_id,
                transform * child_transform,
                child_name.as_deref(),
                overlay(settings.clone(), part_settings),
                depth + 1,
            )?;
        }
        Ok(())
    }
}

/// `base` with `over` taking its place where both have a setting.
fn overlay(mut base: Settings, over: Option<&Settings>) -> Settings {
    for (key, value) in over.into_iter().flatten() {
        match base.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = value.clone(),
            None => base.push((key.clone(), value.clone())),
        }
    }
    base
}

fn root_model_path(zip: &mut Zip) -> Option<String> {
    if let Some(rels) = read_entry(zip, "_rels/.rels") {
        let mut xml = quick_xml::Reader::from_reader(&rels[..]);
        while let Ok(event) = xml.read_event() {
            match &event {
                Event::Start(e) | Event::Empty(e)
                    if attr(e, "Type").is_some_and(|t| t.ends_with("/3dmodel")) =>
                {
                    return attr(e, "Target");
                }
                Event::Eof => break,
                _ => {}
            }
        }
    }
    zip.file_names()
        .find(|n| n.to_ascii_lowercase().ends_with(".model"))
        .map(str::to_owned)
}

pub fn read_3mf(data: &[u8], fallback_name: &str) -> Result<Loaded, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data))
        .map_err(|e| format!("This 3MF file is damaged: {e}"))?;
    let root = root_model_path(&mut zip).ok_or("There is no 3D model inside this file.")?;
    let settings = read_entry(&mut zip, "Metadata/model_settings.config")
        .map(|d| read_slicer_settings(&d))
        .unwrap_or_default();
    let mut start = Vec::new();
    if let Ok(entry) = zip.by_name(root.trim_start_matches('/')) {
        let _ = entry.take(4096).read_to_end(&mut start);
    }
    let start = String::from_utf8_lossy(&start);
    let own = start.contains(MADE_BY);
    let out = Loaded { own, ..Default::default() };
    let mut c = Collector { zip, models: HashMap::new(), settings, out, skipped: 0 };
    c.ensure_model(&root)?;
    let items: Vec<_> = c.models[&root]
        .items
        .iter()
        .map(|i| (i.path.clone().unwrap_or_else(|| root.clone()), i.id.clone(), i.transform))
        .collect();
    for (n, (path, id, transform)) in items.into_iter().enumerate() {
        let first = c.out.parts.len();
        c.collect(&path, &id, transform, None, vec![], 0)?;
        if c.out.parts.len() > first + 1 {
            let own = c.models.get(&path).and_then(|m| m.objects.get(&id)?.name.clone());
            // Some programs name the object after its first part.
            let name = c
                .settings
                .objects
                .get(&id)
                .cloned()
                .or(own)
                .filter(|n| c.out.parts[first..].iter().all(|p| p.name != *n))
                .unwrap_or_else(|| fallback_name.to_owned());
            let group = Group { id: n as u64, name };
            c.out.parts[first..].iter_mut().for_each(|p| p.group = Some(group.clone()));
        }
    }
    let unread = c.models.values().any(|m| m.unread);
    let mut out = c.out;
    out.filaments = read_entry(&mut c.zip, "Metadata/project_settings.config")
        .or_else(|| read_entry(&mut c.zip, "Metadata/Slic3r_PE.config"))
        .map(|d| filament_colors(&String::from_utf8_lossy(&d)))
        .unwrap_or_else(|| if own { filament_colors(&start) } else { vec![] });
    if out.parts.is_empty() {
        return Err("This 3MF file has no printable objects in it.".into());
    }
    if out.parts.len() == 1 && out.parts[0].name == "Part 1" {
        out.parts[0].name = fallback_name.to_owned();
    }
    if c.skipped > 0 {
        out.notes.push(format!("Left out {} support or modifier shape(s).", c.skipped));
    }
    if unread {
        out.notes.push("Some colors in this file couldn't be read.".into());
    }
    Ok(out)
}

/// The filament colors in a slicer's settings, which are a list in JSON or one
/// line with semicolons.
fn filament_colors(settings: &str) -> Vec<[u8; 3]> {
    let list = ["\"filament_colour\"", "extruder_colour =", "filament_colour ="]
        .iter()
        .filter_map(|key| {
            let after = &settings[settings.find(key)? + key.len()..];
            let end = if key.starts_with('"') { ']' } else { '\n' };
            Some(&after[..after.find(end)?])
        })
        .find(|list| list.contains('#'));
    let hex = |s: &str| u8::from_str_radix(s, 16).ok();
    list.into_iter()
        .flat_map(|l| l.split('#').skip(1))
        .map(|c| {
            let part = |i: usize| c.get(i..i + 2).and_then(hex);
            part(0).zip(part(2)).zip(part(4)).map_or([128; 3], |((r, g), b)| [r, g, b])
        })
        .collect()
}

fn escape(text: &str) -> String {
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    quick_xml::escape::escape(clean.as_str()).into_owned()
}

/// Which filaments show on some parts.
fn filaments_of(parts: &[Part]) -> [bool; 256] {
    let mut used = [false; 256];
    for part in parts {
        let own = part.settings.iter().find(|(key, _)| key == "extruder");
        let own = own.and_then(|(_, n)| n.parse::<u8>().ok()).unwrap_or(1).max(1);
        let paint = &part.mesh.paint;
        used[own as usize] |= paint.len() < part.mesh.tris.len() || paint.contains(&0);
        paint.iter().filter(|n| **n != 0).for_each(|n| used[*n as usize] = true);
    }
    used
}

/// Tells OrcaSlicer 2.5.5 and later what color each filament in use has. It is
/// what Orca writes for a published project: the colors go on top of whatever
/// presets are chosen there, and nothing else is set. Others skip it.
fn color_notes(used: &[bool; 256], filaments: &[[u8; 3]]) -> String {
    let last = (1..=filaments.len().min(255)).rfind(|&n| used[n]).unwrap_or(0);
    if last == 0 {
        return String::new();
    }
    let hex = |n: usize| {
        let [r, g, b] = filaments[n - 1];
        format!("#{r:02X}{g:02X}{b:02X}")
    };
    let all: Vec<String> = (1..=last).map(hex).collect();
    let slots: Vec<String> = (1..=last)
        .filter(|&n| used[n])
        .map(|n| format!(r##"{{"slot":{},"keys":[],"publish_color":true,"color":"{}"}}"##, n - 1, hex(n)))
        .collect();
    let note = |name: &str, value: &str| {
        format!("<metadata name=\"{name}\">{}</metadata>\n", quick_xml::escape::escape(value))
    };
    note("orca_published", "1")
        + &note("orca_published_config", &format!("filament_colour = {}\n", all.join(";")))
        + &note("orca_published_material_keys", &format!("[{}]", slots.join(",")))
}

/// Writes all parts into one 3MF as separate, named objects. `filaments` are
/// the colors that the slicer should show, if they are known.
pub fn write_3mf(path: &Path, parts: &[Part], filaments: &[[u8; 3]]) -> Result<(), String> {
    write_3mf_as(path, parts, filaments, &[], false)
}

/// The same. `order` has the numbers of all filaments in the order they are to
/// be numbered in, unless they keep theirs. With `close_gaps`, the filaments in use are numbered from 1 on,
/// whatever numbers are left out between them.
pub fn write_3mf_as(
    path: &Path,
    parts: &[Part],
    filaments: &[[u8; 3]],
    order: &[u8],
    close_gaps: bool,
) -> Result<(), String> {
    let mut used = filaments_of(parts);
    let mut number: [u8; 256] = std::array::from_fn(|n| n as u8);
    let mut filaments = filaments.to_vec();
    if !order.is_empty() {
        order.iter().zip(1..).for_each(|(&n, new)| number[n as usize] = new);
        let before = used;
        (0..256).for_each(|n| used[number[n] as usize] = before[n]);
        filaments = order.iter().map_while(|&n| filaments.get(n as usize - 1).copied()).collect();
    }
    if close_gaps {
        // A part that is painted all over may be made of one that isn't used.
        let old: Vec<usize> = (1..256).filter(|&n| used[n]).collect();
        let mut new = [1; 256];
        new[0] = 0;
        old.iter().zip(1..).for_each(|(&n, to)| new[n] = to);
        number = number.map(|n| new[n as usize]);
        filaments = old.iter().map_while(|&n| filaments.get(n - 1).copied()).collect();
        used = std::array::from_fn(|n| (1..=old.len()).contains(&n));
    }
    replace(path, |out| {
        let mut zip = zip::ZipWriter::new(out);
        let options = SimpleFileOptions::default();
        // Grouped parts share one object on the build plate.
        let mut objects: Vec<(&str, Vec<usize>)> = Vec::new();
        for set in grouped(parts) {
            let name = parts[set[0]].group.as_ref().map_or(&parts[set[0]].name, |g| &g.name);
            objects.push((name, set));
        }
        zip.start_file("[Content_Types].xml", options)?;
        zip.write_all(br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/><Default Extension="config" ContentType="application/xml"/></Types>"#)?;
        zip.start_file("Metadata/model_settings.config", options)?;
        let mut config = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>\n");
        let entry = |key: &str, value: &str| {
            let new = value.parse::<u8>().ok().filter(|_| key == "extruder");
            let new = new.map(|n| number[n as usize].to_string());
            let value = new.as_deref().unwrap_or(value);
            format!("<metadata key=\"{}\" value=\"{}\"/>\n", escape(key), escape(value))
        };
        // Slicers take the first filament for what has none, which may be
        // another one here.
        let first = |p: usize| {
            let set = parts[p].settings.iter().any(|(key, _)| key == "extruder");
            if set || number[1] == 1 { String::new() } else { entry("extruder", "1") }
        };
        for (i, (name, set)) in objects.iter().enumerate() {
            config += &format!("<object id=\"{}\">\n", parts.len() + i + 1);
            config += &entry("name", name);
            let kept = |p: usize| parts[p].settings.iter().filter(|(key, _)| is_kept(key));
            kept(set[0]).for_each(|(key, value)| config += &entry(key, value));
            config += &first(set[0]);
            for &p in set {
                config += &format!("<part id=\"{}\" subtype=\"normal_part\">\n", p + 1);
                config += &entry("name", &parts[p].name);
                // On a part of its own it would block changes to the object.
                if set.len() > 1 {
                    kept(p).for_each(|(key, value)| config += &entry(key, value));
                    config += &first(p);
                }
                config += "</part>\n";
            }
            config += "</object>\n";
        }
        zip.write_all((config + "</config>\n").as_bytes())?;
        zip.start_file("_rels/.rels", options)?;
        zip.write_all(br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#)?;
        zip.start_file("3D/3dmodel.model", options.large_file(true))?;
        let mut out = BufWriter::with_capacity(1 << 16, &mut zip);
        write!(out, r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
<metadata name="Application">SeamCutter</metadata>
"#)?;
        out.write_all(color_notes(&used, &filaments).as_bytes())?;
        out.write_all(b"<resources>\n")?;
        for (i, part) in parts.iter().enumerate() {
            let name = escape(&part.name);
            write!(out, "<object id=\"{}\" name=\"{name}\" type=\"model\"><mesh><vertices>\n", i + 1)?;
            for v in &part.mesh.verts {
                writeln!(out, "<vertex x=\"{:.6}\" y=\"{:.6}\" z=\"{:.6}\"/>", v.x, v.y, v.z)?;
            }
            out.write_all(b"</vertices><triangles>\n")?;
            for (i, t) in part.mesh.tris.iter().enumerate() {
                write!(out, "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"", t[0], t[1], t[2])?;
                match part.mesh.paint.get(i) {
                    None | Some(0) => out.write_all(b"/>\n")?,
                    Some(&p) => writeln!(out, " paint_color=\"{}\"/>", paint::text(number[p as usize]))?,
                }
            }
            out.write_all(b"</triangles></mesh></object>\n")?;
        }
        for (i, (name, set)) in objects.iter().enumerate() {
            let (id, name) = (parts.len() + i + 1, escape(name));
            write!(out, "<object id=\"{id}\" name=\"{name}\" type=\"model\"><components>")?;
            for p in set {
                write!(out, "<component objectid=\"{}\"/>", p + 1)?;
            }
            out.write_all(b"</components></object>\n")?;
        }
        out.write_all(b"</resources>\n<build>")?;
        for i in 1..=objects.len() {
            write!(out, "<item objectid=\"{}\"/>", parts.len() + i)?;
        }
        out.write_all(b"</build>\n</model>\n")?;
        out.flush()?;
        drop(out);
        Ok(zip.finish()?)
    })
}

// ---------------------------------------------------------------- export helpers

/// Indices of the parts in each object; ungrouped parts are on their own.
fn grouped(parts: &[Part]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let same = part.group.as_ref().and_then(|g| {
            out.iter_mut().find(|set| parts[set[0]].group.as_ref().is_some_and(|o| o.id == g.id))
        });
        match same {
            Some(set) => set.push(i),
            None => out.push(vec![i]),
        }
    }
    out
}

/// Rests each object on the build plate, in rows with a gap between them.
pub fn lay_out(parts: &mut [Part], row_width: f64, gap: f64) {
    let (mut x, mut y, mut row_depth) = (0.0, 0.0, 0.0f64);
    for set in grouped(parts) {
        let (lo, hi) = set
            .iter()
            .map(|&i| parts[i].mesh.bounds())
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
            .unwrap();
        let size = hi - lo;
        if x > 0.0 && x + size.x > row_width {
            x = 0.0;
            y += row_depth + gap;
            row_depth = 0.0;
        }
        let shift = DVec3::new(x, y, 0.0) - lo;
        for i in set {
            parts[i].mesh.verts.iter_mut().for_each(|v| *v += shift);
        }
        x += size.x + gap;
        row_depth = row_depth.max(size.y);
    }
}

/// Moves everything together to the middle of the build plate, for slicers that
/// leave pieces where the file has them.
pub fn center(parts: &mut [Part], bed: DVec3) {
    let ends = parts.iter().filter(|p| !p.mesh.verts.is_empty()).map(|p| p.mesh.bounds());
    let Some((lo, hi)) = ends.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))) else { return };
    let mut shift = (bed - lo - hi) / 2.0;
    shift.z = -lo.z;
    parts.iter_mut().flat_map(|p| &mut p.mesh.verts).for_each(|v| *v += shift);
}

/// Like [`lay_out`], after turning each object. Parts of one object share the
/// turn of its first part, so that they stay together. Parts without a turn
/// stay as they are.
pub fn lay_out_turned(parts: &mut [Part], turns: &[DQuat], row_width: f64, gap: f64) {
    for set in grouped(parts) {
        let turn = turns.get(set[0]).copied().unwrap_or(DQuat::IDENTITY);
        if turn == DQuat::IDENTITY {
            continue;
        }
        let m = DMat3::from_quat(turn.normalize());
        for i in set {
            parts[i].mesh.verts.iter_mut().for_each(|v| *v = m * *v);
        }
    }
    lay_out(parts, row_width, gap);
}

/// Writes one STL per part into a new folder inside `parent`; never overwrites
/// an earlier export. Returns the folder.
pub fn export_stls(parent: &Path, model: &str, parts: &[Part]) -> Result<PathBuf, String> {
    let model = safe_name(model);
    let mut folder = parent.join(format!("{model} pieces"));
    let mut n = 2;
    while folder.exists() {
        folder = parent.join(format!("{model} pieces {n}"));
        n += 1;
    }
    fs::create_dir_all(&folder).map_err(|e| format!("Couldn't create the folder: {e}"))?;
    for (i, part) in parts.iter().enumerate() {
        let file = format!("{:02} {}.stl", i + 1, safe_name(&part.name));
        write_stl(&folder.join(file), &part.mesh)?;
    }
    Ok(folder)
}

/// Removes characters that Windows doesn't allow in file names.
pub fn safe_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .take(80)
        .collect();
    let clean = clean.trim().trim_end_matches('.').trim();
    if clean.is_empty() { "model".into() } else { clean.into() }
}
