use std::thread;

use interprocess::local_socket::{GenericNamespaced, ListenerOptions, prelude::*};
use nnu_lesson_helper::auth::ocr;
use nnu_lesson_helper::backend;
use nnu_lesson_helper::ipc::{self, DaemonRequest, DaemonResponse};
use nnu_lesson_helper::paths;
use nnu_lesson_helper::rush;

fn main() {
    if let Err(err) = start_ocr() {
        eprintln!("{err}");
        stop_ocr();
        std::process::exit(1);
    }
    if let Err(err) = ocr::warmup(|_, _| {}) {
        eprintln!("{err}");
        stop_ocr();
        std::process::exit(1);
    }
    thread::spawn(|| rush::run_loop(false));
    let result = serve();
    stop_ocr();
    if let Err(err) = result {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

fn start_ocr() -> Result<(), String> {
    if ipc::ocr_ping().is_ok() {
        return Ok(());
    }
    let exe = paths::ocr_exe();
    if !exe.is_file() {
        return Err(format!("找不到 {}", exe.display()));
    }
    paths::spawn(&exe, &["--pipe", &ipc::ocr_pipe()])?;
    Ok(())
}

fn stop_ocr() {
    let exe = paths::ocr_exe();
    paths::kill_exe(&exe);
    let _ = paths::wait_exe_gone(&exe, std::time::Duration::from_millis(800));
}

fn serve() -> Result<(), String> {
    let name = ipc::daemon_pipe();
    let ns_name = name
        .as_str()
        .to_ns_name::<GenericNamespaced>()
        .map_err(|err| format!("管道名无效: {err}"))?;
    let listener = ListenerOptions::new()
        .name(ns_name)
        .create_sync()
        .map_err(|err| format!("创建 Daemon 管道失败: {err}"))?;
    for conn in listener.incoming() {
        match conn {
            Ok(mut stream) => {
                let request: DaemonRequest = match ipc::read_json(&mut stream) {
                    Ok(request) => request,
                    Err(err) => {
                        let _ = ipc::write_json(&mut stream, &DaemonResponse::err(err));
                        continue;
                    }
                };
                let stop = matches!(request, DaemonRequest::Shutdown);
                let response = backend::handle(request);
                let _ = ipc::write_json(&mut stream, &response);
                if stop {
                    break;
                }
            }
            Err(err) => eprintln!("Daemon accept error: {err}"),
        }
    }
    Ok(())
}
