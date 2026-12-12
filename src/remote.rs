//! Everything the "open remote repository" picker needs: known hosts, passwords for this
//! session, remote directory listing and a short list of recently opened remote repositories.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use crate::git::{self, Loc};

static PASSWORDS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

/// Passwords live in memory only, for the lifetime of the process.
pub fn set_password(host: &str, pw: &str) {
    PASSWORDS.lock().unwrap().insert(host.to_string(), pw.to_string());
}

pub fn password(host: &str) -> Option<String> {
    PASSWORDS.lock().unwrap().get(host).cloned()
}

pub fn forget_password(host: &str) {
    PASSWORDS.lock().unwrap().remove(host);
}

/// When ssh runs us as its SSH_ASKPASS helper, print the password and exit.
/// Returns true if this process was such a helper invocation.
pub fn run_as_askpass() -> bool {
    match std::env::var("BRAID_ASKPASS_PASSWORD") {
        Ok(pw) if std::env::var_os("BRAID_ASKPASS_MODE").is_some() => {
            println!("{pw}");
            true
        }
        _ => false,
    }
}

pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

/// Concrete `Host` aliases from ~/.ssh/config (wildcards and negations are skipped).
pub fn ssh_config_hosts() -> Vec<String> {
    let Some(home) = home() else { return Vec::new() };
    let mut out = Vec::new();
    collect_hosts(&home.join(".ssh").join("config"), &home, &mut out, 0);
    out.sort_by_key(|h| h.to_lowercase());
    out.dedup();
    out
}

fn collect_hosts(file: &std::path::Path, home: &std::path::Path, out: &mut Vec<String>, depth: usize) {
    let Ok(text) = std::fs::read_to_string(file) else { return };
    for line in text.lines() {
        let line = line.trim();
        let mut words = line.split_whitespace();
        let Some(key) = words.next() else { continue };
        if key.eq_ignore_ascii_case("host") {
            for h in words {
                if !h.contains(['*', '?', '!']) && !h.starts_with('#') {
                    out.push(h.to_string());
                }
            }
        } else if key.eq_ignore_ascii_case("include") && depth < 3 {
            for pat in words {
                let pat = pat.trim_matches('"');
                let base = home.join(".ssh");
                let path = if let Some(r) = pat.strip_prefix("~/") { home.join(r) } else { base.join(pat) };
                // Support the common `Include dir/*` form without a glob crate.
                if path.file_name().is_some_and(|n| n == "*") {
                    if let Some(dir) = path.parent() {
                        if let Ok(rd) = std::fs::read_dir(dir) {
                            for e in rd.flatten() {
                                collect_hosts(&e.path(), home, out, depth + 1);
                            }
                        }
                    }
                } else {
                    collect_hosts(&path, home, out, depth + 1);
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConnectError {
    NeedsPassword,
    Failed(String),
}

fn clean_err(stderr: &[u8]) -> String {
    let s = String::from_utf8_lossy(stderr);
    let line = s
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("Warning: Permanently added"))
        .last()
        .unwrap_or("connection failed");
    line.to_string()
}

/// Try to log in; on success returns the remote home directory.
pub fn connect(host: &str) -> Result<String, ConnectError> {
    let had_password = password(host).is_some();
    let out = git::ssh_output(host, "printf '%s\\n' \"$HOME\"").map_err(|e| ConnectError::Failed(e.to_string()))?;
    if out.status.success() {
        let home = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Ok(if home.is_empty() { "/".into() } else { home });
    }
    let err = clean_err(&out.stderr);
    if err.contains("Permission denied") {
        if had_password {
            forget_password(host);
            return Err(ConnectError::Failed("Wrong password (or the server refused it). Try again.".into()));
        }
        return Err(ConnectError::NeedsPassword);
    }
    Err(ConnectError::Failed(err))
}

#[derive(Debug, Clone)]
pub struct DirEntry {
    pub name: String,
    pub is_repo: bool,
}

#[derive(Debug, Clone)]
pub struct Listing {
    pub path: String,
    pub is_repo: bool,
    pub dirs: Vec<DirEntry>,
}

/// List sub-directories of `path` (resolved on the remote; `~` is expanded there).
pub fn list_dir(host: &str, path: &str) -> Result<Listing, String> {
    let inner = format!(
        "cd -- {} 2>/dev/null || exit 3; pwd -P; if [ -e .git ]; then echo R; else echo N; fi; \
         for f in */; do [ -d \"$f\" ] || continue; f=${{f%/}}; \
         if [ -e \"$f/.git\" ]; then echo \"g $f\"; else echo \"d $f\"; fi; done",
        git::shq_path(path)
    );
    let script = format!("sh -c {}", git::shq(&inner));
    let out = git::ssh_output(host, &script).map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(if out.status.code() == Some(3) {
            format!("Cannot open {path}")
        } else {
            clean_err(&out.stderr)
        });
    }
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let mut lines = text.lines();
    let path = lines.next().unwrap_or("/").to_string();
    let is_repo = lines.next() == Some("R");
    let mut dirs: Vec<DirEntry> = lines
        .filter_map(|l| {
            let (k, name) = l.split_once(' ')?;
            Some(DirEntry { name: name.to_string(), is_repo: k == "g" })
        })
        .collect();
    dirs.sort_by_key(|d| d.name.to_lowercase());
    Ok(Listing { path, is_repo, dirs })
}

/// Per-user settings folder (`~/.config/braid`, `%APPDATA%\\braid`).
pub fn config_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".config")))
    }?;
    Some(base.join("braid"))
}

fn recent_file() -> Option<PathBuf> {
    config_dir().map(|d| d.join("recent_remote"))
}

pub fn recent() -> Vec<Loc> {
    let Some(f) = recent_file() else { return Vec::new() };
    std::fs::read_to_string(f)
        .unwrap_or_default()
        .lines()
        .map(Loc::parse)
        .filter(|l| l.is_remote())
        .collect()
}

pub fn push_recent(loc: &Loc) {
    if !loc.is_remote() {
        return;
    }
    let Some(f) = recent_file() else { return };
    let mut all = recent();
    all.retain(|l| l != loc);
    all.insert(0, loc.clone());
    all.truncate(15);
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(f, all.iter().map(|l| l.display() + "\n").collect::<String>());
}

#[cfg(test)]
mod tests {
    /// BRAID_TEST_HOST=alias cargo test probe_real_host -- --ignored --nocapture
    #[test]
    #[ignore]
    fn probe_real_host() {
        let Ok(host) = std::env::var("BRAID_TEST_HOST") else { return };
        println!("password stored: {}", super::password(&host).is_some());
        println!("{:?}", super::connect(&host));
        let out = crate::git::ssh_output(&host, "true").unwrap();
        println!("code={:?} stderr={:?}", out.status.code(), String::from_utf8_lossy(&out.stderr));
    }
}

/// Expands a leading `~` to the home directory.
pub fn expand_tilde(p: &str) -> PathBuf {
    match p.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => match home() {
            Some(h) => h.join(rest.trim_start_matches(['/', '\\'])),
            None => PathBuf::from(p),
        },
        _ => PathBuf::from(p),
    }
}

/// The folder last used as the target of a clone (if it still exists), else the home directory.
pub fn clone_dir() -> Option<PathBuf> {
    let saved = config_dir()
        .and_then(|d| std::fs::read_to_string(d.join("clone_dir")).ok())
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| p.is_dir());
    saved.or_else(home)
}

pub fn save_clone_dir(dir: &std::path::Path) {
    if let Some(d) = config_dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("clone_dir"), dir.to_string_lossy().as_bytes());
    }
}
