#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod client;
mod cred;
mod des;
mod ocr;
mod paths;

use std::env;
use std::fs;

use crate::client::School;
use crate::cred::load;

fn main() {
    let headless = env::args().any(|arg| arg == "--login");
    if headless {
        let code = match login_once() {
            Ok(message) => {
                let _ = fs::write(
                    paths::project_root()
                        .join("Publish")
                        .join("login_result.txt"),
                    &message,
                );
                println!("{message}");
                0
            }
            Err(err) => {
                let message = format!("登录失败: {err}");
                let _ = fs::write(
                    paths::project_root()
                        .join("Publish")
                        .join("login_result.txt"),
                    &message,
                );
                eprintln!("{message}");
                1
            }
        };
        std::process::exit(code);
    }
    app::run();
}

fn login_once() -> Result<String, String> {
    let publish = paths::project_root().join("Publish");
    let _ = fs::create_dir_all(&publish);
    if des::str_enc("demoPass1", "this", "password", "is")
        != "633AC3CB117DE8952DD6E9257A04653B3EDF2A58AD80BA04"
    {
        return Err("密码加密结果和选课页不一致".to_string());
    }
    let cred = load(&paths::cred_path())?;
    let school = School::new()?;
    let session = school.login(&cred.username, &cred.password)?;
    let query = crate::client::CourseQuery {
        kind: crate::client::CourseKind::Recommend,
        conflict: "2".to_string(),
        ..crate::client::CourseQuery::default()
    };
    let courses = school.courses(&session.student, &session.token, &query)?;
    let volunteers = school
        .volunteers(&session.student, &session.token)
        .unwrap_or_default();
    let student = session.student;
    Ok(format!(
        "登录成功 {} {} {} {} 课程 {} 志愿 {}",
        student.number,
        student.name,
        student.batch_name,
        if student.can_select {
            "可选"
        } else {
            "不可选"
        },
        courses.total,
        volunteers.len()
    ))
}
