pub mod cred;
pub mod des;
pub mod ocr;

use crate::api::{School, Session};

pub fn connect() -> Result<School, String> {
    School::new()
}

pub fn login(school: &School, username: &str, password: &str) -> Result<Session, String> {
    school.login(username, password)
}

pub fn refresh(school: &School, username: &str, password: &str) -> Result<Session, String> {
    school.open_index()?;
    login(school, username, password)
}
