//! One pane: its tabs, the folder on screen, the order and filter of its rows, the selection, and the folder cache.
//! Everything slow (reading, sorting a big folder, measuring) happens on worker threads that answer with a `Msg`.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use eframe::egui::{self, Color32};

use crate::entry::*;
use crate::settings::{bump, Settings, ViewMode, RECENT_MAX};

pub const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";

/// What a worker thread hands back to the UI thread.
pub enum Msg {
    Error(&'static str, String), // a failure shown in a box with this title, as File Labs does
    Loaded { side: usize, version: u64, result: Result<Loaded, String>, select: Option<String> },
    Patched { side: usize, version: u64, remeasure: bool, cached: bool }, // cached: the rows came from the read-ahead cache
    Sorted { side: usize, listing: u64, sort: Sort, order: Vec<u32> },
    Prefetched { side: usize, item: Loaded },
    Changed { side: usize, dir: String },
    Drive { side: usize, version: u64, info: DriveInfo },
    Found { side: usize, version: u64, batch: Vec<Entry>, done: bool, paused: bool },
    Status(String),
    RefreshAll,
    Select { side: usize, names: Vec<String> },
    Hash { path: String, result: Result<String, String> },
    Dupes(Vec<Vec<tools::dupes::DupFile>>),
    Preview(u64, String, crate::quickview::Content),
    Drives(Vec<shell::Drive>),
    Bin(Vec<shell::BinItem>),
    TreeKids(String, Vec<String>), // a folder's subfolders, for the sidebar's Folders tree
    SideIcon(String, Option<egui::TextureHandle>), // the shell's icon for a sidebar row
    BgImage(String, Option<egui::ColorImage>), // the picture behind the panes, read and blurred (its key: path and blur)
    Host(shell::HostEvent),
    Update(Result<Option<crate::update::Release>, String>, bool), // the latest release when newer; asked from Settings (true)
    UpdateNow(crate::update::Release),        // Yes to a copy that doesn't download by itself
    SetupRunning,                             // the installer is past its UAC question: close
    SetupEnded(Result<(), crate::update::Install>), // it ended and this copy still runs: not installed
    Downloaded(crate::update::Release, Result<std::path::PathBuf, String>), // the installer fetched in the background
    Setup(crate::update::Release, std::path::PathBuf), // that download, checked: run it
    DupFolder(bool, PathBuf),                 // Duplicates: a folder picked to search too (true), or to move the copies into
    BinStatus(String),                        // the Recycle Bin window's status line
    Picked(String),
    Remember(crate::ops::UndoEntry, Option<std::path::PathBuf>), // an operation's undo steps, worked out on a worker; the journal they came from
    Undone(crate::ops::UndoEntry, Vec<crate::ops::Step>, usize, usize, Option<String>, std::path::PathBuf), // what is left, gone from the bin, changed since, the error, its renames' journal                            // Settings → Background image → Choose…: the picture picked                    // the icon by the clock, a copy handing over a folder
}

pub struct Loaded { pub listing: Shared, pub order: Vec<u32>, pub sort: Sort, pub stats: Stats }

#[derive(Clone, Default)]
pub struct DriveInfo { pub root: String, pub label: String, pub fs: String, pub total: u64, pub free: u64 }

/// The handle workers use to answer: the channel, and the context to wake the UI.
#[derive(Clone)]
pub struct Bg { pub tx: Sender<Msg>, pub ctx: egui::Context }
impl Bg {
    pub fn send(&self, m: Msg) { let _ = self.tx.send(m); self.ctx.request_repaint(); }
}

/// The folder card: how many of each, and what the files are by kind.
#[derive(Clone, Default)]
pub struct Stats { pub wide: bool, pub dirs: usize, pub files: usize, pub file_bytes: i64, pub kinds: Vec<(&'static str, Color32, i64)>, pub newest: Option<u32> }

pub fn stats_of(l: &Listing) -> Stats {
    let mut s = Stats::default();
    let mut by: HashMap<&'static str, (Color32, i64)> = HashMap::new();
    let mut newest = (0i64, None);
    for (i, e) in l.entries.iter().enumerate() {
        if e.modified() > newest.0 { newest = (e.modified(), Some(i as u32)); }
        if !s.wide && wide_text(&e.name) { s.wide = true; }
        if e.is_dir { s.dirs += 1; continue; }
        s.files += 1;
        s.file_bytes += e.size().max(0);
        let (_, color, k) = kind(&e.name, false);
        by.entry(k).or_insert((color, 0)).1 += e.size().max(0);
    }
    s.kinds = by.into_iter().map(|(k, (c, b))| (k, c, b)).collect();
    s.kinds.sort_by(|a, b| b.2.cmp(&a.2));
    s.newest = newest.1;
    s
}

/// Text that Segoe UI has no glyphs for (CJK, Hangul, emoji): the big fallback fonts are read only once such a name shows up.
pub fn wide_text(s: &str) -> bool { s.chars().any(|c| c as u32 >= 0x1100) }

struct Cached { item: Loaded, used: u64 }
const MAX_FOLDERS: usize = 200;
const MAX_ENTRIES: usize = 60_000; // the same limits as the WPF app's cache

pub struct Rename { pub idx: u32, pub text: String, pub focus: bool }

pub struct Search { pub query: String, pub searching: bool, pub paused: bool, pub resume: Option<Sender<()>> }

pub struct Pane {
    pub side: usize,
    pub tabs: Vec<String>,
    pub pinned: Vec<bool>,
    pub tab_rows: usize, // the tab strip wraps into rows when its tabs don't fit at 120 px each (set while drawing)
    pub tab: usize,
    pub back: Vec<String>,
    pub fwd: Vec<String>,
    pub listing: Shared,
    pub order: Vec<u32>,
    pub shown: Option<Vec<u32>>, // the filtered rows; None = all of `order`
    pub stats: Stats,
    pub sort: Sort,
    pub view: ViewMode,
    pub filter: String,
    pub sel: Vec<bool>,
    pub sel_count: usize,
    pub sel_bytes: i64,
    pub cursor: usize,
    pub anchor: usize,
    pub version: u64,
    pub loading: bool,
    pub listed: bool,
    pub scroll_y: f32,
    pub scroll_to: Option<usize>,
    pub edit_path: Option<String>,
    pub edit_focus: bool,
    pub filter_focus: bool,
    pub rename: Option<Rename>,
    pub search: Option<Search>,
    pub archive: Option<(String, String)>,
    pub drive: DriveInfo,
    pub pending_select: Option<Vec<String>>,
    pub sorting: bool,
    pub group_dates: bool,
    cache: HashMap<String, Cached>,
    clock: u64,
    pub cancel: Arc<AtomicBool>, // the passes over the folder on screen stop when it is left
    pub measuring: Arc<AtomicBool>, // the same for its folder sizes, which F5 and the setting stop too
    prefetch: Arc<AtomicBool>,
    tab_memory: HashMap<String, (Vec<String>, Option<String>, f32)>,
    pub watch: Option<crate::watch::Watcher>,
    pub changed: bool, // the folder changed on disk: read again once nothing stands in the way (a read, a name being typed)
    pub d_cols: usize,   // tiles per line in the view on screen, for the arrow keys
    pub list_geo: (egui::Rect, f32),
    pub slow_click: Option<(usize, std::time::Instant)>,
    pub icon: f32, pub icon_target: f32, // Ctrl+wheel in the icon views: the icons' size now and where it glides to (0: the view's own) // a press on the one selected row: a slow second click renames // where the list was last drawn and how wide its grid is: what a drop lands on
    pub view_h: f32,     // the list's height on screen
    pub page_lines: usize,
    restore: Option<(String, Option<String>, f32)>, // a tab come back to: its folder, the keyboard's row and the scroll // whole lines the list shows: Page Up and Down move by them
    pub pending_rename: Option<String>, // a folder just created: its name is edited as soon as it is listed
    pub shown_at: std::time::Instant, // when the rows on screen were last replaced
    pub generation: u64, // bumps whenever the rows on screen change: what the bench and the cards wait for
}

fn empty_listing() -> Shared { Arc::new(Listing { id: 0, dir: String::new(), entries: Vec::new(), stamp: 0 }) }

pub fn is_server(dir: &str) -> bool { dir.starts_with("\\\\") && dir.trim_start_matches('\\').trim_end_matches('\\').split('\\').count() == 1 }

/// The archive a path runs through, if any: ("C:\a\b.zip", "docs/sub").
pub fn archive_of(path: &str) -> Option<(String, String)> {
    let lower = path.to_ascii_lowercase();
    if !(lower.contains(".zip") || lower.contains(".tar") || lower.contains(".tgz")) { return None; }
    let path = path.trim_end_matches('\\');
    let mut at = Some(path.to_string());
    while let Some(a) = at {
        if a.len() <= 3 { break; }
        if find::archive::is_archive_name(&a) && Path::new(&a).is_file() {
            let inner = if a.len() == path.len() { String::new() } else { path[a.len() + 1..].replace('\\', "/") };
            return Some((a, inner));
        }
        at = parent_of(&a);
    }
    None
}

pub fn is_virtual(dir: &str) -> bool { dir == THIS_PC || is_server(dir) || archive_of(dir).is_some() }

pub fn title_of(path: &str) -> String {
    if path == THIS_PC { "This PC".into() } else if path.is_empty() { "New tab".into() } else { name_of(path) }
}

impl Pane {
    pub fn new(side: usize, s: &Settings) -> Pane {
        let mut tabs = s.tabs[side].clone();
        if tabs.is_empty() { tabs.push(std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into())); }
        let tab = s.active_tab[side].min(tabs.len() - 1);
        let pinned = (0..tabs.len()).map(|i| s.pins[side].contains(&i)).collect();
        Pane {
            side, tabs, pinned, tab_rows: 1, tab, back: Vec::new(), fwd: Vec::new(), listing: empty_listing(), order: Vec::new(), shown: None,
            stats: Stats::default(), sort: Sort::default(), view: ViewMode::Details, filter: String::new(), sel: Vec::new(), sel_count: 0,
            sel_bytes: 0, cursor: 0, anchor: 0, version: 0, loading: false, listed: false, scroll_y: 0.0, scroll_to: None, edit_path: None,
            edit_focus: false, filter_focus: false, rename: None, search: None, archive: None, drive: DriveInfo::default(),
            pending_select: None, sorting: false, group_dates: false, cache: HashMap::new(), clock: 0,
            cancel: Arc::new(AtomicBool::new(false)), measuring: Arc::new(AtomicBool::new(false)), prefetch: Arc::new(AtomicBool::new(false)), tab_memory: HashMap::new(), watch: None, changed: false,
            d_cols: 1, list_geo: (egui::Rect::NOTHING, 0.0), slow_click: None, icon: 0.0, icon_target: 0.0, view_h: 0.0, page_lines: 20, restore: None, pending_rename: None, shown_at: std::time::Instant::now(), generation: 0,
        }
    }

    /// Ends the folder sizes being measured; the next `Passes::measure` starts afresh.
    pub fn stop_measuring(&mut self) { self.measuring.store(true, Relaxed); self.measuring = Arc::new(AtomicBool::new(false)); }

    pub fn dir(&self) -> &str { &self.tabs[self.tab] }
    pub fn rows(&self) -> &[u32] { self.shown.as_deref().unwrap_or(&self.order) }
    pub fn entry(&self, idx: u32) -> &Entry { &self.listing.entries[idx as usize] }
    pub fn row(&self, pos: usize) -> Option<&Entry> { self.rows().get(pos).map(|&i| self.entry(i)) }
    pub fn path_at(&self, idx: u32) -> String { path_of(&self.listing.dir, self.entry(idx)) }
    pub fn in_search(&self) -> bool { self.search.is_some() }
    pub fn can_write(&self) -> bool { !self.dir().is_empty() && self.dir() != THIS_PC && !is_server(self.dir()) && self.archive.is_none() }

    pub fn selected(&self) -> Vec<u32> { self.rows().iter().copied().filter(|&i| self.sel[i as usize]).collect() }
    pub fn selected_paths(&self) -> Vec<PathBuf> { self.selected().into_iter().map(|i| PathBuf::from(self.path_at(i))).collect() }
    pub fn selected_names(&self) -> Vec<String> { self.selected().into_iter().map(|i| self.entry(i).name.to_string()).collect() }
    pub fn current(&self) -> Option<u32> { self.rows().get(self.cursor).copied() }

    fn sort_for(&self, s: &Settings, dir: &str) -> Sort {
        let (key, desc) = s.folder_sorts.get(&dir.to_lowercase()).copied().unwrap_or((SortKey::Name, false));
        Sort { key, desc, shortcuts: s.shortcuts_with_folders }
    }

    // ---- navigation ----

    /// Makes `dir` the tab's folder and reads it. The rows it had last time (the cache) show at once.
    pub fn navigate(&mut self, dir: &str, select: Option<String>, record: bool, s: &mut Settings, bg: &Bg) {
        let mut dir = dir.trim().trim_matches('"').to_string();
        if dir.len() > 3 { dir = dir.trim_end_matches('\\').to_string(); }
        if dir.len() == 2 && dir.ends_with(':') { dir.push('\\'); }
        if dir.is_empty() { return; }
        let special = dir == THIS_PC || is_server(&dir);
        let archive = if special { None } else { archive_of(&dir) };
        if !special && archive.is_none() && !shell::is_remote(Path::new(&dir)) && !Path::new(&dir).is_dir() {
            bg.send(Msg::Status(format!("{dir} does not exist")));
            return;
        }
        // going up: the folder just left is the row to land on
        let select = select.or_else(|| {
            let from = self.dir().to_string();
            (from.len() > dir.len() && from.to_lowercase().starts_with(&dir.to_lowercase()))
                .then(|| from[dir.len()..].trim_start_matches('\\').split('\\').next().unwrap_or("").to_string()).filter(|x| !x.is_empty())
        });
        self.remember_tab();
        let same = self.dir().eq_ignore_ascii_case(&dir);
        if record && !self.dir().is_empty() && !same { self.back.push(self.dir().to_string()); self.fwd.clear(); }
        self.tabs[self.tab] = dir.clone();
        self.archive = archive.clone();
        if !special { bump(&mut s.recent, &dir, RECENT_MAX); }
        s.dirty = true;
        self.sort = self.sort_for(s, &dir);
        self.view = s.folder_views.get(&dir.to_lowercase()).copied().unwrap_or(ViewMode::Details);
        self.group_dates = s.date_groups.contains(&dir.to_lowercase());
        if let Some(q) = self.search.take() { drop(q); self.filter.clear(); }
        else if !same { self.filter.clear(); }
        self.edit_path = None;
        self.rename = None;
        self.version += 1;
        let version = self.version;
        self.loading = true;
        self.changed = false; // what comes from here on may be too late for this read

        // the rows as we last saw them, immediately; the read below replaces or patches them
        let on_screen = same && self.listing.dir.eq_ignore_ascii_case(&dir) && self.listing.id != 0;
        let mut prev = on_screen.then(|| self.listing.clone());
        if !on_screen {
            self.clock += 1;
            let clock = self.clock;
            if let Some(c) = self.cache.get_mut(&dir.to_lowercase()) {
                c.used = clock;
                let (listing, order, sort, stats) = (c.item.listing.clone(), c.item.order.clone(), c.item.sort, c.item.stats.clone());
                prev = Some(listing.clone());
                let want = self.sort;
                self.show(Loaded { listing, order, sort, stats }, select.clone(), false, bg);
                if sort != want { self.sort = sort; self.set_sort(want, bg); } // sorted otherwise when it was cached
            }
        }

        let side = self.side;
        let cached = !on_screen && prev.is_some(); // a folder just put on screen from the cache: its passes are still to start
        let (hidden, dots, sort) = (s.show_hidden, s.dots_hidden, self.sort);
        let bg2 = bg.clone();
        std::thread::spawn(move || {
            if sort.shortcuts { shell::com_init_sta(); } // reading where a shortcut points needs COM
            if dir == THIS_PC {
                let entries = shell::drives().into_iter().map(|d| {
                    let root = d.root.to_string_lossy().into_owned();
                    let label = if d.label.is_empty() && !d.unc.is_empty() { format!("({})", d.unc) } else if d.label.is_empty() { match d.kind { shell::DriveKind::Network => "Network drive", shell::DriveKind::Removable => "Removable disk", shell::DriveKind::CdRom => "DVD drive", _ => "Local Disk" }.to_string() } else { d.label.clone() };
                    let mut e = Entry::new(&format!("{}  {}", root.trim_end_matches('\\'), label), true, SIZE_NONE, 0);
                    e.path = Some(root.into());
                    e
                }).collect();
                return finish(&bg2, side, version, Listing { id: next_id(), dir, entries, stamp: 0 }, sort, select);
            }
            if is_server(&dir) {
                let result = match shell::net_shares(&dir) {
                    Some(shares) => Ok(Listing { id: next_id(), dir: dir.clone(), stamp: 0, entries: shares.iter().map(|n| Entry::new(n, true, SIZE_NONE, 0)).collect() }),
                    None => Err(format!("Can't list the shares on {dir}")),
                };
                return match result { Ok(l) => finish(&bg2, side, version, l, sort, select), Err(e) => bg2.send(Msg::Loaded { side, version, result: Err(e), select }) };
            }
            if let Some((zip, inner)) = archive {
                return match find::archive::list(Path::new(&zip), &inner) {
                    Ok(items) => {
                        let entries = items.iter().map(|i| Entry::new(&i.name, i.is_dir, if i.is_dir { SIZE_NONE } else { i.size as i64 }, i.modified.map(filetime_of).unwrap_or(0))).collect();
                        finish(&bg2, side, version, Listing { id: next_id(), dir, entries, stamp: 0 }, sort, select)
                    }
                    Err(e) => bg2.send(Msg::Loaded { side, version, result: Err(format!("Can't read {}: {e}", name_of(&zip))), select }),
                };
            }
            let root = drive_root(&dir);
            let bg3 = bg2.clone();
            std::thread::spawn(move || if let Some(info) = drive_info(&root) { bg3.send(Msg::Drive { side, version, info }) });
            match read_folder(&dir, hidden, dots) {
                Err(e) => bg2.send(Msg::Loaded { side, version, result: Err(e), select }),
                Ok(fresh) => {
                    // The same files as the rows on screen: only sizes and dates are brought up to date, here, so the
                    // scroll position, the selection and the icons stay and the UI thread does nothing.
                    if let Some(old) = &prev {
                        if let Some(remeasure) = patch(old, &fresh) { return bg2.send(Msg::Patched { side, version, remeasure, cached }); }
                    }
                    finish(&bg2, side, version, fresh, sort, select)
                }
            }
        });
    }

    pub fn refresh(&mut self, s: &mut Settings, bg: &Bg) {
        if let Some(q) = &self.search { let query = q.query.clone(); self.start_search(&query, s, bg); return; }
        let dir = self.dir().to_string();
        self.navigate(&dir, None, false, s, bg);
    }

    pub fn up(&mut self, s: &mut Settings, bg: &Bg) {
        let dir = self.dir().to_string();
        if dir == THIS_PC { return; }
        let target = if is_server(&dir) { THIS_PC.to_string() }
            else { parent_of(&dir).unwrap_or_else(|| if dir.starts_with("\\\\") { format!("\\\\{}", dir.trim_start_matches('\\').split('\\').next().unwrap_or("")) } else { THIS_PC.to_string() }) };
        let select = (target == THIS_PC && !dir.starts_with("\\\\")).then(|| dir.trim_end_matches('\\').to_string());
        self.navigate(&target, select, true, s, bg);
    }

    pub fn go_back(&mut self, s: &mut Settings, bg: &Bg) {
        if let Some(to) = self.back.pop() { self.fwd.push(self.dir().to_string()); self.navigate(&to, None, false, s, bg); }
    }
    pub fn go_forward(&mut self, s: &mut Settings, bg: &Bg) {
        if let Some(to) = self.fwd.pop() { self.back.push(self.dir().to_string()); self.navigate(&to, None, false, s, bg); }
    }

    // ---- tabs ----

    /// A new tab opens right after the one in front, as in a browser.
    pub fn new_tab(&mut self, dir: &str, front: bool, s: &mut Settings, bg: &Bg) {
        let at = (self.tab + 1).min(self.tabs.len());
        self.tabs.insert(at, dir.to_string());
        self.pinned.insert(at, false);
        if front { self.switch_tab(at, s, bg); }
        self.save_tabs(s);
    }

    pub fn switch_tab(&mut self, to: usize, s: &mut Settings, bg: &Bg) {
        if to >= self.tabs.len() { return; }
        self.remember_tab();
        self.tab = to;
        let dir = self.tabs[to].clone();
        self.back.clear(); self.fwd.clear();
        self.listing = empty_listing(); self.order.clear(); self.shown = None; self.sel.clear(); self.sel_count = 0;
        self.navigate(&dir, None, false, s, bg);
        if let Some((names, cur, y)) = self.tab_memory.get(&dir.to_lowercase()).cloned() {
            if !names.is_empty() { self.pending_select = Some(names); }
            self.restore = Some((dir.to_lowercase(), cur, y));
        }
        self.apply_pending();
        self.restore_tab();
        self.save_tabs(s);
    }

    /// Closes a tab (pinned ones stay); returns false when it was the last one.
    pub fn close_tab(&mut self, at: usize, s: &mut Settings, bg: &Bg) -> bool {
        if at >= self.tabs.len() || self.pinned[at] { return true; }
        if self.tabs.len() == 1 { return false; }
        s.closed_tabs.insert(0, self.tabs[at].clone());
        s.closed_tabs.truncate(15);
        self.tabs.remove(at);
        self.pinned.remove(at);
        if at < self.tab { self.tab -= 1; } else if at == self.tab { let to = self.tab.min(self.tabs.len() - 1); self.tab = to; self.switch_tab(to, s, bg); }
        self.save_tabs(s);
        true
    }

    /// A tab moved to `to` (a drag along the row, or pinning: pinned tabs keep to the left).
    pub fn move_tab(&mut self, from: usize, to: usize, s: &mut Settings) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to { return; }
        let (t, pin) = (self.tabs.remove(from), self.pinned.remove(from));
        self.tabs.insert(to, t);
        self.pinned.insert(to, pin);
        self.tab = if self.tab == from { to } else if from < self.tab && to >= self.tab { self.tab - 1 } else if from > self.tab && to <= self.tab { self.tab + 1 } else { self.tab };
        self.save_tabs(s);
    }

