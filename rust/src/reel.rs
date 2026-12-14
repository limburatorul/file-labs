//! What Reel (sister app) knows about a video: data\reel.files.json under %APPDATA%\ProtagonistLabs (Sisters.cs of the
//! WPF app). {schema: 1, files: [{path, title, year?, poster?, watched, lastWatched?, series?, season?, episode?}]},
//! at most 16 MB and 20,000 files; every field checked, as it is another program's word.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

pub struct ReelFile { pub title: String, pub year: Option<i64>, pub poster: Option<PathBuf>, pub watched: bool, pub last: Option<String>,
    pub series: Option<String>, pub season: Option<i64>, pub episode: Option<i64> }

// ---- a small JSON reader: enough for Reel's list, depth limited ----
pub(crate) enum J { Null, Bool(bool), Num(f64), Str(String), Arr(Vec<J>), Obj(Vec<(String, J)>) }

pub(crate) struct Parser<'a> { pub b: &'a [u8], pub i: usize }
impl Parser<'_> {
    fn ws(&mut self) { while self.b.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) { self.i += 1; } }
    fn eat(&mut self, c: u8) -> Option<()> { self.ws(); (self.b.get(self.i) == Some(&c)).then(|| self.i += 1) }
    pub fn value(&mut self, depth: u32) -> Option<J> {
        if depth > 8 { return None; }
        self.ws();
        match *self.b.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut o = Vec::new();
                if self.eat(b'}').is_some() { return Some(J::Obj(o)); }
                loop {
                    self.ws();
                    let J::Str(k) = self.string()? else { return None };
                    self.eat(b':')?;
                    o.push((k, self.value(depth + 1)?));
                    if self.eat(b',').is_none() { self.eat(b'}')?; return Some(J::Obj(o)); }
                }
            }
            b'[' => {
                self.i += 1;
                let mut a = Vec::new();
                if self.eat(b']').is_some() { return Some(J::Arr(a)); }
                loop {
                    a.push(self.value(depth + 1)?);
                    if self.eat(b',').is_none() { self.eat(b']')?; return Some(J::Arr(a)); }
                }
            }
            b'"' => self.string(),
            b't' if self.b[self.i..].starts_with(b"true") => { self.i += 4; Some(J::Bool(true)) }
            b'f' if self.b[self.i..].starts_with(b"false") => { self.i += 5; Some(J::Bool(false)) }
            b'n' if self.b[self.i..].starts_with(b"null") => { self.i += 4; Some(J::Null) }
            _ => {
                let start = self.i;
                while self.b.get(self.i).is_some_and(|c| b"+-.eE0123456789".contains(c)) { self.i += 1; }
                std::str::from_utf8(&self.b[start..self.i]).ok()?.parse().ok().map(J::Num)
            }
        }
    }
    fn string(&mut self) -> Option<J> {
        if self.b.get(self.i) != Some(&b'"') { return None; }
        self.i += 1;
        let mut out: Vec<u16> = Vec::new();
        let mut raw = Vec::new();
        let flush = |raw: &mut Vec<u8>, out: &mut Vec<u16>| -> Option<()> { out.extend(std::str::from_utf8(raw).ok()?.encode_utf16()); raw.clear(); Some(()) };
        loop {
            match *self.b.get(self.i)? {
                b'"' => { self.i += 1; flush(&mut raw, &mut out)?; return String::from_utf16(&out).ok().map(J::Str); }
                b'\\' => {
                    flush(&mut raw, &mut out)?;
                    let e = *self.b.get(self.i + 1)?;
                    self.i += 2;
                    match e {
                        b'u' => { out.push(u16::from_str_radix(std::str::from_utf8(self.b.get(self.i..self.i + 4)?).ok()?, 16).ok()?); self.i += 4; }
                        b'n' => out.push(10), b't' => out.push(9), b'r' => out.push(13), b'b' => out.push(8), b'f' => out.push(12),
                        c => out.push(c as u16),
                    }
                }
                c => { raw.push(c); self.i += 1; }
            }
        }
    }
}

