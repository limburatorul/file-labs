// Recycling, deleting and the Recycle Bin (FileOps.cs, MainWindow.xaml.cs, RecycleBinWindow.xaml.cs).
//
// The bin is read straight from disk, as the C# does: every drive keeps X:\$Recycle.Bin\<user SID>\,
// each deleted item a pair, $R... (the item, renamed) and $I... (a record of where it came from,
// when and how big). Restoring is moving $R back and removing its $I, which is what Explorer does.
use crate::{drive_root, wide, NoDriveDialogs};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::*;

const FO_DELETE: u32 = 3;
const FOF_SILENT: u16 = 0x4;
const FOF_NOCONFIRMATION: u16 = 0x10;
const FOF_ALLOWUNDO: u16 = 0x40;
const FOF_NOERRORUI: u16 = 0x400;

/// To the Recycle Bin through the shell, no dialogs. What is gone already is skipped.
pub fn recycle(paths: &[PathBuf]) -> Result<(), String> {
    let there: Vec<&PathBuf> = paths.iter().filter(|p| std::fs::symlink_metadata(p).is_ok()).collect();
    if there.is_empty() {
        return Ok(());
    }
    // pFrom: names separated by NUL, the list ended by a second NUL
    let mut from: Vec<u16> = vec![];
    for p in there {
        from.extend(wide(p)); // each already ends in NUL
    }
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: FOF_ALLOWUNDO | FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI,
        ..Default::default()
    };
    let r = unsafe { SHFileOperationW(&mut op) };
    if r == 0 && !op.fAnyOperationsAborted.as_bool() {
        Ok(())
    } else {
        Err(format!("Not everything could be deleted (error {r})."))
    }
}

/// A file, or a folder with what is in it, for good.
fn remove(p: &Path) -> std::io::Result<()> {
    let m = std::fs::symlink_metadata(p)?;
    let dir_attr = m.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    if m.is_dir() {
        std::fs::remove_dir_all(p)
    } else if dir_attr {
        std::fs::remove_dir(p) // a link to a folder: the link goes, not what it points at
    } else {
        std::fs::remove_file(p)
    }
}

/// Not through the Recycle Bin. The first error is returned; the rest are still tried.
pub fn delete_forever(paths: &[PathBuf]) -> Result<(), String> {
    let mut error = None;
    for p in paths {
        if let Err(e) = remove(p) {
            if e.kind() != std::io::ErrorKind::NotFound {
                error.get_or_insert(format!("{}: {e}", p.display()));
            }
        }
    }
    error.map_or(Ok(()), Err)
}

/// False when a delete there is for good: the drive's Recycle Bin is switched off in Windows, or it is on the
/// network, which has none.
pub fn recycle_bin_enabled(drive_root_path: &Path) -> bool {
    if crate::is_remote(drive_root_path) { return false; }
    let Some(root) = drive_root(drive_root_path) else { return true };
    let r = wide(&root);
    let mut name = [0u16; 64];
    if unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(r.as_ptr()), &mut name) }.is_err() {
        return true;
    }
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    let name = String::from_utf16_lossy(&name[..end]);
    let guid = name.trim_start_matches("\\\\?\\Volume").trim_end_matches('\\'); // {guid}
    let key = wide(format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\BitBucket\\Volume\\{guid}"));
    let (mut data, mut size) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), w!("NukeOnDelete"), RRF_RT_REG_DWORD, None, Some(&mut data as *mut u32 as *mut _), Some(&mut size))
    };
    !(r.0 == 0 && data == 1)
}

pub struct BinItem {
    /// The $I record's path: what the other bin functions want back.
    pub id: String,
    pub name: String,
    pub original: PathBuf,
    pub deleted: SystemTime,
    pub size: u64,
    pub is_dir: bool,
}

pub(crate) fn user_sid() -> Option<&'static str> {
    static SID: OnceLock<Option<String>> = OnceLock::new();
    SID.get_or_init(|| unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut need = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut need); // fails, and says how big
        let mut buf = vec![0u8; need as usize];
        let got = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr() as *mut _), need, &mut need);
        let _ = CloseHandle(token);
        got.ok()?;
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut s).ok()?;
        let text = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0 as *mut _)));
        text
    })
    .as_deref()
}

