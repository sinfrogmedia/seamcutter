//! Small pictures of models, drawn without a window.

use crate::mesh::Mesh;
use glam::{DQuat, DVec3};

/// A pixel: its color and how much light it gets. Nothing where there is no model.
pub type Dot = Option<([u8; 3], f32)>;

/// Draws meshes, seen from the front after `turn`, as large as they fit. The
/// function of each gives the color of its triangles.
pub fn draw<F: Fn(usize) -> [u8; 3]>(list: &[(&Mesh, F)], size: [usize; 2], turn: DQuat) -> Vec<Dot> {
    let [wide, high] = size;
    let mut dots = vec![None; wide * high];
    let mut depth = vec![f64::MAX; wide * high];
    let all = list.iter().flat_map(|(m, _)| &m.verts).map(|v| turn * *v);
    let (lo, hi) = all.fold((DVec3::MAX, DVec3::MIN), |a, v| (a.0.min(v), a.1.max(v)));
    let (room, middle) = (hi - lo, (lo + hi) / 2.0);
    let scale = ((wide - 8) as f64 / room.x.max(1e-9)).min((high - 8) as f64 / room.z.max(1e-9));
    for (mesh, color) in list {
        for (t, tri) in mesh.tris.iter().enumerate() {
            let p = tri.map(|i| {
                let v = turn * mesh.verts[i as usize] - middle;
                let (x, y) = (v.x * scale, -v.z * scale);
                DVec3::new(x + wide as f64 / 2.0, y + high as f64 / 2.0, v.y)
            });
            let facing = (p[1] - p[0]).cross(p[2] - p[0]);
            let light = 0.72 + 0.28 * (facing.z.abs() / facing.length().max(1e-30)) as f32;
            let mut put = |x: usize, y: usize, z: f64| {
                let i = y * wide + x;
                if z < depth[i] {
                    depth[i] = z;
                    dots[i] = Some((color(t), light));
                }
            };
            // Most triangles are smaller than a pixel.
            let mid = (p[0] + p[1] + p[2]) / 3.0;
            if mid.x >= 0.0 && mid.y >= 0.0 && mid.x < wide as f64 && mid.y < high as f64 {
                put(mid.x as usize, mid.y as usize, mid.z);
            }
            let (from, to) = (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
            let range = |a: f64, b: f64, most: usize| {
                (a - 0.5).ceil().max(0.0) as usize..((b - 0.5).floor() + 1.0).clamp(0.0, most as f64) as usize
            };
            if facing.z.abs() < 1e-9 {
                continue;
            }
            for y in range(from.y, to.y, high) {
                for x in range(from.x, to.x, wide) {
                    let at = DVec3::new(x as f64 + 0.5, y as f64 + 0.5, 0.0);
                    let part = |a: DVec3, b: DVec3| ((b - a).truncate().perp_dot((at - a).truncate())) / facing.z;
                    let (a, b, c) = (part(p[1], p[2]), part(p[2], p[0]), part(p[0], p[1]));
                    if a >= 0.0 && b >= 0.0 && c >= 0.0 {
                        put(x, y, p[0].z * a + p[1].z * b + p[2].z * c);
                    }
                }
            }
        }
    }
    dots
}

/// How large the picture of a project is.
pub const SIZE: [usize; 2] = [320, 240];

/// The picture of a project as red, green, blue and alpha, seen a little from
/// the side and from above.
pub fn portrait<F: Fn(usize) -> [u8; 3]>(list: &[(&Mesh, F)]) -> Vec<u8> {
    let [wide, high] = SIZE;
    let turn = DQuat::from_rotation_x(0.22) * DQuat::from_rotation_z(-0.45);
    // Drawn twice as large and then halved, for smooth edges.
    let dots = draw(list, [wide * 2, high * 2], turn);
    let mut out = Vec::with_capacity(wide * high * 4);
    for i in 0..wide * high {
        let (x, y) = (i % wide * 2, i / wide * 2);
        let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| dots[(y + b) * wide * 2 + x + a]);
        let there = four.iter().flatten().count() as f32;
        for k in 0..3 {
            let sum: f32 = four.iter().flatten().map(|(c, light)| c[k] as f32 * light).sum();
            out.push((sum / there.max(1.0)) as u8);
        }
        out.push((there * 63.75) as u8);
    }
    out
}
