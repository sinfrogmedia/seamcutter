use glam::{DVec2, DVec3};
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use seamcutter::apart;
use seamcutter::around::{self, Film, Skin};
use seamcutter::find::{Dab, Finder, Mirror, onto};
use seamcutter::mesh::Mesh;
use seamcutter::paint::Colored;

fn ball(r: f64, x: f64, y: f64, z: f64) -> Manifold {
    Manifold::sphere(r, 64).translate(Vec3::new(x, y, z))
}

fn rod(r: f64, from: f64, to: f64, z: f64) -> Manifold {
    // Along X.
    Manifold::cylinder(to - from, r, r, 48).rotate(0.0, 90.0, 0.0).translate(Vec3::new(from, 0.0, z))
}

/// A body with a head on a neck, and an arm with a hand on each side.
fn doll() -> Manifold {
    let neck = Manifold::cylinder(20.0, 5.0, 5.0, 48).translate(Vec3::new(0.0, 0.0, 15.0));
    let parts = [
        ball(22.0, 0.0, 0.0, 0.0),
        neck,
        ball(13.0, 0.0, 0.0, 42.0),
        rod(4.0, 18.0, 50.0, 0.0),
        ball(8.0, 54.0, 0.0, 0.0),
        rod(4.0, -50.0, -18.0, 0.0),
        ball(8.0, -54.0, 0.0, 0.0),
    ];
    parts.into_iter().reduce(|a, b| a.union(&b)).unwrap()
}

fn cut(skin: &Skin, line: &around::Loop) -> [f64; 2] {
    let halves = around::cut(skin, &Film::new(skin, line, 1.5), None).unwrap();
    let mut v = [halves.above.volume(), halves.below.volume()];
    v.sort_by(f64::total_cmp);
    v
}

fn near(a: f64, b: f64, off: f64) {
    assert!((a - b).abs() < off, "{a} isn't {b}");
}

#[test]
fn a_click_on_the_head_finds_the_neck() {
    let skin = Skin::new(doll());
    let finder = Finder::new(&skin);
    let spots = finder.spots(&skin, DVec3::new(0.0, -13.0, 42.0));
    let line = finder.line_at(&spots[0], 0.0).unwrap();
    near(line.length(), 31.4, 1.5);
    assert!(line.points.iter().all(|p| (20.0..31.5).contains(&p.z)), "{:?}", line.points[0]);
    let head = 4.0 / 3.0 * std::f64::consts::PI * 13f64.powi(3);
    let [small, _] = cut(&skin, &line);
    assert!((head * 0.97..head * 1.12).contains(&small), "{small} of {head}");
    // It can be moved along.
    let moved = finder.line_at(&spots[0], -1.0).unwrap();
    let z = |l: &around::Loop| l.points.iter().map(|p| p.z).sum::<f64>() / l.points.len() as f64;
    near((z(&moved) - z(&line)).abs(), 1.0, 0.1);
}

#[test]
fn a_click_on_a_hand_offers_wrist_and_shoulder() {
    let skin = Skin::new(doll());
    let finder = Finder::new(&skin);
    let spots = finder.spots(&skin, DVec3::new(62.0, 0.0, 0.0));
    let places: Vec<f64> = spots
        .iter()
        .map(|s| {
            let l = finder.line_at(s, 0.0).unwrap();
            l.points.iter().map(|p| p.x).sum::<f64>() / l.points.len() as f64
        })
        .collect();
    assert!(places.iter().any(|x| (20.0..50.0).contains(x)), "{places:?}");
    for s in &spots {
        cut(&skin, &finder.line_at(s, 0.0).unwrap());
    }
}

#[test]
fn a_ball_has_nothing_to_take_off() {
    let skin = Skin::new(ball(20.0, 0.0, 0.0, 0.0));
    assert!(Finder::new(&skin).spots(&skin, DVec3::new(20.0, 0.0, 0.0)).is_empty());
}

#[test]
fn the_brush_goes_through_and_finds_the_fold() {
    let skin = Skin::new(doll());
    let finder = Finder::new(&skin);
    let mut marks = finder.no_marks();
    // A few careless strokes over the head from the front, not quite to the neck.
    for i in 0..60 {
        let (x, z) = ((i % 10) as f64 * 3.0 - 13.5, (i / 10) as f64 * 4.0 + 33.0);
        let from = DVec3::new(x, -40.0, z);
        let way = DVec3::Y;
        let Some((at, _)) = skin.hit(from, from + way) else { continue };
        let deep = finder.depth(at, way);
        finder.mark(&mut marks, &Dab { at, way, radius: 5.0, deep, erase: false });
    }
    let found = finder.around_marks(&marks, 6.0).unwrap();
    let z = found.line.points.iter().map(|p| p.z).sum::<f64>() / found.line.points.len() as f64;
    assert!((22.0..33.0).contains(&z), "the line is at {z}");
    assert!(found.line.length() < 45.0, "{}", found.line.length());
    assert!(found.missed < 0.1);
    cut(&skin, &found.line);
}

