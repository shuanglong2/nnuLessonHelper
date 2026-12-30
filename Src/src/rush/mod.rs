use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::api::{self, School, Session};
use crate::backend;
use crate::health;
use crate::ipc;
use crate::kernel::{self, Plan, WatchSpec};
use crate::paths;
use crate::store::{self, Job, JobKind, JobOp, JobStatus, JobStyle, OpStatus};
use crate::sync;
use crate::watch;

static STOP: AtomicBool = AtomicBool::new(false);
static EXITING: AtomicBool = AtomicBool::new(false);
static BLIND_RELOGIN: AtomicBool = AtomicBool::new(false);
static RUNNING: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static JOB_STOPS: Mutex<Option<HashMap<String, Arc<AtomicBool>>>> = Mutex::new(None);

const KEEPALIVE_MS: i64 = 30_000;
const PREPARE_AHEAD_MS: i64 = 60_000;
const FIRE_AHEAD_MS: i64 = 1_000;
const RUSH_TAIL_MS: i64 = 10_000;
const WATCH_IDLE_MS: u128 = 5_000;
const WATCH_PEAK_MS: u128 = 1_000;
const WATCH_PEAK_WINDOW_S: i64 = 30;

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
    let style = if plan.name.starts_with("盲抢")
        || watch.as_ref().is_some_and(|spec| spec.blind.is_some())
    {
        JobStyle::Blind
    } else if plan.name.starts_with("快速") {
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
    if !store::insert_job(&job) {
        crate::log::write(&format!("任务写入失败 {} {}", job.id, job.name));
    }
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
) -> bool {
    let now_ms = clock.now_ms();
    let mut jobs = store::list_jobs();
    jobs.sort_by(|left, right| {
        let left_rush = left.kind == JobKind::Rush;
        let right_rush = right.kind == JobKind::Rush;
        right_rush
            .cmp(&left_rush)
            .then(left.created_at.cmp(&right.created_at))
    });
    for mut job in jobs {
        if let Some(fresh) = store::get_job(&job.id) {
            job = fresh;
        } else {
            continue;
        }
        if !job.status.active() || job.status == JobStatus::Running || job_running(&job.id) {
            continue;
        }
        if job.kind == JobKind::Watch && job.is_blind() {
            if tick_blind(school, session, clock, watch_clock, &mut job) {
                return true;
            }
            continue;
        }
        if !job.plan.success {
            job.status = JobStatus::Failed;
            job.message = if job.plan.error.is_empty() {
                "计划不可执行".to_string()
            } else {
                job.plan.error.clone()
            };
            store::put_job_if_pending(&job);
            continue;
        }
        if kernel::needs_kind_bind(&job.plan) {
            match kernel::bind_plan_kinds(&mut job.plan) {
                Ok(()) => {
                    store::put_job_if_pending(&job);
                }
                Err(err) => {
                    mark_waiting(&mut job, &err);
                    continue;
                }
            }
        }
        let open_at_ms = resolve_open_ms(&job, session);
        if (job.kind == JobKind::Rush || job.kind == JobKind::Watch) && !clock.ready {
            mark_waiting(&mut job, "正在同步选课系统时间");
            continue;
        }
        if job.kind == JobKind::Watch {
            if rush_holds_watch(session, clock) {
                mark_waiting(&mut job, "抢课进行中, 监视稍后继续");
                continue;
            }
            let spec = job.watch.clone().unwrap_or_default();
            let interval = watch_interval_ms(now_ms);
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
                if api::session_expired(&err) || err.contains("读取学籍失败") {
                    mark_waiting(&mut job, "登录失效, 正在重新登录");
                    return true;
                }
                mark_waiting(&mut job, &watch_wait_message(&err, interval));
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

        let message = if job.kind == JobKind::Rush {
            "按选课系统时间开始抢课"
        } else {
            "目标已空闲, 开始执行"
        };
        let Some(mut claimed) = store::claim_job(&job.id, JobStatus::Running, message) else {
            continue;
        };
        job = claimed;
        mark_ops_running(&mut job);
        if !store::put_job_if_status(&job, JobStatus::Running) {
            continue;
        }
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
        spawn_watch_job(job, school.clone(), session.clone());
    }
    false
}

fn tick_blind(
    school: &School,
    session: &Session,
    clock: &SchoolClock,
    watch_clock: &mut HashMap<String, u128>,
    job: &mut Job,
) -> bool {
    if BLIND_RELOGIN.swap(false, Ordering::Relaxed) {
        mark_waiting(job, "登录失效, 正在重新登录");
        return true;
    }
    if !clock.ready {
        mark_waiting(job, "正在同步选课系统时间");
        return false;
    }
    if rush_holds_watch(session, clock) {
        mark_waiting(job, "抢课进行中, 监视稍后继续");
        return false;
    }
    let interval = watch_interval_ms(clock.now_ms());
    let stamp = now_millis();
    if watch_clock
        .get(&job.id)
        .is_some_and(|last| stamp.saturating_sub(*last) < interval)
    {
        return false;
    }
    watch_clock.insert(job.id.clone(), stamp);
    if job
        .watch
        .as_ref()
        .and_then(|spec| spec.blind.as_ref())
        .is_none()
    {
        job.status = JobStatus::Failed;
        job.message = "盲抢任务缺少博雅小类".to_string();
        store::put_job_if_pending(job);
        return false;
    }
    spawn_blind_job(job.clone(), school.clone(), session.clone(), interval);
    false
}

pub fn request_stop() {
    STOP.store(true, Ordering::Relaxed);
    health::stop();
    stop_all_jobs();
    kernel::stop_poller();
}

pub fn run_loop(once: bool) {
    STOP.store(false, Ordering::Relaxed);
    store::purge_rush_jobs();
    recover_interrupted();
    let mut live: Option<(School, Session)> = None;
    let mut watch_clock = HashMap::new();
    let mut clock = SchoolClock::new();
    let mut last_keepalive = 0i64;
    let mut last_watch_refresh = 0i64;
    let mut aligned_open: Option<i64> = None;
    let mut aligned_edge = false;
    let mut was_online = health::online();
    let mut login_backoff_ms = 500u64;
    loop {
        if STOP.load(Ordering::Relaxed) {
            break;
        }
        if !health::online() {
            freeze_jobs("服务器离线, 已冻结");
            live = None;
            clock.ready = false;
            was_online = false;
            if once {
                break;
            }
            thread::sleep(Duration::from_millis(500));
            continue;
        }
        if !was_online {
            crate::log::write("服务器已恢复, 正在重新登录");
            was_online = true;
            clock.ready = false;
        }
        if live.is_none()
            && backend::live_pair().is_none()
            && let Err(err) = backend::relogin()
        {
            freeze_jobs(&format!("等待登录: {err}"));
            if once {
                break;
            }
            thread::sleep(Duration::from_millis(login_backoff_ms));
            login_backoff_ms = login_backoff_ms.saturating_mul(2).min(10_000);
            continue;
        }
        login_backoff_ms = 500;
        match refresh_live(&mut live) {
            Ok(()) => {
                let mut lost = false;
                if let Some((school, session)) = live.as_mut() {
                    if !clock.ready
                        && let Err(err) = clock.sync(school, session)
                    {
                        crate::log::write(&format!("同步选课系统时间失败: {err}"));
                        if api::session_expired(&err) || err.contains("读取学籍失败") {
                            lost = true;
                        }
                    } else if clock.ready {
                        let _ = backend::store_live_pair(school.clone(), session.clone());
                        backend::persist_live_cookies();
                    }
                    if !lost {
                        let rush_open = next_rush_open_ms(session);
                        let now_ms = clock.now_ms();
                        let preparing = rush_open
                            .is_some_and(|open| now_ms >= open - PREPARE_AHEAD_MS && now_ms < open);
                        if preparing {
                            if aligned_open != rush_open {
                                if let Err(err) = clock.sync(school, session) {
                                    crate::log::write(&format!("准备阶段同步时间失败: {err}"));
                                    if api::session_expired(&err) || err.contains("读取学籍失败")
                                    {
                                        lost = true;
                                    }
                                } else {
                                    let _ =
                                        backend::store_live_pair(school.clone(), session.clone());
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
                                    let _ =
                                        backend::store_live_pair(school.clone(), session.clone());
                                    aligned_edge = true;
                                }
                            }
                        } else {
                            if watch_waiting()
                                && !rush_busy()
                                && clock.now_ms().saturating_sub(last_watch_refresh) >= 5_000
                            {
                                if let Err(err) = school.refresh_student(session) {
                                    crate::log::write(&format!("监视刷新学籍失败: {err}"));
                                    if api::session_expired(&err) || err.contains("读取学籍失败")
                                    {
                                        lost = true;
                                    }
                                } else {
                                    last_watch_refresh = clock.now_ms();
                                    let _ =
                                        backend::store_live_pair(school.clone(), session.clone());
                                    backend::persist_live_cookies();
                                }
                            }
                            if !lost
                                && !rush_busy()
                                && clock.now_ms().saturating_sub(last_keepalive) >= KEEPALIVE_MS
                            {
                                if let Err(err) = clock.sync(school, session) {
                                    crate::log::write(&format!("同步选课系统时间失败: {err}"));
                                    if api::session_expired(&err) || err.contains("读取学籍失败")
                                    {
                                        lost = true;
                                    }
                                }
                                if !lost {
                                    let _ =
                                        backend::store_live_pair(school.clone(), session.clone());
                                    backend::persist_live_cookies();
                                    match school.keepalive(&session.student, &session.token) {
                                        Ok(()) => {
                                            last_keepalive = clock.now_ms();
                                            backend::persist_live_cookies();
                                        }
                                        Err(err) if api::session_expired(&err) => {
                                            crate::log::write("保活发现登录失效, 正在重新登录");
                                            lost = true;
                                        }
                                        Err(err) => {
                                            crate::log::write(&format!("保活失败: {err}"));
                                            last_keepalive = clock.now_ms();
                                        }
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
                        if preparing || rush_busy() || watch_busy() {
                            kernel::start_poller();
                        } else {
                            kernel::stop_poller();
                        }
                        if !preparing && !rush_busy() {
                            sync::sync_if_due(school, session);
                        }
                        if tick(school, session, &clock, &mut watch_clock) {
                            lost = true;
                        }
                    }
                }
                if lost {
                    match backend::relogin() {
                        Ok(pair) => {
                            crate::log::write("重新登录成功");
                            live = Some(pair);
                            clock.ready = false;
                        }
                        Err(err) => {
                            crate::log::write(&format!("重新登录失败: {err}"));
                            freeze_jobs(&format!("等待登录: {err}"));
                            live = None;
                            clock.ready = false;
                            thread::sleep(Duration::from_millis(login_backoff_ms));
                            login_backoff_ms = login_backoff_ms.saturating_mul(2).min(10_000);
                        }
                    }
                    continue;
                }
            }
            Err(err) => {
                freeze_jobs(&format!("等待登录: {err}"));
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
    if paths::ipc_token().is_none() {
        let _ = paths::load_ipc_token();
    }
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
    report(22.0, "正在核对 Daemon 文件");
    let exe = paths::prepare_runtime()?;
    if paths::load_ipc_token().is_some() && daemon_running() {
        report(62.0, "Daemon 已就绪");
        return Ok(());
    }
    if paths::exe_running(&exe) {
        report(26.0, "正在等待已有 Daemon");
        for _ in 0..400 {
            if EXITING.load(Ordering::SeqCst) {
                return Err("Helper 正在退出".to_string());
            }
            if paths::load_ipc_token().is_some() && daemon_running() {
                report(62.0, "Daemon 已就绪");
                return Ok(());
            }
            thread::sleep(Duration::from_millis(50));
        }
        stop_daemon();
    }
    report(28.0, "正在启动 Daemon");
    let token = paths::create_ipc_token()?;
    paths::spawn(
        &exe,
        &[
            "--data-dir".to_string(),
            paths::exe_dir().display().to_string(),
            "--ipc".to_string(),
            token,
        ],
    )?;
    for step in 0..400 {
        if EXITING.load(Ordering::SeqCst) {
            return Err("Helper 正在退出".to_string());
        }
        if daemon_running() {
            report(62.0, "Daemon 已就绪");
            return Ok(());
        }
        let progress = 32.0 + (step as f32 / 400.0) * 28.0;
        report(progress, "正在等待 Daemon");
        thread::sleep(Duration::from_millis(50));
    }
    Err("Daemon 管道没有就绪".to_string())
}

pub fn stop_daemon() {
    let daemon = paths::daemon_exe();
    if paths::ipc_token().is_none() {
        let _ = paths::load_ipc_token();
    }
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
    if !paths::wait_exe_gone(&daemon, Duration::from_millis(2000)) {
        paths::terminate_exe(&daemon);
        let _ = paths::wait_exe_gone(&daemon, Duration::from_millis(2000));
    }
    let _ = paths::clear_ipc_files();
}

pub fn stop_for_exit() {
    EXITING.store(true, Ordering::SeqCst);
}

fn refresh_live(live: &mut Option<(School, Session)>) -> Result<(), String> {
    if let Some(pair) = backend::live_pair() {
        *live = Some(pair);
        return Ok(());
    }
    *live = None;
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

fn rush_holds_watch(session: &Session, clock: &SchoolClock) -> bool {
    if rush_busy() {
        return true;
    }
    next_rush_open_ms(session).is_some_and(|open| {
        let now_ms = clock.now_ms();
        now_ms >= open - PREPARE_AHEAD_MS && now_ms < open + RUSH_TAIL_MS
    })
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
        store::put_job_if_pending(&job);
    }
}

pub fn freeze_until_login(message: &str) {
    freeze_jobs(message);
}

fn freeze_jobs(message: &str) {
    for mut job in store::list_jobs() {
        if matches!(job.status, JobStatus::Queued | JobStatus::Waiting) && job.message != message {
            job.status = JobStatus::Waiting;
            job.message = message.to_string();
            store::put_job_if_pending(&job);
        }
    }
}

fn loop_wait(clock: &SchoolClock, session: Option<&Session>) -> Duration {
    if !health::online() {
        return Duration::from_millis(500);
    }
    if rush_busy() {
        return Duration::from_millis(20);
    }
    if watch_waiting() {
        return if watch_peak(clock.now_ms()) {
            Duration::from_millis(200)
        } else {
            Duration::from_secs(1)
        };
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
    store::put_job_if_pending(job)
}

fn recover_interrupted() {
    for mut job in store::list_jobs() {
        if job.status == JobStatus::Running {
            if job.kind == JobKind::Watch {
                job.status = JobStatus::Waiting;
                job.message = "上次监视执行中断, 已继续监视, 请核对课表".to_string();
            } else {
                job.status = JobStatus::Failed;
                job.message =
                    "上次执行中断, 课表可能已部分变更, 请先核对课程页再重新入队".to_string();
            }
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
        crate::log::write(&format!("开始抢课 {} {}", job.id, job.name));
        kernel::start_poller();
        let before = kernel::cached_ids().unwrap_or_default();
        let now_ms = local_ms() + offset_ms;
        let anchor_ms = match open_at_ms {
            Some(open) if now_ms < open => open,
            Some(open) if now_ms <= open + RUSH_TAIL_MS => open,
            _ => now_ms,
        };
        let report = kernel::with_job_stop(flag, || {
            if job.is_quick() {
                kernel::execute_rush_quick(&school, &session, &job.plan, offset_ms, anchor_ms)
            } else {
                kernel::execute_rush(&school, &session, &job.plan, offset_ms, anchor_ms)
            }
        });
        let after = kernel::snapshot_ids(&school, &session);
        let mut job = store::get_job(&job.id).unwrap_or(job);
        apply_report(&mut job, &report, before, after, offset_ms, open_at_ms);
        crate::log::write(&format!(
            "抢课结束 {} {} {}",
            job.id,
            job.status.label(),
            job.message
        ));
        store::put_job(&job);
        clear_running(&job.id);
    });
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

fn watch_retry(message: &str) -> bool {
    if message.contains("回退未完全成功") {
        return false;
    }
    crate::api::session_expired(message)
        || crate::api::retryable(message)
        || crate::api::inconclusive(message)
        || [
            "已满",
            "冲突",
            "尚未开放",
            "当前轮次不可选",
            "不可选",
            "不在可选教学班",
            "读取当前课表失败",
            "读取已选",
            "请核对已选",
            "读取学籍失败",
            "读取课容量失败",
            "退课前待抢班已无空位",
            "不能退课",
            "尚不可选",
            "当前已满",
            "任务已停止",
            "请稍后核对已选",
        ]
        .iter()
        .any(|item| message.contains(item))
}

fn watch_interval_ms(now_ms: i64) -> u128 {
    if watch_peak(now_ms) {
        WATCH_PEAK_MS
    } else {
        WATCH_IDLE_MS
    }
}

fn watch_peak(now_ms: i64) -> bool {
    let tod = (now_ms / 1000 + 8 * 3600).rem_euclid(86400);
    let half = tod.rem_euclid(1800);
    half <= WATCH_PEAK_WINDOW_S || half >= 1800 - WATCH_PEAK_WINDOW_S
}

fn watch_wait_message(err: &str, interval_ms: u128) -> String {
    format!("{err}, {} 秒后再检查", interval_ms / 1000)
}

fn watch_waiting() -> bool {
    store::list_jobs().into_iter().any(|job| {
        job.kind == JobKind::Watch
            && matches!(
                job.status,
                JobStatus::Queued | JobStatus::Waiting | JobStatus::Running
            )
    })
}

fn watch_busy() -> bool {
    store::list_jobs()
        .into_iter()
        .any(|job| job.kind == JobKind::Watch && job.status == JobStatus::Running)
        || RUNNING
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .map(|set| set.iter().any(|id| id.starts_with(JobKind::Watch.label())))
            })
            .unwrap_or(false)
}

fn spawn_watch_job(job: Job, school: School, session: Session) {
    mark_running(&job.id);
    let flag = job_flag(&job.id);
    flag.store(false, Ordering::SeqCst);
    thread::spawn(move || {
        crate::log::write(&format!("开始监视执行 {} {}", job.id, job.name));
        kernel::start_poller();
        let (school, session) = backend::live_pair().unwrap_or((school, session));
        let before = kernel::snapshot_ids(&school, &session);
        let report =
            kernel::with_job_stop(flag, || kernel::execute_watch(&school, &session, &job.plan));
        let after = kernel::snapshot_ids(&school, &session);
        let mut job = store::get_job(&job.id).unwrap_or(job);
        apply_report(&mut job, &report, before, after, 0, None);
        if !report.ok && watch_retry(&report.message) {
            job.status = JobStatus::Waiting;
            job.message = format!("{}, 稍后继续监视", report.message);
            for op in &mut job.ops {
                if op.status != OpStatus::Succeeded {
                    op.status = OpStatus::Waiting;
                    op.message = "等待下次监视".to_string();
                }
            }
        }
        crate::log::write(&format!(
            "监视执行结束 {} {} {}",
            job.id,
            job.status.label(),
            job.message
        ));
        store::put_job(&job);
        clear_running(&job.id);
    });
}

fn spawn_blind_job(job: Job, school: School, session: Session, interval_ms: u128) {
    mark_running(&job.id);
    thread::spawn(move || {
        crate::log::write(&format!("开始盲抢扫描 {} {}", job.id, job.name));
        let (school, mut session) = backend::live_pair().unwrap_or((school, session));
        if let Err(err) = school.refresh_student(&mut session) {
            finish_blind_error(&job.id, &err, interval_ms);
            clear_running(&job.id);
            return;
        }
        let _ = backend::store_live_pair(school.clone(), session.clone());
        let Some(spec) = job.watch.as_ref().and_then(|item| item.blind.clone()) else {
            finish_blind_fail(&job.id, "盲抢任务缺少博雅小类");
            clear_running(&job.id);
            return;
        };
        if !blind_job_active(&job.id) {
            clear_running(&job.id);
            return;
        }
        finish_blind_wait(&job.id, &format!("正在扫描博雅 {}", spec.label));
        match watch::scan_blind(&school, &session, &spec) {
            Ok(watch::BlindScan::Limit(message)) => finish_blind_ok(&job.id, &message),
            Ok(watch::BlindScan::Wait(message)) => {
                finish_blind_wait(&job.id, &watch_wait_message(&message, interval_ms));
            }
            Ok(watch::BlindScan::Grab(target)) => {
                let message = format!(
                    "发现空闲课 {} {}, 正在选课",
                    target.course_number, target.course_name
                );
                if store::claim_job(&job.id, JobStatus::Running, &message).is_none() {
                    clear_running(&job.id);
                    return;
                }
                let (school, session) = backend::live_pair().unwrap_or((school, session));
                match watch::choose_blind(&school, &session, &target) {
                    Ok(watch::BlindScan::Limit(message)) => {
                        append_blind_log(&job.id, &message);
                        finish_blind_ok(&job.id, &message);
                    }
                    Ok(watch::BlindScan::Wait(message)) => {
                        append_blind_log(&job.id, &message);
                        finish_blind_wait(&job.id, &watch_wait_message(&message, interval_ms));
                    }
                    Ok(watch::BlindScan::Grab(_)) => {
                        finish_blind_wait(&job.id, "选课结果未确认, 继续监视");
                    }
                    Err(err) => finish_blind_error(&job.id, &err, interval_ms),
                }
            }
            Err(err) => finish_blind_error(&job.id, &err, interval_ms),
        }
        crate::log::write(&format!("盲抢扫描结束 {}", job.id));
        clear_running(&job.id);
    });
}

fn blind_job_active(id: &str) -> bool {
    store::get_job(id).is_some_and(|job| {
        matches!(
            job.status,
            JobStatus::Queued | JobStatus::Waiting | JobStatus::Running
        )
    })
}

fn finish_blind_ok(id: &str, message: &str) {
    let Some(mut job) = store::get_job(id) else {
        return;
    };
    if !matches!(
        job.status,
        JobStatus::Queued | JobStatus::Waiting | JobStatus::Running
    ) {
        return;
    }
    job.status = JobStatus::Succeeded;
    job.message = message.to_string();
    store::put_job_if_active(&job);
}

fn finish_blind_fail(id: &str, message: &str) {
    let Some(mut job) = store::get_job(id) else {
        return;
    };
    if !matches!(
        job.status,
        JobStatus::Queued | JobStatus::Waiting | JobStatus::Running
    ) {
        return;
    }
    job.status = JobStatus::Failed;
    job.message = message.to_string();
    store::put_job_if_active(&job);
}

fn finish_blind_wait(id: &str, message: &str) {
    let Some(mut job) = store::get_job(id) else {
        return;
    };
    if !matches!(
        job.status,
        JobStatus::Queued | JobStatus::Waiting | JobStatus::Running
    ) {
        return;
    }
    job.status = JobStatus::Waiting;
    job.message = message.to_string();
    store::put_job_if_active(&job);
}

fn finish_blind_error(id: &str, err: &str, interval_ms: u128) {
    if api::session_expired(err) || err.contains("读取学籍失败") {
        BLIND_RELOGIN.store(true, Ordering::Relaxed);
        finish_blind_wait(id, "登录失效, 正在重新登录");
        return;
    }
    finish_blind_wait(id, &watch_wait_message(err, interval_ms));
}

fn append_blind_log(id: &str, line: &str) {
    let Some(mut job) = store::get_job(id) else {
        return;
    };
    if !matches!(
        job.status,
        JobStatus::Queued | JobStatus::Waiting | JobStatus::Running
    ) {
        return;
    }
    job.log.push(line.to_string());
    store::put_job_if_active(&job);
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
