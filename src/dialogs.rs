//! The app's windows, as floating panels inside the main window: prompts, Transfers, Settings, Help, multi-rename,
//! duplicates, checksum, the Recycle Bin, the Drop bin, the editor.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, RichText};

use crate::entry::*;
use crate::pane::{Bg, Msg};
use crate::theme;
use crate::App;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ask { NewList, NewFile, SelectPattern(bool), Group, CopyTo(bool), ExtractTo }
pub enum Confirmed { Delete(Vec<PathBuf>), FromArchive { zip: String, inner: String, names: Vec<String> }, EmptyBin, BinDelete(Vec<String>) }

struct Prompt { ask: Ask, title: String, label: String, text: String, focus: bool, extra: usize }
struct MultiRename { dir: String, items: Vec<tools::rename::Item>, pattern: String, ext: String, find: String, replace: String, start: u32, step: u32, digits: u32 }
struct Dupes { progress: Arc<tools::dupes::Progress>, groups: Option<Vec<Vec<tools::dupes::DupFile>>>, checked: HashSet<PathBuf> }
struct Checksum { path: String, result: Option<Result<String, String>>, expect: String, cancel: Arc<AtomicBool>, percent: Arc<AtomicU64> }
struct Editor { path: String, text: String, saved: String, other: Option<(String, String)>, note: String }
struct Bin { items: Option<Vec<shell::BinItem>>, checked: HashSet<String> }

