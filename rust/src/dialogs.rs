//! The app's windows, each a Windows window of its own as in File Labs: prompts, Transfers, Settings, Help, What's new,
//! multi-rename, New file, duplicates, checksum, the Recycle Bin, History, the editor.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, RichText};

use crate::entry::*;
use crate::pane::{Bg, Msg};
use crate::settings::Group;
use crate::theme;
use crate::App;

mod editor;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ask { NewFolder, NewList, RenameList, NewFile, SelectPattern(bool), Group, CopyTo(bool), ExtractTo, Regex, Contains, Size, Dates }
pub enum Confirmed { Delete(Vec<PathBuf>), Recycle(Vec<PathBuf>), Gather(Vec<PathBuf>, String), FromArchive { zip: String, inner: String, names: Vec<String> }, Reset(Vec<Group>), DeleteList(usize), BinDelete(Vec<String>), EmptyBin(isize) }

struct Prompt { ask: Ask, title: String, label: String, text: String, focus: bool, two: Option<Two> }
/// PromptDialog.Fields: two labelled boxes (the first is `text`), each with unit buttons when it has them, and what's wrong
/// with them under them while the window stays open.
struct Two { label: &'static str, text: String, first: &'static str, units: Option<[usize; 2]>, error: String }
struct MultiRename { dir: String, items: Vec<tools::rename::Item>, pattern: String, ext: String, find: String, replace: String, start: String, focus: bool,
    plan: Option<(String, Vec<tools::rename::Plan>)>, typed: Option<(String, std::time::Instant)> } // the preview and what it was made for; what was typed last, and when
struct NewFile { pick: usize, name: String, focus: bool, cancel: bool }
pub struct Dupes {
    roots: Vec<PathBuf>, subfolders: bool, by: tools::dupes::Match,
    progress: Arc<tools::dupes::Progress>, groups: Option<Vec<Vec<tools::dupes::DupFile>>>, stopped: bool,
    checked: HashSet<PathBuf>, anchor: Option<usize>, status: String, notice: Option<String>, // Keep at least one copy of each
}
struct Checksum { path: String, result: Option<Result<String, String>>, shown: bool, cancel: Arc<AtomicBool>, percent: Arc<AtomicU64> }
struct Bin { items: Option<Vec<shell::BinItem>>, checked: HashSet<String>, anchor: Option<usize>, status: String,
    band: Option<(egui::Pos2, HashSet<String>, bool)> } // a rectangle being dragged: where from, what Ctrl kept, past the drag distance yet

impl Dupes {
    /// Files deleted or moved away (from here or anywhere) leave the list; a group left with one file goes too.
    pub fn prune(&mut self) {
        let Some(groups) = &mut self.groups else { return };
        let before: usize = groups.iter().map(|g| g.len()).sum();
        for g in groups.iter_mut() { g.retain(|f| f.path.exists()); }
        groups.retain(|g| g.len() > 1);
        self.checked.retain(|p| p.exists());
        let gone = before - groups.iter().map(|g| g.len()).sum::<usize>();
        if gone > 0 { self.status = format!("{gone} file{} removed from here", if gone == 1 { "" } else { "s" }); }
    }

    /// A search from the start, on a thread of its own: the one running stops.
    fn search(&mut self, hidden: bool, bg: &Bg) {
        self.progress.stop.store(true, Relaxed);
        let progress = Arc::new(tools::dupes::Progress::default());
        (self.progress, self.groups, self.stopped, self.status) = (progress.clone(), None, false, String::new());
        self.checked.clear();
        let (roots, sub, by, bg) = (self.roots.clone(), self.subfolders, self.by, bg.clone());
        std::thread::spawn(move || {
            shell::com_init_sta();
            let groups = tools::dupes::find_duplicates(&roots, sub, hidden, by, &progress, &|p| shell::shortcut_target(p).map(|(t, _)| t));
            if !progress.stop.load(Relaxed) { bg.send(Msg::Dupes(groups)); }
        });
    }
    /// The selection, unless it takes every copy of something: one always stays.
    fn chosen(&mut self) -> Option<Vec<PathBuf>> {
        if self.checked.is_empty() { self.status = "Select the copies to remove first, or use Select extra copies.".into(); return None; }
        let whole = self.groups.iter().flatten().filter(|g| g.iter().all(|f| self.checked.contains(&f.path))).count();
        if whole > 0 { self.notice = Some(format!("Every copy is selected in {whole} group{}. Leave one of them out of the selection, or use Select extra copies.", if whole == 1 { "" } else { "s" })); return None; }
        Some(self.checked.iter().cloned().collect())
    }
    /// Where a file is, under the place it was found in; with several places, that place's name first.
    fn folder_of(&self, dir: &Path) -> String {
        let d = dir.to_string_lossy().to_lowercase();
        let root = self.roots.iter().filter(|r| d.starts_with(r.to_string_lossy().trim_end_matches('\\').to_lowercase().as_str())).max_by_key(|r| r.as_os_str().len()).unwrap_or(&self.roots[0]);
        let rel = dir.strip_prefix(root).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        if self.roots.len() == 1 { return if rel.is_empty() { "(this folder)".into() } else { rel }; }
        let name = name_of(&root.to_string_lossy());
        let name = if name.is_empty() { root.to_string_lossy().into_owned() } else { name };
        if rel.is_empty() { name } else { format!("{name}\\{rel}") }
    }
}

#[derive(Default)]
pub struct Dialogs {
    pub gather_ok: bool, // a move from many folders into one was confirmed
    pub settings_win: SettingsWin,
    pub settings: bool, pub help: bool, pub whats_new: bool, pub history: bool, pub history_at: egui::Pos2, pub transfers: bool, pub dropbin: bool,
    pub messages: std::collections::VecDeque<(&'static str, String)>, // errors, one box at a time
    pub update_note: Option<(crate::update::Release, Option<String>)>, // for the sidebar's bar: available, or why the download failed
    pub not_installed: bool,                                       // said in the sidebar's update bar
    pub bar_h: f32,                                                // that bar's height, as last drawn
    pub question_up: Option<String>,                               // the question drawn inside the main window
    question_at: egui::Vec2,                                       // how far it was dragged from the middle
    asked_from: Option<egui::ViewportId>,                          // the window to give the keyboard back to
    prompt: Option<Prompt>, confirm: Option<(String, Confirmed)>, rename: Option<MultiRename>, pub dupes: Option<Dupes>,
    checksum: Option<Checksum>, pub editor: Option<editor::Editor>, bin: Option<Bin>, newfile: Option<NewFile>, types: Vec<tools::newfile::NewType>,
    pub(crate) wins: HashMap<&'static str, Win>, help_find: String, help_q: String, help_focus: bool, wn_on: usize, chart: Vec<(f64, Vec<(u64, f64)>)>, chart_peak: f64, banners: HashMap<String, Option<egui::TextureHandle>>,
}

impl Dialogs {
    pub fn ask(&mut self, ask: Ask, title: &str, label: &str, initial: &str) {
        if ask == Ask::NewFile { // a window of its own: the types, then the name
            if self.types.is_empty() { self.types = tools::newfile::types(); }
            let first = self.types.first().map(|t| format!("New {}{}", t.label, t.ext)).unwrap_or_else(|| initial.to_string());
            self.newfile = Some(NewFile { pick: 0, name: first, focus: true, cancel: false });
            return;
        }
        self.prompt = Some(Prompt { ask, title: title.into(), label: label.into(), text: initial.into(), focus: true, two: None });
    }
    /// The Custom size and Custom dates windows: `hint` above, two boxes.
    pub fn ask_two(&mut self, ask: Ask, title: &str, hint: &str, labels: [&'static str; 2], texts: [String; 2], units: Option<[usize; 2]>) {
        let [a, b] = texts;
        self.prompt = Some(Prompt { ask, title: title.into(), label: hint.into(), text: a, focus: true, two: Some(Two { label: labels[1], text: b, first: labels[0], units, error: String::new() }) });
    }
    pub fn confirm(&mut self, text: String, what: Confirmed) { self.confirm = Some((text, what)); }
    pub fn open_multi_rename(&mut self, dir: &str, items: Vec<tools::rename::Item>) {
        self.rename = Some(MultiRename { dir: dir.into(), items, pattern: "[N]".into(), ext: "[E]".into(), find: String::new(), replace: String::new(), start: "1".into(), focus: true, plan: None, typed: None });
    }
    pub fn open_dupes(&mut self, roots: Vec<PathBuf>, hidden: bool, bg: &Bg) {
        let mut roots = roots;
        roots.dedup_by(|a, b| a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()));
        let mut du = Dupes { roots, subfolders: false, by: Default::default(), progress: Default::default(), groups: None, stopped: false, checked: HashSet::new(), anchor: None, status: String::new(), notice: None };
        du.search(hidden, bg);
        self.dupes = Some(du);
    }
    /// The self-test's hand: every copy of every group ticked, then Delete pressed.
    pub fn dupes_all(&mut self) { if let Some(d) = &mut self.dupes { d.checked = d.groups.iter().flatten().flatten().map(|f| f.path.clone()).collect(); let _ = d.chosen(); } }
    pub fn dupes_done(&mut self, groups: Vec<Vec<tools::dupes::DupFile>>) { if let Some(d) = &mut self.dupes { d.checked.retain(|p| groups.iter().flatten().any(|f| &f.path == p)); d.groups = Some(groups); } }
    pub fn open_checksum(&mut self, path: &str, bg: &Bg) {
        let (cancel, percent) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
        self.checksum = Some(Checksum { path: path.into(), result: None, shown: false, cancel: cancel.clone(), percent: percent.clone() });
        let (bg, path) = (bg.clone(), path.to_string());
        std::thread::spawn(move || {
            let ctx = bg.ctx.clone();
            let r = tools::checksum::sha256(Path::new(&path), &|done, total| { percent.store(if total == 0 { 100 } else { done * 100 / total }, Relaxed); ctx.request_repaint(); }, &cancel);
            if let Some(result) = match r { Ok(Some(hex)) => Some(Ok(hex)), Ok(None) => None, Err(e) => Some(Err(e.to_string())) } { bg.send(Msg::Hash { path, result }); }
        });
    }
    pub fn hash_done(&mut self, path: String, result: Result<String, String>) { if let Some(c) = &mut self.checksum { if c.path == path { c.result = Some(result); } } }
    /// The editor (F4): the file in a tab of its own; with `other`, the two compared side by side.
    pub fn open_editor(&mut self, path: &str, other: Option<&str>) {
        let e = self.editor.get_or_insert_with(|| editor::Editor::new(path));
        match other { Some(o) => e.compare(path, o), None => e.open(path) }
    }
    pub fn open_bin(&mut self, bg: &Bg) {
        self.bin = Some(Bin { items: None, checked: HashSet::new(), anchor: None, status: String::new(), band: None });
        let bg = bg.clone();
        std::thread::spawn(move || bg.send(Msg::Bin(shell::bin_list())));
    }
    pub fn bin_loaded(&mut self, mut items: Vec<shell::BinItem>) { if let Some(b) = &mut self.bin { items.sort_by(|a, b| b.deleted.cmp(&a.deleted)); b.checked.retain(|id| items.iter().any(|i| &i.id == id)); b.items = Some(items); } }
    pub fn bin_status(&mut self, text: String) { if let Some(b) = &mut self.bin { b.status = text; } }

    /// The windows that are open, in words (for the self-test's log).
    pub fn describe(&self) -> String {
        let mut open: Vec<String> = [("settings", self.settings), ("help", self.help), ("whatsnew", self.whats_new), ("history", self.history), ("transfers", self.transfers), ("dropbin", self.dropbin), ("newfile", self.newfile.is_some())]
            .iter().filter(|x| x.1).map(|x| x.0.to_string()).collect();
        if let Some(p) = &self.prompt { open.push(format!("prompt[{}: {}]", p.title, p.text)); }
        if let Some((text, _)) = &self.confirm { open.push(format!("confirm[{text}]")); }
        if let Some((title, text)) = self.messages.front() { open.push(format!("message[{title}: {text}]")); }
        if let Some((r, e)) = &self.update_note { open.push(format!("bar[{} {e:?}]", r.version)); }
        if let Some(r) = &self.rename { open.push(format!("multirename[{}]", r.items.len())); }
        if let Some(d) = &self.dupes { open.push(format!("dupes[{}]", d.groups.as_ref().map(|g| format!("{} groups", g.len())).unwrap_or("scanning".into()))); }
        if let Some(c) = &self.checksum { open.push(format!("checksum[{:?}]", c.result)); }
        if let Some(e) = &self.editor { open.push(e.describe()); }
        if let Some(b) = &self.bin { open.push(format!("bin[{:?} items, {} selected]", b.items.as_ref().map(|i| i.len()), b.checked.len())); }
        open.join(" ")
    }

    /// A window that owns the keyboard is open: the file list takes no keys.
    pub fn modal(&self) -> bool { self.prompt.is_some() || self.confirm.is_some() || !self.messages.is_empty() || self.rename.is_some() || self.newfile.is_some() || self.checksum.is_some() }

    /// Esc: closes the window on top; false when there was none.
    pub fn close_top(&mut self) -> bool {
        if self.messages.pop_front().is_some() { return true; }
        if self.prompt.take().is_some() || self.confirm.take().is_some() || self.rename.take().is_some() || self.newfile.take().is_some() { return true; }
        if let Some(c) = self.checksum.take() { c.cancel.store(true, Relaxed); return true; }
        if let Some(d) = self.dupes.take() { d.progress.stop.store(true, Relaxed); return true; }
        if self.editor.as_ref().is_some_and(|e| !e.dirty()) { if let Some(e) = self.editor.take() { e.remember(); } return true; }
        for flag in [&mut self.history, &mut self.whats_new, &mut self.help, &mut self.settings, &mut self.transfers] { if *flag { *flag = false; return true; } }
        self.bin.take().is_some()
    }
}

fn dim(text: impl Into<String>, th: &theme::Theme) -> RichText { RichText::new(text).color(th.dim).font(theme::ui_font(11.5)) }
/// Time to go, as File Labs says it: "under a minute left", "8 min left", "1 h 8 min left".
fn eta(secs: f64) -> String {
    if !(secs >= 60.0) { return "under a minute left".into(); }
    if secs > 360000.0 { return "more than 100 h left".into(); } // a transfer that has all but stopped
    let m = (secs / 60.0).ceil() as u64;
    if m < 60 { format!("{m} min left") } else if m % 60 == 0 { format!("{} h left", m / 60) } else { format!("{} h {} min left", m / 60, m % 60) }
}

// ---- File Labs' windows are Windows windows of their own, each over the main one, not panels inside it ----

/// Where one of them is, and the look its backdrop was last set for.
#[derive(Default)]
pub struct Win { pub(crate) hwnd: isize, center: Option<egui::Pos2>, room: Option<egui::Vec2>, h: f32, look: Option<(String, i32, String)> }

/// What every one of them takes from the app: the theme, and the backdrop behind it.
pub(crate) struct Look { th: theme::Theme, kind: u32, key: (String, i32, String), main: isize }
impl Look { pub(crate) fn of(app: &App) -> Look { Look { th: app.th.clone(), kind: theme::backdrop_kind(&app.th, &app.s), key: (app.s.theme.clone(), app.s.backdrop, app.s.accent.clone()), main: app.hwnd } } }

/// One of File Labs' windows, drawn by `body`: centred on the main window where it opens, the theme's backdrop behind it
/// and its tint over that, `pad` inside. A height of 0 makes it as tall as what it holds (WPF's SizeToContent); `min`
/// makes it resizable. False once it was closed, by its close box or Esc.
#[allow(clippy::too_many_arguments)]
pub(crate) fn os_window(ctx: &egui::Context, wins: &mut HashMap<&'static str, Win>, look: &Look, key: &'static str, title: &str,
             size: [f32; 2], min: Option<[f32; 2]>, pad: egui::Margin, body: impl FnOnce(&mut egui::Ui)) -> bool {
    let win = wins.entry(key).or_default();
    let center = *win.center.get_or_insert_with(|| ctx.input(|i| i.viewport().outer_rect).map(|r| r.center()).unwrap_or(egui::pos2(800.0, 500.0)));
    // no bigger than the screen it opens on, or its title bar and its buttons are out of reach (1080p at 150%)
    let room = *win.room.get_or_insert_with(|| ctx.input(|i| i.viewport().monitor_size).map_or(egui::Vec2::INFINITY, |m| m - egui::vec2(40.0, 80.0)));
    let size = [size[0].min(room.x), size[1].min(room.y - TITLE_H)];
    let fit = size[1] == 0.0;
    let h = if !fit { size[1] + TITLE_H } else if win.h > 0.0 { win.h } else { 160.0 };
    let mut b = egui::ViewportBuilder::default().with_title(title).with_inner_size([size[0], h]).with_position(center - egui::vec2(size[0], h) / 2.0)
        .with_transparent(true).with_resizable(min.is_some()).with_decorations(false).with_icon(crate::icon());
    if let Some(m) = min { b = b.with_min_inner_size(m); }
    if std::env::var("FLR_NOACTIVATE").is_ok() { b = b.with_active(false); }
    let (mut open, mut body) = (true, Some(body));
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(key), b, |ctx, _| {
        if ctx.input(|i| i.viewport().close_requested() || !["editor", "dupes"].contains(&key) && i.key_pressed(egui::Key::Escape)) { open = false; }
        if win.hwnd == 0 {
            win.hwnd = crate::chrome::own_window(title, look.main);
            crate::chrome::hide_system_caption(win.hwnd);
            if ["prompt", "confirm", "message", "checksum", "editor-ask", "dupes-notice"].contains(&key) { shell::set_owner(win.hwnd, look.main); }
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(look.th.window)).show(ctx, |ui| { title_bar(ui, &look.th, title, min.is_some()); egui::Frame::NONE.inner_margin(pad).show(ui, |ui| {
            if !fit { ui.set_min_size(ui.available_size()); }
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            ui.spacing_mut().scroll = egui::style::ScrollStyle { bar_width: 6.0, floating: false, bar_inner_margin: 2.0, bar_outer_margin: 2.0, ..egui::style::ScrollStyle::solid() };
            // as tall as it needs: laid out without the window's height as a limit, then the window takes that height
            let room = if fit { egui::Rect::from_min_size(ui.max_rect().min, egui::vec2(ui.max_rect().width(), 4000.0)) } else { ui.max_rect() };
            let used = ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| if let Some(b) = body.take() { b(ui) }).response.rect.height();
            let want = (used + pad.sum().y + TITLE_H).ceil();
            if fit && (want - win.h).abs() > 0.5 { win.h = want; ctx.request_repaint(); }
        }); });
        if min.is_some() { crate::chrome::resize_edges(ctx, ctx.input(|i| i.viewport().maximized.unwrap_or(false))); }
    });
    if win.hwnd != 0 && win.look.as_ref() != Some(&look.key) { crate::chrome::backdrop(win.hwnd, look.kind, &look.th); win.look = Some(look.key.clone()); }
    if !open { wins.remove(key); }
    open
}

