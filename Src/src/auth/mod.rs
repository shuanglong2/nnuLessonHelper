pub mod cred;
pub mod des;
pub mod ocr;
pub mod store;

use crate::api::{School, Session};

pub fn connect() -> Result<School, String> {
    School::new()
}

pub fn login(school: &School, username: &str, password: &str) -> Result<Session, String> {
    school.login(username, password)
}

pub fn resume() -> Result<(School, Session), String> {
    let saved = store::load();
    if saved.has_session() {
        let school = connect()?;
        match school.restore(&saved.username, &saved.token, &saved.cookies) {
            Ok(session) => {
                let _ = store::refresh_session(&school, &session);
                return Ok((school, session));
            }
            Err(_) => {}
        }
    }
    if saved.has_password() {
        let school = connect()?;
        let session = school.login_saved(&saved.username, &saved.password)?;
        if saved.auto_login {
            let _ = store::refresh_session(&school, &session);
        }
        return Ok((school, session));
    }
    Err("请登录".to_string())
}

pub fn refresh(school: &School, username: &str, password: &str) -> Result<Session, String> {
    school.open_index()?;
    login(school, username, password)
}
