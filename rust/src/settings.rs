//! key=value lines in settings.txt, the same form (and mostly the same keys) as the WPF app's file.
//! FLR_PROFILE=<folder> gives a test copy its own settings, as FILELABS_PROFILE does there.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::entry::SortKey;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewMode { Details, List, IconsM, IconsL, IconsXL, IconsXXL }
impl ViewMode {
    pub const ALL: [ViewMode; 6] = [ViewMode::Details, ViewMode::List, ViewMode::IconsM, ViewMode::IconsL, ViewMode::IconsXL, ViewMode::IconsXXL];
    pub fn label(self) -> &'static str {
        match self { ViewMode::Details => "Details", ViewMode::List => "List", ViewMode::IconsM => "IconsM", ViewMode::IconsL => "IconsL", ViewMode::IconsXL => "IconsXL", ViewMode::IconsXXL => "IconsXXL" }
    }
    pub fn title(self) -> &'static str {
        match self { ViewMode::Details => "Details", ViewMode::List => "List", ViewMode::IconsM => "Medium icons", ViewMode::IconsL => "Large icons", ViewMode::IconsXL => "Extra large icons", ViewMode::IconsXXL => "Huge icons" }
    }
    /// The icon view nearest a size the Ctrl+wheel glide landed on
    pub fn near(px: f32) -> ViewMode { if px < 88.0 { ViewMode::IconsM } else if px < 152.0 { ViewMode::IconsL } else if px < 240.0 { ViewMode::IconsXL } else { ViewMode::IconsXXL } }
    pub fn parse(s: &str) -> Option<ViewMode> { Self::ALL.into_iter().find(|m| m.label() == s) }
    pub fn tile(self) -> f32 { match self { ViewMode::IconsM => 64.0, ViewMode::IconsL => 112.0, ViewMode::IconsXL => 192.0, ViewMode::IconsXXL => 288.0, _ => 0.0 } }
}

pub const PIZZA_URL: &str = "https://buymeacoffee.com/protagonistlabs";

/// The pizza button comes and goes: what is always there is soon not seen any more. It first shows after three days of
/// use, stays for three days of use unless it is closed, and each time comes back later than the time before.
/// Dates are day numbers, by the PC's own clock.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Pizza { pub up: bool, pub days: i64, pub last: i64, pub due: i64, pub round: i64 } // days: of use, since it showed (or since the first start)
impl Pizza {
    const GAPS: [(i64, i64); 3] = [(4, 8), (10, 20), (30, 45)]; // days away after the first time, the second, every later one
    const PAUSE: i64 = 90; // after a click: whoever may have paid isn't asked again soon

    /// The window got the focus; only the first time on a day counts. True when there is something to save.
    pub fn open(&mut self, today: i64, seed: i64) -> bool {
        if self.last == today { return false; }
        self.last = today;
        self.days += 1;
        if self.up { if self.days > 3 { self.close(today, seed); } }
        // (a date further off than it can be was set while the clock was wrong)
        else if if self.due == 0 { self.days > 3 } else { today >= self.due || self.due - today > Self::PAUSE } { self.up = true; self.days = 1; }
        true
    }
    pub fn close(&mut self, today: i64, seed: i64) {
        let (from, to) = Self::GAPS[self.round.clamp(0, 2) as usize];
        self.away(today + from + seed.rem_euclid(to - from + 1));
    }
    pub fn clicked(&mut self, today: i64) { self.away(today + Self::PAUSE); }
    fn away(&mut self, due: i64) { *self = Pizza { up: false, days: 0, last: self.last, due, round: self.round + 1 }; }

    fn parse(v: &str) -> Option<Pizza> {
        let n: Vec<i64> = v.split(',').map(|x| x.parse().ok().filter(|n| (0..10_000_000).contains(n))).collect::<Option<_>>()?;
        let [up, days, last, due, round] = n[..] else { return None };
        Some(Pizza { up: up == 1, days, last, due, round })
    }
    fn line(&self) -> String { format!("{},{},{},{},{}", self.up as u8, self.days, self.last, self.due, self.round) }
}

