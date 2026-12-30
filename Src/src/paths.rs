use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;

pub const VERSION: &str = "2";
pub const VERSION_STAMP: &str = concat!("nnuLessonHelper.version=", "2");

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
static EMBEDDED_DAEMON: OnceLock<&'static [u8]> = OnceLock::new();
static IPC_TOKEN: Mutex<Option<String>> = Mutex::new(None);
static HELPER_MUTEX: OnceLock<isize> = OnceLock::new();

pub fn keep_version() {
    debug_assert!(VERSION_STAMP.ends_with(VERSION));
    std::hint::black_box(VERSION);
    std::hint::black_box(VERSION_STAMP);
}

pub fn set_data_dir(dir: PathBuf) {
    let _ = DATA_DIR.set(dir);
}

pub fn set_embedded_daemon(bytes: &'static [u8]) {
    let _ = EMBEDDED_DAEMON.set(bytes);
}

pub fn init_daemon_args() {
    keep_version();
    let mut data_dir = None;
    let mut ipc = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--data-dir"
            && let Some(dir) = args.next()
        {
            data_dir = Some(PathBuf::from(dir));
        } else if arg == "--ipc"
            && let Some(token) = args.next()
        {
            ipc = Some(token);
        }
    }
    set_data_dir(data_dir.unwrap_or_else(app_data_dir));
    if let Some(token) = ipc.filter(|token| valid_uuid(token)) {
        set_ipc_token(token);
    } else if let Some(token) = read_ipc_token() {
        set_ipc_token(token);
    }
}

pub fn claim_helper_instance() -> bool {
    if let Ok(exe) = env::current_exe()
        && exe_running(&exe)
    {
        notify_helper_running();
        return false;
    }
    #[cfg(windows)]
    {
        if !windows_proc::claim_helper_mutex() {
            notify_helper_running();
            return false;
        }
    }
    true
}

fn notify_helper_running() {
    #[cfg(windows)]
    {
        windows_proc::message_box("Helper 已在运行");
    }
}

pub fn report_runtime_error(err: &str) {
    #[cfg(windows)]
    {
        windows_proc::message_box(err);
    }
    #[cfg(not(windows))]
    {
        let _ = err;
    }
}

pub fn helper_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn app_data_dir() -> PathBuf {
    env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(helper_dir)
        .join("FrostDragonMeow")
        .join("nnuLessonHelper")
}

pub fn exe_dir() -> PathBuf {
    DATA_DIR.get().cloned().unwrap_or_else(app_data_dir)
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
    exe_dir().join("Daemon.exe")
}

pub fn ipc_token() -> Option<String> {
    IPC_TOKEN.lock().ok().and_then(|guard| guard.clone())
}

pub fn set_ipc_token(token: String) {
    if let Ok(mut guard) = IPC_TOKEN.lock() {
        *guard = Some(token);
    }
}

pub fn load_ipc_token() -> Option<String> {
    let token = read_ipc_token()?;
    set_ipc_token(token.clone());
    Some(token)
}

pub fn create_ipc_token() -> Result<String, String> {
    clear_ipc_files()?;
    let token = new_uuid()?;
    let path = exe_dir().join(format!("{token}.ipc"));
    fs::write(&path, token.as_bytes()).map_err(|err| format!("写入 IPC 令牌失败: {err}"))?;
    set_ipc_token(token.clone());
    Ok(token)
}

pub fn clear_ipc_files() -> Result<(), String> {
    if let Ok(mut guard) = IPC_TOKEN.lock() {
        *guard = None;
    }
    let dir = exe_dir();
    if !dir.is_dir() {
        return Ok(());
    }
    let entries = fs::read_dir(&dir).map_err(|err| format!("读取数据目录失败: {err}"))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("读取数据目录失败: {err}"))?;
        let path = entry.path();
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ipc"))
        {
            fs::remove_file(&path).map_err(|err| format!("删除 {} 失败: {err}", path.display()))?;
        }
    }
    Ok(())
}

fn read_ipc_token() -> Option<String> {
    let entries = fs::read_dir(exe_dir()).ok()?;
    let mut found = None;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let is_ipc = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ipc"));
        if is_ipc && valid_uuid(stem) {
            if found.is_some() {
                return None;
            }
            found = Some(stem.to_string());
        }
    }
    found
}

