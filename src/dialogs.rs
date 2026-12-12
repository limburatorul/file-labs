//! The app's windows, as floating panels inside the main window: prompts, Transfers, Settings, Help, multi-rename,
//! duplicates, checksum, the Recycle Bin, the Drop bin, the editor.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, RichText};

use crate::entry::*;
use crate::pane::{Bg, Msg};
use crate::settings::Group;
use crate::theme;
use crate::App;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ask { NewList, NewFile, SelectPattern(bool), Group, CopyTo(bool), ExtractTo }
pub enum Confirmed { Delete(Vec<PathBuf>), FromArchive { zip: String, inner: String, names: Vec<String> }, EmptyBin, BinDelete(Vec<String>), Reset(Vec<Group>) }

struct Prompt { ask: Ask, title: String, label: String, text: String, focus: bool, extra: usize }
struct MultiRename { dir: String, items: Vec<tools::rename::Item>, pattern: String, ext: String, find: String, replace: String, start: u32, step: u32, digits: u32 }
struct Dupes { progress: Arc<tools::dupes::Progress>, groups: Option<Vec<Vec<tools::dupes::DupFile>>>, checked: HashSet<PathBuf> }
struct Checksum { path: String, result: Option<Result<String, String>>, expect: String, cancel: Arc<AtomicBool>, percent: Arc<AtomicU64> }
struct Editor { path: String, text: String, saved: String, other: Option<(String, String)>, note: String }
struct Bin { items: Option<Vec<shell::BinItem>>, checked: HashSet<String> }

#[derive(Default)]
pub struct Dialogs {
    pub settings_win: SettingsWin,
    pub settings: bool, pub help: bool, pub whats_new: bool, pub history: bool, pub transfers: bool, pub dropbin: bool,
    prompt: Option<Prompt>, confirm: Option<(String, Confirmed)>, rename: Option<MultiRename>, dupes: Option<Dupes>,
    checksum: Option<Checksum>, editor: Option<Editor>, bin: Option<Bin>, types: Vec<tools::newfile::NewType>,
}

fn read_text(path: &str) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > 4 << 20 { return Err("Bigger than 4 MB: open it in another editor".into()); }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.contains(&0) { return Err("Not a text file".into()); }
    String::from_utf8(bytes).map_err(|_| "Not UTF-8 text".to_string())
}

impl Dialogs {
    pub fn ask(&mut self, ask: Ask, title: &str, label: &str, initial: &str) {
        if ask == Ask::NewFile && self.types.is_empty() { self.types = tools::newfile::types(); }
        self.prompt = Some(Prompt { ask, title: title.into(), label: label.into(), text: initial.into(), focus: true, extra: 0 });
    }
    pub fn confirm(&mut self, text: String, what: Confirmed) { self.confirm = Some((text, what)); }
    pub fn open_multi_rename(&mut self, dir: &str, items: Vec<tools::rename::Item>) {
        self.rename = Some(MultiRename { dir: dir.into(), items, pattern: "[N]".into(), ext: "[E]".into(), find: String::new(), replace: String::new(), start: 1, step: 1, digits: 0 });
    }
    pub fn open_dupes(&mut self, roots: Vec<PathBuf>, hidden: bool, bg: &Bg) {
        let progress = Arc::new(tools::dupes::Progress::default());
        self.dupes = Some(Dupes { progress: progress.clone(), groups: None, checked: HashSet::new() });
        let bg = bg.clone();
        std::thread::spawn(move || {
            shell::com_init_sta();
            bg.send(Msg::Dupes(tools::dupes::find_duplicates(&roots, true, hidden, &progress, &|p| shell::shortcut_target(p).map(|(t, _)| t))));
        });
    }
    pub fn dupes_done(&mut self, groups: Vec<Vec<tools::dupes::DupFile>>) { if let Some(d) = &mut self.dupes { d.groups = Some(groups); } }
    pub fn open_checksum(&mut self, path: &str, bg: &Bg) {
        let (cancel, percent) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
        self.checksum = Some(Checksum { path: path.into(), result: None, expect: String::new(), cancel: cancel.clone(), percent: percent.clone() });
        let (bg, path) = (bg.clone(), path.to_string());
        std::thread::spawn(move || {
            let ctx = bg.ctx.clone();
            let r = tools::checksum::sha256(Path::new(&path), &|done, total| { percent.store(if total == 0 { 100 } else { done * 100 / total }, Relaxed); ctx.request_repaint(); }, &cancel);
            if let Some(result) = match r { Ok(Some(hex)) => Some(Ok(hex)), Ok(None) => None, Err(e) => Some(Err(e.to_string())) } { bg.send(Msg::Hash { path, result }); }
        });
    }
    pub fn hash_done(&mut self, path: String, result: Result<String, String>) { if let Some(c) = &mut self.checksum { if c.path == path { c.result = Some(result); } } }
    /// The editor on one file, or on two side by side (their differing lines marked).
    pub fn open_editor(&mut self, path: &str, other: Option<&str>) {
        let (text, mut note) = match read_text(path) { Ok(t) => (t, String::new()), Err(e) => (String::new(), e) };
        let other = other.map(|o| (o.to_string(), read_text(o).unwrap_or_else(|e| { note = e; String::new() })));
        self.editor = Some(Editor { path: path.into(), saved: text.clone(), text, other, note });
    }
    pub fn open_bin(&mut self, bg: &Bg) {
        self.bin = Some(Bin { items: None, checked: HashSet::new() });
        let bg = bg.clone();
        std::thread::spawn(move || bg.send(Msg::Bin(shell::bin_list())));
    }
    pub fn bin_loaded(&mut self, items: Vec<shell::BinItem>) { if let Some(b) = &mut self.bin { b.checked.retain(|id| items.iter().any(|i| &i.id == id)); b.items = Some(items); } }

    /// The windows that are open, in words (for the self-test's log).
    pub fn describe(&self) -> String {
        let mut open: Vec<String> = [("settings", self.settings), ("help", self.help), ("whatsnew", self.whats_new), ("history", self.history), ("transfers", self.transfers), ("dropbin", self.dropbin)]
            .iter().filter(|x| x.1).map(|x| x.0.to_string()).collect();
        if let Some(p) = &self.prompt { open.push(format!("prompt[{}: {}]", p.title, p.text)); }
        if let Some((text, _)) = &self.confirm { open.push(format!("confirm[{text}]")); }
        if let Some(r) = &self.rename { open.push(format!("multirename[{}]", r.items.len())); }
        if let Some(d) = &self.dupes { open.push(format!("dupes[{}]", d.groups.as_ref().map(|g| format!("{} groups", g.len())).unwrap_or("scanning".into()))); }
        if let Some(c) = &self.checksum { open.push(format!("checksum[{:?}]", c.result)); }
        if let Some(e) = &self.editor { open.push(format!("editor[{} {} chars {}]", name_of(&e.path), e.text.len(), e.note)); }
        if let Some(b) = &self.bin { open.push(format!("bin[{:?}]", b.items.as_ref().map(|i| i.len()))); }
        open.join(" ")
    }

    /// A window that owns the keyboard is open: the file list takes no keys.
    pub fn modal(&self) -> bool { self.prompt.is_some() || self.confirm.is_some() || self.rename.is_some() || self.editor.is_some() }

    /// Esc: closes the window on top; false when there was none.
    pub fn close_top(&mut self) -> bool {
        if self.prompt.take().is_some() || self.confirm.take().is_some() || self.rename.take().is_some() { return true; }
        if let Some(c) = self.checksum.take() { c.cancel.store(true, Relaxed); return true; }
        if let Some(d) = self.dupes.take() { d.progress.stop.store(true, Relaxed); return true; }
        if self.editor.as_ref().is_some_and(|e| e.text == e.saved) { self.editor = None; return true; }
        for flag in [&mut self.history, &mut self.dropbin, &mut self.whats_new, &mut self.help, &mut self.settings, &mut self.transfers] { if *flag { *flag = false; return true; } }
        self.bin.take().is_some()
    }
}

fn window<'a>(title: &'a str) -> egui::Window<'a> { egui::Window::new(title).collapsible(false).pivot(Align2::CENTER_CENTER).default_pos(egui::pos2(700.0, 420.0)) }
fn dim(text: impl Into<String>, th: &theme::Theme) -> RichText { RichText::new(text).color(th.dim).font(theme::ui_font(11.5)) }
fn eta(secs: f64) -> String { if secs < 90.0 { format!("{secs:.0} s left") } else if secs < 5400.0 { format!("{:.0} min left", secs / 60.0) } else { format!("{:.1} h left", secs / 3600.0) } }

