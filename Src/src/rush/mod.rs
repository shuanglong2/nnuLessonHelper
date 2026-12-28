use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::api::{self, School, Session};
use crate::backend;
use crate::ipc;
use crate::kernel::{self, Plan, WatchSpec};
use crate::paths;
use crate::store::{self, Job, JobKind, JobOp, JobStatus, JobStyle, OpStatus};

static STOP: AtomicBool = AtomicBool::new(false);
static EXITING: AtomicBool = AtomicBool::new(false);
static RUNNING: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static JOB_STOPS: Mutex<Option<HashMap<String, Arc<AtomicBool>>>> = Mutex::new(None);

const KEEPALIVE_MS: i64 = 30_000;
const PREPARE_AHEAD_MS: i64 = 60_000;
const FIRE_AHEAD_MS: i64 = 1_000;
const RUSH_TAIL_MS: i64 = 10_000;

pub fn ready() -> bool {
    true
}

pub fn note() -> &'static str {
    "按选课系统时间保活, 开放前 1 秒起每 0.05 秒提交选课"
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
    let style = if plan.name.starts_with("快速") {
        JobStyle::Quick
    } else {
        JobStyle::Solve
    };
    let ops = job_ops(&plan);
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
        style,
        ops,
        path: Vec::new(),
        before: Vec::new(),
        after: Vec::new(),
        added: Vec::new(),
        dropped: Vec::new(),
        used_fallback: false,
    };
    store::put_job(&job);
    job
}

struct SchoolClock {
    offset_ms: i64,
    ready: bool,
}

impl SchoolClock {
    fn new() -> Self {
        Self {
            offset_ms: 0,
            ready: false,
        }
    }

    fn now_ms(&self) -> i64 {
        local_ms() + self.offset_ms
    }

    fn sync(&mut self, school: &School, session: &mut Session) -> Result<(), String> {
        let t0 = local_ms();
        school.refresh_student(session)?;
        let t1 = local_ms();
        let (current, _) = school.school_clock(&session.student, &session.token)?;
        let Some(stamp) = api::parse_school_time(&current) else {
            return Err("选课系统当前时间无法解析".to_string());
        };
        self.offset_ms = stamp * 1000 - (t0 + t1) / 2;
        self.ready = true;
        Ok(())
    }

    fn align_second(&mut self, school: &School, session: &mut Session) -> Result<(), String> {
        self.sync(school, session)?;
        let start = local_ms();
        let mut last = session.student.current_time.clone();
        if last.trim().is_empty() {
            last = school.batch_clock()?.0;
        }
        while local_ms().saturating_sub(start) < 2_000 {
            thread::sleep(Duration::from_millis(40));
            let current = match school.refresh_student(session) {
                Ok(()) if !session.student.current_time.trim().is_empty() => {
                    session.student.current_time.clone()
                }
                _ => school.batch_clock()?.0,
            };
            if current != last {
                if let Some(stamp) = api::parse_school_time(&current) {
                    self.offset_ms = stamp * 1000 - local_ms();
                    self.ready = true;
                }
                return Ok(());
            }
        }
        Ok(())
    }
}

