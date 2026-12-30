#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::env;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use reqwest::blocking::Client;
use serde::Deserialize;

const UPDATE_HOST: &str = "140.210.15.180";
const UPDATE_PORT: u16 = 17892;
const UPDATE_HEADER: &str = "X-Token";
const UPDATE_TOKEN: &str = "97df3b21e36484ab27107443dba0a2905a027ace28ee9d94";

include!("update_keys.rs");

static LANCHER_MUTEX: OnceLock<isize> = OnceLock::new();

#[derive(Deserialize)]
struct HashResponse {
    ok: bool,
    helper: Option<String>,
    daemon: Option<String>,
    helper_sig: Option<String>,
    daemon_sig: Option<String>,
    error: Option<String>,
}

fn main() {
    if !claim_lancher_instance() {
        message_box("Lancher 已在运行");
        return;
    }
    #[cfg(windows)]
    {
        winui::run();
    }
    #[cfg(not(windows))]
    {
        if let Err(err) = update_and_start(|_, _| {}) {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

fn claim_lancher_instance() -> bool {
    #[cfg(windows)]
    {
        winui::claim_mutex(
            "Local\\FrostDragonMeow.nnuLessonHelper.Lancher",
            &LANCHER_MUTEX,
        )
    }
    #[cfg(not(windows))]
    {
        true
    }
}

fn update_and_start(mut report: impl FnMut(u32, &str)) -> Result<(), String> {
    report(4, "正在准备数据目录");
    let dir = app_data_dir();
    fs::create_dir_all(&dir).map_err(|err| format!("创建数据目录失败: {err}"))?;
    let helper = dir.join("Helper.exe");
    let daemon = dir.join("Daemon.exe");

    report(10, "正在连接更新服务");
    let client = Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|err| format!("创建更新连接失败: {err}"))?;
    let hashes = fetch_hashes(&client)?;
    report(22, "正在核对本地文件");

    let helper_ok = file_trusted(&helper, &hashes.helper, &hashes.helper_sig)?;
    let daemon_ok = file_trusted(&daemon, &hashes.daemon, &hashes.daemon_sig)?;

    if !helper_ok {
        report(30, "正在更新 Helper.exe");
        terminate_image("Helper.exe");
        wait_image_gone("Helper.exe", Duration::from_secs(8))?;
        download_file(
            &client,
            "Helper.exe",
            &helper,
            &hashes.helper,
            &hashes.helper_sig,
            30,
            58,
            &mut report,
        )?;
    }

    if !daemon_ok {
        report(62, "正在更新 Daemon.exe");
        terminate_image("Daemon.exe");
        terminate_image("Helper.exe");
        wait_image_gone("Daemon.exe", Duration::from_secs(8))?;
        wait_image_gone("Helper.exe", Duration::from_secs(8))?;
        download_file(
            &client,
            "Daemon.exe",
            &daemon,
            &hashes.daemon,
            &hashes.daemon_sig,
            62,
            88,
            &mut report,
        )?;
        clear_runtime_files(&dir)?;
    }

    if !file_trusted(&helper, &hashes.helper, &hashes.helper_sig)?
        || !file_trusted(&daemon, &hashes.daemon, &hashes.daemon_sig)?
    {
        return Err("更新文件签名校验失败, 已停止更新".to_string());
    }

    report(94, "正在启动 Helper.exe");
    if !image_running("Helper.exe") {
        Command::new(&helper)
            .current_dir(&dir)
            .spawn()
            .map_err(|err| format!("启动 Helper.exe 失败: {err}"))?;
    }
    report(100, "更新完成");
    Ok(())
}

struct RemoteHashes {
    helper: String,
    daemon: String,
    helper_sig: String,
    daemon_sig: String,
}

fn fetch_hashes(client: &Client) -> Result<RemoteHashes, String> {
    let response = client
        .get(format!("http://{UPDATE_HOST}:{UPDATE_PORT}/hashes"))
        .header(UPDATE_HEADER, UPDATE_TOKEN)
        .send()
        .map_err(|err| format!("获取文件校验失败: {err}"))?;
    if !response.status().is_success() {
        return Err(format!("获取文件校验失败: HTTP {}", response.status()));
    }
    let body: HashResponse = response
        .json()
        .map_err(|err| format!("解析文件校验失败: {err}"))?;
    if !body.ok {
        return Err(body.error.unwrap_or_else(|| "更新服务拒绝请求".to_string()));
    }
    let helper = body
        .helper
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "更新服务没有返回 Helper.exe 校验".to_string())?;
    let daemon = body
        .daemon
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "更新服务没有返回 Daemon.exe 校验".to_string())?;
    let helper_sig = body
        .helper_sig
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "更新服务没有返回 Helper.exe 签名".to_string())?;
    let daemon_sig = body
        .daemon_sig
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "更新服务没有返回 Daemon.exe 签名".to_string())?;
    Ok(RemoteHashes {
        helper: helper.to_ascii_lowercase(),
        daemon: daemon.to_ascii_lowercase(),
        helper_sig: helper_sig.to_ascii_lowercase(),
        daemon_sig: daemon_sig.to_ascii_lowercase(),
    })
}