pub fn draw(app: &mut App, ctx: &egui::Context) {
    let mut d = std::mem::take(&mut app.d);
    let th = app.th.clone();
    let side = app.active;

    // ---- a question with one line of text ----
    let mut accept = None;
    if let Some(p) = &mut d.prompt {
        let mut open = true;
        window(&p.title).id(egui::Id::new("prompt")).open(&mut open).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, -60.0]).show(ctx, |ui| {
            ui.label(dim(p.label.clone(), &th));
            let id = egui::Id::new("prompt-text");
            let out = egui::TextEdit::singleline(&mut p.text).id(id).desired_width(380.0).show(ui);
            let resp = out.response;
            if p.focus { // typing replaces what is offered
                p.focus = false;
                resp.request_focus();
                let mut state = out.state.clone();
                state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(p.text.chars().count()))));
                state.store(ui.ctx(), id);
            }
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if p.ask == Ask::NewFile {
                egui::ComboBox::from_id_salt("newtype").selected_text(d.types.get(p.extra).map(|t| format!("{} ({})", t.label, t.ext)).unwrap_or_default()).width(380.0).show_ui(ui, |ui| {
                    for (i, t) in d.types.iter().enumerate() { ui.selectable_value(&mut p.extra, i, format!("{} ({})", t.label, t.ext)); }
                });
            }
            if let Ask::CopyTo(_) = p.ask {
                for dest in app.s.destinations.iter().chain(app.s.pins().iter()).take(10) { if ui.link(dest).clicked() { p.text = dest.clone(); } }
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| { if ui.button("OK").clicked() || enter { accept = Some((p.ask, p.text.clone(), p.extra)); } if ui.button("Cancel").clicked() { accept = Some((p.ask, String::new(), 0)); } });
        });
        if !open { d.prompt = None; }
    }
    if let Some((ask, text, extra)) = accept { d.prompt = None; app.answered(ask, text, extra); }

    // ---- a yes or no ----
    let mut yes = None;
    if let Some((text, what)) = d.confirm.as_ref().filter(|(_, w)| !(d.settings && matches!(w, Confirmed::Reset(_)))) { // a Reset asks over Settings
        let (title, fill) = if matches!(what, Confirmed::Reset(_)) { ("Reset", th.accent) } else { ("Delete", theme::hex("#C42B1C")) };
        window(title).id(egui::Id::new("confirm")).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, -60.0]).show(ctx, |ui| {
            ui.label(text);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new(title).color(Color32::WHITE)).fill(fill)).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) { yes = Some(true); }
                if ui.button("Cancel").clicked() { yes = Some(false); }
            });
        });
    }
    if let Some(yes) = yes { if let (Some((_, what)), true) = (d.confirm.take(), yes) { app.confirmed(what); } }

    // ---- Transfers ----
    if d.transfers {
        let mut open = true;
        window("Transfers").open(&mut open).default_width(520.0).show(ctx, |ui| {
            let jobs = app.engine.jobs();
            if jobs.is_empty() { ui.label(dim("Nothing is being copied or moved", &th)); }
            egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| for job in jobs.iter().rev() { job_ui(ui, job, &th, false); ui.separator(); });
            ui.horizontal(|ui| {
                if ui.button("Clear finished").clicked() { app.engine.remove_finished(); }
                ui.checkbox(&mut app.s.verify, "Verify after copying");
            });
        });
        d.transfers = open;
    }

    // ---- the Drop bin: files collected from several folders, then dropped in one place ----
    if d.dropbin {
        let mut open = true;
        window("Drop bin").open(&mut open).default_width(420.0).show(ctx, |ui| {
            if app.dropbin.is_empty() { ui.label(dim("Ctrl+B adds the selected files. Collect from several folders, then copy or move them all here.", &th)); }
            let mut remove = None;
            let h = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical().max_height(300.0).show_rows(ui, h, app.dropbin.len(), |ui, range| for i in range { // only the rows in view
                let path = &app.dropbin[i];
                ui.horizontal(|ui| { if ui.small_button("×").clicked() { remove = Some(i); } ui.label(name_of(path)).on_hover_text(path); });
            });
            if let Some(i) = remove { app.dropbin.remove(i); }
            let dest = app.panes[side].dir().to_string();
            ui.horizontal(|ui| {
                let files = || app.dropbin.iter().map(PathBuf::from).collect::<Vec<_>>();
                let mut go = None;
                if ui.add_enabled(!app.dropbin.is_empty(), egui::Button::new("Copy here")).clicked() { go = Some(ferry::Kind::Copy); }
                if ui.add_enabled(!app.dropbin.is_empty(), egui::Button::new("Move here")).clicked() { go = Some(ferry::Kind::Move); }
                if let Some(kind) = go { let f = files(); app.submit(kind, f, dest.clone()); app.dropbin.clear(); }
                if ui.button("Clear").clicked() { app.dropbin.clear(); }
            });
        });
        d.dropbin = open;
    }

    // ---- History: where you have been, and the tabs you closed ----
    if d.history {
        let mut open = true;
        let mut go = None;
        window("History").open(&mut open).default_width(420.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                ui.label(dim("Recent folders", &th));
                for r in &app.s.recent { if ui.link(r).clicked() { go = Some((r.clone(), false)); } }
                if !app.s.closed_tabs.is_empty() { ui.add_space(6.0); ui.label(dim("Closed tabs (Ctrl+Shift+T)", &th)); }
                for r in &app.s.closed_tabs { if ui.link(r).clicked() { go = Some((r.clone(), true)); } }
            });
        });
        if let Some((path, tab)) = go { if tab { app.panes[side].new_tab(&path, true, &mut app.s, &app.bg); } else { app.panes[side].navigate(&path, None, true, &mut app.s, &app.bg); } open = false; }
        d.history = open;
    }

    if d.settings { settings(app, &mut d, ctx); }

    // ---- Help and What's new ----
    if d.help {
        window("Help").open(&mut d.help).default_width(520.0).show(ctx, |ui| egui::ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
            for (title, lines) in HELP {
                ui.label(RichText::new(*title).font(theme::semibold(12.5)));
                for (key, what) in *lines { ui.horizontal(|ui| { ui.add_sized([130.0, 16.0], egui::Label::new(RichText::new(*key).color(th.fg).font(theme::semibold(11.5)))); ui.label(dim(*what, &th)); }); }
                ui.add_space(8.0);
            }
        }));
    }
    if d.whats_new {
        window("What's new").open(&mut d.whats_new).default_width(420.0).show(ctx, |ui| {
            ui.label(RichText::new(format!("File Labs, Rust build {}", crate::VERSION)).font(theme::semibold(13.0)));
            ui.label("The same file manager, written again in Rust to see how fast it can be: two panes, tabs, the Ferry copy engine, search, archives, duplicates, multi-rename, Quick View.");
            ui.label(dim("A comparison build. It does not replace File Labs and does not update itself.", &th));
        });
    }

    // ---- Multi-rename ----
    let mut apply = None;
    if let Some(r) = &mut d.rename {
        let mut open = true;
        window("Rename several").id(egui::Id::new("multirename")).open(&mut open).default_width(560.0).show(ctx, |ui| {
            egui::Grid::new("mr").num_columns(4).show(ui, |ui| {
                ui.label("Name"); ui.add(egui::TextEdit::singleline(&mut r.pattern).desired_width(160.0)); ui.label("Extension"); ui.add(egui::TextEdit::singleline(&mut r.ext).desired_width(100.0)); ui.end_row();
                ui.label("Find"); ui.add(egui::TextEdit::singleline(&mut r.find).desired_width(160.0)); ui.label("Replace"); ui.add(egui::TextEdit::singleline(&mut r.replace).desired_width(100.0)); ui.end_row();
                ui.label("Counter from"); ui.add(egui::DragValue::new(&mut r.start)); ui.label("step / digits");
                ui.horizontal(|ui| { ui.add(egui::DragValue::new(&mut r.step).range(1..=1000)); ui.add(egui::DragValue::new(&mut r.digits).range(0..=9)); }); ui.end_row();
            });
            ui.label(dim("[N] the name, [C] the counter, [E] the extension", &th));
            let plan = tools::rename::plan(Path::new(&r.dir), &r.items, &r.pattern, &r.ext, &r.find, &r.replace, r.start, r.step, r.digits);
            let bad = plan.iter().any(|p| p.problem.is_some());
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| egui::Grid::new("mrp").num_columns(2).striped(true).show(ui, |ui| for (item, p) in r.items.iter().zip(&plan) {
                ui.label(dim(item.name.clone(), &th));
                match &p.problem { Some(why) => ui.colored_label(theme::hex("#F87171"), format!("{}  ({why})", p.new_name)), None => ui.label(&p.new_name) };
                ui.end_row();
            }));
            ui.horizontal(|ui| {
                if ui.add_enabled(!bad, egui::Button::new("Rename")).clicked() { apply = Some((r.dir.clone(), r.items.iter().zip(&plan).map(|(i, p)| (i.name.clone(), p.new_name.clone())).collect::<Vec<_>>())); }
                if ui.button("Cancel").clicked() { apply = Some((String::new(), Vec::new())); }
            });
        });
        if !open { d.rename = None; }
    }
    if let Some((dir, pairs)) = apply { d.rename = None; if !pairs.is_empty() { app.rename_many(&dir, pairs); } }

    // ---- Duplicates ----
    let mut delete = None;
    if let Some(du) = &mut d.dupes {
        let mut open = true;
        window("Duplicates").open(&mut open).default_width(620.0).show(ctx, |ui| match &du.groups {
            None => {
                let p = &du.progress;
                ui.label(format!("{} files seen, {} of {} compared", p.files_seen.load(Relaxed), fmt_size(p.bytes_hashed.load(Relaxed) as i64), fmt_size(p.bytes_total.load(Relaxed) as i64)));
                ui.spinner();
                if ui.button("Stop").clicked() { p.stop.store(true, Relaxed); }
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
            Some(groups) => {
                let waste: u64 = groups.iter().map(|g| g[0].size * (g.len() as u64 - 1)).sum();
                ui.label(if groups.is_empty() { "No duplicates here".to_string() } else { format!("{} groups, {} could be freed", groups.len(), fmt_size(waste as i64)) });
                egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| for g in groups.iter().take(500) {
                    ui.label(dim(format!("{}  ×{}", fmt_size(g[0].size as i64), g.len()), &th));
                    for f in g {
                        let mut on = du.checked.contains(&f.path);
                        if ui.checkbox(&mut on, f.path.to_string_lossy()).changed() { if on { du.checked.insert(f.path.clone()); } else { du.checked.remove(&f.path); } }
                    }
                    ui.add_space(4.0);
                });
                ui.horizontal(|ui| {
                    if ui.button("Select all but one of each").clicked() { for g in groups { for i in tools::dupes::extra_copies(g) { du.checked.insert(g[i].path.clone()); } } }
                    if ui.button("Select none").clicked() { du.checked.clear(); }
                    if ui.add_enabled(!du.checked.is_empty(), egui::Button::new(format!("Delete {} selected", du.checked.len()))).clicked() { delete = Some(du.checked.iter().cloned().collect::<Vec<_>>()); }
                });
            }
        });
        if !open { du.progress.stop.store(true, Relaxed); d.dupes = None; }
    }
    if let Some(paths) = delete {
        d.dupes = None;
        if shell::recycle_bin_enabled(Path::new(&crate::pane::drive_root(&paths[0].to_string_lossy()))) {
            app.undo.push(crate::ops::Undo::Recycled(paths.clone()));
            let bg = app.bg.clone();
            std::thread::spawn(move || { shell::com_init_sta(); bg.send(Msg::Status(match shell::recycle(&paths) { Ok(()) => format!("{} duplicates moved to the Recycle Bin", paths.len()), Err(e) => e })); bg.send(Msg::RefreshAll); });
        } else { d.confirm(format!("Delete {} duplicates permanently? This can't be undone.", paths.len()), Confirmed::Delete(paths)); }
    }

    // ---- Checksum ----
    if let Some(c) = &mut d.checksum {
        let mut open = true;
        window("Checksum (SHA-256)").open(&mut open).default_width(560.0).show(ctx, |ui| {
            ui.label(dim(c.path.clone(), &th));
            match &c.result {
                None => { ui.add(egui::ProgressBar::new(c.percent.load(Relaxed) as f32 / 100.0).show_percentage()); }
                Some(Err(e)) => { ui.colored_label(theme::hex("#F87171"), e); }
                Some(Ok(hex)) => {
                    ui.add(egui::TextEdit::singleline(&mut hex.clone()).font(egui::TextStyle::Monospace).desired_width(540.0));
                    ui.horizontal(|ui| { if ui.button("Copy").clicked() { shell::clipboard_set_text(hex); } ui.label("Compare with"); ui.add(egui::TextEdit::singleline(&mut c.expect).desired_width(300.0)); });
                    let want = c.expect.trim();
                    if !want.is_empty() { if want.eq_ignore_ascii_case(hex) { ui.colored_label(theme::hex("#4ADE80"), "The same"); } else { ui.colored_label(theme::hex("#F87171"), "Different"); } }
                }
            }
        });
        if !open { c.cancel.store(true, Relaxed); d.checksum = None; }
    }

    // ---- the editor ----
    if let Some(e) = &mut d.editor {
        let mut open = true;
        let changed = e.text != e.saved;
        let title = format!("{}{}", name_of(&e.path), if changed { " •" } else { "" });
        window(&title).id(egui::Id::new("editor")).open(&mut open).default_size([860.0, 600.0]).resizable(true).show(ctx, |ui| {
            if !e.note.is_empty() { ui.colored_label(theme::hex("#F87171"), &e.note); }
            let save = ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::S));
            if e.other.is_none() {
                ui.horizontal(|ui| {
                    if (ui.add_enabled(changed, egui::Button::new("Save (Ctrl+S)")).clicked() || save && changed) && e.note.is_empty() {
                        match std::fs::write(&e.path, &e.text) { Ok(()) => e.saved = e.text.clone(), Err(err) => e.note = format!("Can't save: {err}") }
                    }
                    ui.label(dim(format!("{} lines", e.text.lines().count()), &th));
                });
                egui::ScrollArea::both().show(ui, |ui| ui.add(egui::TextEdit::multiline(&mut e.text).code_editor().desired_width(f32::INFINITY).desired_rows(32)));
            } else if let Some((other_path, other)) = &e.other {
                // ponytail: lines are compared by position, not aligned; a real diff when someone compares files that shift
                let (a, b): (Vec<&str>, Vec<&str>) = (e.text.lines().collect(), other.lines().collect());
                let differ = (0..a.len().max(b.len())).filter(|&i| a.get(i) != b.get(i)).count();
                ui.label(dim(format!("{}  ↔  {}   ·   {} lines differ", name_of(&e.path), name_of(other_path), differ), &th));
                egui::ScrollArea::both().show(ui, |ui| egui::Grid::new("cmp").num_columns(3).striped(true).show(ui, |ui| for i in 0..a.len().max(b.len()).min(20_000) {
                    let (l, r) = (a.get(i).copied().unwrap_or(""), b.get(i).copied().unwrap_or(""));
                    let color = if l == r { th.dim } else { theme::hex("#FBBF24") };
                    ui.label(dim(format!("{}", i + 1), &th));
                    ui.label(RichText::new(l).color(color).monospace());
                    ui.label(RichText::new(r).color(color).monospace());
                    ui.end_row();
                }));
            }
        });
        if !open { d.editor = None; }
    }

    // ---- the Recycle Bin ----
    let mut bin_act = None;
    if let Some(b) = &mut d.bin {
        let mut open = true;
        window("Recycle Bin").open(&mut open).default_width(640.0).show(ctx, |ui| match &b.items {
            None => { ui.spinner(); }
            Some(items) => {
                ui.label(dim(if items.is_empty() { "The Recycle Bin is empty".to_string() } else { format!("{} items, {}", items.len(), fmt_size(items.iter().map(|i| i.size as i64).sum())) }, &th));
                egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| egui::Grid::new("bin").num_columns(4).striped(true).show(ui, |ui| for it in items.iter().take(2000) {
                    let mut on = b.checked.contains(&it.id);
                    if ui.checkbox(&mut on, &it.name).on_hover_text(it.original.to_string_lossy()).changed() { if on { b.checked.insert(it.id.clone()); } else { b.checked.remove(&it.id); } }
                    ui.label(dim(it.original.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(), &th));
                    ui.label(dim(date_text(filetime_of(it.deleted)), &th));
                    ui.label(dim(fmt_size(it.size as i64), &th));
                    ui.end_row();
                }));
                ui.horizontal(|ui| {
                    let ids: Vec<String> = b.checked.iter().cloned().collect();
                    if ui.add_enabled(!ids.is_empty(), egui::Button::new("Restore")).clicked() { bin_act = Some((0, ids.clone())); }
                    if ui.add_enabled(!ids.is_empty(), egui::Button::new("Delete")).clicked() { bin_act = Some((1, ids)); }
                    if ui.add_enabled(!items.is_empty(), egui::Button::new("Empty the Recycle Bin")).clicked() { bin_act = Some((2, Vec::new())); }
                });
            }
        });
        if !open { d.bin = None; }
    }
    match bin_act {
        Some((0, ids)) => { let bg = app.bg.clone(); std::thread::spawn(move || { bg.send(Msg::Status(match shell::bin_restore(&ids) { Ok(()) => format!("{} restored", ids.len()), Err(e) => e })); bg.send(Msg::Bin(shell::bin_list())); bg.send(Msg::RefreshAll); }); }
        Some((1, ids)) => d.confirm(format!("Delete {} items from the Recycle Bin? This can't be undone.", ids.len()), Confirmed::BinDelete(ids)),
        Some(_) => d.confirm("Empty the Recycle Bin? This can't be undone.".into(), Confirmed::EmptyBin),
        None => {}
    }

    app.d = d;
}

