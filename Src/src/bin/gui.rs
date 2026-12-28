#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use nnu_lesson_helper::gui;

fn main() {
    nnu_lesson_helper::paths::keep_version();
    if !nnu_lesson_helper::paths::claim_helper_instance() {
        return;
    }
    nnu_lesson_helper::paths::set_embedded_daemon(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/daemon.exe"
    )));
    nnu_lesson_helper::paths::set_data_dir(nnu_lesson_helper::paths::app_data_dir());
    if let Err(err) = nnu_lesson_helper::paths::prepare_runtime() {
        nnu_lesson_helper::paths::report_runtime_error(&err);
        return;
    }
    gui::run();
}
