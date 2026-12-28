#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use nnu_lesson_helper::gui;

fn main() {
    nnu_lesson_helper::paths::set_data_dir(nnu_lesson_helper::paths::helper_dir());
    nnu_lesson_helper::paths::set_embedded_daemon(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/daemon.exe"
    )));
    gui::run();
}
