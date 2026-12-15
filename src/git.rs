//! Thin wrapper around the `git` CLI: loading repository snapshots and running operations.
//! Using the real `git` binary keeps behaviour identical to what users see in a terminal.

use anyhow::{Result, anyhow, bail};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const WIP: &str = "WIP";
pub const LOG_LIMIT: usize = 5000;

/// Commit graph ordering passed to `git log`.
/// Both modes preserve topological validity (children before parents); `Date` breaks ties by
/// commit timestamp so parallel branches (`dev`, `stg`, `uat`) interleave chronologically,
/// whereas `Topo` keeps each branch's commits grouped together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphOrder {
    #[default]
    Date,
    Topo,
}

impl GraphOrder {
    pub fn id(self) -> &'static str {
        match self {
            GraphOrder::Date => "date",
            GraphOrder::Topo => "topo",
        }
    }

    pub fn from_id(s: &str) -> Self {
        match s.trim() {
            "topo" => GraphOrder::Topo,
            _ => GraphOrder::Date,
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            GraphOrder::Date => GraphOrder::Topo,
            GraphOrder::Topo => GraphOrder::Date,
        }
    }

    pub fn load() -> Self {
        crate::remote::config_dir()
            .map(|d| d.join("graph_order"))
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|s| Self::from_id(&s))
            .unwrap_or_default()
    }

    pub fn save(self) {
        if let Some(d) = crate::remote::config_dir() {
            let _ = std::fs::create_dir_all(&d);
            let _ = std::fs::write(d.join("graph_order"), format!("{}\n", self.id()));
        }
    }
}

// ───────────────────────────── process helpers ─────────────────────────────

struct Raw {
    code: i32,
    stdout: Vec<u8>,
    stderr: String,
}

/// Where a repository lives: a local directory, or a directory on an SSH host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loc {
    pub host: Option<String>,
    pub path: PathBuf,
}

impl Loc {
    pub fn local(p: impl Into<PathBuf>) -> Self {
        Self { host: None, path: p.into() }
    }

    pub fn is_remote(&self) -> bool {
        self.host.is_some()
    }

    /// Accepts `/local/path`, `user@host:/path`, `host:~/path` or `ssh://user@host/path`.
    pub fn parse(s: &str) -> Self {
        let s = s.trim();
        if let Some(rest) = s.strip_prefix("ssh://") {
            if let Some((host, path)) = rest.split_once('/') {
                return Self { host: Some(host.to_string()), path: PathBuf::from(format!("/{path}")) };
            }
        }
        if let Some((host, path)) = s.split_once(':') {
            // "C:" style or paths containing '/' before ':' are local.
            if host.len() > 1 && !host.contains('/') && !path.is_empty() && !host.starts_with('-') {
                return Self { host: Some(host.to_string()), path: PathBuf::from(path) };
            }
        }
        Self::local(s)
    }

    pub fn display(&self) -> String {
        match &self.host {
            Some(h) => format!("{h}:{}", self.path.display()),
            None => self.path.display().to_string(),
        }
    }

    pub fn name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.display())
    }

    fn with_path(&self, path: PathBuf) -> Self {
        Self { host: self.host.clone(), path }
    }
}

pub(crate) fn shq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Quote a remote path while keeping a leading `~` expandable by the remote shell.
pub(crate) fn shq_path(p: &str) -> String {
    if p == "~" {
        "~".into()
    } else if let Some(rest) = p.strip_prefix("~/") {
        format!("~/{}", shq(rest))
    } else {
        shq(p)
    }
}

/// Avoid flashing a console window for every git/ssh call on Windows.
fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

pub(crate) fn ssh_cmd(host: &str, script: &str) -> Command {
    let bin = std::env::var("BRAID_SSH").unwrap_or_else(|_| "ssh".into());
    let mut cmd = Command::new(bin);
    cmd.args(["-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=15", "-o", "StrictHostKeyChecking=accept-new"]);
    match crate::remote::password(host) {
        None => {
            cmd.args(["-o", "BatchMode=yes"]);
        }
        Some(pw) => {
            // Feed the password through ssh's askpass hook: ssh runs this same executable, which
            // prints the password (see remote::run_as_askpass).
            if let Ok(exe) = std::env::current_exe() {
                cmd.env("SSH_ASKPASS", exe)
                    .env("SSH_ASKPASS_REQUIRE", "force")
                    .env("DISPLAY", std::env::var("DISPLAY").unwrap_or_else(|_| "braid:0".into()))
                    .env("BRAID_ASKPASS_MODE", "1")
                    .env("BRAID_ASKPASS_PASSWORD", pw);
            }
            cmd.args(["-o", "NumberOfPasswordPrompts=1", "-o", "PreferredAuthentications=keyboard-interactive,password"]);
        }
    }
    // Connection sharing needs unix domain sockets, which Windows OpenSSH lacks.
    #[cfg(unix)]
    cmd.args([
        "-o", "ControlMaster=auto",
        "-o", "ControlPath=/tmp/braid-ssh-%C",
        "-o", "ControlPersist=300",
    ]);
    cmd.args(["-T", "--"]).arg(host).arg(script);
    cmd
}

pub(crate) fn ssh_output(host: &str, script: &str) -> Result<std::process::Output> {
    quiet(ssh_cmd(host, script).stdin(Stdio::null()))
        .output()
        .map_err(|e| anyhow!("failed to run ssh (is OpenSSH installed?): {e}"))
}