pub(crate) fn get<'a>(o: &'a [(String, J)], k: &str) -> Option<&'a J> { o.iter().find(|p| p.0 == k).map(|p| &p.1) }
fn text(o: &[(String, J)], k: &str, max: usize) -> Option<String> {
    match get(o, k)? { J::Str(s) if !s.is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control) => Some(s.clone()), _ => None }
}
fn number(o: &[(String, J)], k: &str, min: i64, max: i64) -> Option<i64> {
    match get(o, k)? { J::Num(n) if n.fract() == 0.0 && (min as f64..=max as f64).contains(n) => Some(*n as i64), _ => None }
}

/// A path on a local drive, judged from the string first: no \\server\share, no device path, no network drive
/// (touching \\host\x would offer the user's NTLM hash to that host).
pub fn local(p: &str) -> bool {
    let b = p.as_bytes();
    (3..=1024).contains(&p.len()) && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' && !shell::is_remote(Path::new(&p[..3]))
}

fn parse(json: &[u8], posters: &[PathBuf]) -> Option<HashMap<String, ReelFile>> {
    let J::Obj(root) = Parser { b: json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json), i: 0 }.value(0)? else { return None };
    if number(&root, "schema", 1, 1).is_none() { return None; }
    let Some(J::Arr(files)) = get(&root, "files") else { return None };
    let mut map = HashMap::new();
    for f in files.iter().take(20_000) {
        let J::Obj(f) = f else { continue };
        let (Some(path), Some(title), Some(J::Bool(watched))) = (text(f, "path", 1024), text(f, "title", 300), get(f, "watched")) else { continue };
        if !Path::new(&path).is_absolute() { continue; }
        let poster = text(f, "poster", 1024).filter(|p| local(p) && !p.contains("..")).map(PathBuf::from)
            .filter(|p| posters.iter().any(|d| p.to_string_lossy().to_lowercase().starts_with(&d.to_string_lossy().to_lowercase())))
            .filter(|p| p.extension().is_some_and(|e| ["jpg", "jpeg", "png", "webp"].contains(&e.to_string_lossy().to_lowercase().as_str())));
        map.entry(path.to_lowercase()).or_insert(ReelFile { title, year: number(f, "year", 1870, 2100), poster, watched: *watched,
            last: text(f, "lastWatched", 40), series: text(f, "series", 300), season: number(f, "season", 0, 999), episode: number(f, "episode", 0, 999) });
    }
    Some(map)
}

/// %APPDATA%\ProtagonistLabs, or the test profile's when FLR_PROFILE is set (WPF's Settings.Profile).
pub fn root() -> PathBuf {
    match std::env::var("FLR_PROFILE") { Ok(p) if !p.is_empty() => PathBuf::from(p), _ => PathBuf::from(std::env::var("APPDATA").unwrap_or_default()) }.join("ProtagonistLabs")
}

type Cache = Option<(SystemTime, u64, Option<Arc<HashMap<String, ReelFile>>>)>;
static CACHE: Mutex<Cache> = Mutex::new(None);

/// What Reel knows about this video, or None: Reel not installed, its list missing or not one, or the video not in it.
/// The list is read again only when its time or size changed (a broken one is remembered too).
pub fn lookup(video: &str) -> Option<Arc<HashMap<String, ReelFile>>> {
    if !crate::ops::sister_installed("reel") { return None; }
    let file = root().join("data").join("reel.files.json");
    let meta = std::fs::metadata(&file).ok()?;
    if meta.len() > 16 << 20 { return None; }
    let stamp = (meta.modified().ok()?, meta.len());
    let mut c = CACHE.lock().ok()?;
    if let Some((t, n, map)) = c.as_ref() { if (*t, *n) == stamp { return map.clone().filter(|m| m.contains_key(&video.to_lowercase())); } }
    // Reel keeps every poster in its own folder (ecosystem v3), or Electron's %APPDATA%\reel before it
    let appdata = root().parent().map(Path::to_path_buf).unwrap_or_default();
    let posters = [appdata.join("ProtagonistLabs").join("Reel").join("posters").join(""), appdata.join("reel").join("posters").join("")];
    let map = std::fs::read(&file).ok().and_then(|b| parse(&b, &posters)).map(Arc::new);
    *c = Some((stamp.0, stamp.1, map.clone()));
    map.filter(|m| m.contains_key(&video.to_lowercase()))
}

