use std::collections::HashMap;
use std::fs;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::api::{School, Session};
use crate::auth;
use crate::kernel::{self, Plan, WatchSpec};
use crate::paths;
use crate::store::{self, Job, JobKind, JobStatus};

pub fn ready() -> bool {
    true
}

pub fn note() -> &'static str {
    "抢课到点后把计划交给 Kernel 顺序执行"
}

pub fn enqueue(plan: Plan, open_at: Option<i64>) -> Job {
    enqueue_job(JobKind::Rush, plan, None, open_at)
}

pub fn enqueue_job(
    kind: JobKind,
    plan: Plan,
    watch: Option<WatchSpec>,
    open_at: Option<i64>,
) -> Job {
    let now = store::now_secs();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let job = Job {
        id: format!("{}-{nanos}", kind.label()),
        kind,
        name: plan.name.clone(),
        plan,
        watch,
        open_at,
        status: JobStatus::Paused,
        message: "已入队, 在列队中启动".to_string(),
        log: Vec::new(),
        created_at: now,
    };
    store::put_job(&job);
    job
}

pub fn tick(school: &School, session: &Session, watch_clock: &mut HashMap<String, u128>) {
    let now = store::now_secs();
    let mut jobs = store::list_jobs();
    jobs.sort_by_key(|job| job.created_at);
    for mut job in jobs {
        if let Some(fresh) = store::get_job(&job.id) {
            job = fresh;
        } else {
            continue;
        }
        if !job.status.active() || job.status == JobStatus::Running {
            continue;
        }
        if !job.plan.success {
            job.status = JobStatus::Failed;
            job.message = if job.plan.error.is_empty() {
                "计划不可执行".to_string()
            } else {
                job.plan.error.clone()
            };
            store::put_job(&job);
            continue;
        }
        if let Some(open_at) = job.open_at {
            if now + 5 < open_at {
                if !mark_waiting(&mut job, "等待开放, 将在开放前 5 秒开始") {
                    continue;
                }
                continue;
            }
        }
        if job.kind == JobKind::Watch {
            let spec = job.watch.clone().unwrap_or_default();
            let interval = spec.interval_ms.max(500) as u128;
            let stamp = now_millis();
            if watch_clock
                .get(&job.id)
                .is_some_and(|last| stamp.saturating_sub(*last) < interval)
            {
                continue;
            }
            watch_clock.insert(job.id.clone(), stamp);
            if let Err(err) = kernel::check_ready(
                school,
                session,
                &job.plan,
                spec.require_capacity,
                spec.require_conflict,
            ) {
                mark_waiting(&mut job, &err);
                continue;
            }
        } else if let Err(err) = kernel::check_ready(school, session, &job.plan, true, true) {
            mark_waiting(&mut job, &err);
            continue;
        }

        let Some(fresh) = store::get_job(&job.id) else {
            continue;
        };
        if !matches!(fresh.status, JobStatus::Queued | JobStatus::Waiting) {
            continue;
        }
        job = fresh;
        job.status = JobStatus::Running;
        job.message = "Kernel 正在执行".to_string();
        store::put_job(&job);
        let report = kernel::execute(school, session, &job.plan);
        job.log = report.log;
        job.message = report.message.clone();
        job.status = if report.ok {
            JobStatus::Succeeded
        } else if job.kind == JobKind::Watch && watch_retry(&report.message) {
            JobStatus::Waiting
        } else {
            JobStatus::Failed
        };
        store::put_job(&job);
        return;
    }
}

pub fn run_loop(once: bool) {
    let _ = fs::remove_file(paths::daemon_stop_path());
    recover_interrupted();
    let stop_beat = Arc::new(AtomicBool::new(false));
    let beat_flag = stop_beat.clone();
    let beat = thread::spawn(move || {
        while !beat_flag.load(Ordering::Relaxed) {
            write_alive();
            thread::sleep(Duration::from_secs(2));
        }
    });
    let mut live: Option<(School, Session)> = None;
    let mut watch_clock = HashMap::new();
    loop {
        write_alive();
        if paths::daemon_stop_path().is_file() {
            let _ = fs::remove_file(paths::daemon_stop_path());
            let _ = fs::remove_file(paths::daemon_alive_path());
            break;
        }
        match refresh_live(&mut live) {
            Ok(()) => {
                if let Some((school, session)) = live.as_mut() {
                    tick(school, session, &mut watch_clock);
                }
            }
            Err(err) => {
                eprintln!("Daemon 等待登录: {err}");
            }
        }
        if once {
            break;
        }
        let wait = if store::active_job_count() > 0 { 1 } else { 5 };
        thread::sleep(Duration::from_secs(wait));
    }
    stop_beat.store(true, Ordering::Relaxed);
    let _ = beat.join();
}

pub fn daemon_running() -> bool {
    let Ok(text) = fs::read_to_string(paths::daemon_alive_path()) else {
        return false;
    };
    let Ok(stamp) = text.trim().parse::<i64>() else {
        return false;
    };
    store::now_secs().saturating_sub(stamp) <= 15
}

pub fn start_daemon() -> Result<(), String> {
    if daemon_running() {
        return Ok(());
    }
    let exe = paths::daemon_exe();
    if !exe.is_file() {
        return Err(format!("找不到 {}", exe.display()));
    }
    let _ = fs::remove_file(paths::daemon_stop_path());
    Command::new(&exe)
        .spawn()
        .map_err(|err| format!("启动 Daemon 失败: {err}"))?;
    Ok(())
}

pub fn stop_daemon() {
    let _ = fs::write(paths::daemon_stop_path(), b"stop");
}

fn refresh_live(live: &mut Option<(School, Session)>) -> Result<(), String> {
    let stale = match live.as_mut() {
        Some((school, session)) => school.refresh_student(session).is_err(),
        None => true,
    };
    if stale {
        *live = Some(auth::resume()?);
    }
    Ok(())
}

fn mark_waiting(job: &mut Job, message: &str) -> bool {
    let Some(fresh) = store::get_job(&job.id) else {
        return false;
    };
    if !matches!(fresh.status, JobStatus::Queued | JobStatus::Waiting) {
        return false;
    }
    job.status = JobStatus::Waiting;
    job.message = message.to_string();
    store::put_job(job);
    true
}

fn recover_interrupted() {
    for mut job in store::list_jobs() {
        if job.status == JobStatus::Running {
            job.status = JobStatus::Failed;
            job.message =
                "上次执行中断, 课表可能已部分变更, 请先核对手动页再重新入队".to_string();
            store::put_job(&job);
        }
    }
}

fn watch_retry(message: &str) -> bool {
    if message.contains("回退未完全成功") {
        return false;
    }
    [
        "已满",
        "冲突",
        "尚未开放",
        "不可选",
        "超时",
        "请稍",
        "稍后",
        "处理中",
        "未开放",
        "读取当前课表失败",
        "读取课容量失败",
    ]
    .iter()
    .any(|item| message.contains(item))
}

fn write_alive() {
    let _ = fs::write(paths::daemon_alive_path(), store::now_secs().to_string());
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}