fn download_file(
    client: &Client,
    name: &str,
    dest: &Path,
    expect_hash: &str,
    expect_sig: &str,
    start: u32,
    end: u32,
    report: &mut impl FnMut(u32, &str),
) -> Result<(), String> {
    let mut response = client
        .get(format!("http://{UPDATE_HOST}:{UPDATE_PORT}/{name}"))
        .header(UPDATE_HEADER, UPDATE_TOKEN)
        .send()
        .map_err(|err| format!("下载 {name} 失败: {err}"))?;
    if !response.status().is_success() {
        return Err(format!("下载 {name} 失败: HTTP {}", response.status()));
    }
    let total = response.content_length().unwrap_or(0);
    let tmp = dest.with_extension("exe.tmp");
    let mut blob = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        let read = response
            .read(&mut buf)
            .map_err(|err| format!("下载 {name} 失败: {err}"))?;
        if read == 0 {
            break;
        }
        blob.extend_from_slice(&buf[..read]);
        done += read as u64;
        if total > 0 {
            let span = end.saturating_sub(start);
            let value = start + ((done.min(total) * u64::from(span)) / total) as u32;
            report(value, &format!("正在下载 {name}"));
        }
    }
    let plain = match decrypt_update(&blob) {
        Ok(plain) => plain,
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
    };
    if let Err(err) = fs::write(&tmp, &plain) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("写入 {name} 失败: {err}"));
    }
    match file_trusted(&tmp, expect_hash, expect_sig) {
        Ok(true) => {}
        Ok(false) | Err(_) => {
            let _ = fs::remove_file(&tmp);
            return Err(format!("{name} 签名校验失败, 已删除下载并停止更新"));
        }
    }
    replace_file(&tmp, dest).map_err(|err| format!("覆盖 {name} 失败: {err}"))?;
    Ok(())
}

fn replace_file(tmp: &Path, dest: &Path) -> Result<(), String> {
    if dest.exists() {
        fs::remove_file(dest).map_err(|err| err.to_string())?;
    }
    fs::rename(tmp, dest).map_err(|err| err.to_string())
}

fn file_trusted(path: &Path, expect_hash: &str, expect_sig: &str) -> Result<bool, String> {
    if !path.is_file() {
        return Ok(false);
    }
    let digest = file_sha256_digest(path)?;
    let hash = hex_encode(&digest);
    if hash != expect_hash {
        return Ok(false);
    }
    let signature = decode_hex(expect_sig)?;
    if signature.len() != 256 {
        return Err(format!(
            "{} 签名校验失败, 已停止更新",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("文件")
        ));
    }
    if verify_update_signature(&digest, &signature)? {
        Ok(true)
    } else {
        let _ = fs::remove_file(path);
        Err(format!(
            "{} 签名校验失败, 已停止更新",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("文件")
        ))
    }
}

fn file_sha256_digest(path: &Path) -> Result<[u8; 32], String> {
    let mut file = File::open(path).map_err(|err| err.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf).map_err(|err| err.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    hasher.finish_digest()
}

fn decrypt_update(blob: &[u8]) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    {
        update_crypto::decrypt_aes_gcm(blob)
    }
    #[cfg(not(windows))]
    {
        let _ = blob;
        Err("当前系统不支持更新解密".to_string())
    }
}

fn verify_update_signature(digest: &[u8; 32], signature: &[u8]) -> Result<bool, String> {
    #[cfg(windows)]
    {
        update_crypto::verify_rsa_pss(digest, signature)
    }
    #[cfg(not(windows))]
    {
        let _ = (digest, signature);
        Err("当前系统不支持更新签名校验".to_string())
    }
}

