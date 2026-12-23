//! ZIP and TAR (also .tar.gz / .tgz): listing a folder inside, extracting, and for a ZIP compressing,
//! adding and deleting. Paths inside are '/'-separated; `inner` is the folder shown ("" = the top).
use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone, Timelike};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zip::write::SimpleFileOptions;

pub struct Item { pub name: String, pub is_dir: bool, pub size: u64, pub modified: Option<SystemTime> }

struct Raw { path: String, lower: String, is_dir: bool, size: u64, modified: Option<SystemTime> }

// the last archives read, by their write time: going in and out of folders in one doesn't read it again
type Cache = HashMap<String, (Option<SystemTime>, Arc<Vec<Raw>>)>;
static READ: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);

fn lower_key(archive: &Path) -> String { archive.to_string_lossy().to_lowercase() }

fn forget(archive: &Path) { READ.lock().unwrap().remove(&lower_key(archive)); }

fn bad(msg: String) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, msg) }

pub fn is_archive_name(path: &str) -> bool {
    let p = path.to_lowercase();
    [".zip", ".tar", ".tgz", ".tar.gz"].iter().any(|e| p.ends_with(e))
}

fn is_zip(archive: &Path) -> bool { archive.to_string_lossy().to_lowercase().ends_with(".zip") }

/// An entry's path without the "./" tar puts in front, or a leading slash; "." alone is the top: "".
fn clean(path: &str) -> String {
    let mut p = path;
    while let Some(r) = p.strip_prefix("./") { p = r; }
    let p = p.trim_start_matches('/').trim_end_matches('/');
    if p == "." { String::new() } else { p.to_string() }
}

fn prefix_of(inner: &str) -> String {
    if inner.is_empty() { String::new() } else { format!("{}/", inner.trim_end_matches('/')) }
}

fn zip_time(d: zip::DateTime) -> Option<SystemTime> {
    let n = NaiveDate::from_ymd_opt(d.year().into(), d.month().into(), d.day().into())?
        .and_hms_opt(d.hour().into(), d.minute().into(), d.second().into())?;
    Some(Local.from_local_datetime(&n).earliest()?.into())
}

fn to_zip_time(t: SystemTime) -> Option<zip::DateTime> {
    let l = DateTime::<Local>::from(t);
    zip::DateTime::from_date_and_time(u16::try_from(l.year()).ok()?, l.month() as u8, l.day() as u8,
        l.hour() as u8, l.minute() as u8, l.second() as u8).ok()
}

/// Every entry in order; `each` also gets its content (empty for a folder). `data` false skips opening
/// ZIP entries, which is all a listing needs.
fn visit(archive: &Path, data: bool, each: &mut dyn FnMut(Raw, &mut dyn Read) -> io::Result<()>) -> io::Result<()> {
    let make = |path: String, is_dir, size, modified| {
        (!path.is_empty()).then(|| Raw { lower: path.to_lowercase(), path, is_dir, size, modified })
    };
    let file = BufReader::new(File::open(archive)?);
    if is_zip(archive) {
        let mut z = zip::ZipArchive::new(file)?;
        for i in 0..z.len() {
            let mut f = if data { z.by_index(i)? } else { z.by_index_raw(i)? };
            let name = f.name().replace('\\', "/");
            let (size, modified) = (f.size(), f.last_modified().and_then(zip_time));
            if let Some(raw) = make(clean(&name), name.ends_with('/'), size, modified) { each(raw, &mut f)?; }
        }
        return Ok(());
    }
    let plain = archive.to_string_lossy().to_lowercase().ends_with(".tar");
    let reader: Box<dyn Read> = if plain { Box::new(file) } else { Box::new(flate2::read::GzDecoder::new(file)) };
    let mut tar = tar::Archive::new(reader);
    for e in tar.entries()? {
        let mut e = e?;
        let kind = e.header().entry_type();
        let is_dir = kind.is_dir();
        if !is_dir && !kind.is_file() { continue; } // links, devices: nothing to show or extract
        let name = e.path()?.to_string_lossy().replace('\\', "/");
        let modified = e.header().mtime().ok().map(|s| UNIX_EPOCH + Duration::from_secs(s));
        if let Some(raw) = make(clean(&name), is_dir, e.size(), modified) { each(raw, &mut e)?; }
    }
    Ok(())
}

