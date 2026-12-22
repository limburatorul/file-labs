//! Watches the folder on screen (ReadDirectoryChangesW) and asks for a refresh when something in it changes.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::pane::{wide, Bg, Msg};

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(name: *const u16, access: u32, share: u32, security: *const core::ffi::c_void, disposition: u32, flags: u32, template: isize) -> isize;
    fn ReadDirectoryChangesW(dir: isize, buffer: *mut u8, len: u32, subtree: i32, filter: u32, returned: *mut u32, overlapped: *mut core::ffi::c_void, routine: *const core::ffi::c_void) -> i32;
    fn CancelIoEx(handle: isize, overlapped: *const core::ffi::c_void) -> i32;
    fn CloseHandle(handle: isize) -> i32;
}

const AGAIN: Duration = Duration::from_secs(5);

pub struct Watcher { handle: Arc<Mutex<isize>>, stop: Arc<AtomicBool>, pub dir: String } // the handle is 0 while the folder isn't open

impl Watcher {
    /// `stamp`: the folder's own time when the rows on screen were read. The folder is opened on the thread (a network
    /// one may take its time) and, once it was being watched, opened again whenever the connection to it is lost.
    pub fn start(dir: &str, stamp: i64, side: usize, bg: &Bg) -> Watcher {
        let (handle, stop) = (Arc::new(Mutex::new(0)), Arc::new(AtomicBool::new(false)));
        let (handle2, stop2, bg, dir2) = (handle.clone(), stop.clone(), bg.clone(), dir.to_string());
        std::thread::spawn(move || {
            let changed = || bg.send(Msg::Changed { side, dir: dir2.clone() });
            let mut buf = vec![0u8; 16 * 1024];
            let mut watched = false; // it worked once: from then on a failure is a lost connection, not a folder that can't be watched
            loop {
                // FILE_LIST_DIRECTORY, shared for everything, FILE_FLAG_BACKUP_SEMANTICS (needed to open a folder)
                let h = unsafe { CreateFileW(wide(&dir2).as_ptr(), 0x1, 0x7, std::ptr::null(), 3, 0x0200_0000, 0) };
                if h != -1 && h != 0 {
                    *handle2.lock().unwrap() = h;
                    // back after a break, or changed between the reading and now: read again
                    if !stop2.load(Relaxed) && (watched || crate::entry::dir_stamp(&dir2) != stamp) { changed(); }
                    while !stop2.load(Relaxed) {
                        let (mut got, t) = (0u32, Instant::now());
                        // names, folder names, size, last write
                        let ok = unsafe { ReadDirectoryChangesW(h, buf.as_mut_ptr(), buf.len() as u32, 0, 0x1 | 0x2 | 0x8 | 0x10, &mut got, std::ptr::null_mut(), std::ptr::null()) } != 0;
                        watched |= ok || t.elapsed().as_secs() >= 1;
                        if !ok || stop2.load(Relaxed) { break; }
                        // a burst (a copy landing, a build) is one refresh: wait for it to go quiet, as far as 400 ms allows
                        std::thread::sleep(Duration::from_millis(400));
                        if !stop2.load(Relaxed) { changed(); }
                    }
                    let mut held = handle2.lock().unwrap(); // closed under the lock: Drop never cancels on a closed handle
                    *held = 0;
                    unsafe { CloseHandle(h) };
                }
                if !watched { return; }
                let t = Instant::now();
                while t.elapsed() < AGAIN { if stop2.load(Relaxed) { return; } std::thread::sleep(Duration::from_millis(200)); }
            }
        });
        Watcher { handle, stop, dir: dir.to_string() }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        // ponytail: if the thread is between two reads this cancels nothing and it ends at the folder's next change
        let h = self.handle.lock().unwrap();
        if *h != 0 { unsafe { CancelIoEx(*h, std::ptr::null()) }; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watches_again_after_the_folder_was_lost() {
        let dir = std::env::temp_dir().join(format!("flr-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let path = dir.to_string_lossy().into_owned();
        let w = Watcher::start(&path, crate::entry::dir_stamp(&path), 0, &Bg { tx, ctx: Default::default() });
        let told = |secs: u64| rx.recv_timeout(Duration::from_secs(secs)).is_ok();
        std::thread::sleep(Duration::from_millis(300));
        assert!(rx.try_recv().is_err(), "nothing changed yet");
        std::fs::write(dir.join("a"), "a").unwrap();
        assert!(told(3), "a new file");
        std::fs::remove_dir_all(&dir).unwrap();
        while told(1) {} // what the deletion itself says
        std::fs::create_dir_all(&dir).unwrap();
        assert!(told(8), "the folder is back");
        std::fs::write(dir.join("b"), "b").unwrap();
        assert!(told(3), "and watched as before");
        drop(w);
        // changed between the reading of the rows and the watching
        let (tx, rx) = std::sync::mpsc::channel();
        let _w = Watcher::start(&path, 1, 0, &Bg { tx, ctx: Default::default() });
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
