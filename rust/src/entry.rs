//! A folder's rows: reading them, their sort keys and order, and how sizes, dates and ages are written.
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};

use eframe::egui::{Color32, TextureHandle};

pub const SIZE_PENDING: i64 = -1; // a folder still being measured
pub const SIZE_NONE: i64 = -2; // not measured (drives, shares)

/// One row. Name, kind and sort key never change; what does change (size, date, version, icon) is set from worker
/// threads while the row is on screen, so those are atomics and the listing can be shared without a lock.
pub struct Entry {
    pub name: Box<str>,
    pub key: Box<[u8]>,
    pub is_dir: bool,
    pub size: AtomicI64,
    pub modified: AtomicI64, // FILETIME: 100 ns since 1601, 0 = none
    pub version: OnceLock<Box<str>>,
    pub icon: OnceLock<TextureHandle>,
    pub thumb: std::sync::Mutex<Option<(u32, TextureHandle)>>, // the icon views' picture and the size it was asked at
    pub lnk_folder: OnceLock<Option<Box<str>>>, // a shortcut's target when it is a folder, read once
    pub location: Box<str>, // search results: the folder it was found in, relative to where the search started
    pub path: Option<Box<str>>, // only where it is not dir + name (drives, search results)
}

impl Entry {
    pub fn new(name: &str, is_dir: bool, size: i64, modified: i64) -> Entry {
        Entry {
            name: name.into(),
            key: sort_key(name),
            is_dir,
            size: AtomicI64::new(size),
            modified: AtomicI64::new(modified),
            version: OnceLock::new(),
            icon: OnceLock::new(),
            thumb: Default::default(),
            lnk_folder: OnceLock::new(),
            location: "".into(),
            path: None,
        }
    }
    pub fn size(&self) -> i64 { self.size.load(Relaxed) }
    pub fn modified(&self) -> i64 { self.modified.load(Relaxed) }
    /// The extension, lower case, without the dot; "" for folders.
    pub fn ext(&self) -> String {
        if self.is_dir { return String::new(); }
        match self.name.rfind('.') { Some(i) if i > 0 => self.name[i + 1..].to_lowercase(), _ => String::new() }
    }
    pub fn version(&self) -> &str { self.version.get().map(|v| &**v).unwrap_or("") }
}

/// A folder as it was read: rows in disk order, never reordered, so an index names a row for as long as the listing lives.
pub struct Listing {
    pub id: u64,
    pub dir: String,
    pub entries: Vec<Entry>,
    pub stamp: i64, // the folder's own timestamp when it was read
}

static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
pub fn next_id() -> u64 { NEXT_ID.fetch_add(1, Relaxed) }

#[link(name = "kernel32")]
extern "system" {
    fn LCMapStringEx(locale: *const u16, flags: u32, src: *const u16, src_len: i32, dest: *mut u8, dest_len: i32,
        version: *const core::ffi::c_void, reserved: *const core::ffi::c_void, handle: isize) -> i32;
}

/// A name as bytes that compare the way Explorer orders names ("file2" before "file10", "_drafts" first):
/// LCMAP_SORTKEY | NORM_IGNORECASE | SORT_DIGITSASNUMBERS, the same key the WPF app sorts by.
pub fn sort_key(name: &str) -> Box<[u8]> {
    if name.is_empty() { return Box::new([]); }
    let wide: Vec<u16> = std::ffi::OsStr::new(name).encode_wide().collect();
    let mut buf = [0u8; 2048]; // a 255-character name needs 1025 at most
    const FLAGS: u32 = 0x400 | 0x1 | 0x8;
    unsafe {
        let n = LCMapStringEx(std::ptr::null(), FLAGS, wide.as_ptr(), wide.len() as i32, buf.as_mut_ptr(), buf.len() as i32, std::ptr::null(), std::ptr::null(), 0);
        if n > 0 { return buf[..n as usize].into(); }
        let need = LCMapStringEx(std::ptr::null(), FLAGS, wide.as_ptr(), wide.len() as i32, std::ptr::null_mut(), 0, std::ptr::null(), std::ptr::null(), 0);
        let mut big = vec![0u8; need.max(0) as usize];
        LCMapStringEx(std::ptr::null(), FLAGS, wide.as_ptr(), wide.len() as i32, big.as_mut_ptr(), big.len() as i32, std::ptr::null(), std::ptr::null(), 0);
        big.into()
    }
}

