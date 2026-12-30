//! What to call a piece that has just come off, going by where it was.

use super::*;
use seamcutter::apart::Picked;
use seamcutter::around::Loop;

/// The name of a part of a figure that stands and faces the front, if it looks
/// like one. `rest_top` is how high up the rest of it goes.
pub(super) fn guess(
    (lo, hi): (DVec3, DVec3),
    rest_top: f64,
    whole: (DVec3, DVec3),
) -> Option<&'static str> {
    let size = whole.1 - whole.0;
    // Lying down, or not a figure at all.
    if size.z < size.x.max(size.y) * 0.9 {
        return None;
    }
    let part = hi - lo;
    // Nothing but a part of it, please.
    if part.z > size.z * 0.62 || part.z < size.z * 0.03 {
        return None;
    }
    let up = |z: f64| (z - whole.0.z) / size.z;
    let (from, to) = (up(lo.z), up(hi.z));
    let middle = (whole.0.x + whole.1.x) / 2.0;
    let beside = ((lo.x + hi.x) / 2.0 - middle) / size.x;
    // Seen from the figure, so its left is on the right of the picture.
    let side = |[left, right]: [&'static str; 2]| if beside > 0.0 { left } else { right };
    if to > 0.97 && from > 0.6 {
        // Hair and hats leave some of the head below them.
        return (up(rest_top) < from + (to - from) * 0.35).then_some("Head");
    }
    if from < 0.03 {
        let both = lo.x < middle - size.x * 0.08 && hi.x > middle + size.x * 0.08;
        return match (to < 0.25, both) {
            (true, true) => Some("Feet"),
            (true, false) => Some(side(["Left foot", "Right foot"])),
            (false, true) => Some("Legs"),
            (false, false) => Some(side(["Left leg", "Right leg"])),
        };
    }
    let at_edge = lo.x < whole.0.x + size.x * 0.12 || hi.x > whole.1.x - size.x * 0.12;
    if from > 0.25 && to > 0.45 && to < 0.92 && part.z > size.z * 0.12 && at_edge && beside.abs() > 0.15 {
        return Some(side(["Left arm", "Right arm"]));
    }
    None
}

/// The line around what was picked, with what each part is to be called and
/// whether it is only for glue.
pub(super) fn dressed(
    found: &Picked,
    picks: &[(DVec3, u8)],
    glue: &[(DVec3, u8)],
    whole: (DVec3, DVec3),
) -> Result<Loop, String> {
    let mut line = found.line.clone()?;
    for part in &found.parts {
        let own = match part.line {
            Some(0) => &mut line,
            Some(n) => match line.apart.get_mut(n - 1) {
                Some(own) => own,
                None => continue,
            },
            None => continue,
        };
        own.glue = part.picks.iter().any(|&i| picks.get(i).is_some_and(|p| glue.contains(p)));
        own.name = guess((part.lo, part.hi), part.rest_top, whole).unwrap_or_default().to_owned();
    }
    Ok(line)
}

/// The same part on the other side of a figure, or nothing if it has none.
pub(super) fn across(name: &str) -> String {
    match name.split_once(' ') {
        Some(("Left", part)) => format!("Right {part}"),
        Some(("Right", part)) => format!("Left {part}"),
        _ => String::new(),
    }
}

/// `name`, or with a number if one of `used` is called that.
pub(super) fn unused(name: &str, used: &[&str]) -> String {
    let mut out = name.to_owned();
    let mut n = 2;
    while used.contains(&out.as_str()) {
        out = format!("{name} {n}");
        n += 1;
    }
    out
}

/// A name that is being typed on a piece.
pub(super) struct Naming {
    pub mark: u64,
    pub text: String,
    /// Until the field has the keyboard.
    pub fresh: bool,
}

impl App {
    /// Names that would fit a piece and aren't taken.
    pub(super) fn name_ideas(&self, piece: &Piece) -> Vec<String> {
        let all = || self.project.pieces.iter().filter(|p| !p.dowel);
        let others = || all().filter(|p| p.mark != piece.mark);
        let used: Vec<&str> = others().map(|p| p.name.as_str()).collect();
        let mut ideas = Vec::new();
        if used.is_empty() || piece.dowel {
            return ideas;
        }
        let top = others().map(|p| p.hi.z).fold(f64::NEG_INFINITY, f64::max);
        if let Some(whole) = bounds(all())
            && let Some(name) = guess((piece.lo, piece.hi), top, whole)
        {
            ideas.push(unused(name, &used));
        }
        if let Some(color) = (self.project.colored() && piece.filaments().len() < 4).then(|| piece.filament()) {
            let name = self.project.filament_name(color);
            let short = name.split(" (").next().unwrap_or_default();
            ideas.push(unused(&format!("{short} part"), &used));
        }
        ideas.retain(|i| *i != piece.name);
        ideas
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_a_figure_are_told_by_where_they_are() {
        let whole = (DVec3::new(-25.0, -20.0, 0.0), DVec3::new(25.0, 20.0, 150.0));
        let part = |x: [f64; 2], z: [f64; 2], rest: f64| {
            let (lo, hi) = (DVec3::new(x[0], -5.0, z[0]), DVec3::new(x[1], 5.0, z[1]));
            guess((lo, hi), rest, whole)
        };
        assert_eq!(part([-10.0, 10.0], [120.0, 150.0], 124.0), Some("Head"));
        // Hair, with the face below it.
        assert_eq!(part([-10.0, 10.0], [125.0, 150.0], 140.0), None);
        assert_eq!(part([2.0, 14.0], [0.0, 20.0], 150.0), Some("Left foot"));
        assert_eq!(part([-14.0, -2.0], [0.0, 20.0], 150.0), Some("Right foot"));
        assert_eq!(part([-14.0, 14.0], [0.0, 70.0], 150.0), Some("Legs"));
        assert_eq!(part([14.0, 25.0], [60.0, 100.0], 150.0), Some("Left arm"));
        assert_eq!(part([-25.0, -14.0], [60.0, 100.0], 150.0), Some("Right arm"));
        // A badge on the chest, and nearly everything.
        assert_eq!(part([-3.0, 3.0], [90.0, 100.0], 150.0), None);
        assert_eq!(part([-25.0, 25.0], [0.0, 120.0], 150.0), None);
        let flat = (DVec3::ZERO, DVec3::new(100.0, 50.0, 10.0));
        assert_eq!(guess((DVec3::ZERO, DVec3::new(20.0, 50.0, 3.0)), 10.0, flat), None);
        assert_eq!(unused("Head", &["Head", "Head 2"]), "Head 3");
    }
}
