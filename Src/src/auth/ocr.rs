use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};

use crate::ipc::OCR_CHARSET;

const PING_KEEPALIVE: Duration = Duration::from_secs(30);
const OCR_HOST: &str = "140.210.15.180";
const OCR_PORT: u16 = 17891;
const OCR_HEADER: &str = "X-Token";
const OCR_TOKEN: &str = "fba082d8f9a9b4da5ddd346b941f52f1c5f4182a75ac01a0";

static CLIENT: OnceLock<Client> = OnceLock::new();

#[derive(Serialize)]
struct RecognizeRequest {
    image: String,
    charset: String,
}

#[derive(Deserialize)]
struct OcrResponse {
    ok: bool,
    text: Option<String>,
    error: Option<String>,
}

pub fn warmup(mut report: impl FnMut(f32, &str)) -> Result<(), String> {
    report(8.0, "检查远程识别服务");
    if ping().is_ok() {
        report(100.0, "远程识别服务已就绪");
        return Ok(());
    }
    report(28.0, "正在连接远程 OCR");
    let deadline = Instant::now() + Duration::from_secs(8);
    let started = Instant::now();
    let mut last = "远程 OCR 未就绪".to_string();
    while Instant::now() < deadline {
        let elapsed = started.elapsed().as_secs_f32() / 8.0;
        report(28.0 + elapsed.min(1.0) * 64.0, "正在连接远程 OCR");
        match ping() {
            Ok(()) => {
                report(100.0, "远程识别服务已就绪");
                return Ok(());
            }
            Err(err) => last = err,
        }
        thread::sleep(Duration::from_millis(200));
    }
    Err(last)
}

pub fn start_keepalive() {
    thread::spawn(|| {
        loop {
            thread::sleep(PING_KEEPALIVE);
            let _ = ping();
        }
    });
}

pub fn ping() -> Result<(), String> {
    let response = client()
        .get(format!("http://{OCR_HOST}:{OCR_PORT}/ping"))
        .header(OCR_HEADER, OCR_TOKEN)
        .send()
        .map_err(|err| format!("连接远程 OCR 失败: {err}"))?;
    parse_ok(response).map(|_| ())
}

pub fn recognize(image: &[u8]) -> Result<String, String> {
    let body = RecognizeRequest {
        image: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, image),
        charset: OCR_CHARSET.to_string(),
    };
    let response = client()
        .post(format!("http://{OCR_HOST}:{OCR_PORT}/recognize"))
        .header(OCR_HEADER, OCR_TOKEN)
        .json(&body)
        .send()
        .map_err(|err| format!("远程 OCR 识别失败: {err}"))?;
    parse_ok(response)?
        .text
        .filter(|text| !text.is_empty())
        .ok_or_else(|| "OCR 没有识别出验证码".to_string())
}

fn parse_ok(response: reqwest::blocking::Response) -> Result<OcrResponse, String> {
    let status = response.status();
    let body: OcrResponse = response
        .json()
        .map_err(|err| format!("远程 OCR 响应无法解析: {err}"))?;
    if status.as_u16() == 401 {
        return Err("远程 OCR 拒绝访问".to_string());
    }
    if body.ok {
        Ok(body)
    } else {
        Err(body
            .error
            .unwrap_or_else(|| format!("远程 OCR 返回 {status}")))
    }
}

fn client() -> &'static Client {
    CLIENT.get_or_init(|| {
        Client::builder()
            .timeout(Duration::from_secs(15))
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}