#[test]
fn the_brush_on_the_surface_stays_in_front() {
    let skin = Skin::new(ball(20.0, 0.0, 0.0, 0.0));
    let finder = Finder::new(&skin);
    let mut marks = finder.no_marks();
    let dab = Dab { at: DVec3::X * 20.0, way: -DVec3::X, radius: 7.0, deep: 0.0, erase: false };
    finder.mark(&mut marks, &dab);
    let shown = finder.shown(&marks, 0.0);
    assert!(!shown.is_empty() && shown.iter().all(|p| p[0] > 15.0));
    let line = finder.around_marks(&marks, 2.0).unwrap().line;
    assert!((25.0..50.0).contains(&line.length()), "{}", line.length());
    finder.mark(&mut marks, &Dab { erase: true, radius: 9.0, ..dab });
    assert!(!marks.contains(&true));
    assert!(finder.around_marks(&marks, 2.0).is_err());
}

/// A rod in bands of color: 1, 2, 1, 3.
fn bands() -> Skin {
    let part = |from, to, own| Colored { solid: rod(8.0, from, to, 0.0), own };
    let parts = [part(0.0, 20.0, 1), part(20.0, 30.0, 2), part(30.0, 50.0, 1), part(50.0, 70.0, 3)];
    Skin::new(around::join(&parts))
}

#[test]
fn colors_go_where_they_are_sent() {
    let skin = bands();
    let finder = Finder::new(&skin);
    let place = |sides: &[(u8, bool)]| {
        let found = finder.between_colors(&skin, &[], sides).unwrap();
        cut(&skin, &found.line);
        found.line.points.iter().map(|p| p.x).sum::<f64>() / found.line.points.len() as f64
    };
    // Color 1 is on both sides, so it is left open; the seam takes a border.
    let x = place(&[(2, true), (3, false)]);
    assert!((x - 30.0).abs() < 1.0 || (x - 50.0).abs() < 1.0, "at {x}");
    let x = place(&[(3, true), (1, false), (2, false)]);
    near(x, 50.0, 1.0);
    assert!(finder.between_colors(&skin, &[], &[(1, true)]).is_err());
}

#[test]
fn small_patches_go_with_what_is_around_them() {
    let patch = Manifold::cube(Vec3::new(1.5, 1.5, 3.0), false).translate(Vec3::new(8.0, -0.7, 6.0));
    let body = rod(8.0, 0.0, 30.0, 0.0);
    let parts = [
        Colored { solid: body.difference(&patch), own: 1 },
        Colored { solid: body.intersection(&patch), own: 2 },
        Colored { solid: rod(8.0, 30.0, 60.0, 0.0), own: 2 },
    ];
    let skin = Skin::new(around::join(&parts));
    let found = Finder::new(&skin).between_colors(&skin, &[], &[(1, true), (2, false)]).unwrap();
    assert!(found.line.points.iter().all(|p| (p.x - 30.0).abs() < 1.5));
    assert!(found.missed < 0.05);
}

#[test]
fn mirrors_are_found() {
    let skin = Skin::new(doll().translate(Vec3::new(7.0, 0.0, 0.0)));
    let [x, y] = Mirror::find(&skin);
    near(x.0.at, 7.0, 0.1);
    assert!(x.1 < 0.01 && y.1 < 0.01, "{x:?} {y:?}");
    let odd = Skin::new(ball(10.0, 0.0, 0.0, 0.0).union(&rod(3.0, 0.0, 60.0, 0.0)));
    assert!(Mirror::find(&odd)[0].1 > 0.02);
    let p = x.0.point(DVec3::new(57.0, 1.0, 2.0));
    near(p.x, -43.0, 0.2);
    assert!(onto(&skin.solid, &[DVec3::new(69.5, 0.0, 0.0)], 1.0).is_ok());
    assert!(onto(&skin.solid, &[DVec3::new(90.0, 0.0, 0.0)], 1.0).is_err());
}

