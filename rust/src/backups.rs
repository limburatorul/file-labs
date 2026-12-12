//! Backups made by two sister apps (Backups.cs of the WPF app), told apart by their first bytes, never by the name alone:
//!   Stash        Stash-<date>.stash (2.1; before: Stash-<date>.zip, Thunderbird-Backup-<date>.zip): a zip with a
//!                manifest.json, or "STASHENC" + AES when it has a password
//!   Backup Labs  <stamp>.bkl (1.3.0; before: plain <stamp>.zip): a zip of C/Users/..., UNC/server/share/...
//!                (drive letter first, no manifest), or "BKLENC1\0" + AES when it has a password
//! The files come from anywhere: every read is capped, and one that isn't what it claims is "could not read"
//! (its own extension) or an ordinary file (a .zip), never a panic.
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use chrono::NaiveDateTime;
use find::regex::Regex;
use find::zip::ZipArchive;

use crate::reel::{get, Parser, J};

pub struct Info {
    pub id: &'static str, pub app: &'static str, // "stash" / "Stash", "backuplabs" / "Backup Labs"
    pub encrypted: bool, pub unreadable: bool,
    pub made: Option<NaiveDateTime>,              // from the manifest or the file name
    pub rows: Vec<(String, String)>,
}

static OLD_STASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(Stash|Thunderbird-Backup)-\d{4}-\d\d-\d\d_\d\d-\d\d-\d\d\.zip$").unwrap());
static OLD_BACKUP_LABS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\d{4}-\d\d-\d\d_\d{6}\.zip$").unwrap());
static IN_PROFILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Thunderbird/(.+?)/(?:Mail|ImapMail)/([^/]+)/(.+)$").unwrap()); // Stash's own rule
static OUTSIDE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^External/(?:Thunderbird/)?(\d+)/(.+)$").unwrap());
static STAMP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d{4}-\d\d-\d\d_(\d\d-\d\d-\d\d|\d{6})").unwrap());
static ROOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[A-Za-z]|UNC/[^/]+/[^/]+)(?:/|$)").unwrap());

fn ext(path: &str) -> String { Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() }

/// Worth a look: the apps' own extensions, or a .zip named the way they named backups. Every other file costs nothing.
pub fn named(path: &str) -> bool {
    let name = crate::entry::name_of(path);
    matches!(ext(path).as_str(), "stash" | "bkl") || OLD_STASH.is_match(&name) || OLD_BACKUP_LABS.is_match(&name)
}

fn new(id: &'static str, path: &str) -> Info {
    let name = crate::entry::name_of(path);
    let made = STAMP.find(&name).and_then(|m| NaiveDateTime::parse_from_str(m.as_str(), "%Y-%m-%d_%H-%M-%S").or_else(|_| NaiveDateTime::parse_from_str(m.as_str(), "%Y-%m-%d_%H%M%S")).ok());
    Info { id, app: if id == "stash" { "Stash" } else { "Backup Labs" }, encrypted: false, unreadable: false, made, rows: Vec::new() }
}

