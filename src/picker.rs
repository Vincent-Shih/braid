//! The "open repository" palette: pick an SSH host (or recent repo), enter a password if the
//! server asks for one, then browse remote folders with type-to-filter.

use gpui::{App, ClipboardItem, Context, Focusable, Window};

use crate::accounts::{self, Account, DeviceCode, Provider, RepoEntry};
use crate::app::{RepoEvent, RepoView};
use crate::git::Loc;
use crate::remote::{self, ConnectError, Listing, SavedHost};

#[derive(Clone)]
pub enum Stage {
    Hosts,
    Connecting { host: String },
    Password { host: String, then: Option<Loc>, error: Option<String> },
    /// Browsing folders on an SSH host (`Some(host)`) or on this computer (`None`).
    Browse { host: Option<String>, listing: Option<Listing>, error: Option<String> },
    /// Giving a friendly display name to an SSH host.
    RenameHost { target: String, return_to: Box<Stage> },
    /// Repositories of every linked account, merged into one searchable list.
    Repos,
    /// Waiting for the user to approve the code on the provider's website.
    SignIn { provider: Provider, code: Option<DeviceCode>, error: Option<String> },
    /// Typing the address of a GitLab server to link with an access token.
    GitLabHost,
    /// Pasting the access token for that server.
    GitLabToken { host: String, error: Option<String> },
}

/// State of the linked-accounts repository list.
#[derive(Default)]
pub struct Cloud {
    pub accounts: Vec<Account>,
    pub repos: Vec<RepoEntry>,
    pub pending: usize,
    pub errors: Vec<String>,
    /// Keys (`RepoEntry::key`) of the repositories ticked for cloning.
    pub checked: Vec<String>,
    /// Labels of the accounts whose repositories are still being fetched.
    pub loading: Vec<String>,
}

const HOSTS_PLACEHOLDER: &str = "Search local / SSH hosts & recents, or type user@host / a path…";
const BROWSE_PLACEHOLDER: &str = "Type to filter folders, or a path starting with / or ~";
const REPO_PLACEHOLDER: &str = "Search your repositories by name or description…";

pub struct Picker {
    pub stage: Stage,
    pub selected: usize,
    pub saved_hosts: Vec<SavedHost>,
    pub hosts: Vec<String>,
    pub recents: Vec<Loc>,
    /// Local or remote repositories ticked for opening in `Stage::Browse`.
    pub checked_repos: Vec<Loc>,
    seq: u64,
    pub cloud: Cloud,
}

#[derive(Clone)]
pub enum Item {
    BrowseLocal,
    Recent(Loc),
    Host { target: String, saved: bool },
    Connect(String),
    OpenLoc(Loc),
    Local(String),
    Parent,
    Dir { name: String, is_repo: bool },
    GoTo(String),
    Repo(Box<RepoEntry>),
    AddAccount(Provider, bool),
    /// Link a GitLab account (gitlab.com or a self-hosted server) with an access token.
    AddToken(Provider),
    SignOut(Account),
}

#[derive(Clone)]
pub struct Row {
    pub item: Item,
    pub title: String,
    pub detail: String,
    pub badge: Option<&'static str>,
}

fn row(item: Item, title: impl Into<String>, detail: impl Into<String>) -> Row {
    Row { item, title: title.into(), detail: detail.into(), badge: None }
}

/// Full-width ASCII (typed with a CJK input method in full-width mode) -> normal ASCII.
pub fn halfwidth(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{3000}' => ' ',
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            _ => c,
        })
        .collect()
}

fn parent_dir(host: Option<&str>, p: &str) -> Option<String> {
    match host {
        Some(_) => {
            if p == "/" {
                None
            } else {
                Some(remote::remote_parent_dir(p))
            }
        }
        None => std::path::Path::new(p).parent().map(|parent| parent.to_string_lossy().into_owned()),
    }
}

pub fn join_browse_path(host: Option<&str>, base: &str, name: &str) -> String {
    match host {
        Some(_) => {
            if base.ends_with('/') { format!("{base}{name}") } else { format!("{base}/{name}") }
        }
        None => std::path::PathBuf::from(base).join(name).to_string_lossy().into_owned(),
    }
}

pub fn browse_loc(host: Option<&str>, path: &str) -> Loc {
    match host {
        Some(h) => Loc { host: Some(h.to_string()), path: std::path::PathBuf::from(path) },
        None => Loc::local(std::path::PathBuf::from(path)),
    }
}