const HELP: &[(&str, &[(&str, &str)])] = &[
    ("Panes and tabs", &[("Tab", "the other pane"), ("Ctrl+T / Ctrl+W", "new tab / close tab"), ("Ctrl+Shift+T", "reopen the closed tab"), ("Ctrl+Tab", "next tab"), ("Ctrl+P", "one or two panes"), ("Ctrl+U", "swap the panes"), ("Alt+P", "preview pane"), ("Right-click a tab", "pin it, close the others")]),
    ("Moving around", &[("Enter / F3", "open"), ("Backspace", "up a folder"), ("Alt+Left / Right", "back / forward"), ("Ctrl+L", "type a path"), ("Ctrl+D", "pin this folder to Quick access"), ("Middle-click", "open a folder in a new tab")]),
    ("Files", &[("F2", "rename; several at once with a pattern"), ("F7 / Ctrl+N", "new folder / new file"), ("Del / Shift+Del", "Recycle Bin / delete for good"), ("Ctrl+C / X / V", "copy, cut, paste"), ("Ctrl+Shift+C", "copy the path"), ("Ctrl+Z", "undo a copy, move, rename, delete or new item"), ("F4", "edit"), ("Alt+Enter", "properties")]),
    ("Copy, move, the Drop bin", &[("Ctrl+F5 / F6", "copy / move to the other pane"), ("Drag", "to the other pane, Explorer or any app"), ("Ctrl+B", "add to the Drop bin"), ("Transfers", "progress, pause, conflicts, verify")]),
    ("Selecting", &[("Ctrl+A", "all"), ("Num +  /  Num −", "select / deselect by pattern"), ("Num *", "invert"), ("Shift+F2", "compare the two panes"), ("Drag on empty space", "a rectangle that selects")]),
    ("Search and preview", &[("Just type / Ctrl+F", "filter this folder"), ("Enter in the filter", "search the subfolders too"), ("size:>10MB within:7d", "by size and date; also after: before: re: content:"), ("Space", "Quick View")]),
    ("Tools", &[("Right-click", "ZIP, extract, mount, checksum, shortcut, duplicates"), ("Ctrl+`", "terminal here"), ("Ctrl+H", "hidden files"), ("Ctrl+Shift+1…5", "Details, List, three sizes of icons"), ("Ctrl+,", "settings")]),
];