/// What the file is, or None when it is not a backup of either app. Without `details` only the first bytes are read
/// (and a .zip's list of entries); with them, what is inside.
pub fn inspect(path: &str, details: bool) -> Option<Info> {
    if !named(path) { return None; }
    let e = ext(path);
    let own = match e.as_str() { "stash" => Some(new("stash", path)), "bkl" => Some(new("backuplabs", path)), _ => None };
    let unreadable = |i: Option<Info>| i.map(|mut i| { i.unreadable = true; i });
    let mut f = match std::fs::File::open(path) { Ok(f) => f, Err(_) => return unreadable(own) };
    let mut head = [0u8; 8];
    let n = f.read(&mut head).unwrap_or(0);
    if n == 8 && &head == b"STASHENC" { return Some(Info { encrypted: true, ..new("stash", path) }); }
    if n == 8 && &head == b"BKLENC1\0" { return Some(Info { encrypted: true, ..new("backuplabs", path) }); }
    if !(n >= 4 && head.starts_with(b"PK") && matches!(head[2..4], [3, 4] | [5, 6])) { return unreadable(own); }
    if own.is_some() && !details { return own; }
    let Ok(mut z) = ZipArchive::new(std::io::BufReader::new(f)) else { return unreadable(own) };
    let own_id = own.as_ref().map(|i| i.id);
    if own_id != Some("backuplabs") {
        if let Some(m) = manifest(&mut z) { return Some(if details { stash(new("stash", path), &mut z, &m) } else { new("stash", path) }); }
    }
    let rooted = || z.file_names().all(|n| ROOT.is_match(n));
    if own_id == Some("backuplabs") || e == "zip" && OLD_BACKUP_LABS.is_match(&crate::entry::name_of(path)) && z.len() > 0 && rooted() {
        return Some(if details { backup_labs(new("backuplabs", path), &mut z) } else { new("backuplabs", path) });
    }
    unreadable(own) // a .stash without a manifest; a .zip that only looks like one by name is None
}

// Stash's manifest: an object with a Format number and an Apps object. Capped: it lists every file's SHA-256 (about
// 150 bytes a file), so 32 MB is some 200 000 files.
fn manifest<R: std::io::Read + std::io::Seek>(z: &mut ZipArchive<R>) -> Option<Vec<(String, J)>> {
    let entry = z.by_name("manifest.json").ok()?;
    if entry.size() > 32 << 20 { return None; }
    let mut bytes = Vec::new();
    entry.take((32 << 20) + 1).read_to_end(&mut bytes).ok()?; // the stated size can lie
    if bytes.len() > 32 << 20 { return None; }
    let b = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let J::Obj(m) = Parser { b, i: 0 }.value(0)? else { return None };
    (matches!(get(&m, "Format"), Some(J::Num(_))) && matches!(get(&m, "Apps"), Some(J::Obj(_)))).then_some(m)
}

// Counting stops after this much mail per folder and this long for the whole backup, and the count becomes "≥ n".
const FOLDER_CAP: u64 = 64 << 20;
const COUNT_TIME: Duration = Duration::from_secs(3);

fn clip(s: &str, max: usize) -> String { if s.chars().count() <= max { s.into() } else { s.chars().take(max - 1).collect::<String>() + "\u{2026}" } }

fn files_row<R: std::io::Read + std::io::Seek>(z: &mut ZipArchive<R>, skip: &str) -> (String, String) {
    let (mut n, mut bytes) = (0u64, 0u64);
    for i in 0..z.len() {
        let Ok(f) = z.by_index_raw(i) else { continue };
        if f.is_dir() || f.name() == skip { continue; }
        n += 1;
        bytes += f.size();
    }
    ("Files".into(), format!("{} \u{b7} {}", crate::pane_ui::group(n as usize), crate::entry::fmt_size(bytes as i64)))
}

