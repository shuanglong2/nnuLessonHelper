use crate::api::{
    CascadeCatalog, CourseKind, CoursePage, CourseQuery, TeachingClass, TimetableSlot,
    UnsuccessfulItem, VolunteerItem,
};
use crate::health::Health;
use crate::ipc::{self, DaemonRequest, Snapshot};
use crate::kernel::{Plan, WatchSpec};
use crate::store::{self, Job, JobKind};
use crate::watch;

pub fn ping() -> Result<(), String> {
    ipc::call_daemon(&DaemonRequest::Ping).map(|_| ())
}

pub fn health() -> Result<Health, String> {
    ipc::health_daemon()
}

pub fn resume() -> Result<Snapshot, String> {
    ipc::call_daemon(&DaemonRequest::Resume)?
        .snapshot
        .ok_or_else(|| "Daemon 没有返回登录信息".to_string())
}

pub fn login(
    username: &str,
    password: &str,
    remember_password: bool,
    auto_login: bool,
) -> Result<Snapshot, String> {
    ipc::call_daemon(&DaemonRequest::Login {
        username: username.to_string(),
        password: password.to_string(),
        remember_password,
        auto_login,
    })?
    .snapshot
    .ok_or_else(|| "Daemon 没有返回登录信息".to_string())
}

pub fn logout() -> Result<(), String> {
    ipc::call_daemon(&DaemonRequest::Logout).map(|_| ())
}

pub fn snapshot() -> Result<Snapshot, String> {
    match ipc::call_daemon(&DaemonRequest::Snapshot) {
        Ok(response) => response
            .snapshot
            .ok_or_else(|| "Daemon 没有返回登录信息".to_string()),
        Err(_) => cached_snapshot(),
    }
}

pub fn courses(query: CourseQuery) -> Result<CoursePage, String> {
    match ipc::call_daemon(&DaemonRequest::Courses {
        query: query.clone(),
    }) {
        Ok(response) => response
            .courses
            .ok_or_else(|| "Daemon 没有返回课程".to_string()),
        Err(_) => Ok(store::query_catalog(&query)),
    }
}

pub fn selected() -> Result<Vec<VolunteerItem>, String> {
    match ipc::call_daemon(&DaemonRequest::Selected) {
        Ok(response) => response
            .selected
            .ok_or_else(|| "Daemon 没有返回已选".to_string()),
        Err(_) => Ok(store::cached_selected()),
    }
}

pub fn timetable() -> Result<Vec<TimetableSlot>, String> {
    match ipc::call_daemon(&DaemonRequest::Timetable) {
        Ok(response) => response
            .timetable
            .ok_or_else(|| "Daemon 没有返回课表".to_string()),
        Err(_) => Ok(store::cached_timetable()),
    }
}

pub fn unarranged() -> Result<Vec<TimetableSlot>, String> {
    match ipc::call_daemon(&DaemonRequest::Unarranged) {
        Ok(response) => response
            .timetable
            .ok_or_else(|| "Daemon 没有返回未安排课程".to_string()),
        Err(_) => Ok(store::cached_unarranged()),
    }
}

pub fn unsuccessful() -> Result<Vec<UnsuccessfulItem>, String> {
    match ipc::call_daemon(&DaemonRequest::Unsuccessful) {
        Ok(response) => response
            .unsuccessful
            .ok_or_else(|| "Daemon 没有返回落选".to_string()),
        Err(_) => Ok(store::cached_unsuccessful()),
    }
}

pub fn cascade(kind: CourseKind) -> Result<CascadeCatalog, String> {
    match ipc::call_daemon(&DaemonRequest::Cascade { kind }) {
        Ok(response) => response
            .cascade
            .ok_or_else(|| "Daemon 没有返回筛选项".to_string()),
        Err(_) => store::cached_cascade(kind).ok_or_else(|| "还没有缓存筛选项".to_string()),
    }
}

