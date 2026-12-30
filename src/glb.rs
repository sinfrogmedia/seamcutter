//! Reading GLB files: shapes with a picture wrapped around them.

use crate::files::{Group, Loaded, Part};
use crate::mesh::Mesh;
use glam::{DAffine3, DMat4, DQuat, DVec2, DVec3, Vec3};
use serde_json::Value;

/// Pictures larger than this along a side are not from a sane file.
const MOST_PIXELS: u32 = 16_384;
/// More triangles than this aren't made to show finer colors.
const MOST_SPLIT: usize = 3_000_000;
/// Corners of all shapes together, against damaged files.
const MOST_CORNERS: usize = 120_000_000;

const DAMAGED: &str = "This GLB file is damaged.";

pub fn is_glb(data: &[u8]) -> bool {
    data.starts_with(b"glTF")
}

/// A color picture, and how it is laid on.
struct Picture {
    pixels: image::RgbImage,
    /// What happens beyond the edges, across and down.
    wrap: [u64; 2],
}

impl Picture {
    fn at(&self, uv: DVec2) -> [u8; 3] {
        let size = [self.pixels.width(), self.pixels.height()];
        let [x, y] = [0, 1].map(|k| {
            let c = if uv[k].is_finite() { uv[k] } else { 0.0 };
            let c = match self.wrap[k] {
                33071 => c.clamp(0.0, 1.0),
                33648 => 1.0 - (c.rem_euclid(2.0) - 1.0).abs(),
                // The far edge is still this picture, not the start of the next.
                _ if (0.0..=1.0).contains(&c) => c,
                _ => c.rem_euclid(1.0),
            };
            ((c * size[k] as f64) as u32).min(size[k] - 1)
        });
        self.pixels.get_pixel(x, y).0
    }
}

/// What a surface looks like.
struct Material {
    /// Multiplies everything else, as light and not as the eye sees it.
    tint: Vec3,
    picture: Option<Picture>,
    /// Which set of places on the picture is meant.
    set: u64,
    offset: DVec2,
    scale: DVec2,
    turn: f64,
}

fn to_light(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn to_eye(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let c = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (c * 255.0).round() as u8
}

impl Material {
    fn plain() -> Self {
        let one = DVec2::ONE;
        Self { tint: Vec3::ONE, picture: None, set: 0, offset: DVec2::ZERO, scale: one, turn: 0.0 }
    }

    fn color(&self, uv: DVec2, own: Vec3) -> [u8; 3] {
        let uv = self.offset + DVec2::from_angle(-self.turn).rotate(uv * self.scale);
        let tint = self.tint * own;
        let seen = self.picture.as_ref().map(|p| p.at(uv));
        if tint == Vec3::ONE {
            return seen.unwrap_or([255; 3]);
        }
        let light = seen.map_or(Vec3::ONE, |c| Vec3::from(c.map(to_light)));
        (light * tint).to_array().map(to_eye)
    }
}

struct File<'a> {
    info: Value,
    bytes: &'a [u8],
}

fn whole(v: &Value) -> Option<usize> {
    v.as_u64().and_then(|n| usize::try_from(n).ok())
}

impl<'a> File<'a> {
    fn open(data: &'a [u8]) -> Result<Self, String> {
        let word = |at: usize| {
            data.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
        };
        if word(4) != Some(2) {
            return Err("This GLB file is of a version that SeamCutter can't read.".into());
        }
        let (mut info, mut bytes) = (None, &[][..]);
        let mut at = 12;
        while let (Some(size), Some(kind)) = (word(at), word(at + 4)) {
            let end = (at + 8).checked_add(size).ok_or(DAMAGED)?;
            let part = data.get(at + 8..end).ok_or(DAMAGED)?;
            match kind {
                0x4E4F534A => info = serde_json::from_slice(part).ok(),
                0x004E4942 if bytes.is_empty() => bytes = part,
                _ => {}
            }
            at = end;
        }
        Ok(Self { info: info.ok_or(DAMAGED)?, bytes })
    }

