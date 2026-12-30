use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=ico.ico");
    println!("cargo:rerun-if-env-changed=RC");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_file = manifest.join("app.rc");
    let ico_file = manifest.join("ico.ico");
    let res_file = out_dir.join("app.res");

    if !ico_file.is_file() {
        panic!("missing {}", ico_file.display());
    }

    let rc_exe = find_rc().unwrap_or_else(|| panic!("rc.exe not found"));
    let status = Command::new(&rc_exe)
        .current_dir(&manifest)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .status()
        .unwrap_or_else(|err| panic!("failed to run {}: {err}", rc_exe.display()));
    if !status.success() {
        panic!("rc.exe failed for {}", rc_file.display());
    }

    println!("cargo:rustc-link-arg-bins={}", res_file.display());
}

fn find_rc() -> Option<PathBuf> {
    if let Some(path) = env::var_os("RC") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }

    if let Some(path) = find_on_path("rc.exe") {
        return Some(path);
    }

    let roots = [
        r"C:\Program Files (x86)\Windows Kits\10\bin",
        r"C:\Program Files\Windows Kits\10\bin",
    ];
    let mut found = Vec::new();
    for root in roots {
        collect_rc(Path::new(root), &mut found);
    }
    found.sort();
    found.pop()
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

fn collect_rc(root: &Path, found: &mut Vec<PathBuf>) {
    let direct = root.join("x64").join("rc.exe");
    if direct.is_file() {
        found.push(direct);
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let candidate = entry.path().join("x64").join("rc.exe");
        if candidate.is_file() {
            found.push(candidate);
        }
    }
}
