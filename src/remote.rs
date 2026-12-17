//! Everything the "open remote repository" picker needs: known hosts, passwords for this
//! session, remote directory listing and a short list of recently opened remote repositories.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use crate::git::{self, Loc};

static PASSWORDS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);
static SAVED_HOSTS_CACHE: LazyLock<Mutex<Option<Vec<SavedHost>>>> = LazyLock::new(Default::default);
static RECENT_REPOS_CACHE: LazyLock<Mutex<Option<Vec<Loc>>>> = LazyLock::new(Default::default);

/// An SSH host remembered by Braid, with an optional user-chosen display name and last browsed folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedHost {
    pub target: String,
    pub name: String,
    pub last_dir: Option<String>,
}

impl SavedHost {
    pub fn label(&self) -> &str {
        if self.name.trim().is_empty() { &self.target } else { self.name.trim() }
    }

    pub fn has_custom_name(&self) -> bool {
        !self.name.trim().is_empty()
    }
}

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

/// List sub-directories of a local directory (skipping hidden dot-folders, matching SSH browsing).
pub fn list_local_dir(path: &std::path::Path) -> Result<Listing, String> {
    let raw = path.to_string_lossy();
    let expanded = expand_tilde(&raw);
    let resolved = if expanded.is_dir() {
        #[cfg(windows)]
        {
            expanded
        }
        #[cfg(not(windows))]
        {
            std::fs::canonicalize(&expanded).unwrap_or(expanded)
        }
    } else {
        return Err(format!("Cannot open {}", expanded.display()));
    };
    let rd = std::fs::read_dir(&resolved).map_err(|e| format!("Cannot open {}: {e}", resolved.display()))?;
    let is_repo = resolved.join(".git").exists();
    let mut dirs = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let child_is_repo = p.join(".git").exists();
        dirs.push(DirEntry { name, is_repo: child_is_repo });
    }
    dirs.sort_by_key(|d| d.name.to_lowercase());
    Ok(Listing { path: resolved.to_string_lossy().into_owned(), is_repo, dirs })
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

fn recent_repos_file() -> Option<PathBuf> {
    config_dir().map(|d| d.join("recent_repos"))
}

fn parse_recent_repos(text: &str) -> Vec<Loc> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let loc = Loc::parse(line);
        if !out.contains(&loc) {
            out.push(loc);
        }
    }
    out
}

fn upsert_recent_repo(all: &mut Vec<Loc>, loc: &Loc) {
    all.retain(|l| l != loc);
    all.insert(0, loc.clone());
    all.truncate(20);
}

fn load_recent_repos_from_disk() -> Vec<Loc> {
    let Some(f) = recent_repos_file() else { return Vec::new() };
    let mut list = match std::fs::read_to_string(&f) {
        Ok(text) => parse_recent_repos(&text),
        Err(_) => recent(),
    };
    list.retain(|l| l.is_remote() || l.path.exists());
    list
}

fn write_recent_repos(all: &[Loc]) {
    if let Some(f) = recent_repos_file() {
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, all.iter().map(|l| l.display() + "\n").collect::<String>());
    }
    *RECENT_REPOS_CACHE.lock().unwrap() = Some(all.to_vec());
}

/// Recently opened repositories (local and remote), most recent first. Refreshes cache from disk.
pub fn recent_repos() -> Vec<Loc> {
    let list = load_recent_repos_from_disk();
    *RECENT_REPOS_CACHE.lock().unwrap() = Some(list.clone());
    list
}

/// Cached recent repositories for fast rendering without disk I/O per frame.
pub fn cached_recent_repos() -> Vec<Loc> {
    let mut guard = RECENT_REPOS_CACHE.lock().unwrap();
    if guard.is_none() {
        *guard = Some(load_recent_repos_from_disk());
    }
    guard.clone().unwrap_or_default()
}

/// Record a repository (local or remote) as recently opened.
pub fn push_recent_repo(loc: &Loc) {
    if loc.path.as_os_str().is_empty() {
        return;
    }
    let mut all = load_recent_repos_from_disk();
    upsert_recent_repo(&mut all, loc);
    write_recent_repos(&all);
    if loc.is_remote() {
        push_recent(loc);
    }
}