/// The $I record: version (8 bytes), size (8), deletion FILETIME (8), then the original path: a fixed
/// 260 UTF-16 chars in version 1 (Vista-8.1), length-prefixed in version 2 (Windows 10+).
fn parse_info(file: &Path) -> Option<(PathBuf, SystemTime, u64)> {
    let b = std::fs::read(file).ok()?;
    if b.len() < 24 {
        return None;
    }
    let i64_at = |at: usize| i64::from_le_bytes(b[at..at + 8].try_into().unwrap());
    let (version, size, ticks) = (i64_at(0), i64_at(8), i64_at(16));
    let text = match version {
        1 if b.len() >= 24 + 520 => &b[24..24 + 520],
        2 if b.len() >= 28 => {
            let chars = i32::from_le_bytes(b[24..28].try_into().unwrap()).max(0) as usize;
            &b[28..28 + (chars * 2).min(b.len() - 28)]
        }
        _ => return None,
    };
    let units: Vec<u16> = text.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    if units.is_empty() {
        return None;
    }
    // FILETIME counts 100 ns from 1601
    let since_unix = (ticks - 116_444_736_000_000_000).max(0) as u64;
    Some((PathBuf::from(String::from_utf16_lossy(&units)), UNIX_EPOCH + Duration::from_nanos(since_unix * 100), size.max(0) as u64))
}

fn data_of(info: &Path) -> PathBuf {
    let name = info.file_name().unwrap_or_default().to_string_lossy();
    info.with_file_name(format!("$R{}", name.get(2..).unwrap_or("")))
}

/// The item an $I record describes, while its $R is still there.
fn item_of(info: &Path) -> Option<BinItem> {
    let data = data_of(info);
    let is_dir = data.is_dir();
    if !is_dir && !data.exists() {
        return None; // record without its item: nothing to restore
    }
    let (original, deleted, size) = parse_info(info)?;
    let name = original.file_name()?.to_string_lossy().into_owned();
    Some(BinItem { id: info.to_string_lossy().into_owned(), name, original, deleted, size, is_dir })
}

/// Every item in the bins of the fixed and removable drives, newest first.
pub fn bin_list() -> Vec<BinItem> {
    let Some(sid) = user_sid() else { return vec![] };
    let _quiet = NoDriveDialogs::new();
    let mut list = vec![];
    for root in crate::sys::logical_drives().into_iter().filter(|d| d.1 == crate::sys::FIXED || d.1 == crate::sys::REMOVABLE).map(|d| d.0) {
        let Ok(entries) = std::fs::read_dir(Path::new(&root).join("$Recycle.Bin").join(sid)) else { continue };
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().to_ascii_uppercase().starts_with("$I") {
                list.extend(item_of(&e.path()));
            }
        }
    }
    list.sort_by(|a, b| b.deleted.cmp(&a.deleted));
    list
}

/// "name (2).ext" when taken.
fn unique(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let dir = path.parent().unwrap_or(Path::new(""));
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|i| dir.join(format!("{stem} ({i}){ext}"))).find(|p| !p.exists()).unwrap()
}

fn each(ids: &[String], one: impl Fn(BinItem) -> Result<(), String>) -> Result<(), String> {
    let mut error = None;
    for id in ids {
        match item_of(Path::new(id)) {
            Some(item) => {
                let name = item.name.clone();
                if let Err(e) = one(item) {
                    error.get_or_insert(format!("{name}: {e}"));
                }
            }
            None => {
                error.get_or_insert(format!("{id}: no longer in the Recycle Bin"));
            }
        }
    }
    error.map_or(Ok(()), Err)
}

/// Moves items back where they were deleted from. Something new at the old place wins: the restored
/// item gets "name (2)" beside it.
pub fn bin_restore(ids: &[String]) -> Result<(), String> {
    each(ids, |i| {
        let info = PathBuf::from(&i.id);
        let target = unique(&i.original);
        let r = (|| {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::rename(data_of(&info), &target)?;
            std::fs::remove_file(&info)
        })();
        r.map_err(|e| e.to_string())
    })
}

/// Deletes these items from the bin for good.
pub fn bin_delete(ids: &[String]) -> Result<(), String> {
    each(ids, |i| {
        let info = PathBuf::from(&i.id);
        remove(&data_of(&info)).and_then(|_| std::fs::remove_file(&info)).map_err(|e| e.to_string())
    })
}

/// Empties every drive's bin through the shell, which shows its progress over `owner` and updates the desktop icon.
/// The question is File Labs' own, asked before this is called.
pub fn bin_empty(owner: isize) -> Result<(), String> {
    match unsafe { SHEmptyRecycleBinW(Some(windows::Win32::Foundation::HWND(owner as _)), PCWSTR::null(), 1) } { // SHERB_NOCONFIRMATION
        Err(e) if e.code().0 as u32 == 0x800704C7 => Ok(()), // ERROR_CANCELLED: the user said No
        r => r.map_err(|e| e.message()),
    }
}
