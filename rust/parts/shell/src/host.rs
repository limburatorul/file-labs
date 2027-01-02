// Windows integration (Settings.cs, Agent.cs, Program.cs of the WPF app): the default file manager (the Directory and
// Drive verb, Win+E), the start at sign-in, the icon by the clock, one copy per profile, QuickLook's pipe.
use crate::wide;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::OnceLock;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// ---- the registry: whole values by path, no handles kept ----

fn get_str(key: &str, name: &str) -> Option<String> {
    let (k, n) = (wide(key), wide(name));
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut size)) };
    if r != ERROR_SUCCESS { return None; }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

#[derive(Clone, Copy)]
pub enum Hive { User, Machine64, Machine32 }

/// A string value read-only from any hive (an uninstall entry's DisplayIcon, another app's ExePath).
pub fn reg_str(hive: Hive, key: &str, name: &str) -> Option<String> {
    let (k, n) = (wide(key), wide(name));
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let (root, view) = match hive { Hive::User => (HKEY_CURRENT_USER, RRF_RT_REG_SZ), Hive::Machine64 => (HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY), Hive::Machine32 => (HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ | RRF_SUBKEY_WOW6432KEY) };
    let r = unsafe { RegGetValueW(root, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), view, None, Some(buf.as_mut_ptr() as _), Some(&mut size)) };
    if r != ERROR_SUCCESS { return None; }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

fn set_str(key: &str, name: &str, value: &str) {
    let (k, n, v) = (wide(key), wide(name), wide(value));
    unsafe { let _ = RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), REG_SZ.0, Some(v.as_ptr() as _), (v.len() * 2) as u32); }
}

fn del_value(key: &str, name: &str) {
    let (k, n) = (wide(key), wide(name));
    unsafe { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr())); }
}

fn del_tree(key: &str) {
    let k = wide(key);
    unsafe { let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr())); }
}

fn has_key(key: &str) -> bool {
    let k = wide(key);
    let mut h = HKEY::default();
    let ok = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), None, KEY_READ, &mut h) } == ERROR_SUCCESS;
    if ok { unsafe { let _ = RegCloseKey(h); } }
    ok
}

// ---- the default file manager, for this user only; off removes everything it added ----

const VERB: &str = "filelabs";
const WIN_E: &str = "Software\\Classes\\CLSID\\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";
const BACKUP: &str = "Software\\Protagonist Labs\\File Labs\\PreviousDefault";
const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "File Labs";
const OURS: &str = "filelabs.exe"; // any File Labs build, as File Labs 1.0 counted them

pub fn is_default_file_manager() -> bool { is_default_at("") }
fn is_default_at(root: &str) -> bool { get_str(&format!("{root}Software\\Classes\\Directory\\shell"), "").as_deref() == Some(VERB) }

/// Folders and drives opened anywhere (the desktop, Start, other apps) open in this exe; Win+E too when `win_e`.
/// Whatever was the default before (Explorer, the WPF File Labs, another manager) is kept and given back when switched off.
/// File Labs 1.0's Win+E agent value starts this exe hidden at sign-in (`--agent`), so Win+E works from the first press.
pub fn set_default_file_manager(on: bool, exe: &str, win_e: bool) {
    set_default_at("", on, exe, win_e);
    if on { set_str(RUN, "File Labs Agent", &format!("\"{exe}\" --agent")); } else { del_value(RUN, "File Labs Agent"); }
}

fn set_default_at(root: &str, on: bool, exe: &str, win_e: bool) {
    let backup = format!("{root}{BACKUP}");
    for t in ["Directory", "Drive"] {
        let shell = format!("{root}Software\\Classes\\{t}\\shell");
        if on {
            if let Some(prev) = get_str(&shell, "").filter(|p| p != VERB && !p.is_empty()) { set_str(&backup, t, &prev); }
            set_str(&shell, "", VERB);
            set_str(&format!("{shell}\\{VERB}"), "", "Open in File Labs");
            set_str(&format!("{shell}\\{VERB}"), "Icon", exe);
            set_str(&format!("{shell}\\{VERB}\\command"), "", &format!("\"{exe}\" \"%1\""));
        } else {
            if get_str(&shell, "").as_deref() == Some(VERB) {
                // the previous default only while its verb is still there (its app may be gone)
                match get_str(&backup, t).filter(|p| has_key(&format!("{shell}\\{p}"))) { Some(prev) => set_str(&shell, "", &prev), None => del_value(&shell, "") }
            }
            del_tree(&format!("{shell}\\{VERB}"));
            del_value(&backup, t);
        }
    }
    set_win_e_at(root, on && win_e, exe);
}