impl RepoView {
    pub fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.prompt = None;
        self.picker = Some(Picker {
            stage: Stage::Hosts,
            selected: 0,
            saved_hosts: remote::saved_hosts(),
            hosts: remote::ssh_config_hosts(),
            recents: remote::recent_repos(),
            checked_repos: Vec::new(),
            seq: 0,
            cloud: Cloud::default(),
        });
        self.enter_filter_mode(HOSTS_PLACEHOLDER, false, window, cx);
    }

    /// Open a recently used repository from the New Tab screen, prompting for SSH password if needed.
    pub fn open_recent_repo(&mut self, loc: Loc, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(host) = loc.host.clone() {
            if remote::password(&host).is_some() {
                cx.emit(RepoEvent::OpenInNewTab(loc));
            } else {
                self.open_picker(window, cx);
                self.picker_connect(host, Some(loc), window, cx);
            }
        } else if loc.path.exists() {
            cx.emit(RepoEvent::OpenInNewTab(loc));
        } else {
            self.show_toast(format!("{} no longer exists", loc.path.display()), true, cx);
        }
    }

    fn enter_filter_mode(&mut self, placeholder: &str, secret: bool, window: &mut Window, cx: &mut Context<Self>) {
        let input = if secret { self.password_input.clone() } else { self.prompt_input.clone() };
        let ph = placeholder.to_string();
        input.update(cx, |i, cx| {
            i.set_placeholder(&ph, cx);
            i.set_text("", window, cx);
        });
        let h = input.focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    pub fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn restore_stage_input(&mut self, stage: &Stage, window: &mut Window, cx: &mut Context<Self>) {
        match stage {
            Stage::Hosts => self.enter_filter_mode(HOSTS_PLACEHOLDER, false, window, cx),
            Stage::Browse { .. } => self.enter_filter_mode(BROWSE_PLACEHOLDER, false, window, cx),
            Stage::Repos => self.enter_filter_mode(REPO_PLACEHOLDER, false, window, cx),
            _ => {}
        }
        self.picker_filter_changed(cx);
    }

    /// Esc: step back one stage, or close from the first one.
    pub fn picker_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.picker.as_ref().map(|p| p.stage.clone()) {
            Some(Stage::Hosts) | Some(Stage::Repos) | None => self.close_picker(window, cx),
            Some(Stage::RenameHost { return_to, .. }) => {
                if let Some(p) = self.picker.as_mut() {
                    p.stage = *return_to.clone();
                }
                self.restore_stage_input(&return_to, window, cx);
            }
            Some(Stage::GitLabHost) | Some(Stage::GitLabToken { .. }) => {
                if let Some(p) = self.picker.as_mut() {
                    p.stage = Stage::Repos;
                    p.seq += 1;
                }
                self.enter_filter_mode(REPO_PLACEHOLDER, false, window, cx);
                self.picker_filter_changed(cx);
            }
            Some(Stage::SignIn { .. }) => {
                accounts::cancel_sign_in();
                if let Some(p) = self.picker.as_mut() {
                    p.stage = Stage::Repos;
                    p.seq += 1;
                }
                self.enter_filter_mode(REPO_PLACEHOLDER, false, window, cx);
                self.picker_filter_changed(cx);
            }
            Some(_) => {
                if let Some(p) = self.picker.as_mut() {
                    p.stage = Stage::Hosts;
                    p.saved_hosts = remote::saved_hosts();
                    p.recents = remote::recent_repos();
                    p.seq += 1;
                }
                self.enter_filter_mode(HOSTS_PLACEHOLDER, false, window, cx);
                self.picker_filter_changed(cx);
            }
        }
    }

    pub fn picker_start_rename(&mut self, target: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current_stage) = self.picker.as_ref().map(|p| p.stage.clone()) else { return };
        let existing_name = self
            .picker
            .as_ref()
            .and_then(|p| p.saved_hosts.iter().find(|h| h.target == target))
            .map(|h| h.name.clone())
            .unwrap_or_default();
        if let Some(p) = self.picker.as_mut() {
            p.stage = Stage::RenameHost { target: target.clone(), return_to: Box::new(current_stage) };
        }
        let ph = format!("Display name for {target} (leave empty to clear)");
        let input = self.prompt_input.clone();
        input.update(cx, |i, cx| {
            i.set_placeholder(&ph, cx);
            i.set_text(&existing_name, window, cx);
            i.select_all_text(window, cx);
        });
        let h = input.focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    pub fn picker_submit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Stage::RenameHost { target, return_to }) = self.picker.as_ref().map(|p| p.stage.clone()) else {
            return;
        };
        let new_name = self.prompt_input.read(cx).text().trim().to_string();
        remote::rename_host(&target, &new_name);
        if let Some(p) = self.picker.as_mut() {
            p.saved_hosts = remote::saved_hosts();
            p.stage = *return_to.clone();
        }
        self.restore_stage_input(&return_to, window, cx);
    }

    pub fn picker_remove_saved_host(&mut self, target: String, cx: &mut Context<Self>) {
        remote::remove_saved_host(&target);
        if let Some(p) = self.picker.as_mut() {
            p.saved_hosts = remote::saved_hosts();
        }
        self.picker_filter_changed(cx);
    }

    pub fn picker_filter_changed(&mut self, cx: &mut Context<Self>) {
        let rows = self.picker_rows(cx);
        if let Some(p) = self.picker.as_mut() {
            p.selected = default_selection(&p.stage, &rows, self.prompt_input.read(cx).text());
        }
        cx.notify();
    }

    pub fn picker_rows(&self, cx: &App) -> Vec<Row> {
        let Some(p) = self.picker.as_ref() else { return Vec::new() };
        let text = halfwidth(self.prompt_input.read(cx).text().trim());
        let q = text.to_lowercase();
        let mut rows = Vec::new();
        match &p.stage {
            Stage::Hosts => {
                if !text.is_empty() {
                    let parsed = Loc::parse(&text);
                    if parsed.is_remote() {
                        rows.push(row(Item::OpenLoc(parsed.clone()), format!("Open {}", parsed.display()), "remote repository"));
                    } else if text.starts_with(['/', '~']) || text.contains(['/', '\\']) {
                        rows.push(row(Item::Local(text.clone()), format!("Open / browse {text}"), "this computer"));
                    }
                }
                let local_dir = remote::local_browse_dir();
                let local_display = remote::compact_local_path(&local_dir);
                let matches_local = q.is_empty()
                    || "this computer local folder browse".contains(&q)
                    || local_display.to_lowercase().contains(&q);
                if matches_local {
                    let mut r = row(
                        Item::BrowseLocal,
                        "This computer",
                        format!("{local_display}  ·  browse & multi-select"),
                    );
                    r.badge = Some("local");
                    rows.push(r);
                }
                for h in p.saved_hosts.iter().filter(|h| {
                    q.is_empty() || h.target.to_lowercase().contains(&q) || h.name.to_lowercase().contains(&q)
                }) {
                    let title = h.label().to_string();
                    let detail = if h.has_custom_name() {
                        match h.last_dir.as_deref() {
                            Some(dir) => format!("{}  ·  {dir}", h.target),
                            None => h.target.clone(),
                        }
                    } else {
                        h.last_dir.clone().unwrap_or_else(|| "SSH host — browse folders".into())
                    };
                    let mut r = row(Item::Host { target: h.target.clone(), saved: true }, title, detail);
                    r.badge = Some("saved");
                    rows.push(r);
                }
                for h in p.hosts.iter().filter(|h| {
                    !p.saved_hosts.iter().any(|s| s.target == **h) && h.to_lowercase().contains(&q)
                }) {
                    let mut r = row(Item::Host { target: h.clone(), saved: false }, h.clone(), "browse folders");
                    r.badge = Some("ssh config");
                    rows.push(r);
                }
                for l in p.recents.iter().filter(|l| {
                    if q.is_empty() {
                        return true;
                    }
                    if l.display().to_lowercase().contains(&q) {
                        return true;
                    }
                    l.host
                        .as_deref()
                        .map(|h| remote::host_display_name(h).to_lowercase().contains(&q))
                        .unwrap_or(false)
                }) {
                    let (title, detail) = match l.host.as_deref() {
                        Some(h) => {
                            let label = remote::host_display_name(h);
                            if label != h {
                                (format!("{label}:{}", l.path.display()), h.to_string())
                            } else {
                                (l.display(), "recent SSH".into())
                            }
                        }
                        None => (l.name(), remote::compact_local_path(&l.path)),
                    };
                    let mut r = row(Item::Recent(l.clone()), title, detail);
                    r.badge = Some("recent");
                    rows.push(r);
                }
                let looks_like_path = text.starts_with(['/', '~']) || text.contains(['/', '\\', ':']);
                let known = p.saved_hosts.iter().any(|h| h.target == text) || p.hosts.iter().any(|h| *h == text);
                if !text.is_empty() && !looks_like_path && !known {
                    rows.push(row(Item::Connect(text.clone()), format!("Connect to {text}"), "new SSH host"));
                }
            }
            Stage::Repos => {
                let signing = q.starts_with("sign") || q.starts_with("out") || q.starts_with("account");
                let sign_outs = |rows: &mut Vec<Row>| {
                    for a in &p.cloud.accounts {
                        rows.push(row(Item::SignOut(a.clone()), format!("Sign out of {}", a.label()), "forget this login on this computer"));
                    }
                };
                if signing {
                    sign_outs(&mut rows);
                }
                if q.is_empty() || signing {
                    for prov in Provider::ALL {
                        let more = if p.cloud.accounts.iter().any(|a| a.provider == prov) { "another " } else { "" };
                        if prov.browser_sign_in() {
                            rows.push(row(
                                Item::AddAccount(prov, true),
                                format!("Sign in to {more}{} account", prov.name()),
                                if prov.offers_public_only() { "public and private repositories" } else { "approve in your browser" },
                            ));
                        }
                        if prov.browser_sign_in() && prov.offers_public_only() {
                            rows.push(row(
                                Item::AddAccount(prov, false),
                                format!("Sign in to {more}{} account (public only)", prov.name()),
                                "never asks for access to private repositories",
                            ));
                        }
                        if prov == Provider::GitLab {
                            rows.push(row(
                                Item::AddToken(prov),
                                format!("Add {more}{} account with an access token", prov.name()),
                                "for a self-hosted server, or gitlab.com",
                            ));
                        }
                    }
                }
                let multi = p.cloud.accounts.len() > 1;
                for r in p
                    .cloud
                    .repos
                    .iter()
                    .filter(|r| q.is_empty() || r.full_name.to_lowercase().contains(&q) || r.description.to_lowercase().contains(&q))
                    .take(300)
                {
                    let who = if multi { format!("{} · ", r.account.label()) } else { String::new() };
                    let mut rw = row(Item::Repo(Box::new(r.clone())), r.full_name.clone(), format!("{who}{}", r.description));
                    if r.private {
                        rw.badge = Some("private");
                    }
                    rows.push(rw);
                }
                if q.is_empty() {
                    sign_outs(&mut rows);
                }
            }
            Stage::Browse { host, listing: Some(l), .. } => {
                let is_path_jump = text.starts_with(['/', '~'])
                    || (host.is_none() && (text.starts_with('\\') || text.as_bytes().get(1) == Some(&b':')));
                if is_path_jump {
                    rows.push(row(Item::GoTo(text.clone()), format!("Go to {text}"), "type a path and press Enter"));
                } else {
                    if q.is_empty() && parent_dir(host.as_deref(), &l.path).is_some() {
                        rows.push(row(Item::Parent, "..", "parent folder"));
                    }
                    for d in l.dirs.iter().filter(|d| d.name.to_lowercase().contains(&q)) {
                        let mut r = row(Item::Dir { name: d.name.clone(), is_repo: d.is_repo }, d.name.clone(), "");
                        if d.is_repo {
                            let loc = browse_loc(host.as_deref(), &join_browse_path(host.as_deref(), &l.path, &d.name));
                            r.badge = Some("git repo");
                            r.detail = if p.checked_repos.contains(&loc) {
                                "selected".into()
                            } else {
                                "click to select  ·  double-click to open".into()
                            };
                        }
                        rows.push(r);
                    }
                }
            }
            _ => {}
        }
        rows
    }

    pub fn picker_move(&mut self, delta: i32, cx: &mut Context<Self>) {
        let n = self.picker_rows(cx).len();
        if let Some(p) = self.picker.as_mut() {
            if n > 0 {
                p.selected = (p.selected as i32 + delta).rem_euclid(n as i32) as usize;
            }
        }
        cx.notify();
    }

    /// Click on a picker row; double-clicking a git repository opens it immediately.
    pub fn picker_click_row(&mut self, ix: usize, click_count: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.picker.as_mut() {
            p.selected = ix;
        }
        if click_count >= 2 {
            let rows = self.picker_rows(cx);
            if let (Some(Stage::Browse { host, listing: Some(l), .. }), Some(Row { item: Item::Dir { name, is_repo: true }, .. })) =
                (self.picker.as_ref().map(|p| p.stage.clone()), rows.get(ix).cloned())
            {
                let loc = browse_loc(host.as_deref(), &join_browse_path(host.as_deref(), &l.path, &name));
                if let Some(p) = self.picker.as_mut() {
                    if !p.checked_repos.contains(&loc) {
                        p.checked_repos.push(loc);
                    }
                }
                self.picker_open_selected(window, cx);
                return;
            }
        }
        self.picker_accept(window, cx);
    }

    /// Enter in the filter box.
    pub fn picker_accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stage) = self.picker.as_ref().map(|p| p.stage.clone()) else { return };
        if matches!(stage, Stage::RenameHost { .. }) {
            self.picker_submit_rename(window, cx);
            return;
        }
        if matches!(stage, Stage::GitLabHost) {
            self.picker_gitlab_host(window, cx);
            return;
        }
        let rows = self.picker_rows(cx);
        let sel = self.picker.as_ref().map_or(0, |p| p.selected);
        let Some(r) = rows.get(sel).cloned() else { return };
        match (stage, r.item) {
            (_, Item::BrowseLocal) => {
                let start = remote::local_browse_dir().to_string_lossy().into_owned();
                let fb = remote::home().map(|h| h.to_string_lossy().into_owned());
                self.picker_browse(None, start, fb, window, cx);
            }
            (_, Item::Recent(l)) | (_, Item::OpenLoc(l)) => {
                if let Some(host) = l.host.clone() {
                    self.picker_connect(host, Some(l), window, cx);
                } else if l.path.exists() {
                    self.picker_open(l, window, cx);
                } else {
                    self.show_toast(format!("{} does not exist", l.path.display()), true, cx);
                }
            }
            (_, Item::Host { target, .. }) | (_, Item::Connect(target)) => self.picker_connect(target, None, window, cx),
            (_, Item::Local(path)) => {
                let p = remote::expand_tilde(&path);
                if p.join(".git").exists() {
                    self.picker_open(Loc::local(p), window, cx);
                } else if p.is_dir() {
                    self.picker_browse(None, p.to_string_lossy().into_owned(), None, window, cx);
                } else {
                    self.show_toast(format!("{} does not exist", p.display()), true, cx);
                }
            }
            (Stage::Browse { host, listing: Some(l), .. }, Item::Parent) => {
                if let Some(parent) = parent_dir(host.as_deref(), &l.path) {
                    self.picker_browse(host, parent, None, window, cx);
                }
            }
            (Stage::Browse { host, listing: Some(l), .. }, Item::Dir { name, is_repo }) => {
                let path = join_browse_path(host.as_deref(), &l.path, &name);
                if is_repo {
                    self.picker_toggle_browse_repo(browse_loc(host.as_deref(), &path), cx);
                } else {
                    self.picker_browse(host, path, None, window, cx);
                }
            }
            (Stage::Browse { host, .. }, Item::GoTo(p)) => self.picker_browse(host, p, None, window, cx),
            (_, Item::Repo(r)) => self.picker_toggle_repo(&r, cx),
            (_, Item::AddAccount(prov, private)) => self.picker_sign_in(prov, private, window, cx),
            (_, Item::AddToken(_)) => {
                if let Some(p) = self.picker.as_mut() {
                    p.stage = Stage::GitLabHost;
                    p.seq += 1;
                }
                self.enter_filter_mode("GitLab server address, e.g. gitlab.example.com", false, window, cx);
            }
            (_, Item::SignOut(a)) => {
                accounts::sign_out(&a);
                self.show_toast(format!("Signed out of {}", a.label()), false, cx);
                self.cloud_load(window, cx);
            }
            _ => {}
        }
    }

    fn picker_toggle_browse_repo(&mut self, loc: Loc, cx: &mut Context<Self>) {
        if let Some(p) = self.picker.as_mut() {
            match p.checked_repos.iter().position(|x| *x == loc) {
                Some(i) => {
                    p.checked_repos.remove(i);
                }
                None => p.checked_repos.push(loc),
            }
        }
        cx.notify();
    }

    /// Visible git repositories in the current `Stage::Browse` folder.
    fn visible_browse_repos(&self, cx: &App) -> Vec<Loc> {
        let Some(Stage::Browse { host, listing: Some(l), .. }) = self.picker.as_ref().map(|p| &p.stage) else {
            return Vec::new();
        };
        self.picker_rows(cx)
            .into_iter()
            .filter_map(|r| match r.item {
                Item::Dir { name, is_repo: true } => Some(browse_loc(host.as_deref(), &join_browse_path(host.as_deref(), &l.path, &name))),
                _ => None,
            })
            .collect()
    }

    /// Returns `(count, all_selected)` when at least 2 git repositories are shown in `Stage::Browse`.
    pub fn picker_browse_select_all_state(&self, cx: &App) -> Option<(usize, bool)> {
        let p = self.picker.as_ref()?;
        let repos = self.visible_browse_repos(cx);
        if repos.len() < 2 {
            return None;
        }
        let all = repos.iter().all(|loc| p.checked_repos.contains(loc));
        Some((repos.len(), all))
    }

    pub fn picker_toggle_all_visible_repos(&mut self, cx: &mut Context<Self>) {
        let repos = self.visible_browse_repos(cx);
        if repos.is_empty() {
            return;
        }
        if let Some(p) = self.picker.as_mut() {
            let all = repos.iter().all(|loc| p.checked_repos.contains(loc));
            if all {
                p.checked_repos.retain(|loc| !repos.contains(loc));
            } else {
                for loc in repos {
                    if !p.checked_repos.contains(&loc) {
                        p.checked_repos.push(loc);
                    }
                }
            }
        }
        cx.notify();
    }

    pub fn picker_clear_checked(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.picker.as_mut() {
            p.checked_repos.clear();
        }
        cx.notify();
    }

    /// Open all ticked repositories (or, if none is ticked, the highlighted repo / current folder).
    pub fn picker_open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let checked = self.picker.as_ref().map(|p| p.checked_repos.clone()).unwrap_or_default();
        if !checked.is_empty() {
            self.picker_open_many(checked, window, cx);
            return;
        }
        let rows = self.picker_rows(cx);
        let sel = self.picker.as_ref().map_or(0, |p| p.selected);
        if let Some(Stage::Browse { host, listing: Some(l), .. }) = self.picker.as_ref().map(|p| p.stage.clone()) {
            if let Some(Row { item: Item::Dir { name, is_repo: true }, .. }) = rows.get(sel) {
                self.picker_open(browse_loc(host.as_deref(), &join_browse_path(host.as_deref(), &l.path, name)), window, cx);
            } else {
                self.picker_open(browse_loc(host.as_deref(), &l.path), window, cx);
            }
        }
    }

    /// Open the directory currently shown in `Stage::Browse`.
    pub fn picker_open_current_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Stage::Browse { host, listing: Some(l), .. }) = self.picker.as_ref().map(|p| p.stage.clone()) {
            self.picker_open(browse_loc(host.as_deref(), &l.path), window, cx);
        }
    }

    /// ⌘/Ctrl+Enter while browsing or picking cloud repos.
    pub fn picker_open_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.picker.as_ref().map(|p| &p.stage) {
            Some(Stage::Repos) => self.picker_clone_selected(window, cx),
            Some(Stage::RenameHost { .. }) => self.picker_submit_rename(window, cx),
            Some(Stage::Browse { .. }) | Some(Stage::Hosts) => self.picker_open_selected(window, cx),
            _ => {}
        }
    }

    fn picker_open(&mut self, loc: Loc, window: &mut Window, cx: &mut Context<Self>) {
        self.picker_open_many(vec![loc], window, cx);
    }

    fn picker_open_many(&mut self, locs: Vec<Loc>, window: &mut Window, cx: &mut Context<Self>) {
        if locs.is_empty() {
            return;
        }
        for loc in &locs {
            remote::push_recent_repo(loc);
            if let Some(host) = loc.host.as_deref() {
                let parent = remote::remote_parent_dir(&loc.path.to_string_lossy());
                remote::remember_host(host, Some(&parent));
            } else if let Some(parent) = loc.path.parent() {
                remote::save_local_browse_dir(parent);
            }
        }
        self.close_picker(window, cx);
        if locs.len() == 1 {
            cx.emit(RepoEvent::OpenInNewTab(locs.into_iter().next().unwrap()));
        } else {
            cx.emit(RepoEvent::OpenMany(locs));
        }
    }

    fn next_seq(&mut self) -> u64 {
        let p = self.picker.as_mut().expect("picker open");
        p.seq += 1;
        p.seq
    }

    fn picker_connect(&mut self, host: String, then: Option<Loc>, window: &mut Window, cx: &mut Context<Self>) {
        let seq = self.next_seq();
        if let Some(p) = self.picker.as_mut() {
            p.stage = Stage::Connecting { host: host.clone() };
        }
        cx.notify();
        let h = host.clone();
        self.spawn_bg(
            window,
            cx,
            move || remote::connect(&h),
            move |this, res, window, cx| {
                if this.picker.as_ref().map(|p| p.seq) != Some(seq) {
                    return;
                }
                match res {
                    Ok(home) => {
                        remote::remember_host(&host, None);
                        if let Some(p) = this.picker.as_mut() {
                            p.saved_hosts = remote::saved_hosts();
                        }
                        match then {
                            Some(loc) => this.picker_open(loc, window, cx),
                            None => {
                                let last_dir = remote::host_last_dir(&host);
                                let (start, fallback) = match last_dir {
                                    Some(dir) if dir != home => (dir, Some(home)),
                                    _ => (home, None),
                                };
                                this.picker_browse(Some(host), start, fallback, window, cx);
                            }
                        }
                    }
                    Err(ConnectError::NeedsPassword) => this.picker_ask_password(host, then, None, window, cx),
                    Err(ConnectError::Failed(msg)) => {
                        if msg.contains("Wrong password") {
                            this.picker_ask_password(host, then, Some(msg), window, cx);
                        } else if let Some(p) = this.picker.as_mut() {
                            p.stage = Stage::Hosts;
                            this.show_toast(format!("{}: {msg}", remote::host_display_name(&host)), true, cx);
                            this.enter_filter_mode(HOSTS_PLACEHOLDER, false, window, cx);
                        }
                    }
                }
            },
        );
    }

    fn picker_ask_password(&mut self, host: String, then: Option<Loc>, error: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.picker.as_mut() {
            p.stage = Stage::Password { host, then, error };
        }
        self.enter_filter_mode("Password (or key passphrase)", true, window, cx);
    }

    /// Enter in the password box.
    pub fn picker_submit_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Stage::GitLabToken { host, .. }) = self.picker.as_ref().map(|p| p.stage.clone()) {
            self.picker_submit_token(host, window, cx);
            return;
        }
        let Some(Stage::Password { host, then, .. }) = self.picker.as_ref().map(|p| p.stage.clone()) else { return };
        let pw = self.password_input.read(cx).text().to_string();
        if pw.is_empty() {
            return;
        }
        remote::set_password(&host, &pw);
        self.password_input.update(cx, |i, cx| i.set_text("", window, cx));
        self.picker_connect(host, then, window, cx);
    }

    fn picker_browse(
        &mut self,
        host: Option<String>,
        path: String,
        fallback: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let seq = self.next_seq();
        // Keep showing the previous listing (dimmed) while the next one loads.
        let prev = match self.picker.as_ref().map(|p| &p.stage) {
            Some(Stage::Browse { host: prev_host, listing, .. }) if *prev_host == host => listing.clone(),
            _ => None,
        };
        if let Some(p) = self.picker.as_mut() {
            p.stage = Stage::Browse { host: host.clone(), listing: prev, error: None };
        }
        self.enter_filter_mode(BROWSE_PLACEHOLDER, false, window, cx);
        let (h, pth) = (host.clone(), path);
        self.spawn_bg(
            window,
            cx,
            move || {
                let list = |dir: &str| match h.as_deref() {
                    Some(remote_host) => remote::list_dir(remote_host, dir),
                    None => remote::list_local_dir(std::path::Path::new(dir)),
                };
                match list(&pth) {
                    Ok(l) => Ok(l),
                    Err(e) => match fallback {
                        Some(fb) if fb != pth => list(&fb),
                        _ => Err(e),
                    },
                }
            },
            move |this, res, _window, cx| {
                if this.picker.as_ref().map(|p| p.seq) != Some(seq) {
                    return;
                }
                let mut in_rename = false;
                if let Some(p) = this.picker.as_mut() {
                    let target_stage = match &mut p.stage {
                        Stage::RenameHost { return_to, .. } if matches!(return_to.as_ref(), Stage::Browse { .. }) => {
                            in_rename = true;
                            return_to.as_mut()
                        }
                        other => other,
                    };
                    match res {
                        Ok(l) => {
                            if host.is_none() {
                                remote::save_local_browse_dir(std::path::Path::new(&l.path));
                            }
                            *target_stage = Stage::Browse { host, listing: Some(l), error: None };
                        }
                        Err(e) => {
                            let listing = match target_stage {
                                Stage::Browse { listing, .. } => listing.clone(),
                                _ => None,
                            };
                            *target_stage = Stage::Browse { host, listing, error: Some(e) };
                        }
                    }
                }
                if !in_rename {
                    this.picker_filter_changed(cx);
                } else {
                    cx.notify();
                }
            },
        );
    }
}

