//! The "open repository" palette: pick an SSH host (or recent repo), enter a password if the
//! server asks for one, then browse remote folders with type-to-filter.

use gpui::{App, AppContext, Context, Focusable, Window};

use crate::app::{RepoEvent, RepoView};
use crate::git::Loc;
use crate::remote::{self, ConnectError, Listing};

#[derive(Clone)]
pub enum Stage {
    Hosts,
    Connecting { host: String, then: Option<Loc> },
    Password { host: String, then: Option<Loc>, error: Option<String> },
    Browse { host: String, listing: Option<Listing>, error: Option<String> },
}

pub struct Picker {
    pub stage: Stage,
    pub selected: usize,
    pub hosts: Vec<String>,
    pub recents: Vec<Loc>,
    seq: u64,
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
            Some(Stage::Hosts) | None => self.close_picker(window, cx),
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
            _ => {}
        }
    }

    /// ⌘/Ctrl+Enter while browsing: open the folder being shown.
    pub fn picker_open_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

fn default_selection(stage: &Stage, rows: &[Row], text: &str) -> usize {
    // In a folder listing with no filter, skip ".." so Enter goes into the first folder.
    if matches!(stage, Stage::Browse { .. }) && text.trim().is_empty() && rows.len() > 1 && matches!(rows[0].item, Item::Parent) {
        1
    } else {
        0
    }
}
