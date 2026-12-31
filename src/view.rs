//! The camera and the OpenGL drawing behind the 3D view.

use eframe::egui::{self, Pos2, Rect, pos2};
use eframe::egui_glow;
use eframe::glow::{self, HasContext};
use glam::{DMat3, DQuat, DVec3, Mat3, Mat4, Quat, Vec3, Vec4};
use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Camera {
    pub target: Vec3,
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
    /// No perspective, so a line drawn on the view cuts exactly where it shows.
    pub flat: bool,
}

impl Default for Camera {
    fn default() -> Self {
        Self { target: Vec3::ZERO, distance: 400.0, yaw: -0.7, pitch: 0.45, flat: false }
    }
}

const FIELD_OF_VIEW: f32 = 0.6;

/// Millimetres that the target is away at least.
const NEAREST: f32 = 0.5;
/// Zooming stops this far in front of the model.
pub const CLOSEST: f32 = 2.0;

impl Camera {
    /// Unit vector from the target towards the eye.
    pub fn back(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(sy * cp, -cy * cp, sp)
    }

    pub fn right(&self) -> Vec3 {
        Vec3::new(self.yaw.cos(), self.yaw.sin(), 0.0)
    }

    pub fn up(&self) -> Vec3 {
        self.back().cross(self.right())
    }

    /// Which way the view faces: X right, Y up, Z back towards the viewer.
    pub fn rotation(&self) -> DQuat {
        let [x, y, z] = [self.right(), self.up(), self.back()].map(|v| v.as_dvec3());
        DQuat::from_mat3(&DMat3::from_cols(x, y, z)).normalize()
    }

    /// Turns to look the way `rotation` faces.
    pub fn face(&mut self, rotation: DQuat) {
        let (right, back) = (rotation * DVec3::X, rotation * DVec3::Z);
        self.yaw = right.y.atan2(right.x) as f32;
        self.pitch = back.z.clamp(-1.0, 1.0).asin() as f32;
    }

    /// Millimetres per screen pixel at the target.
    pub fn pixel(&self, view_height: f32) -> f32 {
        2.0 * self.distance * (FIELD_OF_VIEW / 2.0).tan() / view_height.max(1.0)
    }

    pub fn eye(&self) -> Vec3 {
        self.target + self.back() * self.distance
    }

    /// How far in front of the eye a point is.
    pub fn depth(&self, p: DVec3) -> f64 {
        (self.eye().as_dvec3() - p).dot(self.back().as_dvec3())
    }

    /// Puts the target as far away as a point, without changing the picture.
    /// Everything that goes by the distance is right for that point then.
    pub fn look_as_far_as(&mut self, p: DVec3) {
        let deep = self.depth(p) as f32;
        // Without perspective the distance is the size of the picture.
        if self.flat || deep < NEAREST {
            return;
        }
        self.target = self.eye() - self.back() * deep;
        self.distance = deep;
    }

    /// Turns around a point, which stays where it is on the screen.
    pub fn orbit(&mut self, dx: f32, dy: f32, around: DVec3) {
        let pitch = (self.pitch + dy * 0.008).clamp(-FRAC_PI_2, FRAC_PI_2);
        self.turn_to(self.yaw - dx * 0.008, pitch, around);
    }

    /// Turns to look from another side. `around` stays where it is on the screen.
    pub fn turn_to(&mut self, yaw: f32, pitch: f32, around: DVec3) {
        let before = self.rotation();
        (self.yaw, self.pitch) = (yaw, pitch);
        let off = self.target.as_dvec3() - around;
        let turned = self.rotation() * (before.inverse() * off);
        self.target = (around + turned).as_vec3();
    }

    /// Moves so that a point stays under the pointer.
    pub fn pan(&mut self, dx: f32, dy: f32, view_height: f32, held: DVec3) {
        let deep = if self.flat { self.distance } else { (self.depth(held) as f32).max(NEAREST) };
        let pixel = self.pixel(view_height) * deep / self.distance;
        self.target += (self.up() * dy - self.right() * dx) * pixel;
    }

