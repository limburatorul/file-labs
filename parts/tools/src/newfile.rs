use std::path::PathBuf;
use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;

pub struct NewType {
    pub label: String,
    pub ext: String, // with its dot, as ".txt"
    pub content: Vec<u8>,
}

// Everyday types Windows may not offer; added only when the registry did not provide that extension. Empty files.
const FIXED: [(&str, &str); 6] = [(".txt", "Text Document"), (".md", "Markdown"), (".json", "JSON"),
                                  (".csv", "CSV"), (".ps1", "PowerShell script"), (".bat", "Batch file")];

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

struct Key(HKEY);
impl Key {
    fn open(parent: HKEY, path: &str) -> Option<Key> {
        let mut k = HKEY::default();
        let p = wide(path);
        (unsafe { RegOpenKeyExW(parent, PCWSTR(p.as_ptr()), None, KEY_READ, &mut k) } == ERROR_SUCCESS).then_some(Key(k))
    }
    fn subkeys(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut buf = [0u16; 512];
        for i in 0.. {
            let mut len = buf.len() as u32;
            let r = unsafe { RegEnumKeyExW(self.0, i, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) };
            if r != ERROR_SUCCESS { break; }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        out
    }
    // raw bytes and type of a value ("" = the default one)
    fn value(&self, name: &str) -> Option<(Vec<u8>, u32)> {
        let n = wide(name);
        let (mut size, mut ty) = (0u32, REG_VALUE_TYPE(0));
        unsafe {
            if RegQueryValueExW(self.0, PCWSTR(n.as_ptr()), None, Some(&mut ty), None, Some(&mut size)) != ERROR_SUCCESS { return None; }
            let mut data = vec![0u8; size as usize];
            if RegQueryValueExW(self.0, PCWSTR(n.as_ptr()), None, Some(&mut ty), Some(data.as_mut_ptr()), Some(&mut size)) != ERROR_SUCCESS { return None; }
            data.truncate(size as usize);
            Some((data, ty.0))
        }
    }
    fn string(&self, name: &str) -> Option<String> {
        let (d, ty) = self.value(name)?;
        if ty != REG_SZ.0 && ty != REG_EXPAND_SZ.0 { return None; }
        let u: Vec<u16> = d.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
        Some(String::from_utf16_lossy(&u))
    }
}
impl Drop for Key {
    fn drop(&mut self) { unsafe { let _ = RegCloseKey(self.0); } }
}

fn friendly_name(ext_key: &Key, ext: &str) -> String {
    if let Some(prog) = ext_key.string("") {
        if let Some(name) = Key::open(HKEY_CLASSES_ROOT, &prog).and_then(|k| k.string("")) {
            if !name.is_empty() { return name; }
        }
    }
    format!("{} file", ext.trim_start_matches('.').to_uppercase())
}

// What the shell would put in the new file: the template file, else the Data bytes, else nothing.
fn content(shell_new: &Key) -> Vec<u8> {
    if let Some(t) = shell_new.string("FileName").filter(|t| !t.is_empty()) {
        let p = PathBuf::from(&t);
        let full = if p.is_absolute() { p } else {
            PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Templates").join(t)
        };
        if let Ok(b) = std::fs::read(full) { return b; }
    }
    match shell_new.value("Data") { Some((d, ty)) if ty == REG_BINARY.0 => d, _ => Vec::new() }
}

/// The types Explorer's New menu offers (HKCR\.ext[\ProgID]\ShellNew with NullFile, FileName or Data), plus the fixed
/// everyday ones the registry lacks. Text Document first, then by name.
pub fn types() -> Vec<NewType> {
    let mut list: Vec<NewType> = Vec::new();
    if let Some(root) = Key::open(HKEY_CLASSES_ROOT, "") {
        for ext in root.subkeys().into_iter().filter(|n| n.starts_with('.')) {
            let Some(k) = Key::open(HKEY_CLASSES_ROOT, &ext) else { continue };
            // the ShellNew key sits right under the extension or under its ProgID subkey
            let shell_new = Key::open(HKEY_CLASSES_ROOT, &format!(r"{ext}\ShellNew"))
                .or_else(|| k.subkeys().iter().find_map(|s| Key::open(HKEY_CLASSES_ROOT, &format!(r"{ext}\{s}\ShellNew"))));
            let Some(sn) = shell_new else { continue };
            // command-based entries hand the job to another app's wizard; we only create files ourselves
            if sn.value("NullFile").is_none() && sn.value("FileName").is_none() && sn.value("Data").is_none() { continue; }
            if list.iter().any(|t| t.ext.eq_ignore_ascii_case(&ext)) { continue; }
            list.push(NewType { label: friendly_name(&k, &ext), content: content(&sn), ext });
        }
    }
    for (ext, label) in FIXED {
        if !list.iter().any(|t| t.ext.eq_ignore_ascii_case(ext)) {
            list.push(NewType { label: label.into(), ext: ext.into(), content: Vec::new() });
        }
    }
    list.sort_by(|a, b| (!a.ext.eq_ignore_ascii_case(".txt"), a.label.to_lowercase()).cmp(&(!b.ext.eq_ignore_ascii_case(".txt"), b.label.to_lowercase())));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_everyday_types() {
        let t = types();
        assert_eq!(t[0].ext, ".txt"); // always first
        for ext in [".md", ".json", ".csv", ".ps1", ".bat"] { assert!(t.iter().any(|x| x.ext == ext), "{ext}"); }
        assert!(t.iter().all(|x| x.ext.starts_with('.') && !x.label.is_empty()));
        let mut seen = std::collections::HashSet::new();
        assert!(t.iter().all(|x| seen.insert(x.ext.to_lowercase())));
    }
}