fn valid_uuid(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() == 36
        && bytes[8] == b'-'
        && bytes[13] == b'-'
        && bytes[18] == b'-'
        && bytes[23] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 8 | 13 | 18 | 23) || byte.is_ascii_hexdigit())
}

fn new_uuid() -> Result<String, String> {
    #[cfg(windows)]
    {
        windows_proc::new_uuid()
    }
    #[cfg(not(windows))]
    {
        Err("当前系统不能生成 IPC 令牌".to_string())
    }
}

pub fn prepare_runtime() -> Result<PathBuf, String> {
    keep_version();
    fs::create_dir_all(exe_dir()).map_err(|err| format!("创建数据目录失败: {err}"))?;
    stop_legacy_temp_daemon();
    let dest = daemon_exe();
    let had_daemon = dest.is_file();
    if had_daemon {
        match daemon_version_matches(&dest) {
            Ok(true) => {
                if daemon_bytes_differ(&dest) {
                    stop_daemon_for_replace()?;
                    let _ = clear_ipc_files();
                }
                return prepare_daemon();
            }
            Ok(false) => {}
            Err(err) => return Err(err),
        }
    }
    stop_daemon_for_replace()?;
    wipe_data_dir()?;
    fs::create_dir_all(exe_dir()).map_err(|err| format!("创建数据目录失败: {err}"))?;
    let extracted = prepare_daemon()?;
    if !had_daemon {
        migrate_from_helper_dir();
    }
    Ok(extracted)
}

fn stop_daemon_for_replace() -> Result<(), String> {
    let dest = daemon_exe();
    if !exe_running(&dest) {
        return Ok(());
    }
    terminate_exe(&dest);
    if wait_exe_gone(&dest, Duration::from_secs(8)) {
        thread::sleep(Duration::from_millis(200));
        Ok(())
    } else {
        Err("无法终止正在运行的 Daemon, 不能删除旧文件".to_string())
    }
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
    fs::create_dir_all(exe_dir()).map_err(|err| format!("创建数据目录失败: {err}"))?;
    let tmp = dest.with_extension("exe.tmp");
    fs::write(&tmp, bytes).map_err(|err| format!("释放 Daemon 失败: {err}"))?;
    let bak = dest.with_extension("exe.bak");
    if dest.exists() {
        let _ = fs::remove_file(&bak);
        fs::rename(&dest, &bak).map_err(|err| format!("替换 Daemon 失败: {err}"))?;
    }
    match fs::rename(&tmp, &dest) {
        Ok(()) => {
            let _ = fs::remove_file(&bak);
            Ok(dest)
        }
        Err(err) => {
            if bak.exists() {
                let _ = fs::rename(&bak, &dest);
            }
            Err(format!("替换 Daemon 失败: {err}"))
        }
    }
}

fn daemon_bytes_differ(path: &Path) -> bool {
    let Some(bytes) = EMBEDDED_DAEMON.get().copied() else {
        return false;
    };
    fs::read(path).ok().as_deref() != Some(bytes)
}

fn daemon_version_matches(path: &Path) -> Result<bool, String> {
    let bytes = fs::read(path).map_err(|err| format!("读取 Daemon 失败: {err}"))?;
    Ok(contains_version_stamp(&bytes, VERSION_STAMP.as_bytes()))
}

fn contains_version_stamp(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .enumerate()
        .any(|(index, window)| {
            if window != needle {
                return false;
            }
            haystack
                .get(index + needle.len())
                .is_none_or(|next| !next.is_ascii_digit())
        })
}

fn wipe_data_dir() -> Result<(), String> {
    let dir = exe_dir();
    if !dir.is_dir() {
        return Ok(());
    }
    let entries = fs::read_dir(&dir).map_err(|err| format!("读取数据目录失败: {err}"))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("读取数据目录失败: {err}"))?;
        let path = entry.path();
        let result = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if result.is_err() {
            thread::sleep(Duration::from_millis(200));
            let retry = if path.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            retry.map_err(|err| format!("清理 {} 失败: {err}", path.display()))?;
        }
    }
    Ok(())
}