    /// Goes nearer to a point, or away from it. It stays where it is on the
    /// screen.
    pub fn zoom(&mut self, amount: f32, to: DVec3) {
        let least = CLOSEST.min(self.distance);
        let distance = (self.distance * (-amount * 0.0025).exp()).clamp(least, 50_000.0);
        let to = to.as_vec3();
        self.target = to + (self.target - to) * (distance / self.distance);
        self.distance = distance;
    }

    /// Moves the eye straight away from a point, or closer to it. The point stays
    /// where it is on the screen.
    pub fn back_off(&mut self, by: f64, from: DVec3) {
        let away = self.eye().as_dvec3().distance(from).max(1e-3);
        let times = ((away + by) / away) as f32;
        let from = from.as_vec3();
        self.target = from + (self.target - from) * times;
        self.distance *= times;
    }

    pub fn frame(&mut self, lo: DVec3, hi: DVec3) {
        self.target = ((lo + hi) / 2.0).as_vec3();
        self.distance = ((hi - lo).length() as f32 * 1.95).max(1.0);
    }

    /// `clear` is the part of `rect` that nothing lies over; the model is
    /// centred in that.
    pub fn projector(&self, rect: Rect, clear: Rect) -> Projector {
        let aspect = rect.width() / rect.height().max(1.0);
        // What is nearer than this is cut open, so it has to be next to nothing.
        let near = self.distance * 0.001;
        let far = self.distance * 20.0 + 5000.0;
        let lens = if self.flat {
            let h = self.distance * (FIELD_OF_VIEW / 2.0).tan();
            glam::camera::rh::proj::opengl::orthographic(-h * aspect, h * aspect, -h, h, -far, far)
        } else {
            glam::camera::rh::proj::opengl::perspective(FIELD_OF_VIEW, aspect, near, far)
        };
        let off = (clear.center() - rect.center()) / (rect.size() / 2.0).max(egui::vec2(1.0, 1.0));
        let shift = Mat4::from_translation(Vec3::new(off.x, -off.y, 0.0));
        let matrix =
            shift * lens * glam::camera::rh::view::look_at_mat4(self.eye(), self.target, self.up());
        Projector { matrix, inverse: matrix.inverse(), rect, clear }
    }
}

/// Converts between the scene and the screen.
#[derive(Clone, Copy)]
pub struct Projector {
    pub matrix: Mat4,
    inverse: Mat4,
    rect: Rect,
    /// What no card covers.
    pub clear: Rect,
}

impl Projector {
    pub fn to_screen(&self, p: DVec3) -> Option<Pos2> {
        let c = self.matrix * p.as_vec3().extend(1.0);
        (c.w > 1e-4).then(|| {
            pos2(
                self.rect.center().x + c.x / c.w * self.rect.width() / 2.0,
                self.rect.center().y - c.y / c.w * self.rect.height() / 2.0,
            )
        })
    }

    /// The part of a flat shape that shows inside `view` and is at least `near`
    /// in front of the eye: its corners, or none.
    pub fn visible(&self, shape: &[DVec3], view: Rect, near: f64) -> Vec<DVec3> {
        let m = self.matrix.as_dmat4();
        let (x, y, w) = (m.row(0), m.row(1), m.row(3));
        let (half, middle) = (self.rect.size() / 2.0, self.rect.center());
        let side = |v: f32| v as f64;
        // How far inside each edge a point is, times its depth.
        let edges = [
            w - glam::DVec4::W * near,
            x * side(half.x) + w * side(middle.x - view.left()),
            w * side(view.right() - middle.x) - x * side(half.x),
            w * side(middle.y - view.top()) - y * side(half.y),
            y * side(half.y) + w * side(view.bottom() - middle.y),
        ];
        let mut shape = shape.to_vec();
        for edge in edges {
            let inside = |p: DVec3| edge.dot(p.extend(1.0));
            let mut left = Vec::with_capacity(shape.len() + 1);
            for (i, &a) in shape.iter().enumerate() {
                let b = shape[(i + 1) % shape.len()];
                let (from, to) = (inside(a), inside(b));
                if from >= 0.0 {
                    left.push(a);
                }
                if (from >= 0.0) != (to >= 0.0) {
                    left.push(a.lerp(b, from / (from - to)));
                }
            }
            shape = left;
        }
        shape
    }