/// A copy or move: its title, where it goes, progress, its questions and buttons. In the Transfers window, and on its
/// card under the panes (`card`: no speed chart, fewer lines).
pub fn job_ui(ui: &mut egui::Ui, job: &ferry::Job, th: &theme::Theme, card: bool) {
    let s = job.snapshot();
    ui.horizontal(|ui| {
        ui.label(RichText::new(&s.title).font(theme::semibold(12.5)));
        ui.label(dim(format!("to {}", s.dest.display()), th));
    });
    let asking = s.phase == ferry::Phase::Conflicts;
    if !job.finished() && !(card && asking) {
        let part = if s.total_bytes > 0 { s.done_bytes as f32 / s.total_bytes as f32 } else if s.total_files > 0 { s.done_files as f32 / s.total_files as f32 } else { 0.0 };
        ui.add(egui::ProgressBar::new(part).show_percentage().desired_height(if card { 10.0 } else { 18.0 }));
        ui.label(dim(format!("{} of {}  ·  {} of {} files  ·  {}/s{}{}", fmt_size(s.done_bytes as i64), fmt_size(s.total_bytes as i64), s.done_files, s.total_files, fmt_size(s.speed as i64),
            s.eta_secs.map(|e| format!("  ·  {}", eta(e))).unwrap_or_default(), if s.paused { "  ·  paused" } else { "" }), th));
        if !s.current.is_empty() && !card { ui.label(dim(s.current.clone(), th)); }
        // the speed of the last minute and a half
        if s.samples.len() > 2 && !card {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::hover());
            let top = s.samples.iter().cloned().fold(1.0f32, f32::max);
            let pts: Vec<egui::Pos2> = s.samples.iter().enumerate().map(|(i, v)| egui::pos2(rect.left() + rect.width() * i as f32 / (s.samples.len() - 1) as f32, rect.bottom() - 2.0 - (rect.height() - 4.0) * v / top)).collect();
            ui.painter().add(egui::Shape::line(pts, egui::Stroke::new(1.5_f32, th.accent)));
        }
    }
    if !job.finished() {
        if asking {
            ui.label(format!("{} already there. What should happen to them?", if s.conflicts == 1 { "1 file is".to_string() } else { format!("{} files are", s.conflicts) }));
            for c in job.conflict_details().iter().take(if card { 1 } else { 4 }) {
                ui.label(dim(format!("{}: {} {}  →  {} {}", c.name, fmt_size(c.source_size as i64), date_text(filetime_of(c.source_modified)), fmt_size(c.target_size as i64), date_text(filetime_of(c.target_modified))), th));
            }
            ui.horizontal(|ui| for (label, policy) in [("Keep both", ferry::Policy::KeepBoth), ("Replace", ferry::Policy::Replace), ("Replace if newer", ferry::Policy::ReplaceIfNewer), ("Skip", ferry::Policy::Skip)] {
                if ui.button(label).clicked() { job.answer(policy); }
            });
        }
        ui.horizontal(|ui| {
            if ui.button(if s.paused { "Resume" } else { "Pause" }).clicked() { if s.paused { job.resume() } else { job.pause() } }
            if ui.button("Cancel").clicked() { job.cancel(); }
        });
    }
    for e in s.errors.iter().take(if card { 3 } else { 6 }) { ui.colored_label(theme::hex("#F87171"), e); }
    if !card { for n in job.notes().iter().take(3) { ui.label(dim(n.clone(), th)); } }
}

// ---- Settings: a window of its own, as File Labs' SettingsWindow.xaml: a page per group, picked on the left ----

const PAGES: [(char, &str); 6] = [('\u{E790}', "Appearance"), ('\u{E8A9}', "Layout and motion"), ('\u{E8B7}', "Files"), ('\u{E8AB}', "Transfers"), ('\u{E7F4}', "Windows"), ('\u{E946}', "About")];
const PALETTE: [&str; 8] = ["#4C8DFF", "#3DDCC8", "#34D399", "#FFD23F", "#FB923C", "#F87171", "#F472B6", "#A78BFA"];
const WORKS_WITH: [(&str, &str, &str, &str); 5] = [
    ("shelf", "Shelf", "adds folders and .exe files as games, from the right-click menu", "would add folders and .exe files as games, from the right-click menu"),
    ("reel", "Reel", "adds folders and videos to your film library from the right-click menu", "would add folders and videos to a film library from the right-click menu"),
    ("backuplabs", "Backup Labs", "backs up the selection, from the right-click menu", "would back up the selection, from the right-click menu"),
    ("spacescan", "SpaceScan", "shows what fills a folder, from the right-click menu", "would show what fills a folder, from the right-click menu"),
    ("lume", "Lume", "finds your Quick access folders and opens them here", "would find your Quick access folders and open them here"),
];
pub const SETTINGS_TITLE: &str = "Settings \u{2014} File Labs";
const WHEEL: usize = 132;

/// The Settings window while it is open.
#[derive(Default)]
pub struct SettingsWin {
    pub page: usize,
    hwnd: isize,                         // its window, once Windows made it: the backdrop goes on it
    at: Option<egui::Pos2>,              // where it opens: centred on the main window
    to_top: bool,                        // a page was picked: its top comes into view
    wheel: Option<egui::TextureHandle>,
    hsv: (f32, f32, f32),                // what the wheel and its brightness show
    hex: Option<String>,                 // the colour box while it is typed in
    update: String,                      // Check for updates' answer
    look: Option<(String, i32, String)>, // theme, backdrop and accent the backdrop was last set for
}

/// File Labs' corner radii (r5, r7, r12…) times the theme's roundness, as Themes.cs scales them (8 is File Labs' own).
fn rad(th: &theme::Theme, v: f32) -> egui::CornerRadius { egui::CornerRadius::same((v * th.radius / 8.0).round().min(255.0) as u8) }
/// File Labs' muted text (#8A97AA); the theme's own in the light and terminal themes.
fn muted(th: &theme::Theme) -> Color32 { if th.light || th.mono { th.dim } else { theme::hex("#8A97AA") } }
fn fade(c: Color32, on: bool) -> Color32 { if on { c } else { c.gamma_multiply(0.45) } }

/// The selected page's ground and text, as MainWindow.Selection makes AccentSelect and AccentSelectText.
fn selection(th: &theme::Theme) -> (Color32, Color32) {
    let lum = |c: Color32| { let f = |v: u8| { let v = v as f32 / 255.0; if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } }; 0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b()) };
    let text = |c: Color32| if 1.05 / (lum(c) + 0.05) >= (lum(c) + 0.05) / 0.05 { Color32::WHITE } else { Color32::BLACK };
    if th.light { return (th.accent, text(th.accent)); }
    let a = (0x73 as f32 * th.accent_k).clamp(12.0, 255.0) / 255.0;
    let mix = |x: u8, g: u8| (x as f32 * a + g as f32 * (1.0 - a)).round() as u8;
    let fill = Color32::from_rgb(mix(th.accent.r(), 0x18), mix(th.accent.g(), 0x1A), mix(th.accent.b(), 0x20));
    (fill, text(fill))
}

/// Text that wraps at the width there is, `indent` in from the left.
fn para(ui: &mut egui::Ui, text: impl Into<String>, size: f32, color: Color32, indent: f32) {
    let w = ui.available_width() - indent;
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.vertical(|ui| { ui.set_width(w); ui.add(egui::Label::new(RichText::new(text).font(theme::ui_font(size)).color(color)).wrap()); });
    });
}
/// Hint: 11, muted, 2 above and 10 below.
fn hint(ui: &mut egui::Ui, th: &theme::Theme, text: &str) { hint_in(ui, th, text, 0.0) }
fn hint_in(ui: &mut egui::Ui, th: &theme::Theme, text: &str, indent: f32) { ui.add_space(2.0); para(ui, text, 11.0, muted(th), indent); ui.add_space(10.0); }
fn label(ui: &mut egui::Ui, th: &theme::Theme, text: &str) { para(ui, text, 12.0, th.fg, 0.0); }

/// File Labs' Tab button: small quiet text, a faint ground under the pointer.
fn tab_button(ui: &mut egui::Ui, th: &theme::Theme, text: &str, pad: egui::Vec2) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), theme::ui_font(11.0), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + pad * 2.0, egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() { ui.painter().rect_filled(rect, rad(th, 5.0), th.veil(0x10)); }
    let ink = if resp.hovered() { th.veil(0xF0) } else { th.veil(0x80) };
    ui.painter().galley(rect.min + pad, galley, if resp.is_pointer_button_down_on() { ink.gamma_multiply(0.7) } else { ink });
    resp
}

/// A card's title (13, semibold), with the card's own Reset at the right when it has one.
fn heading(ui: &mut egui::Ui, th: &theme::Theme, text: &str, reset: Option<&mut bool>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(text).font(theme::semibold(13.0)).color(th.fg));
        if let Some(r) = reset {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if tab_button(ui, th, "Reset", egui::vec2(9.0, 3.0)).on_hover_text("Put this card's settings back to their defaults").clicked() { *r = true; }
            });
        }
    });
    ui.add_space(8.0);
}

/// A card: the faint ground and its edge, 16 by 12 inside, 12 below.
fn card(ui: &mut egui::Ui, th: &theme::Theme, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(th.veil(0x0A)).stroke(egui::Stroke::new(1.0_f32, th.veil(0x16))).corner_radius(rad(th, 12.0))
        .inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| { ui.set_width(ui.available_width()); add(ui); });
    ui.add_space(12.0);
}

/// Segments: the choices in one track, the chosen one a lighter piece of it. The choice clicked, if any.
fn segs(ui: &mut egui::Ui, th: &theme::Theme, labels: &[&str], on: Option<usize>, tips: &[&str]) -> Option<usize> {
    ui.add_space(6.0);
    let galleys: Vec<_> = labels.iter().enumerate().map(|(i, l)| ui.painter().layout_no_wrap(l.to_string(), if on == Some(i) { theme::semibold(11.5) } else { theme::ui_font(11.5) }, Color32::PLACEHOLDER)).collect();
    let h = galleys.iter().map(|g| g.size().y).fold(0.0, f32::max) + 8.0;
    let w: f32 = galleys.iter().map(|g| g.size().x + 24.0).sum();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w + 4.0, h + 4.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, rad(th, 7.0), th.veil(0x0D));
    let mut x = rect.left() + 2.0;
    let mut picked = None;
    for (i, g) in galleys.into_iter().enumerate() {
        let cell = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 2.0), egui::vec2(g.size().x + 24.0, h));
        let mut resp = ui.interact(cell, ui.id().with(("seg", labels[0], i)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if let Some(t) = tips.get(i).filter(|t| !t.is_empty()) { resp = resp.on_hover_text(*t); }
        let chosen = on == Some(i);
        if chosen { ui.painter().rect_filled(cell, rad(th, 5.0), th.veil(0x26)); }
        let ink = if chosen || resp.hovered() { th.veil(0xF0) } else { th.veil(0xB3) };
        ui.painter().galley(cell.center() - g.size() / 2.0, g, if resp.is_pointer_button_down_on() { ink.gamma_multiply(0.7) } else { ink });
        if resp.clicked() { picked = Some(i); }
        x += cell.width();
    }
    ui.add_space(2.0);
    picked
}