    /// A row of bytes, and how far apart its items are if the file says.
    fn view(&self, index: &Value) -> Result<(&'a [u8], Option<usize>), String> {
        let view = &self.info["bufferViews"][whole(index).ok_or(DAMAGED)?];
        // Only the first buffer is in the file itself.
        if view["buffer"].as_u64() != Some(0) || !self.info["buffers"][0]["uri"].is_null() {
            return Err("Parts of this model are in other files. Save it as one GLB file.".into());
        }
        let from = whole(&view["byteOffset"]).unwrap_or(0);
        let size = whole(&view["byteLength"]).ok_or(DAMAGED)?;
        let end = from.checked_add(size).ok_or(DAMAGED)?;
        Ok((self.bytes.get(from..end).ok_or(DAMAGED)?, whole(&view["byteStride"])))
    }

    /// A list of numbers, `N` for each item. Missing ones are 0.
    fn numbers<const N: usize>(&self, index: &Value) -> Result<Vec<[f64; N]>, String> {
        let list = &self.info["accessors"][whole(index).ok_or(DAMAGED)?];
        let count = whole(&list["count"]).filter(|n| *n <= MOST_CORNERS).ok_or(DAMAGED)?;
        let given = match list["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            _ => return Err(DAMAGED.into()),
        };
        if !list["sparse"].is_null() || list["bufferView"].is_null() {
            return Err("This GLB file is packed in a way that SeamCutter can't read.".into());
        }
        let (data, stride) = self.view(&list["bufferView"])?;
        let kind = list["componentType"].as_u64().unwrap_or(0);
        let wide = match kind {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(DAMAGED.into()),
        };
        let from = whole(&list["byteOffset"]).unwrap_or(0);
        let stride = stride.unwrap_or(wide * given).max(1);
        let need = count.saturating_sub(1).checked_mul(stride).and_then(|n| n.checked_add(from));
        let need = need.and_then(|n| n.checked_add(wide * given)).ok_or(DAMAGED)?;
        if count > 0 && need > data.len() {
            return Err(DAMAGED.into());
        }
        let share = list["normalized"].as_bool() == Some(true);
        let read = |b: &[u8]| -> f64 {
            let (n, most) = match kind {
                5120 => (b[0] as i8 as f64, 127.0),
                5121 => (b[0] as f64, 255.0),
                5122 => (i16::from_le_bytes([b[0], b[1]]) as f64, 32767.0),
                5123 => (u16::from_le_bytes([b[0], b[1]]) as f64, 65535.0),
                5125 => return u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                _ => return f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
            };
            if share { (n / most).max(-1.0) } else { n }
        };
        Ok((0..count)
            .map(|i| {
                std::array::from_fn(|k| {
                    if k < given { read(&data[from + i * stride + k * wide..]) } else { 0.0 }
                })
            })
            .collect())
    }

    /// Returns whether everything about it could be read.
    fn material(&self, index: &Value) -> (Material, bool) {
        let mut out = Material::plain();
        let Some(index) = whole(index) else { return (out, true) };
        let material = &self.info["materials"][index];
        let old = &material["extensions"]["KHR_materials_pbrSpecularGlossiness"];
        let (tint, place) = if old.is_object() {
            (&old["diffuseFactor"], &old["diffuseTexture"])
        } else {
            let base = &material["pbrMetallicRoughness"];
            (&base["baseColorFactor"], &base["baseColorTexture"])
        };
        let pair = |v: &Value, or: f64| {
            DVec2::from([0, 1].map(|k| v[k].as_f64().filter(|n| n.is_finite()).unwrap_or(or)))
        };
        out.tint = Vec3::from([0, 1, 2].map(|k| tint[k].as_f64().unwrap_or(1.0) as f32));
        if !place.is_object() {
            return (out, true);
        }
        let moved = &place["extensions"]["KHR_texture_transform"];
        out.set = moved["texCoord"].as_u64().or(place["texCoord"].as_u64()).unwrap_or(0);
        out.offset = pair(&moved["offset"], 0.0);
        out.scale = pair(&moved["scale"], 1.0);
        out.turn = moved["rotation"].as_f64().unwrap_or(0.0);
        out.picture = self.picture(&place["index"]);
        let read = out.picture.is_some();
        (out, read)
    }