/// Win+E through the "This PC" launcher key (older Windows; Windows 11 ignores it, the keyboard hook below catches the key).
pub fn set_win_e(on: bool, exe: &str) { set_win_e_at("", on, exe) }

fn set_win_e_at(root: &str, on: bool, exe: &str) {
    let (backup, cmd) = (format!("{root}{BACKUP}"), format!("{root}{WIN_E}\\shell\\opennewwindow\\command"));
    let cur = get_str(&cmd, "");
    let ours = cur.as_deref().is_some_and(|c| c.to_lowercase().contains(OURS));
    if on {
        if let Some(prev) = cur.filter(|c| !c.is_empty() && !ours) {
            set_str(&backup, "WinE", &prev);
            set_str(&backup, "WinEDelegate", &get_str(&cmd, "DelegateExecute").unwrap_or_default());
        }
        set_str(&cmd, "", &format!("\"{exe}\""));
        set_str(&cmd, "DelegateExecute", "");
    } else if ours {
        match get_str(&backup, "WinE") {
            Some(prev) => {
                set_str(&cmd, "", &prev);
                set_str(&cmd, "DelegateExecute", &get_str(&backup, "WinEDelegate").unwrap_or_default());
                del_value(&backup, "WinE"); del_value(&backup, "WinEDelegate");
            }
            None => del_tree(&format!("{root}{WIN_E}\\shell\\opennewwindow")), // only what was added
        }
    }
}

/// Started at sign-in, by the clock. The Run value is the truth.
pub fn starts_with_windows() -> bool { get_str(RUN, RUN_VALUE).is_some() }
pub fn set_start_with_windows(on: bool, exe: &str) {
    if on { set_str(RUN, RUN_VALUE, &format!("\"{exe}\" --tray")); } else { del_value(RUN, RUN_VALUE); }
}

// ---- QuickLook (QL-Win): its own pipe and messages; nothing is started when it is not running ----

pub fn quicklook(message: &str, path: &std::path::Path) -> bool {
    use std::io::Write;
    let Some(sid) = crate::bin::user_sid() else { return false };
    // not running: there is no pipe, and the open fails at once
    let Ok(mut pipe) = std::fs::OpenOptions::new().write(true).open(format!("\\\\.\\pipe\\QuickLook.App.Pipe.{sid}")) else { return false };
    writeln!(pipe, "QuickLook.App.PipeMessages.{message}|{}|", path.display()).is_ok()
}

// ---- the host: a hidden window that owns the icon by the clock, takes the paths later copies hand over, and
// ---- catches Win+E. One per profile: the first copy to make it is the one that runs.

pub enum HostEvent { Show, Open(String), Quit, Install }

static HOOKED: AtomicBool = AtomicBool::new(false);
static HOST: AtomicIsize = AtomicIsize::new(0);
static MAIN: AtomicIsize = AtomicIsize::new(0);
static EVENTS: OnceLock<Box<dyn Fn(HostEvent) + Send + Sync>> = OnceLock::new();
static ICON: AtomicIsize = AtomicIsize::new(0);
static TIP: OnceLock<Vec<u16>> = OnceLock::new();

const WM_TRAY: u32 = WM_APP + 1;
const WM_SET: u32 = WM_APP + 2; // wparam: 1 the icon, 2 the hook; lparam: on
const OPEN: usize = 1;
const QUIT: usize = 2;
const INSTALL: usize = 3;
/// The version of a downloaded update, offered in the icon's menu until it is installed.
static WAITING: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub struct Host;

/// What a start found: another copy runs for this profile and took the folder, or this one runs (with its host, unless
/// Windows refused the hidden window, which costs only the icon, the hand-over and Win+E).
pub enum Start { HandedOver, Running(Option<Host>) }

