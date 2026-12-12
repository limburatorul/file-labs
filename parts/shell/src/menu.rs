// Windows' own menus (ShellMenu.cs): IShellFolder -> IContextMenu -> TrackPopupMenuEx. Owner-drawn
// submenus (Send to, Open with) only fill in when their messages reach IContextMenu2/3, so the app's
// window is subclassed while the menu is open (the C# adds a hook the same way).
// Not ported: File Labs' own entries in the menu, "Rename" (CMF_CANRENAME is left off, so Windows
// leaves it out), the extensions-as-nodes loader, and the "bring the opened app forward" watcher.
use crate::{hwnd, wide, Pidl};
use std::path::{Component, Path, PathBuf};
use windows::core::{w, Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Ole::{IDropSource, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CMIC_MASK_PTINVOKE: u32 = 0x2000_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropEffect {
    None,
    Copy,
    Move,
    Link,
}

/// Parsed items and the folder they are in; the child pointers point into the pidls, which stay alive with this.
struct Items {
    _pidls: Vec<Pidl>,
    folder: Pidl,
    children: Vec<*const ITEMIDLIST>,
}

/// The deepest folder that holds all of these, or None (different drives).
fn shared_folder(paths: &[PathBuf]) -> Option<PathBuf> {
    let mut dirs = paths.iter().map(|p| p.parent().unwrap_or(p));
    let mut common: Vec<Component> = dirs.next()?.components().collect();
    for d in dirs {
        let n = common.iter().zip(d.components()).take_while(|(a, b)| a.as_os_str().eq_ignore_ascii_case(b.as_os_str())).count();
        common.truncate(n);
    }
    // a bare "C:" is not a folder; the root is Prefix + RootDir
    (common.len() >= 2 || matches!(common.first(), Some(Component::RootDir))).then(|| common.iter().collect())
}

/// IDs relative to one folder: relative to the desktop, properties and drags answer "not available".
fn items(paths: &[PathBuf]) -> Option<Items> {
    let folder = Pidl::parse(&shared_folder(paths)?)?;
    let (mut pidls, mut children) = (vec![], vec![]);
    for p in paths {
        let pidl = Pidl::parse(p)?;
        let child = unsafe { ILFindChild(folder.0, pidl.0) };
        if !child.is_null() {
            children.push(child as *const ITEMIDLIST);
        }
        pidls.push(pidl);
    }
    (!children.is_empty()).then_some(Items { _pidls: pidls, folder, children })
}

/// The shell's context menu for items that are all in one folder; the pidls must outlive it.
fn items_menu(h: HWND, paths: &[PathBuf]) -> Option<(IContextMenu, Vec<Pidl>)> {
    let mut pidls = vec![];
    let mut children = vec![];
    let mut parent: Option<IShellFolder> = None;
    for p in paths {
        let pidl = Pidl::parse(p)?;
        let mut child = std::ptr::null_mut();
        let f: IShellFolder = unsafe { SHBindToParent(pidl.0, Some(&mut child)) }.ok()?;
        parent.get_or_insert(f);
        children.push(child as *const ITEMIDLIST);
        pidls.push(pidl);
    }
    let ctx = unsafe { parent?.GetUIObjectOf::<IContextMenu>(h, &children, None) }.ok()?;
    Some((ctx, pidls))
}

/// The menu of the folder's empty space. For a drive root SHBindToParent gives "This PC".
fn background_ctx(h: HWND, folder: &Path) -> Option<(IContextMenu, Pidl)> {
    let pidl = Pidl::parse(folder)?;
    let mut child = std::ptr::null_mut();
    unsafe {
        let parent: IShellFolder = SHBindToParent(pidl.0, Some(&mut child)).ok()?;
        let me: IShellFolder = parent.BindToObject(child, None::<&windows::Win32::System::Com::IBindCtx>).ok()?;
        Some((me.CreateViewObject::<IContextMenu>(h).ok()?, pidl))
    }
}

struct Hook {
    c2: Option<IContextMenu2>,
    c3: Option<IContextMenu3>,
}

unsafe extern "system" fn subclass(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, data: usize) -> LRESULT {
    if matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        let hook = &*(data as *const Hook);
        if let Some(c3) = &hook.c3 {
            let mut r = LRESULT(0);
            if c3.HandleMenuMsg2(msg, wp, lp, Some(&mut r)).is_ok() {
                return r;
            }
        }
        if let Some(c2) = &hook.c2 {
            if c2.HandleMenuMsg(msg, wp, lp).is_ok() {
                return LRESULT(0);
            }
        }
    }
    DefSubclassProc(h, msg, wp, lp)
}

struct Popup(HMENU);

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

/// Fills a menu from `ctx`, shows it at x,y and runs the chosen command. True when one was chosen.
fn track(h: HWND, ctx: &IContextMenu, dir: &Path, x: i32, y: i32) -> bool {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return false };
        let menu = Popup(menu);
        let mut flags = CMF_NORMAL | CMF_EXPLORE;
        if GetKeyState(VK_SHIFT.0 as i32) < 0 {
            flags |= CMF_EXTENDEDVERBS;
        }
        if ctx.QueryContextMenu(menu.0, 0, 1, 0x7FFF, flags).is_err() {
            return false;
        }
        let hook = Hook { c2: ctx.cast().ok(), c3: ctx.cast().ok() };
        const ID: usize = 0x464C_5348;
        let hooked = SetWindowSubclass(h, Some(subclass), ID, &hook as *const Hook as usize).as_bool();
        let _ = SetForegroundWindow(h); // or the menu does not close when clicked away from
        let cmd = TrackPopupMenuEx(menu.0, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, h, None).0;
        if hooked {
            let _ = RemoveWindowSubclass(h, Some(subclass), ID);
        }
        if cmd < 1 {
            return false; // dismissed
        }
        let offset = (cmd - 1) as usize;
        let dirw = wide(dir);
        let info = CMINVOKECOMMANDINFOEX {
            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE,
            hwnd: h,
            lpVerb: PCSTR(offset as *const u8),
            lpVerbW: PCWSTR(offset as *const u16),
            lpDirectoryW: PCWSTR(dirw.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ptInvoke: POINT { x, y },
            ..Default::default()
        };
        // the app a command starts (Open with -> Notepad) may come forward: the user just picked it
        let _ = AllowSetForegroundWindow(u32::MAX);
        let _ = ctx.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO);
        true
    }
}

