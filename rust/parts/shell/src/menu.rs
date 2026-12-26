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

/// An OLE drag of these files out of the app, run on the UI thread until the drop (`copy_only`: no move, no link).
/// Returns what the target did.
pub fn drag_out(paths: &[PathBuf], copy_only: bool) -> DropEffect {
    let Some(set) = items(paths) else { return DropEffect::None };
    unsafe {
        let Ok(data) = SHCreateDataObject::<_, IDataObject>(Some(set.folder.0), Some(&set.children), None::<&IDataObject>) else {
            return DropEffect::None;
        };
        // no drop source: the shell supplies the default one
        match SHDoDragDrop(None, &data, None::<&IDropSource>, if copy_only { DROPEFFECT_COPY } else { DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK }) {
            Ok(e) if e == DROPEFFECT_COPY => DropEffect::Copy,
            Ok(e) if e == DROPEFFECT_MOVE => DropEffect::Move,
            Ok(e) if e == DROPEFFECT_LINK => DropEffect::Link,
            _ => DropEffect::None,
        }
    }
}

/// Files dragged over the window, for the app to read each frame. `default_move` (set by the app from where the
/// cursor is: same drive, not out of an archive) is the effect shown with no key held; Shift shows a move, Ctrl a copy.
#[derive(Default)]
pub struct Drops { pub hovered: Vec<PathBuf>, pub dropped: Vec<PathBuf>, pub keys: (bool, bool), pub at: (i32, i32), pub default_move: bool, pub can_move: bool }

#[windows::core::implement(windows::Win32::System::Ole::IDropTarget)]
struct Target { drops: std::sync::Arc<std::sync::Mutex<Drops>>, wake: Box<dyn Fn() + Send + Sync> }

impl Target {
    // (Ctrl, Shift) from the drag's key state: MK_CONTROL 8, MK_SHIFT 4
    fn effect(&self, keys: u32, allowed: windows::Win32::System::Ole::DROPEFFECT) -> windows::Win32::System::Ole::DROPEFFECT {
        let d = self.drops.lock().unwrap();
        let want = if keys & 8 == 0 && d.can_move && (keys & 4 != 0 || d.default_move) { DROPEFFECT_MOVE } else { DROPEFFECT_COPY };
        if allowed & want == want { want } else { allowed & DROPEFFECT_COPY }
    }
}

impl windows::Win32::System::Ole::IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: windows::core::Ref<'_, IDataObject>, keys: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS, _pt: &windows::Win32::Foundation::POINTL, effect: *mut windows::Win32::System::Ole::DROPEFFECT) -> windows::core::Result<()> {
        let files = data.as_ref().map(|d| unsafe { drop_files(d) }).unwrap_or_default();
        self.drops.lock().unwrap().hovered = files;
        unsafe { *effect = self.effect(keys.0, *effect) };
        (self.wake)();
        Ok(())
    }
    fn DragOver(&self, keys: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS, _pt: &windows::Win32::Foundation::POINTL, effect: *mut windows::Win32::System::Ole::DROPEFFECT) -> windows::core::Result<()> {
        unsafe { *effect = self.effect(keys.0, *effect) };
        (self.wake)();
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        self.drops.lock().unwrap().hovered.clear();
        (self.wake)();
        Ok(())
    }
    fn Drop(&self, data: windows::core::Ref<'_, IDataObject>, keys: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS, pt: &windows::Win32::Foundation::POINTL, effect: *mut windows::Win32::System::Ole::DROPEFFECT) -> windows::core::Result<()> {
        let files = data.as_ref().map(|d| unsafe { drop_files(d) }).unwrap_or_default();
        { let mut d = self.drops.lock().unwrap(); d.hovered.clear(); d.dropped = files; d.keys = (keys.0 & 8 != 0, keys.0 & 4 != 0); d.at = (pt.x, pt.y); }
        // the source is always told "copied", as before: the app moves the files itself, later, on its own; a source
        // told "moved" (Explorer) would delete the originals while they are still being copied to another drive
        unsafe { *effect = DROPEFFECT_COPY };
        (self.wake)();
        Ok(())
    }
}