    pub fn save_tabs(&self, s: &mut Settings) {
        s.tabs[self.side] = self.tabs.clone();
        s.active_tab[self.side] = self.tab;
        s.pins[self.side] = self.pinned.iter().enumerate().filter(|(_, p)| **p).map(|(i, _)| i).collect();
        s.dirty = true;
    }

    fn remember_tab(&mut self) {
        if self.dir().is_empty() || self.search.is_some() || self.listing.id == 0 { return; }
        let cur = self.current().map(|i| self.entry(i).name.to_string());
        self.tab_memory.insert(self.listing.dir.to_lowercase(), (self.selected_names(), cur, self.scroll_y));
    }

    // ---- the rows on screen ----

    /// Puts a listing on screen. `keep`: the same folder read again, so the selection (by name) and the scroll stay.
    pub fn show(&mut self, item: Loaded, select: Option<String>, keep: bool, bg: &Bg) {
        let keep_names: Option<HashSet<String>> = (keep && select.is_none()).then(|| self.selected_names().into_iter().collect());
        let keep_cursor = keep.then(|| self.current().map(|i| self.entry(i).name.to_string())).flatten();
        let first_selected = self.rows().iter().position(|&i| self.sel[i as usize]);
        self.cancel.store(true, Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.stop_measuring();
        self.listing = item.listing;
        self.order = item.order;
        self.sort = item.sort;
        self.stats = item.stats;
        self.sel = vec![false; self.listing.entries.len()];
        self.sel_count = 0;
        self.rename = None;
        self.apply_filter();
        self.generation += 1;
        self.shown_at = std::time::Instant::now();
        if let Some(names) = keep_names {
            for (i, e) in self.listing.entries.iter().enumerate() { if names.contains(&*e.name) { self.sel[i] = true; } }
            self.cursor = keep_cursor.and_then(|n| self.pos_of_name(&n)).unwrap_or_else(|| first_selected.unwrap_or(0).min(self.rows().len().saturating_sub(1)));
            // deleted: the keyboard carries on from the row that moved up into its place
            if !names.is_empty() && !self.sel.iter().any(|x| *x) { if let Some(&i) = self.rows().get(self.cursor) { self.sel[i as usize] = true; } }
        } else {
            if !keep { self.scroll_y = 0.0; }
            self.cursor = select.as_deref().and_then(|n| self.pos_of_name(n)).unwrap_or(0);
            if let Some(&i) = self.rows().get(self.cursor) { self.sel[i as usize] = true; }
            if select.is_some() { self.scroll_to = Some(self.cursor); }
        }
        self.anchor = self.cursor;
        self.count_selection();
        let _ = bg;
    }

    pub fn pos_of_name(&self, name: &str) -> Option<usize> {
        self.rows().iter().position(|&i| self.entry(i).name.eq_ignore_ascii_case(name) || self.entry(i).name.to_lowercase() == name.to_lowercase())
            // This PC's rows read "C:  Local Disk": a drive is found by its letter
            .or_else(|| (self.listing.dir == THIS_PC).then(|| self.rows().iter().position(|&i| self.entry(i).name.to_lowercase().starts_with(&format!("{}  ", name.to_lowercase())))).flatten())
    }

    pub fn count_selection(&mut self) {
        let (mut n, mut b) = (0, 0);
        for (i, on) in self.sel.iter().enumerate() { if *on { n += 1; b += self.listing.entries[i].size().max(0); } }
        self.sel_count = n; self.sel_bytes = b;
    }

    pub fn apply_pending(&mut self) {
        let Some(names) = self.pending_select.take() else { return };
        let set: HashSet<String> = names.iter().map(|n| n.to_lowercase()).collect();
        if !self.listing.entries.iter().any(|e| set.contains(&e.name.to_lowercase())) { self.pending_select = Some(names); return; } // not here yet
        self.select_where(|e| set.contains(&e.name.to_lowercase()));
        if let Some(pos) = self.rows().iter().position(|&i| self.sel[i as usize]) { self.cursor = pos; self.anchor = pos; self.scroll_to = Some(pos); }
    }

    /// A tab come back to shows the row the keyboard was on and the place it was scrolled to, as it was left.
    fn restore_tab(&mut self) {
        let Some((dir, cur, y)) = self.restore.take() else { return };
        if !self.listing.dir.eq_ignore_ascii_case(&dir) || self.listing.entries.is_empty() { if self.loading { self.restore = Some((dir, cur, y)); } return; }
        if let Some(pos) = cur.and_then(|n| self.pos_of_name(&n)) { self.cursor = pos; self.anchor = pos; }
        self.scroll_y = y;
        self.scroll_to = None;
    }

    /// A worker's answer for this pane; false when it was for a folder the pane has already left.
    pub fn loaded(&mut self, version: u64, result: Result<Loaded, String>, select: Option<String>, s: &mut Settings, bg: &Bg) -> bool {
        if version != self.version { return false; }
        self.loading = false;
        self.listed = true;
        match result {
            Err(e) => {
                bg.send(Msg::Status(e));
                if !self.listing.dir.eq_ignore_ascii_case(self.dir()) { self.show(Loaded { listing: empty_listing(), order: vec![], sort: self.sort, stats: Stats::default() }, None, false, bg); }
            }
            Ok(item) => {
                let keep = self.listing.dir.eq_ignore_ascii_case(&item.listing.dir) && self.listing.id != 0;
                let want = self.sort_for(s, &item.listing.dir);
                let had = item.sort;
                if !is_virtual(&item.listing.dir) { self.remember(&item); }
                self.show(item, select, keep, bg);
                if had != want { self.sort = had; self.set_sort(want, bg); } // the order changed while it was being read
                self.apply_pending();
                self.restore_tab();
            }
        }
        true
    }

    fn remember(&mut self, item: &Loaded) {
        self.clock += 1;
        let key = item.listing.dir.to_lowercase();
        self.cache.insert(key.clone(), Cached { item: Loaded { listing: item.listing.clone(), order: item.order.clone(), sort: item.sort, stats: item.stats.clone() }, used: self.clock });
        while self.cache.len() > MAX_FOLDERS || self.cache.values().map(|c| c.item.listing.entries.len()).sum::<usize>() > MAX_ENTRIES {
            let Some(oldest) = self.cache.iter().min_by_key(|(_, c)| c.used).map(|(k, _)| k.clone()) else { break };
            if oldest == key { break; } // never drop what was just read
            self.cache.remove(&oldest);
        }
    }

    pub fn prefetched(&mut self, item: Loaded) {
        let key = item.listing.dir.to_lowercase();
        if self.listing.dir.to_lowercase() == key { return; }
        let used = 0; // read ahead, not used yet: the first to go
        self.cache.insert(key, Cached { item, used });
        while self.cache.len() > MAX_FOLDERS || self.cache.values().map(|c| c.item.listing.entries.len()).sum::<usize>() > MAX_ENTRIES {
            let Some(oldest) = self.cache.iter().min_by_key(|(_, c)| c.used).map(|(k, _)| k.clone()) else { break };
            self.cache.remove(&oldest);
        }
    }

    /// Reads folders into the cache ahead of time: the other tabs, then the subfolders of the one shown (local drives only).
    pub fn start_prefetch(&mut self, extra: &[String], s: &Settings, bg: &Bg) {
        self.prefetch.store(true, Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.prefetch = cancel.clone();
        let dir = self.dir().to_string();
        let local = !dir.is_empty() && !is_virtual(&dir) && !shell::is_remote(Path::new(&dir));
        let mut todo: Vec<String> = extra.iter().filter(|p| !shell::is_remote(Path::new(p.as_str()))).cloned().collect();
        todo.extend(self.tabs.iter().filter(|t| !t.is_empty() && !is_virtual(t) && !t.eq_ignore_ascii_case(&dir)).cloned());
        if local && self.search.is_none() {
            todo.extend(self.rows().iter().map(|&i| self.entry(i)).filter(|e| e.is_dir).take(40).map(|e| join(&dir, &e.name)));
        }
        let mut seen = HashSet::new();
        let jobs: Vec<(String, Sort, i64)> = todo.into_iter().filter(|p| seen.insert(p.to_lowercase()))
            .map(|p| { let have = self.cache.get(&p.to_lowercase()).map(|c| c.item.listing.stamp).unwrap_or(-1); let sort = self.sort_for(s, &p); (p, sort, have) }).collect();
        if jobs.is_empty() { return; }
        let (hidden, dots, side, bg) = (s.show_hidden, s.dots_hidden, self.side, bg.clone());
        std::thread::spawn(move || {
            if jobs.iter().any(|j| j.1.shortcuts) { shell::com_init_sta(); }
            for (path, sort, have) in jobs {
                if cancel.load(Relaxed) { return; }
                let stamp = dir_stamp(&path);
                if stamp == 0 || stamp == have { continue; } // gone, or already fresh
                if let Ok(l) = read_folder(&path, hidden, dots) {
                    let order = sorted_order(&l, sort, &|_| false);
                    let stats = stats_of(&l);
                    if !cancel.load(Relaxed) { let _ = bg.tx.send(Msg::Prefetched { side, item: Loaded { listing: Arc::new(l), order, sort, stats } }); }
                }
            }
        });
    }

    // ---- order and filter ----

    /// The user's choice of order. A big folder is sorted on a worker; the rows move when it answers.
    pub fn set_sort(&mut self, sort: Sort, bg: &Bg) {
        if self.listing.entries.len() < 20_000 {
            let dir = self.listing.dir.clone();
            let order = sorted_order(&self.listing, sort, &|e| folder_shortcut(&dir, e));
            self.sorted(self.listing.id, sort, order);
            return;
        }
        self.sort = sort;
        self.sorting = true;
        let (l, side, bg) = (self.listing.clone(), self.side, bg.clone());
        std::thread::spawn(move || {
            if sort.shortcuts { shell::com_init_sta(); }
            let order = sorted_order(&l, sort, &|e| folder_shortcut(&l.dir, e));
            bg.send(Msg::Sorted { side, listing: l.id, sort, order });
        });
    }

    pub fn sorted(&mut self, listing: u64, sort: Sort, order: Vec<u32>) {
        if listing != self.listing.id || (self.sorting && sort != self.sort) { return; }
        self.sorting = false;
        let cur = self.current();
        self.sort = sort;
        self.order = order;
        if let Some(c) = self.cache.get_mut(&self.listing.dir.to_lowercase()) { if c.item.listing.id == listing { c.item.order = self.order.clone(); c.item.sort = sort; } }
        self.apply_filter();
        // the file the keyboard was on stays in sight, wherever the new order put it
        if let Some(c) = cur { if let Some(pos) = self.rows().iter().position(|&i| i == c) { self.cursor = pos; self.anchor = pos; self.scroll_to = Some(pos); } }
        self.generation += 1;
        self.shown_at = std::time::Instant::now();
    }

    /// The filter box: the same terms as the search (name words, size:, within:, after:, before:, re:), contents only on Enter.
    /// Puts `term` in the filter box in place of any term of the same kind (None just removes it), as the search options do.
    pub fn set_term(&mut self, kind: &str, term: Option<&str>) {
        let k = format!("{kind}:");
        let mut kept: Vec<String> = terms(&self.filter).into_iter().filter(|t| !t.to_lowercase().starts_with(&k)).collect();
        if let Some(t) = term { kept.push(t.to_string()); }
        self.filter = kept.join(" ");
        self.filter_focus = true;
        if self.search.is_none() { self.apply_filter(); }
    }

    pub fn apply_filter(&mut self) {
        let text = if self.search.is_some() { "" } else { self.filter.trim() };
        if text.is_empty() { self.shown = None; }
        else {
            let q = find::query::Query::parse(text, chrono::Local::now());
            self.shown = if q.error.is_some() { None } else {
                Some(self.order.iter().copied().filter(|&i| { let e = self.entry(i); q.matches_meta(&e.name, e.is_dir, e.size().max(0) as u64, systemtime_of(e.modified())) }).collect())
            };
        }
        self.cursor = self.cursor.min(self.rows().len().saturating_sub(1));
        self.generation += 1;
    }

    // ---- selection ----

    pub fn select_only(&mut self, pos: usize) {
        if pos >= self.rows().len() { return; }
        self.sel.iter_mut().for_each(|x| *x = false);
        let i = self.rows()[pos];
        self.sel[i as usize] = true;
        self.cursor = pos; self.anchor = pos;
        self.count_selection();
    }
    pub fn toggle(&mut self, pos: usize) {
        if pos >= self.rows().len() { return; }
        let i = self.rows()[pos] as usize;
        self.sel[i] = !self.sel[i];
        self.cursor = pos; self.anchor = pos;
        self.count_selection();
    }
    pub fn select_range(&mut self, to: usize, add: bool) {
        if self.rows().is_empty() { return; }
        let to = to.min(self.rows().len() - 1);
        if !add { self.sel.iter_mut().for_each(|x| *x = false); }
        let (a, b) = (self.anchor.min(to), self.anchor.max(to));
        for p in a..=b.min(self.rows().len() - 1) { let i = self.rows()[p] as usize; self.sel[i] = true; }
        self.cursor = to;
        self.count_selection();
    }
    pub fn select_all(&mut self) {
        for p in 0..self.rows().len() { let i = self.rows()[p] as usize; self.sel[i] = true; }
        self.count_selection();
    }
    pub fn clear_selection(&mut self) { self.sel.iter_mut().for_each(|x| *x = false); self.count_selection(); }
    pub fn invert_selection(&mut self) {
        for p in 0..self.rows().len() { let i = self.rows()[p] as usize; self.sel[i] = !self.sel[i]; }
        self.count_selection();
    }
    pub fn select_where(&mut self, keep: impl Fn(&Entry) -> bool) {
        self.sel.iter_mut().for_each(|x| *x = false);
        for p in 0..self.rows().len() { let i = self.rows()[p] as usize; if keep(&self.listing.entries[i]) { self.sel[i] = true; } }
        self.count_selection();
    }
    /// Num+ / Num−: `*.jpg;*.png` patterns added to or taken from the selection.
    pub fn select_pattern(&mut self, patterns: &str, on: bool) {
        let pats: Vec<String> = patterns.split([';', ',']).map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect();
        for p in 0..self.rows().len() {
            let i = self.rows()[p] as usize;
            let name = self.listing.entries[i].name.to_lowercase();
            if pats.iter().any(|pat| pat == "*.*" || wild(pat, &name)) { self.sel[i] = on; }
        }
        self.count_selection();
    }
    pub fn move_cursor(&mut self, to: isize, shift: bool, ctrl: bool) {
        if self.rows().is_empty() { return; }
        let to = to.clamp(0, self.rows().len() as isize - 1) as usize;
        if shift { self.select_range(to, false); } else if ctrl { self.cursor = to; } else { self.select_only(to); }
        self.scroll_to = Some(to);
    }

    // ---- search in subfolders (Enter in the filter box) ----

    pub fn start_search(&mut self, query: &str, s: &mut Settings, bg: &Bg) {
        // the same query again, on a search that paused at the limit, carries on instead
        if let Some(q) = &mut self.search { if q.query == query && q.paused { if let Some(r) = q.resume.take() { q.paused = false; q.searching = true; let _ = r.send(()); return; } } }
        if !self.can_write() { if self.archive.is_some() { bg.send(Msg::Status("Search works in folders, not inside an archive; the filter still narrows this one".into())); } return; }
        let q = find::query::Query::parse(query, chrono::Local::now());
        if let Some(e) = &q.error { bg.send(Msg::Status(e.clone())); return; }
        self.version += 1;
        self.watch = None;
        let (version, side, root, hidden, limit, bg2) = (self.version, self.side, self.dir().to_string(), s.show_hidden, s.search_limit, bg.clone());
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        self.search = Some(Search { query: query.to_string(), searching: true, paused: false, resume: Some(tx) });
        self.show(Loaded { listing: Arc::new(Listing { id: next_id(), dir: root.clone(), entries: vec![], stamp: 0 }), order: vec![], sort: self.sort, stats: Stats::default() }, None, false, bg);
        std::thread::spawn(move || {
            const SKIP: u32 = 0x400 | 0x2; // reparse points always, hidden unless shown
            let mut stack = vec![root.clone()];
            let (mut batch, mut found, mut last) = (Vec::new(), 0usize, std::time::Instant::now());
            while let Some(dir) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&dir) else { continue };
                for item in rd.flatten() {
                    use std::os::windows::fs::MetadataExt;
                    let Ok(meta) = item.metadata() else { continue };
                    let attrs = meta.file_attributes();
                    if attrs & 0x400 != 0 || (!hidden && attrs & SKIP != 0) { continue; }
                    let name = item.file_name().to_string_lossy().into_owned();
                    let path = join(&dir, &name);
                    let is_dir = meta.is_dir();
                    if is_dir { stack.push(path.clone()); }
                    if !q.matches_meta(&name, is_dir, if is_dir { 0 } else { meta.file_size() }, systemtime_of(meta.last_write_time() as i64))
                        || !is_dir && !q.matches_content(Path::new(&path)) { continue; }
                    let mut e = Entry::new(&name, is_dir, if is_dir { SIZE_PENDING } else { meta.file_size() as i64 }, meta.last_write_time() as i64);
                    e.location = dir.strip_prefix(&root).unwrap_or("").trim_start_matches('\\').into();
                    e.path = Some(path.into());
                    batch.push(e);
                    found += 1;
                    if batch.len() >= 500 || last.elapsed().as_millis() > 150 {
                        bg2.send(Msg::Found { side, version, batch: std::mem::take(&mut batch), done: false, paused: false });
                        last = std::time::Instant::now();
                    }
                    if limit > 0 && found % limit == 0 {
                        bg2.send(Msg::Found { side, version, batch: std::mem::take(&mut batch), done: false, paused: true });
                        if rx.recv().is_err() { return; } // the pane moved on
                    }
                }
            }
            bg2.send(Msg::Found { side, version, batch, done: true, paused: false });
        });
    }

