//! The "open repository" palette: pick an SSH host (or recent repo), enter a password if the
//! server asks for one, then browse remote folders with type-to-filter.

use gpui::{App, ClipboardItem, Context, Focusable, Window};

use crate::accounts::{self, Account, DeviceCode, Provider, RepoEntry};
use crate::app::{RepoEvent, RepoView};
use crate::git::Loc;
use crate::remote::{self, ConnectError, Listing};

#[derive(Clone)]
pub enum Stage {
    Hosts,
    Connecting { host: String, then: Option<Loc> },
    Password { host: String, then: Option<Loc>, error: Option<String> },
    Browse { host: String, listing: Option<Listing>, error: Option<String> },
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

const REPO_PLACEHOLDER: &str = "Search your repositories by name or description…";

pub struct Picker {
    pub stage: Stage,
    pub selected: usize,
    pub hosts: Vec<String>,
    pub recents: Vec<Loc>,
    seq: u64,
    pub cloud: Cloud,
}

#[derive(Clone)]
pub enum Item {
    Recent(Loc),
    Host(String),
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

fn parent_of(p: &str) -> String {
    let t = p.trim_end_matches('/');
    match t.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => t[..i].to_string(),
    }
}

fn join(p: &str, name: &str) -> String {
    if p.ends_with('/') { format!("{p}{name}") } else { format!("{p}/{name}") }
}

fn remote_loc(host: &str, path: &str) -> Loc {
    Loc { host: Some(host.to_string()), path: std::path::PathBuf::from(path) }
}

impl RepoView {
    pub fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.prompt = None;
        self.picker = Some(Picker {
            stage: Stage::Hosts,
            selected: 0,
            hosts: remote::ssh_config_hosts(),
            recents: remote::recent(),
            seq: 0,
            cloud: Cloud::default(),
        });
        self.enter_filter_mode("Search SSH hosts, or type user@host / a path…", false, window, cx);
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