unsafe fn drop_files(data: &IDataObject) -> Vec<PathBuf> {
    use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
    let fmt = FORMATETC { cfFormat: windows::Win32::System::Ole::CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    unsafe {
        let Ok(mut medium) = data.GetData(&fmt) else { return vec![] };
        let files = crate::clip::hdrop_files(HDROP(medium.u.hGlobal.0));
        windows::Win32::System::Ole::ReleaseStgMedium(&mut medium);
        files
    }
}

/// Makes the window take drops itself (in place of winit's, which always shows "copy"): what is dragged over it and
/// dropped lands in `drops`, and `wake` is called on each change. Call on the window's thread.
pub fn take_drops(window: isize, drops: std::sync::Arc<std::sync::Mutex<Drops>>, wake: Box<dyn Fn() + Send + Sync>) {
    use windows::Win32::System::Ole::{IDropTarget, OleInitialize, RegisterDragDrop};
    unsafe {
        let _ = OleInitialize(None); // drags out of the app need it too (winit did it when it took the drops)
        let target: IDropTarget = Target { drops, wake }.into();
        let _ = RegisterDragDrop(hwnd(window), &target);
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

// ---- the extensions as items of File Labs' own menu (ShellMenu.LoadExtensions) ----
// Each extension (Open with, 7-Zip, WinRAR, Google Drive) is created on its own, initialised with the selection, and
// asked to fill a menu of its own, so everything in that menu is that extension's. Picking an item runs the extension's
// own InvokeCommand, as in the Windows menu. Held until dropped (the menu closed).

/// A command of an extension: `text` None is a separator; `children` not empty is a submenu; `id` runs it.
pub struct ExtNode { pub text: Option<String>, pub gesture: String, pub children: Vec<ExtNode>, pub id: usize }

enum ExtCmd { Ctx(usize, u32), Exp(IExplorerCommand) }

#[derive(Default)]
pub struct Extensions {
    /// by name: "openwith", "7-zip", "winrar", "drive"; absent when not installed, failed or had nothing to offer
    pub found: Vec<(&'static str, Vec<ExtNode>)>,
    cmds: Vec<ExtCmd>, ctxs: Vec<IContextMenu>, menus: Vec<Popup>, array: Option<IShellItemArray>,
    folder: PathBuf, paths: Vec<PathBuf>, _items: Option<Items>,
}

// name -> the key its installer writes under <class>\shellex\ContextMenuHandlers (Google Drive's carries its version)
const WANTED: [(&str, &str); 4] = [("openwith", "Open With"), ("7-zip", "7-Zip"), ("winrar", "WinRAR"), ("drive", "DriveFS")];
// WinRAR 7 on Windows 11 adds itself only to the new menu by default: an IExplorerCommand with this CLSID
const WINRAR_COMMAND: windows::core::GUID = windows::core::GUID::from_u128(0xB41DB860_64E4_11D2_9906_E49FADC173CA);

/// The CLSID of the context-menu extension registered as `key` (or a key starting with it) for `cls`.
fn handler(cls: &str, key: &str) -> Option<windows::core::GUID> {
    use windows::Win32::System::Registry::*;
    let path = wide(format!(r"{cls}\shellex\ContextMenuHandlers"));
    let mut h = HKEY::default();
    unsafe {
        if RegOpenKeyExW(HKEY_CLASSES_ROOT, PCWSTR(path.as_ptr()), None, KEY_READ, &mut h).is_err() { return None; }
        let mut found = None;
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(h, i, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() { break; }
            let sub = String::from_utf16_lossy(&name[..len as usize]);
            if !sub.to_lowercase().starts_with(&key.to_lowercase()) { continue; }
            let mut buf = [0u16; 64];
            let mut size = (buf.len() * 2) as u32;
            let s = wide(&sub);
            if RegGetValueW(h, PCWSTR(s.as_ptr()), PCWSTR::null(), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut size)).is_err() { continue; }
            let v = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
            if let Ok(g) = windows::core::GUID::try_from(v.trim_matches(|c| c == '{' || c == '}')) { found = Some(g); break; }
        }
        let _ = RegCloseKey(h);
        found
    }
}

/// "&Add to archive...\tCtrl+A" as its text and key.
fn label(text: &str) -> (String, String) {
    let (l, g) = text.split_once('\t').unwrap_or((text, ""));
    (l.replace("&&", "\0").replace('&', "").replace('\0', "&"), g.to_string())
}

/// Without separators at either end or two in a row (hidden commands leave them behind).
fn tidy(nodes: Vec<ExtNode>) -> Vec<ExtNode> {
    let mut out: Vec<ExtNode> = Vec::new();
    for n in nodes { if n.text.is_some() || out.last().is_some_and(|l| l.text.is_some()) { out.push(n); } }
    if out.last().is_some_and(|l| l.text.is_none()) { out.pop(); }
    out
}

fn separator() -> ExtNode { ExtNode { text: None, gesture: String::new(), children: vec![], id: 0 } }

impl Extensions {
    /// What each extension offers for these items. Nothing for over 50 items, items in different folders, or a network
    /// drive (the extensions read the files on this thread, and a share that is asleep would freeze the window).
    pub fn load(h: isize, paths: &[PathBuf]) -> Extensions {
        let mut ext = Extensions::default();
        let Some(folder) = paths.first().and_then(|p| p.parent()).map(Path::to_path_buf) else { return ext };
        if paths.len() > 50 || paths.iter().any(|p| p.parent().is_none_or(|d| !d.as_os_str().eq_ignore_ascii_case(folder.as_os_str()))) || crate::is_remote(&folder) { return ext; }
        let (files, dirs) = (paths.iter().any(|p| p.is_file()), paths.iter().any(|p| p.is_dir()));
        let Some(items) = items(paths) else { return ext };
        let Ok(data) = (unsafe { SHCreateDataObject::<_, IDataObject>(Some(items.folder.0), Some(&items.children), None::<&IDataObject>) }) else { return ext };
        ext.folder = folder;
        ext.paths = paths.to_vec();
        for (name, key) in WANTED {
            // registered for every kind in the selection: files under *, folders under Directory
            let mut clsid = handler(if files { "*" } else { "Directory" }, key);
            if files && dirs && handler("Directory", key) != clsid { clsid = None; }
            let nodes = match clsid {
                None if name == "winrar" => ext.explorer(h, &items, WINRAR_COMMAND),
                None => None,
                Some(clsid) => ext.classic(h, clsid, &data),
            };
            if let Some(n) = nodes.filter(|n| !n.is_empty()) { ext.found.push((name, n)); }
        }
        ext._items = Some(items);
        ext
    }

    fn classic(&mut self, h: isize, clsid: windows::core::GUID, data: &IDataObject) -> Option<Vec<ExtNode>> {
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
        unsafe {
            let ctx: IContextMenu = CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER).ok()?;
            // no folder: that is how a drop target is told, and 7-Zip then leaves out its email commands
            ctx.cast::<IShellExtInit>().ok()?.Initialize(None, data, None).ok()?;
            let menu = Popup(CreatePopupMenu().ok()?);
            if ctx.QueryContextMenu(menu.0, 0, 1, 0x7FFF, CMF_NORMAL | CMF_EXPLORE).is_err() { return None; }
            let at = self.ctxs.len();
            self.ctxs.push(ctx.clone());
            let nodes = self.nodes(h, &ctx, at, menu.0);
            self.menus.push(menu);
            Some(nodes)
        }
    }

    /// A menu an extension filled, as nodes; its submenus are filled first (Open with fills its list only then).
    fn nodes(&mut self, h: isize, ctx: &IContextMenu, at: usize, menu: HMENU) -> Vec<ExtNode> {
        let mut nodes = Vec::new();
        let c3: Option<IContextMenu3> = ctx.cast().ok();
        let c2: Option<IContextMenu2> = ctx.cast().ok();
        let count = unsafe { GetMenuItemCount(Some(menu)) };
        for i in 0..count.max(0) as u32 {
            let mut text = [0u16; 512];
            let mut info = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING | MIIM_FTYPE,
                dwTypeData: windows::core::PWSTR(text.as_mut_ptr()), cch: 511, ..Default::default()
            };
            if unsafe { GetMenuItemInfoW(menu, i, true, &mut info) }.is_err() { continue; }
            if info.fType.contains(MFT_SEPARATOR) { nodes.push(separator()); continue; }
            if info.fState.contains(MFS_DISABLED) || info.cch == 0 { continue; } // nothing to run, or owner-drawn without text
            let (text, gesture) = label(&String::from_utf16_lossy(&text[..info.cch as usize]));
            if !info.hSubMenu.is_invalid() {
                unsafe {
                    if let Some(c3) = &c3 { let _ = c3.HandleMenuMsg2(WM_INITMENUPOPUP, WPARAM(info.hSubMenu.0 as usize), LPARAM(i as isize), None); }
                    else if let Some(c2) = &c2 { let _ = c2.HandleMenuMsg(WM_INITMENUPOPUP, WPARAM(info.hSubMenu.0 as usize), LPARAM(i as isize)); }
                }
                let sub = self.nodes(h, ctx, at, info.hSubMenu);
                if !sub.is_empty() { nodes.push(ExtNode { text: Some(text), gesture, children: sub, id: 0 }); }
                continue;
            }
            if !(1..=0x7FFF).contains(&info.wID) { continue; }
            self.cmds.push(ExtCmd::Ctx(at, info.wID - 1));
            nodes.push(ExtNode { text: Some(text), gesture, children: vec![], id: self.cmds.len() });
        }
        tidy(nodes)
    }

    /// An IExplorerCommand (Windows 11's menu) and its subcommands, or None when it isn't registered.
    fn explorer(&mut self, _h: isize, items: &Items, clsid: windows::core::GUID) -> Option<Vec<ExtNode>> {
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
        let cmd: IExplorerCommand = unsafe { CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER) }.ok()?;
        let full: Vec<*const ITEMIDLIST> = items._pidls.iter().map(|p| p.0 as *const ITEMIDLIST).collect();
        let array = unsafe { SHCreateShellItemArrayFromIDLists(&full) }.ok()?;
        let node = self.command(&cmd, &array);
        self.array = Some(array);
        node.filter(|n| n.text.is_some()).map(|n| vec![n])
    }

    fn command(&mut self, cmd: &IExplorerCommand, array: &IShellItemArray) -> Option<ExtNode> {
        unsafe {
            let flags = cmd.GetFlags().unwrap_or(0);
            if flags & ECF_ISSEPARATOR.0 as u32 != 0 { return Some(separator()); }
            let state = cmd.GetState(array, true).ok()?;
            if state & (ECS_HIDDEN.0 | ECS_DISABLED.0) as u32 != 0 { return None; }
            let title = cmd.GetTitle(array).ok()?;
            let t = title.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(title.0 as *const _));
            if t.is_empty() { return None; }
            let (text, gesture) = label(&t);
            if flags & ECF_HASSUBCOMMANDS.0 as u32 != 0 {
                let mut sub = Vec::new();
                if let Ok(e) = cmd.EnumSubCommands() {
                    loop {
                        let mut one = [None];
                        let mut got = 0u32;
                        if e.Next(&mut one, Some(&mut got)).is_err() || got != 1 { break; }
                        if let Some(child) = one[0].take() { if let Some(n) = self.command(&child, array) { sub.push(n); } }
                    }
                }
                let sub = tidy(sub);
                return (!sub.is_empty()).then(|| ExtNode { text: Some(text), gesture, children: sub, id: 0 });
            }
            self.cmds.push(ExtCmd::Exp(cmd.clone()));
            Some(ExtNode { text: Some(text), gesture, children: vec![], id: self.cmds.len() })
        }
    }

    /// Runs the node with this id, as the Windows menu would (at the pointer, in the items' folder).
    pub fn run(&self, h: isize, id: usize, x: i32, y: i32) {
        let Some(cmd) = id.checked_sub(1).and_then(|i| self.cmds.get(i)) else { return };
        unsafe {
            let _ = AllowSetForegroundWindow(u32::MAX); // the program it starts may come forward: the user just picked it
            match cmd {
                ExtCmd::Exp(c) => { if let Some(a) = &self.array { let _ = c.Invoke(a, None::<&windows::Win32::System::Com::IBindCtx>); } }
                ExtCmd::Ctx(at, offset) => {
                    let dirw = wide(&self.folder);
                    let info = CMINVOKECOMMANDINFOEX {
                        cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32, fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE, hwnd: hwnd(h),
                        lpVerb: PCSTR(*offset as usize as *const u8), lpVerbW: PCWSTR(*offset as usize as *const u16),
                        lpDirectoryW: PCWSTR(dirw.as_ptr()), nShow: SW_SHOWNORMAL.0, ptInvoke: POINT { x, y }, ..Default::default()
                    };
                    let _ = self.ctxs[*at].InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO);
                }
            }
        }
    }

    /// The items these were loaded for.
    pub fn paths(&self) -> &[PathBuf] { &self.paths }
}

