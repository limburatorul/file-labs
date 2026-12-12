//! The filter/search box terms: words of the name (with * and ?), size:, within:, after:, before:,
//! re:, content:. Port of File Labs' SearchQuery. Sizes count in 1000s.
use chrono::{DateTime, Local, Months, NaiveDate, NaiveDateTime, TimeDelta};
use regex::{Regex, RegexBuilder};
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;
use std::time::SystemTime;

pub struct Query {
    name: Vec<char>, // lowercased words of the name
    wildcard: bool,
    pattern: Option<Regex>,
    content: Option<String>, // lowercased
    min_size: i64,
    max_size: i64,
    after: Option<NaiveDateTime>,
    before: Option<NaiveDateTime>,
    /// A term that couldn't be read; the search doesn't run.
    pub error: Option<String>,
}

static TERM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(\w+:)?("[^"]*"|\S+)"#).unwrap());
static BYTES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^([0-9]+(?:[.,][0-9]+)?)\s*(b|kb|k|mb|m|gb|g|tb|t)?$").unwrap());

impl Query {
    pub fn parse(text: &str, now: DateTime<Local>) -> Query {
        let now = now.naive_local();
        let mut q = Query {
            name: Vec::new(), wildcard: false, pattern: None, content: None,
            min_size: -1, max_size: i64::MAX, after: None, before: None, error: None,
        };
        let mut words: Vec<&str> = Vec::new();
        for m in TERM.captures_iter(text) {
            let whole = m.get(0).unwrap().as_str();
            let key = m.get(1).map_or(String::new(), |k| k.as_str().to_lowercase());
            let val = m.get(2).unwrap().as_str().trim_matches('"');
            let read = match key.trim_end_matches(':') {
                "size" => read_sizes(val, &mut q),
                "within" => ago(val, now).map(|d| q.after = Some(d)).is_some(),
                "after" => parse_date(val).map(|d| q.after = Some(d)).is_some(),
                "before" => parse_date(val).map(|d| q.before = Some(d)).is_some(),
                "content" => !val.is_empty() && { q.content = Some(val.to_lowercase()); true },
                "re" => {
                    match RegexBuilder::new(val).case_insensitive(true).build() {
                        Ok(r) => q.pattern = Some(r),
                        Err(_) => q.error = Some(format!("\"{val}\" isn't a valid regular expression")),
                    }
                    true
                }
                _ => { words.push(whole.trim_matches('"')); true }
            };
            if !read { q.error = Some(format!("Can't read \"{whole}\"")); }
        }
        let name = words.join(" ");
        q.wildcard = name.contains(['*', '?']);
        q.name = name.to_lowercase().chars().collect();
        q
    }

    /// Nothing typed: everything matches.
    /// The size limits asked for: at least, at most (-1 and i64::MAX when there is none).
    pub fn size_range(&self) -> (i64, i64) { (self.min_size, self.max_size) }

    pub fn is_empty(&self) -> bool {
        self.name.is_empty() && self.pattern.is_none() && self.content.is_none() && self.min_size < 0
            && self.max_size == i64::MAX && self.after.is_none() && self.before.is_none()
    }

    /// A folder's size isn't known while searching, and it has no text.
    fn files_only(&self) -> bool {
        self.content.is_some() || self.min_size >= 0 || self.max_size != i64::MAX
    }

    /// Everything but the contents: what the live filter can check without reading a file.
    pub fn matches_meta(&self, name: &str, is_dir: bool, size: u64, modified: SystemTime) -> bool {
        if !self.name.is_empty() {
            let lower: Vec<char> = name.to_lowercase().chars().collect();
            let ok = if self.wildcard { glob(&self.name, &lower) } else { contains(&lower, &self.name) };
            if !ok { return false; }
        }
        if self.pattern.as_ref().is_some_and(|p| !p.is_match(name)) { return false; }
        if is_dir && self.files_only() { return false; }
        let size = i64::try_from(size).unwrap_or(i64::MAX);
        if !is_dir && (size < self.min_size || size > self.max_size) { return false; }
        let local = DateTime::<Local>::from(modified).naive_local();
        self.after.is_none_or(|a| local >= a) && self.before.is_none_or(|b| local < b)
    }