fn migrate_from_helper_dir() {
    let src_dir = helper_dir();
    if src_dir == exe_dir() {
        return;
    }
    for name in ["Cache.db", "auth.json", "daemon.log"] {
        let dest = exe_dir().join(name);
        let src = src_dir.join(name);
        if !dest.exists() && src.is_file() {
            let _ = fs::copy(&src, &dest);
        }
    }
}

fn stop_legacy_temp_daemon() {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    helper_dir().hash(&mut hasher);
    let legacy = env::temp_dir()
        .join("nnuLessonHelper")
        .join(format!("{:x}", hasher.finish()))
        .join("Daemon.exe");
    if exe_running(&legacy) {
        terminate_exe(&legacy);
        let _ = wait_exe_gone(&legacy, Duration::from_millis(3000));
    }
    let _ = fs::remove_file(&legacy);
    if let Some(dir) = legacy.parent() {
        let _ = fs::remove_dir(dir);
    }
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

pub fn terminate_exe(exe: &Path) {
    #[cfg(windows)]
    {
        windows_proc::terminate_exe(exe);
    }
    #[cfg(not(windows))]
    {
        let _ = exe;
    }
}

#[cfg(windows)]
mod windows_proc {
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

    const ERROR_ALREADY_EXISTS: u32 = 183;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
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
        fn TerminateProcess(process: *mut core::ffi::c_void, exit_code: u32) -> i32;
        fn CloseHandle(handle: *mut core::ffi::c_void) -> i32;
        fn GetCurrentProcessId() -> u32;
        fn CreateMutexW(
            attrs: *mut core::ffi::c_void,
            owner: i32,
            name: *const u16,
        ) -> *mut core::ffi::c_void;
        fn GetLastError() -> u32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(
            hwnd: *mut core::ffi::c_void,
            text: *const u16,
            caption: *const u16,
            flags: u32,
        ) -> i32;
    }

    #[link(name = "rpcrt4")]
    unsafe extern "system" {
        fn UuidCreate(uuid: *mut Guid) -> i32;
    }

    pub fn claim_helper_mutex() -> bool {
        let name: Vec<u16> = "Local\\FrostDragonMeow.nnuLessonHelper"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let handle = CreateMutexW(std::ptr::null_mut(), 1, name.as_ptr());
            if handle.is_null() {
                return false;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                return false;
            }
            let _ = super::HELPER_MUTEX.set(handle as isize);
            true
        }
    }

    pub fn message_box(text: &str) {
        let text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let caption: Vec<u16> = "nnuLessonHelper"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                caption.as_ptr(),
                0x0000_0040,
            );
        }
    }

    pub fn new_uuid() -> Result<String, String> {
        let mut guid = Guid {
            data1: 0,
            data2: 0,
            data3: 0,
            data4: [0; 8],
        };
        let status = unsafe { UuidCreate(&mut guid) };
        if status != 0 && status != 1824 {
            return Err("生成 IPC 令牌失败".to_string());
        }
        Ok(format!(
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            guid.data1,
            guid.data2,
            guid.data3,
            guid.data4[0],
            guid.data4[1],
            guid.data4[2],
            guid.data4[3],
            guid.data4[4],
            guid.data4[5],
            guid.data4[6],
            guid.data4[7]
        ))
    }

    pub fn exe_running(exe: &Path) -> bool {
        find_pid(exe).is_some()
    }

    pub fn terminate_exe(exe: &Path) {
        for pid in find_pids(exe) {
            unsafe {
                let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
                if handle.is_null() {
                    continue;
                }
                TerminateProcess(handle, 1);
                CloseHandle(handle);
            }
        }
    }

    fn find_pid(exe: &Path) -> Option<u32> {
        find_pids(exe).into_iter().next()
    }

    fn find_pids(exe: &Path) -> Vec<u32> {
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

    fn normalize(path: &Path) -> String {
        let mut text = path.to_string_lossy().replace('/', "\\").to_lowercase();
        if let Some(stripped) = text.strip_prefix(r"\\?\") {
            text = stripped.to_string();
        }
        text
    }
}