impl RepoView {
    /// Opens the list of repositories of the linked accounts (File > Clone from Account…).
    pub fn open_repo_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.prompt = None;
        self.picker = Some(Picker {
            stage: Stage::Repos,
            selected: 0,
            saved_hosts: Vec::new(),
            hosts: Vec::new(),
            recents: Vec::new(),
            checked_repos: Vec::new(),
            seq: 0,
            cloud: Cloud::default(),
        });
        self.enter_filter_mode(REPO_PLACEHOLDER, false, window, cx);
        self.cloud_load(window, cx);
    }

    /// (Re)loads the repository lists of all linked accounts, showing cached results at once.
    fn cloud_load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_none() {
            return;
        }
        let seq = self.next_seq();
        let accounts = accounts::list();
        let mut repos: Vec<RepoEntry> = accounts.iter().flat_map(accounts::cached_repos).collect();
        repos.sort_by(|a, b| b.pushed.cmp(&a.pushed));
        if let Some(p) = self.picker.as_mut() {
            let checked = std::mem::take(&mut p.cloud.checked);
            let loading = accounts.iter().map(|a| a.label()).collect();
            p.cloud = Cloud { accounts: accounts.clone(), repos, pending: accounts.len(), errors: Vec::new(), checked, loading };
        }
        for a in accounts {
            let acct = a.clone();
            self.spawn_bg(
                window,
                cx,
                move || accounts::list_repos(&acct),
                move |this, res, _window, cx| {
                    if this.picker.as_ref().map(|p| p.seq) != Some(seq) {
                        return;
                    }
                    if let Some(p) = this.picker.as_mut() {
                        p.cloud.pending = p.cloud.pending.saturating_sub(1);
                        p.cloud.loading.retain(|l| *l != a.label());
                        match res {
                            Ok(list) => {
                                p.cloud.repos.retain(|r| r.account != a);
                                p.cloud.repos.extend(list);
                                p.cloud.repos.sort_by(|x, y| y.pushed.cmp(&x.pushed));
                            }
                            Err(e) => p.cloud.errors.push(format!("{}: {e}", a.label())),
                        }
                    }
                    this.picker_filter_changed(cx);
                },
            );
        }
        self.picker_filter_changed(cx);
    }

    /// Tick or untick a repository.
    fn picker_toggle_repo(&mut self, r: &RepoEntry, cx: &mut Context<Self>) {
        if let Some(p) = self.picker.as_mut() {
            let k = r.key();
            match p.cloud.checked.iter().position(|x| *x == k) {
                Some(i) => {
                    p.cloud.checked.remove(i);
                }
                None => p.cloud.checked.push(k),
            }
        }
        cx.notify();
    }

    /// Clone the ticked repositories (or, if none is ticked, the highlighted one).
    pub fn picker_clone_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.picker_rows(cx);
        let Some(p) = self.picker.as_ref() else { return };
        let mut repos: Vec<RepoEntry> = p.cloud.repos.iter().filter(|r| p.cloud.checked.contains(&r.key())).cloned().collect();
        if repos.is_empty() {
            if let Some(Item::Repo(r)) = rows.get(p.selected).map(|r| r.item.clone()) {
                repos.push(*r);
            }
        }
        if repos.is_empty() {
            return;
        }
        self.close_picker(window, cx);
        self.open_clone_dialog(window, cx);
        if repos.len() == 1 {
            let r = repos.remove(0);
            let url = r.https_url.clone();
            self.prompt_input.update(cx, |i, cx| i.set_text(&url, window, cx));
            self.clone_auth = Some((url, r.account));
        } else {
            self.prompt_input.update(cx, |i, cx| i.set_text("", window, cx));
            self.clone_multi = repos;
            let h = self.clone_dest_input.focus_handle(cx);
            window.focus(&h, cx);
        }
        cx.notify();
    }

    /// Enter on the server address: remember it and ask for the token (opening the page where
    /// the token is created, already filled in).
    fn picker_gitlab_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = halfwidth(self.prompt_input.read(cx).text().trim());
        let Some(host) = accounts::clean_host(&typed) else {
            self.show_toast("Type the server address, like gitlab.example.com".to_string(), true, cx);
            return;
        };
        // (Test builds with a stand-in token do not open the web page.)
        if !(cfg!(debug_assertions) && std::env::var_os("BRAID_TEST_TOKEN").is_some()) {
            cx.open_url(&format!(
                "https://{host}/-/user_settings/personal_access_tokens?name=Braid&scopes=read_api,read_repository,write_repository"
            ));
        }
        if let Some(p) = self.picker.as_mut() {
            p.stage = Stage::GitLabToken { host, error: None };
            p.seq += 1;
        }
        self.enter_filter_mode("Paste the access token", true, window, cx);
    }

    /// Enter on the token: check it with the server, then save the account.
    fn picker_submit_token(&mut self, host: String, window: &mut Window, cx: &mut Context<Self>) {
        let token = self.password_input.read(cx).text().trim().to_string();
        if token.is_empty() {
            return;
        }
        self.password_input.update(cx, |i, cx| i.set_text("", window, cx));
        let seq = self.next_seq();
        if let Some(p) = self.picker.as_mut() {
            p.stage = Stage::GitLabToken { host: host.clone(), error: None };
        }
        self.show_toast("Checking the token…".to_string(), false, cx);
        let h = host.clone();
        self.spawn_bg(
            window,
            cx,
            move || accounts::sign_in_with_token(Provider::GitLab, &h, &token),
            move |this, res, window, cx| {
                if this.picker.as_ref().map(|p| p.seq) != Some(seq) {
                    return;
                }
                match res {
                    Ok((acct, warning)) => {
                        this.show_toast(format!("Signed in as {}", acct.label()), false, cx);
                        if let Some(w) = warning {
                            this.show_toast(w, true, cx);
                        }
                        if let Some(p) = this.picker.as_mut() {
                            p.stage = Stage::Repos;
                        }
                        this.enter_filter_mode(REPO_PLACEHOLDER, false, window, cx);
                        this.cloud_load(window, cx);
                    }
                    Err(e) => {
                        if let Some(p) = this.picker.as_mut() {
                            p.stage = Stage::GitLabToken { host, error: Some(e.to_string()) };
                        }
                        cx.notify();
                    }
                }
            },
        );
    }

    fn picker_sign_in(&mut self, provider: Provider, private: bool, window: &mut Window, cx: &mut Context<Self>) {
        let attempt = accounts::begin_sign_in();
        if let Some(p) = self.picker.as_mut() {
            p.stage = Stage::SignIn { provider, code: None, error: None };
            p.seq += 1;
        }
        self.enter_filter_mode("Waiting for you to approve the code in your browser…  (Esc to cancel)", false, window, cx);
        self.spawn_bg(
            window,
            cx,
            move || accounts::start_device_flow(provider, private),
            move |this, res, window, cx| {
                if !matches!(this.picker.as_ref().map(|p| &p.stage), Some(Stage::SignIn { code: None, .. })) {
                    return;
                }
                match res {
                    Err(e) => {
                        if let Some(p) = this.picker.as_mut() {
                            p.stage = Stage::SignIn { provider, code: None, error: Some(e.to_string()) };
                        }
                        cx.notify();
                    }
                    Ok(code) => {
                        cx.open_url(&code.verification_uri);
                        cx.write_to_clipboard(ClipboardItem::new_string(code.user_code.clone()));
                        if let Some(p) = this.picker.as_mut() {
                            p.stage = Stage::SignIn { provider, code: Some(code.clone()), error: None };
                        }
                        cx.notify();
                        this.spawn_bg(
                            window,
                            cx,
                            move || accounts::finish_device_flow(provider, &code, attempt),
                            move |this, res, window, cx| {
                                if !matches!(this.picker.as_ref().map(|p| &p.stage), Some(Stage::SignIn { .. })) {
                                    return;
                                }
                                match res {
                                    Ok((acct, warning)) => {
                                        this.show_toast(format!("Signed in as {}", acct.label()), false, cx);
                                        if let Some(w) = warning {
                                            this.show_toast(w, true, cx);
                                        }
                                        if let Some(p) = this.picker.as_mut() {
                                            p.stage = Stage::Repos;
                                        }
                                        this.enter_filter_mode(REPO_PLACEHOLDER, false, window, cx);
                                        this.cloud_load(window, cx);
                                    }
                                    Err(e) if e.to_string() == "cancelled" => {}
                                    Err(e) => {
                                        if let Some(p) = this.picker.as_mut() {
                                            p.stage = Stage::SignIn { provider, code: None, error: Some(e.to_string()) };
                                        }
                                        cx.notify();
                                    }
                                }
                            },
                        );
                    }
                }
            },
        );
    }
}

fn default_selection(stage: &Stage, rows: &[Row], text: &str) -> usize {
    // In the repository list, Enter should pick the first repository, not an account action.
    if matches!(stage, Stage::Repos) {
        return rows.iter().position(|r| matches!(r.item, Item::Repo(_))).unwrap_or(0);
    }
    // In a folder listing with no filter, skip ".." so Enter goes into the first folder.
    if matches!(stage, Stage::Browse { .. }) && text.trim().is_empty() && rows.len() > 1 && matches!(rows[0].item, Item::Parent) {
        1
    } else {
        0
    }
}