const TITLE_H: f32 = 32.0;

/// The title bar of File Labs' own windows, in the theme: the name, drag to move, and the buttons. Close asks the window
/// to close, as its close box did, so a window with unsaved work still gets its say.
fn title_bar(ui: &mut egui::Ui, th: &theme::Theme, title: &str, resizable: bool) {
    use egui::ViewportCommand as V;
    let ctx = ui.ctx().clone();
    let (bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), TITLE_H), egui::Sense::hover());
    let hold = ui.interact(bar, egui::Id::new("own-title"), egui::Sense::click_and_drag());
    let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    if resizable && hold.double_clicked() { ctx.send_viewport_cmd(V::Maximized(!max)); }
    else if hold.drag_started() { ctx.send_viewport_cmd(V::StartDrag); }
    let mut job = egui::text::LayoutJob::simple_singleline(title.to_string(), theme::ui_font(12.0), th.fg);
    job.wrap = egui::text::TextWrapping::truncate_at_width(bar.width() - if resizable { 150.0 } else { 60.0 });
    let g = ui.painter().layout_job(job);
    ui.painter().galley(egui::pos2(bar.left() + 14.0, bar.center().y - g.size().y / 2.0), g, th.fg);
    let mut x = bar.right() - 4.0;
    let mut button = |ui: &mut egui::Ui, sign: char, name: &str| {
        x -= 40.0;
        let r = egui::Rect::from_min_size(egui::pos2(x, bar.top() + 3.0), egui::vec2(38.0, TITLE_H - 6.0));
        crate::pane_ui::glyph_btn(ui, r, ("own-win", name), sign, 10.0, th.fg, th, name).clicked()
    };
    if button(ui, '\u{E8BB}', "Close") { ctx.send_viewport_cmd(V::Close); }
    if resizable {
        if button(ui, if max { '\u{E923}' } else { '\u{E922}' }, if max { "Restore" } else { "Maximize" }) { ctx.send_viewport_cmd(V::Maximized(!max)); }
        if button(ui, '\u{E921}', "Minimize") { ctx.send_viewport_cmd(V::Minimized(true)); }
    }
}

/// A question or an error: inside the main window while that is on screen (the one window with an accessibility tree),
/// else a window of its own. Held by its title or an empty part, it moves. False once Esc or a close box dismissed it.
#[allow(clippy::too_many_arguments)]
fn question(ctx: &egui::Context, wins: &mut HashMap<&'static str, Win>, look: &Look, at: &mut egui::Vec2, in_main: bool, key: &'static str, title: &str,
            pad: egui::Margin, body: impl FnOnce(&mut egui::Ui)) -> bool {
    if !in_main { return os_window(ctx, wins, look, key, title, [440.0, 0.0], None, pad, body); }
    wins.remove(key);
    let th = &look.th;
    let id = egui::Id::new("question");
    let area = egui::Modal::default_area(id).anchor(egui::Align2::CENTER_CENTER, *at);
    let frame = egui::Frame::NONE.fill(th.popup.to_opaque()).stroke(egui::Stroke::new(1.0_f32, th.accent_a(0x90))).corner_radius(rad(th, 8.0));
    egui::Modal::new(id).area(area).frame(frame).show(ctx, |ui| {
        ui.style_mut().interaction.selectable_labels = false; // a drag on the text moves the box
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        if let Some(r) = ui.ctx().data(|d| d.get_temp::<egui::Rect>(id)) { // as last drawn
            // read from the pointer itself: egui gives a drag over a modal's content to the modal, not to a widget in it
            let (pressed, down, pos, delta) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.interact_pos(), i.pointer.delta()));
            let held = id.with("held");
            let mut on = ui.ctx().data(|d| d.get_temp::<bool>(held)).unwrap_or(false) && down;
            if pressed { on = pos.is_some_and(|p| r.contains(p) && p.y < r.bottom() - 52.0); } // the buttons' row stays theirs
            else if on { *at += delta; }
            ui.ctx().data_mut(|d| d.insert_temp(held, on));
            let room = ((ui.ctx().screen_rect().size() - r.size()) / 2.0).max(egui::Vec2::ZERO);
            *at = at.clamp(-room, room);
        }
        let used = egui::Frame::NONE.inner_margin(egui::Margin { top: 14, ..pad }).show(ui, |ui| {
            ui.set_width(440.0 - pad.sum().x);
            ui.add(egui::Label::new(RichText::new(title).font(theme::ui_font(11.5)).color(muted(th))));
            ui.add_space(8.0);
            body(ui);
        }).response.rect;
        ui.ctx().data_mut(|d| d.insert_temp(id, used));
    });
    !ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

/// Windows' small icon for a type, once per type, read on a thread of its own: None until it is there.
fn type_icon(app: &mut App, ext: &str) -> Option<egui::TextureHandle> {
    let key = format!("type{ext}");
    if let Some(t) = app.side_icons.get(&key) { return t.clone(); }
    app.side_icons.insert(key.clone(), None);
    let (bg, ext) = (app.bg.clone(), ext.to_string());
    std::thread::spawn(move || { shell::com_init_sta(); let t = shell::type_icon(&ext).map(|img| crate::passes::texture(&bg.ctx, &key, img)); bg.send(Msg::SideIcon(key, t)); });
    None
}

/// The window of this process with that title, for Windows' own dialogs to sit on.
fn hwnd_of(wins: &HashMap<&'static str, Win>, key: &str) -> isize { wins.get(key).map(|w| w.hwnd).unwrap_or(0) }

/// File Labs' Push: a dialog's button, filled and rounded, 28 high and at least 76 wide; `on` is the default answer, in
/// the accent. Disabled, it is faded.
pub(crate) fn push(ui: &mut egui::Ui, th: &theme::Theme, text: &str, on: bool, enabled: bool) -> egui::Response {
    let g = ui.painter().layout_no_wrap(text.to_string(), if on { theme::semibold(12.0) } else { theme::ui_font(12.0) }, Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2((g.size().x + 28.0).max(76.0).min(ui.available_width().max(g.size().x + 8.0)), 28.0), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let resp = if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, text));
    let (sel, sel_ink) = selection(th);
    let (mut fill, ink) = if on { (sel, sel_ink) } else { (th.veil(if resp.hovered() { 0x26 } else { 0x1A }), th.veil(0xF0)) };
    let mut r = rect;
    if resp.is_pointer_button_down_on() { fill = fill.gamma_multiply(0.8); r = egui::Rect::from_center_size(rect.center(), rect.size() * 0.97); }
    let k = if enabled { 1.0 } else { 0.45 };
    ui.painter().rect_filled(r, rad(th, 6.0), fill.gamma_multiply(k));
    ui.painter().galley(r.center() - g.size() / 2.0, g, ink.gamma_multiply(k));
    if resp.has_focus() { ui.painter().rect_stroke(r.expand(2.0), rad(th, 8.0), egui::Stroke::new(1.5_f32, th.accent), egui::StrokeKind::Outside); }
    resp
}

/// The answer a box opens on has the keyboard (and gets it back if nothing has).
fn take_keyboard(resp: &egui::Response) {
    if resp.ctx.memory(|m| m.focused().is_none()) { resp.request_focus(); resp.ctx.request_repaint(); }
}

/// Two buttons of a question, `default` (0 or 1) in the accent and with the keyboard, so
/// Enter presses it and Tab moves to the other. The one pressed, if any.
fn choice(ui: &mut egui::Ui, th: &theme::Theme, labels: [&str; 2], default: usize) -> Option<usize> {
    let mut hit = None;
    let mut ids = [egui::Id::NULL; 2];
    // Tab and Shift+Tab go from one to the other: egui's own order can stay on the box's last button. Moved a frame
    // later, when egui is done with the key.
    let next = egui::Id::new("choice-tab");
    if let Some(id) = ui.data_mut(|d| { let id = d.get_temp::<egui::Id>(next); d.remove::<egui::Id>(next); id }) { ui.memory_mut(|m| m.request_focus(id)); }
    let had = ui.memory(|m| m.focused());
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 28.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (i, l) in labels.iter().enumerate() {
            let resp = push(ui, th, l, i == default, true);
            ids[i] = resp.id;
            if i == default { take_keyboard(&resp); }
            if resp.clicked() { hit = Some(i); }
        }
    });
    if ui.input(|i| i.key_pressed(egui::Key::Tab)) {
        if let Some(i) = ids.iter().position(|id| Some(*id) == had) { ui.data_mut(|d| d.insert_temp(next, ids[1 - i])); ui.ctx().request_repaint(); }
    }
    hit
}

/// A dialog's buttons at its right edge, 8 apart, the first (the default answer) rightmost; the one pressed, if any.
fn pushes(ui: &mut egui::Ui, th: &theme::Theme, labels: &[&str], ok_enabled: bool) -> Option<usize> {
    let mut hit = None;
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 28.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (i, l) in labels.iter().enumerate() { if push(ui, th, l, i == 0, i != 0 || ok_enabled).clicked() { hit = Some(i); } }
    });
    hit
}

/// File Labs' Field: a box to type in, its edge the accent while the keyboard is in it.
fn field(ui: &mut egui::Ui, th: &theme::Theme, text: &mut String, id: egui::Id, pad: egui::Vec2, size: f32) -> egui::text_edit::TextEditOutput {
    let focused = ui.memory(|m| m.has_focus(id));
    egui::Frame::new().fill(th.veil(0x12)).stroke(egui::Stroke::new(1.0_f32, if focused { th.accent } else { th.veil(0x2E) })).corner_radius(rad(th, 6.0))
        .inner_margin(egui::Margin::symmetric(pad.x as i8, pad.y as i8)).show(ui, |ui| {
            egui::TextEdit::singleline(text).id(id).frame(false).margin(egui::Margin::ZERO).font(theme::ui_font(size)).text_color(th.veil(0xF0)).desired_width(f32::INFINITY).show(ui)
        }).inner
}

/// Typing replaces what is offered: the text chosen, up to `upto` characters, when the box first shows.
fn select_text(ui: &egui::Ui, out: &egui::text_edit::TextEditOutput, id: egui::Id, upto: usize) {
    out.response.request_focus();
    let mut state = out.state.clone();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(upto))));
    state.store(ui.ctx(), id);
}
/// A name without its extension: renaming report.txt usually keeps the .txt.
fn base_len(text: &str) -> usize { text.rfind('.').filter(|&d| d > 0).map(|d| text[..d].chars().count()).unwrap_or(text.chars().count()) }

/// File Labs' Tab button with its Fluent sign in front (Restore, Delete…): `on` is the lit one.
pub(crate) fn tab_with(ui: &mut egui::Ui, th: &theme::Theme, sign: Option<char>, text: &str, on: bool, pad: egui::Vec2) -> egui::Response {
    let mut job = egui::text::LayoutJob::default();
    if let Some(s) = sign { job.append(&format!("{s}"), 0.0, egui::TextFormat::simple(theme::icons(11.0), Color32::PLACEHOLDER)); job.append("  ", 0.0, egui::TextFormat::simple(theme::ui_font(11.0), Color32::PLACEHOLDER)); }
    job.append(text, 0.0, egui::TextFormat::simple(theme::ui_font(11.0), Color32::PLACEHOLDER));
    let galley = ui.painter().layout_job(job);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + pad * 2.0, egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if on { ui.painter().rect_filled(rect, rad(th, 5.0), th.veil(0x1A)); } else if resp.hovered() { ui.painter().rect_filled(rect, rad(th, 5.0), th.veil(0x10)); }
    let ink = if on || resp.hovered() { th.veil(0xF0) } else { th.veil(0x80) };
    ui.painter().galley(rect.min + pad, galley, if resp.is_pointer_button_down_on() { ink.gamma_multiply(0.7) } else { ink });
    resp
}

/// File Labs' CheckBox: the switch first (32 by 18, its knob 14), the label after it, 10 between. True when switched.
fn check(ui: &mut egui::Ui, th: &theme::Theme, value: &mut bool, text: &str, enabled: bool) -> bool {
    let g = ui.painter().layout_no_wrap(text.to_string(), theme::ui_font(12.0), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(42.0 + g.size().x, g.size().y.max(18.0)), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let track = egui::Rect::from_min_size(egui::pos2(rect.left(), rect.center().y - 9.0), egui::vec2(32.0, 18.0));
    let p = ui.painter();
    p.rect_filled(track, egui::CornerRadius::same(if th.radius == 0.0 { 0 } else { 10 }), fade(if *value { th.accent } else { th.veil(0x26) }, enabled));
    p.circle_filled(egui::pos2(if *value { track.right() - 9.0 } else { track.left() + 9.0 }, track.center().y), 7.0, fade(Color32::WHITE, enabled));
    p.galley(egui::pos2(track.right() + 10.0, rect.center().y - g.size().y / 2.0), g, fade(th.fg, enabled));
    if enabled && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { *value = !*value; return true; }
    false
}

/// The ground of a window's list: faint, its edge, r10 (Duplicates, Recycle Bin).
fn list_frame(th: &theme::Theme) -> egui::Frame {
    egui::Frame::new().fill(th.veil(0x0D)).stroke(egui::Stroke::new(1.0_f32, th.veil(0x1A))).corner_radius(rad(th, 10.0)).inner_margin(egui::Margin::symmetric(4, 2))
}

/// A list's row: hover and selection grounds as the panes draw them, the whole row clicks. The response, and its rect.
fn list_row(ui: &mut egui::Ui, th: &theme::Theme, id: egui::Id, h: f32, selected: bool) -> (egui::Response, egui::Rect) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
    if selected { ui.painter().rect_filled(rect, egui::CornerRadius::same(4), if th.solid_selection() { th.accent } else { th.accent_a(120) }); }
    else if resp.hovered() { ui.painter().rect_filled(rect, egui::CornerRadius::same(4), th.veil(0x10)); }
    let _ = id;
    (resp, rect)
}

/// A cell's text in `rect`, cut with an ellipsis when it doesn't fit.
fn cell(ui: &egui::Ui, rect: egui::Rect, text: &str, size: f32, color: Color32, right: bool) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), theme::ui_font(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let g = ui.painter().layout_job(job);
    let x = if right { rect.right() - g.size().x } else { rect.left() };
    ui.painter().with_clip_rect(rect).galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, color);
}

/// Column headers, as the GridView's: muted names over the columns, at these widths.
fn headers(ui: &mut egui::Ui, th: &theme::Theme, cols: &[(&str, f32)]) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
    let mut x = rect.left() + 6.0;
    for (name, w) in cols { cell(ui, egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(w - 12.0, rect.height())), name, 11.0, muted(th), false); x += w; }
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, egui::Stroke::new(1.0_f32, th.veil(0x14)));
}

/// A click on a row of a list with several to choose: Ctrl adds or takes out, Shift takes the run from the last one.
fn pick_rows<K: Clone + Eq + std::hash::Hash>(sel: &mut HashSet<K>, anchor: &mut Option<usize>, keys: &[K], i: usize, m: egui::Modifiers) {
    if m.shift { let a = anchor.unwrap_or(i); if !m.ctrl { sel.clear(); } for k in &keys[a.min(i)..=a.max(i)] { sel.insert(k.clone()); } return; }
    if m.ctrl { if !sel.remove(&keys[i]) { sel.insert(keys[i].clone()); } } else { sel.clear(); sel.insert(keys[i].clone()); }
    *anchor = Some(i);
}

