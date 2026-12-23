use crate::paths;

pub fn db_path() -> std::path::PathBuf {
    paths::store_path()
}

pub fn ready() -> bool {
    false
}

pub fn note() -> &'static str {
    "SQLite 下一阶段落地, 当前只保留库文件位置"
}