fn entries(archive: &Path) -> io::Result<Arc<Vec<Raw>>> {
    let stamp = fs::metadata(archive)?.modified().ok();
    let key = lower_key(archive);
    if let Some((s, list)) = READ.lock().unwrap().get(&key) { if *s == stamp { return Ok(list.clone()); } }
    let mut list = Vec::new();
    visit(archive, false, &mut |raw, _| { list.push(raw); Ok(()) })?;
    let list = Arc::new(list);
    let mut cache = READ.lock().unwrap();
    if cache.len() > 8 { cache.clear(); }
    cache.insert(key, (stamp, list.clone()));
    Ok(list)
}

/// What is directly in `inner`: folders (also the ones only implied by a deeper path) and files.
/// A folder's size is 0.
pub fn list(archive: &Path, inner: &str) -> io::Result<Vec<Item>> {
    let (prefix, lower) = (prefix_of(inner), prefix_of(inner).to_lowercase());
    let mut items: Vec<Item> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for e in entries(archive)?.iter() {
        if !e.lower.starts_with(&lower) || e.path.len() == prefix.len() { continue; }
        let Some(rest) = e.path.get(prefix.len()..) else { continue };
        let (name, is_dir, size, implied) = match rest.split_once('/') {
            Some((dir, _)) => (dir, true, 0, true),
            None => (rest, e.is_dir, if e.is_dir { 0 } else { e.size }, false),
        };
        let item = Item { name: name.to_string(), is_dir, size, modified: e.modified };
        match at.get(&name.to_lowercase()) {
            Some(&i) => if !implied { items[i] = item }, // an implied folder never replaces a real entry
            None => { at.insert(name.to_lowercase(), items.len()); items.push(item); }
        }
    }
    Ok(items)
}

/// A path inside an archive as a relative path on disk; ".." and drive letters are refused.
fn safe_rel(rel: &str) -> io::Result<PathBuf> {
    let mut out = PathBuf::new();
    for part in rel.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." || part.contains(':') { return Err(bad(format!("{rel} would land outside the folder"))); }
        out.push(part);
    }
    Ok(out)
}

fn picked(names: &[String], prefix: &str) -> impl Fn(&str) -> bool {
    let picked: Vec<String> = names.iter().map(|n| format!("{prefix}{n}").to_lowercase()).collect();
    move |lower: &str| picked.iter().any(|p| lower == p || lower.strip_prefix(p.as_str()).is_some_and(|r| r.starts_with('/')))
}

/// Writes `names` (files or folders in `inner`) into `dest`, keeping the folders under them. A file already
/// there is left as it was. An entry whose path would end outside `dest` refuses the whole call, before
/// anything is written.
/// Returns the files written and those left alone because they were already there.
pub fn extract(archive: &Path, names: &[String], inner: &str, dest: &Path) -> io::Result<(u64, u64)> {
    let prefix = prefix_of(inner);
    let hit = picked(names, &prefix);
    let rel = |path: &str| safe_rel(path.get(prefix.len()..).unwrap_or(path));
    for e in entries(archive)?.iter().filter(|e| hit(&e.lower)) { rel(&e.path)?; }
    fs::create_dir_all(dest)?;
    let (mut written, mut skipped) = (0u64, 0u64);
    visit(archive, true, &mut |raw, data| {
        if !hit(&raw.lower) { return Ok(()); }
        let target = dest.join(rel(&raw.path)?);
        if raw.is_dir { return fs::create_dir_all(target); }
        if let Some(parent) = target.parent() { fs::create_dir_all(parent)?; }
        let mut out = match OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => { skipped += 1; return Ok(()) }
            Err(e) => return Err(e),
        };
        io::copy(data, &mut out)?;
        if let Some(t) = raw.modified { let _ = out.set_modified(t); }
        written += 1;
        Ok(())
    })?;
    Ok((written, skipped))
}

/// Everything into `dest`; fails before writing anything if a top-level name is already there.
pub fn extract_all(archive: &Path, dest: &Path) -> io::Result<(u64, u64)> {
    let top: Vec<String> = list(archive, "")?.into_iter().map(|i| i.name).collect();
    for name in &top {
        safe_rel(name)?;
        if dest.join(name).try_exists()? {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{name} already exists here")));
        }
    }
    extract(archive, &top, "", dest)
}

