use std::env;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread;
use std::time::Duration;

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

pub fn kill_exe(exe: &Path) {
    #[cfg(windows)]
    windows_kill::kill_exe(exe);
    #[cfg(not(windows))]
    {
        let _ = exe;
    }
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
        windows_kill::exe_running(exe)
    }
    #[cfg(not(windows))]
    {
        let _ = exe;
        false
    }
}

#[cfg(windows)]
mod windows_kill {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::Path;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const PROCESS_TERMINATE: u32 = 0x0001;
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
        fn TerminateProcess(process: *mut core::ffi::c_void, code: u32) -> i32;
        fn CloseHandle(handle: *mut core::ffi::c_void) -> i32;
        fn GetCurrentProcessId() -> u32;
    }

    pub fn exe_running(exe: &Path) -> bool {
        !matching_pids(exe).is_empty()
    }

    pub fn kill_exe(exe: &Path) {
        for pid in matching_pids(exe) {
            terminate(pid);
        }
    }

    fn matching_pids(exe: &Path) -> Vec<u32> {
        let target = normalize(exe);
        let self_pid = unsafe { GetCurrentProcessId() };
        let mut pids = Vec::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap as isize == -1 {
                return pids;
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
                    pids.push(pid);
                }
                ok = Process32NextW(snap, &mut entry);
            }
            CloseHandle(snap);
        }
        pids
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

    fn terminate(pid: u32) {
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if handle.is_null() {
                return;
            }
            let _ = TerminateProcess(handle, 1);
            CloseHandle(handle);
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
