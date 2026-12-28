use glam::DVec3;
use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use seamcutter::apart;
use seamcutter::around::{self, Film, Skin};
use seamcutter::find::{Dab, Finder, Mirror, onto};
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
    let recess = around::Recess { depth: 6.0, rim: 3.0, slope: 45.0, gap: 0.15, flip: false };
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
