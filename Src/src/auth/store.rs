use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::api::{School, Session};
use crate::auth::des;
use crate::paths;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedAuth {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub remember_password: bool,
    #[serde(default)]
    pub auto_login: bool,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub cookies: String,
    #[serde(default)]
    pub student_name: String,
}

impl SavedAuth {
    pub fn has_session(&self) -> bool {
        self.auto_login
            && !self.username.trim().is_empty()
            && !self.token.trim().is_empty()
            && !self.cookies.trim().is_empty()
    }

    pub fn has_password(&self) -> bool {
        self.remember_password
            && !self.username.trim().is_empty()
            && !self.password.trim().is_empty()
    }
}

static AUTH_LOCK: Mutex<()> = Mutex::new(());

pub fn path() -> PathBuf {
    paths::auth_path()
}

pub fn load() -> SavedAuth {
    let _guard = AUTH_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    load_unlocked()
}

fn load_unlocked() -> SavedAuth {
    let path = path();
    if let Ok(text) = fs::read_to_string(&path)
        && let Ok(saved) = serde_json::from_str(&text)
    {
        return saved;
    }
    let bak = path.with_extension("json.bak");
    let Ok(text) = fs::read_to_string(&bak) else {
        return SavedAuth::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save(saved: &SavedAuth) -> Result<(), String> {
    let _guard = AUTH_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    save_unlocked(saved)
}

fn save_unlocked(saved: &SavedAuth) -> Result<(), String> {
    let path = path();
    let json =
        serde_json::to_string_pretty(saved).map_err(|err| format!("写入登录信息失败: {err}"))?;
    let tmp = path.with_extension("json.tmp");
    let bak = path.with_extension("json.bak");
    fs::write(&tmp, json).map_err(|err| format!("写入 {} 失败: {err}", tmp.display()))?;
    if path.exists() {
        let _ = fs::remove_file(&bak);
        fs::rename(&path, &bak).map_err(|err| format!("更新 {} 失败: {err}", path.display()))?;
    }
    match fs::rename(&tmp, &path) {
        Ok(()) => {
            let _ = fs::remove_file(&bak);
            Ok(())
        }
        Err(err) => {
            if bak.exists() {
                let _ = fs::rename(&bak, &path);
            }
            Err(format!("保存 {} 失败: {err}", path.display()))
        }
    }
}

pub fn persist_login(
    username: &str,
    plain_password: &str,
    remember_password: bool,
    auto_login: bool,
    school: &School,
    session: &Session,
) -> Result<(), String> {
    let _guard = AUTH_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let mut saved = SavedAuth {
        remember_password,
        auto_login,
        student_name: session.student.name.clone(),
        ..SavedAuth::default()
    };
    if remember_password || auto_login {
        saved.username = username.trim().to_string();
    }
    if remember_password {
        saved.password = des::encrypt_password(plain_password);
    }
    if auto_login {
        saved.token = session.token.clone();
        saved.cookies = school.cookie_header();
    }
    save_unlocked(&saved)
}

pub fn refresh_session(school: &School, session: &Session) -> Result<(), String> {
    let _guard = AUTH_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let mut saved = load_unlocked();
    if !saved.auto_login {
        return Ok(());
    }
    saved.username = session.student.number.clone();
    saved.student_name = session.student.name.clone();
    saved.token = session.token.clone();
    saved.cookies = school.cookie_header();
    save_unlocked(&saved)
}
