use std::thread;
use std::time::{Duration, Instant};

use crate::ipc;

pub fn warmup(mut report: impl FnMut(f32, &str)) -> Result<(), String> {
    report(8.0, "检查本地识别引擎");
    if ipc::ocr_ping().is_ok() {
        report(100.0, "本地识别引擎已就绪");
        return Ok(());
    }
    report(28.0, "正在等待本地 OCR");
    let deadline = Instant::now() + Duration::from_secs(20);
    let started = Instant::now();
    while Instant::now() < deadline {
        let elapsed = started.elapsed().as_secs_f32() / 20.0;
        report(28.0 + elapsed.min(1.0) * 64.0, "正在加载本地 OCR");
        if ipc::ocr_ping().is_ok() {
            report(100.0, "本地识别引擎已就绪");
            return Ok(());
        }
        thread::sleep(Duration::from_millis(300));
    }
    Err("本地 OCR 管道没有就绪".to_string())
}

pub fn recognize(image: &[u8]) -> Result<String, String> {
    ipc::ocr_recognize(image)
}
