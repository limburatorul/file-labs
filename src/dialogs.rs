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
    pub settings_page: usize,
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
    if let Some((text, what)) = &d.confirm {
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

// ---- Settings: a page per group, picked on the left, as File Labs' own Settings window ----

const PAGES: [(char, &str); 6] = [('\u{E790}', "Appearance"), ('\u{E8A9}', "Layout and motion"), ('\u{E8B7}', "Files"), ('\u{E8AB}', "Transfers"), ('\u{E7F4}', "Windows"), ('\u{E946}', "About")];
const PALETTE: [&str; 8] = ["#4C8DFF", "#3DDCC8", "#34D399", "#FFD23F", "#FB923C", "#F87171", "#F472B6", "#A78BFA"];
const WORKS_WITH: [(&str, &str, &str, &str); 5] = [
    ("shelf", "Shelf", "adds folders and .exe files as games, from the right-click menu", "would add folders and .exe files as games, from the right-click menu"),
    ("reel", "Reel", "adds folders and videos to your film library from the right-click menu", "would add folders and videos to a film library from the right-click menu"),
    ("backuplabs", "Backup Labs", "backs up the selection, from the right-click menu", "would back up the selection, from the right-click menu"),
    ("spacescan", "SpaceScan", "shows what fills a folder, from the right-click menu", "would show what fills a folder, from the right-click menu"),
    ("lume", "Lume", "finds your Quick access folders and opens them here", "would find your Quick access folders and open them here"),
];

/// A card of settings: its heading (with the card's own Reset when it has one), then what `add` puts in it.
fn card(ui: &mut egui::Ui, th: &theme::Theme, title: &str, reset: Option<&mut bool>, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(th.veil(0x0A)).stroke(egui::Stroke::new(1.0_f32, th.veil(0x16))).corner_radius(egui::CornerRadius::same(th.radius.min(12.0) as u8))
        .inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).font(theme::semibold(13.0)));
                if let Some(r) = reset { ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if ui.button("Reset").on_hover_text("Put this card's settings back to their defaults").clicked() { *r = true; }); }
            });
            ui.add_space(4.0);
            add(ui);
        });
    ui.add_space(12.0);
}

fn hint(ui: &mut egui::Ui, th: &theme::Theme, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(th.dim).font(theme::ui_font(11.0))).wrap());
    ui.add_space(8.0);
}

/// A row of choices, one of them on (File Labs' segmented buttons).
fn segs<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, choices: &[(&str, T)]) {
    ui.horizontal(|ui| for (label, v) in choices { if ui.selectable_label(*value == *v, *label).clicked() { *value = *v; } });
}

/// A slider with its label and value; a double-click puts it back to its default. True when it moved.
fn slider(ui: &mut egui::Ui, label: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, default: f32, unit: &str) -> bool {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(90.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| { ui.set_min_width(90.0); ui.label(label) });
        let r = ui.add(egui::Slider::new(value, range).suffix(unit).step_by(1.0).fixed_decimals(0));
        if r.double_clicked() { *value = default; }
        r.changed() || r.double_clicked()
    }).inner
}