struct Job { path: PathBuf, name: String, is_dir: bool }

/// Files and folders to store, with what is in them (entries keep the folder's own name); links and
/// junctions are not followed. Also the total size of the files.
fn collect(paths: &[PathBuf]) -> io::Result<(Vec<Job>, u64)> {
    fn walk(dir: &Path, name: &str, jobs: &mut Vec<Job>, total: &mut u64) -> io::Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let meta = e.metadata()?; // does not follow a link
            if meta.is_symlink() || is_reparse(&meta) { continue; }
            let name = format!("{name}/{}", e.file_name().to_string_lossy());
            if meta.is_dir() {
                jobs.push(Job { path: e.path(), name: format!("{name}/"), is_dir: true }); // keeps empty folders
                walk(&e.path(), &name, jobs, total)?;
            } else {
                *total += meta.len();
                jobs.push(Job { path: e.path(), name, is_dir: false });
            }
        }
        Ok(())
    }
    let (mut jobs, mut total) = (Vec::new(), 0);
    for p in paths {
        let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        if p.is_dir() {
            jobs.push(Job { path: p.clone(), name: format!("{name}/"), is_dir: true });
            walk(p, &name, &mut jobs, &mut total)?;
        } else if p.is_file() {
            total += fs::metadata(p)?.len();
            jobs.push(Job { path: p.clone(), name, is_dir: false });
        }
    }
    Ok((jobs, total))
}

#[cfg(windows)]
fn is_reparse(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn is_reparse(_: &fs::Metadata) -> bool { false }

fn write_file<W: Write + io::Seek>(w: &mut zip::ZipWriter<W>, path: &Path, name: &str, done: &mut u64, total: u64,
                                   progress: &dyn Fn(u64, u64)) -> io::Result<()> {
    let mut src = File::open(path)?;
    let meta = src.metadata()?;
    let mut opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)
        .large_file(meta.len() > u32::MAX as u64);
    if let Some(t) = meta.modified().ok().and_then(to_zip_time) { opts = opts.last_modified_time(t); }
    w.start_file(name, opts)?;
    let mut buf = vec![0u8; 128 * 1024];
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 { return Ok(()); }
        w.write_all(&buf[..n])?;
        *done += n as u64;
        progress(*done, total);
    }
}

/// Makes a new ZIP of `paths`; `progress` gets (bytes done, bytes total). No half-written archive is left on failure.
pub fn compress(paths: &[PathBuf], zip_path: &Path, progress: &dyn Fn(u64, u64)) -> io::Result<()> {
    let (jobs, total) = collect(paths)?;
    let out = File::create_new(zip_path)?;
    let result = (|| {
        let mut w = zip::ZipWriter::new(BufWriter::new(out));
        let mut done = 0;
        progress(0, total);
        for j in &jobs {
            if j.is_dir { w.add_directory(j.name.as_str(), SimpleFileOptions::default())?; }
            else { write_file(&mut w, &j.path, &j.name, &mut done, total, progress)?; }
        }
        w.finish()?.flush()
    })();
    if result.is_err() { let _ = fs::remove_file(zip_path); }
    result
}

/// Adds files and folders (with what is in them) to a ZIP at `inner`; a name already in it is left as it was.
/// Returns the files added and those left out because the archive already had them.
pub fn add(zip: &Path, files: &[PathBuf], inner: &str) -> io::Result<(u64, u64)> {
    put(zip, files, inner).map(|p| (p.files.len() as u64, p.skipped))
}