/// The question's two lines: the question, and under it the detail (after the first line break).
fn question_of(text: &str) -> (&str, &str) { text.split_once('\n').unwrap_or((text, "")) }

pub fn draw(app: &mut App, ctx: &egui::Context) {
    let mut d = std::mem::take(&mut app.d);
    let look = Look::of(app);
    let th = look.th.clone();
    let side = app.active;
    let mut wins = std::mem::take(&mut d.wins);

    // ---- the questions and errors: inside the main window while it is on screen, one at a time ----
    let in_main = app.window_open();
    let first = d.confirm.as_ref().map(|(t, _)| t.clone()).or_else(|| d.messages.front().map(|(_, t)| t.clone()));
    let up = first.filter(|_| in_main);
    if up != d.question_up {
        if up.is_some() { // a new one: its safe answer takes the keyboard, and the key that raised it presses nothing
            ctx.memory_mut(|m| if let Some(id) = m.focused() { m.surrender_focus(id) });
            ctx.input_mut(|i| { i.consume_key(egui::Modifiers::NONE, egui::Key::Enter); i.consume_key(egui::Modifiers::NONE, egui::Key::Escape); });
            d.question_at = egui::Vec2::ZERO;
            // asked from another of File Labs' windows (the bin, Duplicates): the main one comes forward with it
            let from = ctx.input(|i| i.raw.viewports.iter().find(|(id, v)| **id != egui::ViewportId::ROOT && v.focused == Some(true)).map(|(id, _)| *id));
            if from.is_some() && std::env::var("FLR_NOACTIVATE").is_err() { d.asked_from = from; ctx.send_viewport_cmd(egui::ViewportCommand::Focus); }
        } else if let Some(back) = d.asked_from.take() {
            ctx.send_viewport_cmd_to(back, egui::ViewportCommand::Focus);
        }
        d.question_up = up;
        ctx.request_repaint();
    }
    let error_too = !in_main || d.confirm.is_none(); // inside the window one box at a time

    // ---- a question with one line of text (PromptDialog.Ask): 440 wide, as tall as it needs ----
    let mut accept = None;
    if let Some(p) = &mut d.prompt {
        let ok = match p.ask { Ask::NewList | Ask::NewFolder => "Create", Ask::RenameList => "Rename", Ask::SelectPattern(true) => "Select", Ask::SelectPattern(false) => "Deselect", Ask::Group => "Group",
            Ask::CopyTo(true) => "Copy", Ask::CopyTo(false) => "Move", Ask::ExtractTo => "Extract", Ask::NewFile => "Create", Ask::Regex | Ask::Contains | Ask::Size | Ask::Dates => "Use" };
        let dests: Vec<String> = if let Ask::CopyTo(_) = p.ask { app.s.destinations.iter().chain(app.s.pins().iter()).take(10).cloned().collect() } else { Vec::new() };
        let mut terms: Option<Vec<(&'static str, Option<String>)>> = None;
        let open = os_window(ctx, &mut wins, &look, "prompt", &p.title.clone(), [440.0, 0.0], None, egui::Margin { left: 20, right: 20, top: 18, bottom: 16 }, |ui| {
            if let Some(two) = &mut p.two {
                ui.add(egui::Label::new(RichText::new(p.label.clone()).color(theme::hex("#8A97AA"))).wrap());
                ui.add_space(10.0);
                let mut enter = false;
                let before = (p.text.clone(), two.text.clone());
                for row in 0..2 {
                    ui.horizontal(|ui| {
                        let (label, text) = if row == 0 { (two.first, &mut p.text) } else { (two.label, &mut two.text) };
                        ui.add_sized([110.0, 28.0], egui::Label::new(RichText::new(label).color(th.fg)));
                        let units_w = if two.units.is_some() { 170.0 } else { 0.0 };
                        let id = egui::Id::new(("prompt-two", row));
                        let out = ui.allocate_ui(egui::vec2(ui.available_width() - units_w, 30.0), |ui| field(ui, &th, text, id, egui::vec2(10.0, 6.0), 13.0)).inner;
                        if row == 0 && std::mem::take(&mut p.focus) { out.response.request_focus(); }
                        enter |= out.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if let Some(u) = &mut two.units {
                            ui.add_space(6.0);
                            for (k, name) in crate::pane::SIZE_UNITS.iter().enumerate() { if tab_with(ui, &th, None, name, u[row] == k, egui::vec2(8.0, 5.0)).clicked() { u[row] = k; } }
                        }
                    });
                    ui.add_space(8.0);
                }
                if (p.text.clone(), two.text.clone()) != before { two.error.clear(); } // being corrected
                if !two.error.is_empty() { ui.add(egui::Label::new(RichText::new(&two.error).color(theme::hex("#FF7A7A"))).wrap()); ui.add_space(4.0); }
                ui.add_space(8.0);
                let pressed = pushes(ui, &th, &[ok, "Cancel"], true);
                if pressed == Some(1) { accept = Some((p.ask, String::new(), 0)); }
                if pressed == Some(0) || pressed.is_none() && enter {
                    let (a, b) = (p.text.trim().to_string(), two.text.trim().to_string());
                    let got = match p.ask {
                        Ask::Size => { let u = two.units.unwrap_or([2, 2]); crate::pane::size_term((&a, u[0]), (&b, u[1])).map(|t| vec![("size", t)]) }
                        _ => crate::pane::date_terms(&a, &b).map(|(x, y)| vec![("within", None), ("after", x), ("before", y)]),
                    };
                    match got { Ok(t) => terms = Some(t), Err(e) => two.error = e }
                }
                return;
            }
            ui.add(egui::Label::new(RichText::new(p.label.clone()).font(theme::semibold(13.0)).color(th.fg)).wrap());
            ui.add_space(10.0);
            let id = egui::Id::new("prompt-text");
            let out = field(ui, &th, &mut p.text, id, egui::vec2(10.0, 7.0), 13.0);
            if std::mem::take(&mut p.focus) {
                let whole = matches!(p.ask, Ask::SelectPattern(_) | Ask::CopyTo(_) | Ask::ExtractTo);
                select_text(ui, &out, id, if whole { p.text.chars().count() } else { base_len(&p.text) });
            }
            let enter = out.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if !dests.is_empty() { // the places copied to lately, and the pinned ones: a click fills the box
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| for dest in &dests { if tab_with(ui, &th, Some('\u{E8B7}'), &name_of(dest), false, egui::vec2(9.0, 3.0)).on_hover_text(dest).clicked() { p.text = dest.clone(); } });
            }
            ui.add_space(16.0);
            match pushes(ui, &th, &[ok, "Cancel"], true) { Some(0) => accept = Some((p.ask, p.text.clone(), 0)), Some(_) => accept = Some((p.ask, String::new(), 0)), None if enter => accept = Some((p.ask, p.text.clone(), 0)), None => {} }
        });
        if !open { d.prompt = None; }
        if let Some(t) = terms { // the search options' terms, into the filter box
            d.prompt = None; wins.remove("prompt");
            for (kind, term) in t { app.panes[side].set_term(kind, term.as_deref()); }
        }
    }
    if let Some((ask, text, extra)) = accept { d.prompt = None; wins.remove("prompt"); app.answered(ask, text, extra); }

    // ---- a question with buttons (PromptDialog.Choose): the question, the detail dimmer under it, Cancel and the answer ----
    let mut yes = None;
    if let Some((text, what)) = d.confirm.as_ref() {
        let answer = match what { Confirmed::Reset(_) => "Reset", Confirmed::Gather(..) => "Move", Confirmed::EmptyBin(_) => "Empty", _ => "Delete" };
        // Enter presses the safe one when something would be destroyed; to the bin and a move can be undone
        let default = if matches!(what, Confirmed::Recycle(_) | Confirmed::Gather(..)) { 0 } else { 1 };
        let (q, detail) = question_of(text);
        let open = question(ctx, &mut wins, &look, &mut d.question_at, in_main, "confirm", "File Labs", egui::Margin { left: 20, right: 20, top: 18, bottom: 16 }, |ui| {
            ui.add(egui::Label::new(RichText::new(q).font(theme::semibold(14.0)).color(th.fg)).wrap());
            if !detail.is_empty() { ui.add_space(8.0); para(ui, detail, 12.0, muted(&th), 0.0); }
            ui.add_space(18.0);
            match choice(ui, &th, [answer, "Cancel"], default) { Some(i) => yes = Some(i == 0), None if ui.input(|i| i.key_pressed(egui::Key::Enter)) => yes = Some(default == 0), None => {} }
        });
        if !open { yes = Some(false); }
    }
    if let Some(yes) = yes { wins.remove("confirm"); if let (Some((_, what)), true) = (d.confirm.take(), yes) { app.confirmed(what); } }

    // ---- an error, with OK ----
    if let Some((title, text)) = d.messages.front().cloned().filter(|_| error_too) {
        let mut ok = false;
        let open = question(ctx, &mut wins, &look, &mut d.question_at, in_main, "message", title, egui::Margin { left: 20, right: 20, top: 8, bottom: 16 }, |ui| {
            ui.add(egui::Label::new(RichText::new(&text).font(theme::ui_font(12.5)).color(th.fg)).wrap());
            ui.add_space(18.0);
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 28.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let resp = push(ui, &th, "OK", true, true);
                take_keyboard(&resp);
                ok = resp.clicked();
            });
        });
        if ok || !open { d.messages.pop_front(); wins.remove("message"); }
    }

    // ---- Checksum: as File Labs asks it, the file's name over its SHA-256, Copy to take it ----
    if let Some(c) = &mut d.checksum {
        let mut copy = false;
        let open = os_window(ctx, &mut wins, &look, "checksum", &name_of(&c.path), [440.0, 0.0], None, egui::Margin { left: 20, right: 20, top: 18, bottom: 16 }, |ui| {
            let (label, color) = match &c.result {
                None => (format!("Calculating SHA-256\u{2026}  {} %", c.percent.load(Relaxed)), th.fg),
                Some(Err(e)) => (e.clone(), theme::hex("#F87171")),
                Some(Ok(hex)) => { // a hash copied from a download page is compared by itself
                    let clip = shell::clipboard_text().map(|t| t.trim().to_string()).unwrap_or_default();
                    (if clip.len() == 64 && clip.chars().all(|ch| ch.is_ascii_hexdigit()) {
                        if clip.eq_ignore_ascii_case(hex) { "SHA-256 \u{2014} matches the hash on the clipboard \u{2713}" } else { "SHA-256 \u{2014} does NOT match the hash on the clipboard \u{2717}" }
                    } else { "SHA-256 (copy a published hash first and it is compared automatically)" }.to_string(), th.fg)
                }
            };
            ui.add(egui::Label::new(RichText::new(label).font(theme::semibold(13.0)).color(color)).wrap());
            ui.add_space(10.0);
            let mut shown = match &c.result { Some(Ok(hex)) => hex.clone(), _ => String::new() };
            let id = egui::Id::new("checksum-text");
            let out = field(ui, &th, &mut shown, id, egui::vec2(10.0, 7.0), 13.0);
            if c.result.as_ref().is_some_and(|r| r.is_ok()) && !std::mem::replace(&mut c.shown, true) { let n = shown.chars().count(); select_text(ui, &out, id, n); }
            ui.add_space(16.0);
            match pushes(ui, &th, &["Copy", "Cancel"], matches!(c.result, Some(Ok(_)))) { Some(0) => copy = true, Some(_) => c.cancel.store(true, Relaxed), None => {} }
            if c.result.is_none() { ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)); }
        });
        if copy { if let Some(Ok(hex)) = &c.result { shell::clipboard_set_text(hex); } }
        if !open || copy || c.cancel.load(Relaxed) { c.cancel.store(true, Relaxed); d.checksum = None; wins.remove("checksum"); }
    }

    // ---- New file (NewFileDialog): the types Windows' New menu offers, a name, Create ----
    let mut create = None;
    if let Some(n) = &mut d.newfile {
        let types = &d.types;
        let open = os_window(ctx, &mut wins, &look, "newfile", "New file", [420.0, 460.0], Some([340.0, 300.0]), egui::Margin { left: 16, right: 16, top: 14, bottom: 14 }, |ui| {
            ui.horizontal(|ui| { ui.add_space(2.0); ui.label(RichText::new("File type").font(theme::ui_font(12.0)).color(muted(&th))); });
            ui.add_space(6.0);
            let list_h = ui.available_height() - 12.0 - 28.0;
            let mut chosen = None;
            egui::ScrollArea::vertical().max_height(list_h).min_scrolled_height(list_h).auto_shrink([false, false]).show(ui, |ui| for (i, t) in types.iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 27.0), egui::Sense::click());
                if n.pick == i { ui.painter().rect_filled(rect, rad(&th, 4.0), th.accent_a(0x40)); } else if resp.hovered() { ui.painter().rect_filled(rect, rad(&th, 4.0), th.veil(0x10)); }
                let inner = rect.shrink2(egui::vec2(8.0, 5.0));
                if let Some(tex) = type_icon(app, &t.ext) {
                    ui.painter().image(tex.id(), egui::Rect::from_center_size(egui::pos2(inner.left() + 8.0, inner.center().y), egui::vec2(16.0, 16.0)), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                }
                let ext_g = ui.painter().layout_no_wrap(t.ext.clone(), theme::ui_font(12.0), theme::hex("#6E7A8C"));
                let ext_w = ext_g.size().x;
                ui.painter().galley(egui::pos2(inner.right() - ext_w, inner.center().y - ext_g.size().y / 2.0), ext_g, theme::hex("#6E7A8C"));
                cell(ui, egui::Rect::from_min_max(egui::pos2(inner.left() + 26.0, inner.top()), egui::pos2(inner.right() - ext_w - 10.0, inner.bottom())), &t.label, 12.0, th.fg, false);
                if resp.clicked() || resp.double_clicked() { chosen = Some((i, resp.double_clicked())); }
            });
            if let Some((i, twice)) = chosen {
                if i != n.pick { n.pick = i; n.name = format!("New {}{}", types[i].label, types[i].ext); n.focus = true; }
                if twice { create = Some((n.name.clone(), n.pick)); }
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let mut go = None;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if push(ui, &th, "Create", true, true).clicked() { go = Some(true); }
                    if push(ui, &th, "Cancel", false, true).clicked() { go = Some(false); }
                    let id = egui::Id::new("newfile-name");
                    let out = field(ui, &th, &mut n.name, id, egui::vec2(8.0, 5.0), 12.0);
                    if std::mem::take(&mut n.focus) { select_text(ui, &out, id, base_len(&n.name)); }
                    if out.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { go = Some(true); }
                });
                match go { Some(true) if !n.name.trim().is_empty() => create = Some((n.name.clone(), n.pick)), Some(false) => n.cancel = true, _ => {} }
            });
        });
        if !open || n.cancel { d.newfile = None; wins.remove("newfile"); }
    }
    if let Some((name, pick)) = create { d.newfile = None; wins.remove("newfile"); app.answered(Ask::NewFile, name, pick); }

    // ---- Multi-rename (MultiRenameDialog): the pattern, find and replace, before → after as you type ----
    let mut apply = None;
    if let Some(r) = &mut d.rename {
        let open = os_window(ctx, &mut wins, &look, "multirename", "Rename", [680.0, 0.0], None, egui::Margin { left: 18, right: 18, top: 16, bottom: 14 }, |ui| {
            let start: u32 = r.start.trim().parse().unwrap_or(0);
            let digits = (start as usize + r.items.len()).saturating_sub(1).to_string().len() as u32; // 1..120 → 001..120, so names sort right
            let boxed = |ui: &mut egui::Ui, caption: &str, text: &mut String, key: &str, w: f32| -> egui::text_edit::TextEditOutput {
                ui.allocate_ui_with_layout(egui::vec2(w, 60.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(w);
                    ui.horizontal(|ui| { ui.add_space(2.0); ui.label(RichText::new(caption).font(theme::ui_font(12.0)).color(muted(&th))); });
                    ui.add_space(5.0);
                    let out = field(ui, &th, text, egui::Id::new(("mr", key)), egui::vec2(9.0, 6.0), 13.0);
                    ui.add_space(10.0);
                    out
                }).inner
            };
            let w = ui.available_width();
            let unit = (w - 24.0 - 80.0) / 3.0;
            let first = ui.horizontal_top(|ui| {
                let o = boxed(ui, "Name  \u{b7}  [N] name  [C] counter", &mut r.pattern, "name", unit * 2.0);
                ui.add_space(12.0);
                boxed(ui, "Extension  \u{b7}  [E]", &mut r.ext, "ext", unit);
                ui.add_space(12.0);
                boxed(ui, "Counter from", &mut r.start, "start", 80.0);
                o
            }).inner;
            if std::mem::take(&mut r.focus) { let n = r.pattern.chars().count(); select_text(ui, &first, egui::Id::new(("mr", "name")), n); }
            ui.horizontal_top(|ui| {
                let half = (w - 12.0) / 2.0;
                boxed(ui, "Find", &mut r.find, "find", half);
                ui.add_space(12.0);
                boxed(ui, "Replace with", &mut r.replace, "replace", half);
            });
            // the preview follows the typing; with 500 names or more it waits until the typing stops for 150 ms
            let key = format!("{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}", r.pattern, r.ext, r.find, r.replace, r.start);
            if r.plan.as_ref().is_none_or(|(k, _)| *k != key) {
                if r.typed.as_ref().is_none_or(|(k, _)| *k != key) { r.typed = Some((key.clone(), std::time::Instant::now())); }
                let waited = r.typed.as_ref().map_or(0, |(_, at)| at.elapsed().as_millis());
                if r.plan.is_none() || r.items.len() < 500 || waited >= 150 {
                    r.plan = Some((key.clone(), tools::rename::plan(Path::new(&r.dir), &r.items, &r.pattern, &r.ext, &r.find, &r.replace, start, 1, digits)));
                } else { ui.ctx().request_repaint_after(std::time::Duration::from_millis(150 - waited as u64)); }
            }
            let fresh = r.plan.as_ref().is_some_and(|(k, _)| *k == key);
            let plan = &r.plan.as_ref().expect("made above").1;
            let problem = plan.iter().find_map(|p| p.problem.clone());
            let changes: Vec<(String, String)> = r.items.iter().zip(plan).filter(|(i, p)| i.name != p.new_name).map(|(i, p)| (i.name.clone(), p.new_name.clone())).collect();
            // before → after, live
            egui::Frame::new().fill(Color32::from_black_alpha(0x40)).corner_radius(rad(&th, 6.0)).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let row_h = 20.0;
                egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show_rows(ui, row_h, r.items.len(), |ui, range| for i in range {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), egui::Sense::hover());
                    let half = (rect.width() - 28.0) / 2.0;
                    let p = &plan[i];
                    let color = if p.problem.is_some() { theme::hex("#F87171") } else if p.new_name == r.items[i].name { muted(&th) } else { th.fg };
                    cell(ui, egui::Rect::from_min_size(rect.min, egui::vec2(half, row_h)), &r.items[i].name, 12.0, muted(&th), false);
                    ui.painter().text(egui::pos2(rect.left() + half + 14.0, rect.center().y), Align2::CENTER_CENTER, '\u{E72A}', theme::icons(10.0), th.veil(0x59));
                    cell(ui, egui::Rect::from_min_size(egui::pos2(rect.left() + half + 28.0, rect.top()), egui::vec2(half, row_h)), &p.new_name, 12.0, color, false);
                });
            });
            ui.add_space(14.0);
            let ok = fresh && problem.is_none() && !changes.is_empty();
            let note = problem.clone().unwrap_or_else(|| if changes.is_empty() { "Nothing changes yet".into() } else { format!("{} of {} will be renamed", changes.len(), r.items.len()) });
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let go = push(ui, &th, "Rename", true, ok).clicked() || ok && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if push(ui, &th, "Cancel", false, true).clicked() { apply = Some((String::new(), Vec::new())); }
                    if go { apply = Some((r.dir.clone(), changes.clone())); }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| { let rect = ui.available_rect_before_wrap(); cell(ui, rect, &note, 12.0, if problem.is_some() { theme::hex("#F87171") } else { muted(&th) }, false); });
                });
            });
        });
        if !open { d.rename = None; wins.remove("multirename"); }
    }
    if let Some((dir, pairs)) = apply { d.rename = None; wins.remove("multirename"); if !pairs.is_empty() { app.rename_many(&dir, pairs); } }

    // ---- Duplicates (DuplicatesWindow) ----
    let mut dup_act: Option<DupAct> = None;
    let mut esc_close = false;
    if let Some(du) = &mut d.dupes {
        let open = os_window(ctx, &mut wins, &look, "dupes", "Find duplicates \u{2014} File Labs", [980.0, 640.0], Some([620.0, 380.0]), egui::Margin { left: 14, right: 14, top: 12, bottom: 12 }, |ui| {
            let running = du.groups.is_none();
            // Esc stops a search; with none running, it closes
            if du.notice.is_none() && ui.input(|i| i.key_pressed(egui::Key::Escape)) { if running { dup_act = Some(DupAct::Stop); } else { esc_close = true; } }
            // the places searched, then how they are compared: the buttons take their room first, the folders are cut to the rest
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if tab_with(ui, &th, None, if running { "Stop" } else { "Search again" }, true, egui::vec2(14.0, 6.0)).clicked() { dup_act = Some(if running { DupAct::Stop } else { DupAct::Search }); }
                    ui.add_space(14.0);
                    if check(ui, &th, &mut du.subfolders, "Include subfolders", !running) { dup_act = Some(DupAct::Search); }
                    ui.add_space(12.0);
                    let tip = "Same content compares the bytes; the other two only names and sizes, so they find look-alikes, not proven copies";
                    for (i, (label, by)) in [("Same name", tools::dupes::Match::Name), ("Same name and size", tools::dupes::Match::NameAndSize), ("Same content", tools::dupes::Match::Content)].into_iter().enumerate() {
                        if i > 0 { ui.add_space(2.0); }
                        if tab_with(ui, &th, None, label, du.by == by, egui::vec2(10.0, 5.0)).on_hover_text(tip).clicked() && du.by != by { du.by = by; dup_act = Some(DupAct::Search); }
                    }
                    ui.add_space(8.0);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let names = if du.roots.len() == 1 { du.roots[0].to_string_lossy().into_owned() } else { du.roots.iter().map(|r| name_of(&r.to_string_lossy())).collect::<Vec<_>>().join("  \u{b7}  ") };
                    let mut job = egui::text::LayoutJob::default();
                    job.append(&names, 0.0, egui::TextFormat::simple(theme::semibold(14.0), th.veil(0xD0)));
                    job.append("  \u{E70D}", 0.0, egui::TextFormat::simple(theme::icons(10.0), muted(&th)));
                    job.wrap = egui::text::TextWrapping::truncate_at_width((ui.available_width() - 24.0).max(40.0));
                    let g = ui.painter().layout_job(job);
                    let (rect, resp) = ui.allocate_exact_size(g.size() + egui::vec2(14.0, 8.0), egui::Sense::click());
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("{}\n\nAdd a folder, or take one out", du.roots.iter().map(|r| r.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n")));
                    if resp.hovered() { ui.painter().rect_filled(rect, rad(&th, 5.0), th.veil(0x14)); }
                    ui.painter().galley(rect.min + egui::vec2(7.0, 4.0), g, th.veil(0xD0));
                    let menu = egui::Id::new("dupes-places");
                    if resp.clicked() { ui.memory_mut(|m| m.toggle_popup(menu)); }
                    egui::popup::popup_below_widget(ui, menu, &resp, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                        ui.set_min_width(260.0);
                        for (i, f) in du.roots.iter().enumerate() {
                            if ui.add_enabled(du.roots.len() > 1, egui::Button::new(format!("Take out  {}", f.to_string_lossy()))).clicked() { dup_act = Some(DupAct::TakeOut(i)); }
                        }
                        ui.separator();
                        if ui.button("Add folder\u{2026}").clicked() { dup_act = Some(DupAct::Add); }
                    });
                    });
                });
            });
            ui.add_space(8.0);
            let size_of = |f: &tools::dupes::DupFile| f.size;
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if tab_with(ui, &th, Some('\u{E74D}'), "Delete to Recycle Bin", false, egui::vec2(12.0, 6.0)).on_hover_text("Send the selected copies to the Recycle Bin (Delete)").clicked() { dup_act = Some(DupAct::Delete); }
                    ui.add_space(6.0);
                    if tab_with(ui, &th, Some('\u{E8DE}'), "Move to\u{2026}", false, egui::vec2(12.0, 6.0)).on_hover_text("Move the selected copies to a folder you choose").clicked() { dup_act = Some(DupAct::Move); }
                    ui.add_space(6.0);
                    if tab_with(ui, &th, Some('\u{E762}'), "Select extra copies", false, egui::vec2(12.0, 6.0)).on_hover_text("In every group, select all the copies but one: the oldest is kept").clicked() {
                        du.checked.clear();
                        for g in du.groups.iter().flatten() { for i in tools::dupes::extra_copies(g) { du.checked.insert(g[i].path.clone()); } }
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let p = &du.progress;
                        let text = match &du.groups {
                            None if p.bytes_total.load(Relaxed) == 0 => format!("Looking at {} files\u{2026}", p.files_seen.load(Relaxed)),
                            None => format!("Reading {} to compare", fmt_size(p.bytes_total.load(Relaxed) as i64)),
                            Some(_) if du.stopped => "Stopped. Search again to start over.".into(),
                            Some(g) if g.is_empty() => "No duplicates here.".into(),
                            Some(g) => format!("{} group{} of duplicates  \u{b7}  {} could be freed", g.len(), if g.len() == 1 { "" } else { "s" }, fmt_size(g.iter().map(|g| tools::dupes::waste(g, du.by)).sum::<u64>() as i64)),
                        };
                        let rect = ui.available_rect_before_wrap();
                        cell(ui, egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), 28.0)), &text, 12.0, muted(&th), false);
                    });
                });
            });
            ui.add_space(8.0);
            if running {
                let p = &du.progress;
                let total = p.bytes_total.load(Relaxed);
                let part = if total == 0 { 0.0 } else { p.bytes_hashed.load(Relaxed) as f32 / total as f32 };
                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 4.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, egui::CornerRadius::same(2), th.veil(0x1A));
                ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * part.min(1.0), 4.0)), egui::CornerRadius::same(2), th.accent);
                ui.add_space(8.0);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
            let status_h = 22.0;
            let list_h = ui.available_height() - status_h;
            let keys: Vec<PathBuf> = du.groups.iter().flatten().flatten().map(|f| f.path.clone()).collect();
            list_frame(&th).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(list_h - 6.0);
                let cols = [("Name", 290.0), ("Folder", 390.0), ("Modified", 150.0)];
                headers(ui, &th, &cols);
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    let mut at = 0;
                    for g in du.groups.iter().flatten().take(2000) {
                        let title = if du.by == tools::dupes::Match::Content && g[0].is_shortcut {
                            format!("{} shortcuts to {}", g.len(), shell::shortcut_target(&g[0].path).map(|(t, _)| t.to_string_lossy().into_owned()).unwrap_or_default())
                        } else if du.by == tools::dupes::Match::Name {
                            format!("{} files named {}", g.len(), g[0].path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                        } else { format!("{} copies  \u{b7}  {} each  \u{b7}  {} to free", g.len(), fmt_size(g[0].size as i64), fmt_size(tools::dupes::waste(g, du.by) as i64)) };
                        ui.add_space(10.0);
                        ui.horizontal(|ui| { ui.add_space(6.0); ui.label(RichText::new(title).font(theme::ui_font(11.0)).color(muted(&th))); });
                        ui.add_space(3.0);
                        for f in g {
                            let on = du.checked.contains(&f.path);
                            let (resp, rect) = list_row(ui, &th, egui::Id::new(("dup", at)), 24.0, on);
                            let resp = resp.on_hover_text(f.path.to_string_lossy());
                            let mut x = rect.left() + 6.0;
                            let dir = f.path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
                            let folder = du.folder_of(&dir);
                            let modified = chrono::DateTime::<chrono::Local>::from(f.modified).format("%Y-%m-%d  %H:%M").to_string();
                            for (text, (_, w), color) in [(f.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), cols[0], th.fg), (folder, cols[1], muted(&th)), (modified, cols[2], th.veil(0x99))] {
                                cell(ui, egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(w - 12.0, rect.height())), &text, 12.0, color, false);
                                x += w;
                            }
                            if resp.double_clicked() { dup_act = Some(DupAct::Show(f.path.clone())); }
                            else if resp.clicked() { let m = ui.input(|i| i.modifiers); pick_rows(&mut du.checked, &mut du.anchor, &keys, at, m); }
                            at += 1;
                        }
                    }
                });
            });
            let sel: u64 = du.groups.iter().flatten().flatten().filter(|f| du.checked.contains(&f.path)).map(size_of).sum();
            let status = if !du.status.is_empty() { du.status.clone() } else if du.checked.is_empty() { String::new() } else { format!("{} selected  \u{b7}  {}", du.checked.len(), fmt_size(sel as i64)) };
            ui.add_space(8.0);
            ui.horizontal(|ui| { ui.add_space(2.0); ui.label(RichText::new(status).font(theme::ui_font(11.0)).color(muted(&th))); });
            if ui.input(|i| i.key_pressed(egui::Key::Delete)) && !running { dup_act = Some(DupAct::Delete); }
        });
        // Keep at least one copy of each (PromptDialog.Choose): its own small window, OK
        if let Some(text) = du.notice.clone() {
            let mut ok = false;
            let shown = os_window(ctx, &mut wins, &look, "dupes-notice", "File Labs", [440.0, 0.0], None, egui::Margin { left: 20, right: 20, top: 18, bottom: 16 }, |ui| {
                ui.add(egui::Label::new(RichText::new("Keep at least one copy of each").font(theme::semibold(14.0)).color(th.fg)).wrap());
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(text).font(theme::ui_font(12.0)).color(muted(&th))).wrap());
                ui.add_space(18.0);
                ok = pushes(ui, &th, &["OK"], true).is_some() || ui.input(|i| i.key_pressed(egui::Key::Enter));
            });
            if ok || !shown { du.notice = None; wins.remove("dupes-notice"); }
        }
        if !open || esc_close { du.progress.stop.store(true, Relaxed); d.dupes = None; wins.remove("dupes"); }
    }
    if let Some(act) = dup_act { dupes_act(app, &mut d, &wins, act); }

    // ---- the Recycle Bin (RecycleBinWindow) ----
    let mut bin_act = None;
    if let Some(b) = &mut d.bin {
        let open = os_window(ctx, &mut wins, &look, "bin", "Recycle Bin", [980.0, 620.0], Some([300.0, 200.0]), egui::Margin { left: 14, right: 14, top: 12, bottom: 12 }, |ui| {
            let ids: Vec<String> = b.checked.iter().cloned().collect();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if tab_with(ui, &th, Some('\u{E894}'), "Empty Recycle Bin", false, egui::vec2(12.0, 6.0)).clicked() { bin_act = Some((2, Vec::new())); }
                    ui.add_space(6.0);
                    if tab_with(ui, &th, Some('\u{E74D}'), "Delete permanently", false, egui::vec2(12.0, 6.0)).clicked() && !ids.is_empty() { bin_act = Some((1, ids.clone())); }
                    ui.add_space(6.0);
                    if tab_with(ui, &th, Some('\u{E777}'), "Restore", false, egui::vec2(12.0, 6.0)).on_hover_text("Put the selected items back where they were deleted from").clicked() && !ids.is_empty() { bin_act = Some((0, ids.clone())); }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let text = match &b.items { None => "Reading the Recycle Bin\u{2026}".to_string(), Some(i) if i.is_empty() => "The Recycle Bin is empty".into(),
                            Some(i) => format!("{} items  \u{b7}  {}", i.len(), fmt_size(i.iter().map(|i| i.size as i64).sum())) };
                        ui.label(RichText::new(text).font(theme::ui_font(12.0)).color(muted(&th)));
                    });
                });
            });
            ui.add_space(10.0);
            let list_h = ui.available_height() - 22.0;
            let keys: Vec<String> = b.items.iter().flatten().map(|i| i.id.clone()).collect();
            list_frame(&th).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(list_h - 6.0);
                let cols = [("Name", 260.0), ("Deleted from", 380.0), ("Deleted", 140.0), ("Size", 90.0)];
                headers(ui, &th, &cols);
                let Some(items) = &b.items else { return };
                let mut rows: Vec<(egui::Rect, String)> = Vec::new();
                let out = egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 24.0, items.len(), |ui, range| for i in range {
                    let it = &items[i];
                    let (resp, rect) = list_row(ui, &th, egui::Id::new(("bin", i)), 24.0, b.checked.contains(&it.id));
                    rows.push((rect, it.id.clone()));
                    let mut x = rect.left() + 6.0;
                    ui.painter().text(egui::pos2(x, rect.center().y + 1.0), Align2::LEFT_CENTER, if it.is_dir { '\u{E8B7}' } else { '\u{E7C3}' }, theme::icons(12.0), theme::hex(if it.is_dir { "#60A5FA" } else { "#9CA3AF" }));
                    let folder = it.original.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                    let deleted = chrono::DateTime::<chrono::Local>::from(it.deleted).format("%Y-%m-%d  %H:%M").to_string();
                    cell(ui, egui::Rect::from_min_size(egui::pos2(x + 20.0, rect.top()), egui::vec2(cols[0].1 - 32.0, rect.height())), &it.name, 12.0, th.fg, false);
                    x += cols[0].1;
                    cell(ui, egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(cols[1].1 - 12.0, rect.height())), &folder, 12.0, muted(&th), false);
                    x += cols[1].1;
                    cell(ui, egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(cols[2].1 - 12.0, rect.height())), &deleted, 12.0, th.veil(0x99), false);
                    x += cols[2].1;
                    cell(ui, egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(cols[3].1 - 12.0, rect.height())), &fmt_size(it.size as i64), 12.0, th.veil(0xB3), true);
                    let resp = resp.on_hover_text(&folder);
                    if resp.double_clicked() { bin_act = Some((0, vec![it.id.clone()])); }
                    else if resp.clicked() { let m = ui.input(|i| i.modifiers); pick_rows(&mut b.checked, &mut b.anchor, &keys, i, m); }
                });
                // drag to select, with either button, from a row or from empty space: every row the rectangle touches, as in
                // Explorer's Recycle Bin; Ctrl adds to the selection. Only the rows on screen count; the others keep their state.
                let area = out.inner_rect;
                let (press, down, at, ctrl) = ui.input(|i| (i.pointer.any_pressed().then(|| i.pointer.press_origin()).flatten(), i.pointer.primary_down() || i.pointer.secondary_down(), i.pointer.interact_pos(), i.modifiers.ctrl));
                if let Some(p) = press.filter(|p| area.contains(*p)) { b.band = Some((p, if ctrl { b.checked.clone() } else { HashSet::new() }, false)); }
                if let (Some((from, base, started)), Some(at), true) = (&mut b.band, at, down) {
                    if !*started && from.distance(at) > 4.0 { *started = true; }
                    if *started {
                        let r = egui::Rect::from_two_pos(*from, at).intersect(area);
                        let mut want = base.clone();
                        want.extend(rows.iter().filter(|(row, _)| row.intersects(r)).map(|(_, id)| id.clone()));
                        b.checked = want;
                        ui.painter().rect(r, rad(&th, 2.0), th.accent_a(0x33), egui::Stroke::new(1.0_f32, th.accent_a(0x99)), egui::StrokeKind::Inside);
                    }
                } else if !down { b.band = None; }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| { ui.add_space(2.0); ui.label(RichText::new(&b.status).font(theme::ui_font(11.0)).color(muted(&th))); });
            if ui.input(|i| i.key_pressed(egui::Key::Delete)) && !ids.is_empty() { bin_act = Some((1, ids)); }
        });
        if !open { d.bin = None; wins.remove("bin"); }
    }
    match bin_act {
        Some((0, ids)) => { let bg = app.bg.clone(); std::thread::spawn(move || { bg.send(Msg::BinStatus(one_by_one(&ids, "Restoring", "Restored", shell::bin_restore, &bg))); bg.send(Msg::Bin(shell::bin_list())); bg.send(Msg::RefreshAll); }); }
        Some((1, ids)) => {
            let what = if let [one] = &ids[..] { format!("\u{201c}{}\u{201d}", d.bin.as_ref().and_then(|b| b.items.as_ref()).and_then(|i| i.iter().find(|x| &x.id == one)).map(|x| x.name.clone()).unwrap_or_default()) } else { format!("these {} items", ids.len()) };
            d.confirm(format!("Permanently delete {what}?\nIt can't be undone."), Confirmed::BinDelete(ids));
        }
        Some(_) => d.confirm("Empty the Recycle Bin?\nEverything in it, on every drive, is deleted for good.".into(), Confirmed::EmptyBin(hwnd_of(&wins, "bin"))),
        None => {}
    }

    // ---- Transfers: the total over a card for each copy or move ----
    if d.transfers {
        let jobs = app.engine.jobs();
        let undo_of: Vec<Option<usize>> = jobs.iter().map(|j| app.undo.iter().position(|e| e.job == Some(j.id()))).collect();
        let mut undo_job = None;
        let open = os_window(ctx, &mut wins, &look, "transfers", "Transfers \u{2014} File Labs", [640.0, 0.0], Some([460.0, 120.0]), egui::Margin::ZERO, |ui| {
            let snaps: Vec<_> = jobs.iter().map(|j| (j.finished(), j.snapshot())).collect();
            let running: Vec<_> = snaps.iter().filter(|(f, s)| !f && !s.paused && s.phase != ferry::Phase::Conflicts).map(|(_, s)| s).collect();
            let total: f64 = running.iter().map(|s| s.speed).sum();
            let speed = if jobs.is_empty() { "No transfers yet".to_string() } else if !running.is_empty() { format!("{}/s", fmt_size(total as i64)) }
                else if snaps.iter().any(|(f, s)| !f && s.phase == ferry::Phase::Conflicts) { "Waiting for you".into() }
                else if snaps.iter().any(|(f, s)| !f && s.paused) { "Paused".into() } else { "Done".into() };
            let left: f64 = running.iter().filter_map(|s| s.eta_secs).fold(0.0, f64::max);
            egui::Frame::NONE.inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 0 }).show(ui, |ui| ui.horizontal(|ui| {
                ui.label(RichText::new(speed).font(theme::semibold(28.0)).color(th.fg));
                if left > 0.0 { ui.with_layout(egui::Layout::right_to_left(egui::Align::Max), |ui| { ui.add_space(5.0); ui.label(RichText::new(eta(left)).font(theme::ui_font(13.0)).color(th.fg)) }); }
            }));
            // the total's chart (TotalChart): the last 90 s, a band per job stacked in the order they started
            let now = ui.input(|i| i.time);
            if !running.is_empty() && d.chart.last().is_none_or(|(t, _)| now - t >= 0.1) {
                let rates: Vec<(u64, f64)> = running.iter().map(|s| (s.id, s.speed)).collect();
                d.chart_peak = d.chart_peak.max(rates.iter().map(|r| r.1).sum());
                d.chart.push((now, rates));
                let cut = d.chart.iter().position(|(t, _)| *t >= now - 90.0).unwrap_or(0).max(d.chart.len().saturating_sub(900));
                d.chart.drain(..cut);
            }
            if jobs.is_empty() { d.chart.clear(); d.chart_peak = 0.0; }
            let busy = snaps.iter().any(|(f, _)| !f);
            if busy && d.chart.len() >= 2 {
                ui.add_space(10.0);
                egui::Frame::NONE.inner_margin(egui::Margin::symmetric(20, 0)).show(ui, |ui| total_chart(ui, &th, &d.chart, d.chart_peak));
            }
            let max = ui.ctx().input(|i| i.viewport().monitor_size).map(|m| m.y * 0.8).unwrap_or(900.0) - 80.0;
            egui::ScrollArea::vertical().max_height(max).auto_shrink([false, true]).show(ui, |ui| {
                egui::Frame::NONE.inner_margin(egui::Margin { left: 20, right: 20, top: 14, bottom: 8 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                    // in sections, as File Labs groups them: what needs you, what runs, what waits, what is done
                    let state = |j: &ferry::Job| { let p = j.snapshot().phase; if p == ferry::Phase::Conflicts { 0 } else if j.finished() { 3 } else if p == ferry::Phase::Queued { 2 } else { 1 } };
                    for (k, title) in ["Needs you", "Running", "Waiting", "Done"].into_iter().enumerate() {
                        let these: Vec<(&ferry::Job, Option<usize>)> = jobs.iter().zip(undo_of.iter().copied()).rev().filter(|(j, _)| state(j) == k).collect();
                        if these.is_empty() { continue; }
                        ui.label(RichText::new(title).font(theme::semibold(11.5)).color(muted(&th)));
                        for (job, at) in these { card(ui, &th, |ui| if job_card(ui, job, &th, false, at.is_some(), Some(&app.engine)) { undo_job = at; }); }
                    }
                    if jobs.iter().any(|j| j.finished()) && tab_with(ui, &th, None, "Clear finished", false, egui::vec2(9.0, 3.0)).clicked() { app.engine.remove_finished(); }
                });
            });
            if jobs.iter().any(|j| !j.finished()) { ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)); }
        });
        if !open { d.transfers = false; wins.remove("transfers"); }
        if undo_job.is_some() { app.undo_at(undo_job); }
    }

    // ---- History (History_Click): a menu hanging from the button's right edge, the closed tabs, then the folders visited ----
    if d.history {
        enum Go { Reopen, Closed(String), Folder(String), Clear }
        let mut go = None;
        let at = egui::Rect::from_min_max(d.history_at - egui::vec2(44.0, 0.0), d.history_at);
        let recent: Vec<String> = app.s.recent.iter().filter(|p| !p.eq_ignore_ascii_case(app.panes[side].dir())).take(25).cloned().collect();
        let closed = app.s.closed_tabs.clone();
        let mut folder_item = |ui: &mut egui::Ui, path: &str| -> bool {
            let name = Path::new(path.trim_end_matches('\\')).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string());
            let b = match crate::chrome::side_icon(&mut app.side_icons, &app.bg, path) {
                Some(t) => egui::Button::image_and_text(egui::Image::new(&t).fit_to_exact_size(egui::vec2(16.0, 16.0)), name),
                None => egui::Button::new(name),
            };
            ui.add(b.shortcut_text(menu_parent(path)).min_size(egui::vec2(ui.available_width(), 0.0))).on_hover_text(path).clicked()
        };
        let shown = egui::Area::new(egui::Id::new("history-menu")).order(egui::Order::Foreground).pivot(Align2::RIGHT_TOP).fixed_pos(egui::pos2(at.right(), at.bottom()))
            .show(ctx, |ui| egui::Frame::menu(ui.style()).show(ui, |ui| {
                // as wide as its longest line, flat rows lit only under the mouse, headers as quiet text: a Windows menu
                let longest = recent.iter().chain(&closed).map(|p| p.chars().count().min(70)).max().unwrap_or(0) as f32;
                ui.set_width((longest * 6.5 + 90.0).clamp(220.0, 520.0));
                ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                ui.spacing_mut().button_padding = egui::vec2(10.0, 5.0);
                ui.style_mut().spacing.item_spacing.y = 1.0;
                if !closed.is_empty() {
                    if ui.add(egui::Button::new("Reopen closed tab").shortcut_text("Ctrl+Shift+T").min_size(egui::vec2(ui.available_width(), 0.0))).clicked() { go = Some(Go::Reopen); }
                    ui.horizontal(|ui| { ui.add_space(10.0); ui.label(egui::RichText::new("Recently closed tabs").color(th.dim).size(11.5)); });
                    for p in &closed { if folder_item(ui, p) { go = Some(Go::Closed(p.clone())); } }
                    ui.separator();
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| { ui.add_space(10.0); ui.label(egui::RichText::new(if recent.is_empty() { "No recent folders yet" } else { "Recent folders" }).color(th.dim).size(11.5)); });
                ui.add_space(2.0);
                for p in &recent { if folder_item(ui, p) { go = Some(Go::Folder(p.clone())); } }
                if !recent.is_empty() {
                    ui.separator();
                    if ui.add(egui::Button::new("Clear history").min_size(egui::vec2(ui.available_width(), 0.0))).clicked() { go = Some(Go::Clear); }
                }
            }));
        let away = ctx.input(|i| i.pointer.any_pressed() || i.key_pressed(egui::Key::Escape)) && !shown.response.contains_pointer() && !ctx.input(|i| i.pointer.interact_pos().is_some_and(|p| at.contains(p)));
        let chose = go.is_some();
        match go {
            Some(Go::Reopen) => { let p = app.s.closed_tabs.remove(0); app.panes[side].new_tab(&p, true, &mut app.s, &app.bg); }
            Some(Go::Closed(p)) => { app.s.closed_tabs.retain(|c| c != &p); app.panes[side].new_tab(&p, true, &mut app.s, &app.bg); }
            Some(Go::Folder(p)) => app.panes[side].navigate(&p, None, true, &mut app.s, &app.bg),
            Some(Go::Clear) => { app.s.recent.clear(); app.s.closed_tabs.clear(); app.s.save(); }
            None => {}
        }
        if chose || away { d.history = false; }
    }

    if d.settings { settings(app, &mut d, ctx); }

    // ---- Help (HelpWindow): find, the topics on the left, every key and feature on the right ----
    if d.help {
        if !wins.contains_key("help") { d.help_focus = true; }
        let open = os_window(ctx, &mut wins, &look, "help", "Help \u{2014} File Labs", [900.0, 740.0], Some([560.0, 400.0]), egui::Margin { left: 18, right: 18, top: 14, bottom: 14 }, |ui| {
            let id = egui::Id::new("help-find");
            let out = egui::Frame::new().fill(th.veil(0x12)).corner_radius(rad(&th, 6.0)).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
                egui::TextEdit::singleline(&mut d.help_find).id(id).frame(false).margin(egui::Margin::ZERO).font(theme::ui_font(12.0)).text_color(th.fg)
                    .hint_text(RichText::new("Find a key or a feature").color(th.veil(0x66))).desired_width(f32::INFINITY).show(ui)
            }).inner;
            if std::mem::take(&mut d.help_focus) { out.response.request_focus(); }
            ui.add_space(12.0);
            let q = d.help_find.trim().to_lowercase();
            let hits: Vec<(&str, Vec<&(&str, &str)>)> = HELP.iter().map(|(s, rows)| (*s, rows.iter().filter(|(k, w)| q.is_empty() || k.to_lowercase().contains(&q) || w.to_lowercase().contains(&q) || s.to_lowercase().contains(&q)).collect::<Vec<_>>()))
                .filter(|(_, r)| !r.is_empty()).collect();
            let body = ui.available_rect_before_wrap();
            let mut jump = None;
            ui.scope_builder(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(body.min, egui::vec2(190.0, body.height()))), |ui| {
                egui::ScrollArea::vertical().id_salt("help-topics").max_height(body.height() - 32.0).show(ui, |ui| for (s, _) in &hits {
                    ui.add_space(1.0);
                    let g = ui.painter().layout(s.to_string(), theme::ui_font(12.0), Color32::PLACEHOLDER, 176.0);
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(190.0, g.size().y + 8.0), egui::Sense::click());
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.hovered() { ui.painter().rect_filled(rect, rad(&th, 5.0), th.veil(0x14)); }
                    ui.painter().galley(rect.min + egui::vec2(7.0, 4.0), g, if resp.is_pointer_button_down_on() { th.veil(0xD0).gamma_multiply(0.7) } else { th.veil(0xD0) });
                    if resp.clicked() { jump = Some(*s); }
                    ui.add_space(1.0);
                });
                // always here, for when the sidebar's own button is away
                let at = egui::Rect::from_min_size(egui::pos2(body.left(), body.bottom() - 26.0), egui::vec2(190.0, 26.0));
                let link = egui::Link::new(RichText::new("Buy me a pizza").font(theme::ui_font(12.0)).color(th.accent));
                if ui.put(at, link).on_hover_text("Optional. It goes toward code signing and a Steam listing.").clicked() { shell::open(std::path::Path::new(crate::settings::PIZZA_URL)); }
            });
            ui.scope_builder(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(egui::pos2(body.left() + 206.0, body.top()), body.max)), |ui| {
                let mut scroll = egui::ScrollArea::vertical().id_salt("help-sections").auto_shrink([false, false]);
                if d.help_q != q { d.help_q = q.clone(); scroll = scroll.vertical_scroll_offset(0.0); }
                scroll.show(ui, |ui| {
                    ui.set_width(ui.available_width() - 8.0);
                    let other = if th.light || th.mono { th.fg } else { theme::hex("#C9D3E0") };
                    for (n, (s, rows)) in hits.iter().enumerate() {
                        if n > 0 { ui.add_space(18.0); }
                        let head = ui.label(RichText::new(*s).font(theme::semibold(14.0)).color(th.fg));
                        if jump == Some(*s) { head.scroll_to_me(Some(egui::Align::TOP)); }
                        ui.add_space(6.0);
                        for (k, w) in rows {
                            ui.add_space(3.0);
                            let width = ui.available_width();
                            let kg = ui.painter().layout(k.to_string(), egui::FontId::monospace(11.5 * theme::k()), th.accent, 198.0);
                            let wg = ui.painter().layout(w.to_string(), theme::ui_font(12.0), other, width - 210.0);
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, kg.size().y.max(wg.size().y)), egui::Sense::hover());
                            ui.painter().galley(rect.min, kg, th.accent);
                            ui.painter().galley(rect.min + egui::vec2(210.0, 0.0), wg, other);
                            ui.add_space(3.0);
                        }
                    }
                    if hits.is_empty() { ui.label(RichText::new("Nothing matches.").font(theme::ui_font(12.0)).color(muted(&th))); }
                });
            });
        });
        if !open { d.help = false; d.help_find.clear(); wins.remove("help"); }
    }

    // ---- What's new (WhatsNewWindow): every release under its month at the left, the one picked at the right under its month's picture ----
    if d.whats_new {
        let all = releases();
        // each month's picture (Marketing\banners), for the releases of that month; earlier ones have none
        const BANNERS: [(&str, &[u8]); 5] = [("2026-09", include_bytes!("../assets/whatsnew-2026-09.jpg")), ("2026-10", include_bytes!("../assets/whatsnew-2026-10.jpg")),
            ("2026-11", include_bytes!("../assets/whatsnew-2026-11.jpg")), ("2026-12", include_bytes!("../assets/whatsnew-2026-12.jpg")),
            ("2027-01", include_bytes!("../assets/whatsnew-2027-01.jpg"))];
        let mut on = d.wn_on.min(all.len().saturating_sub(1));
        let month = all.get(on).map(|r| r.date.format("%Y-%m").to_string()).unwrap_or_default();
        let banner = d.banners.entry(month.clone()).or_insert_with(|| BANNERS.iter().find(|b| b.0 == month).and_then(|b| image::load_from_memory(b.1).ok()).map(|img| {
            let img = img.to_rgba8();
            ctx.load_texture(format!("whatsnew-{month}"), egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()), egui::TextureOptions::LINEAR)
        })).clone();
        let open = os_window(ctx, &mut wins, &look, "whatsnew", "What's new \u{2014} File Labs", [1240.0, 720.0], Some([700.0, 420.0]), egui::Margin { left: 18, right: 18, top: 16, bottom: 14 }, |ui| {
            let (down, up, close) = ui.input(|i| (i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::Enter)));
            if down { on = (on + 1).min(all.len() - 1); }
            if up { on = on.saturating_sub(1); }
            let body = ui.max_rect();
            let foot = body.bottom() - 40.0;
            // the releases, the shown one lit as a Tab
            ui.scope_builder(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(body.min, egui::pos2(body.left() + 200.0, foot))), |ui| {
                egui::ScrollArea::vertical().id_salt("wn-nav").auto_shrink([false, false]).show(ui, |ui| {
                    let mut month = String::new();
                    for (i, r) in all.iter().enumerate() {
                        let m = r.date.format("%B %Y").to_string();
                        if m != month {
                            ui.add_space(if month.is_empty() { 0.0 } else { 12.0 });
                            ui.horizontal(|ui| { ui.add_space(8.0); ui.label(RichText::new(&m).font(theme::ui_font(11.0)).color(muted(&th))); });
                            ui.add_space(4.0);
                            month = m;
                        }
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
                        let resp = resp.on_hover_text(&r.title).on_hover_cursor(egui::CursorIcon::PointingHand);
                        if i == on || resp.hovered() { ui.painter().rect_filled(rect.shrink2(egui::vec2(0.0, 1.0)), rad(&th, 5.0), th.veil(if i == on { 0x1A } else { 0x10 })); }
                        let ink = if i == on || resp.hovered() { th.veil(0xF0) } else { th.veil(0x80) };
                        ui.painter().text(egui::pos2(rect.left() + 9.0, rect.center().y), Align2::LEFT_CENTER, &r.version, theme::ui_font(12.0), ink);
                        let when = if i == 0 { "Latest".to_string() } else { r.date.format("%-d %b").to_string() };
                        ui.painter().text(egui::pos2(rect.right() - 9.0, rect.center().y), Align2::RIGHT_CENTER, when, theme::ui_font(11.0), muted(&th));
                        if resp.clicked() { on = i; }
                    }
                });
            });
            // the picture of its month (960 by 170, smaller in a narrower window), then its notes
            let Some(r) = all.get(on) else { return };
            ui.scope_builder(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(egui::pos2(body.left() + 216.0, body.top()), egui::pos2(body.right(), foot))), |ui| {
                if let Some(tex) = &banner {
                    let w = ui.available_width().min(960.0);
                    ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(w, w * 170.0 / 960.0)).corner_radius(rad(&th, 10.0)));
                    ui.add_space(14.0);
                }
                egui::ScrollArea::vertical().id_salt(("wn-notes", on)).auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 8.0);
                    ui.label(RichText::new(r.date.format("%-d %B %Y").to_string()).font(theme::ui_font(12.0)).color(muted(&th)));
                    ui.add_space(8.0);
                    let (point, para_ink, bold) = if th.light || th.mono { (th.fg, th.fg, th.fg) } else { (theme::hex("#D6DEEA"), theme::hex("#C9D3E0"), Color32::WHITE) };
                    for l in &r.lines {
                        let t = l.trim();
                        if let Some(p) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
                            ui.add_space(3.0);
                            ui.horizontal_top(|ui| {
                                ui.add_space(2.0);
                                ui.label(RichText::new("\u{2022}").font(theme::ui_font(12.0)).color(th.accent));
                                ui.add_space(10.0);
                                ui.add(egui::Label::new(rich(p, point, bold)).wrap());
                            });
                            ui.add_space(3.0);
                        } else if t.len() > 4 && t.starts_with("**") && t.ends_with("**") && !t[2..t.len() - 2].contains("**") {
                            ui.add_space(12.0);
                            ui.label(RichText::new(&t[2..t.len() - 2]).font(theme::semibold(13.0)).color(th.fg));
                            ui.add_space(4.0);
                        } else {
                            ui.add_space(4.0);
                            ui.add(egui::Label::new(rich(t, para_ink, bold)).wrap());
                            ui.add_space(6.0);
                        }
                    }
                });
            });
            ui.scope_builder(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(egui::pos2(body.left(), foot + 12.0), body.max)), |ui| {
                if pushes(ui, &th, &["Close"], true).is_some() || close { d.whats_new = false; }
            });
        });
        d.wn_on = on;
        if !open { d.whats_new = false; }
        if !d.whats_new { wins.remove("whatsnew"); }
    }

    // ---- the editor (EditorWindow): a tab per file ----
    if let Some(e) = &mut d.editor { if !editor::draw(e, ctx, &mut wins, &look) { d.editor = None; } }

    // a window closed some other way (Esc in the main window, its job done) forgets where it was
    let open = [("prompt", d.prompt.is_some()), ("confirm", d.confirm.is_some()), ("message", !d.messages.is_empty()), ("checksum", d.checksum.is_some()), ("newfile", d.newfile.is_some()), ("multirename", d.rename.is_some()),
        ("dupes", d.dupes.is_some()), ("dupes-notice", d.dupes.as_ref().is_some_and(|x| x.notice.is_some())), ("bin", d.bin.is_some()), ("transfers", d.transfers), ("help", d.help), ("whatsnew", d.whats_new), ("editor", d.editor.is_some()), ("editor-ask", d.editor.is_some()), ("quick", app.qv.open)];
    wins.retain(|k, _| open.iter().any(|(n, o)| n == k && *o));
    d.wins = wins;
    app.d = d;
}

