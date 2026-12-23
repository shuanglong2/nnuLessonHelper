#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::env;
use std::fs;

use nnu_lesson_helper::gui;
use nnu_lesson_helper::paths;

fn main() {
    let headless = env::args().any(|arg| arg == "--login");
    if headless {
        let code = match gui::login_once() {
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
    gui::run();
}
