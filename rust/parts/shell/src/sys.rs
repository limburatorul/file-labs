// Shortcuts, launching, drives, known folders, network shares (FileOps.cs, PaneView.xaml.cs, MainWindow.xaml.cs).
use crate::{drive_root, wide, NoDriveDialogs};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows::core::{w, Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::NetworkManagement::NetManagement::*;
use windows::Win32::NetworkManagement::WNet::WNetGetConnectionW;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub(crate) const REMOVABLE: u32 = 2;
pub(crate) const FIXED: u32 = 3;
const REMOTE: u32 = 4;
const CDROM: u32 = 5;

/// What a shortcut points at, and whether that is a folder. None when it is not a readable shortcut,
/// or points at nothing on disk. A network target is not probed (a server that is off answers after
/// 21 s): whether it is a folder comes from the shortcut itself, recorded when it was made.
pub fn shortcut_target(lnk: &Path) -> Option<(PathBuf, bool)> {
    if !lnk.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
        return None;
    }
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        let name = wide(lnk);
        file.Load(PCWSTR(name.as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024]; // stays empty for a shortcut to something that is not a file (Control Panel...)
        let mut found = WIN32_FIND_DATAW::default();
        link.GetPath(&mut buf, &mut found, 0).ok()?;
        let end = buf.iter().position(|&c| c == 0)?;
        if end == 0 {
            return None;
        }
        let target = PathBuf::from(String::from_utf16_lossy(&buf[..end]));
        if is_remote(&target) {
            return Some((target, found.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0));
        }
        let dir = std::fs::metadata(&target).ok()?.is_dir();
        Some((target, dir))
    }
}

/// A shortcut at `lnk` to `target`, working in the target folder (or the file's folder).
pub fn create_shortcut(target: &Path, lnk: &Path) -> Result<(), String> {
    let work = if target.is_dir() { target } else { target.parent().unwrap_or(target) };
    let (t, d, l) = (wide(target), wide(work), wide(lnk));
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message())?;
        link.SetPath(PCWSTR(t.as_ptr())).map_err(|e| e.message())?;
        link.SetWorkingDirectory(PCWSTR(d.as_ptr())).map_err(|e| e.message())?;
        let file: IPersistFile = link.cast().map_err(|e| e.message())?;
        file.Save(PCWSTR(l.as_ptr()), true).map_err(|e| e.message())
    }
}

fn launched(h: HINSTANCE) -> bool {
    h.0 as isize > 32
}

/// As a double-click: the default program, or the folder in Explorer. A program starts in the file's own folder,
/// as Explorer starts it (a tool that reads files beside itself finds them).
pub fn open(path: &Path) -> bool {
    let p = wide(path);
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).map(wide);
    let dir = dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr()));
    launched(unsafe { ShellExecuteW(None, w!("open"), PCWSTR(p.as_ptr()), PCWSTR::null(), dir, SW_SHOWNORMAL) })
}

fn handler_list(path: &Path) -> Vec<IAssocHandler> {
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    if ext.is_empty() { return vec![]; }
    let w = wide(Path::new(&ext));
    let mut out = vec![];
    unsafe {
        let Ok(list) = SHAssocEnumHandlers(PCWSTR(w.as_ptr()), ASSOC_FILTER_RECOMMENDED) else { return out };
        loop {
            let mut one = [None];
            let mut got = 0;
            if list.Next(&mut one, Some(&mut got)).is_err() || got == 0 { break; }
            if let Some(h) = one[0].take() { out.push(h); }
        }
    }
    out
}

/// The programs Windows recommends for this file's type, by name, for "Open with" (the default first).
pub fn open_with_names(path: &Path) -> Vec<String> {
    handler_list(path).iter().filter_map(|h| unsafe { h.GetUIName().ok().map(|n| { let s = n.to_string().unwrap_or_default(); CoTaskMemFree(Some(n.0 as _)); s }) }).collect()
}

/// Opens the file with the `n`th program of `open_with_names`.
pub fn open_with_program(path: &Path, n: usize) -> bool {
    let Some(h) = handler_list(path).into_iter().nth(n) else { return false };
    let w = wide(path);
    unsafe {
        let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w.as_ptr()), None) else { return false };
        let Ok(data) = item.BindToHandler::<_, windows::Win32::System::Com::IDataObject>(None, &BHID_DataObject) else { return false };
        h.Invoke(&data).is_ok()
    }
}

