//! Windows shell interop for the Rust port of File Labs: icons, Recycle Bin, Windows' own menus,
//! clipboard, shortcuts, drives. Every function that touches the shell wants a thread that called
//! `com_init_sta()`.

mod bin;
mod glyphs;
mod clip;
mod host;
mod img;
mod menu;
mod sys;
mod preview;

pub use bin::*;
pub use glyphs::*;
pub use clip::*;
pub use host::*;
pub use img::*;
pub use menu::*;
pub use sys::*;
pub use preview::*;

use std::path::Path;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::SHParseDisplayName;

/// Straight (not premultiplied) RGBA, top row first.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Call once on each thread that uses the shell functions. OleInitialize is STA COM plus what drag and drop needs.
pub fn com_init_sta() {
    // fails with RPC_E_CHANGED_MODE when the thread is already MTA: nothing to do then
    unsafe {
        let _ = windows::Win32::System::Ole::OleInitialize(None);
    }
}

pub(crate) fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

pub(crate) fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

/// An absolute item ID list from the shell, freed on drop.
pub(crate) struct Pidl(pub *mut ITEMIDLIST);

impl Pidl {
    pub fn parse(path: &Path) -> Option<Pidl> {
        let w = wide(path);
        let mut p = std::ptr::null_mut();
        unsafe { SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut p, 0, None).ok()? };
        Some(Pidl(p))
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0 as *const _)) }
    }
}

/// "X:\" for a path on a lettered drive (also behind \\?\), else None.
pub(crate) fn drive_root(path: &Path) -> Option<String> {
    use std::path::{Component, Prefix};
    match path.components().next()? {
        Component::Prefix(p) => match p.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => Some(format!("{}:\\", d as char)),
            _ => None,
        },
        _ => None,
    }
}

/// While alive, an unready drive (empty card reader) fails instead of asking for a disk.
pub(crate) struct NoDriveDialogs(windows::Win32::System::Diagnostics::Debug::THREAD_ERROR_MODE);

impl NoDriveDialogs {
    pub fn new() -> Self {
        use windows::Win32::System::Diagnostics::Debug::*;
        let mut old = THREAD_ERROR_MODE(0);
        unsafe {
            let _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut old));
        }
        NoDriveDialogs(old)
    }
}

impl Drop for NoDriveDialogs {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::System::Diagnostics::Debug::SetThreadErrorMode(self.0, None);
        }
    }
}