impl Host {
    /// Starts the host for this profile (`name` is its class), or, when a copy already runs for it, hands it `path`
    /// ("" = only come forward): this copy should then end.
    pub fn start(name: &str, path: &str, icon: &[u8], tip: &str, events: impl Fn(HostEvent) + Send + Sync + 'static) -> Start {
        let class = wide(name);
        if let Ok(other) = unsafe { FindWindowExW(Some(HWND_MESSAGE), None, PCWSTR(class.as_ptr()), PCWSTR::null()) } {
            let data = wide(path);
            let cds = COPYDATASTRUCT { dwData: 0x464C, cbData: (data.len() * 2) as u32, lpData: data.as_ptr() as _ };
            unsafe {
                let _ = AllowSetForegroundWindow(u32::MAX); // the running copy may come to the front
                SendMessageW(other, WM_COPYDATA, None, Some(LPARAM(&cds as *const _ as isize)));
            }
            return Start::HandedOver;
        }
        let _ = EVENTS.set(Box::new(events));
        ICON.store(icon_from_ico(icon, 16), Ordering::Relaxed);
        let _ = TIP.set(wide(tip));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let inst = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
            let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst.unwrap_or_default(), lpszClassName: PCWSTR(class.as_ptr()), ..Default::default() };
            RegisterClassW(&wc);
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), PCWSTR(class.as_ptr()), PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, inst, None);
            let _ = tx.send(h.as_ref().map(|h| h.0 as isize).unwrap_or(0));
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() { let _ = TranslateMessage(&msg); DispatchMessageW(&msg); }
        });
        let h = rx.recv().unwrap_or(0);
        if h == 0 { return Start::Running(None); }
        HOST.store(h, Ordering::Relaxed);
        Start::Running(Some(Host))
    }

    /// The app's own window: shown and brought forward when the icon is clicked, Win+E is pressed or a copy hands over.
    pub fn set_window(&self, hwnd: isize) { MAIN.store(hwnd, Ordering::Relaxed); }
    pub fn tray(&self, on: bool) { post(WM_SET, 1, on as isize); }
    pub fn tray_install(&self, version: Option<&str>) { *WAITING.lock().unwrap_or_else(|e| e.into_inner()) = version.map(str::to_string); }
    /// Win+E caught while this copy runs (it is the default file manager and keeps Win+E).
    pub fn hook_win_e(&self, on: bool) { post(WM_SET, 2, on as isize); }
}

fn post(msg: u32, w: usize, l: isize) {
    let h = HOST.load(Ordering::Relaxed);
    if h != 0 { unsafe { let _ = PostMessageW(Some(HWND(h as _)), msg, WPARAM(w), LPARAM(l)); } }
}

fn emit(e: HostEvent) { if let Some(f) = EVENTS.get() { f(e); } }

/// The app's window back on screen and in front (it may be hidden by the clock or minimized).
pub fn show_window(hwnd: isize) {
    if hwnd == 0 { return; }
    let h = HWND(hwnd as _);
    unsafe {
        let _ = ShowWindow(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
        // on top and back: Windows lets a window come forward this way when SetForegroundWindow alone is refused
        let flags = SWP_NOMOVE | SWP_NOSIZE;
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        let _ = SetWindowPos(h, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
        let _ = SetForegroundWindow(h);
    }
}

pub fn is_window_visible(hwnd: isize) -> bool { hwnd != 0 && unsafe { IsWindowVisible(HWND(hwnd as _)) }.as_bool() }

pub fn is_minimized(hwnd: isize) -> bool { hwnd != 0 && unsafe { IsIconic(HWND(hwnd as _)) }.as_bool() }

pub fn hide_window(hwnd: isize) { if hwnd != 0 { unsafe { let _ = ShowWindow(HWND(hwnd as _), SW_HIDE); } } }

fn forward() { show_window(MAIN.load(Ordering::Relaxed)); emit(HostEvent::Show); }

unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COPYDATA => {
            let cds = &*(lp.0 as *const COPYDATASTRUCT);
            let words = std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2);
            let path = String::from_utf16_lossy(words).trim_end_matches('\0').to_string();
            if path == "--tray" { return LRESULT(1); } // started at sign-in while it already runs: nothing to show
            forward();
            if !path.is_empty() { emit(HostEvent::Open(path)); }
            LRESULT(1)
        }
        WM_SET => {
            match (wp.0, lp.0 != 0) {
                (1, on) => tray_icon(h, on),
                (2, true) if !HOOKED.load(Ordering::Relaxed) => {
                    if let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0)), 0) {
                        HOOK.store(hook.0 as isize, Ordering::Relaxed);
                        HOOKED.store(true, Ordering::Relaxed);
                    }
                }
                (2, false) if HOOKED.swap(false, Ordering::Relaxed) => { let _ = UnhookWindowsHookEx(HHOOK(HOOK.load(Ordering::Relaxed) as _)); }
                _ => {}
            }
            LRESULT(0)
        }
        WM_TRAY => {
            match (lp.0 as u32) & 0xFFFF {
                WM_LBUTTONUP => forward(),
                WM_RBUTTONUP => {
                    // Windows' own small menu: the window back, or really quit
                    let Ok(menu) = CreatePopupMenu() else { return LRESULT(0) };
                    let _ = AppendMenuW(menu, MF_STRING, OPEN, windows::core::w!("Open File Labs"));
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                    if let Some(v) = WAITING.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                        let text = wide(&format!("Install version {v}"));
                        let _ = AppendMenuW(menu, MF_STRING, INSTALL, PCWSTR(text.as_ptr()));
                        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                    }
                    let _ = AppendMenuW(menu, MF_STRING, QUIT, windows::core::w!("Quit"));
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    let _ = SetForegroundWindow(h); // without it the menu stays open after a click elsewhere
                    // dark or light with the taskbar it opens from, for this menu only
                    crate::menu_mode(Some(taskbar_light()));
                    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, pt.x, pt.y, None, h, None).0 as usize;
                    crate::menu_mode(None);
                    let _ = DestroyMenu(menu);
                    match pick { OPEN => forward(), INSTALL => { forward(); emit(HostEvent::Install) } QUIT => emit(HostEvent::Quit), _ => {} }
                }
                _ => {}
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

