//! Compiles the Windows resources with the Windows SDK's rc.exe and links each into its program:
//! feather.rc (icon, file details) into Feather, setup/setup.rc (icon, file details, manifest) into
//! Feather Setup. No extra crates: if rc.exe can't be found the build still works, just without them.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    for f in ["feather.rc", "logo/feather.ico", "setup/setup.rc", "setup/setup.manifest"] {
        println!("cargo:rerun-if-changed={f}");
    }
    let target = std::env::var("TARGET").unwrap_or_default();
    if !target.contains("windows-msvc") {
        return;
    }
    let Some(rc) = find_rc() else {
        println!("cargo:warning=rc.exe (Windows SDK) not found: building without the app icon");
        return;
    };
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    for (bin, script, res) in [("feather", "feather.rc", "feather.res"), ("feather-setup", "setup/setup.rc", "setup.res")] {
        let out = out_dir.join(res);
        let ok = Command::new(&rc)
            .args(["/nologo", "/fo"])
            .arg(&out)
            .arg(script)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            println!("cargo:rustc-link-arg-bin={bin}={}", out.display());
        } else {
            println!("cargo:warning=rc.exe failed on {script}: building {bin} without it");
        }
    }
}

/// The newest x64 rc.exe in the Windows 10/11 SDK, or one on PATH.
fn find_rc() -> Option<PathBuf> {
    let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut found: Vec<PathBuf> = std::fs::read_dir(&kits)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("x64").join("rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    found.sort();
    found.pop().or_else(|| {
        Command::new("rc.exe").arg("/?").output().ok().map(|_| PathBuf::from("rc.exe"))
    })
}