    fn picture(&self, index: &Value) -> Option<Picture> {
        let texture = &self.info["textures"][whole(index)?];
        let source = whole(&texture["source"])
            .or_else(|| whole(&texture["extensions"]["EXT_texture_webp"]["source"]))?;
        let (data, _) = self.view(&self.info["images"][source]["bufferView"]).ok()?;
        let mut reader = image::ImageReader::new(std::io::Cursor::new(data));
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MOST_PIXELS);
        limits.max_image_height = Some(MOST_PIXELS);
        limits.max_alloc = Some(2 << 30);
        reader.limits(limits);
        // Go by content, as with files.
        let pixels = reader.with_guessed_format().ok()?.decode().ok()?.into_rgb8();
        if pixels.width() == 0 || pixels.height() == 0 {
            return None;
        }
        let sampler = whole(&texture["sampler"]).map(|s| &self.info["samplers"][s]);
        let wrap = ["wrapS", "wrapT"].map(|k| sampler.and_then(|s| s[k].as_u64()).unwrap_or(10497));
        Some(Picture { pixels, wrap })
    }
}

fn place_of(node: &Value) -> DMat4 {
    let n = |v: &Value, k: usize, or: f64| v[k].as_f64().unwrap_or(or);
    let m = &node["matrix"];
    if m.is_array() {
        return DMat4::from_cols_array(&std::array::from_fn(|k| n(m, k, 0.0)));
    }
    let (t, r, s) = (&node["translation"], &node["rotation"], &node["scale"]);
    let turn = DQuat::from_xyzw(n(r, 0, 0.0), n(r, 1, 0.0), n(r, 2, 0.0), n(r, 3, 1.0));
    DMat4::from_scale_rotation_translation(
        DVec3::from([0, 1, 2].map(|k| n(s, k, 1.0))),
        if turn.length_squared() > 1e-12 { turn.normalize() } else { DQuat::IDENTITY },
        DVec3::from([0, 1, 2].map(|k| n(t, k, 0.0))),
    )
}

/// One surface of a single material, with a place on the picture and a tint
/// for each corner.
struct Surface {
    verts: Vec<DVec3>,
    tris: Vec<[u32; 3]>,
    uv: Vec<DVec2>,
    tint: Vec<Vec3>,
}

impl Surface {
    /// Splits triangles until no side is longer than `most`, so that the
    /// picture shows on large ones. It goes by the length of each side alone,
    /// so neighbours still fit together.
    fn split(&mut self, most: f64) {
        let most = most * most;
        for _ in 0..12 {
            let mut middles = std::collections::HashMap::new();
            let mut out = Vec::with_capacity(self.tris.len());
            for t in std::mem::take(&mut self.tris) {
                let mid = [0, 1, 2].map(|k| {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    let [p, q] = [a, b].map(|i| self.verts[i as usize]);
                    if p.distance_squared(q) <= most {
                        return None;
                    }
                    Some(*middles.entry((a.min(b), a.max(b))).or_insert_with(|| {
                        let (a, b) = (a as usize, b as usize);
                        self.verts.push((p + q) / 2.0);
                        self.uv.push((self.uv[a] + self.uv[b]) / 2.0);
                        self.tint.push((self.tint[a] + self.tint[b]) / 2.0);
                        self.verts.len() as u32 - 1
                    }))
                });
                let [a, b, c] = t;
                match mid {
                    [None, None, None] => out.push(t),
                    [Some(x), Some(y), Some(z)] => {
                        out.extend([[a, x, z], [x, b, y], [z, y, c], [x, y, z]]);
                    }
                    _ => {
                        // Start at the corner before the first side that is split.
                        let k = (0..3).find(|&k| mid[k].is_some() && mid[(k + 2) % 3].is_none());
                        let k = k.unwrap();
                        let [a, b, c] = [0, 1, 2].map(|i| t[(k + i) % 3]);
                        let x = mid[k].unwrap();
                        match mid[(k + 1) % 3] {
                            None => out.extend([[a, x, c], [x, b, c]]),
                            Some(y) => out.extend([[a, x, c], [x, y, c], [x, b, y]]),
                        }
                    }
                }
            }
            let done = middles.is_empty();
            self.tris = out;
            if done {
                return;
            }
        }
    }
}

