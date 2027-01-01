//! FLR_TEST=<script>: the app drives itself with made-up keys and clicks, fed to egui where the real ones arrive, so the
//! same handlers run; nothing touches the real keyboard, mouse or clipboard. One step per line:
//!   key Ctrl+Shift+T | text hello | wait 500 | shot name | state tag | cmd Zip | nav L path | quit
//!   gap name: the longest time between two frames since the last one (the window not answering)
//!   clickrow L 3 [Ctrl|Shift] | dclickrow L 3 | rclickrow L 3 | clickcol L 3 | band L 12 3 | click x y | rclick x y | mclick x y | move x y | scroll L -300
//! Pictures and the log go to FLR_TEST_OUT.
use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, Event, Key, Modifiers, PointerButton, Pos2};

use crate::pane_ui::Cmd;
use crate::App;

struct Frame { events: Vec<Event>, mods: Modifiers }

pub struct Script {
    lines: VecDeque<String>,
    frames: VecDeque<Frame>,
    wait: Instant,
    out: PathBuf,
    log: std::fs::File,
    shot: Option<String>,
    pub real: bool,    // FLR_TEST_REAL: the input is real (sent from outside); the script only waits and reports
    todo: Vec<String>, // steps that need the whole app: run at the end of the frame
    frame_at: Instant, gap: f64, // the last frame's start, and the longest wait for one, in ms
}

const CMDS: [Cmd; 53] = [Cmd::Open, Cmd::OpenNewTab, Cmd::OpenWith, Cmd::Edit, Cmd::QuickView, Cmd::Cut, Cmd::Copy, Cmd::Paste, Cmd::PasteInto, Cmd::CopyPath, Cmd::CopyName,
    Cmd::Rename, Cmd::Delete, Cmd::DeleteForever, Cmd::NewFolder, Cmd::NewFile, Cmd::CopyOther, Cmd::MoveOther, Cmd::CopyTo, Cmd::MoveTo, Cmd::Group, Cmd::Zip, Cmd::ExtractHere,
    Cmd::ExtractTo, Cmd::Mount, Cmd::Checksum, Cmd::Shortcut, Cmd::RunAdmin, Cmd::Duplicates, Cmd::CompareEditor, Cmd::Terminal, Cmd::ShowInExplorer, Cmd::NativeMenu, Cmd::Properties,
    Cmd::Refresh, Cmd::SelectAll, Cmd::Invert, Cmd::SelectPattern, Cmd::DeselectPattern, Cmd::Pin, Cmd::ToDropBin, Cmd::ComparePanes, Cmd::Undo, Cmd::ToggleHidden, Cmd::GroupDates,
    Cmd::SpaceScan, Cmd::AddShelf, Cmd::AddReel, Cmd::Backup, Cmd::SearchSize, Cmd::SearchDates, Cmd::SearchRegex, Cmd::SearchContent];
// never from a test: they write the clipboard, start other programs or open Windows' own windows
const BARRED: [Cmd; 16] = [Cmd::Cut, Cmd::Copy, Cmd::CopyPath, Cmd::CopyName, Cmd::OpenWith, Cmd::RunAdmin, Cmd::Terminal, Cmd::ShowInExplorer, Cmd::NativeMenu, Cmd::Properties,
    Cmd::SpaceScan, Cmd::AddShelf, Cmd::AddReel, Cmd::Backup, Cmd::Mount, Cmd::Paste];

fn mods_of(parts: &[&str]) -> Modifiers {
    let mut m = Modifiers::NONE;
    for p in parts { match *p { "Ctrl" => { m.ctrl = true; m.command = true; } "Shift" => m.shift = true, "Alt" => m.alt = true, _ => {} } }
    m
}

impl Script {
    pub fn from_env() -> Option<Script> {
        let file = std::env::var("FLR_TEST").ok().filter(|f| !f.is_empty())?;
        let out = PathBuf::from(std::env::var("FLR_TEST_OUT").unwrap_or_else(|_| ".".into()));
        let _ = std::fs::create_dir_all(&out);
        let lines = std::fs::read_to_string(file).ok()?.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
        let log = std::fs::File::create(out.join("log.txt")).ok()?;
        Some(Script { lines, frames: VecDeque::new(), wait: Instant::now() + Duration::from_millis(1200), out, log, shot: None, real: std::env::var("FLR_TEST_REAL").is_ok(), todo: Vec::new(), frame_at: Instant::now(), gap: 0.0 })
    }