    pub fn found(&mut self, version: u64, batch: Vec<Entry>, done: bool, paused: bool, bg: &Bg) {
        if version != self.version || self.search.is_none() { return; }
        if !batch.is_empty() {
            let selected = self.selected_names();
            let old = std::mem::replace(&mut self.listing, empty_listing());
            let (id, dir) = (old.id, old.dir.clone());
            // rows already shown are moved into the longer listing; nothing else holds it while the search runs
            let mut entries = match Arc::try_unwrap(old) {
                Ok(l) => l.entries,
                Err(held) => held.entries.iter().map(|e| { let mut c = Entry::new(&e.name, e.is_dir, e.size(), e.modified()); c.location = e.location.clone(); c.path = e.path.clone(); c }).collect(),
            };
            entries.extend(batch);
            let l = Listing { id, dir, entries, stamp: 0 };
            let order = sorted_order(&l, self.sort, &|_| false);
            let stats = stats_of(&l);
            let scroll = self.scroll_y;
            self.show(Loaded { listing: Arc::new(l), order, sort: self.sort, stats }, None, false, bg);
            self.scroll_y = scroll;
            if !selected.is_empty() { let set: HashSet<String> = selected.into_iter().collect(); self.select_where(|e| set.contains(&*e.name)); }
        }
        if let Some(q) = &mut self.search { q.searching = !done && !paused; q.paused = paused; if done { q.resume = None; } }
    }