/// What the Duplicates window asked for.
enum DupAct { Search, Stop, Add, TakeOut(usize), Delete, Move, Show(PathBuf) }

fn dupes_act(app: &mut App, d: &mut Dialogs, wins: &HashMap<&'static str, Win>, act: DupAct) {
    let Some(du) = &mut d.dupes else { return };
    match act {
        DupAct::Search => du.search(app.s.show_hidden, &app.bg),
        DupAct::Stop => { du.progress.stop.store(true, Relaxed); du.stopped = true; }
        DupAct::TakeOut(i) => { du.roots.remove(i); du.search(app.s.show_hidden, &app.bg); }
        DupAct::Add | DupAct::Move => {
            let add = matches!(act, DupAct::Add);
            let n = du.checked.len();
            if !add && du.chosen().is_none() { return; }
            let title = if add { "Also look for duplicates in".to_string() } else { format!("Move {n} file{} to which folder?", if n == 1 { "" } else { "s" }) };
            let (bg, owner) = (app.bg.clone(), hwnd_of(wins, "dupes"));
            std::thread::spawn(move || { shell::com_init_sta(); if let Some(p) = shell::pick_folder(owner, &title) { bg.send(Msg::DupFolder(add, p)); } });
        }
        DupAct::Delete => {
            let Some(paths) = du.chosen() else { return };
            let bytes: u64 = du.groups.iter().flatten().flatten().filter(|f| du.checked.contains(&f.path)).map(|f| f.size).sum();
            let loose = if du.by != tools::dupes::Match::Content { " These were matched by name, not by content: make sure they really are the same." } else { "" };
            let n = paths.len();
            d.confirm(format!("Send {n} file{} to the Recycle Bin?\n{}. One copy of each stays where it is.{loose}", if n == 1 { "" } else { "s" }, fmt_size(bytes as i64)), Confirmed::Recycle(paths));
        }
        DupAct::Show(path) => {
            let (dir, name) = (path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(), path.file_name().map(|n| n.to_string_lossy().into_owned()));
            let side = app.active;
            app.panes[side].navigate(&dir, name, true, &mut app.s, &app.bg);
        }
    }
}