/// Windows' menu for these items (all in one folder), at screen x,y.
pub fn context_menu(h: isize, paths: &[PathBuf], x: i32, y: i32) -> bool {
    let Some(first) = paths.first() else { return false };
    let Some((ctx, _pidls)) = items_menu(hwnd(h), paths) else { return false };
    track(hwnd(h), &ctx, first.parent().unwrap_or(first), x, y)
}

/// Windows' menu for the folder's empty space (New, Paste, Properties...).
pub fn background_menu(h: isize, folder: &Path, x: i32, y: i32) -> bool {
    let Some((ctx, _pidl)) = background_ctx(hwnd(h), folder) else { return false };
    track(hwnd(h), &ctx, folder, x, y)
}

/// Explorer's properties: one item by path, several in the combined dialog (total size, counts).
pub fn properties(h: isize, paths: &[PathBuf]) {
    unsafe {
        match paths {
            [] => {}
            [one] => {
                let n = wide(one);
                let _ = SHObjectProperties(Some(hwnd(h)), SHOP_FILEPATH, PCWSTR(n.as_ptr()), PCWSTR::null());
            }
            _ => {
                let Some(set) = items(paths) else { return };
                if let Ok(data) = SHCreateDataObject::<_, IDataObject>(Some(set.folder.0), Some(&set.children), None::<&IDataObject>) {
                    let _ = SHMultiFileProperties(&data, 0);
                }
            }
        }
    }
}

/// An OLE drag of these files out of the app, run on the UI thread until the drop. Returns what the target did.
pub fn drag_out(paths: &[PathBuf]) -> DropEffect {
    let Some(set) = items(paths) else { return DropEffect::None };
    unsafe {
        let Ok(data) = SHCreateDataObject::<_, IDataObject>(Some(set.folder.0), Some(&set.children), None::<&IDataObject>) else {
            return DropEffect::None;
        };
        // no drop source: the shell supplies the default one
        match SHDoDragDrop(None, &data, None::<&IDropSource>, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK) {
            Ok(e) if e == DROPEFFECT_COPY => DropEffect::Copy,
            Ok(e) if e == DROPEFFECT_MOVE => DropEffect::Move,
            Ok(e) if e == DROPEFFECT_LINK => DropEffect::Link,
            _ => DropEffect::None,
        }
    }
}

/// Ejects a drive (a USB stick, a mounted disk image) with the shell's own "eject" verb, as its right-click menu does.
pub fn eject(drive_root: &Path) -> bool {
    let Some((ctx, _pidls)) = items_menu(HWND::default(), &[drive_root.to_path_buf()]) else { return false };
    unsafe {
        // some handlers only know their verbs after the menu was built
        let Ok(menu) = CreatePopupMenu() else { return false };
        let menu = Popup(menu);
        let _ = ctx.QueryContextMenu(menu.0, 0, 1, 0x7FFF, CMF_NORMAL);
        let info = CMINVOKECOMMANDINFOEX {
            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI,
            lpVerb: PCSTR(b"eject\0".as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        ctx.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO).is_ok()
    }
}

/// Lets Windows' menus follow light or dark mode: uxtheme's SetPreferredAppMode (ordinal 135; 1 = follow the system),
/// as Explorer does. Undocumented but the same since Windows 10 1903; where it is missing the menu stays light.
pub fn follow_system_theme() {
    unsafe {
        let Ok(lib) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        let set = GetProcAddress(lib, PCSTR(135 as *const u8));
        let flush = GetProcAddress(lib, PCSTR(136 as *const u8));
        if let (Some(set), Some(flush)) = (set, flush) {
            std::mem::transmute::<_, unsafe extern "system" fn(i32) -> i32>(set)(1);
            std::mem::transmute::<_, unsafe extern "system" fn()>(flush)();
        }
    }
}
