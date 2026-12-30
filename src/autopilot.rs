//! Debug builds only: drives the window from a script, for testing.
//!
//! Set `SEAMCUTTER_SCRIPT` to a text file with one step per line:
//! `move x y`, `down`, `up`, `rclick`, `click x y`, `double x y`,
//! `open file`, `zoom n`, `tap` (show or hide a pretend click), `snap file.ppm` (a frame of a recording), `type text`, `drag x1 y1 x2 y2`, `rdrag x1 y1 x2 y2`, `draw x1 y1 x2 y2 ...`, `scroll n`, `key Z ctrl`, `wait frames`, `idle`,
//! `shot file.ppm`, `export3mf file`, `exportstl folder`, `quit`.
//! `look x y z yaw pitch distance` turns the view to a point.
//! `paint [...]` runs painter steps, written as in a project file.
//! `bare on|top|bottom|off` shows only the model, and `pose n x y z yaw pitch roll` moves
//! and turns the piece with that number, both for recordings.
//! `mem name` prints how much memory is reserved, and the most there was.
//! With `SEAMCUTTER_LIVE` set, the window can be used once the steps are done,
//! and lines added to the file later are run as they come.

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, pos2, vec2};
use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;

/// Whether only the model is shown, for recordings: 1 for all of it, 2 and 3
/// for the top and the bottom of a picture that is taller than the window.
pub static BARE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub struct Autopilot {
    steps: VecDeque<String>,
    at: Pos2,
    wait: usize,
    pressed: bool,
    /// The script and how much of it was read, to go on when lines are added.
    live: Option<(PathBuf, usize)>,
}

pub enum Request {
    Save(PathBuf),
    /// Say what there is.
    Print,
    Quit,
    Open(PathBuf),
    /// Use these colors.
    Filaments(Vec<[u8; 3]>),
    /// Look at a point, with a yaw, a pitch and a distance.
    Look([f32; 6]),
    Export { path: PathBuf, stl: bool },
    /// Show a piece somewhere else: how far, and turned by how much.
    Shift(usize, [f64; 6]),
    /// Paint these, as one touch.
    Paint(Vec<seamcutter::painter::Op>),
}

impl Autopilot {
    pub fn from_env() -> Option<Self> {
        let path = PathBuf::from(std::env::var_os("SEAMCUTTER_SCRIPT")?);
        let script = std::fs::read_to_string(&path).ok()?;
        let live = std::env::var_os("SEAMCUTTER_LIVE").map(|_| (path, script.len()));
        Some(Self { steps: Self::steps(&script), at: Pos2::ZERO, wait: 20, pressed: false, live })
    }

    /// Reads whole lines that were added to the script.
    fn more(&mut self) {
        let Some((path, read)) = &mut self.live else { return };
        let script = std::fs::read_to_string(path).unwrap_or_default();
        let Some(new) = script.get(*read..) else { return };
        if let Some(end) = new.rfind('\n') {
            *read += end + 1;
            self.steps = Self::steps(&new[..end]);
        }
    }