/// Windows' menus in light or dark while one of File Labs' is open (None: as before): uxtheme's SetPreferredAppMode
/// (ordinal 135; 2 = dark, 3 = light), undocumented but the same since Windows 10 1903; missing, the menu stays light.
pub fn menu_mode(light: Option<bool>) {
    unsafe {
        let Ok(lib) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        let set = GetProcAddress(lib, PCSTR(135 as *const u8));
        let flush = GetProcAddress(lib, PCSTR(136 as *const u8));
        if let (Some(set), Some(flush)) = (set, flush) {
            std::mem::transmute::<_, unsafe extern "system" fn(i32) -> i32>(set)(match light { Some(true) => 3, Some(false) => 2, None => 0 });
            std::mem::transmute::<_, unsafe extern "system" fn()>(flush)();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Ole::{IDropTarget, DROPEFFECT};
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;

    #[test]
    fn shift_shows_a_move_and_ctrl_a_copy() {
        let drops = std::sync::Arc::new(std::sync::Mutex::new(Drops { can_move: true, ..Default::default() }));
        let t: IDropTarget = Target { drops: drops.clone(), wake: Box::new(|| {}) }.into();
        let over = |keys: u32, allowed: DROPEFFECT| { let mut e = allowed; unsafe { t.DragOver(MODIFIERKEYS_FLAGS(keys), Default::default(), &mut e).unwrap() }; e };
        let all = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        assert_eq!(over(0, all), DROPEFFECT_COPY); // another drive
        assert_eq!(over(4, all), DROPEFFECT_MOVE); // Shift
        assert_eq!(over(4 | 8, all), DROPEFFECT_COPY); // Ctrl wins, as in `dropped`
        assert_eq!(over(4, DROPEFFECT_COPY), DROPEFFECT_COPY); // the source allows no move
        drops.lock().unwrap().default_move = true; // same drive
        assert_eq!(over(0, all), DROPEFFECT_MOVE);
        assert_eq!(over(8, all), DROPEFFECT_COPY);
        drops.lock().unwrap().can_move = false; // out of an archive, or nowhere to drop
        assert_eq!(over(4, all), DROPEFFECT_COPY);
    }
}