fn stash<R: std::io::Read + std::io::Seek>(mut i: Info, z: &mut ZipArchive<R>, m: &[(String, J)]) -> Info {
    if let Some(J::Str(c)) = get(m, "Created") {
        if let Ok(t) = chrono::DateTime::parse_from_rfc3339(c) { i.made = Some(t.with_timezone(&chrono::Local).naive_local()); }
    }
    if let Some(J::Obj(apps)) = get(m, "Apps") {
        for (app, _) in apps.iter().take(10) {
            let profiles = profiles(z, app);
            let p = if profiles.is_empty() { String::new() } else { format!("{} {}", if profiles.len() == 1 { "profile" } else { "profiles" }, profiles.join(", ")) };
            i.rows.push((clip(app, 60), p));
        }
    }
    i.rows.push(files_row(z, "manifest.json"));
    let names: HashSet<String> = z.file_names().map(str::to_lowercase).collect();
    let clock = Instant::now();
    for k in 0..z.len() {
        let Ok(f) = z.by_index_raw(k) else { continue };
        if f.is_dir() { continue; }
        let full = f.name().to_string();
        drop(f);
        let file = full.rsplit('/').next().unwrap_or("").to_string();
        if full == "manifest.json" || file.to_lowercase().ends_with(".msf") || !names.contains(&(full.to_lowercase() + ".msf")) && file.contains('.') { continue; }
        let (account, folder) = if let Some(c) = IN_PROFILE.captures(&full) { (c[2].to_string(), c[3].to_string()) }
            else if let Some(c) = OUTSIDE.captures(&full) { ("Mail outside the profile".to_string(), c[2].to_string()) }
            else { continue };
        let count = if clock.elapsed() > COUNT_TIME { "not counted".to_string() } else {
            match z.by_index(k) {
                Ok(mut s) => { let (found, whole) = count_messages(&mut s, FOLDER_CAP); format!("{}{} message{}", if whole { "" } else { "\u{2265} " }, crate::pane_ui::group(found as usize), if found == 1 && whole { "" } else { "s" }) }
                Err(_) => "not counted".into(),
            }
        };
        i.rows.push((clip(&format!("{account} / {}", folder.replace(".sbd/", "/")), 60), count));
    }
    i
}

// the profile names in <app>/profiles.ini (Name= lines), from at most its first 64 KB
fn profiles<R: std::io::Read + std::io::Seek>(z: &mut ZipArchive<R>, app: &str) -> Vec<String> {
    let Ok(ini) = z.by_name(&format!("{app}/profiles.ini")) else { return vec![] };
    let mut buf = Vec::new();
    let _ = ini.take(64 << 10).read_to_end(&mut buf);
    let mut out: Vec<String> = Vec::new();
    for l in String::from_utf8_lossy(&buf).lines().map(str::trim) {
        if l.len() >= 5 && l[..5].eq_ignore_ascii_case("name=") { let n = clip(&l[5..], 60); if !out.contains(&n) { out.push(n); } }
    }
    out.truncate(10);
    out
}

/// Messages in an mbox stream: lines starting "From " that are the first line or follow an empty one, the rule Stash
/// splits folders by (RFC 4155). Stops after `cap` bytes and then says the count is not the whole folder.
pub fn count_messages(s: &mut dyn Read, cap: u64) -> (u64, bool) {
    let mut buf = vec![0u8; 1 << 20];
    let (mut found, mut read, mut col) = (0u64, 0u64, 0usize);
    let (mut after_blank, mut from, mut blank) = (true, true, true);
    loop {
        let got = match s.read(&mut buf) { Ok(0) | Err(_) => return (found, true), Ok(n) => n };
        for &b in &buf[..got] {
            if b == b'\n' { after_blank = blank; col = 0; from = true; blank = true; continue; }
            if col < 5 { from &= b == b"From "[col]; if col == 4 && from && after_blank { found += 1; } }
            if b != b'\r' { blank = false; }
            col += 1;
        }
        read += got as u64;
        if read >= cap { return (found, false); }
    }
}

// Backup Labs keeps no manifest; what it backed up is where the files came from: per drive (or share), the deepest
// folder they all share.
fn backup_labs<R: std::io::Read + std::io::Seek>(mut i: Info, z: &mut ZipArchive<R>) -> Info {
    i.rows.push(files_row(z, ""));
    let mut groups: Vec<(String, String)> = Vec::new(); // root (lowercase), common folder
    for name in z.file_names() {
        let Some(m) = ROOT.find(name) else { continue };
        let root = m.as_str().trim_end_matches('/').to_lowercase();
        // a folder entry ("C/x/empty/") is itself, a file is its folder
        let dir = if name.ends_with('/') { name.trim_end_matches('/') } else { name.rsplit_once('/').map_or("", |(d, _)| d) };
        match groups.iter().position(|g| g.0 == root) {
            Some(k) => groups[k].1 = shared(&groups[k].1, dir),
            None if groups.len() < 20 => groups.push((root, dir.to_string())),
            None => {}
        }
    }
    for (_, common) in groups { i.rows.push(("From".into(), clip(&original(&common), 120))); }
    i
}