    pub fn leave_search(&mut self, s: &mut Settings, bg: &Bg) {
        self.filter.clear();
        if self.search.take().is_some() { let dir = self.dir().to_string(); self.listing = empty_listing(); self.order.clear(); self.shown = None; self.sel.clear(); self.sel_count = 0; self.navigate(&dir, None, false, s, bg); }
        else { self.apply_filter(); }
    }
}

fn finish(bg: &Bg, side: usize, version: u64, l: Listing, sort: Sort, select: Option<String>) {
    let order = sorted_order(&l, sort, &|e| folder_shortcut(&l.dir, e));
    let stats = stats_of(&l);
    bg.send(Msg::Loaded { side, version, result: Ok(Loaded { listing: Arc::new(l), order, sort, stats }), select });
}

/// Brings the rows on screen up to date with a fresh read of the same folder. None when files were added, removed or
/// renamed (then the list is replaced); Some(true) when a folder's contents changed and it has to be measured again.
fn patch(old: &Listing, fresh: &Listing) -> Option<bool> {
    if old.entries.len() != fresh.entries.len() || !old.dir.eq_ignore_ascii_case(&fresh.dir) { return None; }
    let rows: HashMap<&str, &Entry> = old.entries.iter().map(|e| (&*e.name, e)).collect();
    if !fresh.entries.iter().all(|f| rows.get(&*f.name).is_some_and(|e| e.is_dir == f.is_dir)) { return None; }
    let mut remeasure = false;
    for f in &fresh.entries {
        let e = rows[&*f.name];
        if e.modified() != f.modified() {
            e.modified.store(f.modified(), Relaxed);
            if e.is_dir { e.size.store(SIZE_PENDING, Relaxed); remeasure = true; }
        }
        if !e.is_dir && e.size() != f.size() { e.size.store(f.size(), Relaxed); }
    }
    Some(remeasure)
}

/// Whether a row is a shortcut to a folder (Settings → Files: sorted with the folders). Read once per row.
pub fn folder_shortcut(dir: &str, e: &Entry) -> bool { lnk_folder(dir, e).is_some() }

impl Pane {
    /// The icons' size in the icon views: the view's own, or what Ctrl+wheel made it.
    pub fn tile(&self) -> f32 { if self.icon > 0.0 && self.view.tile() > 0.0 { self.icon } else { self.view.tile() } }
}

pub fn lnk_folder(dir: &str, e: &Entry) -> Option<String> {
    if e.is_dir || !e.name.to_ascii_lowercase().ends_with(".lnk") { return None; }
    e.lnk_folder.get_or_init(|| shell::shortcut_target(Path::new(&path_of(dir, e))).filter(|(_, folder)| *folder).map(|(t, _)| t.to_string_lossy().into_owned().into())).as_deref().map(str::to_string)
}

/// `*` and `?` over a whole lower-case name.
pub fn wild(pat: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pat.chars().collect(), name.chars().collect());
    let (mut pi, mut ni, mut star, mut mark) = (0, 0, usize::MAX, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) { pi += 1; ni += 1; }
        else if pi < p.len() && p[pi] == '*' { star = pi; mark = ni; pi += 1; }
        else if star != usize::MAX { pi = star + 1; mark += 1; ni = mark; }
        else { return false; }
    }
    while pi < p.len() && p[pi] == '*' { pi += 1; }
    pi == p.len()
}

