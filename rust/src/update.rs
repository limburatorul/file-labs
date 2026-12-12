//! Updates, as File Labs 1.0 did them: GitHub's latest release, checked at start and every hour, asked before
//! installing. The installer is downloaded, its size and SHA-256 checked against what GitHub publishes, and run
//! silently: it waits for this copy to close, installs and starts File Labs again.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;

const LATEST: &str = "https://api.github.com/repos/limburatorul/file-labs/releases/latest";

#[derive(Clone, Debug, PartialEq)]
pub struct Release { pub version: String, pub url: String, pub size: u64, pub sha256: Option<String> }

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
        return Some(Release { version, url: url.to_string(), size, sha256 });
    }
    None
}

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

/// The installer in the temp folder, checked; a download that doesn't match is deleted.
pub fn download(r: &Release) -> Result<PathBuf, String> {
    let path = std::env::temp_dir().join(format!("FileLabs-{}-setup.exe", r.version));
    curl(&["-o", &path.to_string_lossy(), &r.url])?;
    let wrong = |why: &str| { let _ = std::fs::remove_file(&path); Err(why.to_string()) };
    if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) != r.size { return wrong("The download is incomplete."); }
    if let Some(want) = &r.sha256 { // older releases have none: their size is all there is to check
        let got = tools::checksum::sha256(&path, &|_, _| {}, &std::sync::atomic::AtomicBool::new(false)).map_err(|e| e.to_string())?;
        if got.as_deref().map(str::to_ascii_lowercase).as_ref() != Some(want) { return wrong("The download doesn't match the one GitHub published."); }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_githubs_answer() {
        // the shape of GitHub's answer, cut down: the release's own name comes before the assets, the uploader inside each
        let json = r#"{"url":"x","tag_name":"v2.0.1","name":"File Labs 2.0.1: lighter","assets":[
            {"url":"a","name":"filelabs-1.0.81-x86_64.AppImage","uploader":{"login":"l"},"size":5,"digest":"sha256:00","browser_download_url":"https://x/a"},
            {"url":"b","name":"FileLabs-2.0.1-setup.exe","uploader":{"login":"l"},"size":4096,"digest":"sha256:ABCDEF","download_count":3,"browser_download_url":"https://x/FileLabs-2.0.1-setup.exe"},
            {"url":"c","name":"other.zip","size":1,"digest":null,"browser_download_url":"https://x/c"}],"body":"\"name\":\"fake setup.exe\""}"#;
        assert_eq!(parse(json), Some(Release { version: "2.0.1".into(), url: "https://x/FileLabs-2.0.1-setup.exe".into(), size: 4096, sha256: Some("abcdef".into()) }));
        let old = r#"{"tag_name":"v1.0.20","assets":[{"name":"FileLabs-1.0.20-setup.exe","size":7,"digest":null,"browser_download_url":"https://x/s"}]}"#;
        assert_eq!(parse(old).unwrap().sha256, None);
        assert_eq!(parse(r#"{"tag_name":"v3","assets":[]}"#), None);
        assert!(newer("2.0.10", "2.0.9") && newer("2.0.0", "1.0.81") && !newer("2.0.0", "2.0.0") && !newer("1.0.81", "2.0.0"));
    }
}
