use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::api::{
    CascadeCatalog, Course, CourseKind, CoursePage, CourseQuery, Student, TimetableSlot,
    UnsuccessfulItem, VolunteerItem, course_matches,
};
use crate::kernel::{Plan, StepOp, WatchSpec};
use crate::paths;

static RUSH_JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());
static JOB_WRITE: Mutex<()> = Mutex::new(());

pub fn db_path() -> std::path::PathBuf {
    paths::cache_path()
}

pub fn ready() -> bool {
    open().is_ok()
}

pub fn note() -> &'static str {
    "数据目录 Cache.db 缓存分类、课程、教学班、已选、课表和监视任务"
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobKind {
    Rush,
    Watch,
}

impl JobKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Rush => "抢课",
            Self::Watch => "监视",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobStatus {
    Queued,
    Waiting,
    Running,
    Paused,
    Succeeded,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "排队",
            Self::Waiting => "等待",
            Self::Running => "执行中",
            Self::Paused => "暂停",
            Self::Succeeded => "成功",
            Self::Failed => "失败",
            Self::Cancelled => "取消",
        }
    }

    pub fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Waiting | Self::Running)
    }

    pub fn can_pause(self) -> bool {
        matches!(self, Self::Queued | Self::Waiting)
    }

    pub fn can_start(self) -> bool {
        matches!(self, Self::Paused | Self::Failed | Self::Cancelled)
    }

    pub fn can_delete(self) -> bool {
        self != Self::Running
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobStyle {
    Quick,
    #[default]
    Solve,
    Blind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpStatus {
    #[default]
    Waiting,
    Running,
    Succeeded,
    Failed,
}

impl OpStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Waiting => "等待",
            Self::Running => "进行中",
            Self::Succeeded => "成功",
            Self::Failed => "失败",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JobOp {
    pub op: StepOp,
    pub teaching_class_id: String,
    pub course_number: String,
    pub kind_label: String,
    pub status: OpStatus,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub kind: JobKind,
    pub name: String,
    pub plan: Plan,
    pub watch: Option<WatchSpec>,
    pub open_at: Option<i64>,
    pub status: JobStatus,
    pub message: String,
    pub log: Vec<String>,
    pub created_at: i64,
    #[serde(default)]
    pub style: JobStyle,
    #[serde(default)]
    pub ops: Vec<JobOp>,
    #[serde(default)]
    pub path: Vec<String>,
    #[serde(default)]
    pub before: Vec<String>,
    #[serde(default)]
    pub after: Vec<String>,
    #[serde(default)]
    pub added: Vec<String>,
    #[serde(default)]
    pub dropped: Vec<String>,
    #[serde(default)]
    pub used_fallback: bool,
}

impl Job {
    pub fn is_quick(&self) -> bool {
        self.style == JobStyle::Quick || self.name.starts_with("快速")
    }

    pub fn is_blind(&self) -> bool {
        self.style == JobStyle::Blind
            || self.name.starts_with("盲抢")
            || self.watch.as_ref().is_some_and(|spec| spec.blind.is_some())
    }
}

pub fn get_json<T: DeserializeOwned>(key: &str) -> Option<T> {
    let conn = open().ok()?;
    let value: String = conn
        .query_row(
            "SELECT value FROM cache WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .ok()?;
    serde_json::from_str(&value).ok()
}

pub fn put_json<T: Serialize>(key: &str, value: &T) {
    let Ok(conn) = open() else {
        return;
    };
    let Ok(payload) = serde_json::to_string(value) else {
        return;
    };
    let now = now_secs();
    let _ = conn.execute(
        "INSERT INTO cache(key, value, updated_at) VALUES(?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, payload, now],
    );
}

pub fn cached_student() -> Option<Student> {
    get_json("student:v1")
}

pub fn put_student(student: &Student) {
    if student.number.trim().is_empty() {
        return;
    }
    if let Some(cached) = cached_student()
        && batch_missing(student)
        && !batch_missing(&cached)
    {
        let mut merged = student.clone();
        keep_batch(&mut merged, &cached);
        put_json("student:v1", &merged);
        return;
    }
    put_json("student:v1", student);
}

pub fn cached_selected() -> Vec<VolunteerItem> {
    get_json("selected:v3").unwrap_or_default()
}

pub fn put_selected(items: &[VolunteerItem]) {
    put_json("selected:v3", &items.to_vec());
}

pub fn cached_timetable() -> Vec<TimetableSlot> {
    get_json("timetable:v3").unwrap_or_default()
}

pub fn put_timetable(slots: &[TimetableSlot]) {
    put_json("timetable:v3", &slots.to_vec());
}

pub fn cached_unarranged() -> Vec<TimetableSlot> {
    get_json("unarranged:v3").unwrap_or_default()
}

pub fn put_unarranged(slots: &[TimetableSlot]) {
    put_json("unarranged:v3", &slots.to_vec());
}

pub fn cached_unsuccessful() -> Vec<UnsuccessfulItem> {
    get_json("unsuccessful:v3").unwrap_or_default()
}

pub fn put_unsuccessful(items: &[UnsuccessfulItem]) {
    put_json("unsuccessful:v3", &items.to_vec());
}

pub fn cached_cascade(kind: CourseKind) -> Option<CascadeCatalog> {
    get_json(&format!("cascade:v1:{}", kind.code()))
}

pub fn put_cascade(kind: CourseKind, catalog: &CascadeCatalog) {
    put_json(&format!("cascade:v1:{}", kind.code()), catalog);
}

pub fn cached_catalog(kind: CourseKind) -> Vec<Course> {
    get_json(&format!("catalog:v1:{}", kind.code())).unwrap_or_default()
}

pub fn put_catalog(kind: CourseKind, courses: &[Course]) {
    put_json(&format!("catalog:v1:{}", kind.code()), &courses.to_vec());
    remember_course_tags(
        courses
            .iter()
            .flat_map(|course| course.tags.iter().cloned()),
    );
}

pub fn cached_course_tags() -> Vec<String> {
    get_json("course_tags:v1").unwrap_or_default()
}

pub fn remember_course_tags(tags: impl IntoIterator<Item = String>) {
    let mut known = cached_course_tags();
    let mut changed = false;
    for tag in tags {
        let tag = tag.trim().to_string();
        if tag.is_empty() || known.iter().any(|item| item == &tag) {
            continue;
        }
        known.push(tag);
        changed = true;
    }
    if changed {
        put_json("course_tags:v1", &known);
    }
}

pub fn merge_catalog(kind: CourseKind, courses: &[Course]) {
    if courses.is_empty() {
        return;
    }
    let mut catalog = cached_catalog(kind);
    for course in courses {
        if let Some(existing) = catalog
            .iter_mut()
            .find(|item| item.number == course.number && !course.number.is_empty())
        {
            *existing = course.clone();
        } else {
            catalog.push(course.clone());
        }
    }
    put_catalog(kind, &catalog);
    remember_course_tags(
        courses
            .iter()
            .flat_map(|course| course.tags.iter().cloned()),
    );
}

pub fn query_catalog(query: &CourseQuery) -> CoursePage {
    let mut courses: Vec<Course> = cached_catalog(query.kind)
        .into_iter()
        .filter(|course| catalog_matches(course, query))
        .collect();
    let total = courses.len() as u32;
    let start = (query.page as usize).saturating_mul(10);
    if start >= courses.len() {
        courses.clear();
    } else {
        let end = (start + 10).min(courses.len());
        courses = courses[start..end].to_vec();
    }
    CoursePage {
        total,
        page: query.page,
        courses,
    }
}

pub fn catalog_ready() -> bool {
    CourseKind::ALL
        .into_iter()
        .any(|kind| !cached_catalog(kind).is_empty())
}

pub fn list_watch_jobs() -> Vec<Job> {
    list_db_jobs()
        .into_iter()
        .filter(|job| job.kind == JobKind::Watch)
        .collect()
}

pub fn list_jobs() -> Vec<Job> {
    let mut jobs = list_watch_jobs();
    if let Ok(guard) = RUSH_JOBS.lock() {
        jobs.extend(guard.iter().cloned());
    }
    jobs.sort_by(|left, right| right.created_at.cmp(&left.created_at));
    jobs
}

pub fn get_job(id: &str) -> Option<Job> {
    if id.starts_with(JobKind::Rush.label()) {
        return RUSH_JOBS
            .lock()
            .ok()
            .and_then(|guard| guard.iter().find(|job| job.id == id).cloned());
    }
    let conn = open().ok()?;
    let payload: String = conn
        .query_row(
            "SELECT payload FROM jobs WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .ok()?;
    serde_json::from_str(&payload).ok()
}

pub fn insert_job(job: &Job) -> bool {
    let Ok(_guard) = JOB_WRITE.lock() else {
        return false;
    };
    write_job(job, true)
}

pub fn put_job(job: &Job) -> bool {
    let Ok(_guard) = JOB_WRITE.lock() else {
        return false;
    };
    write_job(job, false)
}

fn write_job(job: &Job, insert: bool) -> bool {
    let mut job = job.clone();
    if job.log.len() > 80 {
        let skip = job.log.len() - 80;
        job.log.drain(0..skip);
    }
    if job.kind == JobKind::Rush {
        let Ok(mut guard) = RUSH_JOBS.lock() else {
            return false;
        };
        if let Some(existing) = guard.iter_mut().find(|item| item.id == job.id) {
            *existing = job;
            return true;
        }
        if insert {
            guard.push(job);
            return true;
        }
        return false;
    }
    let Ok(conn) = open() else {
        return false;
    };
    let Ok(payload) = serde_json::to_string(&job) else {
        return false;
    };
    if insert {
        conn.execute(
            "INSERT INTO jobs(id, payload, created_at) VALUES(?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
            params![job.id, payload, job.created_at],
        )
        .is_ok()
    } else {
        conn.execute(
            "UPDATE jobs SET payload = ?2 WHERE id = ?1",
            params![job.id, payload],
        )
        .ok()
        .is_some_and(|count| count > 0)
    }
}

pub fn purge_rush_jobs() {
    if let Ok(mut guard) = RUSH_JOBS.lock() {
        guard.clear();
    }
    let Ok(conn) = open() else {
        return;
    };
    let Ok(mut stmt) = conn.prepare("SELECT id, payload FROM jobs") else {
        return;
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }) else {
        return;
    };
    let stale: Vec<String> = rows
        .filter_map(|row| row.ok())
        .filter(|(_, payload)| {
            serde_json::from_str::<Job>(payload)
                .map(|job| job.kind == JobKind::Rush)
                .unwrap_or(false)
        })
        .map(|(id, _)| id)
        .collect();
    drop(stmt);
    for id in stale {
        let _ = conn.execute("DELETE FROM jobs WHERE id = ?1", params![id]);
    }
}

pub fn active_job_count() -> usize {
    list_jobs()
        .into_iter()
        .filter(|job| job.status.active())
        .count()
}

pub fn pause_job(id: &str) -> bool {
    let Ok(_guard) = JOB_WRITE.lock() else {
        return false;
    };
    let Some(mut job) = get_job(id) else {
        return false;
    };
    if !job.status.can_pause() {
        return false;
    }
    job.status = JobStatus::Paused;
    job.message = "已暂停".to_string();
    write_job(&job, false)
}

pub fn start_job(id: &str) -> bool {
    let Ok(_guard) = JOB_WRITE.lock() else {
        return false;
    };
    let Some(mut job) = get_job(id) else {
        return false;
    };
    if !job.status.can_start() {
        return false;
    }
    job.status = JobStatus::Queued;
    job.message = "已启动, 等待后台执行".to_string();
    write_job(&job, false)
}

pub fn delete_job(id: &str) -> bool {
    let Ok(_guard) = JOB_WRITE.lock() else {
        return false;
    };
    let Some(job) = get_job(id) else {
        return false;
    };
    if !job.status.can_delete() {
        return false;
    }
    if job.kind == JobKind::Rush {
        if let Ok(mut guard) = RUSH_JOBS.lock() {
            let before = guard.len();
            guard.retain(|item| item.id != id);
            return guard.len() < before;
        }
        return false;
    }
    let Ok(conn) = open() else {
        return false;
    };
    conn.execute("DELETE FROM jobs WHERE id = ?1", params![id])
        .ok()
        .is_some_and(|count| count > 0)
}

pub fn put_job_if_status(job: &Job, status: JobStatus) -> bool {
    let Ok(_guard) = JOB_WRITE.lock() else {
        return false;
    };
    let Some(current) = get_job(&job.id) else {
        return false;
    };
    if current.status != status {
        return false;
    }
    write_job(job, false)
}

pub fn put_job_if_pending(job: &Job) -> bool {
    let Ok(_guard) = JOB_WRITE.lock() else {
        return false;
    };
    let Some(current) = get_job(&job.id) else {
        return false;
    };
    if !matches!(current.status, JobStatus::Queued | JobStatus::Waiting) {
        return false;
    }
    write_job(job, false)
}

pub fn put_job_if_active(job: &Job) -> bool {
    let Ok(_guard) = JOB_WRITE.lock() else {
        return false;
    };
    let Some(current) = get_job(&job.id) else {
        return false;
    };
    if !current.status.active() {
        return false;
    }
    write_job(job, false)
}

pub fn claim_job(id: &str, status: JobStatus, message: &str) -> Option<Job> {
    let Ok(_guard) = JOB_WRITE.lock() else {
        return None;
    };
    let mut job = get_job(id)?;
    if !matches!(job.status, JobStatus::Queued | JobStatus::Waiting) {
        return None;
    }
    job.status = status;
    job.message = message.to_string();
    if write_job(&job, false) {
        Some(job)
    } else {
        None
    }
}

pub fn kind_for_course(course_number: &str) -> Option<CourseKind> {
    let number = course_number.trim();
    if number.is_empty() {
        return None;
    }
    const ORDER: [CourseKind; 8] = [
        CourseKind::Public,
        CourseKind::Sport,
        CourseKind::Minor,
        CourseKind::Micro,
        CourseKind::Retake,
        CourseKind::UnProgram,
        CourseKind::Program,
        CourseKind::Recommend,
    ];
    ORDER.into_iter().find(|kind| {
        cached_catalog(*kind)
            .iter()
            .any(|course| course.number == number)
    })
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

pub fn batch_missing(student: &Student) -> bool {
    student.batch_name.trim().is_empty()
        || student.batch_code.trim().is_empty()
        || student.type_name.trim().is_empty() && student.type_code.trim().is_empty()
}

pub fn keep_batch(student: &mut Student, cached: &Student) {
    if student.name.trim().is_empty() {
        student.name = cached.name.clone();
    }
    if student.college.trim().is_empty() {
        student.college = cached.college.clone();
    }
    if student.department.trim().is_empty() {
        student.department = cached.department.clone();
    }
    student.batch_name = cached.batch_name.clone();
    student.batch_code = cached.batch_code.clone();
    student.batch_type = cached.batch_type.clone();
    student.type_code = cached.type_code.clone();
    student.type_name = cached.type_name.clone();
    student.strategy = cached.strategy.clone();
    student.can_select = cached.can_select;
    student.display_sport = cached.display_sport;
    student.display_minor = cached.display_minor;
    student.display_micro = cached.display_micro;
    student.term_label = cached.term_label.clone();
    if student.begin_time.trim().is_empty() {
        student.begin_time = cached.begin_time.clone();
    }
    if student.end_time.trim().is_empty() {
        student.end_time = cached.end_time.clone();
    }
}

fn list_db_jobs() -> Vec<Job> {
    let Ok(conn) = open() else {
        return Vec::new();
    };
    let Ok(mut stmt) = conn.prepare("SELECT payload FROM jobs ORDER BY created_at DESC") else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
        return Vec::new();
    };
    rows.filter_map(|row| row.ok())
        .filter_map(|payload| serde_json::from_str(&payload).ok())
        .collect()
}

fn catalog_matches(course: &Course, query: &CourseQuery) -> bool {
    if !course_matches(course, query) {
        return false;
    }
    let keyword = query.keyword.trim();
    if !keyword.is_empty()
        && !course.name.contains(keyword)
        && !course.number.contains(keyword)
        && !course
            .classes
            .iter()
            .any(|class| class.id.contains(keyword) || class.course_index.contains(keyword))
    {
        return false;
    }
    let teacher = query.teacher.trim();
    if !teacher.is_empty()
        && !course
            .classes
            .iter()
            .any(|class| class.teacher.contains(teacher))
    {
        return false;
    }
    if !query.department.is_empty() && !course.department.contains(&query.department) {
        let cached = cached_cascade(CourseKind::School)
            .or_else(|| cached_cascade(CourseKind::UnProgram))
            .map(|catalog| {
                catalog.colleges.iter().any(|item| {
                    item.code == query.department && course.department.contains(&item.name)
                })
            })
            .unwrap_or(false);
        if !cached && course.department != query.department {
            return false;
        }
    }
    if !nature_matches(&course.nature, &query.nature) {
        return false;
    }
    if !query.category.is_empty() && !category_matches(&course.category, &query.category) {
        return false;
    }
    if !query.public_category.is_empty()
        && !course.category.contains(&query.public_category)
        && !public_category_matches(&course.category, &query.public_category)
    {
        return false;
    }
    match query.capacity.as_str() {
        "0" if !course.classes.iter().any(|class| !class.full) => return false,
        "1" if !course.classes.iter().any(|class| class.full) => return false,
        _ => {}
    }
    match query.conflict.as_str() {
        "0" if !course.classes.iter().any(|class| !class.conflict) => return false,
        "1" if !course.classes.iter().any(|class| class.conflict) => return false,
        _ => {}
    }
    true
}

fn nature_matches(nature: &str, code: &str) -> bool {
    match code {
        "1" => nature.contains("必修"),
        "2" => nature.contains("选修"),
        _ => true,
    }
}

fn category_matches(category: &str, code: &str) -> bool {
    let label = match code {
        "1" => "公共必修",
        "2" => "博雅",
        "3" => "自主发展",
        "5" => "专业基础",
        "6" => "专业主干",
        "7" => "学科基础",
        "8" => "教师教育",
        _ => return true,
    };
    category.contains(label) || category == code
}

fn public_category_matches(category: &str, code: &str) -> bool {
    let label = match code {
        "01" => "人文",
        "02" => "科技",
        "03" => "艺术",
        "04" => "创新",
        _ => return true,
    };
    category.contains(label)
}

fn open() -> Result<Connection, String> {
    let path = db_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let conn = Connection::open(&path).map_err(|err| format!("打开 Cache.db 失败: {err}"))?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|err| format!("设置 Cache.db 等待失败: {err}"))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         CREATE TABLE IF NOT EXISTS cache (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS jobs (
            id TEXT PRIMARY KEY,
            payload TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );",
    )
    .map_err(|err| format!("初始化 Cache.db 失败: {err}"))?;
    Ok(conn)
}
