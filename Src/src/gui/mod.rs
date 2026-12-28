mod app;
mod clip;
mod graph;
mod mission;
mod quick;
mod theme;
mod when;

use std::fs;

use crate::api::{CourseKind, CourseQuery};
use crate::auth::{self, cred, des};
use crate::paths;
use crate::phase;

pub fn run() {
    app::run();
}

pub fn login_once() -> Result<String, String> {
    let publish = paths::project_root().join("Publish");
    let _ = fs::create_dir_all(&publish);
    if des::str_enc("demoPass1", "this", "password", "is")
        != "633AC3CB117DE8952DD6E9257A04653B3EDF2A58AD80BA04"
    {
        return Err("密码加密结果和选课页不一致".to_string());
    }
    let cred = cred::load(&paths::cred_path())?;
    let school = auth::connect()?;
    let session = auth::login(&school, &cred.username, &cred.password)?;
    let query = CourseQuery {
        kind: CourseKind::Recommend,
        conflict: "2".to_string(),
        ..CourseQuery::default()
    };
    let courses = school.courses(&session.student, &session.token, &query)?;
    let selected = phase::selected(&school, &session.student, &session.token).unwrap_or_default();
    let student = session.student;
    let phase = phase::SelectPhase::of(&student);
    Ok(format!(
        "登录成功 {} {} {} {} {} 课程 {} 已选 {}",
        student.number,
        student.name,
        student.batch_name,
        phase.label(),
        if student.can_select {
            "可选"
        } else {
            "不可选"
        },
        courses.total,
        selected.len()
    ))
}