/// A folder picked for the Duplicates window: one more place to search, or where the selected copies go.
/// The Recycle Bin's Restore and Delete, item by item so the status line counts ("Restoring 3 of 40…").
pub(crate) fn one_by_one(ids: &[String], doing: &str, done: &str, act: fn(&[String]) -> Result<(), String>, bg: &crate::pane::Bg) -> String {
    let (n, mut ok, mut last) = (ids.len(), 0, None);
    for (i, id) in ids.iter().enumerate() {
        if n > 1 { bg.send(Msg::BinStatus(format!("{doing} {} of {n}\u{2026}", i + 1))); }
        match act(std::slice::from_ref(id)) { Ok(()) => ok += 1, Err(e) => last = Some(e) }
    }
    match last { Some(e) if ok == 0 => e, Some(e) => format!("{done} {ok} item(s)  ·  {e}"), None => format!("{done} {ok} item(s)") }
}

pub fn dup_folder(app: &mut App, add: bool, path: PathBuf) {
    let Some(du) = &mut app.d.dupes else { return };
    if add {
        if !du.roots.iter().any(|r| r.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy())) { du.roots.push(path); }
        du.search(app.s.show_hidden, &app.bg);
    } else if let Some(paths) = du.chosen() {
        du.status = "Moving\u{2026} the progress is in the main window.".into();
        app.submit(ferry::Kind::Move, paths, path.to_string_lossy().into_owned());
    }
}

