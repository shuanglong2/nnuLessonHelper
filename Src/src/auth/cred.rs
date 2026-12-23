use std::fs;
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct Cred {
    pub username: String,
    pub password: String,
}

pub fn load(path: &Path) -> Result<Cred, String> {
    let text =
        fs::read_to_string(path).map_err(|err| format!("读不到 {}: {err}", path.display()))?;
    let mut cred = Cred::default();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "Username" | "username" | "USER" => cred.username = value.trim().to_string(),
            "Password" | "password" | "PASS" => cred.password = value.trim().to_string(),
            _ => {}
        }
    }
    if cred.username.is_empty() || cred.password.is_empty() {
        return Err(format!("{} 里缺少 Username 或 Password", path.display()));
    }
    Ok(cred)
}