/// Remove a repository from the recent list.
pub fn remove_recent_repo(loc: &Loc) {
    let mut all = load_recent_repos_from_disk();
    all.retain(|l| l != loc);
    write_recent_repos(&all);
    if loc.is_remote() {
        if let Some(f) = recent_file() {
            let mut rem = recent();
            rem.retain(|l| l != loc);
            let _ = std::fs::write(f, rem.iter().map(|l| l.display() + "\n").collect::<String>());
        }
    }
}

/// Format a local path with leading `~` when inside the home directory.
pub fn compact_local_path(p: &std::path::Path) -> String {
    if let Some(h) = home() {
        if let Ok(rel) = p.strip_prefix(&h) {
            if rel.as_os_str().is_empty() {
                return "~".into();
            }
            return format!("~/{}", rel.display());
        }
    }
    p.display().to_string()
}

/// Last local folder browsed or opened from (if it still exists), else home directory.
pub fn local_browse_dir() -> PathBuf {
    let saved = config_dir()
        .and_then(|d| std::fs::read_to_string(d.join("local_dir")).ok())
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| p.is_dir());
    saved.or_else(home).unwrap_or_else(|| PathBuf::from("/"))
}

pub fn save_local_browse_dir(dir: &std::path::Path) {
    if !dir.is_dir() {
        return;
    }
    if let Some(d) = config_dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("local_dir"), dir.to_string_lossy().as_bytes());
    }
}

fn ssh_hosts_file() -> Option<PathBuf> {
    config_dir().map(|d| d.join("ssh_hosts.json"))
}

/// Parent directory of a POSIX remote path (used to remember where repos live on an SSH host).
pub fn remote_parent_dir(path: &str) -> String {
    let t = path.trim_end_matches('/');
    match t.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => t[..i].to_string(),
    }
}

fn parse_saved_hosts(text: &str) -> Vec<SavedHost> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim()) else {
        return Vec::new();
    };
    let Some(arr) = v["hosts"].as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(target) = item["target"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if out.iter().any(|h: &SavedHost| h.target == target) {
            continue;
        }
        let name = item["name"].as_str().unwrap_or("").trim().to_string();
        let last_dir = item["last_dir"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        out.push(SavedHost { target: target.to_string(), name, last_dir });
    }
    out
}

fn serialize_saved_hosts(hosts: &[SavedHost]) -> String {
    let items: Vec<serde_json::Value> = hosts
        .iter()
        .map(|h| {
            let mut obj = serde_json::json!({
                "target": h.target,
                "name": h.name,
            });
            if let Some(dir) = h.last_dir.as_deref().filter(|s| !s.is_empty()) {
                obj["last_dir"] = serde_json::Value::String(dir.to_string());
            }
            obj
        })
        .collect();
    serde_json::json!({ "hosts": items }).to_string() + "\n"
}

fn seed_hosts_from_recents(recents: &[Loc]) -> Vec<SavedHost> {
    let mut out = Vec::new();
    for loc in recents {
        let Some(host) = loc.host.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if out.iter().any(|h: &SavedHost| h.target == host) {
            continue;
        }
        let path_str = loc.path.to_string_lossy();
        let last_dir = (!path_str.is_empty()).then(|| remote_parent_dir(&path_str));
        out.push(SavedHost { target: host.to_string(), name: String::new(), last_dir });
    }
    out
}

fn upsert_saved_host(hosts: &mut Vec<SavedHost>, target: &str, last_dir: Option<&str>) {
    let target = target.trim();
    if target.is_empty() {
        return;
    }
    let clean_dir = last_dir.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let mut entry = match hosts.iter().position(|h| h.target == target) {
        Some(i) => hosts.remove(i),
        None => SavedHost { target: target.to_string(), name: String::new(), last_dir: None },
    };
    if let Some(dir) = clean_dir {
        entry.last_dir = Some(dir);
    }
    hosts.insert(0, entry);
    hosts.truncate(50);
}

fn rename_saved_host(hosts: &mut Vec<SavedHost>, target: &str, new_name: &str) {
    let target = target.trim();
    if target.is_empty() {
        return;
    }
    let name = new_name.trim().to_string();
    if let Some(entry) = hosts.iter_mut().find(|h| h.target == target) {
        entry.name = name;
    } else if !name.is_empty() {
        hosts.insert(0, SavedHost { target: target.to_string(), name, last_dir: None });
        hosts.truncate(50);
    }
}