const HELP: &[(&str, &[(&str, &str)])] = &[
    ("The window", &[
        ("Two panes", "Two folders side by side, each with its own tabs. The active pane has the lighter surface and the accent edge; Tab switches. Ctrl+P shows one pane or two"),
        ("Top row", "The tabs. Drag its empty part (or File Labs' name at the top of the sidebar) to move the window, double-click it to maximize, right-click it for the window menu. Resting on the maximize button shows Windows' snap layouts"),
        ("Sidebar", "Quick access (the folders you pin), Favorites (Home, Desktop, Documents, Downloads, Pictures, Music, Videos, Recycle Bin), Drives with how full each one is, and a Folders tree. Click a section's header to fold it, drag a header to reorder; drag the sidebar's edge to widen it"),
        ("Bottom of the sidebar", "The Drop bin, then Check for updates, What's new, Help and Settings. Hover a button for its name. A Buy me a pizza button shows above them now and then; its X hides it for a while"),
        ("Summary cards", "Under the panes: the drive (free space, how full), this folder (its size, folders and files, and a bar of what it holds by kind: images, video, code…), and the selection — or, with nothing selected, the latest change in the folder"),
        ("Bottom bar", "The everyday commands with their keys, and the status line at its right"),
        ("History button", "Left of minimize: the recently closed tabs and the last 25 folders you visited. Click one to go back to it"),
    ]),
    ("Panes and tabs", &[
        ("Tab", "Switch to the other pane"),
        ("Ctrl+P", "One pane or two (also in Settings and the bottom bar)"),
        ("Ctrl+U", "Swap the two panes"),
        ("Ctrl+T", "New tab"),
        ("Ctrl+W", "Close the tab (pinned tabs stay)"),
        ("Ctrl+Shift+T", "Reopen the tab you closed last; the history button has the rest"),
        ("Ctrl+Tab / Ctrl+Shift+Tab", "Next / previous tab"),
        ("Middle-click a folder", "Open it in a new tab behind this one (a shortcut to a folder too): in the list, the sidebar, the folder tree, the path, and on Back, Forward and Up. On the empty part of the path: the folder above"),
        ("Middle-click a tab", "Close it"),
        ("Right-click a tab", "Pin or unpin it, or close the other tabs. Pinned tabs sit at the left, have no close button, are remembered and stay open"),
        ("Drag a tab", "Reorder, or drop it on the other pane to move it there"),
        ("Many tabs", "Below 120 px each they wrap into more rows, which stay where they are when you switch tabs"),
        ("A folder opened from outside", "From Explorer, another app, a shortcut or Win+E: if a tab already shows it, File Labs switches to that tab instead of opening a second one"),
        ("Double-click the splitter", "Make the two panes equal again"),
        ("Settings → Close the second pane with its last tab", "Closing the right pane's last tab (its ×, Ctrl+W or a middle click) hides the pane; Ctrl+P brings it back with that tab"),
        ("Tabs are remembered", "Every pane's tabs come back the next time File Labs starts"),
    ]),
    ("Moving around", &[
        ("Enter / F3", "Open"),
        ("Backspace / Alt+Up", "Up one folder; the folder you left stays selected"),
        ("Alt+Left / Alt+Right", "Back / Forward (also the mouse side buttons)"),
        ("Ctrl+L", "Type a path; matching folders are suggested, Tab completes, Down picks one. %USERPROFILE% and other variables work"),
        ("Chevron after a path segment", "The folders inside it, to jump sideways"),
        ("Just type (or Ctrl+F)", "Filters this folder from anywhere in the window, no click needed; Enter searches every subfolder, * and ? work, Down goes to the list, Esc clears"),
        ("Esc", "Leave search results"),
        ("Ctrl+D", "Pin the folder (or the selected folders) to Quick access; drag a pinned folder to reorder, right-click it to move or remove it"),
        ("Quick access lists", "Several lists with names you choose: the ··· on Quick access' header, or a right-click on the header, switches between them and adds, renames, reorders or deletes them. Ctrl+D pins to the list shown"),
        ("Pin by dragging", "Drag a folder, a shortcut to one, or a tab onto Quick access: it is pinned where the line shows. Nothing is copied or moved"),
        ("Middle-click empty space", "With Settings → Middle-click autoscroll on: a round marker where you clicked, and the list scrolls toward the pointer, faster the further it is. A left or middle click stops it (or letting go, if you held the button). Settings can keep it to up and down"),
        ("\\\\server", "Type a server's name to see its shared folders; going up from a share comes back to that list"),
    ]),
    ("Files", &[
        ("Ctrl+C / Ctrl+X / Ctrl+V", "Copy, cut, paste, also with Explorer. Right-click a folder, or a shortcut to one, → Paste into folder puts the files in it"),
        ("F2", "Rename in place; with several selected, rename them all: a pattern with [N] name, [C] counter and [E] extension, find and replace, and a preview of every new name"),
        ("Click a selected name", "Rename it, as in Explorer: a slow second click, not a double-click"),
        ("Drag files", "Same drive: move. Other drive: copy. Ctrl copies, Shift moves — to the other pane, Explorer or another app. The folder they would go into lights up; a shortcut to a folder takes them into that folder. The wheel scrolls the list while you drag"),
        ("Drop on the drive strip", "The thin bar between the path and the files: whatever is dropped there goes into the folder shown, whatever is selected"),
        ("Ctrl+drag in the same folder", "Duplicate, as in Explorer: “name - Copy.ext”, then “name - Copy (2).ext”; folders too. Pasting copied files into their own folder does the same"),
        ("F7 / Ctrl+Shift+N", "New folder"),
        ("Ctrl+N", "New file: the types Explorer's New menu offers, plus text, Markdown, JSON, CSV, PowerShell and batch"),
        ("F8 / Del", "Delete to the Recycle Bin; on a drive with its Recycle Bin turned off, or on the network, it asks first, since that delete is for good"),
        ("Shift+Del, Enter", "Delete permanently; the next file is selected, to carry on from there"),
        ("Ctrl+Z", "Undo the last copy, move, rename, new file or folder, zip, extract or shortcut"),
        ("Ctrl+Shift+C", "Copy the selected paths as text; Copy name is in the right-click menu"),
        ("Alt+Enter", "Properties; with several items selected, Windows' combined dialog with their total size"),
        ("Enter on a script", "Runs .bat and .cmd files in their own folder, as Explorer does; F4 edits them. .ps1 opens in the editor"),
        ("Recycle Bin", "In Favorites: what was deleted, from where and when; Restore puts items back, and it can delete them for good or empty the bin"),
    ]),
    ("Copy, move and the Drop bin", &[
        ("Transfers", "Every copy and move is a card in the Transfers window, which opens with it and comes forward when files already exist (the Transfers button at the bottom brings it back): one scan first (so the time left is real), progress, speed over time as a chart, pause, cancel. Several to the same drive run one after another; to different drives, together"),
        ("Files already there", "One question for the whole transfer, inside its card: Keep both, Replace if newer, Replace, or Skip"),
        ("Moving on one drive", "Instant at any size: nothing is copied, the files are renamed into place. A folder moved onto a folder of the same name is merged, file by file"),
        ("Settings → Transfers → Verify", "Reads both copies back after copying and compares them (xxHash3)"),
        ("Ctrl+F5 / F6", "Copy / move the selection to the other pane (with one pane, the first press brings it back)"),
        ("Right-click → Copy to / Move to", "The folders your copies and moves went to lately, or Choose a folder…"),
        ("Right-click → Group into new folder…", "Makes a folder here, named as you like, and moves the selected items into it. Ctrl+Z puts them back"),
        ("Drop bin", "Collect files from several folders, then send them all at once: drag them onto the bin button at the bottom of the sidebar (or onto the open bin), or press Ctrl+B on a selection. Go to the destination and press Copy here or Move here. The bin only remembers the files; nothing moves until you press one of those"),
        ("Ctrl+B", "Add the selection to the Drop bin"),
    ]),
    ("Selecting", &[
        ("Drag on empty space", "Select with a rectangle; Ctrl adds to the selection. In the Recycle Bin, from anywhere, with either button"),
        ("Click on empty space", "Clears the selection; Up and Down carry on from the file you were on"),
        ("Right-drag", "Select with a rectangle from anywhere in the list; letting go opens the menu for what it selected. A plain right-click works as before"),
        ("Num +", "Select by pattern, like *.jpg;*.png"),
        ("Num −", "Deselect by pattern"),
        ("Num *", "Invert the selection"),
    ]),
    ("Search and preview", &[
        ("Filter box", "At the right of the path: typing filters this folder; Enter searches every subfolder and shows where each result was found. Esc leaves the results"),
        ("Search terms", "In the filter box, beside the words of the name: size:>10MB, size:<1KB, size:10MB-1GB · within:today, within:7d (d, w, m, y) · after:2026-10-01, before:2026-01-01 · re:\"^IMG_\\d+\" for a regular expression · content:\"some text\" to look inside files (on Enter, up to 64 MB). The funnel button beside the box writes them for you"),
        ("Space", "Quick View: pictures, video and audio (←/→ skip 5 s), PDF, text and code, zip contents, fonts, folders, and a hex view for anything else; Windows' own previewers where installed. Up/Down move through the list while it is open; Space or Esc closes it"),
        ("Alt+P", "Preview pane: the selected file beside the panes, following the active pane; drag its edge to size it"),
        ("Settings → Files → QuickLook", "Space opens QuickLook instead, when it is installed and running"),
        ("Backups", "Stash and Backup Labs backups show what is inside them (apps, mail folders, files) in the preview, and open in their app"),
        ("Videos Reel knows", "With Reel installed, its poster, title and whether you watched it, above the video's preview"),
    ]),
    ("Tools", &[
        ("F4", "Edit in the built-in code editor: tabs, syntax colouring, a status bar for encoding, line endings, indentation and language, Markdown preview (Ctrl+Shift+V). It reopens what you had open"),
        ("Right-click → Compare in editor", "Two selected files side by side in the editor"),
        ("Shift+F2", "Compare the two panes: on each side, what the other lacks or has older (or of another size) is selected"),
        ("Right-click → Find duplicates…", "Files that are exactly alike in this folder, and in its subfolders if you tick that, plus shortcuts that open the same thing. Select extra copies keeps the oldest of each; send the rest to the Recycle Bin or move them. It works in the background, with progress and Stop"),
        ("Compress to ZIP / Extract", "From the right-click menu. Extract here first checks that nothing would be overwritten"),
        ("Inside an archive", "Enter on a ZIP, TAR or TAR.GZ opens it like a folder. Enter on a file inside opens a copy of it; Ctrl+F5 or Extract to… takes the selection out (nothing already there is overwritten); with a ZIP, Del takes items out of it and dropping or pasting files adds them"),
        ("Disk images", "Right-click an ISO, IMG, VHD or VHDX → Mount: Windows mounts it and it opens as a new drive. Eject is in the drive's right-click menu"),
        ("Checksum (SHA-256)", "Of one file, in a window you can copy from; a hash already on the clipboard is compared with it"),
        ("Create shortcut", "“name - Shortcut” beside the original"),
        ("Run as administrator", "For programs, scripts and installers"),
        ("Ctrl+`", "A terminal in this folder (Windows Terminal, or PowerShell)"),
        ("Windows menu…", "Windows' own right-click menu, with everything other apps add to it. Settings → Files makes it the default right-click"),
        ("Show in File Explorer", "Opens Explorer on the item, for the rare thing only Explorer does"),
        ("Edit with Notepad++", "When Notepad++ is installed"),
    ]),
    ("View", &[
        ("Ctrl+Shift+1…6", "Details, List, icons M, L, XL, huge"),
        ("Ctrl+wheel", "Zoom through the views"),
        ("Right-click empty space → View", "The same five views, from the menu"),
        ("Click a column header", "Sort; the selected file stays in sight. Each folder remembers its own order"),
        ("Drag a column's edge", "Widen it; once you size Name yourself it stays, and a wide list scrolls sideways. Double-click Name's edge to let it fill the pane again"),
        ("Colours by age", "The bar at the left of each row and the age badge go from red (minutes ago) through orange and yellow to blue-grey (a year): what changed lately stands out"),
        ("Sync badges", "Google Drive, Nextcloud and other apps' status icons, on the file icons as in Explorer, updated live"),
        ("Ctrl+H", "Show hidden files"),
        ("F5 / Ctrl+R", "Refresh and measure folder sizes again"),
        ("Folder sizes", "Measured in the background and remembered, so a big drive shows its folders' sizes at once the next time"),
    ]),
    ("Windows integration", &[
        ("Settings → Use File Labs as the default file manager", "Folders and drives you open anywhere in Windows open in File Labs; switching it off gives them back to what had them before"),
        ("Win+E", "Opens File Labs, or brings it forward, while it is the default file manager. Settings can leave Win+E to File Explorer"),
        ("Show in folder", "When another app asks Explorer to show a file (Open path in Everything, Show in folder in a browser), File Labs opens its folder with the file selected"),
        ("Right-click a drive or a folder in the sidebar", "Windows' own menu for it: Properties, Eject, Format, BitLocker and what other apps add"),
        ("Ctrl+G in an Open or Save dialog", "Takes the dialog to the folder File Labs is showing (while File Labs is the default file manager)"),
        ("Settings → Close to the notification area", "Closing hides File Labs next to the clock instead of quitting, so it opens again at once. Click the icon to bring it back; right-click it → Quit to really close"),
    ]),
    ("Works with other apps", &[
        ("Scan with SpaceScan", "What takes the room in a folder or drive"),
        ("Add to Shelf", "Folders and games (.exe) into Shelf's library"),
        ("Add to Reel", "Folders and videos into Reel"),
        ("Back up with Backup Labs", "The selection, or the folder you are in"),
        ("Archive Labs", "Open, extract and make 7z, ZIP, RAR and TAR archives. Shows once Archive Labs is installed"),
        ("Lume", "Your Quick access folders show up in Lume's search"),
        ("Not installed?", "Each of these opens the app's page instead. Settings → Works with lists them"),
    ]),
    ("Settings and updates", &[
        ("Ctrl+,", "Settings: appearance (backdrop, opacity, background picture, accent colour, row height, text size per area, summary cards, animations), files, the right-click menu, transfers, Windows integration, about"),
        ("Updates", "File Labs checks every hour. A new version downloads by itself, is checked against GitHub's published SHA-256, and installs when you press Install: at the bottom of the sidebar, in Settings or in the menu of the icon by the clock"),
        ("What's new", "Every release's notes, by month, from the button at the bottom of the sidebar. It opens by itself after an update"),
        ("Settings → Reset to defaults", "Every setting back to how File Labs comes, after asking; each card has its own Reset. Windows integration, tabs and Quick access stay. A double-click on a slider's handle resets just that slider"),
        ("Tooltips", "Wait 1.5 s before they show, each one; Settings → Files → Tooltip delay changes that, from the next start"),
        ("F1", "This help"),
    ]),
];

