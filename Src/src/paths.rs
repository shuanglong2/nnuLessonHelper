use std::env;
use std::path::{Path, PathBuf};

pub fn project_root() -> PathBuf {
    let mut starts = Vec::new();
    if let Ok(cwd) = env::current_dir() {
        starts.push(cwd);
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            starts.push(dir.to_path_buf());
        }
    }
    for start in starts {
        let mut current = start;
        for _ in 0..6 {
            if looks_like_root(&current) {
                return current;
            }
            if !current.pop() {
                break;
            }
        }
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn cred_path() -> PathBuf {
    project_root().join("Res").join("cred.env")
}

pub fn ddddocr_exe() -> PathBuf {
    project_root()
        .join("Res")
        .join("ddddocr")
        .join("ddddocr.exe")
}

pub fn captcha_cache_path() -> PathBuf {
    project_root().join("Res").join("captcha_current.jpg")
}

pub fn store_path() -> PathBuf {
    project_root().join("Res").join("helper.db")
}

pub fn cache_path() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("Cache.db")))
        .unwrap_or_else(|| PathBuf::from("Cache.db"))
}

pub fn auth_path() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("auth.json")))
        .unwrap_or_else(|| PathBuf::from("auth.json"))
}

pub fn exe_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn daemon_exe() -> PathBuf {
    exe_dir().join("nnu-lesson-daemon.exe")
}

pub fn daemon_alive_path() -> PathBuf {
    exe_dir().join("daemon.alive")
}

pub fn daemon_stop_path() -> PathBuf {
    exe_dir().join("daemon.stop")
}

fn looks_like_root(path: &Path) -> bool {
    path.join("Res").join("cred.env").is_file()
        || path.join("Src").join("Cargo.toml").is_file()
        || path
            .join("Res")
            .join("ddddocr")
            .join("ddddocr.exe")
            .is_file()
}