/// As `add`, then takes the originals away: each file only once it was read back whole from the archive and is still
/// as it was when it went in, each folder only once it is empty. Also returns the files that were added but stayed.
pub fn move_in(zip: &Path, files: &[PathBuf], inner: &str) -> io::Result<(u64, u64, u64)> {
    let put = put(zip, files, inner)?;
    // what is behind a link belongs to another place
    let links: Vec<&PathBuf> = files.iter().filter(|f| fs::symlink_metadata(f).map_or(true, |m| m.is_symlink() || is_reparse(&m))).collect();
    let ours = |p: &Path| !links.iter().any(|l| p.starts_with(l));
    let mut z = zip::ZipArchive::new(BufReader::new(File::open(zip)?))?;
    let mut whole = Vec::new(); // all are read back before the first is deleted
    for (path, name, was) in &put.files {
        let len = io::copy(&mut z.by_name(name)?, &mut io::sink())?; // a wrong checksum is an error
        if len == was.0 { whole.push((path, was)); }
    }
    let mut gone = 0;
    for (path, was) in whole {
        if ours(path) && look(path).is_ok_and(|now| now == *was) && fs::remove_file(path).is_ok() { gone += 1; }
    }
    for dir in put.dirs.iter().rev().filter(|d| ours(d)) { let _ = fs::remove_dir(dir); } // the inner ones come later: they go first
    Ok((put.files.len() as u64, put.skipped, put.files.len() as u64 - gone))
}

type Look = (u64, Option<SystemTime>);
fn look(path: &Path) -> io::Result<Look> { fs::metadata(path).map(|m| (m.len(), m.modified().ok())) }

/// What went into an archive: the files with their names in it and how they looked before, and the folders.
struct Put { files: Vec<(PathBuf, String, Look)>, dirs: Vec<PathBuf>, skipped: u64 }

fn put(zip: &Path, files: &[PathBuf], inner: &str) -> io::Result<Put> {
    let prefix = prefix_of(inner);
    let (jobs, total) = collect(files)?;
    let file = OpenOptions::new().read(true).write(true).open(zip)?;
    let mut have: HashSet<String> = zip::ZipArchive::new(BufReader::new(&file))?
        .file_names().map(|n| clean(&n.replace('\\', "/")).to_lowercase()).collect();
    let mut w = zip::ZipWriter::new_append(file)?;
    let (mut done, mut out) = (0, Put { files: Vec::new(), dirs: Vec::new(), skipped: 0 });
    for j in jobs {
        let name = format!("{prefix}{}", j.name);
        let new = have.insert(clean(&name).to_lowercase());
        if j.is_dir {
            if new { w.add_directory(name.as_str(), SimpleFileOptions::default())?; } // keeps empty folders
            out.dirs.push(j.path);
        } else if new {
            let was = look(&j.path)?;
            write_file(&mut w, &j.path, &name, &mut done, total, &|_, _| {})?;
            out.files.push((j.path, name, was));
        } else { out.skipped += 1; }
    }
    w.finish()?;
    forget(zip);
    Ok(out)
}

