use std::fs;
use std::process::Command;
use std::thread;
use std::time::Duration;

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
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let job = Job {
        id: format!("{}-{millis}", kind.label()),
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

pub fn tick(school: &School, session: &Session) {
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
        } else if let Err(err) = kernel::check_ready(school, session, &job.plan, true, false) {
            if !session.student.can_select || err.contains("尚未开放") || err.contains("已满")
            {
                mark_waiting(&mut job, &err);
                continue;
            }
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
        job.message = report.message;
        job.status = if report.ok {
            JobStatus::Succeeded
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
    loop {
        write_alive();
        if paths::daemon_stop_path().is_file() {
            let _ = fs::remove_file(paths::daemon_stop_path());
            let _ = fs::remove_file(paths::daemon_alive_path());
            break;
        }
        match auth::resume() {
            Ok((school, session)) => tick(&school, &session),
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
}

pub fn daemon_running() -> bool {
    let Ok(text) = fs::read_to_string(paths::daemon_alive_path()) else {
        return false;
    };
    let Ok(stamp) = text.trim().parse::<i64>() else {
        return false;
    };
    store::now_secs().saturating_sub(stamp) <= 600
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
            job.message = "上次执行中断, 请重新入队".to_string();
            store::put_job(&job);
        }
    }
}

fn write_alive() {
    let _ = fs::write(paths::daemon_alive_path(), store::now_secs().to_string());
}
