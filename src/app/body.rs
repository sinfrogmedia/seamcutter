//! The shape of a piece in all the forms that the app works with. Those take a
//! lot of memory, so shapes that nobody looks at are packed into one plain mesh
//! and unpacked when they are needed again.

use crate::view::DrawMesh;
use manifold_rust::manifold::Manifold;
use seamcutter::mesh::Mesh;
use seamcutter::pick::Picker;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// What it takes to show a shape and to point at it.
#[derive(Clone)]
struct View {
    draw: Arc<DrawMesh>,
    picker: Arc<Picker>,
}

impl View {
    fn new(mesh: &Mesh) -> Self {
        let picker = Arc::new(Picker::new(mesh));
        let verts = mesh.verts.iter().map(|v| v.as_vec3().to_array()).collect();
        let runs = runs(mesh);
        let tris = if mesh.paint.is_empty() {
            mesh.tris.clone()
        } else {
            let mut order: Vec<u32> = (0..mesh.tris.len() as u32).collect();
            order.sort_by_key(|&i| mesh.paint[i as usize]);
            order.into_iter().map(|i| mesh.tris[i as usize]).collect()
        };
        Self { draw: Arc::new(DrawMesh { verts, tris, runs }), picker }
    }
}

/// How many triangles there are of each filament, in order.
fn runs(mesh: &Mesh) -> Vec<(u8, usize)> {
    if mesh.paint.is_empty() {
        return vec![(0, mesh.tris.len())];
    }
    let mut counts = [0; 256];
    mesh.paint.iter().for_each(|&n| counts[n as usize] += 1);
    (0..=255).zip(counts).filter(|r| r.1 > 0).collect()
}

/// At least one of `solid` and `packed` is always there.
#[derive(Default)]
struct Held {
    solid: Option<Arc<Manifold>>,
    view: Option<View>,
    packed: Option<Arc<Mesh>>,
}

/// Shapes that take more than this are worth some waiting to save memory.
const HEAVY: usize = 200 << 20;

/// Shapes with their numbers and what is to be left of them.
pub(super) type Packed = Vec<(u64, Arc<Body>, Arc<Mesh>)>;

pub(super) struct Body {
    tris: usize,
    runs: Vec<(u8, usize)>,
    /// Whether it takes more memory than it has to.
    open: AtomicBool,
    /// Whether everything is there without any waiting.
    ready: AtomicBool,
    held: Mutex<Held>,
}

impl Body {
    /// `mesh` is that of the solid.
    pub fn new(solid: Manifold, mesh: &Mesh) -> Self {
        let held = Held { solid: Some(Arc::new(solid)), ..Held::default() };
        Self::from(mesh, held, true)
    }

    /// One that was made from a solid before.
    pub fn packed(mesh: Mesh) -> Self {
        let mesh = Arc::new(mesh);
        Self::from(&mesh, Held { packed: Some(mesh.clone()), ..Held::default() }, false)
    }

    fn from(mesh: &Mesh, held: Held, open: bool) -> Self {
        Self {
            tris: mesh.tris.len(),
            runs: runs(mesh),
            open: AtomicBool::new(open),
            ready: AtomicBool::new(false),
            held: Mutex::new(held),
        }
    }

    pub fn runs(&self) -> &[(u8, usize)] {
        &self.runs
    }

    /// About how much memory it takes when it is open. The solid keeps
    /// halfedges, normals and a search tree besides.
    pub fn weight(&self) -> usize {
        self.tris * 330
    }

    pub fn packed_weight(&self) -> usize {
        self.tris * 25
    }