#[test]
fn a_scribble_stands_for_the_whole_part() {
    let skin = Skin::new(doll());
    let finder = Finder::new(&skin);
    let mut marks = finder.no_marks();
    let mut dab = |x: f64, z: f64| {
        let from = DVec3::new(x, -40.0, z);
        let (at, _) = skin.hit(from, from + DVec3::Y).unwrap();
        let deep = finder.depth(at, DVec3::Y);
        finder.mark(&mut marks, &Dab { at, way: DVec3::Y, radius: 4.0, deep, erase: false });
    };
    (0..8).for_each(|i| dab(i as f64 * 2.0 - 7.0, 42.0 + i as f64));
    let found = finder.whole_part(&skin, &marks, 0.93).unwrap();
    assert!(found.line.points.iter().all(|p| (20.0..32.0).contains(&p.z)));
    // On the body, it stands for no part.
    let mut marks = finder.no_marks();
    let at = DVec3::Y * -22.0;
    finder.mark(&mut marks, &Dab { at, way: DVec3::Y, radius: 6.0, deep: 0.0, erase: false });
    assert!(finder.whole_part(&skin, &marks, 0.93).is_none());
}

#[test]
fn a_color_edge_has_its_own_on_the_other_side() {
    // Sleeves that end at 28 mm on one arm, and askew at about 30 on the other.
    let solid = doll().refine_to_length(1.5);
    let mut mesh = seamcutter::mesh::Mesh::from_solid(&solid);
    let bare = |t: &[u32; 3]| {
        let at = t.iter().map(|&i| mesh.verts[i as usize]).sum::<DVec3>() / 3.0;
        at.x > 28.0 || at.x < (-30.0 + at.z * 0.5).min(-20.0)
    };
    mesh.paint = mesh.tris.iter().map(|t| if bare(t) { 1 } else { 4 }).collect();
    let solid = Manifold::from_mesh_gl64(&mesh.to_gl());
    let skin = Skin::new(around::join(&[Colored { solid, own: 1 }]));
    let lines = around::slices(&skin, 15.0, 0.8);
    assert_eq!(lines.len(), 2);
    let right = lines.iter().find(|l| l.points[0].x > 0.0).unwrap();
    let left = lines.iter().find(|l| l.points[0].x < 0.0).unwrap();
    let mirror = Mirror { axis: 0, at: 0.0 };
    assert_eq!(mirror.twin(&lines, right), Some(left));
    assert_eq!(mirror.twin(&lines, left), Some(right));
    // A film faces the same way on both sides, so the arm is once above it and
    // once below.
    assert!(mirror.swaps(right, &left.points));
    // Without an edge there, there is nothing to go by.
    assert_eq!(mirror.twin(std::slice::from_ref(right), right), None);
    // Cutting there leaves each arm in one color.
    for line in &lines {
        let halves = around::cut(&skin, &Film::new(&skin, line, 0.8), None).unwrap();
        let arm = if halves.above.volume() < halves.below.volume() { halves.above } else { halves.below };
        // The face of the cut has no paint: it takes the color of the piece.
        let paint = seamcutter::mesh::Mesh::from_solid(&arm).paint;
        assert!(paint.iter().all(|n| *n < 2));
    }
}