fn remove_saved_host_entry(hosts: &mut Vec<SavedHost>, target: &str) {
    hosts.retain(|h| h.target != target);
}

fn load_saved_hosts_from_disk() -> Vec<SavedHost> {
    let Some(f) = ssh_hosts_file() else {
        return Vec::new();
    };
    match std::fs::read_to_string(&f) {
        Ok(text) => parse_saved_hosts(&text),
        Err(_) => seed_hosts_from_recents(&recent()),
    }
}

fn write_saved_hosts(hosts: &[SavedHost]) {
    if let Some(f) = ssh_hosts_file() {
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, serialize_saved_hosts(hosts));
    }
    *SAVED_HOSTS_CACHE.lock().unwrap() = Some(hosts.to_vec());
}

/// Remembered SSH hosts in most-recently-used order (refreshes cache from disk).
pub fn saved_hosts() -> Vec<SavedHost> {
    let hosts = load_saved_hosts_from_disk();
    *SAVED_HOSTS_CACHE.lock().unwrap() = Some(hosts.clone());
    hosts
}

fn with_cached_hosts<R>(f: impl FnOnce(&[SavedHost]) -> R) -> R {
    let mut guard = SAVED_HOSTS_CACHE.lock().unwrap();
    if guard.is_none() {
        *guard = Some(load_saved_hosts_from_disk());
    }
    f(guard.as_deref().unwrap_or(&[]))
}

/// Friendly display name for `target` if the user named it, otherwise `target` itself.
pub fn host_display_name(target: &str) -> String {
    with_cached_hosts(|hosts| {
        hosts
            .iter()
            .find(|h| h.target == target && h.has_custom_name())
            .map(|h| h.label().to_string())
            .unwrap_or_else(|| target.to_string())
    })
}

/// `"Name (target)"` when named, otherwise `"target"`.
pub fn host_label_with_target(target: &str) -> String {
    let display = host_display_name(target);
    if display == target { display } else { format!("{display} ({target})") }
}

/// Last browsed / opened directory on `target`, if remembered.
pub fn host_last_dir(target: &str) -> Option<String> {
    with_cached_hosts(|hosts| hosts.iter().find(|h| h.target == target).and_then(|h| h.last_dir.clone()))
}

/// Record `target` as a saved SSH host (moving it to the top and optionally updating its last folder).
pub fn remember_host(target: &str, last_dir: Option<&str>) {
    let mut hosts = load_saved_hosts_from_disk();
    upsert_saved_host(&mut hosts, target, last_dir);
    write_saved_hosts(&hosts);
}

/// Set (or clear when empty) the friendly display name for `target`.
pub fn rename_host(target: &str, new_name: &str) {
    let mut hosts = load_saved_hosts_from_disk();
    rename_saved_host(&mut hosts, target, new_name);
    write_saved_hosts(&hosts);
}