/// Windows' own Map network drive and Disconnect network drive dialogs.
pub fn map_network_drive(h: isize, disconnect: bool) {
    use windows::Win32::NetworkManagement::WNet::{WNetConnectionDialog, WNetDisconnectDialog};
    unsafe {
        let _ = if disconnect { WNetDisconnectDialog(Some(crate::hwnd(h)), 1) } else { WNetConnectionDialog(crate::hwnd(h), 1) };
    }
}

/// Windows' "Open with" chooser.
pub fn open_with(h: isize, path: &Path) {
    let p = wide(path);
    let info = OPENASINFO { pcszFile: PCWSTR(p.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_EXEC | OAIF_ALLOW_REGISTRATION };
    unsafe {
        let _ = SHOpenWithDialog(Some(crate::hwnd(h)), &info);
    }
}

/// False when the UAC prompt was declined.
pub fn run_as_admin(path: &Path) -> bool {
    let (p, d) = (wide(path), wide(path.parent().unwrap_or(path)));
    launched(unsafe { ShellExecuteW(None, w!("runas"), PCWSTR(p.as_ptr()), PCWSTR::null(), PCWSTR(d.as_ptr()), SW_SHOWNORMAL) })
}

/// Explorer on purpose, with the item selected.
pub fn show_in_explorer(path: &Path) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

/// Windows Terminal here, or PowerShell where it is not installed.
pub fn terminal_here(dir: &Path) {
    let mut d = dir.to_string_lossy().into_owned();
    if d.ends_with('\\') {
        d.push('\\'); // a lone backslash before the closing quote would escape it
    }
    let (args, w) = (wide(format!("-d \"{d}\"")), wide(dir));
    let ok = launched(unsafe { ShellExecuteW(None, w!("open"), w!("wt.exe"), PCWSTR(args.as_ptr()), PCWSTR::null(), SW_SHOWNORMAL) });
    if !ok {
        unsafe { ShellExecuteW(None, w!("open"), w!("powershell.exe"), PCWSTR::null(), PCWSTR(w.as_ptr()), SW_SHOWNORMAL) };
    }
}

/// Puts `tmp` in the place of `dst` in one step (ReplaceFile: `dst` keeps its attributes and permissions); a new file
/// is simply renamed into place. A save cut short leaves the old file whole.
pub fn replace_file(tmp: &Path, dst: &Path) -> std::io::Result<()> {
    if !dst.exists() { return std::fs::rename(tmp, dst); }
    let (t, d) = (wide(tmp), wide(dst));
    unsafe { ReplaceFileW(PCWSTR(d.as_ptr()), PCWSTR(t.as_ptr()), PCWSTR::null(), REPLACE_FILE_FLAGS(0), None, None) }.map_err(|e| std::io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
}

/// Copies `from` over `to` with administrator rights (Windows asks first); waits for it. False when declined or failed.
pub fn copy_elevated(from: &Path, to: &Path) -> bool {
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    let args = wide(format!("/c copy /y \"{}\" \"{}\"", from.display(), to.display()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: w!("cmd.exe"),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: 0, // SW_HIDE
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut info).is_err() || info.hProcess.is_invalid() { return false; }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = windows::Win32::Foundation::CloseHandle(info.hProcess);
        code == 0
    }
}

/// Windows mounts the image as Explorer's Mount does: its class's own "mount" verb (the extension's
/// default program may be another one, here .vhd belonged to VirtualBox). False when it didn't start.
pub fn mount_image(path: &Path) -> bool {
    let vhd = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("vhd") || e.eq_ignore_ascii_case("vhdx"));
    let p = wide(path);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_CLASSNAME,
        lpVerb: w!("mount"),
        lpFile: PCWSTR(p.as_ptr()),
        lpClass: if vhd { w!("Windows.VhdFile") } else { w!("Windows.IsoFile") },
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }.is_ok()
}

pub struct Drive {
    pub root: PathBuf,
    /// The volume label, empty when there is none.
    pub label: String,
    /// A network drive's share, "\\server\share"; empty for the rest.
    pub unc: String,
    pub kind: DriveKind,
    pub total: u64,
    pub free: u64,
    pub ready: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    CdRom,
    Other,
}