#[test]
fn colors_that_touch_in_several_places_come_apart() {
    // A black post with a green cap, whose two flaps reach down and are stuck
    // to the post again. White shoes go with the post by themselves.
    let block = |x: f64, y: f64, z: f64, at: [f64; 3]| {
        Manifold::cube(Vec3::new(x, y, z), true).translate(Vec3::new(at[0], at[1], at[2]))
    };
    let post = block(20.0, 20.0, 40.0, [0.0, 0.0, 0.0]);
    let cap = block(40.0, 20.0, 10.0, [0.0, 0.0, 24.9]);
    let flap = |x: f64| block(4.0, 10.0, 24.0, [x, 0.0, 10.0]);
    let foot = |x: f64| block(6.1, 6.0, 5.0, [x, 0.0, 0.5]);
    let hollow = block(4.0, 4.0, 4.0, [0.0, 0.0, -10.0]);
    let parts = [cap, flap(17.0), flap(-17.0), foot(12.9), foot(-12.9)];
    let solid = parts.iter().fold(post, |all, part| all.union(part)).difference(&hollow);
    let solid = solid.refine_to_length(0.8);
    let mut mesh = seamcutter::mesh::Mesh::from_solid(&solid);
    let color = |t: &[u32; 3]| {
        let at = t.iter().map(|&i| mesh.verts[i as usize]).sum::<DVec3>() / 3.0;
        match at {
            _ if at.x.abs() > 10.05 || at.z > 19.95 => 4,
            _ if at.z < -15.0 => 6,
            _ => 2,
        }
    };
    mesh.paint = mesh.tris.iter().map(color).collect();
    let solid = Manifold::from_mesh_gl64(&mesh.to_gl());
    let whole = solid.volume();
    let skin = Skin::new(around::join(&[Colored { solid, own: 2 }]));
    let finder = Finder::new(&skin);
    let found = finder.between_colors(&skin, &[], &[(4, true), (2, false)]).unwrap();
    assert_eq!(found.line.also.len(), 2);
    assert!(found.missed < 0.001);
    let pegs = around::Pegs { count: 2, diameter: 3.0, depth: 4.0, gap: 0.1, wall: 1.0, flip: false };
    for join in [None, Some(around::Join::Pegs(pegs))] {
        let halves = apart::cut(around::Whole::Lent(&skin), &found.line, join).unwrap();
        let [above, below] = [halves.above, halves.below];
        assert_eq!(halves.pegs, if join.is_some() { 2 } else { 0 });
        // Without the solid it comes out the same.
        let light = Skin::of_mesh(seamcutter::mesh::Mesh::from_solid(&skin.solid));
        let light = around::Whole::Own(Box::new(light));
        let same = apart::cut(light, &found.line, join).unwrap();
        near(same.above.volume(), above.volume(), 1e-6);
        near(same.below.volume(), below.volume(), 1e-6);
        if join.is_none() {
            near(above.volume() + below.volume(), whole, 0.01);
            near(below.volume(), 16000.0 - 64.0, 60.0);
            assert!(above.intersection(&below).volume() < 1.0);
        }
        for (solid, colors) in [(&above, [0, 4, 4]), (&below, [0, 2, 6])] {
            let mesh = seamcutter::mesh::Mesh::from_solid(solid);
            assert!(mesh.paint.iter().all(|n| colors.contains(n)));
            assert_eq!(seamcutter::mesh::loose_parts(solid).len(), 1);
        }
    }
    // Or one of them gets a thick body that slides into the other.
    let recess = around::Recess { depth: 6.0, rim: 3.0, slope: 45.0, gap: 0.15, flip: false, taper: 10.0 };
    let line = apart::area(&skin, DVec3::new(0.0, 0.0, -20.0), 6).unwrap();
    for flip in [false, true] {
        let join = around::Join::Recess(around::Recess { flip, ..recess });
        let halves = apart::cut(around::Whole::Lent(&skin), &line, Some(join)).unwrap();
        let (rest, shoe) = (halves.above, halves.below);
        // It stays 2 mm away from the hollow above, and from the sole.
        near(shoe.bounding_box().max.z, if flip { -15.0 } else { -14.15 }, 0.3);
        near(rest.bounding_box().min.z, if flip { -17.85 } else { -15.0 }, 0.3);
        // From the outside it looks as before.
        let b = shoe.slice(-14.6).bounds();
        assert!(flip || (17.0..18.0).contains(&(b.max.x - b.min.x)), "{b:?}");
        assert!(shoe.volume() + rest.volume() > whole - 150.0);
        for down in [0.0, 1.0, 4.0] {
            let moved = shoe.translate(Vec3::new(0.0, 0.0, -down));
            assert!(moved.intersection(&rest).volume() < 0.5);
        }
        let colors = |s: &Manifold| seamcutter::mesh::Mesh::from_solid(s).paint;
        assert!(colors(&shoe).iter().all(|n| *n == 6));
        assert!(!colors(&rest).contains(&6));
    }
    // A shoe comes off by a click, and only in its own color.
    let line = apart::area(&skin, DVec3::new(0.0, 3.0, -20.0), 6).unwrap();
    let halves = apart::cut(around::Whole::Lent(&skin), &line, None).unwrap();
    let shoe = seamcutter::mesh::Mesh::from_solid(&halves.below);
    assert!(shoe.paint.iter().all(|n| [0, 6].contains(n)));
    near(halves.below.volume(), 2000.0, 100.0);
    // The post holds the shoe, so it doesn't come off by itself.
    assert!(apart::area(&skin, DVec3::new(10.0, 0.0, -12.0), 2).is_err());
    // It is the same after saving.
    let text = serde_json::to_string(&found.line).unwrap();
    let again: around::Loop = serde_json::from_str(&text).unwrap();
    assert_eq!((again.also.len(), again.colors), (2, found.line.colors));
}