pub fn filetime_of(t: std::time::SystemTime) -> i64 {
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => (d.as_nanos() / 100) as i64 + 116_444_736_000_000_000,
        Err(_) => 0,
    }
}
pub fn systemtime_of(ft: i64) -> std::time::SystemTime {
    let unix100 = (ft - 116_444_736_000_000_000).max(0) as u64;
    std::time::UNIX_EPOCH + std::time::Duration::from_nanos(unix100 * 100)
}

pub fn dir_stamp(dir: &str) -> i64 {
    std::fs::metadata(dir).map(|m| m.last_write_time() as i64).unwrap_or(0)
}

/// Reads a folder. Names get their sort keys here, on the calling (worker) thread; above 4096 names on several threads.
pub fn read_folder(dir: &str, show_hidden: bool, dots_hidden: bool) -> Result<Listing, String> {
    const HIDDEN: u32 = 0x2;
    let stamp = dir_stamp(dir);
    let mut raw: Vec<(String, bool, i64, i64)> = Vec::new();
    let rd = std::fs::read_dir(dir).map_err(|e| e.to_string())?;
    for item in rd {
        let Ok(item) = item else { continue };
        let Ok(meta) = item.metadata() else { continue }; // from the find data: no extra call per file
        let name = item.file_name().to_string_lossy().into_owned();
        if !show_hidden && (meta.file_attributes() & HIDDEN != 0 || dots_hidden && name.starts_with('.')) { continue; }
        let is_dir = meta.is_dir();
        raw.push((name, is_dir, if is_dir { SIZE_PENDING } else { meta.file_size() as i64 }, meta.last_write_time() as i64));
    }
    let make = |r: &(String, bool, i64, i64)| Entry::new(&r.0, r.1, r.2, r.3);
    let entries: Vec<Entry> = if raw.len() < 4096 {
        raw.iter().map(make).collect()
    } else {
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
        let chunk = raw.len().div_ceil(threads);
        std::thread::scope(|s| {
            let parts: Vec<_> = raw.chunks(chunk).map(|c| s.spawn(move || c.iter().map(make).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
        })
    };
    Ok(Listing { id: next_id(), dir: dir.to_string(), entries, stamp })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortKey { Name, Size, Type, Modified, Version }
impl SortKey {
    pub const ALL: [SortKey; 5] = [SortKey::Name, SortKey::Size, SortKey::Type, SortKey::Modified, SortKey::Version];
    pub fn label(self) -> &'static str {
        match self { SortKey::Name => "Name", SortKey::Size => "Size", SortKey::Type => "Type", SortKey::Modified => "Modified", SortKey::Version => "Version" }
    }
    pub fn parse(s: &str) -> SortKey { Self::ALL.into_iter().find(|k| k.label() == s).unwrap_or(SortKey::Name) }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sort { pub key: SortKey, pub desc: bool, pub shortcuts: bool }
impl Default for Sort { fn default() -> Self { Sort { key: SortKey::Name, desc: false, shortcuts: false } } }

/// The rows' order: ".." never exists here, folders first, then the chosen column, ties by name. Each row's values are
/// read once before sorting (a size arriving halfway must not change a comparison), so this runs on any thread.
pub fn sorted_order(l: &Listing, sort: Sort, folder_shortcut: &dyn Fn(&Entry) -> bool) -> Vec<u32> {
    struct Rec { rank: u8, num: i64, text: Box<[u8]>, idx: u32 }
    let mut recs: Vec<Rec> = l.entries.iter().enumerate().map(|(i, e)| Rec {
        rank: if e.is_dir || sort.shortcuts && folder_shortcut(e) { 0 } else { 1 },
        num: match sort.key { SortKey::Size => e.size(), SortKey::Modified => e.modified(), _ => 0 },
        text: match sort.key { SortKey::Type => sort_key(&e.ext()), SortKey::Version => sort_key(e.version()), _ => Box::new([]) },
        idx: i as u32,
    }).collect();
    recs.sort_unstable_by(|a, b| {
        a.rank.cmp(&b.rank).then_with(|| {
            let r = a.num.cmp(&b.num).then_with(|| a.text.cmp(&b.text))
                .then_with(|| l.entries[a.idx as usize].key.cmp(&l.entries[b.idx as usize].key))
                .then_with(|| a.idx.cmp(&b.idx));
            if sort.desc { r.reverse() } else { r }
        })
    });
    recs.into_iter().map(|r| r.idx).collect()
}

// ---- how things are written ----

/// "16 bytes", "11.6 MB", "2 TB": thousands, one decimal, as the WPF app.
pub fn fmt_size(b: i64) -> String {
    const U: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let (mut v, mut i) = (b as f64, 0);
    while v >= 1000.0 && i < U.len() - 1 { v /= 1000.0; i += 1; }
    if i == 0 { return format!("{b} bytes"); }
    let s = format!("{v:.1}");
    format!("{} {}", s.strip_suffix(".0").unwrap_or(&s), U[i])
}

pub fn size_text(size: i64) -> String {
    match size { SIZE_NONE => String::new(), s if s < 0 => "…".into(), s => fmt_size(s) }
}

pub fn local(ft: i64) -> chrono::DateTime<chrono::Local> { chrono::DateTime::<chrono::Local>::from(systemtime_of(ft)) }

pub fn date_text(ft: i64) -> String {
    if ft == 0 { String::new() } else { local(ft).format("%Y-%m-%d  %H:%M").to_string() }
}
pub fn full_date(ft: i64) -> String {
    if ft == 0 { String::new() } else { local(ft).format("%A, %Y-%m-%d %H:%M:%S").to_string() }
}

fn age_hours(ft: i64, now_ft: i64) -> f64 { ((now_ft - ft).max(0) as f64) / 36_000_000_000.0 }

/// "11'", "3h 20'", "5d", "4mo", "2y".
pub fn age_text(ft: i64, now_ft: i64) -> String {
    if ft == 0 { return String::new(); }
    let h = age_hours(ft, now_ft);
    let days = h / 24.0;
    if h < 1.0 { format!("{}'", (h * 60.0) as i64) }
    else if days < 1.0 { format!("{}h {}'", h as i64, ((h * 60.0) as i64) % 60) }
    else if days < 60.0 { format!("{}d", days as i64) }
    else if days < 730.0 { format!("{}mo", (days / 30.0) as i64) }
    else { format!("{}y", (days / 365.0) as i64) }
}

/// Recency at a glance: hot red for minutes, through orange, yellow and teal to grey for a year (log time scale).
pub fn age_color(ft: i64, now_ft: i64) -> Color32 {
    const STOPS: [(f64, [u8; 3]); 6] = [(0.0, [0xFF, 0x4D, 0x5E]), (1.0, [0xFF, 0x8A, 0x3D]), (24.0, [0xFF, 0xD2, 0x3F]),
        (24.0 * 7.0, [0x3D, 0xDC, 0xC8]), (24.0 * 30.0, [0x5B, 0x8D, 0xB8]), (24.0 * 365.0, [0x4A, 0x4A, 0x4A])];
    let x = (age_hours(ft, now_ft) + 1.0).ln();
    for i in 1..STOPS.len() {
        let (a, b) = ((STOPS[i - 1].0 + 1.0).ln(), (STOPS[i].0 + 1.0).ln());
        if x > b { continue; }
        let t = (x - a) / (b - a);
        let (p, q) = (STOPS[i - 1].1, STOPS[i].1);
        let mix = |k: usize| (p[k] as f64 + (q[k] as f64 - p[k] as f64) * t) as u8;
        return Color32::from_rgb(mix(0), mix(1), mix(2));
    }
    let c = STOPS[5].1;
    Color32::from_rgb(c[0], c[1], c[2])
}

/// Today as a day number, by the PC's own clock
pub fn today() -> i64 { chrono::Datelike::num_days_from_ce(&local(now_filetime())) as i64 }
pub fn now_filetime() -> i64 { filetime_of(std::time::SystemTime::now()) }

/// The glyph (Segoe Fluent Icons) and colour a row shows until its real icon arrives, by kind of file.
pub fn kind(name: &str, is_dir: bool) -> (char, Color32, &'static str) {
    let hex = |h: u32| Color32::from_rgb((h >> 16) as u8, (h >> 8) as u8, h as u8);
    if is_dir { return ('\u{E8B7}', hex(0x60A5FA), "folder"); }
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" | "bmp" => ('\u{EB9F}', hex(0xF472B6), "images"),
        "mp4" | "mkv" | "avi" | "mov" | "webm" => ('\u{E714}', hex(0xFB923C), "video"),
        "mp3" | "flac" | "wav" | "ogg" | "m4a" => ('\u{E8D6}', hex(0xA78BFA), "audio"),
        "zip" | "rar" | "7z" | "iso" | "tar" | "gz" | "tgz" => ('\u{F012}', hex(0xFACC15), "archives"),
        "exe" | "msi" | "bat" | "ps1" | "cmd" => ('\u{E756}', hex(0x34D399), "programs"),
        "cs" | "js" | "ts" | "py" | "json" | "xml" | "html" | "xaml" | "rs" | "css" | "c" | "cpp" | "h" => ('\u{E943}', hex(0x38BDF8), "code"),
        "pdf" => ('\u{EA90}', hex(0xF87171), "pdf"),
        _ => ('\u{E7C3}', hex(0x9CA3AF), "other"),
    }
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('\\') { format!("{dir}{name}") } else { format!("{dir}\\{name}") }
}

pub fn path_of(dir: &str, e: &Entry) -> String {
    match &e.path { Some(p) => p.to_string(), None => join(dir, &e.name) }
}

pub fn name_of(path: &str) -> String {
    let t = path.trim_end_matches('\\');
    match Path::new(t).file_name() { Some(n) => n.to_string_lossy().into_owned(), None => t.to_string() }
}

pub fn parent_of(path: &str) -> Option<String> {
    let t = path.trim_end_matches('\\');
    Path::new(t).parent().map(|p| p.to_string_lossy().into_owned()).filter(|p| !p.is_empty())
}

pub type Shared = Arc<Listing>;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_in_explorer_order() {
        let l = Listing { id: 1, dir: String::new(), stamp: 0, entries: ["b", "file10", "_drafts", "file2", "A", "(old)"].iter().map(|n| Entry::new(n, false, 0, 0)).collect() };
        let order = sorted_order(&l, Sort::default(), &|_| false);
        let names: Vec<&str> = order.iter().map(|&i| &*l.entries[i as usize].name).collect();
        assert_eq!(names, ["(old)", "_drafts", "A", "b", "file2", "file10"]);
    }
    #[test]
    fn equal_sizes_come_out_by_name_and_folders_first() {
        let mut e: Vec<Entry> = ["z", "a", "m"].iter().map(|n| Entry::new(n, false, 5, 0)).collect();
        e.push(Entry::new("dir", true, SIZE_PENDING, 0));
        let l = Listing { id: 1, dir: String::new(), stamp: 0, entries: e };
        let order = sorted_order(&l, Sort { key: SortKey::Size, desc: true, shortcuts: false }, &|_| false);
        let names: Vec<&str> = order.iter().map(|&i| &*l.entries[i as usize].name).collect();
        assert_eq!(names, ["dir", "z", "m", "a"]);
    }
    #[test]
    fn sidebar_sections_and_theme_colours() {
        // a first start, with no settings file, still shows every section
        assert_eq!(crate::settings::Settings::defaults().sidebar_order, ["quick", "favorites", "drives", "tree"]);
        // the light themes tone strong colours down as File Labs does; greys and the dark themes keep theirs
        let red = crate::theme::hex("#D63A3A");
        let xp = crate::theme::by_id("xp");
        assert_eq!(xp.map(red), eframe::egui::Color32::from_rgb(0xA0, 0x2B, 0x2B));
        assert_eq!(xp.map(crate::theme::hex("#808080")), crate::theme::hex("#808080"));
        assert_eq!(crate::theme::by_id("default").map(red), red);
        // the terminals turn it into their one colour
        let amber = crate::theme::by_id("amber").map(red);
        assert!(amber.r() > amber.g() && amber.b() < 0x20);
    }

    #[test]
    fn sizes_and_ages() {
        assert_eq!(fmt_size(16), "16 bytes");
        assert_eq!(fmt_size(11_600_000), "11.6 MB");
        assert_eq!(fmt_size(2_000_000_000_000), "2 TB");
        let now = now_filetime();
        assert_eq!(age_text(now - 11 * 600_000_000, now), "11'");
        assert_eq!(age_text(now - 5 * 864_000_000_000, now), "5d");
    }
}
