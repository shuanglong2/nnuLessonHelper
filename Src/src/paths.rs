use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
static EMBEDDED_DAEMON: OnceLock<&'static [u8]> = OnceLock::new();

pub fn set_data_dir(dir: PathBuf) {
    let _ = DATA_DIR.set(dir);
}

pub fn set_embedded_daemon(bytes: &'static [u8]) {
    let _ = EMBEDDED_DAEMON.set(bytes);
}

pub fn init_daemon_args() {
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--data-dir"
            && let Some(dir) = args.next()
        {
            set_data_dir(PathBuf::from(dir));
        }
    }
}

pub fn helper_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn exe_dir() -> PathBuf {
    DATA_DIR.get().cloned().unwrap_or_else(helper_dir)
}

pub fn cache_path() -> PathBuf {
    exe_dir().join("Cache.db")
}

pub fn auth_path() -> PathBuf {
    exe_dir().join("auth.json")
}

pub fn daemon_log() -> PathBuf {
    exe_dir().join("daemon.log")
}

pub fn daemon_exe() -> PathBuf {
    daemon_dir().join("Daemon.exe")
}

pub fn prepare_daemon() -> Result<PathBuf, String> {
    let bytes = EMBEDDED_DAEMON
        .get()
        .copied()
        .ok_or_else(|| "Helper 没有嵌入 Daemon".to_string())?;
    if bytes.is_empty() {
        return Err("Helper 没有嵌入 Daemon".to_string());
    }
    let dest = daemon_exe();
    if dest.is_file() && fs::read(&dest).ok().as_deref() == Some(bytes) {
        return Ok(dest);
    }
    fs::create_dir_all(daemon_dir()).map_err(|err| format!("创建临时目录失败: {err}"))?;
    match fs::write(&dest, bytes) {
        Ok(()) => Ok(dest),
        Err(err) if dest.is_file() && exe_running(&dest) => {
            let _ = err;
            Ok(dest)
        }
        Err(err) => Err(format!("解压 Daemon 失败: {err}")),
    }
}

pub fn remove_daemon() {
    let dest = daemon_exe();
    let _ = fs::remove_file(&dest);
    let _ = fs::remove_dir(daemon_dir());
}

fn daemon_dir() -> PathBuf {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    exe_dir().hash(&mut hasher);
    env::temp_dir()
        .join("nnuLessonHelper")
        .join(format!("{:x}", hasher.finish()))
}

pub fn spawn(exe: &Path, args: &[String]) -> Result<Child, String> {
    let mut command = Command::new(exe);
    command.args(args);
    command.current_dir(exe_dir());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
        .spawn()
        .map_err(|err| format!("启动 {} 失败: {err}", exe.display()))
}

pub fn wait_exe_gone(exe: &Path, timeout: Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        if !exe_running(exe) {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    !exe_running(exe)
}

pub fn exe_running(exe: &Path) -> bool {
    #[cfg(windows)]
    {
        windows_proc::exe_running(exe)
    }
    #[cfg(not(windows))]
    {
        let _ = exe;
        false
    }
}

#[cfg(windows)]
mod windows_proc {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::Path;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut core::ffi::c_void;
        fn Process32FirstW(snap: *mut core::ffi::c_void, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snap: *mut core::ffi::c_void, entry: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut core::ffi::c_void;
        fn QueryFullProcessImageNameW(
            process: *mut core::ffi::c_void,
            flags: u32,
            name: *mut u16,
            size: *mut u32,
        ) -> i32;
        fn CloseHandle(handle: *mut core::ffi::c_void) -> i32;
        fn GetCurrentProcessId() -> u32;
    }

    pub fn exe_running(exe: &Path) -> bool {
        let target = normalize(exe);
        let self_pid = unsafe { GetCurrentProcessId() };
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap as isize == -1 {
                return false;
            }
            let mut entry = ProcessEntry32W {
                dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
                cnt_usage: 0,
                th32_process_id: 0,
                th32_default_heap_id: 0,
                th32_module_id: 0,
                cnt_threads: 0,
                th32_parent_process_id: 0,
                pc_pri_class_base: 0,
                dw_flags: 0,
                sz_exe_file: [0; 260],
            };
            let mut ok = Process32FirstW(snap, &mut entry);
            while ok != 0 {
                let pid = entry.th32_process_id;
                if pid != 0
                    && pid != self_pid
                    && process_path(pid).is_some_and(|path| normalize(&path) == target)
                {
                    CloseHandle(snap);
                    return true;
                }
                ok = Process32NextW(snap, &mut entry);
            }
            CloseHandle(snap);
        }
        false
    }

    fn process_path(pid: u32) -> Option<std::path::PathBuf> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let mut buf = [0u16; 1024];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
            CloseHandle(handle);
            if ok == 0 || size == 0 {
                return None;
            }
            Some(std::path::PathBuf::from(OsString::from_wide(
                &buf[..size as usize],
            )))
        }
    }

    fn normalize(path: &Path) -> String {
        let mut text = path.to_string_lossy().replace('/', "\\").to_lowercase();
        if let Some(stripped) = text.strip_prefix(r"\\?\") {
            text = stripped.to_string();
        }
        text
    }
}