/// "Title (2019)" or "Series — S02E04 Episode title", and "watched 12 Oct" / "not watched".
pub fn line(f: &ReelFile) -> (String, String) {
    let name = match &f.series {
        None => format!("{}{}", f.title, f.year.map(|y| format!(" ({y})")).unwrap_or_default()),
        Some(s) => format!("{s} \u{2014} {}", match (f.season, f.episode) {
            (Some(a), Some(b)) => format!("S{a:02}E{b:02}{}", if &f.title != s { format!(" {}", f.title) } else { String::new() }),
            _ => f.title.clone(),
        }),
    };
    let when = f.last.as_deref().and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok().map(|t| t.with_timezone(&chrono::Local))
        .or_else(|| chrono::NaiveDateTime::parse_from_str(d, "%Y-%m-%dT%H:%M:%S%.f").ok().map(|t| t.and_utc().with_timezone(&chrono::Local))));
    let state = if !f.watched { "not watched".into() } else {
        match when {
            Some(t) if t.format("%Y").to_string() == chrono::Local::now().format("%Y").to_string() => format!("watched {}", t.format("%-d %b")),
            Some(t) => format!("watched {}", t.format("%-d %b %Y")),
            None => "watched".into(),
        }
    };
    (name, state)
}

// ---- Shelf's games (1.0's Sisters.ShelfLibraryIn): the cover a game has in Shelf, shown in place of the icon of its
// install folder and of its exe (or ROM). Shelf\Library\library.json, [{exePath, installDir, coverPath, source}];
// a cover counts only from Shelf's own covers folder, and a folder two games share has none.
struct Covers { by_exe: HashMap<String, PathBuf>, by_dir: HashMap<String, PathBuf> }

fn shelf_parse(json: &[u8], covers: &Path) -> Covers {
    let mut c = Covers { by_exe: HashMap::new(), by_dir: HashMap::new() };
    let Some(J::Arr(games)) = (Parser { b: json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json), i: 0 }.value(0)) else { return c };
    let root = covers.to_string_lossy().to_lowercase();
    let mut dirs: HashMap<String, u32> = HashMap::new();
    for g in &games {
        let J::Obj(g) = g else { continue };
        let cover = text(g, "coverPath", 1024).filter(|p| local(p) && !p.contains("..") && p.to_lowercase().starts_with(&root))
            .filter(|p| ["jpg", "jpeg", "png", "webp"].iter().any(|e| p.to_lowercase().ends_with(&format!(".{e}")))).map(PathBuf::from);
        if let Some(exe) = text(g, "exePath", 1024).filter(|p| Path::new(p).is_absolute()) {
            if let Some(cv) = &cover { c.by_exe.entry(exe.to_lowercase()).or_insert(cv.clone()); }
        }
        // an emulated game's folder is the console's, with all its ROMs in it
        if text(g, "source", 40).as_deref() == Some("emulation") { continue; }
        if let Some(dir) = text(g, "installDir", 1024).filter(|p| Path::new(p).is_absolute()) {
            let k = dir.trim_end_matches('\\').to_lowercase();
            *dirs.entry(k.clone()).or_default() += 1;
            if let Some(cv) = cover { c.by_dir.entry(k).or_insert(cv); }
        }
    }
    c.by_dir.retain(|k, _| dirs.get(k) == Some(&1));
    c
}

static SHELF: Mutex<Option<(SystemTime, u64, Arc<Covers>)>> = Mutex::new(None);

/// The cover Shelf has for the game at this folder (its install folder) or file (its exe or ROM), or None. The
/// library is read again only when its time or size changed.
pub fn shelf_cover(path: &str, dir: bool) -> Option<PathBuf> {
    if !crate::ops::sister_installed("shelf") { return None; }
    let shelf = root().join("Shelf");
    let file = shelf.join("Library").join("library.json");
    let meta = std::fs::metadata(&file).ok()?;
    if meta.len() > 64 << 20 { return None; }
    let stamp = (meta.modified().ok()?, meta.len());
    let covers = {
        let mut c = SHELF.lock().ok()?;
        match c.as_ref() {
            Some((t, n, m)) if (*t, *n) == stamp => m.clone(),
            _ => {
                let m = Arc::new(std::fs::read(&file).map(|b| shelf_parse(&b, &shelf.join("Game Data").join("covers").join(""))).unwrap_or(Covers { by_exe: HashMap::new(), by_dir: HashMap::new() }));
                *c = Some((stamp.0, stamp.1, m.clone()));
                m
            }
        }
    };
    (if dir { &covers.by_dir } else { &covers.by_exe }).get(&path.trim_end_matches('\\').to_lowercase()).cloned()
}

