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
            Self::Succeeded => "完成",
            Self::Failed => "失败",
            Self::Cancelled => "取消",
        }
    }

    pub fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Waiting | Self::Running)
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

pub fn cancel_job(id: &str) {
    let mut jobs = list_jobs();
    if let Some(job) = jobs.iter_mut().find(|job| job.id == id) {
        if job.status.active() && job.status != JobStatus::Running {
            job.status = JobStatus::Cancelled;
            job.message = "已取消".to_string();
            put_job(job);
        }
    }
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