pub fn drive_root(dir: &str) -> String {
    if dir.starts_with("\\\\") {
        let parts: Vec<&str> = dir.trim_start_matches('\\').split('\\').collect();
        if parts.len() >= 2 { return format!("\\\\{}\\{}\\", parts[0], parts[1]); }
        return dir.to_string();
    }
    dir.chars().take(3).collect()
}

#[link(name = "kernel32")]
extern "system" {
    fn GetDiskFreeSpaceExW(dir: *const u16, free_to_caller: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    fn GetVolumeInformationW(root: *const u16, name: *mut u16, name_len: u32, serial: *mut u32, max_component: *mut u32, flags: *mut u32, fs: *mut u16, fs_len: u32) -> i32;
}

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

/// Free space, size, label and file system of the drive a folder is on. Blocks on a sleeping share: worker threads only.
pub fn drive_info(root: &str) -> Option<DriveInfo> {
    let w = wide(root);
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    if unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, &mut free) } == 0 || total == 0 { return None; }
    let (mut name, mut fs) = ([0u16; 261], [0u16; 261]);
    unsafe { GetVolumeInformationW(w.as_ptr(), name.as_mut_ptr(), 261, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), fs.as_mut_ptr(), 261) };
    let text = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]);
    Some(DriveInfo { root: root.to_string(), label: text(&name), fs: text(&fs), total, free: avail })
}

