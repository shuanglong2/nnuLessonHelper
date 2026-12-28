use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=NNU_EMBED_DAEMON");
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let dest = out.join("daemon.exe");
    if let Ok(src) = env::var("NNU_EMBED_DAEMON") {
        println!("cargo:rerun-if-changed={src}");
        fs::copy(&src, &dest).unwrap_or_else(|err| panic!("embed Daemon failed: {err}"));
    } else if !dest.exists() {
        fs::write(&dest, []).expect("write daemon placeholder");
    }
}
