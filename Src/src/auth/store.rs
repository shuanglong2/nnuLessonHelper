use std::fs;
use std::path::PathBuf;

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

pub fn path() -> PathBuf {
    paths::auth_path()
}

pub fn load() -> SavedAuth {
    let Ok(text) = fs::read_to_string(path()) else {
        return SavedAuth::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save(saved: &SavedAuth) -> Result<(), String> {
    let path = path();
    let json =
        serde_json::to_string_pretty(saved).map_err(|err| format!("写入登录信息失败: {err}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|err| format!("写入 {} 失败: {err}", tmp.display()))?;
    if path.exists() {
        fs::remove_file(&path).map_err(|err| format!("更新 {} 失败: {err}", path.display()))?;
    }
    fs::rename(&tmp, &path).map_err(|err| format!("保存 {} 失败: {err}", path.display()))
}

pub fn persist_login(
    username: &str,
    plain_password: &str,
    remember_password: bool,
    auto_login: bool,
    school: &School,
    session: &Session,
) -> Result<(), String> {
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
    save(&saved)
}

pub fn refresh_session(school: &School, session: &Session) -> Result<(), String> {
    let mut saved = load();
    if !saved.auto_login {
        return Ok(());
    }
    saved.username = session.student.number.clone();
    saved.student_name = session.student.name.clone();
    saved.token = session.token.clone();
    saved.cookies = school.cookie_header();
    save(&saved)
}
