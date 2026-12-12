// FileLabs.exe's own icon, as a resource: what Explorer, the taskbar, docks and shortcuts show for the exe.
// Compiled with the Windows SDK's rc.exe (newest one installed) and handed to the linker as a .res; no crate needed.
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets").join("app.ico");
    let rc_file = out.join("app.rc");
    std::fs::write(&rc_file, format!("1 ICON \"{}\"\n", ico.display().to_string().replace('\\', "\\\\"))).unwrap();
    let res = out.join("app.res");
    let ok = rc_exe().and_then(|rc| std::process::Command::new(rc).arg("/nologo").arg("/fo").arg(&res).arg(&rc_file).status().ok()).is_some_and(|s| s.success());
    if !ok { panic!("rc.exe (Windows SDK) could not compile the icon resource"); }
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

fn rc_exe() -> Option<PathBuf> {
    let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(&kits).ok()?.flatten().map(|e| e.path().join("x64").join("rc.exe")).filter(|p| p.exists()).collect();
    versions.sort();
    versions.pop()
}