    /// The line of sight under a screen point, from near to far.
    pub fn ray(&self, at: Pos2) -> (DVec3, DVec3) {
        let x = (at.x - self.rect.center().x) / (self.rect.width() / 2.0);
        let y = (self.rect.center().y - at.y) / (self.rect.height() / 2.0);
        let p = |z| self.inverse.project_point3(Vec3::new(x, y, z)).as_dvec3();
        (p(-1.0), p(1.0))
    }
}

/// Single-precision copy of a mesh for the graphics card.
pub struct DrawMesh {
    pub verts: Vec<[f32; 3]>,
    pub tris: Vec<[u32; 3]>,
    /// How many triangles in a row are painted with each filament.
    pub runs: Vec<(u8, usize)>,
}

pub struct DrawPiece {
    pub id: u64,
    pub mesh: Arc<DrawMesh>,
    pub offset: Vec3,
    /// Turned like this first, for the print plate.
    pub turn: Quat,
    /// One for each of the mesh's runs.
    pub colors: Vec<Vec3>,
    pub selected: bool,
    /// Whether the scene's seam is previewed on this piece.
    pub seam: bool,
    /// Drawn see-through, after everything solid.
    pub ghost: bool,
    /// Colors for each triangle instead of runs.
    pub paint: Option<Paint>,
}

/// Colors that change while the shape stays.
pub struct Paint {
    /// Another number for other marks.
    pub version: u64,
    /// Which color each triangle has; the highest bit lights it up.
    pub marks: Arc<Vec<u8>>,
    /// 64 colors.
    pub palette: Vec<Vec3>,
    pub lit: Vec3,
}

