use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, params};
use serde::{Serialize, de::DeserializeOwned};

use crate::paths;

pub fn db_path() -> std::path::PathBuf {
    paths::cache_path()
}

pub fn ready() -> bool {
    open().is_ok()
}

pub fn note() -> &'static str {
    "运行目录 Cache.db 缓存课程、已选和课表"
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
        );",
    )
    .map_err(|err| format!("初始化 Cache.db 失败: {err}"))?;
    Ok(conn)
}