unsafe fn tray_icon(h: HWND, on: bool) {
    let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, ..Default::default() };
    if !on { let _ = Shell_NotifyIconW(NIM_DELETE, &nid); return; }
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = HICON(ICON.load(Ordering::Relaxed) as _);
    if let Some(tip) = TIP.get() { for (d, s) in nid.szTip.iter_mut().zip(tip.iter().take(127)) { *d = *s; } }
    if !Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() { let _ = Shell_NotifyIconW(NIM_ADD, &nid); }
}

/// The image of this size from an .ico file's bytes (its own PNG or bitmap), as an icon handle; 0 when there is none.
fn icon_from_ico(ico: &[u8], size: u32) -> isize {
    let count = ico.get(4..6).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).unwrap_or(0);
    let entries: Vec<(u32, usize, usize)> = (0..count).filter_map(|i| {
        let e = ico.get(6 + i * 16..6 + i * 16 + 16)?;
        let w = if e[0] == 0 { 256 } else { e[0] as u32 };
        let len = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let at = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        Some((w, at, len))
    }).collect();
    // the exact size, else the smallest bigger one (Windows scales it down)
    let pick = entries.iter().filter(|e| e.0 >= size).min_by_key(|e| e.0).or_else(|| entries.iter().max_by_key(|e| e.0));
    let Some(&(_, at, len)) = pick else { return 0 };
    let Some(bits) = ico.get(at..at + len) else { return 0 };
    unsafe { CreateIconFromResourceEx(bits, true, 0x30000, size as i32, size as i32, LR_DEFAULTCOLOR) }.map(|h| h.0 as isize).unwrap_or(0)
}

// ---- Win+E: a low-level keyboard hook on the host's thread, as the WPF app's agent does ----

static HOOK: AtomicIsize = AtomicIsize::new(0);
static SWALLOW_UP: AtomicBool = AtomicBool::new(false);

fn held(vk: u16) -> bool { (unsafe { GetAsyncKeyState(vk as i32) }) < 0 }