/// A small window in a theme's own colours (its ground, sidebar, list and a selected row) and its name.
fn theme_card(ui: &mut egui::Ui, t: &theme::Theme, on: bool, accent: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(116.0, 78.0), egui::Sense::click());
    let p = ui.painter();
    let r = egui::CornerRadius::same(t.radius.min(8.0) as u8);
    let win = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), 56.0));
    let opaque = |c: Color32| if c.a() == 0 || c.a() == 255 { c } else { let un = |v: u8| (v as u16 * 255 / c.a() as u16).min(255) as u8; Color32::from_rgb(un(c.r()), un(c.g()), un(c.b())) };
    p.rect_filled(win, r, opaque(t.window));
    let side = if t.side[0] != Color32::TRANSPARENT && t.side[0].a() == 255 { t.side[0] } else { t.sidebar };
    p.rect_filled(egui::Rect::from_min_size(win.min + egui::vec2(4.0, 4.0), egui::vec2(28.0, 48.0)), egui::CornerRadius::same(3), side);
    let list = egui::Rect::from_min_max(win.min + egui::vec2(36.0, 4.0), win.max - egui::vec2(4.0, 4.0));
    p.rect_filled(list, egui::CornerRadius::same(3), opaque(if t.own_field { t.field } else { t.pane }));
    for (i, y) in [6.0, 26.0, 36.0].into_iter().enumerate() {
        let line = egui::Rect::from_min_size(list.min + egui::vec2(4.0, y), egui::vec2(list.width() - 8.0, 7.0));
        if i == 0 { p.rect_filled(line, egui::CornerRadius::same(2), if t.id == "default" { accent } else { t.accent }); }
        else { p.rect_filled(egui::Rect::from_min_size(line.min, egui::vec2(line.width() * 0.6, 4.0)), egui::CornerRadius::same(1), theme::over(t.fg, 0x70)); }
    }
    p.rect_stroke(win, r, egui::Stroke::new(if on { 2.0_f32 } else { 1.0 }, if on { ui.visuals().selection.stroke.color } else { theme::over(Color32::GRAY, 0x60) }), egui::StrokeKind::Outside);
    p.text(egui::pos2(rect.center().x, rect.bottom() - 9.0), Align2::CENTER_CENTER, t.name, theme::ui_font(11.0), ui.visuals().text_color());
    resp
}

