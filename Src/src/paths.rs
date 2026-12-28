use std::env;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

pub fn exe_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn cache_path() -> PathBuf {
    exe_dir().join("Cache.db")
}

pub fn auth_path() -> PathBuf {
    exe_dir().join("auth.json")
}

pub fn daemon_exe() -> PathBuf {
    exe_dir().join("Daemon.exe")
}

pub fn ocr_exe() -> PathBuf {
    exe_dir().join("OCR.exe")
}

pub fn spawn(exe: &Path, args: &[&str]) -> Result<Child, String> {
    let mut command = Command::new(exe);
    command.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
        .spawn()
        .map_err(|err| format!("启动 {} 失败: {err}", exe.display()))
}