/// A cover as a square picture of `size`, whole and centred (a box is taller than wide).
pub fn cover_image(path: &Path, size: u32) -> Option<shell::Image> {
    if std::fs::metadata(path).ok()?.len() >= 10 << 20 { return None; }
    let img = image::open(path).ok()?.thumbnail(size, size).to_rgba8();
    let mut sq = image::RgbaImage::new(size, size);
    image::imageops::overlay(&mut sq, &img, ((size - img.width()) / 2) as i64, ((size - img.height()) / 2) as i64);
    Some(shell::Image { width: size, height: size, rgba: sq.into_raw() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelf_covers_by_folder_and_exe() {
        let json = br#"[
            {"exePath":"D:\\G\\a\\a.exe","installDir":"D:\\G\\a\\","coverPath":"C:\\S\\covers\\a.jpg","source":"steam"},
            {"exePath":"D:\\G\\b\\b.exe","installDir":"D:\\G\\b","coverPath":"C:\\elsewhere\\b.jpg"},
            {"exePath":"D:\\G\\s\\one.exe","installDir":"D:\\G\\s","coverPath":"C:\\S\\covers\\s1.png"},
            {"exePath":"D:\\G\\s\\two.exe","installDir":"D:\\G\\s","coverPath":"C:\\S\\covers\\s2.png"},
            {"exePath":"E:\\roms\\x.iso","installDir":"E:\\roms","coverPath":"C:\\S\\covers\\x-box.png","source":"emulation"}]"#;
        let c = shelf_parse(json, Path::new(r"C:\S\covers\"));
        assert_eq!(c.by_dir.get(r"d:\g\a"), Some(&PathBuf::from(r"C:\S\covers\a.jpg")));
        assert!(!c.by_dir.contains_key(r"d:\g\b")); // a cover outside Shelf's folder doesn't count
        assert!(!c.by_dir.contains_key(r"d:\g\s")); // two games in one folder: neither's cover
        assert_eq!(c.by_exe.get(r"d:\g\s\two.exe"), Some(&PathBuf::from(r"C:\S\covers\s2.png")));
        assert!(!c.by_dir.contains_key(r"e:\roms")); // the console's folder
        assert!(c.by_exe.contains_key(r"e:\roms\x.iso"));
    }
    #[test]
    fn reels_list_is_read_with_every_field_checked() {
        let posters = [PathBuf::from(r"C:\P\")];
        let json = br#"{"schema":1,"files":[
            {"path":"C:\\v\\a.mp4","title":"Heat","year":1995,"poster":"C:\\P\\a.jpg","watched":true,"lastWatched":"2019-03-04T10:00:00Z"},
            {"path":"C:\\v\\b.mkv","title":"Pilot","series":"Show","season":2,"episode":4,"poster":"C:\\elsewhere\\b.jpg","watched":false},
            {"path":"relative.mp4","title":"x","watched":true},
            {"path":"C:\\v\\c.mp4","title":"no watched field"}]}"#;
        let m = parse(json, &posters).unwrap();
        assert_eq!(m.len(), 2);
        let a = &m[r"c:\v\a.mp4"];
        assert_eq!(a.poster.as_deref(), Some(Path::new(r"C:\P\a.jpg")));
        assert_eq!(line(a), ("Heat (1995)".into(), "watched 4 Mar 2019".into()));
        let b = &m[r"c:\v\b.mkv"];
        assert!(b.poster.is_none()); // not in Reel's folder
        assert_eq!(line(b), ("Show \u{2014} S02E04 Pilot".into(), "not watched".into()));
        assert!(parse(br#"{"schema":2,"files":[]}"#, &posters).is_none());
        assert!(parse(b"[[[[[[[[[[[[]]]]]]]]]]]]", &posters).is_none());
    }
}