/// A switch, as File Labs draws its checkboxes in Settings: the label on the left, the switch at the card's right edge;
/// the whole row clicks. True when it was switched.
fn switch(ui: &mut egui::Ui, th: &theme::Theme, value: &mut bool, text: &str, enabled: bool, indent: f32) -> bool {
    let w = ui.available_width();
    let galley = ui.painter().layout(text.to_string(), theme::ui_font(12.0), Color32::PLACEHOLDER, w - indent - 44.0);
    let h = galley.size().y.max(18.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let p = ui.painter();
    p.galley(egui::pos2(rect.left() + indent, rect.center().y - galley.size().y / 2.0), galley, fade(th.fg, enabled));
    let track = egui::Rect::from_min_size(egui::pos2(rect.right() - 32.0, rect.center().y - 9.0), egui::vec2(32.0, 18.0));
    p.rect_filled(track, egui::CornerRadius::same(9), fade(if *value { th.accent } else { th.veil(0x26) }, enabled));
    let knob = if *value { track.right() - 9.0 } else { track.left() + 9.0 };
    p.circle_filled(egui::pos2(knob, track.center().y), 7.0, fade(Color32::WHITE, enabled));
    if enabled && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { *value = !*value; return true; }
    false
}

/// File Labs' slider in `rect`: a 3 px track, the part up to the handle in the accent, a round 12 px handle. A press
/// anywhere moves it there; a double-click on the handle puts back `default`. True when the value changed.
fn slider(ui: &mut egui::Ui, th: &theme::Theme, rect: egui::Rect, id: egui::Id, v: &mut f32, (lo, hi, step, default): (f32, f32, f32, f32), enabled: bool) -> bool {
    let span = rect.width() - 12.0;
    let at = |v: f32| rect.left() + 6.0 + span * ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
    let cy = rect.center().y;
    let before = *v;
    if enabled {
        let resp = ui.interact(rect, id, egui::Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.double_clicked() { *v = default; }
        else if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on()) {
            let t = ((p.x - rect.left() - 6.0) / span).clamp(0.0, 1.0);
            *v = ((lo + t * (hi - lo)) / step).round() * step;
        }
    }
    let p = ui.painter();
    let line = |x0: f32, x1: f32| egui::Rect::from_min_max(egui::pos2(x0, cy - 1.5), egui::pos2(x1, cy + 1.5));
    p.rect_filled(line(rect.left(), rect.right()), egui::CornerRadius::same(2), th.veil(0x1A));
    if enabled { p.rect_filled(line(rect.left(), at(*v)), egui::CornerRadius::same(2), th.accent); }
    p.circle_filled(egui::pos2(at(*v), cy), 6.0, fade(th.fg, enabled));
    *v != before
}

/// A slider's row: its name (`name_w` wide), the slider, its value at the right (40 wide), as File Labs' DockPanels.
fn slider_row(ui: &mut egui::Ui, th: &theme::Theme, name: &str, name_w: f32, size: f32, v: &mut f32, range: (f32, f32, f32, f32), shown: &dyn Fn(f32) -> String, enabled: bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), egui::Sense::hover());
    let track = egui::Rect::from_min_max(egui::pos2(rect.left() + name_w, rect.top()), egui::pos2(rect.right() - 40.0, rect.bottom()));
    let moved = slider(ui, th, track, egui::Id::new(("settings-slider", name, range.0 as i32, range.1 as i32)), v, range, enabled);
    let p = ui.painter();
    p.text(egui::pos2(rect.left(), rect.center().y), Align2::LEFT_CENTER, name, theme::ui_font(size), fade(th.fg, enabled));
    p.text(egui::pos2(rect.right(), rect.center().y), Align2::RIGHT_CENTER, if enabled { shown(*v) } else { "\u{2014}".into() }, theme::ui_font(size), muted(th));
    moved
}

/// A theme's card: a small window in its own colours (tab strip, sidebar, rows, one selected) and its name under it, as
/// SettingsWindow.BuildThemes draws them.
fn theme_card(ui: &mut egui::Ui, th: &theme::Theme, t: &theme::Theme, on: bool) -> egui::Response {
    let pad = egui::vec2(9.0, 3.0);
    let name = ui.painter().layout_no_wrap(t.name.to_string(), theme::ui_font(12.0), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(128.0, 76.0 + 5.0 + name.size().y) + pad * 2.0, egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    if on { p.rect_filled(rect, rad(th, 5.0), th.veil(0x1A)); } else if resp.hovered() { p.rect_filled(rect, rad(th, 5.0), th.veil(0x10)); }
    let own = t.light || t.mono; // the dark see-through themes show File Labs' own dark colours
    let opaque = |c: Color32| if c.a() == 0 || c.a() == 255 { c } else { let un = |v: u8| (v as u16 * 255 / c.a() as u16).min(255) as u8; Color32::from_rgb(un(c.r()), un(c.g()), un(c.b())) };
    let pick = |c: Color32, dark: &str| if own { opaque(c) } else { theme::hex(dark) };
    let pic = egui::Rect::from_min_size(rect.min + pad, egui::vec2(128.0, 76.0));
    let r = (6.0 * t.radius / 8.0).round() as u8;
    p.rect_filled(pic, egui::CornerRadius::same(r), pick(t.window, "#0F131B"));
    let top = egui::Rect::from_min_size(pic.min, egui::vec2(pic.width(), 14.0));
    let strip = t.strip.filter(|_| own).map(|(c, _)| opaque(c[0])).unwrap_or(pick(t.pane, "#14171D"));
    p.rect_filled(top, egui::CornerRadius { nw: r, ne: r, sw: 0, se: 0 }, strip);
    let side = egui::Rect::from_min_max(egui::pos2(pic.left(), top.bottom()), egui::pos2(pic.left() + 34.0, pic.bottom()));
    let side_c = if own && t.side[0].a() == 255 { t.side[0] } else { pick(t.sidebar, "#16191F") };
    p.rect_filled(side, egui::CornerRadius { nw: 0, ne: 0, sw: r, se: 0 }, side_c);
    let fg = pick(t.fg, "#E8EEF6");
    let accent = if t.id == "default" { th.accent } else { t.accent };
    for i in 0..4 {
        let row = egui::Rect::from_min_size(egui::pos2(side.right() + 6.0, top.bottom() + 6.0 + i as f32 * 12.0), egui::vec2(pic.right() - side.right() - 12.0, 9.0));
        if i == 1 { p.rect_filled(row, egui::CornerRadius::same((2.0 * t.radius / 8.0).round() as u8), accent); }
        let line = egui::Rect::from_min_size(egui::pos2(row.left() + 4.0, row.center().y - 1.0), egui::vec2(30.0 + 9.0 * (i % 3) as f32, 2.0));
        p.rect_filled(line, egui::CornerRadius::ZERO, (if i == 1 { Color32::WHITE } else { fg }).gamma_multiply(0.8));
    }
    p.rect_stroke(pic, egui::CornerRadius::same(r), egui::Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0x80, 0x80, 0x80, 0x40)), egui::StrokeKind::Inside);
    p.galley(egui::pos2(pic.center().x - name.size().x / 2.0, pic.bottom() + 5.0), name, th.fg);
    resp
}

fn from_hsv(h: f32, s: f32, v: f32) -> Color32 {
    let h = h.rem_euclid(360.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 { 0 => (c, x, 0.0), 1 => (x, c, 0.0), 2 => (0.0, c, x), 3 => (0.0, x, c), 4 => (x, 0.0, c), _ => (c, 0.0, x) };
    let b8 = |f: f32| ((f + m) * 255.0).round() as u8;
    Color32::from_rgb(b8(r), b8(g), b8(b))
}
fn to_hsv(c: Color32) -> (f32, f32, f32) {
    let (r, g, b) = (c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0);
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    let h = if d == 0.0 { 0.0 } else if max == r { 60.0 * ((g - b) / d) } else if max == g { 60.0 * ((b - r) / d + 2.0) } else { 60.0 * ((r - g) / d + 4.0) };
    (h.rem_euclid(360.0), if max == 0.0 { 0.0 } else { d / max }, max)
}
fn hex_of(c: Color32) -> String { format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b()) }

/// The colour wheel: hue around it, saturation from the centre out, at full brightness, a soft 1 px rim.
fn wheel_image() -> egui::ColorImage {
    let r = WHEEL as f32 / 2.0;
    let mut px = vec![Color32::TRANSPARENT; WHEEL * WHEEL];
    for y in 0..WHEEL {
        for x in 0..WHEEL {
            let (dx, dy) = (x as f32 + 0.5 - r, y as f32 + 0.5 - r);
            let d = (dx * dx + dy * dy).sqrt();
            let a = (r - d).clamp(0.0, 1.0);
            if a > 0.0 { px[y * WHEEL + x] = theme::over(from_hsv(dy.atan2(dx).to_degrees() + 180.0, (d / r).min(1.0), 1.0), (a * 255.0) as u8); }
        }
    }
    egui::ColorImage { size: [WHEEL, WHEEL], pixels: px }
}