unsafe extern "system" fn key_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        let down = wp.0 as u32 == WM_KEYDOWN || wp.0 as u32 == WM_SYSKEYDOWN;
        if k.vkCode == 0x45 && down && (held(0x5B) || held(0x5C)) && !held(0x11) && !held(0x12) && !held(0x10) {
            // Swallowing E leaves Windows seeing a lone Win press, which opens Start on release: an unassigned key
            // in between tells it Win was used as a modifier
            keybd_event(0xE8, 0, KEYBD_EVENT_FLAGS(0), 0);
            keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
            SWALLOW_UP.store(true, Ordering::Relaxed);
            let _ = AllowSetForegroundWindow(u32::MAX);
            std::thread::spawn(forward); // off the hook's thread: Windows drops a hook that is slow to answer
            return LRESULT(1);
        }
        if k.vkCode == 0x45 && !down && SWALLOW_UP.swap(false, Ordering::Relaxed) { return LRESULT(1); }
    }
    CallNextHookEx(None, code, wp, lp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_file_manager_round_trip() {
        let root = "Software\\ProtagonistLabs-RsTest\\";
        del_tree("Software\\ProtagonistLabs-RsTest");
        let dir = format!("{root}Software\\Classes\\Directory\\shell");
        set_str(&dir, "", "otherfm");
        set_str(&format!("{dir}\\otherfm\\command"), "", "other.exe \"%1\"");
        let cmd = format!("{root}{WIN_E}\\shell\\opennewwindow\\command");
        set_str(&cmd, "", "\"C:\\Tools\\Commander.exe\"");

        set_default_at(root, true, "C:\\x\\FileLabs.exe", true);
        assert!(is_default_at(root));
        assert_eq!(get_str(&format!("{dir}\\{VERB}\\command"), "").as_deref(), Some("\"C:\\x\\FileLabs.exe\" \"%1\""));
        assert_eq!(get_str(&cmd, "").as_deref(), Some("\"C:\\x\\FileLabs.exe\""));
        set_default_at(root, true, "C:\\x\\FileLabs.exe", true); // twice: the backup must still be the other app
        assert_eq!(get_str(&format!("{root}{BACKUP}"), "Directory").as_deref(), Some("otherfm"));

        set_default_at(root, false, "C:\\x\\FileLabs.exe", true);
        assert!(!is_default_at(root));
        assert_eq!(get_str(&dir, "").as_deref(), Some("otherfm"));
        assert!(!has_key(&format!("{dir}\\{VERB}")));
        assert_eq!(get_str(&cmd, "").as_deref(), Some("\"C:\\Tools\\Commander.exe\""));
        // a Win+E left by File Labs 1.0 (another FileLabs.exe) is ours: never kept as the one to give back
        set_str(&cmd, "", "\"C:\\Program Files\\ProtagonistLabs\\File Labs\\FileLabs.exe\"");
        set_default_at(root, true, "C:\\x\\FileLabs.exe", true);
        set_default_at(root, false, "C:\\x\\FileLabs.exe", true);
        assert_eq!(get_str(&cmd, ""), None);
        // Drive had no default before: none is left
        assert_eq!(get_str(&format!("{root}Software\\Classes\\Drive\\shell"), ""), None);
        del_tree("Software\\ProtagonistLabs-RsTest");
    }

    #[test]
    fn icon_from_the_app_ico() {
        assert_ne!(icon_from_ico(include_bytes!("../../../assets/app.ico"), 16), 0);
        assert_eq!(icon_from_ico(&[0, 0, 1, 0, 0, 0], 16), 0);
    }
}

/// The main window keeps its style without WS_SYSMENU: winit sets the style again on every change of state, and
/// with the system-menu style back Windows draws its caption buttons, faintly, behind File Labs' own.
static MAX_BUTTON: [std::sync::atomic::AtomicI32; 4] = [const { std::sync::atomic::AtomicI32::new(0) }; 4];
static MAX_HOT: AtomicBool = AtomicBool::new(false);

/// Where the app draws its maximize button, in the window's pixels (all 0: none drawn). Over it the window answers
/// Windows as its maximize button, so Windows 11 shows its snap layouts there.
pub fn set_max_button(l: i32, t: i32, r: i32, b: i32) { for (a, v) in MAX_BUTTON.iter().zip([l, t, r, b]) { a.store(v, Ordering::Relaxed); } }
static ENDING: AtomicBool = AtomicBool::new(false);
/// Windows is signing out or shutting down: the app quits for real (not to the tray) and saves on the way.
pub fn session_ending() -> bool { ENDING.load(Ordering::Relaxed) }

static NAV: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// Back (1) or Forward (2) asked for by a Browser Back/Forward key or app command since the last call, else 0.
/// Mice without a driver and multimedia keyboards send these, not the side-button clicks winit reports.
pub fn take_nav() -> i32 { NAV.swap(0, Ordering::Relaxed) }

/// The mouse is over the maximize button (Windows, not the app, has the mouse there).
pub fn max_button_hot() -> bool { MAX_HOT.load(Ordering::Relaxed) }