    pub fn has_content(&self) -> bool { self.content.is_some() }

    /// Files up to 64 MB, read as text (UTF-8, or UTF-16 when a BOM says so); binary files (a NUL in the
    /// first piece, git's test) and files kept only in the cloud are skipped. True without a content: term.
    pub fn matches_content(&self, path: &Path) -> bool {
        let Some(needle) = &self.content else { return true };
        let Ok(meta) = std::fs::metadata(path) else { return false };
        if meta.len() > 64_000_000 || in_cloud(&meta) { return false; }
        search_file(path, needle).unwrap_or(false)
    }
}

#[cfg(windows)]
fn in_cloud(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & (0x1000 | 0x40000 | 0x400000) != 0 // OFFLINE, RECALL_ON_OPEN, RECALL_ON_DATA_ACCESS
}
#[cfg(not(windows))]
fn in_cloud(_: &std::fs::Metadata) -> bool { false }

fn search_file(path: &Path, needle: &str) -> std::io::Result<bool> {
    let mut f = std::fs::File::open(path)?;
    let mut head = vec![0u8; 64 * 1024];
    let n = fill(&mut f, &mut head)?;
    head.truncate(n);
    if head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]) {
        // UTF-16 is rare: read it whole (the file is at most 64 MB)
        let le = head[0] == 0xFF;
        f.read_to_end(&mut head)?;
        let units: Vec<u16> = head[2..].chunks_exact(2)
            .map(|b| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) }).collect();
        return Ok(String::from_utf16_lossy(&units).to_lowercase().contains(needle));
    }
    if head.contains(&0) { return Ok(false); }
    // pieces, keeping a tail so a match across two pieces is found; a match near the start ends the read
    let keep = needle.len() * 4;
    let mut piece = head;
    loop {
        if String::from_utf8_lossy(&piece).to_lowercase().contains(needle) { return Ok(true); }
        let tail = piece.len().saturating_sub(keep);
        let mut next = piece.split_off(tail);
        let at = next.len();
        next.resize(at + 64 * 1024, 0);
        let got = fill(&mut f, &mut next[at..])?;
        if got == 0 { return Ok(false); }
        next.truncate(at + got);
        piece = next;
    }
}

fn fill(f: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        let r = f.read(&mut buf[n..])?;
        if r == 0 { break; }
        n += r;
    }
    Ok(n)
}

fn contains(hay: &[char], needle: &[char]) -> bool {
    needle.is_empty() || hay.windows(needle.len()).any(|w| w == needle)
}

/// * any run, ? one character; the whole name must match.
fn glob(p: &[char], s: &[char]) -> bool {
    let (mut pi, mut si) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while si < s.len() {
        if pi < p.len() && p[pi] != '*' && (p[pi] == '?' || p[pi] == s[si]) { pi += 1; si += 1; }
        else if pi < p.len() && p[pi] == '*' { star = Some((pi, si)); pi += 1; }
        else if let Some((sp, ss)) = star { pi = sp + 1; si = ss + 1; star = Some((sp, ss + 1)); }
        else { return false; }
    }
    while pi < p.len() && p[pi] == '*' { pi += 1; }
    pi == p.len()
}

fn read_sizes(v: &str, q: &mut Query) -> bool {
    let parts: Vec<&str> = v.split('-').collect();
    if let [lo, hi] = parts[..] {
        if let (Some(l), Some(h)) = (bytes(lo), bytes(hi)) { q.min_size = l; q.max_size = h; return true; }
    }
    if let Some(n) = v.strip_prefix(">=").and_then(bytes) { q.min_size = n; return true; }
    if let Some(n) = v.strip_prefix("<=").and_then(bytes) { q.max_size = n; return true; }
    if let Some(n) = v.strip_prefix('>').and_then(bytes) { q.min_size = n + 1; return true; }
    if let Some(n) = v.strip_prefix('<').and_then(bytes) { q.max_size = n - 1; return true; }
    if let Some(n) = bytes(v) { q.min_size = n; return true; } // size:1GB = at least 1 GB
    false
}