/// How the seam is marked on the pieces it cuts.
#[derive(Default)]
pub enum SeamPaint {
    #[default]
    None,
    /// Normal and distance.
    Plane(Vec4),
    /// `x` and `y` turn a point into the drawing plane. `region` surrounds the
    /// "above" side and its first `edges` sides are the seam itself.
    Line { x: Vec4, y: Vec4, region: Vec<[f32; 2]>, edges: usize },
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Vertex {
    pub at: [f32; 3],
    pub color: [f32; 4],
}

pub fn vertex(at: DVec3, color: [f32; 4]) -> Vertex {
    Vertex { at: at.as_vec3().to_array(), color }
}

#[derive(Default)]
pub struct Scene {
    pub pieces: Vec<DrawPiece>,
    pub seam: SeamPaint,
    /// Leaves away what is above the seam, to look at its face.
    pub open: bool,
    /// Pairs of points hidden by anything in front of them.
    pub lines: Vec<Vertex>,
    /// See-through triangles.
    pub glass: Vec<Vertex>,
    /// See-through triangles that always show.
    pub top_glass: Vec<Vertex>,
    /// Pairs of points that always show.
    pub top_lines: Vec<Vertex>,
}

struct GpuMesh {
    array: glow::VertexArray,
    buffers: [glow::Buffer; 2],
}

/// Names of the solid program's settings, in the order of `Renderer::at`.
const SETTINGS: [&str; 19] = [
    "view", "eye", "offset", "turn", "color", "selected", "has_seam", "seam", "line_x", "line_y",
    "region", "edges", "corners", "open", "alpha",
    "painted", "marks", "palette", "lit",
];

pub struct Renderer {
    solid: glow::Program,
    /// Looked up once, as asking the driver each time is slow.
    at: [Option<glow::UniformLocation>; SETTINGS.len()],
    plain: glow::Program,
    plain_view: Option<glow::UniformLocation>,
    lines: (glow::VertexArray, glow::Buffer),
    meshes: HashMap<u64, GpuMesh>,
    /// Marks by the number of their piece, how many rows and which version.
    marks: Option<(u64, glow::Texture, usize, u64)>,
}

const SOLID_VS: &str = "#version 330
uniform mat4 view; uniform vec3 offset; uniform mat3 turn;
layout(location=0) in vec3 at;
out vec3 local; out vec3 world;
void main() { local = at; world = turn * at + offset; gl_Position = view * vec4(world, 1.0); }";

const SOLID_FS: &str = "#version 330
uniform vec3 eye; uniform vec3 color; uniform float selected;
uniform vec4 seam; uniform float has_seam; uniform float open; uniform float alpha;
uniform vec4 line_x; uniform vec4 line_y;
uniform float painted; uniform usampler2D marks; uniform vec3 palette[64]; uniform vec3 lit;
uniform vec4 region[104]; uniform int corners; uniform int edges;
vec2 corner(int i) { vec4 pair = region[i / 2]; return i % 2 == 0 ? pair.xy : pair.zw; }
in vec3 local; in vec3 world; out vec4 result;
// Distance to the drawn line, negative outside the region it borders.
float line_distance(vec2 p) {
    float nearest = 1e20;
    bool inside = false;
    vec2 a = corner(0);
    for (int i = 0; i < corners; i++) {
        vec2 b = corner(i + 1 < corners ? i + 1 : 0);
        vec2 ab = b - a, ap = p - a;
        if (i < edges) {
            vec2 off = ap - ab * clamp(dot(ap, ab) / max(dot(ab, ab), 1e-12), 0.0, 1.0);
            nearest = min(nearest, dot(off, off));
        }
        if ((a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * ab.x)
            inside = !inside;
        a = b;
    }
    return inside ? sqrt(nearest) : -sqrt(nearest);
}
void main() {
    vec3 n = normalize(cross(dFdx(world), dFdy(world)));
    vec3 to_eye = normalize(eye - world);
    if (dot(n, to_eye) < 0.0) n = -n;
    float light = 0.30 + 0.50 * max(dot(n, normalize(to_eye + vec3(0.25, -0.15, 0.55))), 0.0)
        + 0.20 * (0.5 + 0.5 * n.z);
    vec3 base = color;
    if (painted > 0.5) {
        uint mark = texelFetch(marks, ivec2(gl_PrimitiveID % 4096, gl_PrimitiveID / 4096), 0).r;
        base = palette[mark & 63u];
        if (mark > 127u) base = mix(base, lit, 0.6) + 0.10;
    }
    if (has_seam > 0.5) {
        float d = corners > 0
            ? line_distance(vec2(dot(local, line_x.xyz) + line_x.w, dot(local, line_y.xyz) + line_y.w))
            : dot(local, seam.xyz) - seam.w;
        float width = fwidth(d);
        if (open > 0.5) {
            if (d > 0.0) discard;
            // Looking into the open side only shows the inside of the far
            // wall. In one flat color, that looks like the face of the cut.
            if (!gl_FrontFacing) { result = vec4(0.40, 0.43, 0.48, 1.0); return; }
        } else {
            if (d < 0.0) base *= 0.62;
            base = mix(vec3(1.0, 0.55, 0.12) * 1.5, base, smoothstep(width * 0.9, width * 1.9, abs(d)));
        }
    }
    vec3 shaded = base * light;
    float rim = pow(1.0 - max(dot(n, to_eye), 0.0), 3.0);
    shaded += selected * rim * vec3(0.30, 0.36, 0.42);
    result = vec4(shaded, 1.0) * alpha;
}";

const PLAIN_VS: &str = "#version 330
uniform mat4 view;
layout(location=0) in vec3 at; layout(location=1) in vec4 color;
out vec4 tint;
void main() { tint = color; gl_Position = view * vec4(at, 1.0); }";

const PLAIN_FS: &str = "#version 330
in vec4 tint; out vec4 result;
void main() { result = vec4(tint.rgb * tint.a, tint.a); }";

fn bytes<T: Copy>(data: &[T]) -> &[u8] {
    // SAFETY: only used with f32 and u32 arrays and `Vertex`, which is
    // repr(C) and made of f32, so there is no padding.
    unsafe { std::slice::from_raw_parts(data.as_ptr().cast(), std::mem::size_of_val(data)) }
}

unsafe fn program(gl: &glow::Context, vs: &str, fs: &str) -> Result<glow::Program, String> {
    unsafe {
        let program = gl.create_program()?;
        for (kind, source) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            gl.delete_shader(shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        Ok(program)
    }
}

impl Renderer {
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            let solid = program(gl, SOLID_VS, SOLID_FS)?;
            let plain = program(gl, PLAIN_VS, PLAIN_FS)?;
            let at = SETTINGS.map(|name| gl.get_uniform_location(solid, name));
            let plain_view = gl.get_uniform_location(plain, "view");
            let array = gl.create_vertex_array()?;
            let buffer = gl.create_buffer()?;
            gl.bind_vertex_array(Some(array));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            let stride = size_of::<Vertex>() as i32;
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 4, glow::FLOAT, false, stride, 12);
            gl.bind_vertex_array(None);
            let lines = (array, buffer);
            Ok(Self { solid, at, plain, plain_view, lines, meshes: HashMap::new(), marks: None })
        }
    }