fn settings(app: &mut App, d: &mut Dialogs, ctx: &egui::Context) {
    if d.settings_win.at.is_none() { // centred on the main window, as WPF's CenterOwner
        let main = ctx.input(|i| i.viewport().outer_rect).unwrap_or(egui::Rect::from_min_size(egui::pos2(100.0, 60.0), egui::vec2(1400.0, 900.0)));
        d.settings_win.at = Some((main.center() - egui::vec2(350.0, 352.0)).max(main.min));
    }
    let mut builder = egui::ViewportBuilder::default().with_title(SETTINGS_TITLE).with_inner_size([700.0, 704.0]).with_min_inner_size([560.0, 440.0])
        .with_position(d.settings_win.at.unwrap_or_default()).with_transparent(true).with_resizable(true).with_icon(crate::icon());
    if std::env::var("FLR_NOACTIVATE").is_ok() { builder = builder.with_active(false); }
    let look = |s: &crate::settings::Settings| (s.theme.clone(), s.accent.clone(), s.accent_strength, s.backdrop, s.opacity, s.tip_delay, s.animations);
    let before = look(&app.s);
    let before_files = (app.s.show_hidden, app.s.dots_hidden, app.s.shortcuts_with_folders, app.s.text_scale);
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("settings"), builder, |ctx, _| {
        if ctx.input(|i| i.viewport().close_requested()) { d.settings = false; }
        if d.settings_win.hwnd == 0 { d.settings_win.hwnd = crate::chrome::own_window(SETTINGS_TITLE); }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(app.th.window)).show(ctx, |ui| window_ui(app, d, ui));
        // a Reset asks over this window, as File Labs' PromptDialog does
        let mut yes = None;
        if let Some((text, Confirmed::Reset(_))) = &d.confirm {
            window("Reset").id(egui::Id::new("confirm-reset")).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, -40.0]).show(ctx, |ui| {
                ui.label(text);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("Reset").color(Color32::WHITE)).fill(app.th.accent)).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) { yes = Some(true); }
                    if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) { yes = Some(false); }
                });
            });
        }
        if let Some(yes) = yes { if let (Some((_, what)), true) = (d.confirm.take(), yes) { app.confirmed(what); } }
    });
    app.s.dirty = true;
    settings_changed(app, ctx, look(&app.s) != before, before_files);
    // the backdrop, as on the main window: once Windows made the window, and again whenever the look changes
    let now = Some((app.s.theme.clone(), app.s.backdrop, app.s.accent.clone()));
    if d.settings_win.hwnd != 0 && d.settings_win.look != now {
        crate::chrome::backdrop(d.settings_win.hwnd, theme::backdrop_kind(&app.th, &app.s), &app.th);
        d.settings_win.look = now;
    }
    if !d.settings { d.settings_win = SettingsWin { page: d.settings_win.page, ..Default::default() }; }
}

fn window_ui(app: &mut App, d: &mut Dialogs, ui: &mut egui::Ui) {
    let th = app.th.clone();
    let full = ui.max_rect();
    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    ui.spacing_mut().scroll = egui::style::ScrollStyle { bar_width: 6.0, floating: false, bar_inner_margin: 2.0, bar_outer_margin: 2.0, ..egui::style::ScrollStyle::solid() };
    // the pages, on the left
    let (fill, on_ink) = selection(&th);
    let mut y = full.top() + 16.0;
    for (i, (sign, name)) in PAGES.iter().enumerate() {
        let name_g = ui.painter().layout_no_wrap(name.to_string(), theme::ui_font(12.5), Color32::PLACEHOLDER);
        let row = egui::Rect::from_min_size(egui::pos2(full.left() + 12.0, y), egui::vec2(152.0, name_g.size().y.max(17.0) + 12.0));
        let resp = ui.interact(row, egui::Id::new(("settings-nav", i)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let on = d.settings_win.page == i;
        let p = ui.painter();
        if on { p.rect_filled(row, rad(&th, 6.0), fill); } else if resp.hovered() { p.rect_filled(row, rad(&th, 6.0), th.veil(0x10)); }
        let ink = if on { on_ink } else { th.veil(0xD0) };
        let ink = if resp.is_pointer_button_down_on() { ink.gamma_multiply(0.8) } else { ink };
        p.text(egui::pos2(row.left() + 18.0, row.center().y), Align2::CENTER_CENTER, sign, theme::icons(14.0), ink);
        p.galley(egui::pos2(row.left() + 36.0, row.center().y - name_g.size().y / 2.0), name_g, ink);
        if resp.clicked() && !on { d.settings_win.page = i; d.settings_win.to_top = true; }
        y = row.bottom() + 2.0;
    }
    // the page, on the right
    let area = egui::Rect::from_min_max(egui::pos2(full.left() + 168.0, full.top()), full.max);
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
        let mut scroll = egui::ScrollArea::vertical().auto_shrink(false).id_salt("settings-page");
        if std::mem::take(&mut d.settings_win.to_top) { scroll = scroll.vertical_scroll_offset(0.0); }
        scroll.show(ui, |ui| {
            egui::Frame::NONE.inner_margin(egui::Margin { left: 8, right: 18, top: 16, bottom: 4 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                page(app, d, ui, &th);
            });
        });
    });
}

