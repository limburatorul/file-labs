// Clipboard in Explorer's own format (CF_HDROP + "Preferred DropEffect"), so copy and paste work both ways.
use std::path::PathBuf;
use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, POINT};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Shell::{DragQueryFileW, DROPFILES, HDROP};
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

/// The open clipboard, closed on drop.
struct Clipboard;

impl Clipboard {
    fn open() -> Option<Clipboard> {
        // another program may hold it for a moment
        for _ in 0..10 {
            // a real window as owner: with none, SetClipboardData may fail after EmptyClipboard
            let owner = unsafe { GetActiveWindow() };
            let owner = if owner.is_invalid() { unsafe { GetDesktopWindow() } } else { owner };
            if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
                return Some(Clipboard);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        None
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Puts the bytes in a moveable global block, which the clipboard owns once SetClipboardData took it.
fn put(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return false };
        let p = GlobalLock(mem);
        if p.is_null() {
            let _ = GlobalFree(Some(mem));
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
        let _ = GlobalUnlock(mem);
        if SetClipboardData(format, Some(HANDLE(mem.0))).is_err() {
            let _ = GlobalFree(Some(mem)); // not taken: still ours
            return false;
        }
        true
    }
}

/// The bytes of a clipboard format.
fn get(format: u32) -> Option<Vec<u8>> {
    unsafe {
        let h = GetClipboardData(format).ok()?;
        let mem = HGLOBAL(h.0);
        let size = GlobalSize(mem);
        let p = GlobalLock(mem);
        if p.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(p as *const u8, size).to_vec();
        let _ = GlobalUnlock(mem);
        Some(v)
    }
}

pub fn clipboard_set_files(paths: &[PathBuf], cut: bool) -> bool {
    use std::os::windows::ffi::OsStrExt;
    let Some(_c) = Clipboard::open() else { return false };
    let head = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, pt: POINT::default(), fNC: false.into(), fWide: true.into() };
    let mut bytes = unsafe { std::slice::from_raw_parts(&head as *const _ as *const u8, size_of::<DROPFILES>()) }.to_vec();
    for p in paths {
        for u in p.as_os_str().encode_wide().chain(Some(0)) {
            bytes.extend(u.to_le_bytes());
        }
    }
    bytes.extend([0, 0]); // the list ends with an empty name
    unsafe {
        let _ = EmptyClipboard();
        let effect: u32 = if cut { 2 } else { 5 }; // DROPEFFECT_MOVE, or COPY | LINK as Explorer writes it
        put(CF_HDROP.0 as u32, &bytes) && put(RegisterClipboardFormatW(w!("Preferred DropEffect")), &effect.to_le_bytes())
    }
}

/// The files on the clipboard (from Explorer or anywhere), and whether they were cut.
pub fn clipboard_files() -> Option<(Vec<PathBuf>, bool)> {
    let _c = Clipboard::open()?;
    unsafe {
        let h = GetClipboardData(CF_HDROP.0 as u32).ok()?;
        let files = hdrop_files(HDROP(h.0));
        let cut = get(RegisterClipboardFormatW(w!("Preferred DropEffect")))
            .filter(|b| b.len() >= 4)
            .is_some_and(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) & 2 != 0);
        (!files.is_empty()).then_some((files, cut))
    }
}

/// The paths in a CF_HDROP block (the clipboard's, or a drop's).
pub(crate) unsafe fn hdrop_files(drop: HDROP) -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let count = unsafe { DragQueryFileW(drop, u32::MAX, None) };
    (0..count).map(|i| {
        let len = unsafe { DragQueryFileW(drop, i, None) } as usize;
        let mut buf = vec![0u16; len + 1];
        let got = unsafe { DragQueryFileW(drop, i, Some(&mut buf)) } as usize;
        PathBuf::from(std::ffi::OsString::from_wide(&buf[..got]))
    }).collect()
}

pub fn clipboard_set_text(text: &str) -> bool {
    let Some(_c) = Clipboard::open() else { return false };
    let bytes: Vec<u8> = text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
    unsafe {
        let _ = EmptyClipboard();
    }
    put(CF_UNICODETEXT.0 as u32, &bytes)
}

pub fn clipboard_text() -> Option<String> {
    let _c = Clipboard::open()?;
    let b = get(CF_UNICODETEXT.0 as u32)?;
    let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    Some(String::from_utf16_lossy(&units))
}


/// Empties the clipboard: a cut is pasted once, as in Explorer.
pub fn clipboard_clear() -> bool {
    let Some(_c) = Clipboard::open() else { return false };
    unsafe { EmptyClipboard() }.is_ok()
}
