//! Updates: GitHub's latest release, checked at start and every hour. An installed copy downloads the new installer by
//! itself, checks its size and SHA-256 against what GitHub publishes, and then says it is ready; a copy without the
//! installer (built from source) asks first, as before. The installer is checked again right before it runs: it waits
//! for this copy to close, installs and starts File Labs again.

use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const LATEST: &str = "https://api.github.com/repos/limburatorul/file-labs/releases/latest";

#[derive(Clone, Debug, PartialEq)]
pub struct Release { pub version: String, pub url: String, pub size: u64, pub sha256: Option<String>, pub notes: String }

/// Windows' own curl (System32, never one found on the PATH); its output, or what it said went wrong.
fn curl(args: &[&str]) -> Result<Vec<u8>, String> {
    let exe = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).join("System32").join("curl.exe");
    let out = std::process::Command::new(exe).args(["-sSfL", "--max-time", "900", "-A", "FileLabs"]).args(args)
        .creation_flags(0x0800_0000).output().map_err(|e| e.to_string())?; // no console window
    if out.status.success() { Ok(out.stdout) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

/// The value of `key` in `json`, searched from `from`: a string's text, or a number / null as written.
fn field<'a>(json: &'a str, from: usize, key: &str) -> Option<(&'a str, usize)> {
    let k = format!("\"{key}\":");
    let at = json.get(from..)?.find(&k)? + from + k.len();
    let rest = json[at..].trim_start();
    let start = json.len() - rest.len();
    match rest.strip_prefix('"') {
        Some(s) => s.find('"').map(|e| (&s[..e], start + e + 2)),
        None => rest.find([',', '}']).map(|e| (rest[..e].trim(), start + e)),
    }
}

/// The release in GitHub's answer and its installer (the asset whose name ends in setup.exe). An asset's size, digest
/// and download address follow its name; the address comes last.
pub fn parse(json: &str) -> Option<Release> {
    let version = field(json, 0, "tag_name")?.0.trim_start_matches('v').to_string();
    let mut from = 0;
    while let Some(i) = json[from..].find("\"name\":\"") {
        let at = from + i;
        let (name, after) = field(json, at, "name")?;
        from = after;
        if !name.to_ascii_lowercase().ends_with("setup.exe") { continue; }
        let (url, end) = field(json, at, "browser_download_url")?;
        let asset = &json[..end];
        let size = field(asset, at, "size")?.0.parse().ok()?;
        let sha256 = field(asset, at, "digest").and_then(|d| d.0.strip_prefix("sha256:")).map(str::to_ascii_lowercase);
        // the version names the file
        if version.is_empty() || !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') { return None; }
        return Some(Release { version, url: url.to_string(), size, sha256, notes: notes(json) });
    }
    None
}

/// The first line of the release's notes that is not a title, without its marks: what the sidebar's bar says is new.
fn notes(json: &str) -> String {
    let Some(at) = json.rfind("\"body\":\"") else { return String::new() };
    let mut chars = json[at + 8..].chars();
    let mut text = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n' | 'r') => text.push('\n'),
                Some('t') => text.push(' '),
                Some('u') => text.extend(char::from_u32(u32::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).unwrap_or(0)).filter(|c| !c.is_control())),
                other => text.extend(other),
            },
            c => text.push(c),
        }
    }
    let line = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or_default();
    line.trim_start_matches(['-', '*', ' ']).replace("**", "").replace('`', "").chars().take(160).collect()
}

/// Only a copy put there by the installer downloads by itself, not one built from the source.
pub fn installed() -> bool { std::env::current_exe().is_ok_and(|exe| exe.with_file_name("unins000.exe").exists()) }