fn shared(a: &str, b: &str) -> String {
    let (x, y): (Vec<&str>, Vec<&str>) = (a.split('/').collect(), b.split('/').collect());
    let k = x.iter().zip(&y).take_while(|(p, q)| p.eq_ignore_ascii_case(q)).count();
    x[..k].join("/")
}

// C/Users/x → C:\Users\x, UNC/server/share/x → \\server\share\x
fn original(rel: &str) -> String {
    if rel.len() >= 4 && rel[..4].eq_ignore_ascii_case("UNC/") { return format!(r"\\{}", rel[4..].replace('/', "\\")); }
    if rel.len() == 1 { return format!(r"{rel}:\"); }
    let mut c = rel.chars();
    let d = c.next().unwrap_or('?');
    format!("{d}:{}", c.as_str().replace('/', "\\"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_of(path: &Path, files: &[(&str, &[u8])]) {
        let mut w = find::zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (n, b) in files { w.start_file(*n, find::zip::write::SimpleFileOptions::default()).unwrap(); w.write_all(b).unwrap(); }
        w.finish().unwrap();
    }

    #[test]
    fn backups_are_told_by_their_bytes() {
        let t = std::env::temp_dir().join(format!("flr-backups-{}", std::process::id()));
        std::fs::create_dir_all(&t).unwrap();
        let s = |n: &str| t.join(n).to_string_lossy().into_owned();
        // Stash: manifest, a profile, one mbox of 2 messages with its .msf
        zip_of(&t.join("Stash-2026-01-02_03-04-05.stash"), &[
            ("manifest.json", br#"{"Format":2,"Created":"2026-01-02T03:04:05+00:00","Apps":{"Thunderbird":{}},"Files":{}}"#),
            ("Thunderbird/profiles.ini", b"[Profile0]\nName=default\n"),
            ("Thunderbird/p/Mail/pop.x/Inbox", b"From a\nhi\n\nFrom b\nyo\nFrom c not a new one\n"),
            ("Thunderbird/p/Mail/pop.x/Inbox.msf", b""),
        ]);
        let i = inspect(&s("Stash-2026-01-02_03-04-05.stash"), true).unwrap();
        assert_eq!((i.id, i.encrypted, i.unreadable), ("stash", false, false));
        assert_eq!(i.rows[0], ("Thunderbird".into(), "profile default".into()));
        assert!(i.rows.iter().any(|r| r == &("pop.x / Inbox".into(), "2 messages".into())), "{:?}", i.rows);
        // Backup Labs, old name: entries under C/ only
        zip_of(&t.join("2026-01-02_030405.zip"), &[("C/Users/a/x.txt", b"1"), ("C/Users/a/sub/y.txt", b"2")]);
        let i = inspect(&s("2026-01-02_030405.zip"), true).unwrap();
        assert_eq!(i.id, "backuplabs");
        assert!(i.rows.contains(&("From".into(), r"C:\Users\a".into())), "{:?}", i.rows);
        // an ordinary zip with that name is not one; a .stash without a manifest can't be read; encrypted by magic
        zip_of(&t.join("2026-01-02_030406.zip"), &[("readme.txt", b"x")]);
        assert!(inspect(&s("2026-01-02_030406.zip"), true).is_none());
        zip_of(&t.join("a.stash"), &[("x.txt", b"x")]);
        assert!(inspect(&s("a.stash"), true).unwrap().unreadable);
        std::fs::write(t.join("b.bkl"), b"BKLENC1\0rest").unwrap();
        assert!(inspect(&s("b.bkl"), false).unwrap().encrypted);
        assert!(inspect(&s("plain.zip"), false).is_none());
        let _ = std::fs::remove_dir_all(&t);
    }
}