/// The filter box's terms, a quoted value (re:"a b") kept whole.
pub fn terms(text: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    for c in text.chars() {
        if c == '"' { quoted = !quoted; }
        if c.is_whitespace() && !quoted { if !cur.is_empty() { out.push(std::mem::take(&mut cur)); } } else { cur.push(c); }
    }
    if !cur.is_empty() { out.push(cur); }
    out
}

/// The value of the filter's `kind:` term, without its quotes ("" when there is none).
pub fn term_value(text: &str, kind: &str) -> String {
    let k = format!("{kind}:");
    terms(text).iter().find(|t| t.to_lowercase().starts_with(&k)).map(|t| t[k.len()..].trim_matches('"').to_string()).unwrap_or_default()
}

pub const SIZE_UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];

/// The size: term for an at-least and an at-most size (text and unit), None for no limit, or what's wrong with them.
pub fn size_term(least: (&str, usize), most: (&str, usize)) -> Result<Option<String>, String> {
    let side = |(t, u): (&str, usize)| if t.is_empty() { Ok(None) } else {
        let v = format!("{}{}", t.replace(',', "."), SIZE_UNITS[u]);
        find::query::bytes(&v).map(|b| Some((v, b))).ok_or(format!("\u{201c}{t}\u{201d} isn't a size"))
    };
    let (lo, hi) = (side(least)?, side(most)?);
    if let (Some((_, l)), Some((_, h))) = (&lo, &hi) { if l > h { return Err("At least is more than at most".into()); } }
    Ok(match (lo, hi) {
        (None, None) => None,
        (Some((l, _)), None) => Some(format!("size:>={l}")),
        (None, Some((h, _))) => Some(format!("size:<={h}")),
        (Some((l, _)), Some((h, _))) => Some(format!("size:{l}-{h}")),
    })
}

