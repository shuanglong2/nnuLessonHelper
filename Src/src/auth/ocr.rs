use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::Value;

use crate::paths;

const OCR_BASE: &str = "http://127.0.0.1:8000";
const CHARSET: &str = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

static STARTED: Mutex<bool> = Mutex::new(false);

pub fn warmup(mut report: impl FnMut(f32, &str)) -> Result<(), String> {
    report(8.0, "检查本地识别引擎");
    if status_ok() {
        report(100.0, "本地识别引擎已就绪");
        return Ok(());
    }
    report(28.0, "正在启动本地 ddddocr");
    start_server()?;
    let deadline = Instant::now() + Duration::from_secs(20);
    let started = Instant::now();
    while Instant::now() < deadline {
        let elapsed = started.elapsed().as_secs_f32() / 20.0;
        report(28.0 + elapsed.min(1.0) * 64.0, "正在加载本地 ddddocr");
        if status_ok() {
            report(100.0, "本地识别引擎已就绪");
            return Ok(());
        }
        thread::sleep(Duration::from_millis(300));
    }
    Err("本地 ddddocr 没有在 127.0.0.1:8000 就绪".to_string())
}

pub fn recognize(image: &[u8]) -> Result<String, String> {
    ensure_server()?;
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|err| format!("创建识别客户端失败: {err}"))?;
    let body = serde_json::json!({
        "image": base64::engine::general_purpose::STANDARD.encode(image),
        "charset_range": CHARSET,
    });
    let response = client
        .post(format!("{OCR_BASE}/ocr"))
        .json(&body)
        .send()
        .map_err(|err| format!("ddddocr 请求失败: {err}"))?;
    let value: Value = response
        .json()
        .map_err(|err| format!("ddddocr 返回无法解析: {err}"))?;
    if value["code"].as_u64() != Some(200) {
        let msg = value["msg"].as_str().unwrap_or("识别失败");
        return Err(format!("ddddocr {msg}"));
    }
    let text = value["data"]["text"].as_str().unwrap_or("").trim();
    let cleaned: String = text
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    if cleaned.is_empty() {
        return Err("ddddocr 没有识别出验证码".to_string());
    }
    Ok(cleaned)
}

fn ensure_server() -> Result<(), String> {
    if status_ok() {
        return Ok(());
    }
    start_server()?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if status_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(300));
    }
    Err("本地 ddddocr 没有在 127.0.0.1:8000 就绪".to_string())
}

fn status_ok() -> bool {
    let Ok(client) = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
    else {
        return false;
    };
    let Ok(response) = client.get(format!("{OCR_BASE}/status")).send() else {
        return false;
    };
    let Ok(value) = response.json::<Value>() else {
        return false;
    };
    value["code"].as_u64() == Some(200)
}

fn start_server() -> Result<(), String> {
    let mut started = STARTED
        .lock()
        .map_err(|_| "ddddocr 启动锁失败".to_string())?;
    if *started || status_ok() {
        *started = true;
        return Ok(());
    }
    let exe = paths::ddddocr_exe();
    if !exe.is_file() {
        return Err(format!("找不到 ddddocr: {}", exe.display()));
    }
    let mut command = Command::new(&exe);
    command
        .args(["--address", "127.0.0.1:8000", "--ocr"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
        .spawn()
        .map_err(|err| format!("启动 {} 失败: {err}", exe.display()))?;
    *started = true;
    Ok(())
}