/// The sidebar's sections, in their first order.
pub const SECTIONS: [&str; 4] = ["quick", "favorites", "drives", "tree"];

pub struct Settings {
    pub dir: PathBuf,
    pub theme: String,
    pub backdrop: i32,        // 1 solid, 2 tint (mica), 3 blur (acrylic)
    pub opacity: f32,         // 30–100: the layer over the backdrop
    pub bg_image: String,     // a picture behind the panes, "" = none
    pub bg_opacity: f32,      // 5–100
    pub bg_blur: f32,         // 0–40 px
    pub bg_bright: f32,       // −100 black … +100 white
    pub accent: String,
    pub accent_strength: f32, // 0.3–2.5: how opaque the accent tints are
    pub row_pad: f32,
    pub text_scale: f32,
    pub animations: bool,
    pub renderer: String,     // what draws the windows: "opengl", "directx", "vulkan"; read at start
    pub smooth_scroll: bool,
    pub autoscroll: bool,     // middle-click on the list's empty space scrolls by moving the mouse
    pub autoscroll_x: bool,   // ... sideways too
    pub scale: [f32; 4],      // per area, on top of text_scale: sidebar, tabs, path bar, file list (0.7–1.5)
    pub single_pane: bool,
    pub preview: bool,
    pub preview_width: f32,
    pub stats: i32,
    pub item_tips: bool,
    pub tip_delay: u32,       // ms before a tooltip shows
    pub quicklook: bool,      // Space asks QuickLook when it runs
    pub delete_sound: bool,
    pub confirm_recycle: bool, // Delete asks before the Recycle Bin too
    pub folder_sizes: u8,     // folders measured: 0 everywhere, 1 local drives only, 2 never
    pub missing_apps: bool,   // right-click items for sister apps that aren't installed (they open the app's page)
    pub transfers: String,    // where copies show: "button", "window", "bottom"
    pub transfers_close: bool,
    pub take_win_e: bool,
    pub close_to_tray: bool,
    pub verify: bool,
    pub parallel_copy: bool,
    pub search_limit: usize,
    pub internal_editor: bool,
    pub show_hidden: bool,
    pub dots_hidden: bool,
    pub shortcuts_with_folders: bool,
    pub native_menu: bool,
    pub close_empty_pane: bool,
    pub f5_copies: bool,
    pub age_badges: bool,
    pub quick_list: usize,
    pub quick_lists: Vec<(String, Vec<String>)>, // name → pinned folders
    pub recent: Vec<String>,
    pub destinations: Vec<String>,
    pub closed_tabs: Vec<String>,
    pub update_later: String, // the version "Later" folded into one line
    pub sidebar_width: f32,
    pub sidebar_collapsed: HashSet<String>,
    pub sidebar_hidden: HashSet<String>,
    pub sidebar_order: Vec<String>, // the sidebar's sections, top to bottom: quick, favorites, drives, tree
    pub split: f32,
    pub window: Option<[f32; 4]>,
    pub maximized: bool,
    pub column_widths: [HashMap<String, f32>; 2], // each pane's own
    pub folder_views: HashMap<String, ViewMode>,
    pub folder_sorts: HashMap<String, (SortKey, bool)>,
    pub date_groups: HashSet<String>,
    pub tabs: [Vec<String>; 2],
    pub active_tab: [usize; 2],
    pub pins: [Vec<usize>; 2],
    pub last_seen: String,
    pub pizza: Pizza,
    pub dirty: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group { Appearance, Files, Transfers }

pub const RECENT_MAX: usize = 25;
pub const DEST_MAX: usize = 8;

pub fn bump(list: &mut Vec<String>, path: &str, max: usize) {
    list.retain(|x| !x.eq_ignore_ascii_case(path));
    list.insert(0, path.to_string());
    list.truncate(max);
}

pub(crate) fn data_dir() -> PathBuf {
    if let Ok(p) = std::env::var("FLR_PROFILE") { if !p.is_empty() { return PathBuf::from(p); } }
    // a portable copy (portable.txt beside the exe) keeps everything in Data beside it, so the folder can travel
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf())) { if dir.join("portable.txt").exists() { return dir.join("Data"); } }
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("ProtagonistLabs").join("File Labs")
}