/// Reads a GLB file. Shapes come out in millimeters and standing up, along with
/// the color of each triangle in `Loaded::skins`.
pub fn read(data: &[u8], fallback_name: &str) -> Result<Loaded, String> {
    let file = File::open(data)?;
    let info = &file.info;
    let needed = info["extensionsRequired"].as_array().cloned().unwrap_or_default();
    if needed.iter().any(|e| {
        matches!(e.as_str(), Some("KHR_draco_mesh_compression" | "EXT_meshopt_compression" | "KHR_meshopt_compression"))
    }) {
        return Err("This GLB file is compressed, which SeamCutter can't read. \
                    Export it again without compression."
            .into());
    }
    let mut out = Loaded::default();
    let roots = match whole(&info["scene"]).or(Some(0)).map(|s| &info["scenes"][s]["nodes"]) {
        Some(Value::Array(list)) => list.iter().filter_map(whole).collect(),
        _ => (0..info["nodes"].as_array().map_or(0, Vec::len)).collect::<Vec<_>>(),
    };
    // Y is up in there, and lengths are in meters.
    let stand = DMat4::from_cols_array(&[
        1000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1000.0, 0.0, 0.0, -1000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);
    let mut open: Vec<(usize, DMat4, usize)> = roots.into_iter().rev().map(|n| (n, stand, 0)).collect();
    let mut shapes: Vec<(String, Vec<(Surface, usize)>)> = Vec::new();
    let mut materials: Vec<(Value, Material)> = Vec::new();
    let (mut left, mut lines, mut seen, mut colored, mut unread) = (MOST_CORNERS, 0, 0, false, false);
    while let Some((n, above, depth)) = open.pop() {
        let node = &info["nodes"][n];
        seen += 1;
        if depth > 64 || seen > 100_000 {
            return Err(DAMAGED.into());
        }
        let place = above * place_of(node);
        let children = node["children"].as_array().into_iter().flatten().filter_map(whole);
        // The last one goes first, as the list is worked off from its end.
        open.extend(children.rev().map(|c| (c, place, depth + 1)));
        let Some(mesh) = whole(&node["mesh"]).map(|m| &info["meshes"][m]) else { continue };
        let place = DAffine3::from_mat4(place);
        let mirrored = place.matrix3.determinant() < 0.0;
        let mut surfaces = Vec::new();
        for shape in mesh["primitives"].as_array().into_iter().flatten() {
            if !matches!(shape["mode"].as_u64(), None | Some(4)) {
                lines += 1;
                continue;
            }
            let of = &shape["attributes"];
            let verts = file.numbers::<3>(&of["POSITION"])?;
            left = left.checked_sub(verts.len()).ok_or("This model is too large.")?;
            let count = verts.len();
            let corners: Vec<u32> = match &shape["indices"] {
                Value::Null => (0..count as u32).collect(),
                list => file.numbers::<1>(list)?.iter().map(|[i]| *i as u32).collect(),
            };
            left = left.checked_sub(corners.len() / 3).ok_or("This model is too large.")?;
            if corners.iter().any(|&i| i as usize >= count) {
                return Err(DAMAGED.into());
            }
            let known = materials.iter().position(|m| m.0 == shape["material"]);
            let material = known.unwrap_or_else(|| {
                let (material, read) = file.material(&shape["material"]);
                unread |= !read;
                materials.push((shape["material"].clone(), material));
                materials.len() - 1
            });
            let look = &materials[material].1;
            colored |= look.picture.is_some() || look.tint != Vec3::ONE;
            let mut uv = match &of[format!("TEXCOORD_{}", look.set)] {
                Value::Null => vec![],
                list => file.numbers::<2>(list)?.into_iter().map(DVec2::from).collect(),
            };
            uv.resize(count, DVec2::ZERO);
            let mut tint: Vec<Vec3> = match &of["COLOR_0"] {
                Value::Null => vec![],
                list => {
                    colored = true;
                    let list = file.numbers::<3>(list)?;
                    list.into_iter().map(|c| DVec3::from(c).as_vec3()).collect()
                }
            };
            tint.resize(count, Vec3::ONE);
            let turn = |t: &[u32]| if mirrored { [t[0], t[2], t[1]] } else { [t[0], t[1], t[2]] };
            let verts = verts.into_iter().map(|v| place.transform_point3(v.into())).collect();
            let tris = corners.chunks_exact(3).map(turn).collect();
            surfaces.push((Surface { verts, tris, uv, tint }, material));
        }
        if surfaces.iter().any(|s| !s.0.tris.is_empty()) {
            let name = node["name"].as_str().or(mesh["name"].as_str()).unwrap_or("");
            shapes.push((name.to_owned(), surfaces));
        }
    }
    if shapes.is_empty() {
        return Err("There is no 3D model inside this file.".into());
    }

    // Colors go on whole triangles, so those may not be large.
    let bounds = shapes.iter().flat_map(|s| &s.1).flat_map(|s| &s.0.verts);
    let (lo, hi) = bounds.fold((DVec3::MAX, DVec3::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let tall = (hi - lo).max_element();
    let count = shapes.len();
    // One made of many is fine enough, and all or none keeps shapes closed.
    let fine = shapes.iter().flat_map(|s| &s.1).map(|s| s.0.tris.len()).sum::<usize>() < MOST_SPLIT;
    let group = (count > 1).then(|| Group { id: 0, name: fallback_name.to_owned() });
    for (i, (name, surfaces)) in shapes.into_iter().enumerate() {
        let mut mesh = Mesh::default();
        let mut skin = Vec::new();
        // All surfaces of a shape are split alike, as they share sides.
        let detailed = surfaces.iter().any(|(s, m)| {
            materials[*m].1.picture.is_some() || s.tint.windows(2).any(|t| t[0] != t[1])
        });
        for (mut surface, material) in surfaces {
            if detailed && fine {
                surface.split(tall / 300.0);
            }
            let look = &materials[material].1;
            let Surface { verts, tris, uv, tint } = surface;
            if colored {
                skin.extend(tris.iter().map(|t| {
                    let t = t.map(|i| i as usize);
                    let uv = (uv[t[0]] + uv[t[1]] + uv[t[2]]) / 3.0;
                    look.color(uv, (tint[t[0]] + tint[t[1]] + tint[t[2]]) / 3.0)
                }));
            }
            let from = mesh.verts.len() as u32;
            mesh.verts.extend(verts);
            mesh.tris.extend(tris.into_iter().map(|t| t.map(|v| v + from)));
        }
        // Names that programs make up say nothing.
        let known = !name.is_empty() && count > 1;
        let name = match (known, count) {
            (true, _) => name,
            (false, 1) => fallback_name.to_owned(),
            _ => format!("Part {}", i + 1),
        };
        out.parts.push(Part { group: group.clone(), ..Part::new(name, mesh) });
        out.skins.push(skin);
    }
    if unread {
        out.notes.push("Some colors in this file couldn't be read.".into());
    }
    if lines > 0 {
        out.notes.push(format!("Left out {lines} surface(s) that aren't made of plain triangles."));
    }
    Ok(out)
}
