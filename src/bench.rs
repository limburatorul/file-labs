//! The same steps the WPF app's bench runs, from inside the app. FLR_BENCH=<log file>, FLR_BENCH_DIR=<folder with f100k and small>.
//!   call   the action's own synchronous time     data   when the new rows were set (the pane's own clock)
//!   drawn  the start of the frame after the one that drew them (so it includes painting and the swap)
//!   freeze the longest gap between two frames     ui/all CPU of the UI thread / of the whole process
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::entry::SortKey;
use crate::App;

static T0: OnceLock<Instant> = OnceLock::new();
static ONCE: AtomicBool = AtomicBool::new(false);

/// FLR_TRACE=<file>: one line per start-up milestone, in ms since `main`.
pub fn trace(label: &str) {
    let t0 = *T0.get_or_init(Instant::now);
    if let Ok(file) = std::env::var("FLR_TRACE") {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) { let _ = writeln!(f, "{label}\t{:.1}", t0.elapsed().as_secs_f64() * 1000.0); }
    }
}
pub fn trace_once(label: &str) { if !ONCE.swap(true, Relaxed) { trace(label); } }

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThread() -> isize;
    fn GetCurrentProcess() -> isize;
    fn GetThreadTimes(h: isize, created: *mut u64, exited: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    fn GetProcessTimes(h: isize, created: *mut u64, exited: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
}
fn cpu(thread: bool) -> f64 {
    let (mut c, mut e, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
    unsafe { if thread { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) } else { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) } };
    (k + u) as f64 / 10_000.0
}

enum Action { Nav(String), Sort(SortKey, bool), Scroll(f64), Count }

enum Stage {
    Idle(Instant),                                                   // quiet until then, then the next step
    Run { t0: Instant, call: f64, gen: u64, data: Option<f64>, drawn: Option<f64>, settle: Option<Instant>, ui0: f64, all0: f64 },
    Scroll { t0: Instant, secs: f64, moves: u32, ui0: f64, all0: f64 },
}

pub struct Bench {
    log: std::fs::File,
    steps: Vec<(String, Action)>,
    at: usize,
    stage: Stage,
    last_frame: Option<Instant>,
    max_gap: f64,
}

fn ms(t: Instant) -> f64 { t.elapsed().as_secs_f64() * 1000.0 }

impl Bench {
    pub fn from_env() -> Option<Bench> {
        let file = std::env::var("FLR_BENCH").ok().filter(|f| !f.is_empty())?;
        let dir = std::env::var("FLR_BENCH_DIR").unwrap_or_default();
        let mut log = std::fs::OpenOptions::new().create(true).append(true).open(file).ok()?;
        let _ = writeln!(log, "# File Labs Rust {}  {}  {}", crate::VERSION, chrono::Local::now().format("%H:%M:%S"), std::env::var("FLR_BENCH_NOTE").unwrap_or_default());
        let nav = |name: &str, sub: &str| (name.to_string(), Action::Nav(format!("{dir}\\{sub}")));
        let steps = vec![
            nav("nav 100k cold", "f100k"), ("count".into(), Action::Count), nav("nav small", "small"), nav("nav 100k cached", "f100k"),
            ("sort size 100k".into(), Action::Sort(SortKey::Size, true)), ("sort name 100k".into(), Action::Sort(SortKey::Name, false)),
            ("scroll details 100k".into(), Action::Scroll(3.0)),
        ];
        Some(Bench { log, steps, at: 0, stage: Stage::Idle(Instant::now() + Duration::from_millis(1500)), last_frame: None, max_gap: 0.0 })
    }

    /// Once per frame, at its start: a long gap between two frames is the window not repainting.
    pub fn frame(&mut self, now: Instant) {
        if let Some(last) = self.last_frame { let gap = (now - last).as_secs_f64() * 1000.0; if gap > self.max_gap { self.max_gap = gap; } }
        self.last_frame = Some(now);
    }

    /// At the end of each frame. False when the run is over.
    pub fn tick(&mut self, app: &mut App, ctx: &egui::Context) -> bool {
        ctx.request_repaint(); // frames keep coming, so a freeze shows as a gap
        let p = &mut app.panes[0];
        match &mut self.stage {
            Stage::Idle(until) => {
                if Instant::now() < *until || p.loading || p.sorting { return true; }
                let Some((name, action)) = self.steps.get(self.at) else {
                    let _ = writeln!(self.log, "END");
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return false;
                };
                self.max_gap = 0.0;
                let (ui0, all0, t0, gen) = (cpu(true), cpu(false), Instant::now(), p.generation);
                match action {
                    Action::Count => { let _ = writeln!(self.log, "count\t{}", p.listing.entries.len()); self.at += 1; }
                    Action::Nav(path) => { let path = path.clone(); p.navigate(&path, None, true, &mut app.s, &app.bg); self.stage = Stage::Run { t0, call: ms(t0), gen, data: None, drawn: None, settle: None, ui0, all0 }; }
                    Action::Sort(key, desc) => { let (key, desc) = (*key, *desc); app.set_sort(0, key, desc); self.stage = Stage::Run { t0, call: ms(t0), gen, data: None, drawn: None, settle: None, ui0, all0 }; }
                    Action::Scroll(secs) => { p.scroll_y = 0.0; self.stage = Stage::Scroll { t0, secs: *secs, moves: 0, ui0, all0 }; }
                }
                let _ = name;
            }
            Stage::Run { t0, call, gen, data, drawn, settle, ui0, all0 } => {
                if data.is_none() {
                    // the rows changed and nothing more is on its way; this frame has just drawn them
                    if p.generation != *gen && !p.sorting { *data = Some((p.shown_at - *t0).as_secs_f64() * 1000.0); } else if ms(*t0) > 20_000.0 { *data = Some(-1.0); }
                } else if drawn.is_none() {
                    *drawn = Some((app.frame_start - *t0).as_secs_f64() * 1000.0);
                    *settle = Some(Instant::now() + Duration::from_millis(800));
                } else if settle.is_some_and(|s| Instant::now() >= s) {
                    let _ = writeln!(self.log, "{}\tcall {:.1}\tdata {:.0}\tdrawn {:.0}\tfreeze {:.0}\tui {:.0}\tall {:.0}", self.steps[self.at].0, call, data.unwrap_or(0.0), drawn.unwrap_or(0.0), self.max_gap, cpu(true) - *ui0, cpu(false) - *all0);
                    self.at += 1;
                    self.stage = Stage::Idle(Instant::now() + Duration::from_millis(200));
                }
            }
            Stage::Scroll { t0, secs, moves, ui0, all0 } => {
                // three viewports a second, one move per frame: what a wheel glide or a dragged scroll bar gives
                let t = t0.elapsed().as_secs_f64();
                if t < *secs { p.scroll_y = (p.view_h * 3.0) * t as f32; *moves += 1; }
                else {
                    let ui = cpu(true) - *ui0;
                    let _ = writeln!(self.log, "{}\tmoves {}\tpermove {:.1}\tfreeze {:.0}\tui {:.0}\tall {:.0}", self.steps[self.at].0, moves, ui / (*moves).max(1) as f64, self.max_gap, ui, cpu(false) - *all0);
                    self.at += 1;
                    self.stage = Stage::Idle(Instant::now() + Duration::from_millis(200));
                }
            }
        }
        true
    }
}