impl Settings {
    pub fn defaults() -> Settings {
        Settings {
            dir: data_dir(), theme: "default".into(), backdrop: 3, opacity: 70.0, bg_image: String::new(), bg_opacity: 40.0, bg_blur: 0.0, bg_bright: 0.0,
            accent: "#4C8DFF".into(), accent_strength: 1.0, row_pad: 3.0, text_scale: 1.0, animations: true, renderer: "opengl".into(),
            smooth_scroll: false, autoscroll: false, autoscroll_x: true, scale: [1.0; 4], tip_delay: 1500, quicklook: false, delete_sound: true, confirm_recycle: false, folder_sizes: 0, missing_apps: true,
            transfers: "button".into(), transfers_close: true, take_win_e: true, close_to_tray: false,
            single_pane: false, preview: false, preview_width: 380.0, stats: 2, item_tips: true, verify: false, parallel_copy: true,
            search_limit: 10_000, internal_editor: true, show_hidden: false, dots_hidden: false, shortcuts_with_folders: false,
            native_menu: false, close_empty_pane: false, f5_copies: false, age_badges: true, quick_list: 0,
            quick_lists: vec![("Quick access".into(), Vec::new())], recent: Vec::new(), destinations: Vec::new(), closed_tabs: Vec::new(), update_later: String::new(),
            sidebar_width: 270.0, sidebar_collapsed: HashSet::new(), sidebar_hidden: HashSet::new(), sidebar_order: SECTIONS.map(String::from).to_vec(), split: 0.5, window: None, maximized: false,
            column_widths: [HashMap::new(), HashMap::new()], folder_views: HashMap::new(), folder_sorts: HashMap::new(), date_groups: HashSet::new(),
            tabs: [Vec::new(), Vec::new()], active_tab: [0, 0], pins: [Vec::new(), Vec::new()], last_seen: String::new(), pizza: Pizza::default(), dirty: false,
        }
    }

    pub fn file(&self) -> PathBuf { self.dir.join("settings.txt") }