#[test]
fn areas_that_are_picked_come_off_together() {
    // A gray leg, a white sock, a gray shoe with a white stripe, and a white sole.
    let block = |x: f64, z: [f64; 2]| {
        Manifold::cube(Vec3::new(x, x, z[1] - z[0]), true)
            .translate(Vec3::new(0.0, 0.0, (z[0] + z[1]) / 2.0))
    };
    let solid = block(16.0, [0.0, 500.0]).union(&block(24.0, [0.0, 20.0])).refine_to_length(1.0);
    let mut mesh = seamcutter::mesh::Mesh::from_solid(&solid);
    let color = |t: &[u32; 3]| {
        let at = t.iter().map(|&i| mesh.verts[i as usize]).sum::<DVec3>() / 3.0;
        match at.z {
            z if z > 30.0 => 1,
            z if z > 20.01 => 2,
            z if z < 5.0 => 2,
            z if at.x > 11.9 && (10.0..14.0).contains(&z) && at.y.abs() < 6.0 => 2,
            _ => 1,
        }
    };
    mesh.paint = mesh.tris.iter().map(color).collect();
    let solid = Manifold::from_mesh_gl64(&mesh.to_gl());
    let whole = solid.volume();
    let skin = Skin::new(around::join(&[Colored { solid, own: 1 }]));
    let sock = (DVec3::new(8.0, 0.0, 25.0), 2);
    let shoe = (DVec3::new(-12.0, 0.0, 12.0), 1);
    let stripe = (DVec3::new(12.0, 0.0, 12.0), 2);
    let sole = (DVec3::new(0.0, -12.0, 2.0), 2);
    let below = |picks: &[(DVec3, u8)], join| {
        let found = apart::picked(&skin, picks);
        let line = found.line.unwrap();
        assert_eq!(line.picks().len(), picks.len());
        // It is the same after saving.
        let text = serde_json::to_string(&line).unwrap();
        let line: around::Loop = serde_json::from_str(&text).unwrap();
        let halves = apart::cut(around::Whole::Lent(&skin), &line, join).unwrap();
        (halves, found.along.contains(&true))
    };
    // The sock takes along what hangs on it, and the cut is where the seam is
    // shown. The white of the sole must not be taken for the sock.
    let (halves, along) = below(&[sock], None);
    assert!(along);
    near(halves.below.bounding_box().max.z, 30.0, 1.0);
    near(halves.above.volume() + halves.below.volume(), whole, 1.0);
    for join in [
        None,
        Some(around::Join::Recess(around::Recess {
            depth: 4.0, rim: 1.0, slope: 0.0, gap: 0.15, flip: false, taper: 10.0,
        })),
    ] {
        let (halves, along) = below(&[sock, shoe, stripe, sole], join);
        assert!(!along);
        near(halves.above.bounding_box().min.z, 30.0, 1.0);
        // What is new on each side has the color that it has at the seam.
        let top = halves.below.bounding_box().max.z;
        let mesh = seamcutter::mesh::Mesh::from_solid(&halves.below);
        for (t, paint) in mesh.tris.iter().zip(&mesh.paint) {
            if t.iter().all(|&i| mesh.verts[i as usize].z > top - 0.1) {
                assert_eq!(*paint, 2);
            }
        }
        let mesh = seamcutter::mesh::Mesh::from_solid(&halves.above);
        assert!(mesh.paint.iter().all(|n| *n == 1));
    }
    // The shoe without the sock comes off below it.
    let (halves, _) = below(&[shoe, sole], None);
    near(halves.above.bounding_box().min.z, 20.0, 1.0);
    // Two clicks on one area are one.
    let twice = apart::picked(&skin, &[sock, (DVec3::new(-8.0, 0.0, 26.0), 2)]);
    assert_eq!(twice.line.unwrap().picks().len(), 1);
    // The sock and the sole don't touch, so each is a line of its own. The sole
    // hangs on the sock, so it goes first.
    let far = apart::picked(&skin, &[sock, sole]).line.unwrap();
    assert_eq!((far.filament, far.apart.len()), (2, 1));
    assert!(far.area.unwrap().z < 5.0 && far.apart[0].area.unwrap().z > 20.0);
    let ends = apart::picked(&skin, &[(DVec3::new(8.0, 0.0, 60.0), 1), sole]).line.unwrap();
    assert_eq!(ends.apart.len(), 1);
}

#[test]
fn joints_show_before_the_cut() {
    let solid = Manifold::cylinder(60.0, 10.0, 10.0, 64).refine_to_length(2.0);
    let skin = Skin::new(solid);
    let ring: Vec<DVec3> = (0..64)
        .map(|i| (DVec2::from_angle(std::f64::consts::TAU * i as f64 / 64.0) * 10.0).extend(30.0))
        .collect();
    let out = ring.iter().map(|p| p.truncate().normalize().extend(0.0)).collect();
    let line = around::Loop { points: ring, out, ..Default::default() };
    let film = Film::new(&skin, &line, 0.5);
    let recess = |depth: f64| around::Recess { depth, rim: 2.0, slope: 0.0, gap: 0.15, flip: false, taper: 10.0 };
    let top = |g: &around::Ghost| g.tris.iter().flatten().map(|p| p.z).fold(0.0, f64::max);
    for depth in [3.0, 9.0] {
        let ghost = around::ghost(&skin, &film, &around::Join::Recess(recess(depth)));
        assert!(ghost.fits && !ghost.lines.is_empty());
        near(top(&ghost), 30.0 + depth, 0.3);
    }
    // Too tall for what is above.
    assert!(!around::ghost(&skin, &film, &around::Join::Recess(recess(40.0))).fits);
    let pegs = around::Pegs { count: 2, diameter: 3.0, depth: 7.0, gap: 0.1, wall: 1.0, flip: true };
    let ghost = around::ghost(&skin, &film, &around::Join::Pegs(pegs));
    let low = ghost.tris.iter().flatten().map(|p| p.z).fold(99.0, f64::min);
    assert!(ghost.fits);
    near(low, 23.0, 0.3);
}