    fn upload(gl: &glow::Context, mesh: &DrawMesh) -> Result<GpuMesh, String> {
        unsafe {
            let array = gl.create_vertex_array()?;
            let buffers = [gl.create_buffer()?, gl.create_buffer()?];
            gl.bind_vertex_array(Some(array));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffers[0]));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes(&mesh.verts), glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, 12, 0);
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(buffers[1]));
            gl.buffer_data_u8_slice(
                glow::ELEMENT_ARRAY_BUFFER,
                bytes(&mesh.tris),
                glow::STATIC_DRAW,
            );
            gl.bind_vertex_array(None);
            Ok(GpuMesh { array, buffers })
        }
    }

    /// Puts the marks into a texture, one dot for each triangle.
    fn mark(&mut self, gl: &glow::Context, id: u64, paint: &Paint) {
        const WIDE: usize = 4096;
        let rows = paint.marks.len().div_ceil(WIDE).max(1);
        unsafe {
            gl.active_texture(glow::TEXTURE1);
            if self.marks.is_none_or(|m| (m.0, m.2) != (id, rows)) {
                if let Some(old) = self.marks.take() {
                    gl.delete_texture(old.1);
                }
                let Ok(texture) = gl.create_texture() else { return };
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                for name in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, name, glow::NEAREST as i32);
                }
                let empty = glow::PixelUnpackData::Slice(None);
                gl.tex_image_2d(
                    glow::TEXTURE_2D, 0, glow::R8UI as i32, WIDE as i32, rows as i32, 0,
                    glow::RED_INTEGER, glow::UNSIGNED_BYTE, empty,
                );
                self.marks = Some((id, texture, rows, 0));
            }
            let Some((_, texture, _, version)) = &mut self.marks else { return };
            gl.bind_texture(glow::TEXTURE_2D, Some(*texture));
            if *version != paint.version {
                *version = paint.version;
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                let full = paint.marks.len() / WIDE;
                let (whole, rest) = paint.marks.split_at(full * WIDE);
                for (row, count, data) in [(0, full * WIDE, whole), (full, rest.len(), rest)] {
                    if count > 0 {
                        let size = if row == 0 && full > 0 { (WIDE, full) } else { (count, 1) };
                        gl.tex_sub_image_2d(
                            glow::TEXTURE_2D, 0, 0, row as i32, size.0 as i32, size.1 as i32,
                            glow::RED_INTEGER, glow::UNSIGNED_BYTE,
                            glow::PixelUnpackData::Slice(Some(data)),
                        );
                    }
                }
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            }
            gl.active_texture(glow::TEXTURE0);
        }
    }

    fn free(gl: &glow::Context, mesh: &GpuMesh) {
        unsafe {
            gl.delete_vertex_array(mesh.array);
            mesh.buffers.iter().for_each(|b| gl.delete_buffer(*b));
        }
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        self.meshes.drain().for_each(|(_, m)| Self::free(gl, &m));
        unsafe {
            gl.delete_program(self.solid);
            gl.delete_program(self.plain);
            gl.delete_vertex_array(self.lines.0);
            gl.delete_buffer(self.lines.1);
            if let Some(marks) = self.marks.take() {
                gl.delete_texture(marks.1);
            }
        }
    }

    /// Draws the scene; called by egui with its own viewport already set.
    pub fn paint(&mut self, painter: &egui_glow::Painter, scene: &Scene, eye: Vec3, view: Mat4) {
        let gl = painter.gl();
        self.meshes.retain(|id, mesh| {
            let keep = scene.pieces.iter().any(|p| p.id == *id);
            if !keep {
                Self::free(gl, mesh);
            }
            keep
        });
        for p in &scene.pieces {
            if let Some(paint) = &p.paint {
                self.mark(gl, p.id, paint);
            }
            if !self.meshes.contains_key(&p.id)
                && let Ok(mesh) = Self::upload(gl, &p.mesh)
            {
                self.meshes.insert(p.id, mesh);
            }
        }
        unsafe {
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(true);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.disable(glow::BLEND);
            gl.disable(glow::CULL_FACE);

            let [
                view_at, eye_at, offset, turn, color, selected, has_seam, seam, line_x, line_y,
                region_at, edges_at, corners_at, open, alpha, painted, marks_at, palette_at, lit_at,
            ] = self.at.each_ref().map(Option::as_ref);
            gl.use_program(Some(self.solid));
            gl.uniform_matrix_4_f32_slice(view_at, false, &view.to_cols_array());
            gl.uniform_3_f32(eye_at, eye.x, eye.y, eye.z);
            gl.uniform_1_f32(open, scene.open as u8 as f32);
            gl.uniform_1_i32(marks_at, 1);
            let four = |at, v: Vec4| gl.uniform_4_f32(at, v.x, v.y, v.z, v.w);
            let mut corners = 0;
            match &scene.seam {
                SeamPaint::None => {}
                SeamPaint::Plane(plane) => four(seam, *plane),
                SeamPaint::Line { x, y, region, edges } => {
                    four(line_x, *x);
                    four(line_y, *y);
                    // Two corners share each slot; the shader has 104 slots.
                    let mut flat: Vec<f32> = region.iter().take(208).flatten().copied().collect();
                    corners = flat.len() as i32 / 2;
                    flat.resize(flat.len().next_multiple_of(4), 0.0);
                    gl.uniform_4_f32_slice(region_at, &flat);
                    gl.uniform_1_i32(edges_at, *edges as i32);
                }
            }
            gl.uniform_1_i32(corners_at, corners);
            let draw = |p: &DrawPiece| {
                let Some(mesh) = self.meshes.get(&p.id) else { return };
                gl.uniform_3_f32(offset, p.offset.x, p.offset.y, p.offset.z);
                let m = Mat3::from_quat(p.turn).to_cols_array();
                gl.uniform_matrix_3_f32_slice(turn, false, &m);
                gl.uniform_1_f32(selected, p.selected as u8 as f32);
                gl.uniform_1_f32(has_seam, p.seam as u8 as f32);
                gl.uniform_1_f32(painted, p.paint.is_some() as u8 as f32);
                if let Some(paint) = &p.paint {
                    let flat: Vec<f32> = paint.palette.iter().flat_map(|c| c.to_array()).collect();
                    gl.uniform_3_f32_slice(palette_at, &flat);
                    gl.uniform_3_f32(lit_at, paint.lit.x, paint.lit.y, paint.lit.z);
                }
                gl.bind_vertex_array(Some(mesh.array));
                let mut start = 0;
                for (&(_, count), c) in p.mesh.runs.iter().zip(&p.colors) {
                    gl.uniform_3_f32(color, c.x, c.y, c.z);
                    let count = count as i32 * 3;
                    gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, start * 4);
                    start += count;
                }
            };
            gl.uniform_1_f32(alpha, 1.0);
            scene.pieces.iter().filter(|p| !p.ghost).for_each(draw);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            if scene.pieces.iter().any(|p| p.ghost) {
                // First only the depth, so that just the nearest surface shows.
                gl.color_mask(false, false, false, false);
                scene.pieces.iter().filter(|p| p.ghost).for_each(draw);
                gl.color_mask(true, true, true, true);
                gl.uniform_1_f32(alpha, 0.32);
                scene.pieces.iter().filter(|p| p.ghost).for_each(draw);
            }

            gl.use_program(Some(self.plain));
            gl.uniform_matrix_4_f32_slice(self.plain_view.as_ref(), false, &view.to_cols_array());
            gl.bind_vertex_array(Some(self.lines.0));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.lines.1));
            let draw = |data: &[Vertex], mode: u32| {
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes(data), glow::STREAM_DRAW);
                gl.draw_arrays(mode, 0, data.len() as i32);
            };
            draw(&scene.lines, glow::LINES);
            gl.depth_mask(false);
            draw(&scene.glass, glow::TRIANGLES);
            gl.disable(glow::DEPTH_TEST);
            draw(&scene.top_glass, glow::TRIANGLES);
            draw(&scene.top_lines, glow::LINES);
            gl.depth_mask(true);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_held_stays_under_the_pointer() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(1500.0, 900.0));
        let clear = Rect::from_min_max(pos2(100.0, 0.0), pos2(1100.0, 900.0));
        for flat in [false, true] {
            // Far behind the target, and far in front of it.
            for held in [DVec3::new(9.0, 60.0, -4.0), DVec3::new(3.0, -45.0, 8.0)] {
                let mut camera = Camera { distance: 80.0, yaw: 0.3, pitch: 0.2, flat, ..Default::default() };
                let at = |c: &Camera| c.projector(rect, clear).to_screen(held).unwrap();
                let far = |a: Pos2, b: Pos2| a.distance(b);
                let start = at(&camera);
                camera.look_as_far_as(held);
                assert!(far(at(&camera), start) < 0.1);
                camera.pan(120.0, -70.0, rect.height(), held);
                let moved = start + egui::vec2(120.0, -70.0);
                assert!(far(at(&camera), moved) < 0.2, "{:?} {moved:?}", at(&camera));
                camera.orbit(200.0, 90.0, held);
                assert!(far(at(&camera), moved) < 0.2);
                let deep = camera.depth(held);
                camera.zoom(300.0, held);
                assert!(far(at(&camera), moved) < 0.5);
                assert!(flat || camera.depth(held) < deep * 0.5);
            }
        }
    }

    #[test]
    fn zooming_in_stops_in_front_of_what_is_held() {
        let held = DVec3::new(9.0, 60.0, -4.0);
        let mut camera = Camera { distance: 80.0, yaw: 0.3, pitch: 0.2, ..Default::default() };
        camera.look_as_far_as(held);
        (0..200).for_each(|_| camera.zoom(120.0, held));
        assert!((camera.depth(held) - CLOSEST as f64).abs() < 0.01);
        let eye = camera.eye().as_dvec3();
        camera.back_off(5.0, held);
        let new = camera.eye().as_dvec3();
        assert!((new.distance(eye) - 5.0).abs() < 0.01 && new.distance(held) > eye.distance(held));
    }
}