    /// Esc: step back one stage, or close from the first one.
    pub fn picker_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.picker.as_ref().map(|p| p.stage.clone()) {
            Some(Stage::Hosts) | Some(Stage::Repos) | None => self.close_picker(window, cx),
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
                    p.seq += 1;
                }
                self.enter_filter_mode("Search SSH hosts, or type user@host / a path…", false, window, cx);
            }
        }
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
                        rows.push(row(Item::Local(text.clone()), format!("Open local folder {text}"), "this computer"));
                    }
                }
                for l in p.recents.iter().filter(|l| l.display().to_lowercase().contains(&q)) {
                    let mut r = row(Item::Recent(l.clone()), l.display(), "recent");
                    r.badge = Some("recent");
                    rows.push(r);
                }
                for h in p.hosts.iter().filter(|h| h.to_lowercase().contains(&q)) {
                    rows.push(row(Item::Host(h.clone()), h.clone(), "SSH host — browse folders"));
                }
                let looks_like_path = text.starts_with(['/', '~']) || text.contains(['/', '\\', ':']);
                if !text.is_empty() && !looks_like_path && !p.hosts.iter().any(|h| *h == text) {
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
            Stage::Browse { listing: Some(l), .. } => {
                if text.starts_with(['/', '~']) {
                    rows.push(row(Item::GoTo(text.clone()), format!("Go to {text}"), "type a path and press Enter"));
                } else {
                    if q.is_empty() && l.path != "/" {
                        rows.push(row(Item::Parent, "..", "parent folder"));
                    }
                    for d in l.dirs.iter().filter(|d| d.name.to_lowercase().contains(&q)) {
                        let mut r = row(Item::Dir { name: d.name.clone(), is_repo: d.is_repo }, d.name.clone(), "");
                        if d.is_repo {
                            r.badge = Some("git repo");
                            r.detail = "Enter to open".into();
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

    /// Enter in the filter box.
    pub fn picker_accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stage) = self.picker.as_ref().map(|p| p.stage.clone()) else { return };
        if matches!(stage, Stage::GitLabHost) {
            self.picker_gitlab_host(window, cx);
            return;
        }
        let rows = self.picker_rows(cx);
        let sel = self.picker.as_ref().map_or(0, |p| p.selected);
        let Some(r) = rows.get(sel).cloned() else { return };
        match (stage, r.item) {
            (_, Item::Recent(l)) | (_, Item::OpenLoc(l)) => {
                let host = l.host.clone().unwrap_or_default();
                self.picker_connect(host, Some(l), window, cx);
            }
            (_, Item::Host(h)) | (_, Item::Connect(h)) => self.picker_connect(h, None, window, cx),
            (_, Item::Local(path)) => {
                let p = match path.strip_prefix('~') {
                    Some(rest) => {
                        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).unwrap_or_default();
                        std::path::PathBuf::from(home).join(rest.trim_start_matches(['/', '\\']))
                    }
                    None => std::path::PathBuf::from(&path),
                };
                if p.exists() {
                    self.picker_open(Loc::local(p), window, cx);
                } else {
                    self.show_toast(format!("{} does not exist", p.display()), true, cx);
                }
            }
            (Stage::Browse { host, listing: Some(l), .. }, Item::Parent) => {
                self.picker_browse(host, parent_of(&l.path), window, cx)
            }
            (Stage::Browse { host, listing: Some(l), .. }, Item::Dir { name, is_repo }) => {
                let path = join(&l.path, &name);
                if is_repo {
                    self.picker_open(remote_loc(&host, &path), window, cx);
                } else {
                    self.picker_browse(host, path, window, cx);
                }
            }
            (Stage::Browse { host, .. }, Item::GoTo(p)) => self.picker_browse(host, p, window, cx),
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

    /// ⌘/Ctrl+Enter while browsing: open the folder being shown.
    pub fn picker_open_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.picker.as_ref().map(|p| &p.stage), Some(Stage::Repos)) {
            self.picker_clone_selected(window, cx);
            return;
        }
        if let Some(Stage::Browse { host, listing: Some(l), .. }) = self.picker.as_ref().map(|p| p.stage.clone()) {
            self.picker_open(remote_loc(&host, &l.path), window, cx);
        }
    }

    fn picker_open(&mut self, loc: Loc, window: &mut Window, cx: &mut Context<Self>) {
        remote::push_recent(&loc);
        self.close_picker(window, cx);
        cx.emit(RepoEvent::OpenInNewTab(loc));
    }

    fn next_seq(&mut self) -> u64 {
        let p = self.picker.as_mut().expect("picker open");
        p.seq += 1;
        p.seq
    }

    fn picker_connect(&mut self, host: String, then: Option<Loc>, window: &mut Window, cx: &mut Context<Self>) {
        let seq = self.next_seq();
        if let Some(p) = self.picker.as_mut() {
            p.stage = Stage::Connecting { host: host.clone(), then: then.clone() };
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
                    Ok(home) => match then {
                        Some(loc) => this.picker_open(loc, window, cx),
                        None => this.picker_browse(host, home, window, cx),
                    },
                    Err(ConnectError::NeedsPassword) => this.picker_ask_password(host, then, None, window, cx),
                    Err(ConnectError::Failed(msg)) => {
                        if msg.contains("Wrong password") {
                            this.picker_ask_password(host, then, Some(msg), window, cx);
                        } else if let Some(p) = this.picker.as_mut() {
                            p.stage = Stage::Hosts;
                            this.show_toast(format!("{host}: {msg}"), true, cx);
                            this.enter_filter_mode("Search SSH hosts, or type user@host / a path…", false, window, cx);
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

    fn picker_browse(&mut self, host: String, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let seq = self.next_seq();
        // Keep showing the previous listing (dimmed) while the next one loads.
        let prev = match self.picker.as_ref().map(|p| &p.stage) {
            Some(Stage::Browse { listing, .. }) => listing.clone(),
            _ => None,
        };
        if let Some(p) = self.picker.as_mut() {
            p.stage = Stage::Browse { host: host.clone(), listing: prev, error: None };
        }
        self.enter_filter_mode("Type to filter folders, or a path starting with / or ~", false, window, cx);
        let (h, pth) = (host.clone(), path);
        self.spawn_bg(
            window,
            cx,
            move || remote::list_dir(&h, &pth),
            move |this, res, _window, cx| {
                if this.picker.as_ref().map(|p| p.seq) != Some(seq) {
                    return;
                }
                if let Some(p) = this.picker.as_mut() {
                    match res {
                        Ok(l) => {
                            p.stage = Stage::Browse { host, listing: Some(l), error: None };
                        }
                        Err(e) => {
                            let listing = match &p.stage {
                                Stage::Browse { listing, .. } => listing.clone(),
                                _ => None,
                            };
                            p.stage = Stage::Browse { host, listing, error: Some(e) };
                        }
                    }
                }
                this.picker_filter_changed(cx);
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
            hosts: Vec::new(),
            recents: Vec::new(),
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
