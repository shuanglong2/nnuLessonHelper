use std::thread;
use std::time::Duration;

use nnu_lesson_helper::{analyse, kernel, rush, store, watch};

fn main() {
    println!("nnu-lesson-daemon");
    println!("{}", kernel::note());
    println!("{}", rush::note());
    println!("{}", watch::note());
    println!("{}", analyse::note());
    println!("{}: {}", store::note(), store::db_path().display());
    if std::env::args().any(|arg| arg == "--once") {
        return;
    }
    loop {
        thread::sleep(Duration::from_secs(30));
    }
}