/// A copy or move: its title, where it goes, progress, its questions and buttons. In the Transfers window, and on its
/// card under the panes (`card`: no speed chart, fewer lines).
/// A transfer's card; true when its Undo button was clicked (`undo`: there is still something of it to undo).
/// `dismiss`: a finished card can be taken off the list (the Transfers window).
pub fn job_ui(ui: &mut egui::Ui, job: &ferry::Job, th: &theme::Theme, card: bool, undo: bool) -> bool { job_card(ui, job, th, card, undo, None) }

pub fn job_card(ui: &mut egui::Ui, job: &ferry::Job, th: &theme::Theme, card: bool, undo: bool, dismiss: Option<&ferry::Engine>) -> bool {
    use ferry::Phase as P;
    let mut undone = false;
    let s = job.snapshot();
    let hue = theme::hex(JOB_HUES[((s.id.max(1) - 1) % 6) as usize]); // its band's colour in the chart
    let finished = job.finished();
    let asking = s.phase == P::Conflicts;
    let copying = matches!(s.phase, P::Copying | P::Verifying);
    // on the left a tile in the job's colour with a sign for what it is doing, read before any word of the card
    let glyph = match s.phase { P::Queued => '\u{E823}', P::Scanning => '\u{E721}', P::Conflicts => '\u{E897}', P::Done => '\u{E73E}', P::Cancelled | P::Failed => '\u{E711}',
        _ => if s.paused { '\u{E769}' } else if s.kind == ferry::Kind::Move { '\u{E8DE}' } else { '\u{E8C8}' } };
    ui.horizontal_top(|ui| {
        let (tile, _) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::hover());
        let tile = tile.translate(egui::vec2(0.0, 1.0));
        ui.painter().rect_filled(tile, rad(th, 8.0), hue.gamma_multiply(0.2));
        ui.painter().text(tile.center(), egui::Align2::CENTER_CENTER, glyph, theme::icons(15.0), hue);
        ui.add_space(4.0);
        ui.vertical(|ui| {
            // what and where, with its buttons at the end of that line
            ui.horizontal(|ui| {
                ui.set_min_height(34.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let round = |ui: &mut egui::Ui, g: char, tip: &str| {
                        let (r, resp) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::click());
                        let resp = resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand);
                        let r2 = if resp.is_pointer_button_down_on() { r.shrink(1.0) } else { r };
                        ui.painter().circle_filled(r2.center(), r2.width() / 2.0, th.veil(if resp.hovered() { 0x33 } else { 0x14 }));
                        ui.painter().text(r2.center(), egui::Align2::CENTER_CENTER, g, theme::icons(10.0), th.fg);
                        resp.clicked()
                    };
                    if finished { if let Some(engine) = dismiss { if round(ui, '\u{E711}', "Dismiss") { engine.dismiss(job.id()); } } }
                    else { if round(ui, '\u{E711}', "Cancel") { job.cancel(); } }
                    if copying && round(ui, if s.paused { '\u{E768}' } else { '\u{E769}' }, if s.paused { "Resume" } else { "Pause" }) { if s.paused { job.resume() } else { job.pause() } }
                    if undo && finished { undone = ui.small_button("Undo").on_hover_text("Take back what this transfer did, also when it was cancelled or stopped halfway").clicked(); }
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(RichText::new(&s.title).font(theme::semibold(13.0))).truncate());
                        ui.add(egui::Label::new(dim(format!("to {}", s.dest.display()), th)).truncate()).on_hover_text(s.dest.display().to_string());
                    });
                });
            });
            // its bar, where there is progress to show: not on a job that waits, asks, or has ended
            let part = if s.total_bytes > 0 { s.done_bytes as f32 / s.total_bytes as f32 } else if s.total_files > 0 { s.done_files as f32 / s.total_files as f32 } else { 0.0 };
            if copying || s.phase == P::Scanning {
                ui.add_space(6.0);
                let (bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.0), egui::Sense::hover());
                ui.painter().rect_filled(bar, egui::CornerRadius::same(3), th.veil(0x1A));
                ui.painter().rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2(bar.width() * part.clamp(0.0, 1.0), 6.0)), egui::CornerRadius::same(3), hue);
            }
            // the figures, how much on the left, how far and how long on the right
            if !finished && !matches!(s.phase, P::Queued | P::Scanning) && !asking {
                let files = |n: u64| format!("{} file{}", crate::pane_ui::group(n as usize), if n == 1 { "" } else { "s" });
                let amount = format!("{} of {} · {} of {}", fmt_size(s.done_bytes as i64), fmt_size(s.total_bytes as i64), crate::pane_ui::group(s.done_files as usize), files(s.total_files));
                let pct = format!("{:.0}%", part * 100.0);
                let pace = if s.paused || s.speed <= 0.0 { pct } else { format!("{pct} · {}/s{}", fmt_size(s.speed as i64), s.eta_secs.map(|e| format!(" · {}", eta(e))).unwrap_or_default()) };
                ui.add_space(2.0);
                ui.horizontal(|ui| { ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.label(dim(pace, th)); ui.add(egui::Label::new(dim(amount, th)).truncate()); }); });
            }
            // the file being copied now
            if copying && !s.current.is_empty() { ui.add(egui::Label::new(RichText::new(&s.current).size(11.0).color(muted(th).gamma_multiply(0.75))).truncate()); }
            // the speed of the last minute and a half
            if copying && s.samples.len() > 2 && !card {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::hover());
                let top = s.samples.iter().cloned().fold(1.0f32, f32::max);
                let pts: Vec<egui::Pos2> = s.samples.iter().enumerate().map(|(i, v)| egui::pos2(rect.left() + rect.width() * i as f32 / (s.samples.len() - 1) as f32, rect.bottom() - 2.0 - (rect.height() - 4.0) * v / top)).collect();
                ui.painter().add(egui::Shape::line(pts, egui::Stroke::new(1.5_f32, hue)));
            }
            // the first error itself and how many more, then the notes; all errors (50 at most) on hover
            let mut line: Vec<String> = Vec::new();
            if let Some(first) = s.errors.first() { line.push(if s.errors.len() > 1 { format!("{first} (and {} more)", s.errors.len() - 1) } else { first.clone() }); }
            line.extend(job.notes().iter().cloned());
            if !line.is_empty() {
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(line.join("  ·  ")).color(theme::hex("#F87171")).size(11.0)).truncate()).on_hover_text(s.errors.iter().take(50).cloned().collect::<Vec<_>>().join("\n"));
            }
            if asking {
                ui.add_space(8.0);
                ui.label(RichText::new(if s.conflicts == 1 { "1 file already exists in the destination".to_string() } else { format!("{} files already exist in the destination", crate::pane_ui::group(s.conflicts as usize)) }).color(theme::hex("#FFD23F")).font(theme::semibold(12.0)));
                ui.add_space(4.0);
                egui::ScrollArea::vertical().max_height(96.0).id_salt(("conflicts", s.id)).show(ui, |ui| {
                    for c in job.conflict_details().iter() {
                        // the name on the left, cut short before the sizes and dates on the right
                        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), egui::Sense::hover());
                        let detail = format!("{} {}  →  {} {}", fmt_size(c.source_size as i64), date_text(filetime_of(c.source_modified)), fmt_size(c.target_size as i64), date_text(filetime_of(c.target_modified)));
                        let g = ui.painter().layout_no_wrap(detail, theme::ui_font(11.0), muted(th));
                        let dw = g.size().x;
                        ui.painter().galley(egui::pos2(row.right() - dw, row.center().y - g.size().y / 2.0), g, muted(th));
                        cell(ui, egui::Rect::from_min_max(row.min, egui::pos2(row.right() - dw - 12.0, row.bottom())), &c.name, 11.0, th.fg, false);
                    }
                });
                ui.add_space(8.0);
                // four equal buttons on one row, Keep both lit
                ui.columns(4, |cols| for (i, (label, policy)) in [("Keep both", ferry::Policy::KeepBoth), ("Replace if newer", ferry::Policy::ReplaceIfNewer), ("Replace", ferry::Policy::Replace), ("Skip", ferry::Policy::Skip)].into_iter().enumerate() {
                    let b = egui::Button::new(RichText::new(label).size(11.5)).fill(if i == 0 { th.veil(0x26) } else { th.veil(0x0F) }).min_size(egui::vec2(cols[i].available_width(), 26.0));
                    if cols[i].add(b).clicked() { job.answer(policy); }
                });
            }
        });
    });
    undone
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
    pub update: String,                  // Check for updates' answer
    look: Option<(String, i32, String)>, // theme, backdrop and accent the backdrop was last set for
}

/// File Labs' corner radii (r5, r7, r12…) times the theme's roundness, as Themes.cs scales them (8 is File Labs' own).
fn rad(th: &theme::Theme, v: f32) -> egui::CornerRadius { egui::CornerRadius::same((v * th.radius / 5.0).round().min(th.radius) as u8) }
/// File Labs' muted text (#8A97AA); the theme's own in the light and terminal themes.
pub(crate) fn muted(th: &theme::Theme) -> Color32 { if th.light || th.mono { th.dim } else { theme::hex("#8A97AA") } }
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

/// The folder a path is in, short enough for a menu: past 40 characters, "C:\\…\\Projects\\Site".
fn menu_parent(path: &str) -> String {
    let dir = Path::new(path.trim_end_matches('\\')).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    let parts: Vec<&str> = dir.split('\\').collect();
    if dir.chars().count() <= 40 || parts.len() <= 3 { dir } else { format!("{}\\\u{2026}\\{}\\{}", parts[0], parts[parts.len() - 2], parts[parts.len() - 1]) }
}

