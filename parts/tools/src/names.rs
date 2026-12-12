use std::path::Path;

fn taken(dir: &Path, name: &str) -> bool {
    dir.join(name).symlink_metadata().is_ok()
}

fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) => name.split_at(i),
        _ => (name, ""),
    }
}

/// "name - Copy.ext", then "name - Copy (2).ext"; a folder keeps its dots.
pub fn copy_name(dir: &Path, name: &str) -> String {
    let (stem, ext) = if dir.join(name).is_dir() { (name, "") } else { split_ext(name) };
    for n in 1..10000 {
        let c = if n > 1 { format!("{stem} - Copy ({n}){ext}") } else { format!("{stem} - Copy{ext}") };
        if !taken(dir, &c) { return c; }
    }
    name.to_string()
}

/// "name - Shortcut.lnk", or "name - Shortcut (2).lnk" when taken.
pub fn shortcut_name(dir: &Path, name: &str) -> String {
    unique(dir, &format!("{name} - Shortcut"), ".lnk")
}

/// "New folder", "New folder (2)"... `ext` with or without its dot, empty for a folder.
pub fn new_name(dir: &Path, base: &str, ext: &str) -> String {
    let ext = if ext.is_empty() || ext.starts_with('.') { ext.to_string() } else { format!(".{ext}") };
    unique(dir, base, &ext)
}

fn unique(dir: &Path, stem: &str, ext: &str) -> String {
    let first = format!("{stem}{ext}");
    if !taken(dir, &first) { return first; }
    (2..).map(|i| format!("{stem} ({i}){ext}")).find(|c| !taken(dir, c)).unwrap()
}

/// The first character Windows does not allow in a file name (controls and "<>|:*?\/).
pub fn invalid_char(name: &str) -> Option<char> {
    name.chars().find(|&c| c < ' ' || "\"<>|:*?\\/".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn free_names() {
        let d = TestDir::new("names");
        let p = d.path();
        std::fs::write(p.join("a.txt"), "").unwrap();
        std::fs::create_dir(p.join("v1.2")).unwrap();
        assert_eq!(copy_name(p, "a.txt"), "a - Copy.txt");
        std::fs::write(p.join("a - Copy.txt"), "").unwrap();
        assert_eq!(copy_name(p, "a.txt"), "a - Copy (2).txt");
        assert_eq!(copy_name(p, "v1.2"), "v1.2 - Copy");
        assert_eq!(shortcut_name(p, "a.txt"), "a.txt - Shortcut.lnk");
        std::fs::write(p.join("a.txt - Shortcut.lnk"), "").unwrap();
        assert_eq!(shortcut_name(p, "a.txt"), "a.txt - Shortcut (2).lnk");
        assert_eq!(new_name(p, "New folder", ""), "New folder");
        std::fs::create_dir(p.join("New folder")).unwrap();
        assert_eq!(new_name(p, "New folder", ""), "New folder (2)");
        assert_eq!(new_name(p, "New file", "txt"), "New file.txt");
        assert_eq!(invalid_char("ok name.txt"), None);
        assert_eq!(invalid_char("a?b"), Some('?'));
        assert_eq!(invalid_char("a\tb"), Some('\t'));
    }
}