fn hex_encode(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(data.len() * 2);
    for byte in data {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex(text: &str) -> Result<Vec<u8>, String> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return Err("签名格式无效".to_string());
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(text.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let hi = hex_value(pair[0])?;
        let lo = hex_value(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_value(byte: u8) -> Result<u8, String> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err("签名格式无效".to_string()),
    }
}

fn clear_runtime_files(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Ok(());
    }
    let entries = fs::read_dir(dir).map_err(|err| format!("读取数据目录失败: {err}"))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("读取数据目录失败: {err}"))?;
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let drop = name == "cache.db"
            || name == "cache.db-wal"
            || name == "cache.db-shm"
            || path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("ipc"));
        if drop {
            fs::remove_file(&path).map_err(|err| format!("删除 {} 失败: {err}", path.display()))?;
        }
    }
    Ok(())
}

fn app_data_dir() -> PathBuf {
    env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("FrostDragonMeow")
        .join("nnuLessonHelper")
}

fn wait_image_gone(name: &str, timeout: Duration) -> Result<(), String> {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        if !image_running(name) {
            thread::sleep(Duration::from_millis(200));
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    if image_running(name) {
        Err(format!("无法终止正在运行的 {name}"))
    } else {
        Ok(())
    }
}

fn image_running(name: &str) -> bool {
    #[cfg(windows)]
    {
        winui::image_running(name)
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        false
    }
}

fn terminate_image(name: &str) {
    #[cfg(windows)]
    {
        winui::terminate_image(name);
    }
    #[cfg(not(windows))]
    {
        let _ = name;
    }
}

fn message_box(text: &str) {
    #[cfg(windows)]
    {
        winui::message_box(text);
    }
    #[cfg(not(windows))]
    {
        eprintln!("{text}");
    }
}

struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    filled: usize,
    length: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buffer: [0; 64],
            filled: 0,
            length: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.length += data.len() as u64;
        if self.filled > 0 {
            let need = 64 - self.filled;
            let take = need.min(data.len());
            self.buffer[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled == 64 {
                compress(&mut self.state, &self.buffer);
                self.filled = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            compress(&mut self.state, &block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.filled = data.len();
        }
    }

    fn finish_digest(mut self) -> Result<[u8; 32], String> {
        let bit_len = self.length.saturating_mul(8);
        self.buffer[self.filled] = 0x80;
        self.filled += 1;
        if self.filled > 56 {
            self.buffer[self.filled..].fill(0);
            compress(&mut self.state, &self.buffer);
            self.filled = 0;
        }
        self.buffer[self.filled..56].fill(0);
        self.buffer[56..].copy_from_slice(&bit_len.to_be_bytes());
        compress(&mut self.state, &self.buffer);
        let mut out = [0u8; 32];
        for (index, word) in self.state.iter().enumerate() {
            out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        Ok(out)
    }
}

fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut w = [0u32; 64];
    for (index, chunk) in block.chunks_exact(4).enumerate() {
        w[index] = u32::from_be_bytes(chunk.try_into().unwrap_or([0; 4]));
    }
    for index in 16..64 {
        let s0 =
            w[index - 15].rotate_right(7) ^ w[index - 15].rotate_right(18) ^ (w[index - 15] >> 3);
        let s1 =
            w[index - 2].rotate_right(17) ^ w[index - 2].rotate_right(19) ^ (w[index - 2] >> 10);
        w[index] = w[index - 16]
            .wrapping_add(s0)
            .wrapping_add(w[index - 7])
            .wrapping_add(s1);
    }
    let mut a = state[0];
    let mut b = state[1];
    let mut c = state[2];
    let mut d = state[3];
    let mut e = state[4];
    let mut f = state[5];
    let mut g = state[6];
    let mut h = state[7];
    for index in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ ((!e) & g);
        let temp1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(K[index])
            .wrapping_add(w[index]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = s0.wrapping_add(maj);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }
    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

#[cfg(windows)]
mod update_crypto {
    use super::{UPDATE_AES_KEY, UPDATE_RSA_EXPONENT, UPDATE_RSA_MODULUS};

    const BCRYPT_PAD_PSS: u32 = 0x0000_0008;
    const BCRYPT_RSAPUBLIC_MAGIC: u32 = 0x3141_5352;

    #[repr(C)]
    struct BcryptPssPaddingInfo {
        alg_id: *const u16,
        salt_len: u32,
    }

    #[repr(C)]
    struct BcryptAuthInfo {
        size: u32,
        version: u32,
        nonce: *mut u8,
        nonce_len: u32,
        auth_data: *mut u8,
        auth_data_len: u32,
        tag: *mut u8,
        tag_len: u32,
        mac_context: *mut u8,
        mac_context_len: u32,
        aad_len: u32,
        data_len: u64,
        flags: u32,
    }

    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptOpenAlgorithmProvider(
            algorithm: *mut *mut core::ffi::c_void,
            alg_id: *const u16,
            implementation: *const u16,
            flags: u32,
        ) -> i32;
        fn BCryptCloseAlgorithmProvider(algorithm: *mut core::ffi::c_void, flags: u32) -> i32;
        fn BCryptSetProperty(
            object: *mut core::ffi::c_void,
            property: *const u16,
            input: *const u8,
            input_len: u32,
            flags: u32,
        ) -> i32;
        fn BCryptGenerateSymmetricKey(
            algorithm: *mut core::ffi::c_void,
            key: *mut *mut core::ffi::c_void,
            key_object: *mut u8,
            key_object_len: u32,
            secret: *const u8,
            secret_len: u32,
            flags: u32,
        ) -> i32;
        fn BCryptDestroyKey(key: *mut core::ffi::c_void) -> i32;
        fn BCryptDecrypt(
            key: *mut core::ffi::c_void,
            input: *const u8,
            input_len: u32,
            padding: *const core::ffi::c_void,
            iv: *mut u8,
            iv_len: u32,
            output: *mut u8,
            output_len: u32,
            result: *mut u32,
            flags: u32,
        ) -> i32;
        fn BCryptImportKeyPair(
            algorithm: *mut core::ffi::c_void,
            import_key: *mut core::ffi::c_void,
            blob_type: *const u16,
            key: *mut *mut core::ffi::c_void,
            input: *const u8,
            input_len: u32,
            flags: u32,
        ) -> i32;
        fn BCryptVerifySignature(
            key: *mut core::ffi::c_void,
            padding: *const core::ffi::c_void,
            hash: *const u8,
            hash_len: u32,
            signature: *const u8,
            signature_len: u32,
            flags: u32,
        ) -> i32;
    }

    pub fn decrypt_aes_gcm(blob: &[u8]) -> Result<Vec<u8>, String> {
        if blob.len() < 28 {
            return Err("更新文件解密失败, 已停止更新".to_string());
        }
        let nonce_len = 12usize;
        let tag_len = 16usize;
        let cipher_len = blob.len() - nonce_len - tag_len;
        let mut nonce = blob[..nonce_len].to_vec();
        let cipher = &blob[nonce_len..nonce_len + cipher_len];
        let mut tag = blob[nonce_len + cipher_len..].to_vec();
        let mut plain = vec![0u8; cipher_len];
        unsafe {
            let mut algorithm = std::ptr::null_mut();
            check(
                BCryptOpenAlgorithmProvider(
                    &mut algorithm,
                    wide("AES").as_ptr(),
                    std::ptr::null(),
                    0,
                ),
                "更新文件解密失败, 已停止更新",
            )?;
            let mode = wide("ChainingModeGCM");
            let status = BCryptSetProperty(
                algorithm,
                wide("ChainingMode").as_ptr(),
                mode.as_ptr() as *const u8,
                (mode.len() * 2) as u32,
                0,
            );
            if status < 0 {
                BCryptCloseAlgorithmProvider(algorithm, 0);
                return Err("更新文件解密失败, 已停止更新".to_string());
            }
            let mut key = std::ptr::null_mut();
            let status = BCryptGenerateSymmetricKey(
                algorithm,
                &mut key,
                std::ptr::null_mut(),
                0,
                UPDATE_AES_KEY.as_ptr(),
                UPDATE_AES_KEY.len() as u32,
                0,
            );
            if status < 0 {
                BCryptCloseAlgorithmProvider(algorithm, 0);
                return Err("更新文件解密失败, 已停止更新".to_string());
            }
            let mut info = BcryptAuthInfo {
                size: std::mem::size_of::<BcryptAuthInfo>() as u32,
                version: 1,
                nonce: nonce.as_mut_ptr(),
                nonce_len: nonce_len as u32,
                auth_data: std::ptr::null_mut(),
                auth_data_len: 0,
                tag: tag.as_mut_ptr(),
                tag_len: tag_len as u32,
                mac_context: std::ptr::null_mut(),
                mac_context_len: 0,
                aad_len: 0,
                data_len: 0,
                flags: 0,
            };
            let mut written = 0u32;
            let status = BCryptDecrypt(
                key,
                cipher.as_ptr(),
                cipher_len as u32,
                &mut info as *mut BcryptAuthInfo as *const core::ffi::c_void,
                std::ptr::null_mut(),
                0,
                plain.as_mut_ptr(),
                plain.len() as u32,
                &mut written,
                0,
            );
            BCryptDestroyKey(key);
            BCryptCloseAlgorithmProvider(algorithm, 0);
            if status < 0 || written as usize != cipher_len {
                return Err("更新文件解密失败, 已停止更新".to_string());
            }
        }
        Ok(plain)
    }

    pub fn verify_rsa_pss(digest: &[u8; 32], signature: &[u8]) -> Result<bool, String> {
        let mut blob =
            Vec::with_capacity(24 + UPDATE_RSA_EXPONENT.len() + UPDATE_RSA_MODULUS.len());
        blob.extend_from_slice(&BCRYPT_RSAPUBLIC_MAGIC.to_le_bytes());
        blob.extend_from_slice(&2048u32.to_le_bytes());
        blob.extend_from_slice(&(UPDATE_RSA_EXPONENT.len() as u32).to_le_bytes());
        blob.extend_from_slice(&(UPDATE_RSA_MODULUS.len() as u32).to_le_bytes());
        blob.extend_from_slice(&0u32.to_le_bytes());
        blob.extend_from_slice(&0u32.to_le_bytes());
        blob.extend_from_slice(&UPDATE_RSA_EXPONENT);
        blob.extend_from_slice(&UPDATE_RSA_MODULUS);
        unsafe {
            let mut algorithm = std::ptr::null_mut();
            check(
                BCryptOpenAlgorithmProvider(
                    &mut algorithm,
                    wide("RSA").as_ptr(),
                    std::ptr::null(),
                    0,
                ),
                "更新文件签名校验失败, 已停止更新",
            )?;
            let mut key = std::ptr::null_mut();
            let status = BCryptImportKeyPair(
                algorithm,
                std::ptr::null_mut(),
                wide("RSAPUBLICBLOB").as_ptr(),
                &mut key,
                blob.as_ptr(),
                blob.len() as u32,
                0,
            );
            if status < 0 {
                BCryptCloseAlgorithmProvider(algorithm, 0);
                return Err("更新文件签名校验失败, 已停止更新".to_string());
            }
            let sha = wide("SHA256");
            let padding = BcryptPssPaddingInfo {
                alg_id: sha.as_ptr(),
                salt_len: 32,
            };
            let status = BCryptVerifySignature(
                key,
                &padding as *const BcryptPssPaddingInfo as *const core::ffi::c_void,
                digest.as_ptr(),
                digest.len() as u32,
                signature.as_ptr(),
                signature.len() as u32,
                BCRYPT_PAD_PSS,
            );
            BCryptDestroyKey(key);
            BCryptCloseAlgorithmProvider(algorithm, 0);
            Ok(status >= 0)
        }
    }

    fn check(status: i32, message: &str) -> Result<(), String> {
        if status < 0 {
            Err(message.to_string())
        } else {
            Ok(())
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

#[cfg(windows)]
mod winui {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::thread;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const PROCESS_TERMINATE: u32 = 0x0001;
    const ERROR_ALREADY_EXISTS: u32 = 183;
    const WM_DESTROY: u32 = 0x0002;
    const WM_CLOSE: u32 = 0x0010;
    const WM_APP_PROGRESS: u32 = 0x8001;
    const WM_APP_DONE: u32 = 0x8002;
    const WM_APP_FAIL: u32 = 0x8003;
    const PBM_SETRANGE32: u32 = 0x0406;
    const PBM_SETPOS: u32 = 0x0402;
    const WS_OVERLAPPED: u32 = 0x0000_0000;
    const WS_CAPTION: u32 = 0x00C0_0000;
    const WS_SYSMENU: u32 = 0x0008_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;
    const WS_CHILD: u32 = 0x4000_0000;
    const WS_MINIMIZEBOX: u32 = 0x0002_0000;
    const CW_USEDEFAULT: i32 = 0x8000_0000_u32 as i32;
    const IDC_ARROW: *const u16 = 32512 as *const u16;
    const COLOR_WINDOW: i32 = 5;
    const SW_SHOW: i32 = 5;

    static HWND_MAIN: AtomicIsize = AtomicIsize::new(0);
    static HWND_BAR: AtomicIsize = AtomicIsize::new(0);
    static HWND_TEXT: AtomicIsize = AtomicIsize::new(0);
    static FAILED: AtomicBool = AtomicBool::new(false);

    fn slot_hwnd(slot: &AtomicIsize) -> *mut core::ffi::c_void {
        slot.load(Ordering::SeqCst) as *mut core::ffi::c_void
    }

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

    #[repr(C)]
    struct WndClassW {
        style: u32,
        wnd_proc:
            Option<unsafe extern "system" fn(*mut core::ffi::c_void, u32, usize, isize) -> isize>,
        cls_extra: i32,
        wnd_extra: i32,
        instance: *mut core::ffi::c_void,
        icon: *mut core::ffi::c_void,
        cursor: *mut core::ffi::c_void,
        background: *mut core::ffi::c_void,
        menu_name: *const u16,
        class_name: *const u16,
    }

    #[repr(C)]
    struct Msg {
        hwnd: *mut core::ffi::c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt_x: i32,
        pt_y: i32,
    }

    #[repr(C)]
    struct InitCommonControlsEx {
        size: u32,
        icc: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut core::ffi::c_void;
        fn Process32FirstW(snap: *mut core::ffi::c_void, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snap: *mut core::ffi::c_void, entry: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut core::ffi::c_void;
        fn TerminateProcess(process: *mut core::ffi::c_void, exit_code: u32) -> i32;
        fn CloseHandle(handle: *mut core::ffi::c_void) -> i32;
        fn GetCurrentProcessId() -> u32;
        fn CreateMutexW(
            attrs: *mut core::ffi::c_void,
            owner: i32,
            name: *const u16,
        ) -> *mut core::ffi::c_void;
        fn GetLastError() -> u32;
        fn GetModuleHandleW(name: *const u16) -> *mut core::ffi::c_void;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(
            hwnd: *mut core::ffi::c_void,
            text: *const u16,
            caption: *const u16,
            flags: u32,
        ) -> i32;
        fn RegisterClassW(class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: *mut core::ffi::c_void,
            menu: *mut core::ffi::c_void,
            instance: *mut core::ffi::c_void,
            param: *mut core::ffi::c_void,
        ) -> *mut core::ffi::c_void;
        fn DefWindowProcW(
            hwnd: *mut core::ffi::c_void,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize;
        fn GetMessageW(msg: *mut Msg, hwnd: *mut core::ffi::c_void, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostQuitMessage(code: i32);
        fn PostMessageW(
            hwnd: *mut core::ffi::c_void,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> i32;
        fn SendMessageW(
            hwnd: *mut core::ffi::c_void,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize;
        fn SetWindowTextW(hwnd: *mut core::ffi::c_void, text: *const u16) -> i32;
        fn ShowWindow(hwnd: *mut core::ffi::c_void, cmd: i32) -> i32;
        fn UpdateWindow(hwnd: *mut core::ffi::c_void) -> i32;
        fn LoadCursorW(
            instance: *mut core::ffi::c_void,
            name: *const u16,
        ) -> *mut core::ffi::c_void;
        fn DestroyWindow(hwnd: *mut core::ffi::c_void) -> i32;
    }

    #[link(name = "comctl32")]
    unsafe extern "system" {
        fn InitCommonControlsEx(info: *const InitCommonControlsEx) -> i32;
    }

    pub fn claim_mutex(name: &str, slot: &OnceLock<isize>) -> bool {
        let name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let handle = CreateMutexW(std::ptr::null_mut(), 1, name.as_ptr());
            if handle.is_null() {
                return false;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                return false;
            }
            let _ = slot.set(handle as isize);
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

    pub fn image_running(name: &str) -> bool {
        !find_image_pids(name).is_empty()
    }

    pub fn terminate_image(name: &str) {
        for pid in find_image_pids(name) {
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

    pub fn run() {
        unsafe {
            let icc = InitCommonControlsEx {
                size: std::mem::size_of::<InitCommonControlsEx>() as u32,
                icc: 0x0000_0020,
            };
            InitCommonControlsEx(&icc);
            let instance = GetModuleHandleW(std::ptr::null());
            let class_name = wide("NnuLessonHelperLancher");
            let class = WndClassW {
                style: 0,
                wnd_proc: Some(wnd_proc),
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                icon: std::ptr::null_mut(),
                cursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                background: (COLOR_WINDOW + 1) as *mut core::ffi::c_void,
                menu_name: std::ptr::null(),
                class_name: class_name.as_ptr(),
            };
            RegisterClassW(&class);
            let title = wide("nnuLessonHelper");
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                420,
                140,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null_mut(),
            );
            HWND_MAIN.store(hwnd as isize, Ordering::SeqCst);
            let text = wide("正在检查更新");
            let text_hwnd = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                text.as_ptr(),
                WS_CHILD | WS_VISIBLE,
                16,
                16,
                372,
                24,
                hwnd,
                std::ptr::null_mut(),
                instance,
                std::ptr::null_mut(),
            );
            HWND_TEXT.store(text_hwnd as isize, Ordering::SeqCst);
            let bar = CreateWindowExW(
                0,
                wide("msctls_progress32").as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE,
                16,
                52,
                372,
                22,
                hwnd,
                std::ptr::null_mut(),
                instance,
                std::ptr::null_mut(),
            );
            HWND_BAR.store(bar as isize, Ordering::SeqCst);
            SendMessageW(bar, PBM_SETRANGE32, 0, 100);
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
            thread::spawn(|| {
                let hwnd = HWND_MAIN.load(Ordering::SeqCst);
                let result = super::update_and_start(|value, text| {
                    post_progress(hwnd, value, text);
                });
                match result {
                    Ok(()) => {
                        PostMessageW(hwnd as *mut core::ffi::c_void, WM_APP_DONE, 0, 0);
                    }
                    Err(err) => {
                        let boxed = Box::into_raw(Box::new(err)) as isize;
                        PostMessageW(hwnd as *mut core::ffi::c_void, WM_APP_FAIL, 0, boxed);
                    }
                }
            });
            let mut msg = Msg {
                hwnd: std::ptr::null_mut(),
                message: 0,
                wparam: 0,
                lparam: 0,
                time: 0,
                pt_x: 0,
                pt_y: 0,
            };
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn post_progress(hwnd: isize, value: u32, text: &str) {
        let boxed = Box::into_raw(Box::new(text.to_string())) as isize;
        unsafe {
            PostMessageW(
                hwnd as *mut core::ffi::c_void,
                WM_APP_PROGRESS,
                value as usize,
                boxed,
            );
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: *mut core::ffi::c_void,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        match msg {
            WM_APP_PROGRESS => {
                let text = unsafe { Box::from_raw(lparam as *mut String) };
                unsafe {
                    SendMessageW(slot_hwnd(&HWND_BAR), PBM_SETPOS, wparam, 0);
                    let wide = wide(&text);
                    SetWindowTextW(slot_hwnd(&HWND_TEXT), wide.as_ptr());
                }
                0
            }
            WM_APP_DONE => {
                unsafe {
                    DestroyWindow(hwnd);
                }
                0
            }
            WM_APP_FAIL => {
                let err = unsafe { Box::from_raw(lparam as *mut String) };
                unsafe {
                    FAILED.store(true, Ordering::SeqCst);
                    let wide = wide(&err);
                    SetWindowTextW(slot_hwnd(&HWND_TEXT), wide.as_ptr());
                }
                message_box(&err);
                0
            }
            WM_CLOSE => {
                unsafe {
                    DestroyWindow(hwnd);
                }
                0
            }
            WM_DESTROY => {
                unsafe {
                    PostQuitMessage(if FAILED.load(Ordering::SeqCst) { 1 } else { 0 });
                }
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn find_image_pids(name: &str) -> Vec<u32> {
        let target = name.to_ascii_lowercase();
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
                if pid != 0 && pid != self_pid {
                    let len = entry
                        .sz_exe_file
                        .iter()
                        .position(|&ch| ch == 0)
                        .unwrap_or(entry.sz_exe_file.len());
                    let exe = OsString::from_wide(&entry.sz_exe_file[..len])
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    if exe == target {
                        pids.push(pid);
                    }
                }
                ok = Process32NextW(snap, &mut entry);
            }
            CloseHandle(snap);
        }
        pids
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }
}