/// A size as the Custom size dialog shows it: the number and its unit.
pub fn size_shown(bytes: i64) -> (String, usize) {
    let unit = if bytes >= 1_000_000_000 { 3 } else if bytes >= 1_000_000 { 2 } else if bytes >= 1_000 { 1 } else { 0 };
    let n = format!("{:.3}", bytes as f64 / 1000f64.powi(unit as i32));
    (n.trim_end_matches('0').trim_end_matches('.').to_string(), unit)
}

/// after: and before: terms for two dates as typed (empty = no limit that way), or what's wrong with them.
pub fn date_terms(after: &str, before: &str) -> Result<(Option<String>, Option<String>), String> {
    let read = |v: &str| -> Result<Option<chrono::NaiveDate>, String> {
        if v.is_empty() { return Ok(None); }
        ["%Y-%m-%d", "%d.%m.%Y", "%d/%m/%Y", "%Y/%m/%d"].iter().find_map(|f| chrono::NaiveDate::parse_from_str(v, f).ok()).map(Some).ok_or(format!("\u{201c}{v}\u{201d} isn't a date"))
    };
    let (a, b) = (read(after)?, read(before)?);
    if a.is_none() && b.is_none() { return Err("Fill at least one date".into()); }
    if let (Some(x), Some(y)) = (a, b) { if x >= y { return Err("The first date has to come before the second".into()); } }
    Ok((a.map(|x| format!("after:{}", x.format("%Y-%m-%d"))), b.map(|y| format!("before:{}", y.format("%Y-%m-%d")))))
}