fn page(app: &mut App, d: &mut Dialogs, ui: &mut egui::Ui, th: &theme::Theme) {
    let test_copy = crate::test_copy();
    let mut reset: Option<(Vec<Group>, &str)> = None;
    let mut sister: Option<&str> = None;
    let mut whats_new = false;
    let sw = &mut d.settings_win;
    let s = &mut app.s;
    match sw.page {
        0 => {
            card(ui, th, |ui| {
                heading(ui, th, "Theme", None);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                    for t in theme::all() {
                        if theme_card(ui, th, &t, s.theme == t.id).on_hover_text(t.name).clicked() && s.theme != t.id { s.theme = t.id.to_string(); s.accent = "#4C8DFF".into(); }
                    }
                });
                hint(ui, th, "The colours, corners and font of every File Labs window. The classic themes are opaque, so Backdrop and Opacity apply to File Labs and macOS 27 only. Each theme brings its accent colour until you pick one below.");
            });
            let mut r = false;
            card(ui, th, |ui| {
                heading(ui, th, "Appearance", Some(&mut r));
                hint(ui, th, "Double-click a slider's handle to put it back to its default.");
                label(ui, th, "Backdrop");
                if let Some(i) = segs(ui, th, &["Blur", "Tint", "Solid"], Some(match s.backdrop { 3 => 0, 2 => 1, _ => 2 }), &[]) { s.backdrop = [3, 2, 1][i]; }
                hint(ui, th, "Blur: frosted acrylic of whatever is behind the window. Tint: the wallpaper's colour, no blur. Solid: no transparency. Blur strength is set by Windows.");
                slider_row(ui, th, "Opacity", 70.0, 12.0, &mut s.opacity, (30.0, 100.0, 1.0, 70.0), &|v| format!("{v:.0}%"), s.backdrop != 1);
                hint(ui, th, "How dark the layer over the backdrop is. Stops at 30% so text stays readable on bright wallpapers.");

                label(ui, th, "Background image");
                let has = !s.bg_image.is_empty();
                let tip = if has { s.bg_image.clone() } else { "Pick a picture".to_string() };
                match segs(ui, th, &["Choose\u{2026}", "None"], Some(if has { 0 } else { 1 }), &[&tip, ""]) {
                    Some(0) => {
                        let (owner, bg) = (sw.hwnd, app.bg.clone());
                        std::thread::spawn(move || { shell::com_init_sta(); if let Some(p) = shell::pick_picture(owner, "Background image") { bg.send(Msg::Picked(p.to_string_lossy().into_owned())); } });
                    }
                    Some(_) => s.bg_image.clear(),
                    None => {}
                }
                ui.add_space(6.0);
                slider_row(ui, th, "Strength", 70.0, 12.0, &mut s.bg_opacity, (5.0, 100.0, 1.0, 40.0), &|v| format!("{v:.0}%"), has);
                ui.add_space(6.0);
                slider_row(ui, th, "Blur", 70.0, 12.0, &mut s.bg_blur, (0.0, 40.0, 1.0, 0.0), &|v| format!("{v:.0}"), has);
                ui.add_space(6.0);
                slider_row(ui, th, "Brightness", 70.0, 12.0, &mut s.bg_bright, (-100.0, 100.0, 1.0, 0.0), &|b| if b > 0.0 { format!("+{b:.0}") } else { format!("{b:.0}") }, has);
                hint(ui, th, "A picture behind the panes, cropped to fill the window. Strength is how much of it shows, Blur softens it, Brightness darkens or lightens it. A darker, softer picture keeps the lists readable.");

                label(ui, th, "Accent colour");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    for c in PALETTE {
                        let (r, resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
                        ui.painter().circle_filled(r.center(), 11.0, theme::hex(c));
                        if s.accent.eq_ignore_ascii_case(c) { ui.painter().circle_stroke(r.center(), 10.0, egui::Stroke::new(2.0_f32, Color32::WHITE)); }
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(c).clicked() { s.accent = c.into(); }
                        ui.add_space(6.0);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        egui::Frame::new().fill(th.veil(0x12)).stroke(egui::Stroke::new(1.0_f32, th.veil(0x2E))).corner_radius(rad(th, 5.0)).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                            let mut text = sw.hex.clone().unwrap_or_else(|| s.accent.clone());
                            let r = ui.add(egui::TextEdit::singleline(&mut text).frame(false).desired_width(72.0).font(theme::ui_font(12.0)).text_color(th.veil(0xF0)).margin(egui::Margin::ZERO))
                                .on_hover_text("Any colour as #RRGGBB, then Enter");
                            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                let t = text.trim().to_uppercase();
                                let t = if t.starts_with('#') { t } else { format!("#{t}") };
                                if t.len() == 7 && t[1..].chars().all(|c| c.is_ascii_hexdigit()) { s.accent = t; } // anything else: the colour in use comes back
                            }
                            sw.hex = r.has_focus().then_some(text);
                        });
                    });
                });
                // any colour: hue around the wheel, saturation from the centre out, brightness beside it
                let accent = theme::hex(&s.accent);
                if from_hsv(sw.hsv.0, sw.hsv.1, sw.hsv.2) != accent { sw.hsv = to_hsv(accent); } // a grey keeps the hue it was dragged through
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let tex = sw.wheel.get_or_insert_with(|| ui.ctx().load_texture("settings-wheel", wheel_image(), egui::TextureOptions::LINEAR)).clone();
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(WHEEL as f32, WHEEL as f32), egui::Sense::click_and_drag());
                    let resp = resp.on_hover_cursor(egui::CursorIcon::Crosshair).on_hover_text("Any colour: hue around, strength from the centre out");
                    let r = WHEEL as f32 / 2.0;
                    if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on()) {
                        let (dx, dy) = (p.x - rect.center().x, p.y - rect.center().y);
                        sw.hsv.0 = dy.atan2(dx).to_degrees() + 180.0;
                        sw.hsv.1 = ((dx * dx + dy * dy).sqrt() / r).min(1.0);
                        s.accent = hex_of(from_hsv(sw.hsv.0, sw.hsv.1, sw.hsv.2));
                    }
                    let p = ui.painter();
                    p.image(tex.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                    p.circle_filled(rect.center(), r, Color32::from_black_alpha(((1.0 - sw.hsv.2) * 255.0) as u8)); // darker with less brightness
                    let a = (sw.hsv.0 - 180.0).to_radians();
                    let mark = rect.center() + egui::vec2(a.cos(), a.sin()) * sw.hsv.1 * r;
                    p.circle_stroke(mark, 6.0, egui::Stroke::new(2.0_f32, Color32::WHITE));
                    ui.add_space(18.0);
                    ui.vertical(|ui| {
                        ui.set_width(170.0);
                        ui.add_space(WHEEL as f32 / 2.0 - 36.0);
                        ui.label(RichText::new("Brightness").font(theme::ui_font(11.0)).color(th.fg));
                        ui.add_space(4.0);
                        let (track, _) = ui.allocate_exact_size(egui::vec2(170.0, 18.0), egui::Sense::hover());
                        let mut v = (sw.hsv.2 * 100.0).round();
                        if slider(ui, th, track, egui::Id::new("settings-value"), &mut v, (25.0, 100.0, 1.0, 100.0), true) {
                            sw.hsv.2 = v / 100.0;
                            s.accent = hex_of(from_hsv(sw.hsv.0, sw.hsv.1, sw.hsv.2));
                        }
                        ui.add_space(12.0);
                        let (pv, _) = ui.allocate_exact_size(egui::vec2(170.0, 28.0), egui::Sense::hover());
                        ui.painter().rect_filled(pv, rad(th, 7.0), theme::hex(&s.accent));
                    });
                });
                ui.add_space(6.0);
                hint(ui, th, "Used for the selection, the drive bars, the progress bars and the active pane's edge.");
                let mut k = (s.accent_strength * 100.0).round();
                if slider_row(ui, th, "Strength", 60.0, 11.0, &mut k, (30.0, 250.0, 1.0, 100.0), &|v| format!("{v:.0}%"), true) { s.accent_strength = k / 100.0; }
                hint(ui, th, "How strongly the accent tints the selected rows and the pane edge. Higher is bolder, lower is washed out.");
            });
            if r { reset = Some((vec![Group::Appearance], "Reset Appearance to its defaults?\nThe settings on the Appearance and Layout and motion pages change, the theme included.")); }
        }
        1 => {
            card(ui, th, |ui| {
                heading(ui, th, "Layout", None);
                label(ui, th, "Row height");
                if let Some(i) = segs(ui, th, &["Compact", "Normal", "Roomy"], [1.0, 3.0, 6.0].iter().position(|v| *v == s.row_pad), &[]) { s.row_pad = [1.0, 3.0, 6.0][i]; }
                hint(ui, th, "How much room each row takes in Details and List. Compact fits more on screen.");
                label(ui, th, "Text size");
                let sizes = [1.0, 1.15, 1.3, 1.5];
                if let Some(i) = segs(ui, th, &["100%", "115%", "130%", "150%"], sizes.iter().position(|v| (s.text_scale - v).abs() < 0.01), &[]) { s.text_scale = sizes[i]; }
                hint(ui, th, "Makes the whole window larger, text, icons and rows together, on top of Windows' own scaling.");
                for (i, name) in ["Sidebar", "Tabs", "Path bar", "File list"].into_iter().enumerate() {
                    if i > 0 { ui.add_space(6.0); }
                    let mut pct = (s.scale[i] * 100.0).round();
                    if slider_row(ui, th, name, 70.0, 12.0, &mut pct, (80.0, 150.0, 5.0, 100.0), &|v| format!("{v:.0}%"), true) { s.scale[i] = pct / 100.0; }
                }
                hint(ui, th, "Each area on its own, on top of the size above: a bigger file list with a compact sidebar, for example.");
                switch(ui, th, &mut s.single_pane, "One pane", true, 0.0);
                hint(ui, th, "Hides the right pane, Explorer style. Ctrl+P (or its button at the bottom) switches. Ctrl+F5 and F6 bring the second pane back, since they copy into it.");
                switch(ui, th, &mut s.close_empty_pane, "Close the second pane with its last tab", true, 0.0);
                hint(ui, th, "Closing the right pane's last tab (its x, Ctrl+W or a middle click) hides the pane, as Ctrl+P does; Ctrl+P brings it back with that tab. Off: a pane's last tab can't be closed.");
                let mut cards = s.stats > 0;
                if switch(ui, th, &mut cards, "Summary cards below the panes", true, 0.0) { s.stats = if cards { 2 } else { 0 }; }
                ui.add_space(6.0);
                let mut compact = s.stats == 1;
                if switch(ui, th, &mut compact, "Compact: one line each", s.stats > 0, 22.0) { s.stats = if compact { 1 } else { 2 }; }
                hint(ui, th, "The drive, the folder and the selection. Compact keeps the figures and drops the icons, bars and second lines; off gives the panes the whole height.");
                switch(ui, th, &mut s.age_badges, "Age badge in the Modified column", true, 0.0);
                hint(ui, th, "The coloured badge before the date (5d, 2mo). Off: only the date, and the colour stays on the stripe at the start of each row.");
                label(ui, th, "In the sidebar");
                ui.add_space(6.0);
                let parts = [("quick", "Quick access"), ("favorites", "Favorites"), ("drives", "Drives"), ("tree", "Folders")].map(|(k, t)| (k.to_string(), t.to_string()));
                for (key, title) in parts.into_iter().chain(app.favorites.iter().map(|f| (f.name.clone(), format!("Favorites \u{203A} {}", f.name)))) {
                    let mut on = !s.sidebar_hidden.contains(&key);
                    if switch(ui, th, &mut on, &title, true, 0.0) { if on { s.sidebar_hidden.remove(&key); } else { s.sidebar_hidden.insert(key); } }
                    ui.add_space(6.0);
                }
                hint(ui, th, "Untick a whole section, or single places in Favorites, to leave them out of the sidebar.");
            });
            card(ui, th, |ui| {
                heading(ui, th, "Motion", None);
                switch(ui, th, &mut s.animations, "Animations", true, 0.0);
                hint(ui, th, "Short fades when a folder is read, when panes change and when a transfer appears. Off means everything switches instantly.");
                switch(ui, th, &mut s.smooth_scroll, "Smooth scrolling", true, 0.0);
                hint(ui, th, "The mouse wheel glides the file list instead of jumping a few rows at a time.");
                switch(ui, th, &mut s.autoscroll, "Middle-click autoscroll", true, 0.0);
                hint(ui, th, "A middle click on the list's empty space puts a round marker there, as in a browser: move the mouse away from it and the list scrolls that way, faster the further you go. A left or middle click stops it, and so does letting go if you held the button down. A middle click on a folder still opens it in a new tab.");
                let mut updown = !s.autoscroll_x;
                if switch(ui, th, &mut updown, "Up and down only", s.autoscroll, 22.0) { s.autoscroll_x = !updown; }
                hint_in(ui, th, "Sideways movement is ignored, so a wide Details list doesn't drift left or right.", 22.0);
            });
        }
        2 => {
            let mut r = false;
            card(ui, th, |ui| {
                heading(ui, th, "Files", Some(&mut r));
                switch(ui, th, &mut s.show_hidden, "Show hidden files", true, 0.0);
                hint(ui, th, "Also Ctrl+H.");
                switch(ui, th, &mut s.dots_hidden, "Treat names starting with a dot as hidden", true, 0.0);
                hint(ui, th, "Files and folders like .git, .config or .bashrc, as on Linux and in a WSL home: hidden with the hidden files, shown with them by Ctrl+H.");
                switch(ui, th, &mut s.shortcuts_with_folders, "Sort shortcuts to folders with the folders", true, 0.0);
                hint(ui, th, "A shortcut that opens a folder is listed among the folders, at the top, instead of among the files.");
                switch(ui, th, &mut s.internal_editor, "Open code and text files in the File Labs editor", true, 0.0);
                hint(ui, th, "Enter or double-click on a .txt, .json, .py, .php, .html, .ps1 and every other code or text file opens it in the built-in editor. Off: it opens in the app Windows has for it. F4 always opens the built-in editor.");
                switch(ui, th, &mut s.quicklook, "Space opens QuickLook", true, 0.0);
                hint(ui, th, "For QuickLook users: when it is running, Space previews in QuickLook instead of Quick View, and the preview follows the selection. When it is not running, Quick View opens as usual.");
                switch(ui, th, &mut s.item_tips, "Show details when hovering a file", true, 0.0);
                hint(ui, th, "A tooltip with the full name, type, size and date, as in Explorer.");
                let mut ms = s.tip_delay as f32;
                if slider_row(ui, th, "Tooltip delay", 90.0, 12.0, &mut ms, (0.0, 3000.0, 100.0, 1500.0), &|v| format!("{:.1} s", v / 1000.0), true) { s.tip_delay = ms as u32; }
                hint(ui, th, "How long the pointer rests on something before its tooltip shows, for every tooltip in File Labs, the next one too: running the pointer down a list no longer pops one on every row. 1.5 s unless you change it.");
                switch(ui, th, &mut s.delete_sound, "Play a sound when deleting permanently", true, 0.0);
                hint(ui, th, "Shift+Delete: the warning when it asks, and Windows' recycle sound when it deletes. Off: both are silent.");
                label(ui, th, "Search in subfolders stops after");
                let limits = [1_000, 10_000, 100_000, 0];
                if let Some(i) = segs(ui, th, &["1,000", "10,000", "100,000", "No limit"], limits.iter().position(|v| *v == s.search_limit), &[]) { s.search_limit = limits[i]; }
                hint(ui, th, "Results found when you press Enter in the filter box. When a search stops there, Enter again carries on from where it stopped.");
                label(ui, th, "Right-click menu");
                if let Some(i) = segs(ui, th, &["File Labs", "Windows"], Some(s.native_menu as usize), &[]) { s.native_menu = i == 1; }
                hint(ui, th, "File Labs: a compact menu that matches the app. Windows: the full Explorer menu, with Send to, Open with and extensions like 7-Zip. The File Labs menu has a 'Windows menu\u{2026}' item.");
                switch(ui, th, &mut s.missing_apps, "Show items for our other apps that aren't installed", true, 0.0);
                hint(ui, th, "Scan with SpaceScan, Add to Shelf, Add to Reel and Back up with Backup Labs. When the app isn't on this PC, the item opens its web page. Off: the item shows only once the app is installed.");
            });
            if r { reset = Some((vec![Group::Files], "Reset Files to its defaults?\nOnly the settings in the Files card change.")); }
        }
        3 => {
            let mut r = false;
            card(ui, th, |ui| {
                heading(ui, th, "Transfers", Some(&mut r));
                switch(ui, th, &mut s.verify, "Verify copies after transfer", true, 0.0);
                hint(ui, th, "Reads source and copy back and compares xxHash3 digests. Catches a disk or cable that dropped bytes, at the cost of a second full read. On a move, a source whose copy doesn't match is kept.");
                switch(ui, th, &mut s.f5_copies, "F5 copies to the other pane", true, 0.0);
                hint(ui, th, "As in Total Commander and other two-pane file managers. Ctrl+R then refreshes the list. Off: F5 refreshes, as in Explorer, and Ctrl+F5 copies.");
                switch(ui, th, &mut s.parallel_copy, "Copy small files several at once", true, 0.0);
                hint(ui, th, "Files under 16 MB go four at a time when both drives are SSDs or network shares, where a small file is mostly waiting. To or from a spinning disk they still go one by one, and big files always do.");
                label(ui, th, "Show copies and moves");
                let at = ["button", "window", "bottom"];
                if let Some(i) = segs(ui, th, &["Only the button", "In their own window", "Under the panes"], at.iter().position(|v| *v == s.transfers), &[]) { s.transfers = at[i].into(); }
                hint(ui, th, "Only the button: nothing opens, the Transfers button at the bottom lights up in your accent colour while a copy or move runs, red if one failed; a click shows them all. Their own window: it opens with each copy or move, with the total speed and its chart. Under the panes: each transfer is a card below the file lists. A question (files already there) always opens the window, except under the panes, where it is on the card. Ctrl+Z takes the last transfer back.");
                let window_mode = s.transfers == "window";
                switch(ui, th, &mut s.transfers_close, "Close the window when everything is done", window_mode, 0.0);
                hint(ui, th, "Once every copy and move has finished, the window goes away by itself after a moment. It stays when something failed or a question waits for you.");
            });
            if r { reset = Some((vec![Group::Transfers], "Reset Transfers to its defaults?\nOnly the settings in the Transfers card change.")); }
        }
        4 => card(ui, th, |ui| {
            heading(ui, th, "Windows integration", None);
            if test_copy { hint(ui, th, "This is a test copy (FLR_PROFILE): it changes nothing in Windows, so these stay off."); }
            let exe = crate::exe();
            let mut default = shell::is_default_file_manager();
            if switch(ui, th, &mut default, "Use File Labs Rust as the default file manager", !test_copy, 0.0) {
                shell::set_default_file_manager(default, &exe, s.take_win_e);
                if let Some(h) = &app.host { h.hook_win_e(default && s.take_win_e); }
            }
            hint(ui, th, "Opening a folder or drive (desktop, Start, other apps) and Win+E open File Labs Rust instead of File Explorer. Only your user account is changed, and switching this off removes everything it added. If you move FileLabsRs.exe, switch it off and on again.");
            if switch(ui, th, &mut s.take_win_e, "Win+E opens File Labs Rust", !test_copy && default, 22.0) {
                shell::set_win_e(s.take_win_e, &exe);
                if let Some(h) = &app.host { h.hook_win_e(s.take_win_e); }
            }
            hint_in(ui, th, "Off: Win+E keeps opening File Explorer while folders still open in File Labs Rust.", 22.0);
            if switch(ui, th, &mut s.close_to_tray, "Close to the notification area", app.host.is_some(), 0.0) {
                if let Some(h) = &app.host { h.tray(s.close_to_tray); }
                if !s.close_to_tray && !test_copy && shell::starts_with_windows() { shell::set_start_with_windows(false, &exe); }
            }
            hint(ui, th, "Closing the window hides File Labs Rust next to the clock instead of quitting, so it opens again at once. Click its icon to bring it back; right-click the icon \u{2192} Quit to really close.");
            let mut start = shell::starts_with_windows();
            if switch(ui, th, &mut start, "Start with Windows, hidden next to the clock", !test_copy && app.host.is_some(), 22.0) {
                shell::set_start_with_windows(start, &exe);
                if start && !s.close_to_tray { s.close_to_tray = true; if let Some(h) = &app.host { h.tray(true); } }
            }
            hint_in(ui, th, "Off unless you turn it on. File Labs Rust starts when you sign in and waits by the clock, so even the first window of the day opens at once; this also turns on Close to the notification area. It uses some memory while it waits.", 22.0);
        }),
        _ => {
            card(ui, th, |ui| {
                heading(ui, th, "About", None);
                para(ui, format!("File Labs Rust {} \u{00B7} Protagonist Labs\nTransfers run on the Ferry engine. Settings live in {}", crate::VERSION, s.dir.display()), 12.0, muted(th), 0.0);
                if app.first_frame_ms > 0 {
                    ui.add_space(6.0);
                    para(ui, format!("This start: the window was drawn {} ms after launch.", app.first_frame_ms), 12.0, muted(th), 0.0);
                }
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if tab_button(ui, th, "Check for updates", egui::vec2(12.0, 6.0)).clicked() { sw.update = "This build has no update feed: a new build replaces FileLabsRs.exe.".into(); }
                    ui.add_space(6.0);
                    if tab_button(ui, th, "What\u{2019}s new", egui::vec2(12.0, 6.0)).clicked() { whats_new = true; }
                    if !sw.update.is_empty() { ui.add_space(10.0); ui.label(RichText::new(&sw.update).font(theme::ui_font(11.0)).color(muted(th))); }
                });
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    let link = |ui: &mut egui::Ui, text: &str, url: &str| {
                        if ui.add(egui::Label::new(RichText::new(text).font(theme::ui_font(12.0)).color(th.fg)).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { shell::open(Path::new(url)); }
                    };
                    let quiet = |ui: &mut egui::Ui, text: &str| { ui.label(RichText::new(text).font(theme::ui_font(12.0)).color(muted(th))); };
                    quiet(ui, "Feedback: ");
                    link(ui, "feedback@protagonistlabs.app", "mailto:feedback@protagonistlabs.app?subject=File%20Labs%20Rust%20feedback");
                    quiet(ui, " \u{00B7} ");
                    link(ui, "Website", "https://protagonistlabs.app/filelabs/?utm_source=filelabs&utm_medium=app&utm_campaign=about");
                    quiet(ui, " \u{00B7} ");
                    link(ui, "More apps from Protagonist Labs", "https://protagonistlabs.app/?utm_source=filelabs&utm_medium=app&utm_campaign=more-apps");
                });
                ui.add_space(12.0);
                para(ui, "Works with", 11.0, muted(th), 0.0);
                ui.add_space(2.0);
                let mut missing = 0;
                for (id, name, has, would) in WORKS_WITH {
                    let installed = crate::ops::sister_installed(id);
                    if !installed { missing += 1; if missing > 3 { continue; } }
                    ui.horizontal_wrapped(|ui| {
                        ui.set_min_height(18.0);
                        let r = ui.add(egui::Label::new(RichText::new(name).font(theme::ui_font(11.0)).color(if th.light || th.mono { th.fg } else { theme::hex("#B4BFCE") })).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
                        if r.clicked() { if installed { sister = Some(id); } else { shell::open(Path::new(&crate::ops::sister_page(id))); } }
                        ui.label(RichText::new(format!(" \u{00B7} {}", if installed { has } else { would })).font(theme::ui_font(11.0)).color(muted(th)));
                    });
                }
            });
            card(ui, th, |ui| {
                heading(ui, th, "Defaults", None);
                if tab_button(ui, th, "Reset to defaults\u{2026}", egui::vec2(12.0, 6.0)).clicked() {
                    reset = Some((vec![Group::Appearance, Group::Files, Group::Transfers], "Reset every setting to its default?\nAppearance, Files and Transfers go back to how File Labs comes. Windows integration stays as it is, and so do your tabs, Quick access lists and folder sizes."));
                }
                hint(ui, th, "Appearance, Files and Transfers go back to how File Labs comes, after you confirm. Windows integration stays as it is, and so do your tabs, Quick access lists and folder sizes. Each card's own Reset does just that card.");
            });
        }
    }
    if whats_new { d.whats_new = true; }
    if let Some((groups, text)) = reset { d.confirm(text.to_string(), Confirmed::Reset(groups)); }
    if let Some(id) = sister { crate::ops::start_sister(id); }
}

/// What a change in Settings asks of the rest: the look again, the zoom, the lists read again.
pub fn settings_changed(app: &mut App, ctx: &egui::Context, look: bool, before: (bool, bool, bool, f32)) {
    if look { app.apply_look(ctx); }
    if app.s.text_scale != before.3 { ctx.set_zoom_factor(app.s.text_scale); }
    if (app.s.show_hidden, app.s.dots_hidden, app.s.shortcuts_with_folders) != (before.0, before.1, before.2) { app.bg.send(Msg::RefreshAll); }
}
