use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::kernel::{Plan, WatchSpec};
use crate::paths;

pub fn db_path() -> std::path::PathBuf {
    paths::cache_path()
}

pub fn ready() -> bool {
    open().is_ok()
}

pub fn note() -> &'static str {
    "运行目录 Cache.db 缓存课程、已选、课表和任务列队"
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
            Self::Succeeded => "完成",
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
        matches!(
            self,
            Self::Paused | Self::Failed | Self::Cancelled | Self::Succeeded
        )
    }

    pub fn can_delete(self) -> bool {
        self != Self::Running
    }

    pub fn finished(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }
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
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let _ = conn.execute(
        "INSERT INTO cache(key, value, updated_at) VALUES(?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, payload, now],
    );
}

pub fn list_jobs() -> Vec<Job> {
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

pub fn get_job(id: &str) -> Option<Job> {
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

pub fn put_job(job: &Job) {
    let Ok(conn) = open() else {
        return;
    };
    let Ok(payload) = serde_json::to_string(job) else {
        return;
    };
    let _ = conn.execute(
        "INSERT INTO jobs(id, payload, created_at) VALUES(?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
        params![job.id, payload, job.created_at],
    );
}

pub fn active_job_count() -> usize {
    list_jobs()
        .into_iter()
        .filter(|job| job.status.active())
        .count()
}

pub fn pause_job(id: &str) -> bool {
    let Some(mut job) = get_job(id) else {
        return false;
    };
    if !job.status.can_pause() {
        return false;
    }
    job.status = JobStatus::Paused;
    job.message = "已暂停".to_string();
    put_job(&job);
    true
}

pub fn start_job(id: &str) -> bool {
    let Some(mut job) = get_job(id) else {
        return false;
    };
    if !job.status.can_start() {
        return false;
    }
    job.status = JobStatus::Queued;
    job.message = "已启动, 等待 Daemon 执行".to_string();
    put_job(&job);
    true
}

pub fn delete_job(id: &str) -> bool {
    let Some(job) = get_job(id) else {
        return false;
    };
    if !job.status.can_delete() {
        return false;
    }
    let Ok(conn) = open() else {
        return false;
    };
    conn.execute("DELETE FROM jobs WHERE id = ?1", params![id])
        .ok()
        .is_some_and(|count| count > 0)
}

pub fn pause_jobs(kind: JobKind) -> usize {
    let mut count = 0;
    for job in list_jobs() {
        if job.kind == kind && pause_job(&job.id) {
            count += 1;
        }
    }
    count
}

pub fn start_jobs(kind: JobKind) -> usize {
    let mut count = 0;
    for job in list_jobs() {
        if job.kind == kind && start_job(&job.id) {
            count += 1;
        }
    }
    count
}

pub fn delete_finished(kind: JobKind) -> usize {
    let mut count = 0;
    for job in list_jobs() {
        if job.kind == kind && job.status.finished() && delete_job(&job.id) {
            count += 1;
        }
    }
    count
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn open() -> Result<Connection, String> {
    let path = db_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let conn = Connection::open(&path).map_err(|err| format!("打开 Cache.db 失败: {err}"))?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cache (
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