#[derive(Default)]
pub struct Dialogs {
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
    if let Some((text, _)) = &d.confirm {
        window("Delete").id(egui::Id::new("confirm")).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, -60.0]).show(ctx, |ui| {
            ui.label(text);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("Delete").color(Color32::WHITE)).fill(theme::hex("#C42B1C"))).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) { yes = Some(true); }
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
            egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| for job in jobs.iter().rev() {
                let s = job.snapshot();
                ui.label(RichText::new(&s.title).font(theme::semibold(12.5)));
                ui.label(dim(format!("to {}", s.dest.display()), &th));
                if !job.finished() {
                    let part = if s.total_bytes > 0 { s.done_bytes as f32 / s.total_bytes as f32 } else if s.total_files > 0 { s.done_files as f32 / s.total_files as f32 } else { 0.0 };
                    ui.add(egui::ProgressBar::new(part).show_percentage());
                    ui.label(dim(format!("{} of {}  ·  {} of {} files  ·  {}/s{}{}", fmt_size(s.done_bytes as i64), fmt_size(s.total_bytes as i64), s.done_files, s.total_files, fmt_size(s.speed as i64),
                        s.eta_secs.map(|e| format!("  ·  {}", eta(e))).unwrap_or_default(), if s.paused { "  ·  paused" } else { "" }), &th));
                    if !s.current.is_empty() { ui.label(dim(s.current.clone(), &th)); }
                    // the speed of the last minute and a half
                    if s.samples.len() > 2 {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::hover());
                        let top = s.samples.iter().cloned().fold(1.0f32, f32::max);
                        let pts: Vec<egui::Pos2> = s.samples.iter().enumerate().map(|(i, v)| egui::pos2(rect.left() + rect.width() * i as f32 / (s.samples.len() - 1) as f32, rect.bottom() - 2.0 - (rect.height() - 4.0) * v / top)).collect();
                        ui.painter().add(egui::Shape::line(pts, egui::Stroke::new(1.5_f32, th.accent)));
                    }
                    if s.phase == ferry::Phase::Conflicts {
                        ui.label(format!("{} already there. What should happen to them?", if s.conflicts == 1 { "1 file is".to_string() } else { format!("{} files are", s.conflicts) }));
                        for c in job.conflict_details().iter().take(4) {
                            ui.label(dim(format!("{}: {} {}  →  {} {}", c.name, fmt_size(c.source_size as i64), date_text(filetime_of(c.source_modified)), fmt_size(c.target_size as i64), date_text(filetime_of(c.target_modified))), &th));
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
                for e in s.errors.iter().take(6) { ui.colored_label(theme::hex("#F87171"), e); }
                for n in job.notes().iter().take(3) { ui.label(dim(n.clone(), &th)); }
                ui.separator();
            });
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

    // ---- Settings ----
    if d.settings {
        let mut open = true;
        window("Settings").open(&mut open).default_width(440.0).show(ctx, |ui| {
            let s = &mut app.s;
            let before = (s.theme.clone(), s.accent.clone(), s.text_scale, s.show_hidden, s.dots_hidden, s.shortcuts_with_folders);
            egui::ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
                ui.label(RichText::new("Appearance").font(theme::semibold(12.5)));
                egui::ComboBox::from_label("Theme").selected_text(th.name).show_ui(ui, |ui| for t in theme::all() { ui.selectable_value(&mut s.theme, t.id.to_string(), t.name); });
                ui.horizontal(|ui| {
                    ui.label("Accent");
                    for c in ["#4C8DFF", "#22C55E", "#F59E0B", "#EF4444", "#A855F7", "#EC4899", "#14B8A6"] {
                        let (r, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
                        ui.painter().circle_filled(r.center(), if s.accent == c { 9.0 } else { 7.0 }, theme::hex(c));
                        if resp.clicked() { s.accent = c.into(); }
                    }
                });
                ui.add(egui::Slider::new(&mut s.row_pad, 0.0..=8.0).text("Row height"));
                ui.add(egui::Slider::new(&mut s.text_scale, 0.8..=1.6).step_by(0.05).text("Text size"));
                ui.checkbox(&mut s.age_badges, "Age badges beside the date");
                ui.checkbox(&mut s.item_tips, "Tooltips on files");
                let mut cards = s.stats > 0;
                if ui.checkbox(&mut cards, "The three cards under the panes").changed() { s.stats = if cards { 2 } else { 0 }; }
                let mut compact = s.stats == 1;
                if s.stats > 0 && ui.checkbox(&mut compact, "Compact: the figures only, one line each").changed() { s.stats = if compact { 1 } else { 2 }; }
                ui.separator();
                ui.label(RichText::new("Panes").font(theme::semibold(12.5)));
                ui.checkbox(&mut s.single_pane, "One pane (Ctrl+P)");
                ui.checkbox(&mut s.preview, "Preview pane (Alt+P)");
                ui.checkbox(&mut s.close_empty_pane, "Closing the right pane's last tab leaves one pane");
                ui.label(RichText::new("Sidebar: what it shows").font(theme::ui_font(12.0)));
                ui.horizontal_wrapped(|ui| { // the sections, then the places in Favorites
                    let parts = [("quick", "Quick access"), ("favorites", "Favorites"), ("drives", "Drives"), ("tree", "Folders")].map(|(k, t)| (k.to_string(), t.to_string()));
                    for (key, title) in parts.into_iter().chain(app.favorites.iter().map(|f| (f.name.clone(), f.name.clone()))) {
                        let mut on = !s.sidebar_hidden.contains(&key);
                        if ui.checkbox(&mut on, title).changed() { if on { s.sidebar_hidden.remove(&key); } else { s.sidebar_hidden.insert(key); } }
                    }
                });
                ui.separator();
                ui.label(RichText::new("Files").font(theme::semibold(12.5)));
                ui.checkbox(&mut s.show_hidden, "Show hidden files (Ctrl+H)");
                ui.checkbox(&mut s.dots_hidden, "Treat names that start with a dot as hidden");
                ui.checkbox(&mut s.shortcuts_with_folders, "Sort shortcuts to folders with the folders");
                ui.checkbox(&mut s.f5_copies, "F5 copies to the other pane (Ctrl+R refreshes)");
                ui.checkbox(&mut s.internal_editor, "F4 opens the built-in editor");
                ui.checkbox(&mut s.native_menu, "Right-click opens Windows' own menu");
                ui.add(egui::Slider::new(&mut s.search_limit, 0..=100_000).text("Search pauses every N results (0 = never)"));
                ui.separator();
                ui.label(RichText::new("Copy and move").font(theme::semibold(12.5)));
                ui.checkbox(&mut s.verify, "Verify each file after copying");
                ui.checkbox(&mut s.parallel_copy, "Copy small files several at a time");
                ui.separator();
                if ui.button("Forget the measured folder sizes").clicked() { app.passes.sizes.clear(); }
                ui.label(dim("Not in this comparison build: default file manager and Win+E, the open/save dialog hook, the updater.", &th));
            });
            s.dirty = true;
            if (s.theme.clone(), s.accent.clone()) != (before.0, before.1) {
                let mut t = theme::by_id(&s.theme);
                if s.theme == "default" { t.accent = theme::hex(&s.accent); } // the other themes keep their own accent
                if t.mono != app.th.mono || t.font != app.th.font { theme::install_fonts(ctx, &t, app.full_fonts); }
                theme::apply(ctx, &t);
                crate::chrome::backdrop(app.hwnd, &t);
                app.th = t;
            }
            if s.text_scale != before.2 && !ui.input(|i| i.pointer.any_down()) { ctx.set_zoom_factor(s.text_scale); }
            if (s.show_hidden, s.dots_hidden, s.shortcuts_with_folders) != (before.3, before.4, before.5) { app.bg.send(Msg::RefreshAll); }
        });
        d.settings = open;
    }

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