/// A solid with the color that `color` gives the middle of each triangle.
fn painted(solid: &Manifold, color: impl Fn(DVec3) -> u8) -> Skin {
    let mut mesh = seamcutter::mesh::Mesh::from_solid(solid);
    let middle = |t: &[u32; 3]| t.iter().map(|&i| mesh.verts[i as usize]).sum::<DVec3>() / 3.0;
    mesh.paint = mesh.tris.iter().map(|t| color(middle(t))).collect();
    let solid = Manifold::from_mesh_gl64(&mesh.to_gl());
    Skin::new(around::join(&[Colored { solid, own: 1 }]))
}

fn post(r: f64, x: f64, z: [f64; 2]) -> Manifold {
    Manifold::cylinder(z[1] - z[0], r, r, 64).translate(Vec3::new(x, 0.0, z[0]))
}

fn width(solid: &Manifold, z: f64) -> f64 {
    let b = solid.slice(z).bounds();
    b.max.x - b.min.x
}

#[test]
fn a_foot_leaves_the_cuff_and_the_other_foot_alone() {
    // Shoes wider than the cuffs above them, and almost touching.
    let leg = |x: f64| {
        post(8.0, x, [30.0, 200.0]).union(&post(4.0, x, [19.0, 31.0])).union(&post(12.0, x, [0.0, 20.0]))
    };
    let bar = Manifold::cube(Vec3::new(40.0, 16.0, 20.0), true).translate(Vec3::new(12.0, 0.0, 195.0));
    let solid = leg(0.0).union(&leg(24.2)).union(&bar).refine_to_length(1.5);
    let skin = painted(&solid, |p| if p.z > 29.99 { 1 } else { 2 });
    let line = apart::area(&skin, DVec3::new(4.0, 0.0, 25.0), 2).unwrap();
    let recess = around::Recess {
        depth: 5.0, rim: 3.0, slope: 45.0, gap: 0.15, flip: false, taper: 10.0,
    };
    let ghost = apart::preview(&skin, &line, &recess).unwrap();
    assert!(ghost.fits && ghost.only.is_none() && ghost.way.unwrap().z > 0.99);
    let top = ghost.tris.iter().flatten().map(|p| p.z).fold(0.0, f64::max);
    // It counts from the end of the seam, which goes in a little at the edge.
    assert!((35.0..37.0).contains(&top), "{top}");
    let halves = apart::cut(around::Whole::Lent(&skin), &line, Some(around::Join::Recess(recess))).unwrap();
    let (rest, foot) = (halves.above, halves.below);
    near(foot.bounding_box().max.z, top - 0.15, 0.1);
    // The body is within the sock's outline and gets narrower.
    let (low, high) = (width(&foot, top - 4.5), width(&foot, top - 0.5));
    assert!((6.5..8.0).contains(&low), "{low}");
    near(low - high, 2.0 * 4.0 * 10f64.to_radians().tan(), 0.2);
    // Nothing is taken off the shoe, or added to the other one.
    near(foot.slice(10.0).area(), solid.slice(10.0).area() / 2.0, 0.5);
    // The pocket leaves the space that was asked for.
    let shared = foot.intersection(&rest).volume();
    assert!(shared < 0.1, "{shared}");
    let moved = foot.translate(Vec3::new(0.0, 0.0, -2.0));
    assert!(moved.intersection(&rest).volume() < 0.01);
}