    fn steps(script: &str) -> VecDeque<String> {
        let mut steps = VecDeque::new();
        for line in script.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let w: Vec<&str> = line.split(' ').collect();
            let mut push = |s: String| steps.push_back(s);
            match w[0] {
                "add" => {
                    // A click with Ctrl held down.
                    push(format!("move {} {}", w[1], w[2]));
                    for s in ["ctrl down", "down", "up", "ctrl up"] {
                        push(s.into());
                    }
                }
                "click" | "double" => {
                    push(format!("move {} {}", w[1], w[2]));
                    for _ in 0..if w[0] == "double" { 2 } else { 1 } {
                        push("down".into());
                        push("up".into());
                    }
                }
                "draw" => {
                    let n: Vec<f32> = w[1..].iter().map(|v| v.parse().unwrap()).collect();
                    push(format!("move {} {}", n[0], n[1]));
                    push("down".into());
                    for pair in n.windows(4).step_by(2) {
                        for i in 1..=8 {
                            let t = i as f32 / 8.0;
                            let x = pair[0] + (pair[2] - pair[0]) * t;
                            push(format!("move {x} {}", pair[1] + (pair[3] - pair[1]) * t));
                        }
                    }
                    push("up".into());
                }
                "drag" | "rdrag" | "mdrag" => {
                    let which = w[0].trim_end_matches("drag");
                    let n: Vec<f32> = w[1..].iter().map(|v| v.parse().unwrap()).collect();
                    push(format!("move {} {}", n[0], n[1]));
                    push(format!("{which}down"));
                    for i in 1..=12 {
                        let t = i as f32 / 12.0;
                        push(format!("move {} {}", n[0] + (n[2] - n[0]) * t, n[1] + (n[3] - n[1]) * t));
                    }
                    push(format!("{which}up"));
                }
                _ => push(line.into()),
            }
        }
        steps
    }

    /// Draws the pointer, which recordings of the window don't include.
    pub fn draw_pointer(&self, ctx: &egui::Context) {
        if self.live.is_some() && self.steps.is_empty() {
            return;
        }
        let layer = egui::LayerId::new(egui::Order::Debug, egui::Id::unique("pointer"));
        let painter = ctx.layer_painter(layer);
        if self.pressed {
            let ring = egui::Color32::from_rgba_unmultiplied(255, 190, 90, 90);
            painter.circle_filled(self.at, 15.0, ring);
        }
        let tip = |x: f32, y: f32| self.at + vec2(x, y) * 1.25;
        let stroke = egui::Stroke::new(1.3, egui::Color32::BLACK);
        let head = vec![tip(0.0, 0.0), tip(0.0, 16.0), tip(4.4, 12.4), tip(11.5, 11.5)];
        painter.add(egui::Shape::convex_polygon(head, egui::Color32::WHITE, stroke));
    }

    /// Adds the next step's events. `busy` holds back steps after `idle`.
    pub fn step(&mut self, ctx: &egui::Context, input: &mut egui::RawInput, busy: bool) -> Option<Request> {
        if self.live.is_some() && self.steps.is_empty() && self.wait == 0 {
            self.more();
            if self.steps.is_empty() {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
                return None;
            }
        }
        ctx.request_repaint();
        input.events.retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerGone));
        input.focused = true;
        if self.wait > 0 {
            self.wait -= 1;
            return None;
        }
        let step = self.steps.front()?.clone();
        if step == "idle" && busy {
            return None;
        }
        self.steps.pop_front();
        let w: Vec<&str> = step.split(' ').collect();
        let button = |button, pressed| Event::PointerButton {
            pos: self.at,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        match w[0] {
            "move" => {
                self.at = pos2(w[1].parse().unwrap(), w[2].parse().unwrap());
                input.events.push(Event::PointerMoved(self.at));
            }
            "ctrl" => {
                let held = if w[1] == "down" { Modifiers::COMMAND } else { Modifiers::NONE };
                input.events.push(Event::ModifiersChanged(held));
            }
            "down" => {
                input.events.push(button(PointerButton::Primary, true));
                self.pressed = true;
            }
            "up" => {
                input.events.push(button(PointerButton::Primary, false));
                self.pressed = false;
            }
            // Shows a click without making one.
            "tap" => self.pressed = !self.pressed,
            "zoom" => ctx.set_zoom_factor(w[1].parse().unwrap()),
            "open" => return Some(Request::Open(step[5..].into())),
            "save" => return Some(Request::Save(step[5..].into())),
            "print" => return Some(Request::Print),
            "look" => {
                return Some(Request::Look(std::array::from_fn(|i| w[i + 1].parse().unwrap())));
            }
            "filaments" => {
                let hex = |w: &&str| [0, 2, 4].map(|i| u8::from_str_radix(&w[i..i + 2], 16).unwrap());
                return Some(Request::Filaments(w[1..].iter().map(hex).collect()));
            }
            // Clicks a control by its name.
            "press" | "point" => {
                let now = ctx.cumulative_pass_nr();
                let spot = ctx.data(|d| {
                    d.get_temp::<(egui::Rect, u64)>(egui::Id::unique(("spot", step[6..].to_owned())))
                });
                match spot.filter(|s| s.1 + 3 > now) {
                    Some((rect, _)) => {
                        self.at = rect.center();
                        input.events.push(Event::PointerMoved(self.at));
                        if w[0] == "press" {
                            self.steps.push_front("up".into());
                            self.steps.push_front("down".into());
                        }
                        self.wait = 2;
                    }
                    None => println!("no {step}"),
                }
            }
            // Drags whatever is under the pointer by this much.
            "by" => {
                let (x, y): (f32, f32) = (w[1].parse().unwrap(), w[2].parse().unwrap());
                self.steps.push_front("up".into());
                for i in (1..=10).rev() {
                    let to = self.at + vec2(x, y) * i as f32 / 10.0;
                    self.steps.push_front(format!("move {} {}", to.x, to.y));
                }
                self.steps.push_front("down".into());
            }
            "rdown" => input.events.push(button(PointerButton::Secondary, true)),
            "rup" => input.events.push(button(PointerButton::Secondary, false)),
            "mdown" => input.events.push(button(PointerButton::Middle, true)),
            "mup" => input.events.push(button(PointerButton::Middle, false)),
            "rclick" => {
                input.events.push(button(PointerButton::Secondary, true));
                input.events.push(button(PointerButton::Secondary, false));
            }
            "type" => input.events.push(Event::Text(step[5..].to_owned())),
            "scroll" | "cscroll" => input.events.push(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, w[1].parse().unwrap()),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: if w[0] == "scroll" { Modifiers::NONE } else { Modifiers::COMMAND },
            }),
            "shift" => {
                let m = if w[1] == "on" { Modifiers::SHIFT } else { Modifiers::NONE };
                input.events.push(Event::ModifiersChanged(m));
            }
            "key" => {
                let modifiers = if w.contains(&"ctrl") { Modifiers::COMMAND } else { Modifiers::NONE };
                input.events.push(Event::ModifiersChanged(modifiers));
                let key = egui::Key::from_name(w[1]).unwrap();
                input.events.push(Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                });
            }
            "bare" => {
                let part = ["off", "on", "top", "bottom"].iter().position(|n| *n == w[1]).unwrap();
                BARE.store(part as u8, std::sync::atomic::Ordering::Relaxed);
            },
            "pose" => {
                let n = std::array::from_fn(|i| w[i + 2].parse().unwrap());
                return Some(Request::Shift(w[1].parse().unwrap(), n));
            }
            "mem" => {
                let (now, most) = memory();
                let time = ctx.input(|i| i.time);
                println!("mem {}: {now:.2} GB, most {most:.2} GB, at {time:.1} s", &step[4..]);
            }
            "paint" => {
                return Some(Request::Paint(serde_json::from_str(&step[6..]).unwrap()));
            }
            "wait" => self.wait = w[1].parse().unwrap(),
            "shot" | "snap" => {
                let path = step[5..].to_owned();
                let callback = egui::ScreenshotCallback::new(move |image| {
                    let mut out = format!("P6 {} {} 255\n", image.resolution()[0], image.resolution()[1]).into_bytes();
                    out.extend(image.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]));
                    std::fs::File::create(path).unwrap().write_all(&out).unwrap();
                });
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(callback));
                self.wait = if w[0] == "shot" { 4 } else { 1 };
            }
            "export3mf" => return Some(Request::Export { path: step[10..].into(), stl: false }),
            "exportstl" => return Some(Request::Export { path: step[10..].into(), stl: true }),
            "quit" => return Some(Request::Quit),
            // As the button in the title bar does.
            "close" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            "idle" => {}
            other => panic!("unknown step {other}"),
        }
        None
    }
}

/// Reserved memory now and at its highest, in GB.
fn memory() -> (f64, f64) {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        size: u32,
        faults: u32,
        /// Working set, pools and page file, as `PROCESS_MEMORY_COUNTERS` has them.
        sizes: [usize; 8],
    }
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, out: *mut Counters, size: u32) -> i32;
    }
    let size = size_of::<Counters>() as u32;
    let mut out = Counters { size, ..Default::default() };
    // SAFETY: `out` has the layout and the size that Windows is told.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut out, size) };
    let gb = |bytes: usize| bytes as f64 / (1u64 << 30) as f64;
    (gb(out.sizes[6]), gb(out.sizes[7]))
}