/// Each copy's colour, by the order it started: its band in the chart.
const JOB_HUES: [&str; 6] = ["#4C8DFF", "#5DCAA5", "#F0997B", "#ED93B1", "#AFA9EC", "#FAC775"];

/// A round number at or above the fastest seen, never below 50 MB/s.
fn nice_ceiling(bps: f64) -> f64 {
    let mb = bps.max(50e6) / 1e6;
    let mag = 10f64.powf(mb.log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().find(|x| mb <= x * mag).unwrap_or(10.0) * mag * 1e6
}
fn axis_speed(bps: f64) -> String { if bps >= 1e6 { format!("{} MB/s", (bps / 1e6).round()) } else { format!("{} KB/s", (bps / 1e3).round()) } }

/// File Labs' TotalChart, 104 high: three hairlines with their speeds, a band per job (its line, its fill thinning
/// downwards, a dot where it is now), "90 s ago … now" under it.
fn total_chart(ui: &mut egui::Ui, th: &theme::Theme, samples: &[(f64, Vec<(u64, f64)>)], peak: f64) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 104.0), egui::Sense::hover());
    let (pad_t, floor) = (rect.top() + 14.0, rect.bottom() - 18.0);
    let ceiling = nice_ceiling(peak);
    let p = ui.painter();
    let quiet = muted(th);
    let line_y = |f: f32| (pad_t + (floor - pad_t) * f).round() + 0.5;
    for f in [0.0, 0.5, 1.0] { p.hline(rect.x_range(), line_y(f), egui::Stroke::new(1.0_f32, th.veil(0x1A))); }
    let (first, last) = (samples[0].0, samples[samples.len() - 1].0);
    let span = (last - first).max(0.001);
    let right = rect.width() - 4.0;
    let x = |i: usize| rect.left() + ((samples[i].0 - first) / span) as f32 * right;
    let y = |v: f64| pad_t + (floor - pad_t) * (1.0 - (v / ceiling).min(1.0) as f32);
    let mut ids: Vec<u64> = samples.iter().flat_map(|s| s.1.iter().map(|r| r.0)).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut below = vec![0.0f64; samples.len()];
    for id in ids {
        // evened out over the last 0.8 s: ten readings a second drew a saw's edge, not a speed
        let raw: Vec<f64> = samples.iter().map(|s| s.1.iter().find(|r| r.0 == id).map(|r| r.1).unwrap_or(0.0)).collect();
        let top: Vec<f64> = (0..raw.len()).map(|i| { let a = i.saturating_sub(7); below[i] + raw[a..=i].iter().sum::<f64>() / (i - a + 1) as f64 }).collect();
        let c = theme::hex(JOB_HUES[((id.max(1) - 1) % 6) as usize]);
        // the fill: a strip per step, fuller under the line
        let mut mesh = egui::Mesh::default();
        for i in 0..samples.len() {
            let (xi, yt, yb) = (x(i), y(top[i]), y(below[i]));
            let k = mesh.vertices.len() as u32;
            mesh.colored_vertex(egui::pos2(xi, yt), c.gamma_multiply(0.4));
            mesh.colored_vertex(egui::pos2(xi, yb), c.gamma_multiply(0.1));
            if i > 0 { mesh.add_triangle(k - 2, k - 1, k); mesh.add_triangle(k - 1, k, k + 1); }
        }
        p.add(mesh);
        let pts: Vec<egui::Pos2> = (0..samples.len()).map(|i| egui::pos2(x(i), y(top[i]))).collect();
        p.add(egui::Shape::line(pts, egui::Stroke::new(1.75_f32, c)));
        if samples[samples.len() - 1].1.iter().any(|r| r.0 == id) { p.circle_filled(egui::pos2(rect.left() + right, y(top[top.len() - 1])), 3.0, c); }
        below = top;
    }
    let say = |text: String, at: egui::Pos2, align: Align2| { p.text(at, align, text, theme::ui_font(10.5), quiet); };
    say(axis_speed(ceiling), egui::pos2(rect.left(), line_y(0.0) - 2.0), Align2::LEFT_BOTTOM);
    say(axis_speed(ceiling / 2.0), egui::pos2(rect.left(), line_y(0.5) - 2.0), Align2::LEFT_BOTTOM);
    if span >= 1.0 { say(format!("{} s ago", span.round()), egui::pos2(rect.left(), floor + 4.0), Align2::LEFT_TOP); }
    say("now".into(), egui::pos2(rect.right(), floor + 4.0), Align2::RIGHT_TOP);
}

/// One release of the notes in whatsnew.txt.
struct Release { version: String, date: chrono::NaiveDate, title: String, lines: Vec<String> }

/// The releases, newest first, read once from the notes built into the exe.
fn releases() -> &'static [Release] {
    static ALL: std::sync::OnceLock<Vec<Release>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let mut list: Vec<Release> = Vec::new();
        for line in include_str!("whatsnew.txt").lines() {
            let parts: Vec<&str> = line.strip_prefix("## ").map(|h| h.splitn(3, " | ").collect()).unwrap_or_default();
            if let [v, d, t] = parts[..] {
                if let Ok(date) = chrono::NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d") { list.push(Release { version: v.trim().into(), date, title: t.trim().into(), lines: Vec::new() }); }
            } else if !(line.starts_with("# ") || line.trim().is_empty()) {
                if let Some(r) = list.last_mut() { r.lines.push(line.into()); }
            }
        }
        list
    })
}

/// A line of the notes with its **bold** parts semibold and brighter.
fn rich(text: &str, ink: Color32, bold: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    for (i, part) in text.split("**").enumerate().filter(|(_, p)| !p.is_empty()) {
        let (font, color) = if i % 2 == 1 { (theme::semibold(12.0), bold) } else { (theme::ui_font(12.0), ink) };
        job.append(part, 0.0, egui::TextFormat { font_id: font, color, line_height: Some(18.0), ..Default::default() });
    }
    job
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
    let r = t.radius as u8;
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
        if i == 1 { p.rect_filled(row, egui::CornerRadius::same((2.0 * t.radius / 5.0).round() as u8), accent); }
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
        .with_position(d.settings_win.at.unwrap_or_default()).with_transparent(true).with_resizable(true).with_decorations(false).with_icon(crate::icon());
    if std::env::var("FLR_NOACTIVATE").is_ok() { builder = builder.with_active(false); }
    let look = |s: &crate::settings::Settings| (s.theme.clone(), s.accent.clone(), s.accent_strength, s.backdrop, s.opacity, s.tip_delay, s.animations);
    let before = look(&app.s);
    let before_files = (app.s.show_hidden, app.s.dots_hidden, app.s.shortcuts_with_folders, app.s.text_scale, app.s.folder_sizes);
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("settings"), builder, |ctx, _| {
        if ctx.input(|i| i.viewport().close_requested()) { d.settings = false; }
        if d.settings_win.hwnd == 0 { d.settings_win.hwnd = crate::chrome::own_window(SETTINGS_TITLE, app.hwnd); crate::chrome::hide_system_caption(d.settings_win.hwnd); }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(app.th.window)).show(ctx, |ui| { let th = app.th.clone(); title_bar(ui, &th, SETTINGS_TITLE, true); window_ui(app, d, ui) });
        crate::chrome::resize_edges(ctx, ctx.input(|i| i.viewport().maximized.unwrap_or(false)));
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
    let full = ui.available_rect_before_wrap(); // under the title bar
    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    ui.spacing_mut().scroll = egui::style::ScrollStyle { bar_width: 6.0, floating: false, bar_inner_margin: 2.0, bar_outer_margin: 2.0, ..egui::style::ScrollStyle::solid() };
    // the pages, on the left
    let (fill, on_ink) = selection(&th);
    let mut y = full.top() + 16.0;
    for (i, (sign, name)) in PAGES.iter().enumerate() {
        let name_g = ui.painter().layout_no_wrap(name.to_string(), theme::ui_font(12.0), Color32::PLACEHOLDER);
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
    let mut check_update = false;
    let sw = &mut d.settings_win;
    let s = &mut app.s;
    match sw.page {
        0 => {
            card(ui, th, |ui| {
                heading(ui, th, "Theme", None);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                    for t in theme::all() {
                        if theme_card(ui, th, &t, s.theme == t.id).on_hover_text(t.name).clicked() && s.theme != t.id { s.theme = t.id.to_string(); }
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

                label(ui, th, "Graphics");
                const R: [&str; 3] = ["opengl", "directx", "vulkan"];
                if let Some(i) = segs(ui, th, &["OpenGL", "DirectX", "Vulkan"], R.iter().position(|r| *r == s.renderer), &[]) { s.renderer = R[i].to_string(); }
                hint(ui, th, "What draws File Labs' windows; the change takes effect the next time File Labs starts. Try another if the window stays blank or pale after the PC wakes. Blur and Tint need OpenGL: DirectX and Vulkan draw the window solid. A PC without a driver for the one picked keeps OpenGL.");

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
                    if slider_row(ui, th, name, 70.0, 12.0, &mut pct, (70.0, 150.0, 5.0, 100.0), &|v| format!("{v:.0}%"), true) { s.scale[i] = pct / 100.0; }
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
                label(ui, th, "Measure folder sizes");
                if let Some(i) = segs(ui, th, &["Everywhere", "Local drives only", "Off"], Some(s.folder_sizes as usize), &[]) { s.folder_sizes = i as u8; }
                hint(ui, th, "Folders show their size, measured in the background and remembered. Network shares and network drives are slower to measure: Local drives only leaves them blank, and Off measures nothing.");
                switch(ui, th, &mut s.confirm_recycle, "Ask before deleting to the Recycle Bin", true, 0.0);
                hint(ui, th, "Delete, F8 and Delete in the menu ask first, as Shift+Delete does. Off: they go to the Recycle Bin at once, and Ctrl+Z brings them back.");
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
            if switch(ui, th, &mut default, "Use File Labs as the default file manager", !test_copy, 0.0) {
                shell::set_default_file_manager(default, &exe, s.take_win_e);
                if let Some(h) = &app.host { h.hook_win_e(default && s.take_win_e); h.tray(crate::stays(s)); }
            }
            hint(ui, th, "Opening a folder or drive (desktop, Start, other apps) and Win+E open File Labs instead of File Explorer. Only your user account is changed, and switching this off removes everything it added. If you move FileLabs.exe, switch it off and on again. Win+E is caught by File Labs itself, so while this is on, closing the window keeps it by the clock and it starts hidden when you sign in.");
            if switch(ui, th, &mut s.take_win_e, "Win+E opens File Labs", !test_copy && default, 22.0) {
                shell::set_win_e(s.take_win_e, &exe);
                if let Some(h) = &app.host { h.hook_win_e(s.take_win_e); h.tray(crate::stays(s)); }
            }
            hint_in(ui, th, "Off: Win+E keeps opening File Explorer while folders still open in File Labs.", 22.0);
            if switch(ui, th, &mut s.close_to_tray, "Close to the notification area", app.host.is_some(), 0.0) {
                if let Some(h) = &app.host { h.tray(crate::stays(s)); }
                if !s.close_to_tray && !test_copy && shell::starts_with_windows() { shell::set_start_with_windows(false, &exe); }
            }
            hint(ui, th, "Closing the window hides File Labs next to the clock instead of quitting, so it opens again at once. Click its icon to bring it back; right-click the icon \u{2192} Quit to really close.");
            let mut start = shell::starts_with_windows();
            if switch(ui, th, &mut start, "Start with Windows, hidden next to the clock", !test_copy && app.host.is_some(), 22.0) {
                shell::set_start_with_windows(start, &exe);
                if start && !s.close_to_tray { s.close_to_tray = true; if let Some(h) = &app.host { h.tray(true); } }
            }
            hint_in(ui, th, "Off unless you turn it on. File Labs starts when you sign in and waits by the clock, so even the first window of the day opens at once; this also turns on Close to the notification area. It uses some memory while it waits.", 22.0);
        }),
        _ => {
            card(ui, th, |ui| {
                heading(ui, th, "About", None);
                para(ui, format!("File Labs {} \u{00B7} Protagonist Labs\nTransfers run on the Ferry engine. Settings live in {}", crate::VERSION, s.dir.display()), 12.0, muted(th), 0.0);
                // the last start, from startup.log (a start hidden at sign-in isn't timed: the one before shows)
                if let Some(last) = std::fs::read_to_string(s.dir.join("startup.log")).ok().and_then(|t| t.lines().last().map(str::to_string)) {
                    ui.add_space(6.0);
                    para(ui, format!("Last start: {last}"), 12.0, muted(th), 0.0);
                }
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    match &app.updates.ready {
                        Some((r, _)) => if tab_button(ui, th, &format!("Install version {}", r.version), egui::vec2(12.0, 6.0)).clicked() { app.install_wanted = true; },
                        None => if tab_button(ui, th, "Check for updates", egui::vec2(12.0, 6.0)).clicked() { check_update = true; },
                    }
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
    if check_update { d.settings_win.update = "Checking\u{2026}".into(); app.check_update(true); }
    if let Some((groups, text)) = reset { d.confirm(text.to_string(), Confirmed::Reset(groups)); }
    if let Some(id) = sister { crate::ops::start_sister(id); }
}

/// What a change in Settings asks of the rest: the look again, the zoom, the lists read again.
pub fn settings_changed(app: &mut App, ctx: &egui::Context, look: bool, before: (bool, bool, bool, f32, u8)) {
    if look { app.apply_look(ctx); }
    if app.s.folder_sizes != before.4 { // the folders on screen, measured (or blanked) the new way
        for p in app.panes.iter_mut().filter(|p| !crate::pane::is_virtual(&p.listing.dir)) { // This PC, servers, archives: never measured
            p.stop_measuring();
            for e in p.listing.entries.iter().filter(|e| e.is_dir) { e.size.store(crate::entry::SIZE_PENDING, std::sync::atomic::Ordering::Relaxed); }
            app.passes.measure(p, ctx, app.s.folder_sizes);
        }
    }
    if app.s.text_scale != before.3 { ctx.set_zoom_factor(app.s.text_scale); }
    if (app.s.show_hidden, app.s.dots_hidden, app.s.shortcuts_with_folders) != (before.0, before.1, before.2) { app.bg.send(Msg::RefreshAll); }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The boxes' answers as egui runs them: the default has the keyboard, so Enter presses it; Tab moves to the other.
    #[test]
    fn enter_presses_the_answer_that_has_the_keyboard() {
        let ctx = egui::Context::default();
        let s = crate::settings::Settings::defaults();
        let th = theme::look(&s);
        theme::install_fonts(&ctx, &th, false);
        let frame = |key: Option<egui::Key>, default: usize| {
            let events = key.map(|k| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }).into_iter().collect();
            let mut hit = None;
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| { egui::CentralPanel::default().show(ctx, |ui| { ui.add(egui::Button::new("under the box")); });
                egui::Modal::new(egui::Id::new("q")).show(ctx, |ui| { ui.set_width(400.0); hit = choice(ui, &th, ["Delete", "Cancel"], default); }); egui::Area::new(egui::Id::new("after")).show(ctx, |ui| { ui.add(egui::Button::new("drawn after")); }); });
            hit
        };
        assert_eq!(frame(None, 1), None);
        assert_eq!(frame(None, 1), None);
        assert_eq!(frame(Some(egui::Key::Enter), 1), Some(1), "Enter is the safe answer");
        frame(Some(egui::Key::Tab), 1);
        frame(None, 1);
        assert_eq!(frame(Some(egui::Key::Enter), 1), Some(0), "Tab moves to the other one");
        frame(Some(egui::Key::Tab), 1);
        frame(None, 1);
        assert_eq!(frame(Some(egui::Key::Enter), 1), Some(1), "and back");
    }

    #[test]
    fn a_question_inside_the_window_moves_when_dragged() {
        let ctx = egui::Context::default();
        let set = crate::settings::Settings::defaults();
        let look = Look { th: theme::look(&set), kind: 1, key: Default::default(), main: 0 };
        theme::install_fonts(&ctx, &look.th, false);
        let (mut wins, mut at) = (HashMap::new(), egui::Vec2::ZERO);
        let mut frame = |events: Vec<egui::Event>, at: &mut egui::Vec2| {
            let screen = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0)));
            let _ = ctx.run(egui::RawInput { events, screen_rect: screen, ..Default::default() }, |ctx| {
                question(ctx, &mut wins, &look, at, true, "confirm", "File Labs", egui::Margin::same(20), |ui| { ui.label("Delete?"); });
            });
        };
        for _ in 0..3 { frame(Vec::new(), &mut at); }
        let r = ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new("question"))).unwrap();
        let from = r.right_top() + egui::vec2(-60.0, 12.0); // empty, beside the title
        let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(vec![egui::Event::PointerMoved(from)], &mut at);
        frame(vec![press(from, true)], &mut at);
        for k in 1..=4 { frame(vec![egui::Event::PointerMoved(from - egui::vec2(50.0, 40.0) * k as f32)], &mut at); }
        frame(vec![press(from - egui::vec2(200.0, 160.0), false)], &mut at);
        assert!(at.x < -100.0 && at.y < -80.0, "moved {at:?}, box {r:?}");
    }
}