/// ("X:\", GetDriveType) of every drive letter in use.
pub(crate) fn logical_drives() -> Vec<(String, u32)> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26)
        .filter(|i| mask >> i & 1 == 1)
        .map(|i| format!("{}:\\", (b'A' + i as u8) as char))
        .map(|root| {
            let t = unsafe { GetDriveTypeW(PCWSTR(wide(&root).as_ptr())) };
            (root, t)
        })
        .collect()
}

fn utf16(buf: &[u16]) -> String {
    String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())])
}

/// Every drive letter. One that isn't ready (an empty card reader) is listed without asking it more.
pub fn drives() -> Vec<Drive> {
    let _quiet = NoDriveDialogs::new();
    logical_drives()
        .into_iter()
        .map(|(root, t)| {
            let kind = match t {
                FIXED => DriveKind::Fixed,
                REMOVABLE => DriveKind::Removable,
                REMOTE => DriveKind::Network,
                CDROM => DriveKind::CdRom,
                _ => DriveKind::Other,
            };
            let r = wide(&root);
            let (mut free, mut total) = (0u64, 0u64);
            let ready = unsafe { GetDiskFreeSpaceExW(PCWSTR(r.as_ptr()), Some(&mut free), Some(&mut total), None) }.is_ok();
            let mut label = String::new();
            if ready {
                let mut name = [0u16; 261];
                if unsafe { GetVolumeInformationW(PCWSTR(r.as_ptr()), Some(&mut name), None, None, None, None) }.is_ok() {
                    label = utf16(&name);
                }
            }
            let mut unc = String::new();
            if kind == DriveKind::Network {
                let local = wide(&root[..2]);
                let mut remote = [0u16; 512];
                let mut len = remote.len() as u32;
                if unsafe { WNetGetConnectionW(PCWSTR(local.as_ptr()), Some(PWSTR(remote.as_mut_ptr())), &mut len) }.0 == 0 {
                    unc = utf16(&remote);
                }
            }
            Drive { root: PathBuf::from(root), label, unc, kind, total, free, ready }
        })
        .collect()
}

pub struct Place {
    pub name: String,
    pub path: PathBuf,
}

/// Home, Desktop, Documents, Downloads, Pictures, Music, Videos: the known folders, so a moved Documents
/// is found. Those that don't exist are left out.
pub fn favorites() -> Vec<Place> {
    let known = [
        ("Home", &FOLDERID_Profile),
        ("Desktop", &FOLDERID_Desktop),
        ("Documents", &FOLDERID_Documents),
        ("Downloads", &FOLDERID_Downloads),
        ("Pictures", &FOLDERID_Pictures),
        ("Music", &FOLDERID_Music),
        ("Videos", &FOLDERID_Videos),
    ];
    known
        .into_iter()
        .filter_map(|(name, id)| unsafe {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let path = PathBuf::from(p.to_string().ok()?);
            CoTaskMemFree(Some(p.0 as *const c_void));
            path.is_dir().then(|| Place { name: name.into(), path })
        })
        .collect()
}

/// Windows' Settings → Accessibility → Animation effects: off means the app holds its own still too.
pub fn client_animation() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
    let mut on = windows::core::BOOL(1);
    unsafe { let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); }
    on.as_bool()
}

/// The disk shares of `\\server` (no admin shares like C$), or None when it can't be reached.
pub fn net_shares(server: &str) -> Option<Vec<String>> {
    let s = wide(server);
    let mut buf: *mut u8 = std::ptr::null_mut();
    let (mut read, mut total) = (0u32, 0u32);
    unsafe {
        if NetShareEnum(PCWSTR(s.as_ptr()), 1, &mut buf, MAX_PREFERRED_LENGTH, &mut read, &mut total, None) != 0 {
            return None;
        }
        let rows = std::slice::from_raw_parts(buf as *const SHARE_INFO_1, read as usize);
        // STYPE_DISKTREE is 0; special shares (C$, IPC$) carry a high bit
        let shares = rows.iter().filter(|r| r.shi1_type.0 == 0).filter_map(|r| r.shi1_netname.to_string().ok()).collect();
        NetApiBufferFree(Some(buf as *const c_void));
        Some(shares)
    }
}

/// A share or a mapped network drive: anything asked of it may wait for the network. Telling which it
/// is doesn't (the drive type comes from the mapping, not from the server).
pub fn is_remote(path: &Path) -> bool {
    let s = path.to_string_lossy();
    if s.starts_with("\\\\?\\UNC\\") {
        return true;
    }
    match drive_root(path) {
        Some(root) => unsafe { GetDriveTypeW(PCWSTR(wide(&root).as_ptr())) == REMOTE },
        None => s.starts_with("\\\\") && !s.starts_with("\\\\?\\") && !s.starts_with("\\\\.\\"),
    }
}


