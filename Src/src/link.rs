use crate::api::{
    CascadeCatalog, CourseKind, CoursePage, CourseQuery, TeachingClass, TimetableSlot,
    UnsuccessfulItem, VolunteerItem,
};
use crate::ipc::{self, DaemonRequest, Snapshot};
use crate::kernel::{Plan, WatchSpec};
use crate::store::{Job, JobKind};

pub fn ping() -> Result<(), String> {
    ipc::call_daemon(&DaemonRequest::Ping).map(|_| ())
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
    ipc::call_daemon(&DaemonRequest::Snapshot)?
        .snapshot
        .ok_or_else(|| "Daemon 没有返回登录信息".to_string())
}

pub fn courses(query: CourseQuery) -> Result<CoursePage, String> {
    ipc::call_daemon(&DaemonRequest::Courses { query })?
        .courses
        .ok_or_else(|| "Daemon 没有返回课程".to_string())
}

pub fn selected() -> Result<Vec<VolunteerItem>, String> {
    ipc::call_daemon(&DaemonRequest::Selected)?
        .selected
        .ok_or_else(|| "Daemon 没有返回已选".to_string())
}

pub fn timetable() -> Result<Vec<TimetableSlot>, String> {
    ipc::call_daemon(&DaemonRequest::Timetable)?
        .timetable
        .ok_or_else(|| "Daemon 没有返回课表".to_string())
}

pub fn unarranged() -> Result<Vec<TimetableSlot>, String> {
    ipc::call_daemon(&DaemonRequest::Unarranged)?
        .timetable
        .ok_or_else(|| "Daemon 没有返回未安排课程".to_string())
}

pub fn unsuccessful() -> Result<Vec<UnsuccessfulItem>, String> {
    ipc::call_daemon(&DaemonRequest::Unsuccessful)?
        .unsuccessful
        .ok_or_else(|| "Daemon 没有返回落选".to_string())
}

pub fn cascade(kind: CourseKind) -> Result<CascadeCatalog, String> {
    ipc::call_daemon(&DaemonRequest::Cascade { kind })?
        .cascade
        .ok_or_else(|| "Daemon 没有返回筛选项".to_string())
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

pub fn list_jobs() -> Vec<Job> {
    ipc::call_daemon(&DaemonRequest::ListJobs)
        .ok()
        .and_then(|response| response.jobs)
        .unwrap_or_default()
}

pub fn enqueue(
    kind: JobKind,
    plan: Plan,
    watch: Option<WatchSpec>,
    open_at: Option<i64>,
) -> Result<Job, String> {
    ipc::call_daemon(&DaemonRequest::Enqueue {
        kind,
        plan,
        watch,
        open_at,
    })?
    .job
    .ok_or_else(|| "Daemon 没有返回任务".to_string())
}

pub fn start_job(id: &str) -> bool {
    ipc::call_daemon(&DaemonRequest::StartJob { id: id.to_string() })
        .ok()
        .and_then(|response| response.done)
        .unwrap_or(false)
}

pub fn pause_job(id: &str) -> bool {
    ipc::call_daemon(&DaemonRequest::PauseJob { id: id.to_string() })
        .ok()
        .and_then(|response| response.done)
        .unwrap_or(false)
}

pub fn delete_job(id: &str) -> bool {
    ipc::call_daemon(&DaemonRequest::DeleteJob { id: id.to_string() })
        .ok()
        .and_then(|response| response.done)
        .unwrap_or(false)
}

pub fn shutdown() {
    let _ = ipc::call_daemon(&DaemonRequest::Shutdown);
}