/// Takes `names` (files or folders in `inner`) out of a ZIP: the rest is copied as it is, compressed, into a
/// new file that then replaces the old one.
pub fn delete(zip: &Path, names: &[String], inner: &str) -> io::Result<()> {
    let hit = picked(names, &prefix_of(inner));
    let tmp = zip.with_file_name(format!("{}.tmp", zip.file_name().unwrap_or_default().to_string_lossy()));
    let result = (|| {
        let mut src = zip::ZipArchive::new(BufReader::new(File::open(zip)?))?;
        let mut w = zip::ZipWriter::new(BufWriter::new(File::create(&tmp)?));
        for i in 0..src.len() {
            let f = src.by_index_raw(i)?;
            if !hit(&clean(&f.name().replace('\\', "/")).to_lowercase()) { w.raw_copy_file(f)?; }
        }
        w.finish()?.flush()
    })(); // src is closed here, so the rename can replace the file
    let result = result.and_then(|_| fs::rename(&tmp, zip));
    if result.is_err() { let _ = fs::remove_file(&tmp); }
    forget(zip);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A fresh folder under temp, removed when dropped.
    struct Tmp(PathBuf);
    impl Tmp {
        fn new(test: &str) -> Tmp {
            let p = std::env::temp_dir().join(format!("filelabs-rs-find-{}-{test}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
        fn join(&self, s: &str) -> PathBuf { self.0.join(s) }
    }
    impl Drop for Tmp {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    fn names(items: &[Item]) -> Vec<String> {
        let mut n: Vec<String> = items.iter().map(|i| format!("{}{}", i.name, if i.is_dir { "/" } else { "" })).collect();
        n.sort();
        n
    }
    fn s(v: &[&str]) -> Vec<String> { v.iter().map(|x| x.to_string()).collect() }

    fn make_zip(path: &Path, entries: &[(&str, &str)]) {
        let mut w = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, body) in entries {
            if name.ends_with('/') { w.add_directory(*name, SimpleFileOptions::default()).unwrap(); }
            else { w.start_file(*name, SimpleFileOptions::default()).unwrap(); w.write_all(body.as_bytes()).unwrap(); }
        }
        w.finish().unwrap();
    }

    fn tar_bytes(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut b = tar::Builder::new(Vec::new());
        for (name, body) in entries {
            let mut h = tar::Header::new_gnu();
            // raw name: the safe setters refuse ".."
            h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            h.set_size(body.len() as u64);
            h.set_mode(0o644);
            h.set_mtime(1_700_000_000);
            h.set_cksum();
            b.append(&h, body.as_bytes()).unwrap();
        }
        b.into_inner().unwrap()
    }

    fn sample(p: &Path) {
        make_zip(p, &[("a.txt", "AAA"), ("docs/b.txt", "BB"), ("docs/deep/c.txt", "C"), ("empty/", ""), ("Docs/d.txt", "D")]);
    }

    #[test]
    fn names_are_archives() {
        assert!(is_archive_name("X.ZIP") && is_archive_name("a.tar") && is_archive_name("a.tgz") && is_archive_name("a.Tar.GZ"));
        assert!(!is_archive_name("a.7z") && !is_archive_name("zip"));
    }

    #[test]
    fn list_top_and_sub() {
        let t = Tmp::new("list");
        let z = t.join("s.zip");
        sample(&z);
        assert_eq!(names(&list(&z, "").unwrap()), ["a.txt", "docs/", "empty/"]);
        let sub = list(&z, "docs").unwrap();
        assert_eq!(names(&sub), ["b.txt", "d.txt", "deep/"]);
        assert_eq!(sub.iter().find(|i| i.name == "b.txt").unwrap().size, 2);
        assert_eq!(names(&list(&z, "docs/deep/").unwrap()), ["c.txt"]);
        assert!(list(&z, "nothing").unwrap().is_empty());
        assert!(list(&t.join("missing.zip"), "").is_err());
    }

    #[test]
    fn extract_some_and_never_overwrite() {
        let t = Tmp::new("extract");
        let z = t.join("s.zip");
        sample(&z);
        let out = t.join("out");
        extract(&z, &s(&["a.txt", "docs"]), "", &out).unwrap();
        assert_eq!(fs::read_to_string(out.join("a.txt")).unwrap(), "AAA");
        assert_eq!(fs::read_to_string(out.join("docs/deep/c.txt")).unwrap(), "C");
        assert!(!out.join("empty").exists());
        // a file already there stays as it was
        fs::write(out.join("a.txt"), "mine").unwrap();
        extract(&z, &s(&["a.txt"]), "", &out).unwrap();
        assert_eq!(fs::read_to_string(out.join("a.txt")).unwrap(), "mine");
        // from a subfolder: the folder's own name is not kept
        let sub = t.join("sub");
        extract(&z, &s(&["deep"]), "docs", &sub).unwrap();
        assert_eq!(fs::read_to_string(sub.join("deep/c.txt")).unwrap(), "C");
        // extract_all refuses when a name is there, and writes nothing
        let all = t.join("all");
        fs::create_dir_all(all.join("docs")).unwrap();
        let e = extract_all(&z, &all).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert!(!all.join("a.txt").exists());
        extract_all(&z, &t.join("fresh")).unwrap();
        assert!(t.join("fresh/empty").is_dir() && t.join("fresh/docs/deep/c.txt").is_file());
    }

    #[test]
    fn traversal_is_refused() {
        let t = Tmp::new("traversal");
        for (n, bad_name) in ["../evil.txt", "docs/../../evil.txt", "C:/evil.txt", "C:\\evil.txt", "ok/../../evil.txt"].iter().enumerate() {
            let z = t.join(&format!("bad{n}.zip"));
            make_zip(&z, &[("good.txt", "g"), (bad_name, "x")]);
            let out = t.join(&format!("out{n}"));
            let e = extract_all(&z, &out).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{bad_name}");
            assert!(!out.join("good.txt").exists(), "nothing written for {bad_name}");
            assert!(!t.0.join("evil.txt").exists());
        }
        let tg = t.join("bad.tar");
        fs::write(&tg, tar_bytes(&[("../evil.txt", "x")])).unwrap();
        assert!(extract_all(&tg, &t.join("tout")).is_err());
        assert!(!t.0.join("evil.txt").exists());
        // a leading slash is dropped, so the entry stays inside
        let abs = t.join("abs.zip");
        make_zip(&abs, &[("/rooted.txt", "r")]);
        extract_all(&abs, &t.join("aout")).unwrap();
        assert!(t.join("aout/rooted.txt").is_file());
    }

    #[test]
    fn compress_then_list() {
        let t = Tmp::new("compress");
        fs::create_dir_all(t.join("src/folder/inner")).unwrap();
        fs::create_dir_all(t.join("src/folder/hollow")).unwrap();
        fs::write(t.join("src/one.txt"), "1".repeat(300_000)).unwrap();
        fs::write(t.join("src/folder/inner/two.txt"), "22").unwrap();
        let z = t.join("made.zip");
        let last = Cell::new((0, 0));
        compress(&[t.join("src/one.txt"), t.join("src/folder")], &z, &|d, tot| last.set((d, tot))).unwrap();
        assert_eq!(last.get(), (300_002, 300_002));
        assert_eq!(names(&list(&z, "").unwrap()), ["folder/", "one.txt"]);
        assert_eq!(names(&list(&z, "folder").unwrap()), ["hollow/", "inner/"]);
        assert_eq!(names(&list(&z, "folder/inner").unwrap()), ["two.txt"]);
        let out = t.join("out");
        extract_all(&z, &out).unwrap();
        assert_eq!(fs::read_to_string(out.join("folder/inner/two.txt")).unwrap(), "22");
        assert_eq!(fs::read(out.join("one.txt")).unwrap().len(), 300_000);
        // an existing target is an error and is not removed
        assert!(compress(&[t.join("src/one.txt")], &z, &|_, _| {}).is_err());
        assert!(z.exists());
        // a missing source fails and leaves nothing behind
        let z2 = t.join("none.zip");
        assert!(compress(&[t.join("src/one.txt"), t.join("src/folder/inner/two.txt").with_extension("x")], &z2, &|_, _| {}).is_ok());
        let z3 = t.join("lock.zip");
        assert!(compress(&[t.join("src")], &z3, &|_, _| {}).is_ok());
    }

    #[test]
    fn add_and_delete() {
        let t = Tmp::new("adddel");
        let z = t.join("s.zip");
        sample(&z);
        list(&z, "").unwrap(); // fills the cache; add and delete must drop it
        fs::create_dir_all(t.join("new/sub")).unwrap();
        fs::write(t.join("new/n.txt"), "N").unwrap();
        fs::write(t.join("new/sub/m.txt"), "M").unwrap();
        fs::write(t.join("a.txt"), "other a").unwrap();
        add(&z, &[t.join("new"), t.join("a.txt")], "docs").unwrap();
        assert_eq!(names(&list(&z, "docs").unwrap()), ["b.txt", "d.txt", "deep/", "new/", "a.txt"].iter().map(|x| x.to_string()).collect::<Vec<_>>().tap_sort());
        add(&z, &[t.join("a.txt")], "docs").unwrap(); // already there: left as it was
        let out = t.join("out");
        extract(&z, &s(&["a.txt", "new"]), "docs", &out).unwrap();
        assert_eq!(fs::read_to_string(out.join("a.txt")).unwrap(), "other a");
        assert_eq!(fs::read_to_string(out.join("new/sub/m.txt")).unwrap(), "M");
        add(&z, &[t.join("a.txt")], "").unwrap(); // top-level a.txt exists: skipped
        extract(&z, &s(&["a.txt"]), "", &t.join("top")).unwrap();
        assert_eq!(fs::read_to_string(t.join("top/a.txt")).unwrap(), "AAA");

        delete(&z, &s(&["deep", "b.txt"]), "docs").unwrap();
        assert_eq!(names(&list(&z, "docs").unwrap()), ["a.txt", "d.txt", "new/"]);
        delete(&z, &s(&["a.txt", "empty"]), "").unwrap();
        assert_eq!(names(&list(&z, "").unwrap()).join("").to_lowercase(), "docs/"); // Docs and docs are one folder
        assert!(!t.join("s.zip.tmp").exists());
        extract(&z, &s(&["docs"]), "", &t.join("rest")).unwrap();
        assert_eq!(fs::read_to_string(t.join("rest/docs/new/n.txt")).unwrap(), "N");
    }

    #[test]
    fn move_in_takes_the_originals_away() {
        let t = Tmp::new("movein");
        let z = t.join("s.zip");
        sample(&z);
        fs::create_dir_all(t.join("new/sub/hollow")).unwrap();
        fs::create_dir_all(t.join("other")).unwrap();
        fs::write(t.join("new/sub/m.txt"), "M").unwrap();
        fs::write(t.join("a.txt"), "other a").unwrap();
        fs::write(t.join("other/x.txt"), "X").unwrap();
        // a.txt is in the archive already: it stays, the folder goes with all that was in it
        assert_eq!(move_in(&z, &[t.join("new"), t.join("a.txt")], "").unwrap(), (1, 1, 0));
        assert!(!t.join("new").exists());
        assert_eq!(fs::read_to_string(t.join("a.txt")).unwrap(), "other a");
        extract(&z, &s(&["new"]), "", &t.join("out")).unwrap();
        assert_eq!(fs::read_to_string(t.join("out/new/sub/m.txt")).unwrap(), "M");
        assert!(t.join("out/new/sub/hollow").is_dir());
        // a file held open by another program can't be deleted: said, not lost
        use std::os::windows::fs::OpenOptionsExt;
        let held = OpenOptions::new().read(true).share_mode(1).open(t.join("other/x.txt")).unwrap();
        assert_eq!(move_in(&z, &[t.join("other")], "docs").unwrap(), (1, 0, 1));
        drop(held);
        assert!(t.join("other/x.txt").exists());
        // not a ZIP: nothing is deleted
        fs::write(t.join("bad.zip"), "not a zip").unwrap();
        assert!(move_in(&t.join("bad.zip"), &[t.join("other")], "").is_err());
        assert!(t.join("other/x.txt").exists());
    }

    trait TapSort { fn tap_sort(self) -> Self; }
    impl TapSort for Vec<String> { fn tap_sort(mut self) -> Self { self.sort(); self } }

    fn check_tar(path: &Path) {
        assert_eq!(names(&list(path, "").unwrap()), ["a.txt", "docs/"]); // "./" and implied folders
        assert_eq!(names(&list(path, "docs").unwrap()), ["b.txt", "deep/"]);
        let it = list(path, "docs/deep").unwrap();
        assert_eq!((it[0].name.as_str(), it[0].size, it[0].modified.is_some()), ("c.txt", 1, true));
        let out = path.with_extension("out");
        extract(path, &s(&["a.txt", "docs"]), "", &out).unwrap();
        assert_eq!(fs::read_to_string(out.join("a.txt")).unwrap(), "AAA");
        assert_eq!(fs::read_to_string(out.join("docs/deep/c.txt")).unwrap(), "C");
        fs::write(out.join("a.txt"), "mine").unwrap();
        extract(path, &s(&["a.txt"]), "", &out).unwrap();
        assert_eq!(fs::read_to_string(out.join("a.txt")).unwrap(), "mine");
        assert!(extract_all(path, &out).is_err());
    }

    #[test]
    fn tar_and_targz() {
        let t = Tmp::new("tar");
        let raw = tar_bytes(&[("./a.txt", "AAA"), ("./docs/b.txt", "BB"), ("docs/deep/c.txt", "C")]);
        let plain = t.join("x.tar");
        fs::write(&plain, &raw).unwrap();
        check_tar(&plain);
        for name in ["x.tar.gz", "y.tgz"] {
            let p = t.join(name);
            let mut gz = flate2::write::GzEncoder::new(File::create(&p).unwrap(), flate2::Compression::default());
            gz.write_all(&raw).unwrap();
            gz.finish().unwrap();
            check_tar(&p);
        }
    }
}
