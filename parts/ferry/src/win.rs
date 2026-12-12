// The few Win32 calls the engine needs: CopyFileExW, MoveFileExW, "is this drive fast".
use std::collections::HashMap;
use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;

/// \\?\ form, so paths past 260 characters work (same as the C# engine).
fn wide(p: &Path) -> Vec<u16> {
    let s = p.to_string_lossy().replace('/', "\\"); // \\?\ paths are not normalised by Windows
    let long = if s.starts_with(r"\\?\") {
        s
    } else if let Some(unc) = s.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{unc}")
    } else {
        format!(r"\\?\{s}")
    };
    std::ffi::OsString::from(long).encode_wide().chain(Some(0)).collect()
}

fn io_err(e: windows::core::Error) -> io::Error {
    // HRESULT_FROM_WIN32 keeps the Win32 code in the low 16 bits
    io::Error::from_raw_os_error((e.code().0 as u32 & 0xFFFF) as i32)
}

/// What the progress callback sees.
pub struct Progress<'a> {
    /// Called with the new total transferred; returns true to cancel.
    pub report: &'a mut dyn FnMut(i64) -> bool,
}

unsafe extern "system" fn callback(
    _total: i64, transferred: i64, _s: i64, _st: i64, _n: u32,
    _reason: LPPROGRESS_ROUTINE_CALLBACK_REASON, _src: HANDLE, _dst: HANDLE, data: *const c_void,
) -> COPYPROGRESSROUTINE_PROGRESS {
    // SAFETY: data is the Progress that copy_file keeps alive for the whole call
    let p = unsafe { &mut *(data as *mut Progress) };
    if (p.report)(transferred) { PROGRESS_CANCEL } else { PROGRESS_CONTINUE }
}

const UNBUFFERED_FROM: u64 = 64 * 1024 * 1024; // big files bypass the cache instead of evicting everything else

pub fn copy_file(src: &Path, dst: &Path, size: u64, overwrite: bool, report: &mut dyn FnMut(i64) -> bool) -> io::Result<()> {
    let mut p = Progress { report };
    let mut flags = if overwrite { 0 } else { COPY_FILE_FAIL_IF_EXISTS.0 };
    if size >= UNBUFFERED_FROM { flags |= COPY_FILE_NO_BUFFERING.0 }
    let (s, d) = (wide(src), wide(dst));
    unsafe {
        CopyFileExW(PCWSTR(s.as_ptr()), PCWSTR(d.as_ptr()), Some(callback), Some(&mut p as *mut Progress as *const c_void), None, COPYFILE_FLAGS(flags))
    }
    .map_err(io_err)
}

pub fn move_file(src: &Path, dst: &Path, replace: bool) -> io::Result<()> {
    let mut flags = MOVEFILE_COPY_ALLOWED.0 | MOVEFILE_WRITE_THROUGH.0;
    if replace { flags |= MOVEFILE_REPLACE_EXISTING.0 }
    let (s, d) = (wide(src), wide(dst));
    unsafe { MoveFileExW(PCWSTR(s.as_ptr()), PCWSTR(d.as_ptr()), MOVE_FILE_FLAGS(flags)) }.map_err(io_err)
}

/// "C:" or "\\server\share", lowercased: what decides same drive and which queue a job waits in.
pub fn root_of(p: &Path) -> String {
    let s = p.to_string_lossy().replace('/', "\\").to_lowercase();
    if let Some(unc) = s.strip_prefix(r"\\") {
        let mut parts = unc.split('\\');
        return format!(r"\\{}\{}", parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    }
    s.chars().take(2).collect()
}

#[repr(C)]
struct StoragePropertyQuery { property_id: i32, query_type: i32, extra: u8 }
#[repr(C)]
#[derive(Default)]
struct SeekPenalty { version: u32, size: u32, incurs: u8 }

/// A network path, or a drive Windows says has no seek penalty (SSD, NVMe). A spinning disk, or one Windows
/// won't say about, is not.
pub fn fast(p: &Path) -> bool {
    let root = root_of(p);
    if root.starts_with(r"\\") { return true }
    if root.len() != 2 { return false }
    static CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(&v) = cache.lock().unwrap().get(&root) { return v }
    let v = probe(&root);
    cache.lock().unwrap().insert(root, v);
    v
}

fn probe(root: &str) -> bool {
    let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    const DRIVE_REMOTE: u32 = 4;
    if unsafe { GetDriveTypeW(PCWSTR(w(&format!("{root}\\")).as_ptr())) } == DRIVE_REMOTE { return true }
    let h = unsafe { CreateFileW(PCWSTR(w(&format!(r"\\.\{root}")).as_ptr()), 0, FILE_SHARE_MODE(3), None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) };
    let Ok(h) = h else { return false };
    let q = StoragePropertyQuery { property_id: 7 /* StorageDeviceSeekPenaltyProperty */, query_type: 0, extra: 0 };
    let mut out = SeekPenalty::default();
    let ok = unsafe {
        DeviceIoControl(h, 0x2D1400, Some(&q as *const _ as *const c_void), size_of::<StoragePropertyQuery>() as u32,
            Some(&mut out as *mut _ as *mut c_void), size_of::<SeekPenalty>() as u32, Some(&mut 0u32), None)
    }
    .is_ok() && out.incurs == 0;
    unsafe { let _ = CloseHandle(h); }
    ok
}