/// "2.0.10" is newer than "2.0.9".
pub fn newer(a: &str, b: &str) -> bool {
    let n = |v: &str| v.split('.').map(|x| x.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    n(a) > n(b)
}

/// The latest release when it is newer than this one, None when this is the latest.
pub fn check() -> Result<Option<Release>, String> {
    let json = String::from_utf8(curl(&["-H", "Accept: application/vnd.github+json", LATEST])?).map_err(|e| e.to_string())?;
    let r = parse(&json).ok_or("GitHub's answer has no installer in it")?;
    Ok(newer(&r.version, crate::VERSION).then_some(r))
}

/// Where installers wait; not under %APPDATA%, which Backup Labs keeps.
fn folder() -> PathBuf { std::env::temp_dir().join(r"ProtagonistLabs\File Labs") }

/// Size and SHA-256 as GitHub publishes them (older releases have no SHA-256: their size is all there is to check).
/// The file comes back open so others may read it (Windows, to run it) and not write, move or delete it.
fn hold(path: &Path, r: &Release) -> Result<std::fs::File, String> {
    let file = std::fs::OpenOptions::new().read(true).share_mode(1).open(path).map_err(|e| e.to_string())?; // FILE_SHARE_READ
    if file.metadata().map(|m| m.len()).unwrap_or(0) != r.size { return Err("The download is incomplete.".into()); }
    if let Some(want) = &r.sha256 {
        let got = tools::checksum::sha256(path, &|_, _| {}, &std::sync::atomic::AtomicBool::new(false)).map_err(|e| e.to_string())?;
        if got.as_deref().map(str::to_ascii_lowercase).as_ref() != Some(want) { return Err("The download doesn't match the one GitHub published.".into()); }
    }
    Ok(file)
}

/// The release's installer in `folder`, checked. One already there and whole is used as it is; else `get` writes it
/// as *.part, which gets its name only once it is right. Other versions' installers go. One download at a time.
fn fetch(r: &Release, folder: &Path, get: impl FnOnce(&Path) -> Result<(), String>) -> Result<PathBuf, String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let name = format!("FileLabs-{}-setup.exe", r.version);
    let path = folder.join(&name);
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let other = entry.file_name();
        if other.to_str().is_some_and(|o| o.starts_with("FileLabs-") && o != name) { let _ = std::fs::remove_file(entry.path()); }
    }
    if hold(&path, r).is_ok() { return Ok(path); }
    let _ = std::fs::remove_file(&path);
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let part = path.with_extension("part");
    let got = get(&part).and_then(|()| hold(&part, r).map(drop)).and_then(|()| std::fs::rename(&part, &path).map_err(|e| e.to_string()));
    match got {
        Ok(()) => Ok(path),
        Err(e) => { let _ = std::fs::remove_file(&part); Err(e) }
    }
}

pub fn download(r: &Release) -> Result<PathBuf, String> {
    fetch(r, &folder(), |part| curl(&["-o", &part.to_string_lossy(), &r.url]).map(drop))
}

/// Checks the file again, right before `run` starts it and waits for it; one that is no longer the published file is
/// deleted, not run. Coming back at all, with Ok, means it was not installed: a setup that works closes this copy.
pub fn install(r: &Release, path: &Path, run: impl FnOnce(&Path) -> bool) -> Result<(), Install> {
    let held = match hold(path, r) { Ok(f) => f, Err(_) => { let _ = std::fs::remove_file(path); return Err(Install::Changed); } };
    let started = run(path);
    drop(held);
    if started { Ok(()) } else { Err(Install::NotStarted) }
}

#[derive(Debug, PartialEq)]
pub enum Install { Changed, NotStarted }

/// What to do about a release the check (or the download) brought.
#[derive(Debug, PartialEq)]
pub enum Next { Nothing, Download(Release), Offer, Ask(Release), Failed(Release, String) }

/// The update as this session knows it: what waits on the disk, and what was already said.
#[derive(Default)]
pub struct Updates {
    pub ready: Option<(Release, PathBuf)>, // downloaded and checked: offered until it is installed
    busy: bool,                            // a download is running
    by_hand: bool,                         // Check for updates is waiting for it
}