fn tick(
    school: &School,
    session: &Session,
    clock: &SchoolClock,
    watch_clock: &mut HashMap<String, u128>,
) {
    let now_ms = clock.now_ms();
    let mut jobs = store::list_jobs();
    jobs.sort_by_key(|job| job.created_at);
    for mut job in jobs {
        if let Some(fresh) = store::get_job(&job.id) {
            job = fresh;
        } else {
            continue;
        }
        if !job.status.active() || job.status == JobStatus::Running || job_running(&job.id) {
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
        if kernel::needs_kind_bind(&job.plan) {
            match kernel::bind_plan_kinds(&mut job.plan) {
                Ok(()) => store::put_job(&job),
                Err(err) => {
                    mark_waiting(&mut job, &err);
                    continue;
                }
            }
        }
        let open_at_ms = resolve_open_ms(&job, session);
        if job.kind == JobKind::Rush && !clock.ready {
            mark_waiting(&mut job, "正在同步选课系统时间");
            continue;
        }
        if job.kind == JobKind::Watch {
            if let Some(open_at) = job.open_at
                && now_ms + 5_000 < open_at * 1000
            {
                mark_waiting(&mut job, "等待开放, 将在开放前 5 秒开始");
                continue;
            }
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
        } else if let Some(open_at_ms) = open_at_ms {
            if now_ms + FIRE_AHEAD_MS < open_at_ms {
                let remain = ((open_at_ms - now_ms) / 1000).max(0);
                mark_waiting(
                    &mut job,
                    &format!("等待选课系统开放, 还剩 {remain} 秒, 开放前 1 秒开始提交"),
                );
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
        job.message = if job.kind == JobKind::Rush {
            "按选课系统时间开始抢课".to_string()
        } else {
            "Kernel 正在执行".to_string()
        };
        mark_ops_running(&mut job);
        store::put_job(&job);
        if job.kind == JobKind::Rush {
            spawn_rush_job(
                job,
                school.clone(),
                session.clone(),
                clock.offset_ms,
                open_at_ms,
            );
            continue;
        }
        let report = kernel::execute(school, session, &job.plan);
        finish_job(job, report, clock, open_at_ms);
        return;
    }
}

pub fn request_stop() {
    STOP.store(true, Ordering::Relaxed);
    stop_all_jobs();
    kernel::stop_poller();
}

pub fn run_loop(once: bool) {
    STOP.store(false, Ordering::Relaxed);
    recover_interrupted();
    let mut live: Option<(School, Session)> = None;
    let mut watch_clock = HashMap::new();
    let mut clock = SchoolClock::new();
    let mut last_keepalive = 0i64;
    let mut aligned_open: Option<i64> = None;
    let mut aligned_edge = false;
    loop {
        if STOP.load(Ordering::Relaxed) {
            break;
        }
        match refresh_live(&mut live) {
            Ok(()) => {
                let mut lost = false;
                if let Some((school, session)) = live.as_mut() {
                    if !clock.ready
                        && let Err(err) = clock.sync(school, session)
                    {
                        eprintln!("同步选课系统时间失败: {err}");
                        if api::session_expired(&err) || err.contains("读取学籍失败") {
                            lost = true;
                        }
                    } else if clock.ready {
                        let _ = backend::store_live_pair(school.clone(), session.clone());
                    }
                    if !lost {
                        let rush_open = next_rush_open_ms(session);
                        let now_ms = clock.now_ms();
                        let preparing = rush_open
                            .is_some_and(|open| now_ms >= open - PREPARE_AHEAD_MS && now_ms < open);
                        if preparing {
                            if aligned_open != rush_open {
                                if let Err(err) = clock.sync(school, session) {
                                    eprintln!("准备阶段同步时间失败: {err}");
                                    if api::session_expired(&err) || err.contains("读取学籍失败")
                                    {
                                        lost = true;
                                    }
                                } else {
                                    let _ = backend::store_live_pair(
                                        school.clone(),
                                        session.clone(),
                                    );
                                }
                                if let Some(open) = rush_open {
                                    aligned_open = Some(open);
                                    aligned_edge = false;
                                    mark_rush_prepare(open, clock.now_ms());
                                }
                            }
                            if let Some(open) = rush_open {
                                let now = clock.now_ms();
                                if !aligned_edge
                                    && now >= open - 3_000
                                    && now < open - FIRE_AHEAD_MS
                                {
                                    let _ = clock.align_second(school, session);
                                    let _ = backend::store_live_pair(
                                        school.clone(),
                                        session.clone(),
                                    );
                                    aligned_edge = true;
                                }
                            }
                        } else if !rush_busy()
                            && clock.now_ms().saturating_sub(last_keepalive) >= KEEPALIVE_MS
                        {
                            if let Err(err) = clock.sync(school, session) {
                                eprintln!("同步选课系统时间失败: {err}");
                                if api::session_expired(&err) || err.contains("读取学籍失败")
                                {
                                    lost = true;
                                }
                            }
                            if !lost {
                                let _ = backend::store_live_pair(school.clone(), session.clone());
                                match school.keepalive(&session.student, &session.token) {
                                    Ok(()) => last_keepalive = clock.now_ms(),
                                    Err(err) if api::session_expired(&err) => {
                                        eprintln!("保活发现登录失效, 正在重新登录");
                                        lost = true;
                                    }
                                    Err(err) => {
                                        eprintln!("保活失败: {err}");
                                        last_keepalive = clock.now_ms();
                                    }
                                }
                            }
                        }
                    }
                    if !lost {
                        let preparing = next_rush_open_ms(session).is_some_and(|open| {
                            let now_ms = clock.now_ms();
                            now_ms >= open - PREPARE_AHEAD_MS && now_ms < open + RUSH_TAIL_MS
                        });
                        if preparing || rush_busy() {
                            kernel::start_poller();
                        } else {
                            kernel::stop_poller();
                        }
                        tick(school, session, &clock, &mut watch_clock);
                    }
                }
                if lost {
                    match backend::relogin() {
                        Ok(pair) => {
                            live = Some(pair);
                            clock.ready = false;
                        }
                        Err(err) => {
                            eprintln!("重新登录失败: {err}");
                            live = None;
                            clock.ready = false;
                        }
                    }
                    continue;
                }
            }
            Err(err) => {
                eprintln!("Daemon 等待登录: {err}");
            }
        }
        if once {
            break;
        }
        thread::sleep(loop_wait(&clock, live.as_ref().map(|(_, session)| session)));
    }
    kernel::stop_poller();
}

pub fn daemon_running() -> bool {
    ipc::ping_daemon().is_ok()
}

pub fn start_daemon() -> Result<(), String> {
    start_daemon_with(|_, _| {})
}

pub fn start_daemon_with(mut report: impl FnMut(f32, &str)) -> Result<(), String> {
    if EXITING.load(Ordering::SeqCst) {
        return Err("Helper 正在退出".to_string());
    }
    report(18.0, "正在检查 Daemon");
    if daemon_running() {
        report(62.0, "Daemon 已就绪");
        return Ok(());
    }
    let ocr = paths::ocr_exe();
    if !ocr.is_file() {
        return Err(format!("找不到 {}", ocr.display()));
    }
    let exe = paths::daemon_exe();
    if !exe.is_file() {
        return Err(format!("找不到 {}", exe.display()));
    }
    report(28.0, "正在启动 Daemon");
    paths::spawn(&exe, &[])?;
    for step in 0..400 {
        if EXITING.load(Ordering::SeqCst) {
            stop_daemon();
            return Err("Helper 正在退出".to_string());
        }
        if daemon_running() {
            report(62.0, "Daemon 已就绪");
            return Ok(());
        }
        let progress = 32.0 + (step as f32 / 400.0) * 28.0;
        report(progress, "正在等待 Daemon 和 OCR");
        thread::sleep(Duration::from_millis(50));
    }
    Err("Daemon 管道没有就绪".to_string())
}

pub fn stop_daemon() {
    let daemon = paths::daemon_exe();
    let ocr = paths::ocr_exe();
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    while std::time::Instant::now() < deadline {
        if daemon_running() {
            crate::link::shutdown();
            break;
        }
        if !paths::exe_running(&daemon) {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = paths::wait_exe_gone(&daemon, Duration::from_millis(2000));
    let _ = paths::wait_exe_gone(&ocr, Duration::from_millis(2000));
}

pub fn stop_for_exit() {
    EXITING.store(true, Ordering::SeqCst);
    stop_daemon();
}

fn refresh_live(live: &mut Option<(School, Session)>) -> Result<(), String> {
    if let Some(pair) = backend::live_pair() {
        *live = Some(pair);
        return Ok(());
    }
    if live.is_some() {
        return Ok(());
    }
    Err("请登录".to_string())
}

fn resolve_open_ms(job: &Job, session: &Session) -> Option<i64> {
    let live_begin = api::parse_school_time(&session.student.begin_time).map(|stamp| stamp * 1000);
    match (job.open_at, live_begin) {
        (Some(stamp), Some(begin)) if (stamp * 1000 - begin).abs() <= 2_000 => Some(begin),
        (Some(stamp), _) => Some(stamp * 1000),
        (None, begin) => begin,
    }
}

fn next_rush_open_ms(session: &Session) -> Option<i64> {
    store::list_jobs()
        .into_iter()
        .filter(|job| {
            job.kind == JobKind::Rush
                && matches!(job.status, JobStatus::Queued | JobStatus::Waiting)
        })
        .filter_map(|job| resolve_open_ms(&job, session))
        .min()
}

fn mark_rush_prepare(open_ms: i64, now_ms: i64) {
    for mut job in store::list_jobs() {
        if job.kind != JobKind::Rush {
            continue;
        }
        if !matches!(job.status, JobStatus::Queued | JobStatus::Waiting) {
            continue;
        }
        let remain = ((open_ms - now_ms) / 1000).max(0);
        job.status = JobStatus::Waiting;
        job.message = format!("开放前 1 分钟已停止保活, 准备抢课, 还剩 {remain} 秒");
        store::put_job(&job);
    }
}

fn loop_wait(clock: &SchoolClock, session: Option<&Session>) -> Duration {
    if rush_busy() {
        return Duration::from_millis(20);
    }
    let Some(session) = session else {
        return Duration::from_secs(5);
    };
    let Some(open) = next_rush_open_ms(session) else {
        return Duration::from_secs(if store::active_job_count() > 0 { 1 } else { 5 });
    };
    let now = clock.now_ms();
    if now >= open - 3_000 && now < open + RUSH_TAIL_MS {
        Duration::from_millis(20)
    } else if now >= open - PREPARE_AHEAD_MS {
        Duration::from_millis(200)
    } else {
        Duration::from_secs(1)
    }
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
            job.message = "上次执行中断, 课表可能已部分变更, 请先核对课程页再重新入队".to_string();
            store::put_job(&job);
        }
    }
}

fn job_ops(plan: &Plan) -> Vec<JobOp> {
    plan.steps
        .iter()
        .filter(|step| step.op != kernel::StepOp::Check)
        .map(|step| {
            let node = plan
                .topology
                .nodes
                .iter()
                .find(|node| node.teaching_class_id == step.teaching_class_id);
            JobOp {
                op: step.op,
                teaching_class_id: step.teaching_class_id.clone(),
                course_number: node
                    .map(|node| node.course_number.clone())
                    .unwrap_or_default(),
                kind_label: node
                    .map(|node| node.kind.short_label().to_string())
                    .unwrap_or_default(),
                status: OpStatus::Waiting,
                message: String::new(),
            }
        })
        .collect()
}

fn mark_ops_running(job: &mut Job) {
    if job.ops.is_empty() {
        job.ops = job_ops(&job.plan);
    }
    for op in &mut job.ops {
        if op.status == OpStatus::Waiting {
            op.status = OpStatus::Running;
            op.message = "正在提交并确认".to_string();
        }
    }
}

fn rush_busy() -> bool {
    RUNNING
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|set| !set.is_empty()))
        .unwrap_or(false)
}

fn job_running(id: &str) -> bool {
    RUNNING
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|set| set.contains(id)))
        .unwrap_or(false)
}