pub fn bytes(v: &str) -> Option<i64> {
    let m = BYTES.captures(v.trim())?;
    let n: f64 = m[1].replace(',', ".").parse().ok()?;
    let unit = match m.get(2).map_or(String::new(), |u| u.as_str().to_lowercase()).as_str() {
        "kb" | "k" => 1e3, "mb" | "m" => 1e6, "gb" | "g" => 1e9, "tb" | "t" => 1e12, _ => 1.0,
    };
    Some((n * unit) as i64)
}

fn ago(v: &str, now: NaiveDateTime) -> Option<NaiveDateTime> {
    if v.eq_ignore_ascii_case("today") { return now.date().and_hms_opt(0, 0, 0); }
    if !v.is_ascii() { return None; }
    let unit = v.chars().last()?.to_ascii_lowercase();
    let digits = &v[..v.len() - 1];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) { return None; }
    let n: u32 = digits.parse().ok()?;
    match unit {
        'd' => now.checked_sub_signed(TimeDelta::try_days(n.into())?),
        'w' => now.checked_sub_signed(TimeDelta::try_days(i64::from(n) * 7)?),
        'm' => now.checked_sub_months(Months::new(n)),
        'y' => now.checked_sub_months(Months::new(n.checked_mul(12)?)),
        _ => None,
    }
}