impl Updates {
    /// A newer release: `manual` from Check for updates, `auto` when this copy may download without asking.
    pub fn found(&mut self, r: Release, manual: bool, auto: bool) -> Next {
        if self.ready.as_ref().is_some_and(|(have, path)| have.version == r.version && path.exists()) {
            return if manual { Next::Offer } else { Next::Nothing };
        }
        self.ready = None;
        if !auto || r.sha256.is_none() { return Next::Ask(r); } // offered in the bar, downloaded when pressed
        self.by_hand |= manual;
        if std::mem::replace(&mut self.busy, true) { return Next::Nothing; }
        Next::Download(r)
    }

    /// The download came back. A failure is said in the bar; the next check tries again.
    pub fn downloaded(&mut self, r: Release, got: Result<PathBuf, String>) -> Next {
        self.busy = false;
        let by_hand = std::mem::take(&mut self.by_hand);
        match got {
            Ok(path) => {
                self.ready = Some((r, path));
                if by_hand { Next::Offer } else { Next::Nothing }
            }
            Err(e) => Next::Failed(r, e),
        }
    }

    /// The waiting file turned out wrong: forgotten.
    pub fn forget(&mut self) { self.ready = None; }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn reads_githubs_answer() {
        // the shape of GitHub's answer, cut down: the release's own name comes before the assets, the uploader inside each
        let json = r#"{"url":"x","tag_name":"v2.0.1","name":"File Labs 2.0.1: lighter","assets":[
            {"url":"a","name":"filelabs-1.0.81-x86_64.AppImage","uploader":{"login":"l"},"size":5,"digest":"sha256:00","browser_download_url":"https://x/a"},
            {"url":"b","name":"FileLabs-2.0.1-setup.exe","uploader":{"login":"l"},"size":4096,"digest":"sha256:ABCDEF","download_count":3,"browser_download_url":"https://x/FileLabs-2.0.1-setup.exe"},
            {"url":"c","name":"other.zip","size":1,"digest":null,"browser_download_url":"https://x/c"}],"body":"\"name\":\"fake setup.exe\""}"#;
        assert_eq!(parse(json), Some(Release { version: "2.0.1".into(), url: "https://x/FileLabs-2.0.1-setup.exe".into(), size: 4096, sha256: Some("abcdef".into()), notes: "\"name\":\"fake setup.exe\"".into() }));
        let old = r#"{"tag_name":"v1.0.20","assets":[{"name":"FileLabs-1.0.20-setup.exe","size":7,"digest":null,"browser_download_url":"https://x/s"}]}"#;
        assert_eq!(parse(old).unwrap().sha256, None);
        assert_eq!(parse(r#"{"tag_name":"v3","assets":[]}"#), None);
        assert_eq!(notes(r###"{"body":"## New\r\n\r\n- **Links** open with a click.\r\n- More"}"###), "Links open with a click.");
        assert!(newer("2.0.10", "2.0.9") && newer("2.0.0", "1.0.81") && !newer("2.0.0", "2.0.0") && !newer("1.0.81", "2.0.0"));
    }

    fn release(url: String) -> Release {
        Release { version: "9.0.0".into(), url, size: 3, sha256: Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into()), notes: String::new() }
    }
    fn folder_for(name: &str) -> PathBuf {
        let f = std::env::temp_dir().join(format!("FileLabs-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&f);
        std::fs::create_dir_all(&f).unwrap();
        f
    }
    /// A web server on 127.0.0.1 that answers one request per body given, then stops listening.
    fn server(bodies: Vec<&'static str>) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/setup.exe", l.local_addr().unwrap());
        std::thread::spawn(move || for body in bodies {
            let (mut c, _) = l.accept().unwrap();
            let _ = c.read(&mut [0; 4096]);
            let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        });
        url
    }
    fn get(r: &Release, f: &Path) -> Result<PathBuf, String> { fetch(r, f, |part| curl(&["-o", &part.to_string_lossy(), &r.url]).map(drop)) }

    #[test]
    fn found_downloaded_without_a_question_kept_until_installed() {
        let f = folder_for("flow");
        let r = release(server(vec!["abc"]));
        let mut u = Updates::default();
        assert_eq!(u.found(r.clone(), false, true), Next::Download(r.clone()));
        assert_eq!(u.found(r.clone(), false, true), Next::Nothing, "a second check while it downloads starts nothing");
        std::fs::write(f.join("FileLabs-8.0.0-setup.exe"), b"old").unwrap();
        let got = get(&r, &f);
        assert!(!f.join("FileLabs-8.0.0-setup.exe").exists() && !f.join("FileLabs-9.0.0-setup.part").exists());
        assert_eq!(u.downloaded(r.clone(), got), Next::Nothing, "nothing pops up: the bar reads `ready`");
        assert!(u.ready.is_some());
        // later checks: no second download, still offered
        assert_eq!(u.found(r.clone(), false, true), Next::Nothing);
        assert_eq!(u.ready.as_ref().map(|x| x.0.version.as_str()), Some("9.0.0"));
        assert_eq!(u.found(r.clone(), true, true), Next::Offer);
        // after a restart: the file there is used, the server (gone) is not asked again
        let mut again = Updates::default();
        assert!(matches!(again.found(r.clone(), false, true), Next::Download(_)));
        assert_eq!(again.downloaded(r.clone(), get(&r, &f)), Next::Nothing);
        let mut ran = 0;
        assert_eq!(install(&r, &f.join("FileLabs-9.0.0-setup.exe"), |_| { ran += 1; true }), Ok(()));
        assert_eq!(ran, 1);
        // No at the UAC question (the setup ends, this copy still runs): the update stays offered
        assert!(again.ready.is_some());
        assert_eq!(again.found(r.clone(), true, true), Next::Offer);
        std::fs::remove_dir_all(&f).unwrap();
    }

    #[test]
    fn a_wrong_or_changed_file_is_never_run() {
        let f = folder_for("wrong");
        let r = release(server(vec!["abd", "abc"]));
        let mut u = Updates::default();
        u.found(r.clone(), false, true);
        let got = get(&r, &f);
        assert!(got.is_err() && std::fs::read_dir(&f).unwrap().count() == 0, "a wrong download leaves nothing");
        assert!(matches!(u.downloaded(r.clone(), got), Next::Failed(..)), "and the bar says it");
        assert!(u.ready.is_none());
        // the next check tries again
        assert!(matches!(u.found(r.clone(), false, true), Next::Download(_)));
        let path = get(&r, &f).unwrap();
        u.downloaded(r.clone(), Ok(path.clone()));
        // changed while it waited
        std::fs::write(&path, b"abd").unwrap();
        assert_eq!(install(&r, &path, |_| panic!("run")), Err(Install::Changed));
        assert!(!path.exists());
        u.forget();
        assert!(u.ready.is_none() && matches!(u.found(r.clone(), false, true), Next::Download(_)));
        std::fs::remove_dir_all(&f).unwrap();
    }

    #[test]
    fn a_failed_download_is_said_and_retried_and_a_copy_without_installer_asks() {
        let f = folder_for("fail");
        let r = release("http://127.0.0.1:1/setup.exe".into());
        let mut u = Updates::default();
        u.found(r.clone(), false, true);
        assert!(matches!(u.downloaded(r.clone(), get(&r, &f)), Next::Failed(..)), "said in the bar");
        assert!(matches!(u.found(r.clone(), false, true), Next::Download(_)));
        // asked by hand while it downloads: the answer is told
        assert_eq!(u.found(r.clone(), true, true), Next::Nothing);
        assert!(matches!(u.downloaded(r.clone(), Err("no network".into())), Next::Failed(..)));
        // built from source, or a release without a checksum: nothing downloaded without a yes
        let mut source = Updates::default();
        assert_eq!(source.found(r.clone(), false, false), Next::Ask(r.clone()));
        assert_eq!(source.found(r.clone(), false, false), Next::Ask(r.clone()));
        assert_eq!(source.found(r.clone(), true, false), Next::Ask(r.clone()));
        let mut old = r.clone();
        old.sha256 = None;
        assert_eq!(Updates::default().found(old.clone(), false, true), Next::Ask(old));
        std::fs::remove_dir_all(&f).unwrap();
    }
}