#[test]
fn a_head_gets_a_flat_end() {
    let block = Manifold::cube(Vec3::new(40.0, 40.0, 40.0), true).translate(Vec3::new(0.0, 0.0, 20.0));
    let solid = block.union(&post(6.0, 0.0, [30.0, 60.0])).union(&post(10.0, 0.0, [55.0, 75.0]));
    let solid = solid.refine_to_length(1.0);
    // The collar is higher on one side.
    let skin = painted(&solid, |p| if p.z > 47.0 + p.x * 0.6 { 2 } else { 1 });
    let line = apart::area(&skin, DVec3::new(10.0, 0.0, 65.0), 2).unwrap();
    for (depth, flip) in [(4.0, false), (10.0, false), (3.0, true)] {
        let recess = around::Recess { depth, rim: 3.0, slope: 45.0, gap: 0.15, flip, taper: 10.0 };
        let ghost = apart::preview(&skin, &line, &recess).unwrap();
        assert_eq!(ghost.way.unwrap().z < 0.0, !flip);
        let join = Some(around::Join::Recess(recess));
        let halves = apart::cut(around::Whole::Lent(&skin), &line, join).unwrap();
        let (head, body) = (halves.above, halves.below);
        // They touch all over the seam, where rounding leaves slivers of less than
        // a thousandth of a millimeter. How many depends on the compiler.
        let shared = head.intersection(&body).volume();
        assert!(shared < 0.1, "{shared}");
        if flip {
            continue;
        }
        let low = head.bounding_box().min.z;
        near(low, 47.0 - 3.6 - depth + 0.15, 0.7);
        // All of the end is flat, and as wide as the taper leaves it.
        let mesh = seamcutter::mesh::Mesh::from_solid(&head);
        let flat = |t: &&[u32; 3]| t.iter().all(|&i| mesh.verts[i as usize].z < low + 0.01);
        let area: f64 = mesh.tris.iter().filter(flat).map(|t| {
            let [a, b, c] = t.map(|i| mesh.verts[i as usize]);
            (b - a).cross(c - a).length() / 2.0
        }).sum();
        near(area, head.slice(low + 0.05).area(), 1.0);
        assert!(area > 12.0, "{area}");
        let moved = head.translate(Vec3::new(0.0, 0.0, 3.0));
        assert!(moved.intersection(&body).volume() < 0.01);
    }
}

#[test]
fn areas_that_do_not_touch_become_pieces_of_their_own() {
    // A body with two arms, each with a hand behind a bracelet.
    let block = |x: [f64; 2], r: f64| {
        Manifold::cube(Vec3::new(x[1] - x[0], r * 2.0, r * 2.0), true)
            .translate(Vec3::new((x[0] + x[1]) / 2.0, 0.0, 50.0))
    };
    let solid = block([-20.0, 20.0], 20.0).union(&block([-60.0, 60.0], 5.0)).refine_to_length(1.5);
    let skin = painted(&solid, |p| match p.x.abs() {
        x if x < 24.99 => 1,
        x if x > 45.0 || x < 40.0 => 2,
        _ => 3,
    });
    let whole = solid.volume();
    let at = |x: f64| (DVec3::new(x, -5.0, 50.0), 2);
    // Whatever the order of the clicks, hands go before the arms they are on.
    for picks in [[at(30.0), at(-55.0), at(55.0), at(-30.0)], [at(55.0), at(30.0), at(-30.0), at(-55.0)]] {
        let line = apart::picked(&skin, &picks).line.unwrap();
        let text = serde_json::to_string(&line).unwrap();
        let line: around::Loop = serde_json::from_str(&text).unwrap();
        let lines: Vec<around::Loop> = line.each().collect();
        assert_eq!(lines.len(), 4);
        let recess = around::Recess {
            depth: 2.0, rim: 3.0, slope: 45.0, gap: 0.0, flip: false, taper: 10.0,
        };
        for join in [None, Some(around::Join::Recess(recess))] {
            let mut rest = skin.solid.clone();
            let mut sizes = Vec::new();
            for line in &lines {
                let now = Skin::new(rest);
                let halves = apart::cut(around::Whole::Lent(&now), line, join).unwrap();
                let (part, left) = match halves.second_up {
                    true => (halves.above, halves.below),
                    false => (halves.below, halves.above),
                };
                let b = part.bounding_box();
                sizes.push((b.min.x.abs().min(b.max.x.abs()), b.min.x.abs().max(b.max.x.abs())));
                assert_eq!(seamcutter::mesh::loose_parts(&part).len(), 1);
                rest = left;
            }
            sizes.sort_by(|a, b| a.0.total_cmp(&b.0));
            assert!(sizes[..2].iter().all(|s| s.0 < 26.0 && s.1 < 48.0), "{sizes:?}");
            assert!(sizes[2..].iter().all(|s| s.0 > 40.0 && s.1 > 59.9), "{sizes:?}");
            if join.is_none() {
                near(rest.volume(), whole - 2.0 * 35.0 * 100.0, 30.0);
            }
        }
    }
}