fn parse_date(v: &str) -> Option<NaiveDateTime> {
    for f in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M:%S", "%Y/%m/%d %H:%M:%S"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(v, f) { return Some(d); }
    }
    for f in ["%Y-%m-%d", "%Y/%m/%d", "%d.%m.%Y", "%m/%d/%Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(v, f) { return d.and_hms_opt(0, 0, 0); }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn now() -> DateTime<Local> { Local.with_ymd_and_hms(2026, 10, 22, 15, 30, 0).unwrap() }
    fn at(y: i32, m: u32, d: u32) -> SystemTime { Local.with_ymd_and_hms(y, m, d, 12, 0, 0).unwrap().into() }
    fn q(s: &str) -> Query { Query::parse(s, now()) }
    fn file(q: &Query, name: &str, size: u64) -> bool { q.matches_meta(name, false, size, at(2026, 10, 20)) }

    #[test]
    fn empty() {
        assert!(q("").is_empty() && q("   ").is_empty());
        assert!(!q("a").is_empty() && !q("size:1k").is_empty());
        assert!(file(&q(""), "anything", 5));
    }

    #[test]
    fn words_and_wildcards() {
        assert!(file(&q("report"), "Annual REPORT.docx", 1));
        assert!(!file(&q("report"), "notes.txt", 1));
        assert!(file(&q("a b"), "xx a b.txt", 1)); // words join with a space
        assert!(file(&q("*.txt"), "NOTES.TXT", 1));
        assert!(!file(&q("*.txt"), "notes.txt.bak", 1));
        assert!(file(&q("img_??.png"), "IMG_01.png", 1));
        assert!(!file(&q("img_??.png"), "IMG_1.png", 1));
        assert!(file(&q("\"my file*\""), "my file 2.txt", 1));
    }

    #[test]
    fn sizes() {
        assert_eq!(bytes("10MB"), Some(10_000_000));
        assert_eq!(bytes("1,5k"), Some(1500));
        assert_eq!(bytes("x"), None);
        let big = q("size:>10MB");
        assert!(file(&big, "a", 10_000_001) && !file(&big, "a", 10_000_000));
        let small = q("size:<1KB");
        assert!(file(&small, "a", 999) && !file(&small, "a", 1000));
        assert!(file(&q("size:>=10MB"), "a", 10_000_000));
        assert!(file(&q("size:<=1GB"), "a", 1_000_000_000) && !file(&q("size:<=1GB"), "a", 1_000_000_001));
        let range = q("size:10MB-1GB");
        assert!(file(&range, "a", 10_000_000) && file(&range, "a", 1_000_000_000) && !file(&range, "a", 9_999_999));
        assert!(file(&q("size:1GB"), "a", 2_000_000_000) && !file(&q("size:1GB"), "a", 5));
        assert!(!q("size:>1MB").matches_meta("dir", true, 0, at(2026, 1, 1))); // folders drop out
        assert!(q("a").matches_meta("a", true, 0, at(2026, 1, 1)));
    }

    #[test]
    fn dates() {
        let m = |s: &str, y, mo, d| q(s).matches_meta("f", false, 1, at(y, mo, d));
        assert!(m("within:today", 2026, 10, 22) && !m("within:today", 2026, 10, 21));
        assert!(m("within:7d", 2026, 10, 16) && !m("within:7d", 2026, 10, 14));
        assert!(m("within:2w", 2026, 10, 9) && !m("within:2w", 2026, 10, 7));
        assert!(m("within:1M", 2026, 9, 25) && !m("within:1m", 2026, 9, 20));
        assert!(m("within:1y", 2025, 11, 1) && !m("within:1y", 2025, 10, 1));
        assert!(m("after:2026-10-01", 2026, 10, 1) && !m("after:2026-10-01", 2026, 9, 30));
        assert!(m("before:2026-01-01", 2025, 12, 31) && !m("before:2026-01-01", 2026, 1, 1));
        assert!(m("after:2026-01-01 before:2026-02-01", 2026, 1, 15));
    }

    #[test]
    fn regex_term() {
        let r = q(r#"re:"^IMG_\d+""#);
        assert!(r.error.is_none());
        assert!(file(&r, "img_001.jpg", 1) && !file(&r, "my_img_001.jpg", 1));
        assert!(file(&q(r"re:\.rs$ main"), "main.rs", 1));
        assert!(!file(&q(r"re:\.rs$ main"), "lib.rs", 1));
    }

    #[test]
    fn errors() {
        assert_eq!(q("size:big").error.as_deref(), Some("Can't read \"size:big\""));
        assert_eq!(q("within:soon").error.as_deref(), Some("Can't read \"within:soon\""));
        assert_eq!(q("after:yesterday").error.as_deref(), Some("Can't read \"after:yesterday\""));
        assert_eq!(q("before:x").error.as_deref(), Some("Can't read \"before:x\""));
        assert_eq!(q("content:\"\"").error.as_deref(), Some("Can't read \"content:\"\"\""));
        assert_eq!(q("re:(").error.as_deref(), Some("\"(\" isn't a valid regular expression"));
        assert!(q("other:thing").error.is_none()); // an unknown key is just a word
        assert!(file(&q("other:thing"), "other:thing", 1));
    }

    #[test]
    fn content() {
        let dir = std::env::temp_dir().join(format!("filelabs-rs-find-{}-content", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let w = |n: &str, b: &[u8]| { let p = dir.join(n); std::fs::write(&p, b).unwrap(); p };
        let text = w("t.txt", b"hello Some Text here");
        let bin = w("b.bin", b"some text\0\0binary");
        let mut u16 = vec![0xFF, 0xFE];
        u16.extend("Some Text".encode_utf16().flat_map(|c| c.to_le_bytes()));
        let wide = w("u.txt", &u16);
        let mut far = vec![b'x'; 200_000];
        far.extend(b"needle in the end");
        let big = w("far.txt", &far);
        let mut split = vec![b'y'; 65_536 - 3];
        split.extend(b"needle");
        let straddle = w("split.txt", &split);

        let c = q("content:\"some text\"");
        assert!(c.has_content() && !q("a").has_content());
        assert!(c.matches_content(&text) && c.matches_content(&wide));
        assert!(!c.matches_content(&bin));
        assert!(!c.matches_content(&dir.join("missing")));
        assert!(q("content:needle").matches_content(&big) && q("content:needle").matches_content(&straddle));
        assert!(!q("content:absent").matches_content(&big));
        assert!(q("a").matches_content(&bin)); // no content: term
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