/// Forget `target` from saved SSH hosts.
pub fn remove_saved_host(target: &str) {
    let mut hosts = load_saved_hosts_from_disk();
    remove_saved_host_entry(&mut hosts, target);
    write_saved_hosts(&hosts);
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn saved_hosts_round_trip_and_deduplicate() {
        let hosts = vec![
            SavedHost { target: "dev@10.0.0.5".into(), name: "公司開發機".into(), last_dir: Some("/srv/work".into()) },
            SavedHost { target: "prod-box".into(), name: String::new(), last_dir: None },
        ];
        let json = serialize_saved_hosts(&hosts);
        assert_eq!(parse_saved_hosts(&json), hosts);

        // Duplicate targets and blank targets are ignored on parse.
        let messy = r#"{"hosts":[{"target":" ","name":"bad"},{"target":"a@1.2.3.4","name":"A"},{"target":"a@1.2.3.4","name":"Dup"}]}"#;
        assert_eq!(
            parse_saved_hosts(messy),
            vec![SavedHost { target: "a@1.2.3.4".into(), name: "A".into(), last_dir: None }]
        );
    }

    #[test]
    fn upsert_preserves_name_updates_last_dir_and_moves_to_front() {
        let mut hosts = Vec::new();
        upsert_saved_host(&mut hosts, "ubuntu@192.168.1.10", Some("/home/ubuntu/src"));
        upsert_saved_host(&mut hosts, "root@10.0.0.2", None);
        rename_saved_host(&mut hosts, "ubuntu@192.168.1.10", "Dev Server");
        assert_eq!(hosts[0].target, "root@10.0.0.2");
        assert_eq!(hosts[1].label(), "Dev Server");

        // Reconnecting without a new last_dir keeps both the custom name and last_dir, and moves to front.
        upsert_saved_host(&mut hosts, "ubuntu@192.168.1.10", None);
        assert_eq!(hosts[0].target, "ubuntu@192.168.1.10");
        assert_eq!(hosts[0].name, "Dev Server");
        assert_eq!(hosts[0].last_dir.as_deref(), Some("/home/ubuntu/src"));

        // Opening a repo in a new directory updates last_dir.
        upsert_saved_host(&mut hosts, "ubuntu@192.168.1.10", Some("/srv/repos"));
        assert_eq!(hosts[0].last_dir.as_deref(), Some("/srv/repos"));

        // Clearing the name falls back to target as label.
        rename_saved_host(&mut hosts, "ubuntu@192.168.1.10", "   ");
        assert!(!hosts[0].has_custom_name());
        assert_eq!(hosts[0].label(), "ubuntu@192.168.1.10");

        // Renaming an ssh-config host that wasn't saved yet creates an entry.
        rename_saved_host(&mut hosts, "staging-alias", "Staging");
        assert_eq!(hosts[0].target, "staging-alias");
        assert_eq!(hosts[0].label(), "Staging");

        remove_saved_host_entry(&mut hosts, "root@10.0.0.2");
        assert!(!hosts.iter().any(|h| h.target == "root@10.0.0.2"));
    }

    #[test]
    fn seed_hosts_from_recents_extracts_unique_hosts_and_parent_dirs() {
        let recents = vec![
            Loc::parse("dev@192.168.1.10:/home/dev/projects/api"),
            Loc::parse("dev@192.168.1.10:/home/dev/other/web"),
            Loc::parse("nas:/volume1/git/docs"),
            Loc::local("/tmp/local-repo"),
        ];
        let seeded = seed_hosts_from_recents(&recents);
        assert_eq!(
            seeded,
            vec![
                SavedHost { target: "dev@192.168.1.10".into(), name: String::new(), last_dir: Some("/home/dev/projects".into()) },
                SavedHost { target: "nas".into(), name: String::new(), last_dir: Some("/volume1/git".into()) },
            ]
        );
        assert_eq!(remote_parent_dir("/a/b/c/"), "/a/b");
        assert_eq!(remote_parent_dir("/repo"), "/");
    }

    #[test]
    fn recent_repos_parses_mixed_local_and_remote_and_moves_to_front() {
        let raw = "\n/tmp/alpha\ndev@10.0.0.5:/srv/api\n/tmp/alpha\n";
        let mut list = parse_recent_repos(raw);
        assert_eq!(
            list,
            vec![Loc::local("/tmp/alpha"), Loc::parse("dev@10.0.0.5:/srv/api")]
        );
        upsert_recent_repo(&mut list, &Loc::parse("dev@10.0.0.5:/srv/api"));
        assert_eq!(list[0], Loc::parse("dev@10.0.0.5:/srv/api"));
        assert_eq!(list.len(), 2);

        upsert_recent_repo(&mut list, &Loc::local("/tmp/beta"));
        assert_eq!(list[0], Loc::local("/tmp/beta"));
        assert_eq!(list.len(), 3);
    }

    #[test]
    fn list_local_dir_detects_repos_skips_hidden_and_sorts() {
        let base = std::env::temp_dir().join(format!("braid-local-list-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("Zeta/.git")).unwrap();
        std::fs::create_dir_all(base.join("alpha")).unwrap();
        std::fs::create_dir_all(base.join(".hidden/.git")).unwrap();
        std::fs::write(base.join("file.txt"), "hi").unwrap();

        let listing = list_local_dir(&base).unwrap();
        assert!(!listing.is_repo);
        assert_eq!(listing.dirs.len(), 2);
        assert_eq!(listing.dirs[0].name, "alpha");
        assert!(!listing.dirs[0].is_repo);
        assert_eq!(listing.dirs[1].name, "Zeta");
        assert!(listing.dirs[1].is_repo);

        let repo_listing = list_local_dir(&base.join("Zeta")).unwrap();
        assert!(repo_listing.is_repo);
        let _ = std::fs::remove_dir_all(&base);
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