fn mark_running(id: &str) {
    let mut guard = RUNNING.lock().unwrap_or_else(|err| err.into_inner());
    guard
        .get_or_insert_with(HashSet::new)
        .insert(id.to_string());
}

fn clear_running(id: &str) {
    if let Ok(mut guard) = RUNNING.lock()
        && let Some(set) = guard.as_mut()
    {
        set.remove(id);
    }
}

fn job_flag(id: &str) -> Arc<AtomicBool> {
    let mut guard = JOB_STOPS.lock().unwrap_or_else(|err| err.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    map.entry(id.to_string())
        .or_insert_with(|| Arc::new(AtomicBool::new(false)))
        .clone()
}

fn stop_all_jobs() {
    if let Ok(guard) = JOB_STOPS.lock()
        && let Some(map) = guard.as_ref()
    {
        for flag in map.values() {
            flag.store(true, Ordering::SeqCst);
        }
    }
}

fn spawn_rush_job(
    job: Job,
    school: School,
    session: Session,
    offset_ms: i64,
    open_at_ms: Option<i64>,
) {
    mark_running(&job.id);
    let flag = job_flag(&job.id);
    flag.store(false, Ordering::SeqCst);
    thread::spawn(move || {
        kernel::start_poller();
        let before = kernel::cached_ids().unwrap_or_default();
        let now_ms = local_ms() + offset_ms;
        let anchor_ms = match open_at_ms {
            Some(open) if now_ms < open => open,
            Some(open) if now_ms <= open + RUSH_TAIL_MS => open,
            _ => now_ms,
        };
        let report = kernel::with_job_stop(flag, || {
            kernel::execute_rush(&school, &session, &job.plan, offset_ms, anchor_ms)
        });
        let after = kernel::snapshot_ids(&school, &session);
        let mut job = store::get_job(&job.id).unwrap_or(job);
        apply_report(&mut job, &report, before, after, offset_ms, open_at_ms);
        store::put_job(&job);
        clear_running(&job.id);
    });
}

fn finish_job(
    mut job: Job,
    report: kernel::ExecReport,
    clock: &SchoolClock,
    open_at_ms: Option<i64>,
) {
    job.log = report.log.clone();
    job.message = report.message.clone();
    job.status = if report.ok {
        JobStatus::Succeeded
    } else if job.kind == JobKind::Watch && watch_retry(&report.message) {
        JobStatus::Waiting
    } else if job.kind == JobKind::Rush && rush_retry(&report.message, clock, open_at_ms) {
        JobStatus::Waiting
    } else {
        JobStatus::Failed
    };
    store::put_job(&job);
}

fn apply_report(
    job: &mut Job,
    report: &kernel::ExecReport,
    before: Vec<String>,
    after: Vec<String>,
    offset_ms: i64,
    open_at_ms: Option<i64>,
) {
    job.log = report.log.clone();
    job.path = report.log.clone();
    job.message = report.message.clone();
    job.before = before.clone();
    job.after = after.clone();
    job.added = after
        .iter()
        .filter(|id| !before.iter().any(|item| item == *id))
        .cloned()
        .collect();
    job.dropped = before
        .iter()
        .filter(|id| !after.iter().any(|item| item == *id))
        .cloned()
        .collect();
    job.used_fallback =
        report.log.iter().any(|line| line.contains("回退")) || report.message.contains("回退");
    if job.ops.is_empty() {
        job.ops = job_ops(&job.plan);
    }
    for op in &mut job.ops {
        let held = after
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&op.teaching_class_id));
        let ok = match op.op {
            kernel::StepOp::Add => held,
            kernel::StepOp::Delete => !held,
            kernel::StepOp::Check => true,
        };
        op.status = if ok {
            OpStatus::Succeeded
        } else {
            OpStatus::Failed
        };
        op.message = if ok {
            op.status.label().to_string()
        } else if report.message.is_empty() {
            "未确认目标状态".to_string()
        } else {
            report.message.clone()
        };
    }
    let now_ms = local_ms() + offset_ms;
    let in_window = open_at_ms
        .map(|open| now_ms <= open + RUSH_TAIL_MS)
        .unwrap_or(false);
    job.status = if report.ok {
        JobStatus::Succeeded
    } else if job.kind == JobKind::Rush
        && in_window
        && (api::retryable(&report.message)
            || api::inconclusive(&report.message)
            || report.message.contains("读取当前课表失败")
            || report.message.contains("读取已选"))
        && !report.message.contains("超过开放时间")
        && !report.message.contains("截止前仍未确认")
        && !api::fatal(&report.message)
    {
        JobStatus::Waiting
    } else {
        JobStatus::Failed
    };
    if job.status == JobStatus::Succeeded && job.used_fallback {
        job.message = format!("主选未完成, 已落到回退. {}", report.message);
    }
}

fn rush_retry(message: &str, clock: &SchoolClock, open_at_ms: Option<i64>) -> bool {
    if crate::api::fatal(message) || message.contains("超过开放时间") {
        return false;
    }
    if message.contains("缺少课程") || message.contains("计划不可执行") {
        return false;
    }
    let Some(open_at_ms) = open_at_ms else {
        return crate::api::retryable(message) || crate::api::inconclusive(message);
    };
    clock.now_ms() <= open_at_ms + RUSH_TAIL_MS
        && (crate::api::retryable(message)
            || crate::api::inconclusive(message)
            || message.contains("读取当前课表失败")
            || message.contains("读取已选"))
}

fn watch_retry(message: &str) -> bool {
    if message.contains("回退未完全成功") {
        return false;
    }
    crate::api::retryable(message)
        || crate::api::inconclusive(message)
        || [
            "已满",
            "冲突",
            "尚未开放",
            "不可选",
            "读取当前课表失败",
            "读取已选",
            "请核对已选",
        ]
        .iter()
        .any(|item| message.contains(item))
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn local_ms() -> i64 {
    now_millis() as i64
}