/// Windows' own Open dialog for one picture, owned by `owner`; None when cancelled. It runs its own loop until it
/// closes: call it on a thread of its own (after `com_init_sta`), never on the UI's.
pub fn pick_picture(owner: isize, title: &str) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let t = wide(title);
        let _ = dlg.SetTitle(PCWSTR(t.as_ptr()));
        let _ = dlg.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Pictures"), pszSpec: w!("*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.webp") }]);
        picked(&dlg, owner)
    }
}

/// Starts a program with arguments through the shell, so one that needs administrator rights asks for them.
pub fn start(path: &Path, args: &str) -> bool {
    let (p, a) = (wide(path), wide(Path::new(args)));
    launched(unsafe { ShellExecuteW(None, w!("open"), PCWSTR(p.as_ptr()), PCWSTR(a.as_ptr()), PCWSTR::null(), SW_SHOWNORMAL) })
}

/// Runs an update's installer and waits for it. Without "runas": Setup asks for elevation itself, so it has the user's
/// own rights to start File Labs again with, and a "No" there just ends it. `installing` is called once, when the
/// elevated part has begun (it makes the mutex `mark`): the time to close. False when it couldn't be started.
pub fn run_setup(path: &Path, args: &str, mark: &str, installing: impl FnOnce()) -> bool {
    use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::{OpenMutexW, WaitForSingleObject, SYNCHRONIZATION_SYNCHRONIZE};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    let (p, a, m) = (wide(path), wide(Path::new(args)), wide(Path::new(mark)));
    let mut run = SHELLEXECUTEINFOW { cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(p.as_ptr()), lpParameters: PCWSTR(a.as_ptr()), nShow: SW_SHOWNORMAL.0, ..Default::default() };
    if unsafe { ShellExecuteExW(&mut run) }.is_err() || run.hProcess.is_invalid() { return false; }
    let mut installing = Some(installing);
    while unsafe { WaitForSingleObject(run.hProcess, 200) } == WAIT_TIMEOUT {
        // the elevated Setup's mutex may refuse to be opened from here: that too says it is there
        let there = match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(m.as_ptr())) } {
            Ok(h) => { let _ = unsafe { CloseHandle(h) }; true }
            Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        };
        if there { if let Some(f) = installing.take() { f(); } }
    }
    let _ = unsafe { CloseHandle(run.hProcess) };
    true
}

/// A named mutex held until the process ends (File Labs 1.0's name: its installer waits while it is held).
pub fn hold_mutex(name: &str) {
    let n = wide(Path::new(name));
    let _ = unsafe { windows::Win32::System::Threading::CreateMutexW(None, true, PCWSTR(n.as_ptr())) }; // HANDLE has no Drop: it stays open
}

/// Windows' own folder picker, owned by `owner`; None when cancelled. As pick_picture: on a thread of its own.
pub fn pick_folder(owner: isize, title: &str) -> Option<PathBuf> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let t = wide(title);
        let _ = dlg.SetTitle(PCWSTR(t.as_ptr()));
        let _ = dlg.SetOptions(dlg.GetOptions().ok()? | FOS_PICKFOLDERS);
        picked(&dlg, owner)
    }
}

unsafe fn picked(dlg: &IFileOpenDialog, owner: isize) -> Option<PathBuf> {
    dlg.Show(Some(windows::Win32::Foundation::HWND(owner as _))).ok()?;
    let name = dlg.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let path = name.to_string().ok();
    CoTaskMemFree(Some(name.0 as _));
    path.map(PathBuf::from)
}

/// What the window's taskbar button shows of the transfers (ITaskbarList3), as taskbars and docks draw it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TaskbarProgress { None, Busy, Running(f64), Paused(f64), Error }