    fn click(&mut self, at: Pos2, button: PointerButton, times: usize, mods: Modifiers) {
        self.frames.push_back(Frame { events: vec![Event::PointerMoved(at)], mods });
        for _ in 0..times {
            self.frames.push_back(Frame { events: vec![Event::PointerButton { pos: at, button, pressed: true, modifiers: mods }], mods });
            self.frames.push_back(Frame { events: vec![Event::PointerButton { pos: at, button, pressed: false, modifiers: mods }], mods });
        }
    }

    /// Before each frame: the next made-up input, if it is time for it.
    pub fn feed(&mut self, app: &App, raw: &mut egui::RawInput) {
        self.gap = self.gap.max(self.frame_at.elapsed().as_secs_f64() * 1000.0);
        self.frame_at = Instant::now();
        if !self.real { raw.focused = true; }
        if self.frames.is_empty() && self.shot.is_none() && Instant::now() >= self.wait {
            if let Some(line) = self.lines.pop_front() {
                let w: Vec<&str> = line.split_whitespace().collect();
                let side = |i: usize| if w.get(i) == Some(&"R") { 1 } else { 0 };
                let num = |i: usize| w.get(i).and_then(|x| x.parse::<f32>().ok()).unwrap_or(0.0);
                let row = |i: usize| crate::pane_ui::row_center(&app.panes[side(i)], app.pane_rects[side(i)], &app.s, num(i + 1) as usize);
                self.wait = Instant::now() + Duration::from_millis(150);
                match w[0] {
                    "wait" => self.wait = Instant::now() + Duration::from_millis(num(1) as u64),
                    "key" => {
                        let parts: Vec<&str> = w[1].split('+').collect();
                        let mods = mods_of(&parts);
                        match Key::from_name(parts[parts.len() - 1]) {
                            Some(key) => for pressed in [true, false] { self.frames.push_back(Frame { events: vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods }], mods }); },
                            None => { let _ = writeln!(self.log, "FAIL unknown key {}", w[1]); }
                        }
                    }
                    "text" => self.frames.push_back(Frame { events: vec![Event::Text(line[5..].to_string())], mods: Modifiers::NONE }),
                    "click" => self.click(pos2(num(1), num(2)), PointerButton::Primary, 1, Modifiers::NONE),
                    "rclick" => self.click(pos2(num(1), num(2)), PointerButton::Secondary, 1, Modifiers::NONE),
                    "mclick" => self.click(pos2(num(1), num(2)), PointerButton::Middle, 1, Modifiers::NONE),
                    "move" => self.frames.push_back(Frame { events: vec![Event::PointerMoved(pos2(num(1), num(2)))], mods: Modifiers::NONE }),
                    "drag" => { // drag <x> <y> <dx> <dy>: taken at a place and let go further on
                        let (from, to, none) = (pos2(num(1), num(2)), pos2(num(1) + num(3), num(2) + num(4)), Modifiers::NONE);
                        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: none };
                        for e in [Event::PointerMoved(from), press(from, true), Event::PointerMoved(from.lerp(to, 0.5)), Event::PointerMoved(to), press(to, false)] {
                            self.frames.push_back(Frame { events: vec![e], mods: none });
                        }
                    }
                    "clickrow" => self.click(row(1), PointerButton::Primary, 1, mods_of(&w[3..])),
                    "dclickrow" => self.click(row(1), PointerButton::Primary, 2, Modifiers::NONE),
                    "rclickrow" => self.click(row(1), PointerButton::Secondary, 1, Modifiers::NONE),
                    "clickcol" => self.click(crate::pane_ui::column_center(app.pane_rects[side(1)], &app.s, side(1), num(2) as usize), PointerButton::Primary, 1, Modifiers::NONE),
                    "band" => { // a rectangle dragged from one row's place to another's; the first must be empty space, below the last row.
                        // After the rows: Ctrl and the rest held, "right" for the right button
                        let (from, to) = (row(1), crate::pane_ui::row_center(&app.panes[side(1)], app.pane_rects[side(1)], &app.s, num(3) as usize));
                        let (m, button) = (mods_of(&w[4..]), if w[4..].contains(&"right") { PointerButton::Secondary } else { PointerButton::Primary });
                        self.frames.push_back(Frame { events: vec![Event::PointerMoved(from)], mods: m });
                        self.frames.push_back(Frame { events: vec![Event::PointerButton { pos: from, button, pressed: true, modifiers: m }], mods: m });
                        for k in 1..=8 { self.frames.push_back(Frame { events: vec![Event::PointerMoved(from + (to - from) * (k as f32 / 8.0))], mods: m }); }
                        self.frames.push_back(Frame { events: vec![Event::PointerButton { pos: to, button, pressed: false, modifiers: m }], mods: m });
                    }
                    "zoom" => { // Ctrl+wheel over a pane: zoom <L|R> <factor>, above 1 bigger
                        self.frames.push_back(Frame { events: vec![Event::PointerMoved(app.pane_rects[side(1)].center())], mods: Modifiers::NONE });
                        self.frames.push_back(Frame { events: vec![Event::Zoom(num(2))], mods: Modifiers::NONE });
                    }
                    "scroll" => {
                        let at = app.pane_rects[side(1)].center();
                        self.frames.push_back(Frame { events: vec![Event::PointerMoved(at)], mods: Modifiers::NONE });
                        self.frames.push_back(Frame { events: vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, num(2)), modifiers: Modifiers::NONE }], mods: Modifiers::NONE });
                    }
                    _ => self.todo.push(line.clone()),
                }
            }
        }
        if let Some(f) = self.frames.pop_front() { raw.modifiers = f.mods; raw.events.extend(f.events); }
    }

    /// The picture asked for, once the frame brings it.
    fn shots(&mut self, ctx: &egui::Context) {
        let shots: Vec<std::sync::Arc<egui::ColorImage>> = ctx.input(|i| i.events.iter().filter_map(|e| if let Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }).collect());
        if let (Some(name), Some(img)) = (&self.shot, shots.first()) {
            let r = image::save_buffer(self.out.join(format!("{name}.png")), img.as_raw(), img.width() as u32, img.height() as u32, image::ColorType::Rgba8);
            let _ = writeln!(self.log, "shot {name} {}", if r.is_ok() { "saved" } else { "FAIL" });
            self.shot = None;
        }
    }

    /// At the end of each frame: the steps that need the app, and the picture that was asked for.
    pub fn tick(&mut self, app: &mut App, ctx: &egui::Context) {
        ctx.request_repaint();
        self.shots(ctx);
        for line in std::mem::take(&mut self.todo) {
            let w: Vec<&str> = line.split_whitespace().collect();
            let side = if w.get(1) == Some(&"R") { 1 } else { 0 };
            match w[0] {
                "setpage" => app.d.settings_win.page = w[1].parse().unwrap_or(0),
                "open" => match w[1] { // a window the sidebar's buttons open; close: the one on top, as Esc
                    "help" => app.d.help = true, "settings" => app.d.settings = true, "whatsnew" => app.d.whats_new = true, "transfers" => app.d.transfers = true,
                    "history" => { app.d.history = true; app.d.history_at = ctx.screen_rect().right_top() + egui::vec2(-150.0, 44.0); } "bin" => app.d.open_bin(&app.bg), "dropbin" => app.d.dropbin = true,
                    _ => { app.d.close_top(); }
                },
                "shot" => { self.shot = Some(w[1].to_string()); ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default())); }
                // the update's windows without a network or an installer: fakeupdate <notice|offer|ask|fail|declined>
                "fakeupdate" => {
                    let r = crate::update::Release { version: "9.9.9".into(), url: String::new(), size: 1, sha256: Some("0".into()),
                        notes: "Updates download by themselves now, and File Labs' questions wear its own theme.".into() };
                    let file = self.out.join("FileLabs-9.9.9-setup.exe"); // not one byte long: pressing Install would delete it, never run it
                    let _ = std::fs::write(&file, b"not an installer");
                    if w[1] != "offer" && w[1] != "declined" { app.updates.forget(); }
                    let next = match w[1] {
                        "ask" => app.updates.found(r.clone(), true, false),
                        "declined" => { app.setup_ended(Ok(())); crate::update::Next::Nothing } // the permission question answered No
                        "fail" => crate::update::Next::Failed(r.clone(), "The download is incomplete.".into()),
                        "offer" => app.updates.found(r.clone(), true, true),
                        _ => { app.updates.found(r.clone(), false, true); app.updates.downloaded(r.clone(), Ok(file)) }
                    };
                    app.update_next(next);
                }
                "minimize" => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                "editor" => if let Some(e) = &mut app.d.editor { e.test(w[1], line.splitn(3, ' ').nth(2).unwrap_or("")); },
                "dupesall" => app.d.dupes_all(),
                // rows for the Recycle Bin window without touching the real bin: only their selection is tested
                "binfake" => app.d.bin_loaded((0..w[1].parse().unwrap_or(10)).map(|i| shell::BinItem { id: format!("fake-{i}"), name: format!("test-{i:02}.txt"),
                    original: std::path::PathBuf::from(format!(r"C:\test\test-{i:02}.txt")), deleted: std::time::SystemTime::now(), size: 1000 + i as u64, is_dir: false }).collect()),
                "gap" => { let _ = writeln!(self.log, "gap {} {:.0}", w.get(1).unwrap_or(&""), self.gap); self.gap = 0.0; }
                "quit" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                "droptarget" => { // where a drop on row <n> would go: on its name, or in the strip right of the columns
                    let p = &app.panes[side];
                    let (r, _) = p.list_geo;
                    let y = crate::pane_ui::row_center(p, app.pane_rects[side], &app.s, w[2].parse().unwrap_or(0)).y;
                    let x = if w.get(3) == Some(&"strip") { r.right() - w.get(4).and_then(|d| d.parse().ok()).unwrap_or(15.0) } else { r.left() + 40.0 };
                    let _ = writeln!(self.log, "droptarget {} x={x:.0} of {:.0}..{:.0}: {}", w.get(3).unwrap_or(&"name"), r.left(), r.right(), crate::pane_ui::drop_folder(p, &app.s, egui::pos2(x, y)).unwrap_or_else(|| format!("open folder {}", p.dir())));
                }
                "hold" => { // waits for the file <out>\go-<name>, made from outside once the real input is done
                    let go = self.out.join(format!("go-{}", w[1]));
                    let _ = std::fs::write(self.out.join(format!("at-{}", w[1])), ""); // here: a capture from outside may start
                    if go.exists() { let _ = std::fs::remove_file(go); } else { self.lines.push_front(line.clone()); self.wait = Instant::now() + Duration::from_millis(60); }
                }
                "where" => { // screen pixels of a pane's rows and edges, for clicks sent from outside
                    let (origin, ppp) = ctx.input(|i| (i.viewport().inner_rect.map(|r| r.min).unwrap_or_default(), i.pixels_per_point));
                    let px = |p: Pos2| format!("{:.0},{:.0}", (origin.x + p.x) * ppp, (origin.y + p.y) * ppp);
                    let r = app.pane_rects[side];
                    let rows: Vec<String> = (0..14).map(|n| px(crate::pane_ui::row_center(&app.panes[side], r, &app.s, n))).collect();
                    let _ = writeln!(self.log, "where {} rows {} | pane {} {} | col3 {} | win {} {} | ppp {}", w[1], rows.join(" "), px(r.min), px(r.max), px(crate::pane_ui::column_center(r, &app.s, side, 3)), px(pos2(0.0, 0.0)), px(ctx.screen_rect().max), ppp);
                }
                "nav" => { let path = line.splitn(3, ' ').nth(2).unwrap_or("").to_string(); app.active = side; app.panes[side].navigate(&path, None, true, &mut app.s, &app.bg); }
                "cmd" => match CMDS.iter().find(|c| format!("{c:?}") == w[1]) {
                    Some(c) if !BARRED.contains(c) => { let side = app.active; app.cmd(side, *c, ctx); }
                    _ => { let _ = writeln!(self.log, "FAIL cmd {} is unknown or not allowed in a test", w[1]); }
                },
                "sizes" => { // Settings → Measure folder sizes: sizes <0 everywhere|1 local|2 off>
                    let b = (app.s.show_hidden, app.s.dots_hidden, app.s.shortcuts_with_folders, app.s.text_scale, app.s.folder_sizes);
                    app.s.folder_sizes = w[1].parse().unwrap_or(0);
                    crate::dialogs::settings_changed(app, ctx, false, b);
                }
                "sized" => { let _ = writeln!(self.log, "sized {}", app.panes[0].listing.entries.iter().filter(|e| e.is_dir && e.size() >= 0).count()); }
                "state" => {
                    let _ = writeln!(self.log, "== {} | active {} | status: {} | undo {} | jobs {} | dropbin {} | windows: {}", w.get(1).unwrap_or(&""), app.active, app.status, app.undo.len(),
                        app.engine.jobs().iter().map(|j| format!("{:?}", j.snapshot().phase)).collect::<Vec<_>>().join(","), app.dropbin.len(), app.d.describe());
                    for p in &app.panes {
                        let rows: Vec<String> = p.rows().iter().take(12).map(|&i| { let e = p.entry(i); format!("{}{}{}", e.name, if e.is_dir { format!(" [{}]", e.size()) } else { String::new() }, if p.sel[i as usize] { "*" } else { "" }) }).collect();
                        let _ = writeln!(self.log, "   {} {} | tabs {} | rows {} of {} | sel {} | cursor {} | filter '{}' | {:?} {:?}{} | search {} | rename {} | {}", if p.side == 0 { "L" } else { "R" }, p.dir(), p.tabs.len(),
                            p.rows().len(), p.listing.entries.len(), p.sel_count, p.cursor, p.filter, p.view, p.sort.key, if p.sort.desc { " desc" } else { "" }, p.search.is_some(), p.rename.as_ref().map(|r| r.text.clone()).unwrap_or_default(), rows.join(", "));
                    }
                }
                other => { let _ = writeln!(self.log, "FAIL unknown step {other}"); }
            }
        }
    }
}