fn settings(app: &mut App, d: &mut Dialogs, ctx: &egui::Context) {
    let th = app.th.clone();
    let look = |s: &crate::settings::Settings| (s.theme.clone(), s.accent.clone(), s.accent_strength, s.backdrop, s.opacity, s.tip_delay, s.animations);
    let before = look(&app.s);
    let before_files = (app.s.show_hidden, app.s.dots_hidden, app.s.shortcuts_with_folders, app.s.text_scale);
    let mut reset: Option<(Vec<Group>, &str)> = None;
    let mut sister: Option<&str> = None;
    let mut open = true;
    let test_copy = crate::test_copy();
    window("Settings").open(&mut open).resizable(false).show(ctx, |ui| {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(160.0);
                for (i, (glyph, name)) in PAGES.iter().enumerate() {
                    let on = d.settings_page == i;
                    let (r, resp) = ui.allocate_exact_size(egui::vec2(160.0, 30.0), egui::Sense::click());
                    let p = ui.painter();
                    if on || resp.hovered() { p.rect_filled(r, egui::CornerRadius::same(6), if on { th.accent_a(90) } else { th.veil(0x10) }); }
                    p.text(egui::pos2(r.left() + 20.0, r.center().y), Align2::CENTER_CENTER, glyph, theme::icons(14.0), if on { th.fg } else { th.dim });
                    p.text(egui::pos2(r.left() + 38.0, r.center().y), Align2::LEFT_CENTER, *name, if on { theme::semibold(12.5) } else { theme::ui_font(12.5) }, th.fg);
                    if resp.clicked() { d.settings_page = i; }
                }
            });
            ui.separator();
            ui.vertical(|ui| egui::ScrollArea::vertical().min_scrolled_height((ctx.screen_rect().height() * 0.72).min(620.0)).max_height(ctx.screen_rect().height() * 0.72).show(ui, |ui| {
                ui.set_width(500.0);
                let s = &mut app.s;
                match d.settings_page {
                    0 => {
                        card(ui, &th, "Theme", None, |ui| {
                            ui.horizontal_wrapped(|ui| for t in theme::all() {
                                if theme_card(ui, &t, s.theme == t.id, theme::hex(&s.accent)).clicked() && s.theme != t.id { s.theme = t.id.to_string(); s.accent = "#4C8DFF".into(); }
                            });
                            hint(ui, &th, "The colours, corners and font of the window. The classic themes are opaque, so Backdrop and Opacity apply to File Labs and macOS 27 only. Each theme brings its accent colour until you pick one below.");
                        });
                        let mut r = false;
                        card(ui, &th, "Appearance", Some(&mut r), |ui| {
                            hint(ui, &th, "Double-click a slider to put it back to its default.");
                            let see_through = !theme::by_id(&s.theme).solid;
                            ui.label("Backdrop");
                            ui.add_enabled_ui(see_through, |ui| segs(ui, &mut s.backdrop, &[("Blur", 3), ("Tint", 2), ("Solid", 1)]));
                            hint(ui, &th, "Blur: frosted acrylic of whatever is behind the window. Tint: the wallpaper's colour, no blur. Solid: no transparency. Blur strength is set by Windows.");
                            ui.add_enabled_ui(see_through && s.backdrop != 1, |ui| slider(ui, "Opacity", &mut s.opacity, 30.0..=100.0, 70.0, "%"));
                            hint(ui, &th, "How dark the layer over the backdrop is. Stops at 30% so text stays readable on bright wallpapers.");

                            ui.label("Background image");
                            ui.horizontal(|ui| {
                                if ui.button("Choose…").clicked() {
                                    let (owner, bg) = (app.hwnd, app.bg.clone());
                                    std::thread::spawn(move || { shell::com_init_sta(); if let Some(p) = shell::pick_picture(owner, "Background image") { bg.send(Msg::Picked(p.to_string_lossy().into_owned())); } });
                                }
                                if ui.add_enabled(!s.bg_image.is_empty(), egui::Button::new("None")).clicked() { s.bg_image.clear(); }
                                if !s.bg_image.is_empty() { ui.label(dim(name_of(&s.bg_image), &th)).on_hover_text(&s.bg_image); }
                            });
                            ui.add_enabled_ui(!s.bg_image.is_empty(), |ui| {
                                slider(ui, "Strength", &mut s.bg_opacity, 5.0..=100.0, 40.0, "%");
                                slider(ui, "Blur", &mut s.bg_blur, 0.0..=40.0, 0.0, " px");
                                slider(ui, "Brightness", &mut s.bg_bright, -100.0..=100.0, 0.0, "");
                            });
                            hint(ui, &th, "A picture behind the panes, cropped to fill the window. Strength is how much of it shows, Blur softens it, Brightness darkens or lightens it. A darker, softer picture keeps the lists readable.");

                            ui.label("Accent colour");
                            ui.horizontal(|ui| {
                                for c in PALETTE {
                                    let (r, resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
                                    ui.painter().circle_filled(r.center(), 9.0, theme::hex(c));
                                    if s.accent.eq_ignore_ascii_case(c) { ui.painter().circle_stroke(r.center(), 10.5, egui::Stroke::new(1.5_f32, th.fg)); }
                                    if resp.on_hover_text(c).clicked() { s.accent = c.into(); }
                                }
                                // any colour: hue, saturation and brightness in egui's own picker
                                let mut rgb = { let c = theme::hex(&s.accent); [c.r(), c.g(), c.b()] };
                                if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).on_hover_text("Any colour").changed() { s.accent = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]); }
                                let id = egui::Id::new("accenthex");
                                let mut text = ui.data(|m| m.get_temp::<String>(id)).unwrap_or_else(|| s.accent.clone());
                                let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(72.0).hint_text("#RRGGBB")).on_hover_text("Any colour as #RRGGBB, then Enter");
                                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                    let t = text.trim().to_uppercase();
                                    let t = if t.starts_with('#') { t } else { format!("#{t}") };
                                    if t.len() == 7 && t[1..].chars().all(|c| c.is_ascii_hexdigit()) { s.accent = t; }
                                }
                                if r.has_focus() { ui.data_mut(|m| m.insert_temp(id, text)); } else { ui.data_mut(|m| m.remove::<String>(id)); }
                            });
                            hint(ui, &th, "Used for the selection, the drive bars, the progress bars and the active pane's edge.");
                            let mut k = s.accent_strength * 100.0;
                            if slider(ui, "Strength", &mut k, 30.0..=250.0, 100.0, "%") { s.accent_strength = k / 100.0; }
                            hint(ui, &th, "How strongly the accent tints the selected rows and the pane edge. Higher is bolder, lower is washed out.");
                        });
                        if r { reset = Some((vec![Group::Appearance], "Reset Appearance to its defaults? The settings on the Appearance and Layout and motion pages change, the theme included.")); }
                    }
                    1 => {
                        card(ui, &th, "Layout", None, |ui| {
                            ui.label("Row height");
                            segs(ui, &mut s.row_pad, &[("Compact", 1.0), ("Normal", 3.0), ("Roomy", 6.0)]);
                            hint(ui, &th, "How much room each row takes in Details and List. Compact fits more on screen.");
                            ui.label("Text size");
                            segs(ui, &mut s.text_scale, &[("100%", 1.0), ("115%", 1.15), ("130%", 1.3), ("150%", 1.5)]);
                            hint(ui, &th, "Makes the whole window larger, text, icons and rows together, on top of Windows' own scaling.");
                            for (i, name) in ["Sidebar", "Tabs", "Path bar", "File list"].into_iter().enumerate() {
                                let mut pct = (s.scale[i] * 100.0).round();
                                if slider(ui, name, &mut pct, 80.0..=150.0, 100.0, "%") { s.scale[i] = (pct / 5.0).round() * 5.0 / 100.0; }
                            }
                            hint(ui, &th, "Each area on its own, on top of the size above: a bigger file list with a compact sidebar, for example.");
                            ui.checkbox(&mut s.single_pane, "One pane");
                            hint(ui, &th, "Hides the right pane, Explorer style. Ctrl+P (or its key at the bottom) switches. Ctrl+F5 and F6 then ask where to copy or move.");
                            ui.checkbox(&mut s.close_empty_pane, "Close the second pane with its last tab");
                            hint(ui, &th, "Closing the right pane's last tab (its x, Ctrl+W or a middle click) hides the pane, as Ctrl+P does; Ctrl+P brings it back. Off: a pane's last tab can't be closed.");
                            let mut cards = s.stats > 0;
                            if ui.checkbox(&mut cards, "Summary cards below the panes").changed() { s.stats = if cards { 2 } else { 0 }; }
                            let mut compact = s.stats == 1;
                            ui.add_enabled_ui(s.stats > 0, |ui| ui.horizontal(|ui| { ui.add_space(22.0); if ui.checkbox(&mut compact, "Compact: one line each").changed() { s.stats = if compact { 1 } else { 2 }; } }));
                            hint(ui, &th, "The drive, the folder and the selection. Compact keeps the figures and drops the icons, bars and second lines; off gives the panes the whole height.");
                            ui.checkbox(&mut s.age_badges, "Age badge in the Modified column");
                            hint(ui, &th, "The coloured badge before the date (5d, 2mo). Off: only the date, and the colour stays on the stripe at the start of each row.");
                            ui.label("In the sidebar");
                            ui.horizontal_wrapped(|ui| {
                                let parts = [("quick", "Quick access"), ("favorites", "Favorites"), ("drives", "Drives"), ("tree", "Folders")].map(|(k, t)| (k.to_string(), t.to_string()));
                                for (key, title) in parts.into_iter().chain(app.favorites.iter().map(|f| (f.name.clone(), f.name.clone()))) {
                                    let mut on = !s.sidebar_hidden.contains(&key);
                                    if ui.checkbox(&mut on, title).changed() { if on { s.sidebar_hidden.remove(&key); } else { s.sidebar_hidden.insert(key); } }
                                }
                            });
                            hint(ui, &th, "Untick a whole section, or single places in Favorites, to leave them out of the sidebar.");
                        });
                        card(ui, &th, "Motion", None, |ui| {
                            ui.checkbox(&mut s.animations, "Animations");
                            hint(ui, &th, "Short fades when menus and sections open. Off means everything switches instantly.");
                            ui.checkbox(&mut s.smooth_scroll, "Smooth scrolling");
                            hint(ui, &th, "The mouse wheel glides the file list instead of jumping a few rows at a time.");
                            ui.checkbox(&mut s.autoscroll, "Middle-click autoscroll");
                            hint(ui, &th, "A middle click on the list's empty space puts a round marker there, as in a browser: move the mouse away from it and the list scrolls that way, faster the further you go. A left or middle click stops it, and so does letting go if you held the button down. A middle click on a folder still opens it in a new tab. The lists here scroll only up and down.");
                        });
                    }
                    2 => {
                        let mut r = false;
                        card(ui, &th, "Files", Some(&mut r), |ui| {
                            ui.checkbox(&mut s.show_hidden, "Show hidden files");
                            hint(ui, &th, "Also Ctrl+H.");
                            ui.checkbox(&mut s.dots_hidden, "Treat names starting with a dot as hidden");
                            hint(ui, &th, "Files and folders like .git, .config or .bashrc, as on Linux and in a WSL home: hidden with the hidden files, shown with them by Ctrl+H.");
                            ui.checkbox(&mut s.shortcuts_with_folders, "Sort shortcuts to folders with the folders");
                            hint(ui, &th, "A shortcut that opens a folder is listed among the folders, at the top, instead of among the files.");
                            ui.checkbox(&mut s.internal_editor, "Open code and text files in the File Labs editor");
                            hint(ui, &th, "Enter or double-click on a .txt, .json, .py, .php, .html, .ps1 and every other code or text file opens it in the built-in editor. Off: it opens in the app Windows has for it. F4 always opens the built-in editor.");
                            ui.checkbox(&mut s.quicklook, "Space opens QuickLook");
                            hint(ui, &th, "For QuickLook users: when it is running, Space previews in QuickLook instead of Quick View, and the preview follows the selection. When it is not running, Quick View opens as usual.");
                            ui.checkbox(&mut s.item_tips, "Show details when hovering a file");
                            hint(ui, &th, "A tooltip with the full name, type, size and date, as in Explorer.");
                            let mut ms = s.tip_delay as f32;
                            ui.horizontal(|ui| {
                                ui.allocate_ui_with_layout(egui::vec2(90.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| { ui.set_min_width(90.0); ui.label("Tooltip delay") });
                                let r = ui.add(egui::Slider::new(&mut ms, 0.0..=3000.0).step_by(100.0).custom_formatter(|v, _| format!("{:.1} s", v / 1000.0)));
                                if r.double_clicked() { ms = 1500.0; }
                            });
                            s.tip_delay = ms as u32;
                            hint(ui, &th, "How long the pointer rests on something before its tooltip shows, for every tooltip in File Labs. 1.5 s unless you change it.");
                            ui.checkbox(&mut s.delete_sound, "Play a sound when deleting permanently");
                            hint(ui, &th, "Shift+Delete: the warning when it asks, and Windows' recycle sound when it deletes. Off: both are silent.");
                            ui.label("Search in subfolders stops after");
                            segs(ui, &mut s.search_limit, &[("1,000", 1_000), ("10,000", 10_000), ("100,000", 100_000), ("No limit", 0)]);
                            hint(ui, &th, "Results found when you press Enter in the filter box. When a search stops there, Enter again carries on from where it stopped.");
                            ui.label("Right-click menu");
                            segs(ui, &mut s.native_menu, &[("File Labs", false), ("Windows", true)]);
                            hint(ui, &th, "File Labs: a compact menu that matches the app. Windows: the full Explorer menu, with Send to, Open with and extensions like 7-Zip. The File Labs menu has a 'Windows menu…' item.");
                            ui.checkbox(&mut s.missing_apps, "Show items for our other apps that aren't installed");
                            hint(ui, &th, "Scan with SpaceScan, Add to Shelf, Add to Reel and Back up with Backup Labs. When the app isn't on this PC, the item opens its web page. Off: the item shows only once the app is installed.");
                            if ui.button("Forget the measured folder sizes").clicked() { app.passes.sizes.clear(); }
                            hint(ui, &th, "The sizes of folders measured so far, kept between starts. They are measured again as folders are opened.");
                        });
                        if r { reset = Some((vec![Group::Files], "Reset Files to its defaults? Only the settings in the Files card change.")); }
                    }
                    3 => {
                        let mut r = false;
                        card(ui, &th, "Transfers", Some(&mut r), |ui| {
                            ui.checkbox(&mut s.verify, "Verify copies after transfer");
                            hint(ui, &th, "Reads source and copy back and compares xxHash3 digests. Catches a disk or cable that dropped bytes, at the cost of a second full read. On a move, a source whose copy doesn't match is kept.");
                            ui.checkbox(&mut s.f5_copies, "F5 copies to the other pane");
                            hint(ui, &th, "As in Total Commander and other two-pane file managers. Ctrl+R then refreshes the list. Off: F5 refreshes, as in Explorer, and Ctrl+F5 copies.");
                            ui.checkbox(&mut s.parallel_copy, "Copy small files several at once");
                            hint(ui, &th, "Files under 16 MB go four at a time when both drives are SSDs or network shares, where a small file is mostly waiting. To or from a spinning disk they still go one by one, and big files always do.");
                            ui.label("Show copies and moves");
                            ui.horizontal(|ui| for (label, v) in [("Only the button", "button"), ("In their own window", "window"), ("Under the panes", "bottom")] {
                                if ui.selectable_label(s.transfers == v, label).clicked() { s.transfers = v.into(); }
                            });
                            hint(ui, &th, "Only the button: nothing opens, the Transfers button lights up in your accent colour while a copy or move runs, red if one failed; a click shows them all. Their own window: it opens with each copy or move, with the total speed and its chart. Under the panes: each transfer is a card below the file lists. A question (files already there) always opens the window, except under the panes, where it is on the card. Ctrl+Z takes the last transfer back.");
                            ui.checkbox(&mut s.transfers_close, "Close the window when everything is done");
                            hint(ui, &th, "Once every copy and move has finished, the window goes away by itself after a moment. It stays when something failed or a question waits for you.");
                        });
                        if r { reset = Some((vec![Group::Transfers], "Reset Transfers to its defaults? Only the settings in the Transfers card change.")); }
                    }
                    4 => card(ui, &th, "Windows integration", None, |ui| {
                        if test_copy { hint(ui, &th, "This is a test copy (FLR_PROFILE): it changes nothing in Windows, so these stay off."); }
                        let exe = crate::exe();
                        let mut default = shell::is_default_file_manager();
                        if ui.add_enabled(!test_copy, egui::Checkbox::new(&mut default, "Use File Labs Rust as the default file manager")).changed() {
                            shell::set_default_file_manager(default, &exe, s.take_win_e);
                            if let Some(h) = &app.host { h.hook_win_e(default && s.take_win_e); }
                        }
                        hint(ui, &th, "Opening a folder or drive (desktop, Start, other apps) and Win+E open File Labs Rust instead of File Explorer, or the File Labs that had them. Only your user account is changed, and switching this off gives them back. If you move FileLabsRs.exe, switch it off and on again.");
                        ui.horizontal(|ui| {
                            ui.add_space(22.0);
                            if ui.add_enabled(!test_copy && default, egui::Checkbox::new(&mut s.take_win_e, "Win+E opens File Labs Rust")).changed() {
                                shell::set_win_e(s.take_win_e, &exe);
                                if let Some(h) = &app.host { h.hook_win_e(s.take_win_e); }
                            }
                        });
                        ui.horizontal(|ui| { ui.add_space(22.0); hint(ui, &th, "Off: Win+E keeps opening File Explorer while folders still open here. On Windows 11 the key is caught while File Labs Rust runs (with Start with Windows, always)."); });
                        if ui.add_enabled(app.host.is_some(), egui::Checkbox::new(&mut s.close_to_tray, "Close to the notification area")).changed() {
                            if let Some(h) = &app.host { h.tray(s.close_to_tray); }
                            if !s.close_to_tray && !test_copy && shell::starts_with_windows() { shell::set_start_with_windows(false, &exe); }
                        }
                        hint(ui, &th, "Closing the window hides File Labs Rust next to the clock instead of quitting, so it opens again at once. Click its icon to bring it back; right-click the icon → Quit to really close.");
                        let mut start = shell::starts_with_windows();
                        ui.horizontal(|ui| {
                            ui.add_space(22.0);
                            if ui.add_enabled(!test_copy && app.host.is_some(), egui::Checkbox::new(&mut start, "Start with Windows, hidden next to the clock")).changed() {
                                shell::set_start_with_windows(start, &exe);
                                if start && !s.close_to_tray { s.close_to_tray = true; if let Some(h) = &app.host { h.tray(true); } }
                            }
                        });
                        ui.horizontal(|ui| { ui.add_space(22.0); hint(ui, &th, "Off unless you turn it on. File Labs Rust starts when you sign in and waits by the clock, so even the first window of the day opens at once; this also turns on Close to the notification area. It uses some memory while it waits."); });
                    }),
                    _ => {
                        card(ui, &th, "About", None, |ui| {
                            ui.label(dim(format!("File Labs Rust {} · Protagonist Labs\nA comparison build of File Labs, drawn with egui. Transfers run on the Ferry engine. Settings live in {}", crate::VERSION, s.dir.display()), &th));
                            if app.first_frame_ms > 0 { ui.label(dim(format!("This start: the window was drawn {} ms after launch.", app.first_frame_ms), &th)); }
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("What's new").clicked() { d.whats_new = true; }
                                ui.label(dim("Updates: this build has no update feed of its own; a new build replaces FileLabsRs.exe.", &th));
                            });
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(dim("Feedback:", &th));
                                if ui.link("feedback@protagonistlabs.app").clicked() { shell::open(Path::new("mailto:feedback@protagonistlabs.app?subject=File%20Labs%20Rust%20feedback")); }
                                ui.label(dim("·", &th));
                                if ui.link("Website").clicked() { shell::open(Path::new("https://protagonistlabs.app/filelabs/?utm_source=filelabs&utm_medium=app&utm_campaign=about")); }
                                ui.label(dim("·", &th));
                                if ui.link("More apps from Protagonist Labs").clicked() { shell::open(Path::new("https://protagonistlabs.app/?utm_source=filelabs&utm_medium=app&utm_campaign=more-apps")); }
                            });
                            ui.add_space(8.0);
                            ui.label(dim("Works with", &th));
                            let mut missing = 0;
                            for (id, name, has, would) in WORKS_WITH {
                                let installed = crate::ops::sister_installed(id);
                                if !installed { missing += 1; if missing > 3 { continue; } }
                                ui.horizontal_wrapped(|ui| {
                                    if ui.link(name).clicked() { if installed { sister = Some(id); } else { shell::open(Path::new(&crate::ops::sister_page(id))); } }
                                    ui.label(dim(format!("· {}", if installed { has } else { would }), &th));
                                });
                            }
                        });
                        card(ui, &th, "Defaults", None, |ui| {
                            if ui.button("Reset to defaults…").clicked() {
                                reset = Some((vec![Group::Appearance, Group::Files, Group::Transfers], "Reset every setting to its default? Appearance, Files and Transfers go back to how File Labs comes. Windows integration stays as it is, and so do your tabs, Quick access lists and folder sizes."));
                            }
                            hint(ui, &th, "Appearance, Files and Transfers go back to how File Labs comes, after you confirm. Windows integration stays as it is, and so do your tabs, Quick access lists and folder sizes. Each card's own Reset does just that card.");
                        });
                    }
                }
            }));
        });
    });
    d.settings = open;
    if let Some((groups, text)) = reset { d.confirm(text.to_string(), Confirmed::Reset(groups)); }
    if let Some(id) = sister { crate::ops::start_sister(id); }
    app.s.dirty = true;
    settings_changed(app, ctx, look(&app.s) != before, before_files);
}

/// What a change in Settings asks of the rest: the look again, the zoom, the lists read again.
pub fn settings_changed(app: &mut App, ctx: &egui::Context, look: bool, before: (bool, bool, bool, f32)) {
    if look { app.apply_look(ctx); }
    if app.s.text_scale != before.3 { ctx.set_zoom_factor(app.s.text_scale); }
    if (app.s.show_hidden, app.s.dots_hidden, app.s.shortcuts_with_folders) != (before.0, before.1, before.2) { app.bg.send(Msg::RefreshAll); }
}