#[test]
fn what_is_picked_on_both_sides_has_no_other_side() {
    let block = |x: f64, r: f64| {
        Manifold::cube(Vec3::new(x, r * 2.0, r * 2.0), true).translate(Vec3::new(0.0, 0.0, 50.0))
    };
    let solid = block(40.0, 20.0).union(&block(120.0, 5.0)).refine_to_length(2.0);
    let skin = painted(&solid, |p| if p.x.abs() < 24.0 { 1 } else { 2 });
    let [left, right] = [-40.0, 40.0].map(|x| (DVec3::new(x, -5.0, 50.0), 2));
    assert_eq!(apart::others(&skin, &[left], &[right]), vec![right]);
    assert_eq!(apart::others(&skin, &[left, right], &[right, left]), vec![]);
}

#[test]
fn a_recess_keeps_a_hollow_and_says_early_when_there_is_no_room() {
    let cube = |x: f64, y: f64, z: f64, at: f64| {
        Manifold::cube(Vec3::new(x, y, z), true).translate(Vec3::new(0.0, 0.0, at))
    };
    // A hollow well inside the picked end.
    let solid = cube(30.0, 30.0, 80.0, 0.0).difference(&cube(10.0, 10.0, 10.0, 30.0)).refine_to_length(2.0);
    let skin = painted(&solid, |p| if p.z > 10.0 { 2 } else { 1 });
    let line = apart::picked(&skin, &[(DVec3::new(15.0, 0.0, 30.0), 2)]).line.unwrap();
    let recess = around::Recess { depth: 3.0, rim: 3.0, slope: 45.0, gap: 0.0, flip: false, taper: 10.0 };
    let cut = |skin: &Skin, line: &around::Loop| {
        apart::cut(around::Whole::Lent(skin), line, Some(around::Join::Recess(recess)))
    };
    let halves = cut(&skin, &line).unwrap();
    near(halves.above.volume() + halves.below.volume(), 72000.0 - 1000.0, 30.0);
    // A rod too thin for walls around the pocket.
    let rod = cube(2.0, 2.0, 80.0, 0.0).refine_to_length(0.5);
    let skin = painted(&rod, |p| if p.z > 10.0 { 2 } else { 1 });
    let line = apart::picked(&skin, &[(DVec3::new(1.0, 0.0, 30.0), 2)]).line.unwrap();
    assert!(cut(&skin, &line).err().unwrap().contains("no room"));
}

#[test]
fn a_neck_slides_out_of_its_collar() {
    // A neck that widens down to the crease where a collar stands up around it.
    let p = |x: f64, y: f64| manifold_rust::linalg::Vec2::new(x, y);
    let side = vec![p(0.0, 0.0), p(25.0, 0.0), p(20.0, 30.0), p(11.0, 37.0), p(8.5, 36.0), p(8.0, 30.0), p(3.0, 34.0), p(3.0, 60.0), p(0.0, 60.0)];
    let solid = Manifold::revolve(&vec![side], 96, 360.0).refine_to_length(0.8);
    let mut mesh = Mesh::from_solid(&solid);
    mesh.paint = mesh
        .tris
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| mesh.verts[i as usize]);
            let m = (a + b + c) / 3.0;
            // The collar faces the neck.
            let outward = (b - a).cross(c - a).truncate().dot(m.truncate()) > -1e-6;
            1 + (m.z > 30.0 && m.truncate().length() < 8.0 && outward) as u8
        })
        .collect();
    let skin = Skin::of_mesh(mesh);
    let line = apart::area(&skin, DVec3::new(3.0, 0.0, 50.0), 2).unwrap();
    for gap in [0.1, 0.3] {
        let recess = around::Recess { depth: 3.0, rim: 3.0, slope: 45.0, gap, flip: false, taper: 10.0 };
        let halves = apart::cut(around::Whole::Lent(&skin), &line, Some(around::Join::Recess(recess))).unwrap();
        let (piece, rest) = if halves.second_up { (halves.above, halves.below) } else { (halves.below, halves.above) };
        // Nothing of it is wider than where it meets the collar.
        let b = piece.bounding_box();
        assert!(b.max.x < 8.1 && b.min.x > -8.1, "{:?}", b);
        assert!(b.min.z < 27.5, "{:?}", b);
        // It reaches the collar all around, without a ledge below.
        near(width(&piece, 30.0), 16.0, 0.1);
        let [edge, below] = [29.9, 27.5].map(|z| width(&piece, z));
        assert!((14.0..edge).contains(&below), "{edge} {below}");
        // It meets nothing on its way out, even if it isn't quite straight.
        for (x, z) in [(0.0, 0.0), (0.0, 0.5), (gap * 0.5, 1.0), (0.0, 2.0), (gap, 3.0), (0.0, 6.0)] {
            let moved = piece.translate(manifold_rust::linalg::Vec3::new(x, 0.0, z));
            let overlap = moved.intersection(&rest).volume();
            assert!(overlap < 0.1, "{gap} {x} {z}: {overlap}");
        }
    }
}
