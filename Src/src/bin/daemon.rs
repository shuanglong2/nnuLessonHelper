use nnu_lesson_helper::{analyse, kernel, rush, store, watch};

fn main() {
    println!("nnu-lesson-daemon");
    println!("{}", kernel::note());
    println!("{}", rush::note());
    println!("{}", watch::note());
    println!("{}", analyse::note());
    println!("{}: {}", store::note(), store::db_path().display());
    let once = std::env::args().any(|arg| arg == "--once");
    rush::run_loop(once);
}
