use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use interprocess::local_socket::{GenericNamespaced, ListenerOptions, Stream, prelude::*};
use nnu_lesson_helper::auth::ocr;
use nnu_lesson_helper::backend;
use nnu_lesson_helper::health;
use nnu_lesson_helper::ipc::{self, DaemonRequest, DaemonResponse};
use nnu_lesson_helper::log;
use nnu_lesson_helper::paths;
use nnu_lesson_helper::rush;
use nnu_lesson_helper::store;

static STOP: AtomicBool = AtomicBool::new(false);

fn main() {
    log::init();
    if let Err(err) = start_ocr() {
        log::write(&err);
        stop_ocr();
        std::process::exit(1);
    }
    if let Err(err) = ocr::warmup(|_, _| {}) {
        log::write(&err);
        stop_ocr();
        std::process::exit(1);
    }
    log::write("OCR 已就绪");
    store::purge_rush_jobs();
    health::start();
    thread::spawn(|| rush::run_loop(false));
    let result = serve();
    stop_ocr();
    log::write("Daemon 退出");
    if let Err(err) = result {
        log::write(&err);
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
    let _ = ipc::ocr_shutdown();
    let _ = paths::wait_exe_gone(&paths::ocr_exe(), std::time::Duration::from_millis(1500));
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
    log::write("Daemon 管道已就绪");
    for conn in listener.incoming() {
        if STOP.load(Ordering::SeqCst) {
            break;
        }
        match conn {
            Ok(stream) => {
                thread::spawn(move || handle_conn(stream));
            }
            Err(err) => log::write(&format!("Daemon accept error: {err}")),
        }
    }
    Ok(())
}

fn handle_conn(mut stream: Stream) {
    let request: DaemonRequest = match ipc::read_json(&mut stream) {
        Ok(request) => request,
        Err(err) => {
            let _ = ipc::write_json(&mut stream, &DaemonResponse::err(err));
            return;
        }
    };
    let stop = matches!(request, DaemonRequest::Shutdown);
    if !matches!(
        request,
        DaemonRequest::Ping | DaemonRequest::Health | DaemonRequest::ListJobs
    ) {
        log::write(&request_note(&request));
    }
    let response = backend::handle(request);
    if !response.ok
        && let Some(err) = &response.error
    {
        log::write(&format!("请求失败: {err}"));
    }
    let _ = ipc::write_json(&mut stream, &response);
    if stop {
        STOP.store(true, Ordering::SeqCst);
        log::write("收到终止请求");
        let _ = ipc::connect(&ipc::daemon_pipe());
    }
}

fn request_note(request: &DaemonRequest) -> String {
    match request {
        DaemonRequest::Ping => "Ping".to_string(),
        DaemonRequest::Health => "服务器状态".to_string(),
        DaemonRequest::Resume => "恢复登录".to_string(),
        DaemonRequest::Login { username, .. } => format!("登录 {username}"),
        DaemonRequest::Logout => "退出登录".to_string(),
        DaemonRequest::Snapshot => "读取快照".to_string(),
        DaemonRequest::Courses { query } => format!("查询课程 {}", query.kind.label()),
        DaemonRequest::Selected => "读取已选".to_string(),
        DaemonRequest::Timetable => "读取课表".to_string(),
        DaemonRequest::Unarranged => "读取未安排".to_string(),
        DaemonRequest::Unsuccessful => "读取落选".to_string(),
        DaemonRequest::Cascade { kind } => format!("读取筛选项 {}", kind.label()),
        DaemonRequest::TestClasses {
            teaching_class_id, ..
        } => format!("读取实验班 {teaching_class_id}"),
        DaemonRequest::ClassFree { teaching_class_id } => format!("读取余量 {teaching_class_id}"),
        DaemonRequest::Choose {
            teaching_class_id, ..
        } => format!("手动选课 {teaching_class_id}"),
        DaemonRequest::Drop { teaching_class_id } => format!("手动退课 {teaching_class_id}"),
        DaemonRequest::ListJobs => "读取任务列队".to_string(),
        DaemonRequest::Enqueue { kind, plan, .. } => {
            format!("入队 {} {}", kind.label(), plan.name)
        }
        DaemonRequest::StartJob { id } => format!("启动任务 {id}"),
        DaemonRequest::PauseJob { id } => format!("暂停任务 {id}"),
        DaemonRequest::DeleteJob { id } => format!("删除任务 {id}"),
        DaemonRequest::Shutdown => "终止 Daemon".to_string(),
    }
}
