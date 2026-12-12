// Only what needs no person at the keyboard: no menu, dialog, window, program, mount, eject, and the
// clipboard is never written. Files live in filelabs-rs-shell-<pid>-<test> under the temp folder.
use shell::*;
use std::path::{Path, PathBuf};

struct Scratch(PathBuf);

impl Scratch {
    fn new(test: &str) -> Scratch {
        com_init_sta();
        let d = std::env::temp_dir().join(format!("filelabs-rs-shell-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const NOTEPAD: &str = r"C:\Windows\System32\notepad.exe";

#[test]
fn icon_has_the_asked_size() {
    com_init_sta();
    for size in [32u32, 64] {
        let img = icon(Path::new(NOTEPAD), size, true).expect("icon");
        assert_eq!((img.width, img.height), (size, size));
        assert_eq!(img.rgba.len(), (size * size * 4) as usize);
        assert!(img.rgba.chunks_exact(4).any(|p| p[3] != 0), "all transparent");
        assert!(img.rgba.chunks_exact(4).any(|p| p[3] == 0), "no transparent corner: alpha lost");
    }
    assert!(icon(Path::new(NOTEPAD), 64, false).is_some());
    assert!(icon(Path::new(r"C:\no\such\file.xyz"), 32, true).is_none());
}

#[test]
fn overlay_of_a_plain_file_is_none() {
    let s = Scratch::new("overlay");
    com_init_sta();
    let f = s.0.join("a.txt");
    std::fs::write(&f, "x").unwrap();
    assert!(overlay(&f).is_none());
}

#[test]
fn type_names() {
    com_init_sta();
    let txt = type_name("notes.TXT", false);
    assert!(!txt.is_empty());
    assert_eq!(txt, type_name("other.txt", false)); // by extension, case aside
    let folder = type_name("anything", true);
    assert!(!folder.is_empty());
    assert_ne!(txt, folder);
    assert!(!type_name("noextension", false).is_empty());
}

#[test]
fn version_of_notepad() {
    let v = file_version(Path::new(NOTEPAD)).expect("version");
    assert!(v.starts_with(|c: char| c.is_ascii_digit()), "{v}");
    assert!(!v.contains(' '));
    assert!(file_version(Path::new(r"C:\no\such\file.exe")).is_none());
}

#[test]
fn drives_and_places() {
    let d = drives();
    assert!(!d.is_empty());
    let sys = d.iter().find(|d| d.root == Path::new("C:\\")).expect("C:");
    assert_eq!(sys.kind, DriveKind::Fixed);
    assert!(sys.ready && sys.total > 0 && sys.free <= sys.total);
    assert!(sys.unc.is_empty()); // a local disk has no share; its label is the volume's own, empty when it has none
    for n in d.iter().filter(|d| d.kind == DriveKind::Network && d.ready) { assert!(n.unc.starts_with(r"\\"), "{:?} has no share", n.root); }
    let f = favorites();
    for name in ["Home", "Desktop", "Documents"] {
        let p = f.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("no {name}"));
        assert!(p.path.is_dir());
    }
    assert!(!is_remote(Path::new("C:\\")));
    assert!(!is_remote(Path::new(r"\\?\C:\Windows")));
    assert!(is_remote(Path::new(r"\\server\share")));
    assert!(is_remote(Path::new(r"\\?\UNC\server\share")));
    let _ = recycle_bin_enabled(Path::new("C:\\"));
    let _ = bin_list(); // only read
}

#[test]
fn shortcut_round_trip() {
    let s = Scratch::new("lnk");
    let file = s.0.join("target.txt");
    std::fs::write(&file, "x").unwrap();
    let lnk = s.0.join("to file.lnk");
    create_shortcut(&file, &lnk).unwrap();
    assert_eq!(shortcut_target(&lnk), Some((file.clone(), false)));
    let lnk2 = s.0.join("to folder.lnk");
    create_shortcut(&s.0, &lnk2).unwrap();
    assert_eq!(shortcut_target(&lnk2), Some((s.0.clone(), true)));
    // gone target: nothing to open; not a shortcut at all
    std::fs::remove_file(&file).unwrap();
    assert_eq!(shortcut_target(&lnk), None);
    assert_eq!(shortcut_target(&s.0.join("plain.txt")), None);
}

#[test]
fn delete_forever_removes_files_and_folders() {
    let s = Scratch::new("delete");
    let f = s.0.join("a.txt");
    let d = s.0.join("dir");
    std::fs::create_dir_all(d.join("sub")).unwrap();
    std::fs::write(d.join("sub").join("b.txt"), "x").unwrap();
    std::fs::write(&f, "x").unwrap();
    let mut perms = std::fs::metadata(&f).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&f, perms).unwrap();
    delete_forever(&[f.clone(), d.clone(), s.0.join("never-existed")]).unwrap();
    assert!(!f.exists() && !d.exists());
}

/// A version 2 $I record: version, size, FILETIME, length in chars, the path.
fn record(original: &Path, size: i64) -> Vec<u8> {
    let units: Vec<u16> = original.to_string_lossy().encode_utf16().chain(Some(0)).collect();
    let mut b = 2i64.to_le_bytes().to_vec();
    b.extend(size.to_le_bytes());
    b.extend(134_000_000_000_000_000i64.to_le_bytes());
    b.extend((units.len() as i32).to_le_bytes());
    b.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    b
}

#[test]
fn bin_restore_and_delete_on_a_fake_pair() {
    let s = Scratch::new("bin");
    // two items as the bin keeps them, in our folder instead of $Recycle.Bin
    let (a, b) = (s.0.join("doc.txt"), s.0.join("old dir"));
    for (id, original, is_dir) in [("AAA", &a, false), ("BBB", &b, true)] {
        let data = s.0.join(format!("$R{id}"));
        if is_dir {
            std::fs::create_dir(&data).unwrap();
            std::fs::write(data.join("in.txt"), "x").unwrap();
        } else {
            std::fs::write(&data, "hello").unwrap();
        }
        std::fs::write(s.0.join(format!("$I{id}")), record(original, 5)).unwrap();
    }
    let ids = |names: &[&str]| names.iter().map(|n| s.0.join(format!("$I{n}")).to_string_lossy().into_owned()).collect::<Vec<_>>();
    // something new already at the old place: the restored file gets "(2)"
    std::fs::write(&a, "new").unwrap();
    bin_restore(&ids(&["AAA"])).unwrap();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "new");
    assert_eq!(std::fs::read_to_string(s.0.join("doc (2).txt")).unwrap(), "hello");
    assert!(!s.0.join("$IAAA").exists() && !s.0.join("$RAAA").exists());
    // gone from the bin already: an error, not a panic
    assert!(bin_restore(&ids(&["AAA"])).is_err());
    // for good
    bin_delete(&ids(&["BBB"])).unwrap();
    assert!(!s.0.join("$IBBB").exists() && !s.0.join("$RBBB").exists() && !b.exists());
}

#[test]
fn recycle_a_file_of_ours() {
    let s = Scratch::new("recycle");
    let f = s.0.join("recycled.txt");
    std::fs::write(&f, "x").unwrap();
    recycle(&[f.clone(), s.0.join("never-existed")]).unwrap();
    assert!(!f.exists());
    // with the bin on, the item is in it: take it out again so nothing of ours stays there
    let here: Vec<String> = bin_list().into_iter().filter(|i| i.original == f).map(|i| i.id).collect();
    assert_eq!(here.is_empty(), !recycle_bin_enabled(&s.0));
    bin_delete(&here).unwrap();
}
