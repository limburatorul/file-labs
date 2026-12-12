//! Watches the folder on screen (ReadDirectoryChangesW) and asks for a refresh when something in it changes.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

use crate::pane::{wide, Bg, Msg};

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(name: *const u16, access: u32, share: u32, security: *const core::ffi::c_void, disposition: u32, flags: u32, template: isize) -> isize;
    fn ReadDirectoryChangesW(dir: isize, buffer: *mut u8, len: u32, subtree: i32, filter: u32, returned: *mut u32, overlapped: *mut core::ffi::c_void, routine: *const core::ffi::c_void) -> i32;
    fn CancelIoEx(handle: isize, overlapped: *const core::ffi::c_void) -> i32;
    fn CloseHandle(handle: isize) -> i32;
}

pub struct Watcher { handle: isize, stop: Arc<AtomicBool>, pub dir: String }

impl Watcher {
    pub fn start(dir: &str, side: usize, bg: &Bg) -> Option<Watcher> {
        // FILE_LIST_DIRECTORY, shared for everything, FILE_FLAG_BACKUP_SEMANTICS (needed to open a folder)
        let handle = unsafe { CreateFileW(wide(dir).as_ptr(), 0x1, 0x7, std::ptr::null(), 3, 0x0200_0000, 0) };
        if handle == -1 || handle == 0 { return None; }
        let stop = Arc::new(AtomicBool::new(false));
        let (stop2, bg, dir2) = (stop.clone(), bg.clone(), dir.to_string());
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                let mut got = 0u32;
                // names, folder names, size, last write
                let ok = unsafe { ReadDirectoryChangesW(handle, buf.as_mut_ptr(), buf.len() as u32, 0, 0x1 | 0x2 | 0x8 | 0x10, &mut got, std::ptr::null_mut(), std::ptr::null()) };
                if ok == 0 || stop2.load(Relaxed) { break; }
                // a burst (a copy landing, a build) is one refresh: wait for it to go quiet, as far as 400 ms allows
                std::thread::sleep(std::time::Duration::from_millis(400));
                if stop2.load(Relaxed) { break; }
                bg.send(Msg::Changed { side, dir: dir2.clone() });
            }
            unsafe { CloseHandle(handle) };
        });
        Some(Watcher { handle, stop, dir: dir.to_string() })
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        // ponytail: if the thread is between two reads this cancels nothing and it ends at the folder's next change
        unsafe { CancelIoEx(self.handle, std::ptr::null()) };
    }
}