pub fn keep_without_system_menu(h: isize) {
    unsafe extern "system" fn strip(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
        const HTMAXBUTTON: usize = 9;
        match msg {
            WM_STYLECHANGING if wp.0 as i32 == GWL_STYLE.0 => {
                let s = &mut *(lp.0 as *mut STYLESTRUCT);
                s.styleNew &= !WS_SYSMENU.0;
            }
            WM_NCHITTEST if h.0 as isize == MAIN.load(Ordering::Relaxed) => { // the app's other windows have their own buttons
                let r: Vec<i32> = MAX_BUTTON.iter().map(|a| a.load(Ordering::Relaxed)).collect();
                if r[2] > r[0] {
                    let mut pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(h, &mut pt);
                    if pt.x >= r[0] && pt.x < r[2] && pt.y >= r[1] && pt.y < r[3] { return LRESULT(HTMAXBUTTON as isize); }
                }
            }
            WM_NCMOUSEMOVE => {
                let hot = wp.0 == HTMAXBUTTON;
                if hot != MAX_HOT.swap(hot, Ordering::Relaxed) {
                    if hot { let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: h, dwHoverTime: 0 }; let _ = TrackMouseEvent(&mut t); }
                    let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(h), None, false);
                }
            }
            WM_NCMOUSELEAVE | WM_MOUSEMOVE => if MAX_HOT.swap(false, Ordering::Relaxed) { let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(h), None, false); },
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wp.0 == HTMAXBUTTON => return LRESULT(0),
            // answered here, so Windows does not turn the key into an app command and count it twice
            WM_KEYDOWN | WM_APPCOMMAND if h.0 as isize == MAIN.load(Ordering::Relaxed) => {
                let nav = if msg == WM_KEYDOWN { match wp.0 as u16 { 0xA6 => 1, 0xA7 => 2, _ => 0 } } // VK_BROWSER_BACK, VK_BROWSER_FORWARD
                    else { match (lp.0 >> 16) & 0xFFF { 1 => 1, 2 => 2, _ => 0 } }; // APPCOMMAND_BROWSER_BACKWARD, _FORWARD
                if nav != 0 {
                    NAV.store(nav, Ordering::Relaxed);
                    let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(h), None, false);
                    return LRESULT((msg == WM_APPCOMMAND) as isize);
                }
            }
            // winit answers any change of a Windows setting by putting the window back in Windows' own light or dark, and the
            // glass behind a light theme turned dark grey until the theme was picked again: the theme's own is kept
            WM_SETTINGCHANGE => {
                #[link(name = "dwmapi")]
                extern "system" {
                    fn DwmGetWindowAttribute(h: isize, attr: u32, value: *mut u32, size: u32) -> i32;
                    fn DwmSetWindowAttribute(h: isize, attr: u32, value: *const u32, size: u32) -> i32;
                }
                let mut dark = 0u32;
                let known = DwmGetWindowAttribute(h.0 as isize, 20, &mut dark, 4) == 0; // DWMWA_USE_IMMERSIVE_DARK_MODE
                let r = DefSubclassProc(h, msg, wp, lp);
                if known { DwmSetWindowAttribute(h.0 as isize, 20, &dark, 4); }
                return r;
            }
            // signing out: a close of our own goes in the queue now, ahead of the end, so settings and tabs are saved
            WM_QUERYENDSESSION => if h.0 as isize == MAIN.load(Ordering::Relaxed) && !ENDING.swap(true, Ordering::Relaxed) { let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)); },
            WM_NCLBUTTONUP if wp.0 == HTMAXBUTTON => {
                let _ = ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
                return LRESULT(0);
            }
            _ => {}
        }
        unsafe { DefSubclassProc(h, msg, wp, lp) }
    }
    unsafe {
        let _ = SetWindowSubclass(crate::hwnd(h), Some(strip), 0x5359_534D, 0);
        let style = GetWindowLongPtrW(crate::hwnd(h), GWL_STYLE);
        SetWindowLongPtrW(crate::hwnd(h), GWL_STYLE, style & !(WS_SYSMENU.0 as isize));
    }
}

// ---- File Labs' own windows: who they belong to ----

/// The taskbar's light or dark (Windows mode, not the apps').
fn taskbar_light() -> bool {
    let (k, n) = (wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), wide("SystemUsesLightTheme"));
    let (mut v, mut size) = (0u32, 4u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as _), Some(&mut size)) };
    r == ERROR_SUCCESS && v != 0
}

/// A question stays over the window that asked it.
pub fn set_owner(h: isize, owner: isize) {
    if h != 0 && owner != 0 { unsafe { SetWindowLongPtrW(crate::hwnd(h), GWLP_HWNDPARENT, owner); } }
}