/// Sets the taskbar button's progress bar; only when it changes, as this runs every frame. On the UI thread (STA).
pub fn taskbar_progress(h: isize, progress: TaskbarProgress) {
    thread_local! {
        static BAR: std::cell::RefCell<(Option<ITaskbarList3>, Option<TaskbarProgress>)> = const { std::cell::RefCell::new((None, None)) };
    }
    BAR.with_borrow_mut(|(bar, last)| {
        if *last == Some(progress) { return; }
        if bar.is_none() {
            *bar = unsafe { CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) }.ok().filter(|b| unsafe { b.HrInit() }.is_ok());
        }
        let Some(b) = bar else { return };
        let window = crate::hwnd(h);
        let (state, value) = match progress {
            TaskbarProgress::None => (TBPF_NOPROGRESS, None),
            TaskbarProgress::Busy => (TBPF_INDETERMINATE, None),
            TaskbarProgress::Running(f) => (TBPF_NORMAL, Some(f)),
            TaskbarProgress::Paused(f) => (TBPF_PAUSED, Some(f)),
            TaskbarProgress::Error => (TBPF_ERROR, Some(1.0)),
        };
        unsafe {
            let _ = b.SetProgressState(window, state);
            if let Some(f) = value { let _ = b.SetProgressValue(window, (f.clamp(0.0, 1.0) * 10000.0) as u64, 10000); }
        }
        *last = Some(progress);
    });
}

/// How long one refresh of the screen the window is on lasts; 60 Hz when Windows does not say.
pub fn refresh_interval(hwnd: isize) -> std::time::Duration {
    use windows::Win32::Graphics::Gdi::*;
    let hz = unsafe {
        let mon = MonitorFromWindow(windows::Win32::Foundation::HWND(hwnd as _), MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
        if GetMonitorInfoW(mon, &mut mi as *mut _ as *mut MONITORINFO).as_bool()
            && EnumDisplaySettingsW(PCWSTR(mi.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm).as_bool() { dm.dmDisplayFrequency } else { 0 }
    };
    std::time::Duration::from_secs_f64(1.0 / if hz > 1 { hz } else { 60 } as f64)
}

#[cfg(test)]
mod setup_tests {
    use super::*;

    #[test]
    fn a_setup_is_waited_for_and_says_when_to_close() {
        let cmd = Path::new("C:\\Windows\\System32\\cmd.exe");
        let mark = format!("FileLabsTest-{}", std::process::id());
        let (args, started) = ("/c ping -n 2 127.0.0.1 >nul", std::time::Instant::now());
        // ends without its mark (a No at the UAC question): waited for, and nothing says close
        assert!(run_setup(cmd, args, &mark, || panic!("close")) && started.elapsed().as_millis() > 500);
        // past the question: told once
        hold_mutex(&mark);
        let mut told = 0;
        assert!(run_setup(cmd, args, &mark, || told += 1));
        assert_eq!(told, 1);
        assert!(!run_setup(Path::new("C:\\no\\such\\setup.exe"), "", &mark, || {}));
    }
}

/// Whether the graphics driver brings OpenGL. Without one (a server, a virtual machine, some remote sessions) Windows
/// has only its own OpenGL 1.1, too old to draw the windows with.
pub fn has_opengl() -> bool {
    use windows::Win32::Graphics::{Gdi::*, OpenGL::*};
    unsafe {
        let size = std::mem::size_of::<PIXELFORMATDESCRIPTOR>() as u16;
        let want = PIXELFORMATDESCRIPTOR { nSize: size, nVersion: 1, dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER, iPixelType: PFD_TYPE_RGBA, cColorBits: 32, ..Default::default() };
        let mut got = PIXELFORMATDESCRIPTOR::default();
        let dc = GetDC(None);
        let i = ChoosePixelFormat(dc, &want);
        let found = i != 0 && DescribePixelFormat(dc, i, size as u32, Some(&mut got)) != 0;
        ReleaseDC(None, dc);
        found && (got.dwFlags.0 & PFD_GENERIC_FORMAT.0 == 0 || got.dwFlags.0 & PFD_GENERIC_ACCELERATED.0 != 0)
    }
}

/// Ends the program at once, once all is saved. A plain exit lets every loaded DLL tidy up first, and Windows' PDF
/// reader frees its Direct3D device there: an AMD driver crashes in that, so the exit code read as a crash.
pub fn leave() -> ! {
    use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    unsafe { let _ = TerminateProcess(GetCurrentProcess(), 0); }
    std::process::exit(0)
}

/// A plain Windows message, for when there is no window of ours to say it in.
pub fn message(title: &str, text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
    let (title, text) = (windows::core::HSTRING::from(title), windows::core::HSTRING::from(text));
    unsafe { MessageBoxW(None, &text, &title, MB_ICONERROR); }
}