fn ssh_with_input(host: &str, script: &str, input: &[u8]) -> Result<std::process::Output> {
    use std::io::Write;
    let mut child = quiet(
        ssh_cmd(host, script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )
    .spawn()
    .map_err(|e| anyhow!("failed to run ssh (is OpenSSH installed?): {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input)?;
    }
    Ok(child.wait_with_output()?)
}

/// Read a worktree file (path relative to the repository root), locally or over SSH.
pub fn read_file(repo: &Loc, rel: &str) -> Result<Vec<u8>> {
    match &repo.host {
        None => std::fs::read(repo.path.join(rel)).map_err(|e| anyhow!("{rel}: {e}")),
        Some(host) => {
            let script = format!("cd {} && cat -- {}", shq_path(&repo.path.to_string_lossy()), shq(rel));
            let out = ssh_output(host, &script)?;
            if !out.status.success() {
                bail!("{rel}: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
            Ok(out.stdout)
        }
    }
}

pub fn write_file(repo: &Loc, rel: &str, bytes: &[u8]) -> Result<()> {
    match &repo.host {
        None => std::fs::write(repo.path.join(rel), bytes).map_err(|e| anyhow!("{rel}: {e}")),
        Some(host) => {
            let script = format!("cd {} && cat > {}", shq_path(&repo.path.to_string_lossy()), shq(rel));
            let out = ssh_with_input(host, &script, bytes)?;
            if !out.status.success() {
                bail!("{rel}: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
            Ok(())
        }
    }
}

/// Credentials for fetch/pull/push in a repository that was cloned with a linked account.
fn network_auth(path: &Path, args: &[&str]) -> Vec<(String, String)> {
    if !matches!(args.first(), Some(&("fetch" | "pull" | "push" | "ls-remote"))) {
        return Vec::new();
    }
    crate::accounts::account_for_repo(path).and_then(|a| crate::accounts::git_auth_env(&a).ok()).unwrap_or_default()
}

fn run_raw(repo: &Loc, args: &[&str]) -> Result<Raw> {
    let out = match &repo.host {
        None => quiet(Command::new("git").arg("-C")
            .arg(&repo.path)
            .envs(network_auth(&repo.path, args))
            .args(["-c", "core.quotepath=off", "-c", "color.ui=never"])
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .env("GIT_MERGE_AUTOEDIT", "no")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null()))
            .output()
            .map_err(|e| anyhow!("failed to run git (is it installed and on PATH?): {e}"))?,
        Some(host) => {
            let quoted: Vec<String> = args.iter().map(|a| shq(a)).collect();
            let script = format!(
                "GIT_TERMINAL_PROMPT=0 GIT_EDITOR=true GIT_MERGE_AUTOEDIT=no GIT_OPTIONAL_LOCKS=0 \
                 git -C {} -c core.quotepath=off -c color.ui=never {}",
                shq_path(&repo.path.to_string_lossy()),
                quoted.join(" ")
            );
            ssh_output(host, &script)?
        }
    };
    Ok(Raw {
        code: out.status.code().unwrap_or(-1),
        stdout: out.stdout,
        stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
    })
}

fn path_exists(repo: &Loc, rel_or_abs: &str) -> bool {
    match &repo.host {
        None => {
            let p = PathBuf::from(rel_or_abs);
            let p = if p.is_absolute() { p } else { repo.path.join(p) };
            p.exists()
        }
        Some(host) => {
            let script = format!(
                "cd {} && test -e {}",
                shq_path(&repo.path.to_string_lossy()),
                shq(rel_or_abs)
            );
            ssh_output(host, &script).map(|o| o.status.success()).unwrap_or(false)
        }
    }
}

/// Run git and return stdout; non-zero exit becomes an error carrying git's message.
pub fn run(repo: &Loc, args: &[&str]) -> Result<String> {
    let raw = run_raw(repo, args)?;
    if raw.code != 0 {
        let stdout = String::from_utf8_lossy(&raw.stdout).trim().to_string();
        let msg = if raw.stderr.is_empty() { stdout } else { raw.stderr };
        bail!("{}", if msg.is_empty() { format!("git {} failed", args.join(" ")) } else { msg });
    }
    Ok(String::from_utf8_lossy(&raw.stdout).into_owned())
}

/// Like [`run`] but without `GIT_OPTIONAL_LOCKS=0` semantics concerns; for mutating commands.
fn run_mut(repo: &Loc, args: &[&str]) -> Result<String> {
    // Mutating commands may legitimately take locks; reuse run() (env only affects status refresh).
    run(repo, args)
}

pub fn find_root(loc: &Loc) -> Result<Loc> {
    let out = run(loc, &["rev-parse", "--show-toplevel"]).map_err(|e| {
        if loc.is_remote() {
            anyhow!("{}: {e}", loc.display())
        } else {
            anyhow!("{} is not inside a git repository", loc.display())
        }
    })?;
    Ok(loc.with_path(PathBuf::from(out.trim())))
}

// ───────────────────────────── data model ─────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    Local,
    Remote,
    Tag,
    Detached,
}

#[derive(Clone, Debug)]
pub struct RefLabel {
    pub name: String,
    pub kind: RefKind,
    pub is_head: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub time: i64,
    pub date: String,
    pub subject: String,
    pub refs: Vec<RefLabel>,
}

impl Commit {
    pub fn short(&self) -> &str {
        &self.hash[..self.hash.len().min(7)]
    }
    pub fn is_wip(&self) -> bool {
        self.hash == WIP
    }
}

#[derive(Clone, Debug)]
pub struct Branch {
    pub name: String,
    pub hash: String,
    pub is_head: bool,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub gone: bool,
}

#[derive(Clone, Debug)]
pub struct Tag {
    pub name: String,
    pub hash: String,
}

#[derive(Clone, Debug)]
pub struct Stash {
    pub name: String, // stash@{0}
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct FileStatus {
    pub path: String,
    pub orig: Option<String>,
    pub x: char,
    pub y: char,
}

impl FileStatus {
    pub fn untracked(&self) -> bool {
        self.x == '?' && self.y == '?'
    }
    pub fn conflicted(&self) -> bool {
        matches!(
            (self.x, self.y),
            ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D')
        )
    }
    pub fn staged(&self) -> bool {
        !self.untracked() && !self.conflicted() && self.x != ' '
    }
    pub fn unstaged(&self) -> bool {
        self.untracked() || self.conflicted() || self.y != ' '
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoState {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl RepoState {
    pub fn label(self) -> &'static str {
        match self {
            RepoState::Merge => "Merge",
            RepoState::Rebase => "Rebase",
            RepoState::CherryPick => "Cherry-pick",
            RepoState::Revert => "Revert",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub root: Loc,
    pub head_branch: Option<String>,
    pub head_hash: Option<String>,
    pub commits: Vec<Commit>, // includes synthetic WIP row first when dirty
    pub local: Vec<Branch>,
    pub remote: Vec<Branch>,
    pub tags: Vec<Tag>,
    pub stashes: Vec<Stash>,
    pub status: Vec<FileStatus>,
    pub remotes: Vec<String>,
    pub state: Option<RepoState>,
    pub index: HashMap<String, usize>,
    pub truncated: bool,
}

impl Snapshot {
    pub fn current_branch(&self) -> Option<&Branch> {
        self.local.iter().find(|b| b.is_head)
    }
    pub fn commit(&self, hash: &str) -> Option<&Commit> {
        self.index.get(hash).map(|&i| &self.commits[i])
    }
    pub fn rebuild_index(&mut self) {
        self.index = self.commits.iter().enumerate().map(|(i, c)| (c.hash.clone(), i)).collect();
    }
}

// ───────────────────────────── snapshot loading ─────────────────────────────

struct RefRow {
    kind: RefKind,
    name: String,
    hash: String,
    is_head: bool,
    upstream: Option<String>,
    ahead: u32,
    behind: u32,
    gone: bool,
}

fn parse_track(s: &str) -> (u32, u32, bool) {
    let (mut ahead, mut behind, mut gone) = (0, 0, false);
    for part in s.split(',') {
        let part = part.trim();
        if part == "gone" {
            gone = true;
        } else if let Some(n) = part.strip_prefix("ahead ") {
            ahead = n.trim().parse().unwrap_or(0);
        } else if let Some(n) = part.strip_prefix("behind ") {
            behind = n.trim().parse().unwrap_or(0);
        }
    }
    (ahead, behind, gone)
}

fn load_refs(repo: &Loc) -> Result<Vec<RefRow>> {
    let fmt = "%(refname)%1f%(objectname)%1f%(*objectname)%1f%(HEAD)%1f%(upstream:short)%1f%(upstream:track,nobracket)";
    let out = run(
        repo,
        &["for-each-ref", &format!("--format={fmt}"), "refs/heads", "refs/remotes", "refs/tags"],
    )?;
    let mut rows = Vec::new();
    for line in out.lines() {
        let f: Vec<&str> = line.split('\u{1f}').collect();
        if f.len() < 6 {
            continue;
        }
        let full = f[0];
        let (kind, name) = if let Some(n) = full.strip_prefix("refs/heads/") {
            (RefKind::Local, n)
        } else if let Some(n) = full.strip_prefix("refs/remotes/") {
            if n.ends_with("/HEAD") {
                continue;
            }
            (RefKind::Remote, n)
        } else if let Some(n) = full.strip_prefix("refs/tags/") {
            (RefKind::Tag, n)
        } else {
            continue;
        };
        // For annotated tags `*objectname` is the commit the tag points at.
        let hash = if f[2].is_empty() { f[1] } else { f[2] };
        let (ahead, behind, gone) = parse_track(f[5]);
        rows.push(RefRow {
            kind,
            name: name.to_string(),
            hash: hash.to_string(),
            is_head: f[3] == "*",
            upstream: (!f[4].is_empty()).then(|| f[4].to_string()),
            ahead,
            behind,
            gone,
        });
    }
    Ok(rows)
}

fn parse_log(out: &str) -> Vec<Commit> {
    out.split('\u{1e}')
        .filter_map(|rec| {
            let rec = rec.trim_start_matches('\n');
            if rec.is_empty() {
                return None;
            }
            let f: Vec<&str> = rec.split('\u{1f}').collect();
            if f.len() < 6 {
                return None;
            }
            Some(Commit {
                hash: f[0].to_string(),
                parents: f[1].split_whitespace().map(str::to_string).collect(),
                author: f[2].to_string(),
                time: f[3].parse().unwrap_or(0),
                date: f[4].to_string(),
                subject: f[5].to_string(),
                refs: Vec::new(),
            })
        })
        .collect()
}

fn load_log(repo: &Loc, limit: usize) -> Result<Vec<Commit>> {
    // Always fetch in `--date-order` so the `limit` window includes the newest commits of every
    // branch; Date/Topo reordering happens instantaneously in memory in `graph::order_commits`.
    // `%ct` is the committer timestamp that `git log --date-order` sorts by.
    let fmt = "--format=%H%x1f%P%x1f%an%x1f%ct%x1f%ad%x1f%s%x1e";
    let n = format!("-n{limit}");
    let args = [
        "log",
        "--date-order",
        "--date=format-local:%Y-%m-%d %H:%M",
        fmt,
        &n,
        "--branches",
        "--remotes",
        "--tags",
        "HEAD",
    ];
    match run(repo, &args) {
        Ok(out) => Ok(parse_log(&out)),
        Err(e) => {
            // Fresh repository without commits (or HEAD unborn): try refs only.
            let msg = e.to_string();
            if msg.contains("unknown revision") || msg.contains("does not have any commits") {
                let args = [
                    "log", "--date-order", "--date=format-local:%Y-%m-%d %H:%M", fmt, &n,
                    "--branches", "--remotes", "--tags",
                ];
                Ok(run(repo, &args).map(|o| parse_log(&o)).unwrap_or_default())
            } else {
                Err(e)
            }
        }
    }
}

pub fn parse_status(raw: &[u8]) -> Vec<FileStatus> {
    let text = String::from_utf8_lossy(raw);
    let mut parts = text.split('\0');
    let mut out = Vec::new();
    while let Some(entry) = parts.next() {
        if entry.len() < 4 {
            continue;
        }
        let mut chars = entry.chars();
        let x = chars.next().unwrap();
        let y = chars.next().unwrap();
        let path = entry[3..].to_string();
        let orig = if x == 'R' || x == 'C' || y == 'R' || y == 'C' {
            parts.next().map(str::to_string)
        } else {
            None
        };
        out.push(FileStatus { path, orig, x, y });
    }
    out
}

pub fn load_status(repo: &Loc) -> Result<Vec<FileStatus>> {
    let raw = run_raw(repo, &["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
    if raw.code != 0 {
        bail!("{}", raw.stderr);
    }
    Ok(parse_status(&raw.stdout))
}

fn detect_state(repo: &Loc) -> Option<RepoState> {
    let exists = |name: &str| -> bool {
        run(repo, &["rev-parse", "--git-path", name])
            .ok()
            .map(|p| path_exists(repo, p.trim()))
            .unwrap_or(false)
    };
    if exists("rebase-merge") || exists("rebase-apply") {
        Some(RepoState::Rebase)
    } else if exists("MERGE_HEAD") {
        Some(RepoState::Merge)
    } else if exists("CHERRY_PICK_HEAD") {
        Some(RepoState::CherryPick)
    } else if exists("REVERT_HEAD") {
        Some(RepoState::Revert)
    } else {
        None
    }
}

pub fn load_snapshot(loc: &Loc) -> Result<Snapshot> {
    let root = find_root(loc)?;
    let repo = &root;

    let refs = load_refs(repo)?;
    let head_hash = run(repo, &["rev-parse", "--verify", "-q", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let head_branch = run(repo, &["symbolic-ref", "--short", "-q", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut commits = load_log(repo, LOG_LIMIT)?;
    let truncated = commits.len() >= LOG_LIMIT;

    let mut local = Vec::new();
    let mut remote = Vec::new();
    let mut tags = Vec::new();
    let mut labels: HashMap<String, Vec<RefLabel>> = HashMap::new();
    for r in &refs {
        match r.kind {
            RefKind::Local | RefKind::Remote => {
                let b = Branch {
                    name: r.name.clone(),
                    hash: r.hash.clone(),
                    is_head: r.is_head,
                    upstream: r.upstream.clone(),
                    ahead: r.ahead,
                    behind: r.behind,
                    gone: r.gone,
                };
                if r.kind == RefKind::Local { local.push(b) } else { remote.push(b) }
            }
            RefKind::Tag => tags.push(Tag { name: r.name.clone(), hash: r.hash.clone() }),
            RefKind::Detached => {}
        }
        labels.entry(r.hash.clone()).or_default().push(RefLabel {
            name: r.name.clone(),
            kind: r.kind,
            is_head: r.is_head,
        });
    }
    if head_branch.is_none() {
        if let Some(h) = &head_hash {
            labels.entry(h.clone()).or_default().push(RefLabel {
                name: "HEAD".into(),
                kind: RefKind::Detached,
                is_head: true,
            });
        }
    }
    let rank = |l: &RefLabel| match (l.is_head, l.kind) {
        (true, _) => 0,
        (_, RefKind::Local) => 1,
        (_, RefKind::Remote) => 2,
        (_, RefKind::Tag) => 3,
        _ => 4,
    };
    for c in &mut commits {
        if let Some(mut l) = labels.remove(&c.hash) {
            l.sort_by_key(rank);
            c.refs = l;
        }
    }

    let stashes = run(repo, &["stash", "list", "--format=%gd%x1f%gs"])
        .map(|o| {
            o.lines()
                .filter_map(|l| {
                    let (a, b) = l.split_once('\u{1f}')?;
                    Some(Stash { name: a.to_string(), message: b.to_string() })
                })
                .collect()
        })
        .unwrap_or_default();

    let status = load_status(repo)?;
    let remotes = run(repo, &["remote"])
        .map(|o| o.lines().map(str::to_string).collect())
        .unwrap_or_default();
    let state = detect_state(repo);

    if !status.is_empty() {
        commits.insert(
            0,
            Commit {
                hash: WIP.to_string(),
                parents: head_hash.iter().cloned().collect(),
                author: String::new(),
                time: 0,
                date: String::new(),
                subject: format!(
                    "// WIP — {} changed file{}",
                    status.len(),
                    if status.len() == 1 { "" } else { "s" }
                ),
                refs: Vec::new(),
            },
        );
    }
    let index = commits.iter().enumerate().map(|(i, c)| (c.hash.clone(), i)).collect();

    Ok(Snapshot {
        root,
        head_branch,
        head_hash,
        commits,
        local,
        remote,
        tags,
        stashes,
        status,
        remotes,
        state,
        index,
        truncated,
    })
}

/// Cheap fingerprint used to detect external changes without a full reload.
pub fn fingerprint(repo: &Loc) -> String {
    let mut s = String::new();
    for args in [
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"][..],
        &["for-each-ref", "--format=%(refname) %(objectname)"][..],
        &["rev-parse", "HEAD"][..],
        &["stash", "list", "--format=%H"][..],
    ] {
        if let Ok(o) = run_raw(repo, args) {
            s.push_str(&String::from_utf8_lossy(&o.stdout));
        }
        s.push('\u{1}');
    }
    // include state markers
    s.push_str(&format!("{:?}", detect_state(repo)));
    s
}

// ───────────────────────────── commit detail & diffs ─────────────────────────────

#[derive(Clone, Debug)]
pub struct ChangedFile {
    pub status: char,
    pub path: String,
    pub old_path: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CommitDetail {
    pub hash: String,
    pub body: String,
    pub author: String,
    pub email: String,
    pub files: Vec<ChangedFile>,
}

pub fn parse_name_status(raw: &str) -> Vec<ChangedFile> {
    let mut it = raw.split('\0').filter(|s| !s.is_empty());
    let mut out = Vec::new();
    while let Some(st) = it.next() {
        let c = st.chars().next().unwrap_or('M');
        if c == 'R' || c == 'C' {
            let old = it.next().map(str::to_string);
            let new = it.next().map(str::to_string);
            if let Some(new) = new {
                out.push(ChangedFile { status: c, path: new, old_path: old });
            }
        } else if let Some(p) = it.next() {
            out.push(ChangedFile { status: c, path: p.to_string(), old_path: None });
        }
    }
    out
}

pub fn commit_detail(repo: &Loc, hash: &str) -> Result<CommitDetail> {
    let meta = run(repo, &["show", "-s", "--format=%an%x1f%ae%x1f%B", hash])?;
    let mut f = meta.splitn(3, '\u{1f}');
    let author = f.next().unwrap_or("").to_string();
    let email = f.next().unwrap_or("").to_string();
    let body = f.next().unwrap_or("").trim().to_string();
    let files = run(
        repo,
        &["show", "--format=", "--name-status", "-M", "-z", "--first-parent", hash],
    )?;
    Ok(CommitDetail {
        hash: hash.to_string(),
        body,
        author,
        email,
        files: parse_name_status(&files),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Hunk,
    Add,
    Del,
    Context,
    Meta,
}

#[derive(Clone, Debug)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    pub text: String,
}

pub fn parse_diff(text: &str) -> Vec<DiffLine> {
    let mut out = Vec::new();
    let (mut old, mut new) = (0u32, 0u32);
    let mut in_hunk = false;
    for line in text.lines() {
        if line.starts_with("@@") {
            in_hunk = true;
            // @@ -a,b +c,d @@ ctx
            let mut it = line.split_whitespace();
            it.next();
            let parse = |s: Option<&str>, p: char| -> u32 {
                s.and_then(|s| s.trim_start_matches(p).split(',').next())
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0)
            };
            old = parse(it.next(), '-');
            new = parse(it.next(), '+');
            out.push(DiffLine { kind: LineKind::Hunk, old_no: None, new_no: None, text: line.to_string() });
            continue;
        }
        if !in_hunk {
            if line.starts_with("Binary files") || line.starts_with("GIT binary patch") {
                out.push(DiffLine { kind: LineKind::Meta, old_no: None, new_no: None, text: line.to_string() });
            }
            continue;
        }
        match line.chars().next() {
            Some('+') => {
                out.push(DiffLine { kind: LineKind::Add, old_no: None, new_no: Some(new), text: line[1..].to_string() });
                new += 1;
            }
            Some('-') => {
                out.push(DiffLine { kind: LineKind::Del, old_no: Some(old), new_no: None, text: line[1..].to_string() });
                old += 1;
            }
            Some('\\') => {
                out.push(DiffLine { kind: LineKind::Meta, old_no: None, new_no: None, text: line.to_string() });
            }
            _ => {
                let t = line.strip_prefix(' ').unwrap_or(line);
                out.push(DiffLine { kind: LineKind::Context, old_no: Some(old), new_no: Some(new), text: t.to_string() });
                old += 1;
                new += 1;
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffTarget {
    Commit { hash: String, path: String },
    Unstaged { path: String },
    Staged { path: String },
    Untracked { path: String },
}

impl DiffTarget {
    pub fn path(&self) -> &str {
        match self {
            DiffTarget::Commit { path, .. }
            | DiffTarget::Unstaged { path }
            | DiffTarget::Staged { path }
            | DiffTarget::Untracked { path } => path,
        }
    }
}

const MAX_DIFF_LINES: usize = 20_000;

pub fn load_diff(repo: &Loc, target: &DiffTarget) -> Result<Vec<DiffLine>> {
    let raw = match target {
        DiffTarget::Commit { hash, path } => run_raw(
            repo,
            &["show", "--format=", "--patch", "-M", "--first-parent", "--no-color", hash, "--", path],
        )?,
        DiffTarget::Unstaged { path } => run_raw(repo, &["diff", "--no-color", "--", path])?,
        DiffTarget::Staged { path } => run_raw(repo, &["diff", "--cached", "--no-color", "--", path])?,
        DiffTarget::Untracked { path } => {
            run_raw(repo, &["diff", "--no-index", "--no-color", "--", "/dev/null", path])?
        }
    };
    if raw.code > 1 {
        bail!("{}", raw.stderr);
    }
    let mut lines = parse_diff(&String::from_utf8_lossy(&raw.stdout));
    lines.truncate(MAX_DIFF_LINES);
    Ok(lines)
}

// ───────────────────────────── operations ─────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

#[derive(Clone, Debug)]
pub enum Op {
    Switch(String),
    CheckoutDetached(String),
    CheckoutRemote(String), // "origin/feature"
    CreateBranch { name: String, at: String },
    DeleteBranch { name: String, force: bool },
    DeleteRemoteBranch { remote: String, name: String },
    Merge(String),
    Rebase(String),
    CherryPick { hash: String, merge: bool },
    Revert { hash: String, merge: bool },
    Reset { hash: String, mode: ResetMode },
    CreateTag { name: String, at: String, push_remote: Option<String> },
    DeleteTag(String),
    StashPush(String),
    StashPop(String),
    StashApply(String),
    StashDrop(String),
    Fetch,
    Pull,
    Push { remote: String, branch: String, set_upstream: bool },
    PushTag { remote: String, name: String },
    Stage(Vec<String>),
    Unstage(Vec<String>),
    StageAll,
    UnstageAll,
    Discard { path: String, untracked: bool },
    Commit { summary: String, description: String, amend: bool },
    Abort(RepoState),
    Continue(RepoState),
    /// Resolve a conflicted file by taking one whole side.
    TakeSide { path: String, ours: bool },
    /// Mark a conflicted file as resolved, keeping the worktree version.
    ResolveKeep(String),
    /// Resolve a modify/delete conflict by deleting the file.
    ResolveDelete(String),
    /// Write a merged file and stage it.
    WriteResolved { path: String, content: String },
}

impl Op {
    pub fn label(&self) -> String {
        match self {
            Op::Switch(n) => format!("Checkout {n}"),
            Op::CheckoutDetached(h) => format!("Checkout {}", &h[..h.len().min(7)]),
            Op::CheckoutRemote(n) => format!("Checkout {n}"),
            Op::CreateBranch { name, .. } => format!("Create branch {name}"),
            Op::DeleteBranch { name, .. } => format!("Delete branch {name}"),
            Op::DeleteRemoteBranch { remote, name } => format!("Delete {remote}/{name}"),
            Op::Merge(n) => format!("Merge {n}"),
            Op::Rebase(n) => format!("Rebase onto {n}"),
            Op::CherryPick { hash, .. } => format!("Cherry-pick {}", &hash[..hash.len().min(7)]),
            Op::Revert { hash, .. } => format!("Revert {}", &hash[..hash.len().min(7)]),
            Op::Reset { hash, mode } => {
                format!("Reset ({mode:?}) to {}", &hash[..hash.len().min(7)]).to_lowercase()
            }
            Op::CreateTag { name, push_remote: Some(_), .. } => format!("Create & push tag {name}"),
            Op::CreateTag { name, push_remote: None, .. } => format!("Create tag {name}"),
            Op::DeleteTag(n) => format!("Delete tag {n}"),
            Op::StashPush(_) => "Stash changes".into(),
            Op::StashPop(_) => "Pop stash".into(),
            Op::StashApply(_) => "Apply stash".into(),
            Op::StashDrop(_) => "Drop stash".into(),
            Op::Fetch => "Fetch".into(),
            Op::Pull => "Pull".into(),
            Op::Push { branch, .. } => format!("Push {branch}"),
            Op::PushTag { name, .. } => format!("Push tag {name}"),
            Op::Stage(_) | Op::StageAll => "Stage".into(),
            Op::Unstage(_) | Op::UnstageAll => "Unstage".into(),
            Op::Discard { path, .. } => format!("Discard changes in {path}"),
            Op::Commit { amend: true, .. } => "Amend commit".into(),
            Op::Commit { .. } => "Commit".into(),
            Op::Abort(s) => format!("Abort {}", s.label().to_lowercase()),
            Op::Continue(s) => format!("Continue {}", s.label().to_lowercase()),
            Op::TakeSide { path, ours } => format!("Take {} of {path}", if *ours { "ours" } else { "theirs" }),
            Op::ResolveKeep(p) | Op::WriteResolved { path: p, .. } => format!("Resolve {p}"),
            Op::ResolveDelete(p) => format!("Resolve {p} by deleting"),
        }
    }

    pub fn execute(&self, repo: &Loc) -> Result<String> {
        let g = |args: &[&str]| run_mut(repo, args);
        match self {
            Op::Switch(n) => g(&["switch", n]),
            Op::CheckoutDetached(h) => g(&["checkout", "--detach", h]),
            Op::CheckoutRemote(n) => g(&["switch", "--track", n]),
            Op::CreateBranch { name, at } => g(&["switch", "-c", name, at]),
            Op::DeleteBranch { name, force } => g(&["branch", if *force { "-D" } else { "-d" }, name]),
            Op::DeleteRemoteBranch { remote, name } => g(&["push", remote, "--delete", name]),
            Op::Merge(n) => g(&["merge", "--no-edit", n]),
            Op::Rebase(n) => g(&["rebase", n]),
            Op::CherryPick { hash, merge } => {
                if *merge { g(&["cherry-pick", "-m", "1", hash]) } else { g(&["cherry-pick", hash]) }
            }
            Op::Revert { hash, merge } => {
                if *merge { g(&["revert", "--no-edit", "-m", "1", hash]) } else { g(&["revert", "--no-edit", hash]) }
            }
            Op::Reset { hash, mode } => {
                let m = match mode {
                    ResetMode::Soft => "--soft",
                    ResetMode::Mixed => "--mixed",
                    ResetMode::Hard => "--hard",
                };
                g(&["reset", m, hash])
            }
            Op::CreateTag { name, at, push_remote } => {
                let out = g(&["tag", name, at])?;
                if let Some(remote) = push_remote {
                    let refspec = format!("refs/tags/{name}");
                    g(&["push", remote, &refspec])
                } else {
                    Ok(out)
                }
            }
            Op::DeleteTag(n) => g(&["tag", "-d", n]),
            Op::StashPush(msg) => {
                if msg.trim().is_empty() {
                    g(&["stash", "push", "--include-untracked"])
                } else {
                    g(&["stash", "push", "--include-untracked", "-m", msg])
                }
            }
            Op::StashPop(n) => g(&["stash", "pop", n]),
            Op::StashApply(n) => g(&["stash", "apply", n]),
            Op::StashDrop(n) => g(&["stash", "drop", n]),
            Op::Fetch => g(&["fetch", "--all", "--prune", "--tags"]),
            Op::Pull => g(&["pull", "--no-rebase", "--no-edit"]),
            Op::Push { remote, branch, set_upstream } => {
                if *set_upstream {
                    g(&["push", "-u", remote, branch])
                } else {
                    g(&["push", remote, branch])
                }
            }
            Op::PushTag { remote, name } => {
                let refspec = format!("refs/tags/{name}");
                g(&["push", remote, &refspec])
            }
            Op::Stage(paths) => {
                let mut a = vec!["add", "-A", "--"];
                a.extend(paths.iter().map(String::as_str));
                g(&a)
            }
            Op::Unstage(paths) => unstage(repo, paths),
            Op::StageAll => g(&["add", "-A"]),
            Op::UnstageAll => unstage(repo, &[]),
            Op::Discard { path, untracked } => {
                if *untracked {
                    g(&["clean", "-f", "--", path])
                } else {
                    // Restore both index and worktree so a staged+modified file is fully reverted.
                    g(&["restore", "--source=HEAD", "--staged", "--worktree", "--", path])
                }
            }
            Op::Commit { summary, description, amend } => {
                let mut a = vec!["commit"];
                if *amend {
                    a.push("--amend");
                    if summary.trim().is_empty() {
                        a.push("--no-edit");
                    }
                }
                if !summary.trim().is_empty() {
                    a.extend(["-m", summary.trim()]);
                    if !description.trim().is_empty() {
                        a.extend(["-m", description.trim()]);
                    }
                }
                g(&a)
            }
            Op::Abort(s) => match s {
                RepoState::Merge => g(&["merge", "--abort"]),
                RepoState::Rebase => g(&["rebase", "--abort"]),
                RepoState::CherryPick => g(&["cherry-pick", "--abort"]),
                RepoState::Revert => g(&["revert", "--abort"]),
            },
            Op::TakeSide { path, ours } => {
                g(&["checkout", if *ours { "--ours" } else { "--theirs" }, "--", path])?;
                g(&["add", "--", path])
            }
            Op::ResolveKeep(path) => g(&["add", "--", path]),
            Op::ResolveDelete(path) => g(&["rm", "-q", "--", path]),
            Op::WriteResolved { path, content } => {
                write_file(repo, path, content.as_bytes())?;
                g(&["add", "--", path])
            }
            Op::Continue(s) => match s {
                RepoState::Merge => g(&["commit", "--no-edit"]),
                RepoState::Rebase => g(&["rebase", "--continue"]),
                RepoState::CherryPick => g(&["cherry-pick", "--continue"]),
                RepoState::Revert => g(&["revert", "--continue"]),
            },
        }
    }

    /// Operations that rewrite history or discard work get a confirmation dialog.
    pub fn is_destructive(&self) -> bool {
        matches!(
            self,
            Op::Reset { mode: ResetMode::Hard, .. }
                | Op::Discard { .. }
                | Op::DeleteBranch { .. }
                | Op::DeleteRemoteBranch { .. }
                | Op::StashDrop(_)
                | Op::Abort(_)
        )
    }
}

fn unstage(repo: &Loc, paths: &[String]) -> Result<String> {
    let has_head = run(repo, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok();
    let mut a: Vec<&str> = if has_head {
        vec!["restore", "--staged", "--"]
    } else {
        vec!["rm", "--cached", "-r", "-q", "--"]
    };
    if paths.is_empty() {
        a.push(".");
    } else {
        a.extend(paths.iter().map(String::as_str));
    }
    run_mut(repo, &a)
}

// ───────────────────────────── tests ─────────────────────────────

/// `git --version`, or `None` when git is missing or cannot be run.
pub fn git_version() -> Option<String> {
    let out = quiet(Command::new("git").arg("--version")).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Like `git_version`, but on Windows first picks up a Git installed after Braid was started:
/// a running program keeps the PATH it was launched with, so the new `git.exe` would stay invisible
/// until Braid is restarted.
pub fn locate_git() -> Option<String> {
    if let Some(v) = git_version() {
        return Some(v);
    }
    #[cfg(windows)]
    {
        windows_path::refresh();
        return git_version();
    }
    #[cfg(not(windows))]
    None
}

/// Reading Windows' current PATH (pure helpers are kept out of `cfg(windows)` so they are tested
/// everywhere).
#[cfg_attr(not(windows), allow(dead_code))]
mod windows_path {
    /// The value of the PATH entry in the output of `reg query <key> /v Path`.
    pub fn parse_reg_path(output: &str) -> Option<String> {
        output.lines().find_map(|l| {
            let l = l.trim();
            if !l.to_lowercase().starts_with("path") {
                return None;
            }
            let rest = ["REG_EXPAND_SZ", "REG_SZ"].iter().find_map(|t| l.split_once(t).map(|(_, v)| v.trim()))?;
            (!rest.is_empty()).then(|| rest.to_string())
        })
    }

    /// Replaces `%NAME%` with the variable's value (unknown names are left as they are).
    pub fn expand(s: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
        let mut out = String::new();
        let mut rest = s;
        while let Some(i) = rest.find('%') {
            out.push_str(&rest[..i]);
            let after = &rest[i + 1..];
            match after.find('%') {
                Some(j) if j > 0 => match lookup(&after[..j]) {
                    Some(v) => {
                        out.push_str(&v);
                        rest = &after[j + 1..];
                    }
                    None => {
                        out.push('%');
                        rest = after;
                    }
                },
                _ => {
                    out.push('%');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// `current` followed by every folder of `extra` that it does not already contain.
    pub fn merge(current: &str, extra: &[String]) -> String {
        let norm = |d: &str| d.trim().trim_end_matches('\\').to_lowercase();
        let mut dirs: Vec<String> = current.split(';').filter(|d| !d.trim().is_empty()).map(str::to_string).collect();
        for d in extra.iter().flat_map(|e| e.split(';')) {
            if !d.trim().is_empty() && !dirs.iter().any(|x| norm(x) == norm(d)) {
                dirs.push(d.trim().to_string());
            }
        }
        dirs.join(";")
    }

    #[cfg(windows)]
    pub fn refresh() {
        use std::process::Command;
        let env = |n: &str| std::env::var(n).ok();
        let mut extra: Vec<String> = Vec::new();
        for key in [r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment", r"HKCU\Environment"] {
            let mut cmd = Command::new("reg");
            cmd.args(["query", key, "/v", "Path"]);
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            }
            if let Ok(out) = cmd.output() {
                if let Some(v) = parse_reg_path(&String::from_utf8_lossy(&out.stdout)) {
                    extra.push(expand(&v, &env));
                }
            }
        }
        // Where Git for Windows installs by default (for everyone, and for just the current user).
        for (var, sub) in [
            ("ProgramFiles", r"Git\cmd"),
            ("ProgramW6432", r"Git\cmd"),
            ("ProgramFiles(x86)", r"Git\cmd"),
            ("LOCALAPPDATA", r"Programs\Git\cmd"),
        ] {
            if let Some(base) = env(var) {
                extra.push(format!(r"{base}\{sub}"));
            }
        }
        let merged = merge(&env("PATH").unwrap_or_default(), &extra);
        // SAFETY: on Windows this is SetEnvironmentVariable, which is safe to call while other
        // threads run; it only ever appends folders.
        unsafe { std::env::set_var("PATH", merged) };
    }
}

/// The folder name `git clone` would pick for a URL or path:
/// `https://host/owner/repo.git`, `git@host:owner/repo.git`, `/srv/repo/` all give `repo`.
pub fn repo_name_from_url(url: &str) -> String {
    let t = url.trim().trim_end_matches(['/', '\\']);
    let t = t.strip_suffix(".git").unwrap_or(t);
    t.rsplit(['/', '\\', ':']).next().unwrap_or("").trim().to_string()
}

/// Clones `url` into `dest` (which must not exist yet or be empty). Never prompts: credentials
/// must come from an SSH key / agent or a git credential helper.
///
/// For HTTPS addresses of a linked hosting account, each of `accounts` is tried in turn with its
/// token (passed through the environment, never written to the repository); with none, git's own
/// credential helper decides. Returns the account that worked, if any.
pub fn clone_repo(url: &str, dest: &Path, accounts: &[crate::accounts::Account]) -> Result<Option<crate::accounts::Account>> {
    let tries: Vec<Option<&crate::accounts::Account>> =
        if accounts.is_empty() { vec![None] } else { accounts.iter().map(Some).collect() };
    let mut last = None;
    for a in tries {
        match clone_once(url, dest, a) {
            Ok(()) => return Ok(a.cloned()),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| anyhow!("git clone failed")))
}

fn clone_once(url: &str, dest: &Path, account: Option<&crate::accounts::Account>) -> Result<()> {
    let mut cmd = Command::new("git");
    cmd.args(["clone", "--", url])
        .arg(dest)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::null());
    if let Some(a) = account {
        cmd.envs(crate::accounts::git_auth_env(a)?);
    }
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new");
    }
    let out = quiet(&mut cmd)
        .output()
        .map_err(|e| anyhow!("failed to run git (is it installed and on PATH?): {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let lower = err.to_lowercase();
    let hint = if account.is_some() && (lower.contains("not found") || lower.contains("authentication failed") || lower.contains("403")) {
        "\nCheck that the signed-in account can access this repository."
    } else if lower.contains("could not read username") || lower.contains("authentication failed") || lower.contains("terminal prompts disabled") {
        "\nHTTPS sign-in needs a git credential helper (for example Git Credential Manager or `gh auth setup-git`), or use the SSH address instead."
    } else if lower.contains("permission denied (publickey") || lower.contains("host key verification failed") {
        "\nSSH sign-in uses your keys and ssh-agent: add your key (`ssh-add`) and make sure it is registered with the host."
    } else {
        ""
    };
    bail!("{}{hint}", if err.is_empty() { "git clone failed".to_string() } else { err })
}

#[cfg(test)]
mod windows_path_tests {
    use super::windows_path::*;

    #[test]
    fn registry_output_is_parsed() {
        let out = "\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\X\\Environment\r\n    Path    REG_EXPAND_SZ    C:\\Windows;%SystemRoot%\\system32;C:\\Program Files\\Git\\cmd\r\n";
        assert_eq!(parse_reg_path(out).as_deref(), Some("C:\\Windows;%SystemRoot%\\system32;C:\\Program Files\\Git\\cmd"));
        assert_eq!(parse_reg_path("ERROR: The system was unable to find the specified registry key or value."), None);
        assert_eq!(parse_reg_path("    Path    REG_SZ    "), None);
    }

    #[test]
    fn variables_are_expanded() {
        let look = |n: &str| (n == "SystemRoot").then(|| "C:\\Windows".to_string());
        assert_eq!(expand("%SystemRoot%\\system32;%Nope%\\x", &look), "C:\\Windows\\system32;%Nope%\\x");
        assert_eq!(expand("100%", &look), "100%");
        assert_eq!(expand("a%%b", &look), "a%%b");
    }

    #[test]
    fn merging_adds_only_new_folders() {
        let m = merge("C:\\a;C:\\b\\", &["c:\\B;C:\\c".to_string(), "".to_string()]);
        assert_eq!(m, "C:\\a;C:\\b\\;C:\\c");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sh(dir: &Path, args: &[&str]) {
        let st = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        assert!(st.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&st.stderr));
    }

    fn temp_repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("braid-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        sh(&dir, &["init", "-q", "-b", "main"]);
        sh(&dir, &["config", "user.email", "t@example.com"]);
        sh(&dir, &["config", "user.name", "Tester"]);
        sh(&dir, &["config", "commit.gpgsign", "false"]);
        // Tests compare file contents byte for byte: keep Windows Git from rewriting line endings.
        sh(&dir, &["config", "core.autocrlf", "false"]);
        dir
    }

    #[test]
    fn parses_diff_with_line_numbers() {
        let d = "diff --git a/x b/x\nindex 1..2\n--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@ fn\n a\n-b\n+B\n c\n\\ No newline at end of file\n";
        let l = parse_diff(d);
        assert_eq!(l[0].kind, LineKind::Hunk);
        assert_eq!((l[1].old_no, l[1].new_no), (Some(1), Some(1)));
        assert_eq!((l[2].kind, l[2].old_no), (LineKind::Del, Some(2)));
        assert_eq!((l[3].kind, l[3].new_no), (LineKind::Add, Some(2)));
        assert_eq!((l[4].old_no, l[4].new_no), (Some(3), Some(3)));
        assert_eq!(l[5].kind, LineKind::Meta);
    }

    #[test]
    fn parses_status_with_rename() {
        let raw = b" M a.txt\0R  new.txt\0old.txt\0?? u.txt\0UU c.txt\0";
        let s = parse_status(raw);
        assert_eq!(s.len(), 4);
        assert!(s[0].unstaged() && !s[0].staged());
        assert_eq!(s[1].orig.as_deref(), Some("old.txt"));
        assert!(s[1].staged());
        assert!(s[2].untracked());
        assert!(s[3].conflicted());
    }

    #[test]
    fn parses_name_status() {
        let f = parse_name_status("M\0a.txt\0R100\0old\0new\0A\0b\0");
        assert_eq!(f.len(), 3);
        assert_eq!(f[1].path, "new");
        assert_eq!(f[1].old_path.as_deref(), Some("old"));
    }

    #[test]
    fn end_to_end_repo_flow() {
        let dir = temp_repo("e2e");
        let loc = Loc::local(&dir);
        // empty repo loads
        let s = load_snapshot(&loc).unwrap();
        assert!(s.commits.is_empty());

        fs::write(dir.join("a.txt"), "one\n").unwrap();
        let s = load_snapshot(&loc).unwrap();
        assert_eq!(s.commits.len(), 1); // WIP only
        assert!(s.commits[0].is_wip());

        Op::Stage(vec!["a.txt".into()]).execute(&loc).unwrap();
        Op::Commit { summary: "first".into(), description: "body".into(), amend: false }
            .execute(&loc)
            .unwrap();
        fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        Op::Stage(vec!["a.txt".into()]).execute(&loc).unwrap();
        Op::Commit { summary: "second".into(), description: String::new(), amend: false }
            .execute(&loc)
            .unwrap();

        Op::CreateBranch { name: "feat".into(), at: "HEAD".into() }.execute(&loc).unwrap();
        fs::write(dir.join("b.txt"), "b\n").unwrap();
        Op::Stage(vec!["b.txt".into()]).execute(&loc).unwrap();
        Op::Commit { summary: "feat work".into(), description: String::new(), amend: false }
            .execute(&loc)
            .unwrap();
        Op::Switch("main".into()).execute(&loc).unwrap();
        fs::write(dir.join("c.txt"), "c\n").unwrap();
        Op::Stage(vec!["c.txt".into()]).execute(&loc).unwrap();
        Op::Commit { summary: "main work".into(), description: String::new(), amend: false }
            .execute(&loc)
            .unwrap();
        Op::Merge("feat".into()).execute(&loc).unwrap();
        Op::CreateTag { name: "v1".into(), at: "HEAD".into(), push_remote: None }.execute(&loc).unwrap();

        let s = load_snapshot(&loc).unwrap();
        assert_eq!(s.head_branch.as_deref(), Some("main"));
        assert_eq!(s.commits.len(), 5, "{:#?}", s.commits.iter().map(|c| &c.subject).collect::<Vec<_>>());
        assert_eq!(s.local.len(), 2);
        assert_eq!(s.tags.len(), 1);
        let head = &s.commits[0];
        assert_eq!(head.parents.len(), 2, "merge commit");
        assert!(head.refs.iter().any(|r| r.name == "main" && r.is_head));
        assert!(head.refs.iter().any(|r| r.name == "v1" && r.kind == RefKind::Tag));

        // detail + diff for merge and normal commits
        let d = commit_detail(&loc, &head.hash).unwrap();
        assert!(!d.files.is_empty());
        let second = s.commits.iter().find(|c| c.subject == "second").unwrap();
        let d2 = commit_detail(&loc, &second.hash).unwrap();
        assert_eq!(d2.files.len(), 1);
        let diff = load_diff(&loc, &DiffTarget::Commit { hash: second.hash.clone(), path: "a.txt".into() }).unwrap();
        assert!(diff.iter().any(|l| l.kind == LineKind::Add && l.text == "two"));
        let first = s.commits.iter().find(|c| c.subject == "first").unwrap();
        let d1 = commit_detail(&loc, &first.hash).unwrap();
        assert_eq!(d1.files.len(), 1, "root commit lists files");

        // stash + working changes
        fs::write(dir.join("a.txt"), "changed\n").unwrap();
        fs::write(dir.join("new.txt"), "n\n").unwrap();
        let s = load_snapshot(&loc).unwrap();
        assert!(s.commits[0].is_wip());
        let ud = load_diff(&loc, &DiffTarget::Untracked { path: "new.txt".into() }).unwrap();
        assert!(ud.iter().any(|l| l.kind == LineKind::Add));
        Op::StashPush("tmp".into()).execute(&loc).unwrap();
        let s = load_snapshot(&loc).unwrap();
        assert_eq!(s.stashes.len(), 1);
        assert!(!s.commits[0].is_wip());
        assert_eq!(s.commits.len(), 5, "stash commits must not appear in the graph");
        Op::StashPop("stash@{0}".into()).execute(&loc).unwrap();

        // discard + unstage
        Op::Stage(vec!["a.txt".into()]).execute(&loc).unwrap();
        Op::Unstage(vec!["a.txt".into()]).execute(&loc).unwrap();
        Op::Discard { path: "a.txt".into(), untracked: false }.execute(&loc).unwrap();
        Op::Discard { path: "new.txt".into(), untracked: true }.execute(&loc).unwrap();
        assert!(load_status(&loc).unwrap().is_empty());

        // detached HEAD label
        Op::CheckoutDetached(first.hash.clone()).execute(&loc).unwrap();
        let s = load_snapshot(&loc).unwrap();
        assert!(s.head_branch.is_none());
        assert!(s.commit(&first.hash).unwrap().refs.iter().any(|r| r.kind == RefKind::Detached));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_conflict_state_detected_and_aborted() {
        let dir = temp_repo("conflict");
        let loc = Loc::local(&dir);
        fs::write(dir.join("f"), "base\n").unwrap();
        sh(&dir, &["add", "."]);
        sh(&dir, &["commit", "-qm", "base"]);
        sh(&dir, &["switch", "-qc", "other"]);
        fs::write(dir.join("f"), "other\n").unwrap();
        sh(&dir, &["commit", "-qam", "other"]);
        sh(&dir, &["switch", "-q", "main"]);
        fs::write(dir.join("f"), "main\n").unwrap();
        sh(&dir, &["commit", "-qam", "main"]);
        assert!(Op::Merge("other".into()).execute(&loc).is_err());
        let s = load_snapshot(&loc).unwrap();
        assert_eq!(s.state, Some(RepoState::Merge));
        assert!(s.status.iter().any(|f| f.conflicted()));
        Op::Abort(RepoState::Merge).execute(&loc).unwrap();
        assert!(load_snapshot(&loc).unwrap().state.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_locations() {
        assert_eq!(Loc::parse("/a/b:c"), Loc::local("/a/b:c"));
        assert_eq!(Loc::parse("C:\\x"), Loc::local("C:\\x"));
        let l = Loc::parse("me@box:~/code/repo");
        assert_eq!((l.host.as_deref(), l.path.to_str()), (Some("me@box"), Some("~/code/repo")));
        let l = Loc::parse("ssh://me@box/srv/repo");
        assert_eq!((l.host.as_deref(), l.path.to_str()), (Some("me@box"), Some("/srv/repo")));
        assert!(Loc::parse("-oProxyCommand=x:y").host.is_none());
    }

    #[test]
    fn quotes_shell_arguments() {
        assert_eq!(shq("it's"), "'it'\\''s'");
        assert_eq!(shq_path("~/my repo"), "~/'my repo'");
    }

    /// Drives the whole remote code path through a fake `ssh` that executes the command locally.
    #[cfg(unix)]
    #[test]
    fn remote_flow_through_fake_ssh() {
        let dir = temp_repo("remote dir"); // space in path exercises quoting
        let bin = std::env::temp_dir().join(format!("braid-fake-ssh-{}", std::process::id()));
        fs::write(
            &bin,
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do case \"$1\" in -o) shift 2;; -T) shift;; --) shift; break;; *) break;; esac; done\nshift\nexec sh -c \"$1\"\n",
        )
        .unwrap();
        Command::new("chmod").arg("+x").arg(&bin).status().unwrap();
        unsafe { std::env::set_var("BRAID_SSH", &bin) };

        let loc = Loc { host: Some("fake@host".into()), path: dir.clone() };
        fs::write(dir.join("a.txt"), "hi\n").unwrap();
        let s = load_snapshot(&loc).unwrap();
        assert!(s.root.is_remote());
        assert!(s.commits[0].is_wip());
        Op::Stage(vec!["a.txt".into()]).execute(&loc).unwrap();
        Op::Commit { summary: "it's remote 遠端".into(), description: "line1\nline2".into(), amend: false }
            .execute(&loc)
            .unwrap();
        let s = load_snapshot(&loc).unwrap();
        assert_eq!(s.commits[0].subject, "it's remote 遠端");
        let d = commit_detail(&loc, &s.commits[0].hash).unwrap();
        assert_eq!(d.files.len(), 1);
        assert!(d.body.contains("line2"));
        assert!(Op::Switch("nope".into()).execute(&loc).is_err());
        // merge-state detection uses remote `test -e`
        assert!(s.state.is_none());

        // remote folder browser: resolves the path, flags git repos, lists only folders
        let sub = dir.join("child");
        fs::create_dir_all(sub.join(".git")).unwrap();
        fs::create_dir_all(dir.join("plain dir")).unwrap();
        let l = crate::remote::list_dir("fake@host", &dir.to_string_lossy()).unwrap();
        assert!(l.is_repo, "{l:?}");
        let names: Vec<_> = l.dirs.iter().map(|d| (d.name.as_str(), d.is_repo)).collect();
        assert!(names.contains(&("child", true)) && names.contains(&("plain dir", false)), "{names:?}");
        assert!(crate::remote::list_dir("fake@host", "/definitely/not/here").is_err());
        assert!(crate::remote::connect("fake@host").is_ok());

        // a stored password switches ssh from BatchMode to the askpass hook
        let has = |c: &Command, k: &str| c.get_envs().any(|(n, v)| n == k && v.is_some());
        let args = |c: &Command| c.get_args().map(|a| a.to_string_lossy().to_string()).collect::<Vec<_>>().join(" ");
        let before = ssh_cmd("pw@host", "true");
        assert!(args(&before).contains("BatchMode=yes") && !has(&before, "SSH_ASKPASS"));
        crate::remote::set_password("pw@host", "s3cret");
        let after = ssh_cmd("pw@host", "true");
        assert!(!args(&after).contains("BatchMode=yes") && has(&after, "SSH_ASKPASS") && has(&after, "BRAID_ASKPASS_PASSWORD"));
        crate::remote::forget_password("pw@host");

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&bin);
    }

    #[test]
    fn conflict_resolution_ops() {
        let dir = temp_repo("resolve");
        let loc = Loc::local(&dir);
        let mk = |loc: &Loc, pre: &str| {
            let _ = Op::Abort(RepoState::Merge).execute(loc);
            if !pre.is_empty() {
                sh(&dir, &["reset", "-q", "--hard", pre]);
            }
            assert!(Op::Merge("other".into()).execute(loc).is_err());
        };
        fs::write(dir.join("f"), "base\n").unwrap();
        fs::write(dir.join("d"), "keep\n").unwrap();
        sh(&dir, &["add", "."]);
        sh(&dir, &["commit", "-qm", "base"]);
        sh(&dir, &["switch", "-qc", "other"]);
        fs::write(dir.join("f"), "other\n").unwrap();
        sh(&dir, &["rm", "-q", "d"]);
        sh(&dir, &["commit", "-qam", "other"]);
        sh(&dir, &["switch", "-q", "main"]);
        fs::write(dir.join("f"), "main\n").unwrap();
        fs::write(dir.join("d"), "edited\n").unwrap();
        sh(&dir, &["commit", "-qam", "main"]);

        let pre = run(&loc, &["rev-parse", "HEAD"]).unwrap().trim().to_string();
        let _ = &pre;
        mk(&loc, "");
        let st = load_status(&loc).unwrap();
        assert!(st.iter().any(|f| f.path == "f" && f.conflicted()));
        assert!(st.iter().any(|f| f.path == "d" && f.conflicted()), "modify/delete");
        let text = String::from_utf8(read_file(&loc, "f").unwrap()).unwrap();
        assert!(text.contains("<<<<<<<"));

        Op::TakeSide { path: "f".into(), ours: false }.execute(&loc).unwrap();
        assert_eq!(fs::read_to_string(dir.join("f")).unwrap(), "other\n");
        Op::ResolveDelete("d".into()).execute(&loc).unwrap();
        assert!(!dir.join("d").exists());
        assert!(!load_status(&loc).unwrap().iter().any(|f| f.conflicted()));
        Op::Continue(RepoState::Merge).execute(&loc).unwrap();
        assert!(load_snapshot(&loc).unwrap().state.is_none());

        mk(&loc, &pre);
        Op::WriteResolved { path: "f".into(), content: "merged by hand\n".into() }.execute(&loc).unwrap();
        Op::ResolveKeep("d".into()).execute(&loc).unwrap();
        Op::Continue(RepoState::Merge).execute(&loc).unwrap();
        assert_eq!(fs::read_to_string(dir.join("f")).unwrap(), "merged by hand\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn repo_names_from_urls() {
        for (u, n) in [
            ("https://github.com/Vincent-Shih/braid.git", "braid"),
            ("https://github.com/Vincent-Shih/braid", "braid"),
            ("https://github.com/Vincent-Shih/braid/", "braid"),
            ("git@github.com:Vincent-Shih/braid.git", "braid"),
            ("ssh://git@host:2222/srv/git/app.git", "app"),
            ("/srv/git/app/", "app"),
            ("C:\\work\\app.git", "app"),
            ("  https://example.com/a/b.git  ", "b"),
            ("", ""),
        ] {
            assert_eq!(repo_name_from_url(u), n, "{u}");
        }
    }

    #[test]
    fn clone_from_a_local_repository() {
        let src = temp_repo("clone-src");
        fs::write(src.join("a.txt"), "hello\n").unwrap();
        sh(&src, &["add", "-A"]);
        sh(&src, &["commit", "-q", "-m", "first"]);
        let dest = std::env::temp_dir().join(format!("braid-test-clone-dest-{}", std::process::id())).join("copy");
        let _ = fs::remove_dir_all(dest.parent().unwrap());
        assert!(clone_repo(&src.to_string_lossy(), &dest, &[]).unwrap().is_none());
        // Windows git may convert line endings on checkout; the content is what matters.
        assert_eq!(fs::read_to_string(dest.join("a.txt")).unwrap().replace("\r\n", "\n"), "hello\n");
        // Cloning into a non-empty folder fails with git's message.
        assert!(clone_repo(&src.to_string_lossy(), &dest, &[]).is_err());
        // A URL that cannot exist fails instead of hanging on a prompt.
        let bad = dest.parent().unwrap().join("bad");
        assert!(clone_repo("/definitely/not/a/repo", &bad, &[]).is_err());
        let _ = fs::remove_dir_all(dest.parent().unwrap());
    }

    #[test]
    fn graph_order_defaults_and_toggles() {
        assert_eq!(GraphOrder::default(), GraphOrder::Date);
        assert_eq!(GraphOrder::from_id("topo\n"), GraphOrder::Topo);
        assert_eq!(GraphOrder::from_id("date"), GraphOrder::Date);
        assert_eq!(GraphOrder::from_id("anything-else"), GraphOrder::Date);
        assert_eq!(GraphOrder::Date.toggle(), GraphOrder::Topo);
        assert_eq!(GraphOrder::Topo.toggle(), GraphOrder::Date);
    }
}