    pub fn load() -> Settings {
        let mut s = Settings::defaults();
        let Ok(text) = std::fs::read_to_string(s.file()) else { return s };
        let text = text.trim_start_matches('\u{feff}');
        let num = |v: &str| v.trim().parse::<f32>().ok().filter(|x| x.is_finite());
        let list = |v: &str| v.split('|').filter(|x| !x.is_empty()).map(str::to_string).collect::<Vec<_>>();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k {
                "theme" => if crate::theme::all().iter().any(|t| t.id == v) { s.theme = v.into() },
                "backdrop" => if let Ok(x) = v.parse::<i32>() { if (1..=3).contains(&x) { s.backdrop = x } },
                "opacity" => if let Some(x) = num(v) { s.opacity = x.clamp(30.0, 100.0) },
                "bgimage" => s.bg_image = v.into(),
                "bgopacity" => if let Some(x) = num(v) { s.bg_opacity = x.clamp(5.0, 100.0) },
                "bgblur" => if let Some(x) = num(v) { s.bg_blur = x.clamp(0.0, 40.0) },
                "bgbright" => if let Some(x) = num(v) { s.bg_bright = x.clamp(-100.0, 100.0) },
                "accentstrength" => if let Some(x) = num(v) { s.accent_strength = x.clamp(0.3, 2.5) },
                "smoothscroll" => s.smooth_scroll = v == "1",
                "autoscroll" => s.autoscroll = v == "1",
                "autoscrollx" => s.autoscroll_x = v != "0",
                "scale.sidebar" | "scale.tabs" | "scale.path" | "scale.list" => if let Some(x) = num(v) {
                    s.scale[["scale.sidebar", "scale.tabs", "scale.path", "scale.list"].iter().position(|a| *a == k).unwrap_or(0)] = x.clamp(0.7, 1.5) },
                "tipdelay" => if let Ok(x) = v.parse::<u32>() { s.tip_delay = x.min(3000) },
                "quicklook" => s.quicklook = v == "1",
                "deletesound" => s.delete_sound = v == "1",
                "confirmrecycle" => s.confirm_recycle = v == "1",
                "foldersizes" => s.folder_sizes = match v { "local" => 1, "off" => 2, _ => 0 },
                "missingapps" => s.missing_apps = v != "0",
                "transfers" if ["button", "window", "bottom"].contains(&v) => s.transfers = v.into(),
                "transfersclose" => s.transfers_close = v != "0",
                "wine" => s.take_win_e = v != "0",
                "tray" => s.close_to_tray = v == "1",
                "accent" if v.len() == 7 && v.starts_with('#') && v[1..].chars().all(|c| c.is_ascii_hexdigit()) => s.accent = v.into(),
                "rowpad" => if let Some(x) = num(v) { s.row_pad = x.clamp(0.0, 8.0) },
                "textscale" => if let Some(x) = num(v) { s.text_scale = x.clamp(1.0, 1.6) },
                "animations" => s.animations = v == "1",
                "renderer" => if ["opengl", "directx", "vulkan"].contains(&v) { s.renderer = v.to_string() },
                "singlepane" => s.single_pane = v == "1",
                "preview" => s.preview = v == "1",
                "previewwidth" => if let Some(x) = num(v) { s.preview_width = x.clamp(200.0, 1600.0) },
                "stats" => if let Ok(x) = v.parse::<i32>() { if (0..=2).contains(&x) { s.stats = x } },
                "itemtips" => s.item_tips = v == "1",
                "verify" => s.verify = v == "1",
                "parallel" => s.parallel_copy = v != "0",
                "searchlimit" => if let Ok(x) = v.parse() { s.search_limit = x },
                "internaleditor" => s.internal_editor = v == "1",
                "hidden" => s.show_hidden = v == "1",
                "dothidden" => s.dots_hidden = v == "1",
                "shortcutfolders" => s.shortcuts_with_folders = v == "1",
                "nativemenu" => s.native_menu = v == "1",
                "closeemptypane" => s.close_empty_pane = v == "1",
                "f5copies" => s.f5_copies = v == "1",
                "agebadges" => s.age_badges = v != "0",
                "quicklist" => if let Ok(x) = v.parse() { s.quick_list = x },
                "quick" => if let Some((name, rest)) = v.split_once('|') {
                    if s.quick_lists.len() == 1 && s.quick_lists[0].1.is_empty() && s.quick_lists[0].0 == "Quick access" { s.quick_lists.clear(); }
                    s.quick_lists.push((name.to_string(), list(rest)));
                },
                "recent" => s.recent = list(v).into_iter().take(RECENT_MAX).collect(),
                "destinations" => s.destinations = list(v).into_iter().take(DEST_MAX).collect(),
                "closedtabs" => s.closed_tabs = list(v),
                "updatelater" => s.update_later = v.to_string(),
                "sidebar" => if let Some(x) = num(v) { s.sidebar_width = x.clamp(160.0, 600.0) },
                "sidebarcollapsed" => s.sidebar_collapsed = v.split(',').filter(|x| !x.is_empty()).map(str::to_string).collect(),
                "sidebarorder" => s.sidebar_order = v.split(',').filter(|x| !x.is_empty()).map(str::to_string).collect(),
                "sidebarhidden" => s.sidebar_hidden = v.split(',').filter(|x| !x.is_empty()).map(str::to_string).collect(),
                "split" => if let Some(x) = num(v) { s.split = x.clamp(0.15, 0.85) },
                "maximized" => s.maximized = v == "1",
                "window" => {
                    let p: Vec<f32> = v.split(',').filter_map(num).collect();
                    if p.len() == 4 && p[2] > 200.0 && p[3] > 150.0 { s.window = Some([p[0], p[1], p[2], p[3]]); }
                }
                "lastseen" => s.last_seen = v.into(),
                "pizza" => if let Some(p) = Pizza::parse(v) { s.pizza = p },
                "groupdate" if !v.is_empty() => { s.date_groups.insert(v.to_lowercase()); }
                "folderview" => if let Some((m, p)) = v.split_once('|') { if let Some(m) = ViewMode::parse(m) { s.folder_views.insert(p.to_lowercase(), m); } },
                "sort" => {
                    let p: Vec<&str> = v.splitn(3, '|').collect();
                    if p.len() == 3 && !p[2].is_empty() { s.folder_sorts.insert(p[2].to_lowercase(), (SortKey::parse(p[0]), p[1] == "1")); }
                }
                _ => {
                    if let Some(col) = k.strip_prefix("col.") { if let Some(x) = num(v) {
                        // col.Left.Size, col.Right.Size; up to 2.0.24 col.Size was both panes'
                        for (i, side) in ["Left.", "Right."].iter().enumerate() {
                            let Some(col) = col.strip_prefix(side).or((!col.contains('.')).then_some(col)) else { continue };
                            s.column_widths[i].insert(col.to_string(), x.clamp(if col == "Name" { 30.0 } else { 0.0 }, 2000.0));
                        }
                    } }
                    for (i, side) in ["Left", "Right"].iter().enumerate() {
                        if k == format!("tabs.{side}") { s.tabs[i] = list(v); }
                        if k == format!("activetab.{side}") { s.active_tab[i] = v.parse().unwrap_or(0); }
                        if k == format!("pins.{side}") { s.pins[i] = v.split(',').filter_map(|x| x.parse().ok()).collect(); }
                    }
                }
            }
        }
        // File Labs 1.0 kept Quick access in quickaccess.txt: a path a line, "# name" starting another list. Read once,
        // until this version saves its own lists here
        if !text.lines().any(|l| l.starts_with("quick=")) {
            if let Ok(old) = std::fs::read_to_string(s.dir.join("quickaccess.txt")) {
                let mut lists: Vec<(String, Vec<String>)> = Vec::new();
                for l in old.lines().map(str::trim).filter(|l| !l.is_empty()) {
                    match l.strip_prefix("# ").map(str::trim).filter(|n| !n.is_empty()) {
                        Some(name) => lists.push((name.to_string(), Vec::new())),
                        None => { if lists.is_empty() { lists.push(("Quick access".into(), Vec::new())); } lists.last_mut().unwrap().1.push(l.to_string()); }
                    }
                }
                if !lists.is_empty() { s.quick_lists = lists; }
            }
        }
        // saved order first, then any section it doesn't name (one added in a later version)
        s.sidebar_order.retain(|k| SECTIONS.contains(&k.as_str()));
        for k in SECTIONS { if !s.sidebar_order.iter().any(|x| x == k) { s.sidebar_order.push(k.to_string()); } }
        if s.quick_lists.is_empty() { s.quick_lists.push(("Quick access".into(), Vec::new())); }
        s.quick_list = s.quick_list.min(s.quick_lists.len() - 1);
        s
    }

    pub fn save(&mut self) {
        self.dirty = false;
        let b = |x: bool| if x { "1" } else { "0" };
        let mut out: Vec<String> = vec![
            format!("theme={}", self.theme), format!("backdrop={}", self.backdrop), format!("opacity={}", self.opacity), format!("bgimage={}", self.bg_image),
            format!("bgopacity={}", self.bg_opacity), format!("bgblur={}", self.bg_blur), format!("bgbright={}", self.bg_bright),
            format!("accent={}", self.accent), format!("accentstrength={}", self.accent_strength), format!("rowpad={}", self.row_pad),
            format!("smoothscroll={}", b(self.smooth_scroll)), format!("autoscroll={}", b(self.autoscroll)), format!("autoscrollx={}", b(self.autoscroll_x)),
            format!("scale.sidebar={}", self.scale[0]), format!("scale.tabs={}", self.scale[1]), format!("scale.path={}", self.scale[2]), format!("scale.list={}", self.scale[3]),
            format!("tipdelay={}", self.tip_delay), format!("quicklook={}", b(self.quicklook)), format!("deletesound={}", b(self.delete_sound)), format!("confirmrecycle={}", b(self.confirm_recycle)), format!("foldersizes={}", ["all", "local", "off"][self.folder_sizes.min(2) as usize]),
            format!("missingapps={}", b(self.missing_apps)), format!("transfers={}", self.transfers), format!("transfersclose={}", b(self.transfers_close)),
            format!("wine={}", b(self.take_win_e)), format!("tray={}", b(self.close_to_tray)),
            format!("textscale={}", self.text_scale), format!("animations={}", b(self.animations)), format!("renderer={}", self.renderer), format!("singlepane={}", b(self.single_pane)),
            format!("preview={}", b(self.preview)), format!("previewwidth={}", self.preview_width), format!("stats={}", self.stats),
            format!("itemtips={}", b(self.item_tips)), format!("verify={}", b(self.verify)), format!("parallel={}", b(self.parallel_copy)),
            format!("searchlimit={}", self.search_limit), format!("internaleditor={}", b(self.internal_editor)), format!("hidden={}", b(self.show_hidden)),
            format!("dothidden={}", b(self.dots_hidden)), format!("shortcutfolders={}", b(self.shortcuts_with_folders)), format!("nativemenu={}", b(self.native_menu)),
            format!("closeemptypane={}", b(self.close_empty_pane)), format!("f5copies={}", b(self.f5_copies)), format!("agebadges={}", b(self.age_badges)),
            format!("quicklist={}", self.quick_list), format!("recent={}", self.recent.join("|")), format!("destinations={}", self.destinations.join("|")),
            format!("closedtabs={}", self.closed_tabs.join("|")), format!("updatelater={}", self.update_later), format!("sidebar={}", self.sidebar_width),
            format!("sidebarcollapsed={}", self.sidebar_collapsed.iter().cloned().collect::<Vec<_>>().join(",")),
            format!("sidebarorder={}", self.sidebar_order.join(",")),
            format!("sidebarhidden={}", self.sidebar_hidden.iter().cloned().collect::<Vec<_>>().join(",")),
            format!("split={}", self.split), format!("maximized={}", b(self.maximized)), format!("lastseen={}", self.last_seen), format!("pizza={}", self.pizza.line()),
        ];
        if let Some(w) = self.window { out.push(format!("window={},{},{},{}", w[0], w[1], w[2], w[3])); }
        for (name, pins) in &self.quick_lists { out.push(format!("quick={}|{}", name, pins.join("|"))); }
        for (i, side) in ["Left", "Right"].iter().enumerate() {
            out.push(format!("tabs.{side}={}", self.tabs[i].join("|")));
            out.push(format!("activetab.{side}={}", self.active_tab[i]));
            for (c, w) in &self.column_widths[i] { out.push(format!("col.{side}.{c}={w}")); }
            out.push(format!("pins.{side}={}", self.pins[i].iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")));
        }
        for (p, m) in &self.folder_views { out.push(format!("folderview={}|{}", m.label(), p)); }
        for (p, (k, d)) in &self.folder_sorts { out.push(format!("sort={}|{}|{}", k.label(), b(*d), p)); }
        for p in &self.date_groups { out.push(format!("groupdate={p}")); }
        let _ = std::fs::create_dir_all(&self.dir);
        // written beside and renamed over: a crash halfway must not leave half a settings file
        let tmp = self.dir.join("settings.tmp");
        if std::fs::write(&tmp, out.join("\n")).is_ok() { let _ = std::fs::rename(&tmp, self.file()); }
    }

    /// Settings → Reset: a card's settings back to how the app comes (the groups of the WPF app's SettingsWindow).
    pub fn reset(&mut self, group: Group) {
        let d = Settings::defaults();
        match group {
            Group::Appearance => {
                self.theme = d.theme; self.backdrop = d.backdrop; self.opacity = d.opacity; self.bg_image = d.bg_image; self.bg_opacity = d.bg_opacity;
                self.bg_blur = d.bg_blur; self.bg_bright = d.bg_bright; self.accent = d.accent; self.accent_strength = d.accent_strength; self.row_pad = d.row_pad;
                self.text_scale = d.text_scale; self.scale = d.scale; self.single_pane = d.single_pane; self.close_empty_pane = d.close_empty_pane; self.stats = d.stats;
                self.animations = d.animations; self.smooth_scroll = d.smooth_scroll; self.autoscroll = d.autoscroll; self.autoscroll_x = d.autoscroll_x;
                self.age_badges = d.age_badges; self.sidebar_hidden = d.sidebar_hidden;
            }
            Group::Files => {
                self.show_hidden = d.show_hidden; self.dots_hidden = d.dots_hidden; self.shortcuts_with_folders = d.shortcuts_with_folders; self.internal_editor = d.internal_editor;
                self.quicklook = d.quicklook; self.item_tips = d.item_tips; self.tip_delay = d.tip_delay; self.delete_sound = d.delete_sound; self.confirm_recycle = d.confirm_recycle; self.folder_sizes = d.folder_sizes; self.native_menu = d.native_menu;
                self.search_limit = d.search_limit; self.missing_apps = d.missing_apps;
            }
            Group::Transfers => { self.verify = d.verify; self.parallel_copy = d.parallel_copy; self.f5_copies = d.f5_copies; self.transfers = d.transfers; self.transfers_close = d.transfers_close; }
        }
        self.dirty = true;
    }

    pub fn pins(&self) -> &Vec<String> { &self.quick_lists[self.quick_list].1 }
    pub fn pins_mut(&mut self) -> &mut Vec<String> { self.dirty = true; &mut self.quick_lists[self.quick_list].1 }
}

#[cfg(test)]
mod tests {
    use super::Pizza;

    #[test]
    fn the_pizza_button_comes_and_goes() {
        let mut p = Pizza::default();
        for d in 100..103 { assert!(p.open(d, 0) && !p.open(d, 0) && !p.up); } // three days of use without it
        assert!(p.open(103, 0) && p.up);
        p.close(103, 0);
        assert!(!p.up && p.due == 107);
        p.open(106, 0); assert!(!p.up);
        p.open(120, 0); assert!(p.up); // back at the first use after its date
        for d in [121, 125] { p.open(d, 0); assert!(p.up); }
        p.open(130, 10); assert!(!p.up && p.due == 150); // nobody closed it: three days of use, then away for longer
        for seed in 0..40 { let mut q = p; q.round = 9; q.close(200, seed); assert!((230..=245).contains(&q.due)); }
        p.open(150, 0); p.clicked(150); assert!(!p.up && p.due == 240);
        let mut wrong = Pizza { due: 9999, ..p }; wrong.open(300, 0); assert!(wrong.up);
        assert_eq!(Pizza::parse(&p.line()), Some(p));
        assert!(Pizza::parse("1,2").is_none() && Pizza::parse("1,-5,3,4,5").is_none());
    }
}