    pub fn is_open(&self) -> bool {
        self.open.load(Ordering::Relaxed)
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Relaxed)
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn solid(&self) -> Arc<Manifold> {
        let mut held = self.held();
        if let Some(solid) = &held.solid {
            return solid.clone();
        }
        let mesh = held.packed.clone().unwrap_or_default();
        // Geometry code recurses deeply, and this can be on any thread.
        let make = || {
            let gl = mesh.to_gl();
            Manifold::from_mesh_gl64(&gl)
        };
        let solid = std::thread::scope(|s| {
            let job = std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, make);
            job.expect("Windows refused to start a background task").join()
        });
        let solid = Arc::new(solid.unwrap_or_else(|e| std::panic::resume_unwind(e)));
        held.solid = Some(solid.clone());
        held.packed = None;
        self.open.store(true, Ordering::Relaxed);
        solid
    }

    /// The plain mesh of the solid.
    pub fn mesh(&self) -> Arc<Mesh> {
        let (packed, solid) = {
            let held = self.held();
            (held.packed.clone(), held.solid.clone())
        };
        match (packed, solid) {
            (Some(mesh), _) => mesh,
            (None, Some(solid)) => Arc::new(Mesh::from_solid(&solid)),
            (None, None) => Arc::default(),
        }
    }

    fn view(&self) -> View {
        if let Some(view) = &self.held().view {
            return view.clone();
        }
        // It belongs to the solid, which may leave out a needle of the mesh.
        let solid = self.solid();
        let view = View::new(&Mesh::from_solid(&solid));
        let mut held = self.held();
        // It may have been packed meanwhile.
        if self.is_open() {
            held.view = Some(view.clone());
            self.ready.store(true, Ordering::Relaxed);
        }
        view
    }

    pub fn draw(&self) -> Arc<DrawMesh> {
        self.view().draw
    }

    pub fn picker(&self) -> Arc<Picker> {
        self.view().picker
    }

    /// Gets everything there is about it, so that nothing has to wait for it.
    pub fn prepare(&self) {
        if !self.is_ready() {
            self.view();
        }
    }

    /// Lets go of the solid while it is worked on in another form, if it is a
    /// large one. What it takes to show it stays. `mesh` has to be its own.
    pub fn rest(&self, mesh: &Arc<Mesh>) {
        if self.weight() < HEAVY {
            return;
        }
        let old = {
            let mut held = self.held();
            held.packed = Some(mesh.clone());
            held.solid.take()
        };
        drop(old);
    }

    /// The same, for when it isn't at hand in another form.
    pub fn settle(&self) {
        if self.weight() >= HEAVY && self.held().solid.is_some() {
            self.rest(&self.mesh());
        }
    }

    /// Keeps only `mesh`, which has to be its own.
    pub fn pack(&self, mesh: Arc<Mesh>) {
        let old = {
            let mut held = self.held();
            self.open.store(false, Ordering::Relaxed);
            self.ready.store(false, Ordering::Relaxed);
            std::mem::replace(&mut *held, Held { packed: Some(mesh), ..Held::default() })
        };
        // Giving back that much memory takes a moment.
        std::thread::spawn(move || drop(old));
    }
}

/// Gets shapes ready side by side.
pub(super) fn prepare(pieces: &[super::piece::Piece]) {
    std::thread::scope(|s| {
        for p in pieces.iter().filter(|p| !p.body.is_ready()) {
            let work = || p.body.prepare();
            let job = std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work);
            job.expect("Windows refused to start a background task");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use manifold_rust::linalg::Vec3;

    /// Every triangle with its filament. Their order may change once.
    fn faces(mesh: &Mesh) -> Vec<([[u64; 3]; 3], u8)> {
        let face = |(i, t): (usize, &[u32; 3])| {
            let mut at = t.map(|v| mesh.verts[v as usize].to_array().map(f64::to_bits));
            let first = (0..3).min_by_key(|&k| at[k]).unwrap();
            at.rotate_left(first);
            (at, mesh.paint.get(i).copied().unwrap_or(0))
        };
        let mut all: Vec<_> = mesh.tris.iter().enumerate().map(face).collect();
        all.sort_unstable();
        all
    }

    #[test]
    fn a_shape_is_the_same_after_packing() {
        let ball = Manifold::sphere(20.0, 64);
        let ball = ball.difference(&Manifold::cube(Vec3::new(9.0, 9.0, 60.0), true));
        let mut painted = Mesh::from_solid(&ball);
        painted.paint = (0..painted.tris.len()).map(|i| (i % 5) as u8).collect();
        for solid in [ball, Manifold::from_mesh_gl64(&painted.to_gl())] {
            let mesh = Mesh::from_solid(&solid);
            let body = Body::new(solid, &mesh);
            assert!(body.is_open() && !body.is_ready());
            body.prepare();
            assert!(body.is_ready());
            let (draw, volume) = (body.draw(), body.solid().volume());
            assert_eq!(draw.runs, body.runs());
            for _ in 0..2 {
                body.pack(body.mesh());
                assert!(!body.is_open() && !body.is_ready());
                let again = body.mesh();
                assert!(faces(&again) == faces(&mesh));
                // Whoever needs it gets it back.
                assert!((body.solid().volume() - volume).abs() < 1e-9);
                assert!(body.is_open());
                let now = body.draw();
                assert!(now.verts == draw.verts && now.runs == draw.runs);
                assert!(faces(&body.mesh()) == faces(&mesh));
                // Resting keeps what it takes to show it.
                body.rest(&body.mesh());
                assert!(body.is_ready());
            }
        }
    }
}