#[cfg(test)]
mod term_tests {
    use super::*;
    #[test]
    fn search_terms_are_written_as_file_labs_writes_them() {
        assert_eq!(terms(r#"a re:"x y" size:>1MB"#), vec!["a", r#"re:"x y""#, "size:>1MB"]);
        assert_eq!(term_value(r#"a re:"x y""#, "re"), "x y");
        assert_eq!(size_term(("1", 2), ("", 2)), Ok(Some("size:>=1MB".into())));
        assert_eq!(size_term(("", 0), ("5", 3)), Ok(Some("size:<=5GB".into())));
        assert_eq!(size_term(("2", 3), ("1", 3)), Err("At least is more than at most".into()));
        assert_eq!(size_term(("x", 1), ("", 0)).unwrap_err(), "\u{201c}x\u{201d} isn't a size");
        assert_eq!(size_term(("", 0), ("", 0)), Ok(None));
        assert_eq!(size_shown(10_000_001), ("10".into(), 2));
        assert_eq!(size_shown(1_500), ("1.5".into(), 1));
        assert_eq!(date_terms("2026-10-01", ""), Ok((Some("after:2026-10-01".into()), None)));
        assert!(date_terms("2026-10-02", "2026-10-01").is_err() && date_terms("", "").is_err());
    }
}