pub fn test_classes(
    kind: CourseKind,
    teaching_class_id: &str,
) -> Result<Vec<TeachingClass>, String> {
    ipc::call_daemon(&DaemonRequest::TestClasses {
        kind,
        teaching_class_id: teaching_class_id.to_string(),
    })?
    .classes
    .ok_or_else(|| "Daemon 没有返回实验班".to_string())
}

pub fn class_free(teaching_class_id: &str) -> Result<bool, String> {
    ipc::call_daemon(&DaemonRequest::ClassFree {
        teaching_class_id: teaching_class_id.to_string(),
    })?
    .free
    .ok_or_else(|| "Daemon 没有返回余量".to_string())
}

pub fn choose(
    kind: CourseKind,
    teaching_class_id: &str,
    volunteer: &str,
    test_teaching_class_id: Option<&str>,
) -> Result<String, String> {
    ipc::call_daemon(&DaemonRequest::Choose {
        kind,
        teaching_class_id: teaching_class_id.to_string(),
        volunteer: volunteer.to_string(),
        test_teaching_class_id: test_teaching_class_id.map(str::to_string),
    })?
    .message
    .ok_or_else(|| "Daemon 没有返回选课结果".to_string())
}

pub fn drop_course(teaching_class_id: &str) -> Result<String, String> {
    ipc::call_daemon(&DaemonRequest::Drop {
        teaching_class_id: teaching_class_id.to_string(),
    })?
    .message
    .ok_or_else(|| "Daemon 没有返回退课结果".to_string())
}

pub fn list_jobs() -> Result<Vec<Job>, String> {
    match ipc::call_daemon(&DaemonRequest::ListJobs) {
        Ok(response) => response
            .jobs
            .ok_or_else(|| "Daemon 没有返回任务".to_string()),
        Err(_) if !crate::rush::daemon_running() => Ok(store::list_jobs()),
        Err(err) => Err(err),
    }
}

pub fn enqueue(
    kind: JobKind,
    plan: Plan,
    watch_spec: Option<WatchSpec>,
    open_at: Option<i64>,
) -> Result<Job, String> {
    match ipc::call_daemon(&DaemonRequest::Enqueue {
        kind,
        plan: plan.clone(),
        watch: watch_spec.clone(),
        open_at,
    }) {
        Ok(response) => response
            .job
            .ok_or_else(|| "Daemon 没有返回任务".to_string()),
        Err(_) if kind == JobKind::Watch && !crate::rush::daemon_running() => {
            let job = watch::enqueue(plan, watch_spec.unwrap_or_default(), open_at);
            if store::get_job(&job.id).is_none() {
                Err("任务写入失败".to_string())
            } else {
                Ok(job)
            }
        }
        Err(err) => Err(err),
    }
}

pub fn start_job(id: &str) -> bool {
    ipc::call_daemon(&DaemonRequest::StartJob { id: id.to_string() })
        .ok()
        .and_then(|response| response.done)
        .unwrap_or_else(|| watch_fallback(id, store::start_job))
}

pub fn pause_job(id: &str) -> bool {
    ipc::call_daemon(&DaemonRequest::PauseJob { id: id.to_string() })
        .ok()
        .and_then(|response| response.done)
        .unwrap_or_else(|| watch_fallback(id, store::pause_job))
}

pub fn delete_job(id: &str) -> bool {
    ipc::call_daemon(&DaemonRequest::DeleteJob { id: id.to_string() })
        .ok()
        .and_then(|response| response.done)
        .unwrap_or_else(|| watch_fallback(id, store::delete_job))
}

fn watch_fallback(id: &str, op: fn(&str) -> bool) -> bool {
    id.starts_with(JobKind::Watch.label()) && op(id)
}

fn cached_snapshot() -> Result<Snapshot, String> {
    let student = store::cached_student().ok_or_else(|| "还没有缓存学籍".to_string())?;
    Ok(Snapshot {
        student,
        selected: store::cached_selected(),
        online: "--".to_string(),
    })
}

pub fn shutdown() {
    let _ = ipc::shutdown_daemon();
}
