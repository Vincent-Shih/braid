//! Application state and behaviour. Rendering lives in `ui.rs`.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable, PathPromptOptions, Pixels, Point,
    ScrollStrategy, Subscription, Task, UniformListScrollHandle, Window, actions,
};

use crate::git::{self, ChangedFile, Loc, CommitDetail, DiffLine, DiffTarget, GraphOrder, Op, RefKind, ResetMode, Snapshot, WIP};
use crate::conflict::{self, Choice, Segment};
use crate::find::{FindState, MatchTarget};
use crate::graph::{self, GraphRow};
use crate::input::{InputEvent, TextInput};
use crate::picker::Picker;
use crate::remote;

actions!(braid, [Quit, OpenRepo, CloneRepo, BrowseRepos, Refresh, ToggleSidebar, ToggleDetail, ToggleGraphOrder, Find, FindNext, FindPrev, DialogOk, DialogCancel, DoCommit]);

#[derive(Clone)]
pub enum PromptKind {
    NewBranch { at: String },
    NewTag { at: String },
    Stash,
    OpenRemote,
    Clone,
    Confirm { op: Op, text: String },
}

pub struct Prompt {
    pub title: String,
    pub ok_label: String,
    pub placeholder: String,
    pub kind: PromptKind,
}

#[derive(Clone)]
pub enum MenuAction {
    Run(Op),
    Prompt(PromptKind, String, String, String), // kind, title, ok label, placeholder
    Copy(String),
}

#[derive(Clone)]
pub struct MenuItem {
    pub label: String,
    pub action: Option<MenuAction>, // None = separator
}

impl MenuItem {
    pub fn new(label: impl Into<String>, action: MenuAction) -> Self {
        Self { label: label.into(), action: Some(action) }
    }
    pub fn sep() -> Self {
        Self { label: String::new(), action: None }
    }
}

pub struct Menu {
    pub pos: Point<Pixels>,
    pub items: Vec<MenuItem>,
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub gen_id: u64,
}

pub struct DiffView {
    pub target: DiffTarget,
    pub lines: Arc<Vec<DiffLine>>,
    pub loading: bool,
    pub error: Option<String>,
    pub scroll: UniformListScrollHandle,
}

/// Notifications from a repo tab to the workspace that owns it.
pub enum RepoEvent {
    /// The user asked to open another repository (local path or SSH address).
    OpenInNewTab(Loc),
    /// The user asked to open multiple repositories at once.
    OpenMany(Vec<Loc>),
}

impl gpui::EventEmitter<RepoEvent> for RepoView {}

pub struct Resolver {
    pub path: String,
    pub xy: (char, char),
    pub segments: Vec<Segment>,
    pub loading: bool,
    pub error: Option<String>,
    /// Index of the segment currently being hand-edited.
    pub editing: Option<usize>,
    /// File is not valid UTF-8 text, so it cannot be merged block by block.
    pub binary: bool,
    /// File does not exist in the worktree (e.g. deleted on one side).
    pub missing: bool,
}

pub struct RepoView {
    pub snap: Option<Arc<Snapshot>>,
    pub rows: Arc<Vec<GraphRow>>,
    pub graph_lanes: usize,
    pub graph_order: GraphOrder,
    pub selected: Option<String>,
    pub detail: Option<CommitDetail>,
    pub detail_loading: bool,
    pub diff: Option<DiffView>,
    pub resolver: Option<Resolver>,
    pub edit_input: Entity<TextInput>,

    pub list: UniformListScrollHandle,
    pub summary: Entity<TextInput>,
    pub description: Entity<TextInput>,
    pub prompt_input: Entity<TextInput>,
    pub clone_dest_input: Entity<TextInput>,
    /// The account a repository picked from the account list should be cloned with.
    pub clone_auth: Option<(String, crate::accounts::Account)>,
    /// Several repositories ticked in the account list, to be cloned together.
    pub clone_multi: Vec<crate::accounts::RepoEntry>,
    pub git_missing: bool,
    pub password_input: Entity<TextInput>,
    pub find_input: Entity<TextInput>,
    pub find: FindState,
    pub sidebar_filter_input: Entity<TextInput>,
    pub sidebar_filter: String,
    pub picker: Option<Picker>,
    pub amend: bool,
    pub push_tag_on_create: bool,
    pub prompt: Option<Prompt>,
    pub menu: Option<Menu>,
    pub toast: Option<Toast>,
    pub busy: Option<String>,
    pub collapsed: HashSet<&'static str>,
    pub sidebar_hidden: bool,
    pub sidebar_scroll: gpui::ScrollHandle,
    pub files_scroll: gpui::ScrollHandle,
    pub wip_scroll: gpui::ScrollHandle,
    pub picker_scroll: gpui::ScrollHandle,
    pub resolver_scroll: gpui::ScrollHandle,
    pub welcome_scroll: gpui::ScrollHandle,
    pub welcome_checked: Vec<Loc>,
    pub detail_hidden: bool,
    pub focus: FocusHandle,

    root: Option<Loc>,
    requested: Option<Loc>,
    pub active: bool,
    fingerprint: String,
    gen_id: u64,
    toast_gen: u64,
    _poll: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl RepoView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let summary = cx.new(|cx| TextInput::new("Summary", cx));
        let description = cx.new(|cx| TextInput::multiline("Description (optional)", 3, cx));
        let prompt_input = cx.new(|cx| TextInput::new("", cx));
        let clone_dest_input = cx.new(|cx| TextInput::new("Folder to clone into", cx));
        let password_input = cx.new(|cx| {
            let mut t = TextInput::new("Password", cx);
            t.set_mask(true, cx);
            t
        });
        let edit_input = cx.new(|cx| TextInput::multiline("Resolved text for this conflict", 5, cx));
        let find_input = cx.new(|cx| TextInput::new("Find on screen…", cx));
        let sidebar_filter_input = cx.new(|cx| TextInput::new("Filter branches…", cx));
        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(&prompt_input, window, |this, _, ev: &InputEvent, window, cx| {
            if this.picker.is_some() {
                match ev {
                    InputEvent::Submit => this.picker_accept(window, cx),
                    InputEvent::Cancel => this.picker_back(window, cx),
                    InputEvent::Changed => this.picker_filter_changed(cx),
                    InputEvent::Up => this.picker_move(-1, cx),
                    InputEvent::Down => this.picker_move(1, cx),
                    InputEvent::SubmitPrev => {}
                }
                return;
            }
            match ev {
                InputEvent::Submit => this.submit_prompt(window, cx),
                InputEvent::Cancel => this.close_prompt(window, cx),
                _ => {}
            }
        }));
        subs.push(cx.subscribe_in(&clone_dest_input, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Submit => this.submit_prompt(window, cx),
            InputEvent::Cancel => this.close_prompt(window, cx),
            _ => {}
        }));
        subs.push(cx.subscribe_in(&password_input, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Submit => this.picker_submit_password(window, cx),
            InputEvent::Cancel => this.picker_back(window, cx),
            _ => {}
        }));
        subs.push(cx.subscribe_in(&edit_input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Cancel) {
                this.cancel_edit(window, cx);
            }
        }));
        subs.push(cx.subscribe_in(&find_input, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Changed => this.find_query_changed(cx),
            InputEvent::Submit | InputEvent::Down => this.find_step(1, cx),
            InputEvent::SubmitPrev | InputEvent::Up => this.find_step(-1, cx),
            InputEvent::Cancel => this.close_find(window, cx),
        }));
        subs.push(cx.subscribe_in(&sidebar_filter_input, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Changed => {
                this.sidebar_filter = this.sidebar_filter_input.read(cx).text().trim().to_string();
                this.refresh_find(true);
                cx.notify();
            }
            InputEvent::Cancel => {
                if !this.sidebar_filter.is_empty() {
                    this.clear_sidebar_filter(window, cx);
                }
                window.focus(&this.focus, cx);
            }
            _ => {}
        }));
        for input in [&summary, &description] {
            subs.push(cx.subscribe_in(input, window, |this, _, ev: &InputEvent, _w, cx| {
                match ev {
                    InputEvent::Changed => cx.notify(),
                    InputEvent::Submit => this.focus_next_commit_field(_w, cx), // summary only; description inserts newlines
                    _ => {}
                }
            }));
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            snap: None,
            rows: Arc::new(Vec::new()),
            graph_lanes: 1,
            graph_order: GraphOrder::load(),
            selected: None,
            detail: None,
            detail_loading: false,
            diff: None,
            resolver: None,
            edit_input,
            list: UniformListScrollHandle::new(),
            summary,
            description,
            prompt_input,
            clone_dest_input,
            clone_auth: None,
            clone_multi: Vec::new(),
            git_missing: git::locate_git().is_none(),
            password_input,
            find_input,
            find: FindState::default(),
            sidebar_filter_input,
            sidebar_filter: String::new(),
            picker: None,
            amend: false,
            push_tag_on_create: load_push_tag_pref(),
            prompt: None,
            menu: None,
            toast: None,
            busy: None,
            collapsed: HashSet::new(),
            sidebar_hidden: false,
            sidebar_scroll: Default::default(),
            files_scroll: Default::default(),
            wip_scroll: Default::default(),
            picker_scroll: Default::default(),
            resolver_scroll: Default::default(),
            welcome_scroll: Default::default(),
            welcome_checked: Vec::new(),
            detail_hidden: false,
            focus,
            root: None,
            requested: None,
            active: true,
            fingerprint: String::new(),
            gen_id: 0,
            toast_gen: 0,
            _poll: None,
            _subs: subs,
        }
    }

    fn focus_next_commit_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Enter in summary moves to description; Enter in description commits.
        if self.summary.focus_handle(cx).is_focused(window) {
            let h = self.description.focus_handle(cx);
            window.focus(&h, cx);
        } else {
            self.commit(window, cx);
        }
    }

    // ───────────── background helper ─────────────

    pub(crate) fn spawn_bg<T: Send + 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let out = cx.background_executor().spawn(async move { work() }).await;
            this.update_in(cx, |this, window, cx| then(this, out, window, cx)).ok();
        })
        .detach();
    }

    // ───────────── repository loading ─────────────

    pub fn open_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Open Repositories".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let locs: Vec<Loc> = paths.into_iter().map(Loc::local).collect();
                if let Some(first) = locs.first() {
                    if let Some(parent) = first.path.parent() {
                        remote::save_local_browse_dir(parent);
                    }
                }
                if locs.len() == 1 {
                    let loc = locs.into_iter().next().unwrap();
                    this.update_in(cx, |_, _, cx| cx.emit(RepoEvent::OpenInNewTab(loc))).ok();
                } else if !locs.is_empty() {
                    this.update_in(cx, |_, _, cx| cx.emit(RepoEvent::OpenMany(locs))).ok();
                }
            }
        })
        .detach();
    }

    pub fn welcome_toggle_recent(&mut self, loc: Loc, cx: &mut Context<Self>) {
        match self.welcome_checked.iter().position(|x| *x == loc) {
            Some(i) => {
                self.welcome_checked.remove(i);
            }
            None => self.welcome_checked.push(loc),
        }
        cx.notify();
    }

    pub fn welcome_clear_checked(&mut self, cx: &mut Context<Self>) {
        self.welcome_checked.clear();
        cx.notify();
    }

    pub fn welcome_open_checked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let locs: Vec<Loc> = std::mem::take(&mut self.welcome_checked)
            .into_iter()
            .filter(|l| l.is_remote() || l.path.exists())
            .collect();
        cx.notify();
        if locs.len() == 1 {
            let loc = locs.into_iter().next().unwrap();
            self.open_recent_repo(loc, window, cx);
        } else if !locs.is_empty() {
            cx.emit(RepoEvent::OpenMany(locs));
        }
    }

    pub fn welcome_remove_recent(&mut self, loc: Loc, cx: &mut Context<Self>) {
        remote::remove_recent_repo(&loc);
        self.welcome_checked.retain(|x| *x != loc);
        cx.notify();
    }

    pub fn title(&self) -> String {
        match (&self.snap, &self.requested) {
            (Some(s), _) => s.root.name(),
            (None, Some(r)) if self.busy.is_some() => format!("{}…", r.name()),
            _ => "New Tab".into(),
        }
    }

    pub fn host(&self) -> Option<String> {
        self.snap
            .as_ref()
            .map(|s| &s.root)
            .or(self.requested.as_ref())
            .and_then(|l| l.host.as_deref())
            .map(remote::host_display_name)
    }

    pub fn loc(&self) -> Option<Loc> {
        self.snap.as_ref().map(|s| s.root.clone()).or_else(|| self.requested.clone())
    }

    /// No repository loaded (and none loading): a new tab can reuse this one.
    pub fn is_blank(&self) -> bool {
        self.snap.is_none() && self.busy.is_none()
    }

    pub fn set_active(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        let was = self.active;
        self.active = active;
        if active && !was && self.root.is_some() {
            self.graph_order = GraphOrder::load();
            self.reload(window, cx);
        }
    }

    pub fn window_title(&self) -> String {
        match &self.snap {
            Some(s) => {
                let loc = match s.root.host.as_deref() {
                    Some(h) => format!("{}:{}", remote::host_display_name(h), s.root.path.display()),
                    None => s.root.display(),
                };
                format!("{loc} — {}", s.head_branch.clone().unwrap_or_else(|| "detached HEAD".into()))
            }
            None => "Braid".into(),
        }
    }

    pub fn open_clone_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clone_auth = None;
        self.clone_multi.clear();
        self.open_prompt(
            PromptKind::Clone,
            "Clone repository".into(),
            "Clone".into(),
            "https://github.com/owner/repo.git  or  git@github.com:owner/repo.git".into(),
            window,
            cx,
        );
        let dir = remote::clone_dir().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        self.clone_dest_input.update(cx, |i, cx| i.set_text(&dir, window, cx));
    }

    pub fn browse_clone_dest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    this.update_in(cx, |this, window, cx| {
                        let text = p.to_string_lossy().to_string();
                        this.clone_dest_input.update(cx, |i, cx| i.set_text(&text, window, cx));
                        let h = this.prompt_input.focus_handle(cx);
                        window.focus(&h, cx);
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    /// Clone `url` into `<dir>/<repo name>` in the background, then open it in a new tab.
    fn start_clone(&mut self, url: String, dir: String, p: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        let again = |this: &mut Self, p: Prompt| this.prompt = Some(Prompt { kind: PromptKind::Clone, ..p });
        let name = git::repo_name_from_url(&url);
        if url.is_empty() || name.is_empty() {
            self.show_toast("Enter the address of the repository to clone".into(), true, cx);
            again(self, p);
            return;
        }
        if dir.is_empty() {
            self.show_toast("Choose a folder to clone into".into(), true, cx);
            again(self, p);
            return;
        }
        let parent = remote::expand_tilde(&dir);
        let target = parent.join(&name);
        let occupied = std::fs::read_dir(&target).map(|mut d| d.next().is_some()).unwrap_or(target.is_file());
        if occupied {
            self.show_toast(format!("{} already exists and is not empty", target.display()), true, cx);
            again(self, p);
            return;
        }
        if parent.exists() && !parent.is_dir() {
            self.show_toast(format!("{} is not a folder", parent.display()), true, cx);
            again(self, p);
            return;
        }
        remote::save_clone_dir(&parent);
        // Accounts whose token may be offered for this address: the one it was picked from, or
        // else every linked account of the matching host.
        let accounts: Vec<crate::accounts::Account> = match &self.clone_auth {
            Some((u, a)) if *u == url => vec![a.clone()],
            _ => crate::accounts::list().into_iter().filter(|a| crate::accounts::url_matches(a, &url)).collect(),
        };
        self.busy = Some(format!("Cloning {name}…"));
        cx.notify();
        self.spawn_bg(
            window,
            cx,
            move || {
                let used = git::clone_repo(&url, &target, &accounts)?;
                if let Some(a) = &used {
                    crate::accounts::remember_repo(&target, a);
                }
                Ok::<_, anyhow::Error>(target)
            },
            |this, res, _window, cx| {
                this.busy = None;
                match res {
                    Ok(path) => {
                        this.show_toast("Clone finished".into(), false, cx);
                        cx.emit(RepoEvent::OpenInNewTab(Loc::local(path)));
                    }
                    Err(e) => this.show_toast(format!("Clone failed: {e}"), true, cx),
                }
                cx.notify();
            },
        );
    }

    /// Clone every repository ticked in the account list into `<dir>/<name>`, then open them all.
    fn start_clone_many(&mut self, dir: String, p: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        let again = |this: &mut Self, p: Prompt| this.prompt = Some(Prompt { kind: PromptKind::Clone, ..p });
        if dir.is_empty() {
            self.show_toast("Choose a folder to clone into".into(), true, cx);
            again(self, p);
            return;
        }
        let parent = remote::expand_tilde(&dir);
        if parent.exists() && !parent.is_dir() {
            self.show_toast(format!("{} is not a folder", parent.display()), true, cx);
            again(self, p);
            return;
        }
        let names = clone_folder_names(&self.clone_multi);
        let jobs: Vec<(crate::accounts::RepoEntry, std::path::PathBuf)> =
            self.clone_multi.iter().cloned().zip(names.iter().map(|n| parent.join(n))).collect();
        let (todo, skipped): (Vec<_>, Vec<_>) = jobs.into_iter().partition(|(_, t)| {
            !std::fs::read_dir(t).map(|mut d| d.next().is_some()).unwrap_or(t.is_file())
        });
        if todo.is_empty() {
            self.show_toast("Every selected folder already exists and is not empty".into(), true, cx);
            again(self, p);
            return;
        }
        remote::save_clone_dir(&parent);
        let total = todo.len();
        let skipped_n = skipped.len();
        self.busy = Some(format!("Cloning {total} repositories…"));
        cx.notify();
        self.spawn_bg(
            window,
            cx,
            move || {
                let mut done = Vec::new();
                let mut failed = Vec::new();
                for (r, target) in todo {
                    match git::clone_repo(&r.https_url, &target, std::slice::from_ref(&r.account)) {
                        Ok(used) => {
                            if let Some(a) = used {
                                crate::accounts::remember_repo(&target, &a);
                            }
                            done.push(target);
                        }
                        Err(e) => failed.push(format!("{}: {}", r.full_name, e.to_string().lines().next().unwrap_or(""))),
                    }
                }
                (done, failed)
            },
            move |this, (done, failed), _window, cx| {
                this.busy = None;
                let mut msg = format!("Cloned {} of {total}", done.len());
                if skipped_n > 0 {
                    msg.push_str(&format!(", skipped {skipped_n} that already exist"));
                }
                if let Some(first) = failed.first() {
                    msg.push_str(&format!(". Failed: {first}"));
                    if failed.len() > 1 {
                        msg.push_str(&format!(" (+{} more)", failed.len() - 1));
                    }
                }
                this.show_toast(msg, !failed.is_empty(), cx);
                for path in done {
                    cx.emit(RepoEvent::OpenInNewTab(Loc::local(path)));
                }
                cx.notify();
            },
        );
    }

    pub fn open_remote_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_picker(window, cx);
    }

    #[allow(dead_code)]
    fn open_remote_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_prompt(
            PromptKind::OpenRemote,
            "Open repository by path or SSH address".into(),
            "Open".into(),
            "e.g.  user@host:/home/me/repo".into(),
            window,
            cx,
        );
    }

    pub fn open(&mut self, path: Loc, window: &mut Window, cx: &mut Context<Self>) {
        self.requested = Some(path.clone());
        self.gen_id += 1;
        let gen_id = self.gen_id;
        self.busy = Some("Opening repository".into());
        cx.notify();
        let p = path.clone();
        self.spawn_bg(window, cx, move || git::load_snapshot(&p), move |this, res, window, cx| {
            this.busy = None;
            match res {
                Ok(snap) => {
                    remote::push_recent_repo(&snap.root);
                    if !snap.root.is_remote() {
                        if let Some(parent) = snap.root.path.parent() {
                            remote::save_local_browse_dir(parent);
                        }
                    }
                    this.root = Some(snap.root.clone());
                    this.selected = None;
                    this.detail = None;
                    this.diff = None;
                    this.gen_id = gen_id;
                    this.apply(snap, window, cx);
                    this.start_polling(window, cx);
                }
                Err(e) => this.show_toast(e.to_string(), true, cx),
            }
            cx.notify();
        });
    }

    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else { return };
        self.gen_id += 1;
        let gen_id = self.gen_id;
        self.spawn_bg(
            window,
            cx,
            move || (git::load_snapshot(&root), git::fingerprint(&root)),
            move |this, (res, fp), window, cx| {
                if this.gen_id != gen_id {
                    return;
                }
                match res {
                    Ok(snap) => {
                        this.fingerprint = fp;
                        this.apply(snap, window, cx)
                    }
                    Err(e) => this.show_toast(e.to_string(), true, cx),
                }
            },
        );
    }

    pub fn set_graph_order(&mut self, order: GraphOrder, _window: &mut Window, cx: &mut Context<Self>) {
        if self.graph_order == order {
            return;
        }
        self.graph_order = order;
        order.save();
        if let Some(snap_arc) = self.snap.as_mut() {
            let snap = Arc::make_mut(snap_arc);
            graph::order_commits(&mut snap.commits, order);
            snap.rebuild_index();
            let rows = graph::layout(&snap.commits);
            self.graph_lanes = rows.iter().map(|r| r.width).max().unwrap_or(1).max(1);
            self.rows = Arc::new(rows);
            self.refresh_find(true);
        }
        cx.notify();
    }

    pub fn toggle_graph_order(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_graph_order(self.graph_order.toggle(), window, cx);
    }

    fn apply(&mut self, mut snap: Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        graph::order_commits(&mut snap.commits, self.graph_order);
        snap.rebuild_index();
        let rows = graph::layout(&snap.commits);
        self.graph_lanes = rows.iter().map(|r| r.width).max().unwrap_or(1).max(1);
        self.rows = Arc::new(rows);

        // Keep selection if it still exists, otherwise fall back.
        let keep = self.selected.as_ref().is_some_and(|h| snap.index.contains_key(h));
        if !keep {
            self.selected = None;
            self.detail = None;
        }
        // If the WIP row vanished while the diff of a working file was open, close it.
        if let Some(d) = &self.diff {
            if !matches!(d.target, DiffTarget::Commit { .. }) && snap.status.is_empty() {
                self.diff = None;
            }
        }
        if let Some(r) = &self.resolver {
            if !snap.status.iter().any(|f| f.conflicted() && f.path == r.path) {
                self.resolver = None;
            }
        }
        let title = format!(
            "{} — {}",
            snap.root.name(),
            snap.head_branch.clone().unwrap_or_else(|| "detached HEAD".into())
        );
        let _ = &title;
        let first_load = self.snap.is_none();
        self.snap = Some(Arc::new(snap));
        if first_load || !keep {
            // Select the most relevant row: WIP if present, else HEAD.
            let target = self.snap.as_ref().and_then(|s| {
                s.commits
                    .first()
                    .filter(|c| c.is_wip())
                    .map(|c| c.hash.clone())
                    .or_else(|| s.head_hash.clone())
            });
            if let Some(h) = target {
                self.select(h, false, window, cx);
            }
        } else if let Some(h) = self.selected.clone() {
            if h != WIP {
                self.load_detail(h, window, cx);
            }
        }
        self.refresh_find(true);
        cx.notify();
    }

    fn start_polling(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._poll = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                let remote = this.read_with(cx, |t, _| t.root.as_ref().is_some_and(|r| r.is_remote())).unwrap_or(false);
                cx.background_executor().timer(Duration::from_millis(if remote { 8000 } else { 2500 })).await;
                let Ok(Some(root)) = this.read_with(cx, |t, _| t.root.clone().filter(|_| t.busy.is_none() && t.active)) else {
                    continue;
                };
                let fp = cx.background_executor().spawn(async move { git::fingerprint(&root) }).await;
                let changed = this
                    .update_in(cx, |t, window, cx| {
                        if !t.fingerprint.is_empty() && t.fingerprint != fp && t.busy.is_none() {
                            t.reload(window, cx);
                            true
                        } else {
                            if t.fingerprint.is_empty() {
                                t.fingerprint = fp;
                            }
                            false
                        }
                    })
                    .unwrap_or(false);
                let _ = changed;
            }
        }));
    }

    // ───────────── selection / details / diffs ─────────────

    pub fn select(&mut self, hash: String, scroll: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.diff = None;
        self.resolver = None;
        self.detail = None;
        if scroll {
            if let Some(ix) = self.snap.as_ref().and_then(|s| s.index.get(&hash).copied()) {
                self.list.scroll_to_item(ix, ScrollStrategy::Center);
            }
        }
        self.selected = Some(hash.clone());
        if hash != WIP {
            self.load_detail(hash, window, cx);
        }
        self.refresh_find(true);
        cx.notify();
    }

    fn load_detail(&mut self, hash: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else { return };
        self.detail_loading = true;
        let h = hash.clone();
        self.spawn_bg(window, cx, move || git::commit_detail(&root, &h), move |this, res, _w, cx| {
            if this.selected.as_deref() != Some(hash.as_str()) {
                return;
            }
            this.detail_loading = false;
            match res {
                Ok(d) => this.detail = Some(d),
                Err(e) => this.show_toast(e.to_string(), true, cx),
            }
            this.refresh_find(true);
            cx.notify();
        });
    }

    pub fn show_diff(&mut self, target: DiffTarget, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else { return };
        self.diff = Some(DiffView {
            target: target.clone(),
            lines: Arc::new(Vec::new()),
            loading: true,
            error: None,
            scroll: UniformListScrollHandle::new(),
        });
        self.refresh_find(true);
        cx.notify();
        let t = target.clone();
        self.spawn_bg(window, cx, move || git::load_diff(&root, &t), move |this, res, _w, cx| {
            if let Some(d) = this.diff.as_mut() {
                if d.target == target {
                    d.loading = false;
                    match res {
                        Ok(lines) => d.lines = Arc::new(lines),
                        Err(e) => d.error = Some(e.to_string()),
                    }
                    this.refresh_find(true);
                    cx.notify();
                }
            }
        });
    }

    pub fn close_diff(&mut self, cx: &mut Context<Self>) {
        self.diff = None;
        self.refresh_find(true);
        cx.notify();
    }

    // ───────────── find on screen ─────────────

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.snap.is_none() {
            return;
        }
        self.menu = None;
        self.find.open = true;
        self.find.query = self.find_input.read(cx).text().to_string();
        self.find_input.update(cx, |i, cx| i.select_all_text(window, cx));
        let h = self.find_input.focus_handle(cx);
        window.focus(&h, cx);
        self.refresh_find(true);
        self.scroll_to_find_match();
        cx.notify();
    }

    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.open {
            return;
        }
        self.find.open = false;
        self.find.matches.clear();
        self.find.active = 0;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn toggle_find_case(&mut self, cx: &mut Context<Self>) {
        self.find.case_sensitive = !self.find.case_sensitive;
        self.refresh_find(false);
        self.scroll_to_find_match();
        cx.notify();
    }

    pub fn find_query_changed(&mut self, cx: &mut Context<Self>) {
        self.find.query = self.find_input.read(cx).text().to_string();
        if self.find.open {
            self.refresh_find(false);
            self.scroll_to_find_match();
            cx.notify();
        }
    }

    pub fn find_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.find.open || self.find.query.is_empty() {
            return;
        }
        if self.find.step(delta).is_some() {
            self.scroll_to_find_match();
            cx.notify();
        }
    }

    pub fn clear_sidebar_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_filter.clear();
        self.sidebar_filter_input.update(cx, |i, cx| i.set_text("", window, cx));
        self.refresh_find(true);
        cx.notify();
    }

    pub fn refresh_find(&mut self, preserve_current: bool) {
        if !self.find.open {
            return;
        }
        self.find.refresh(
            self.snap.as_deref(),
            self.selected.as_deref(),
            self.detail.as_ref(),
            self.diff.as_ref(),
            self.resolver.as_ref(),
            self.sidebar_hidden,
            &self.sidebar_filter,
            self.detail_hidden,
            preserve_current,
        );
    }

    fn scroll_to_find_match(&mut self) {
        let Some(target) = self.find.current().map(|m| m.target.clone()) else {
            return;
        };
        match target {
            MatchTarget::DiffLine(i) => {
                if let Some(d) = &self.diff {
                    d.scroll.scroll_to_item(i, ScrollStrategy::Center);
                }
            }
            MatchTarget::CommitRef { row, .. }
            | MatchTarget::CommitSubject(row)
            | MatchTarget::CommitAuthor(row)
            | MatchTarget::CommitDate(row)
            | MatchTarget::CommitSha(row) => {
                self.list.scroll_to_item(row, ScrollStrategy::Center);
            }
            MatchTarget::ResolverText { seg, .. }
            | MatchTarget::ResolverOurs { seg, .. }
            | MatchTarget::ResolverTheirs { seg, .. }
            | MatchTarget::ResolverResult { seg, .. } => {
                self.resolver_scroll.scroll_to_item(seg);
            }
            MatchTarget::DetailFile(i) => {
                self.files_scroll.scroll_to_item(i);
            }
            MatchTarget::WipConflicted(i) | MatchTarget::WipUnstaged(i) | MatchTarget::WipStaged(i) => {
                let Some(snap) = &self.snap else { return };
                let cf_len = snap.status.iter().filter(|f| f.conflicted()).count();
                let un_len = snap.status.iter().filter(|f| f.unstaged() && !f.conflicted()).count();
                let child_ix = match target {
                    MatchTarget::WipConflicted(_) => 1 + i,
                    MatchTarget::WipUnstaged(_) => (if cf_len > 0 { 1 + cf_len } else { 0 }) + 1 + i,
                    MatchTarget::WipStaged(_) => (if cf_len > 0 { 1 + cf_len } else { 0 }) + 1 + un_len + 1 + i,
                    _ => unreachable!(),
                };
                self.wip_scroll.scroll_to_item(child_ix);
            }
            MatchTarget::LocalBranch(i)
            | MatchTarget::RemoteBranch(i)
            | MatchTarget::Tag(i)
            | MatchTarget::Stash(i) => {
                let Some(snap) = &self.snap else { return };
                let filter = self.sidebar_filter.as_str();
                let filtering = !filter.is_empty();
                let matches = |s: &str| !filtering || !crate::find::find_ranges(s, filter, false).is_empty();
                let local_ix: Vec<usize> = snap.local.iter().enumerate().filter(|(_, b)| matches(&b.name)).map(|(idx, _)| idx).collect();
                let remote_ix: Vec<usize> = snap.remote.iter().enumerate().filter(|(_, b)| matches(&b.name)).map(|(idx, _)| idx).collect();
                let tag_ix: Vec<usize> = snap.tags.iter().enumerate().filter(|(_, t)| matches(&t.name)).map(|(idx, _)| idx).collect();
                let stash_ix: Vec<usize> = snap.stashes.iter().enumerate().filter(|(_, s)| matches(&s.message)).map(|(idx, _)| idx).collect();

                let expanded = |key: &str, count: usize, collapsed: &HashSet<&'static str>| {
                    if filtering { count > 0 } else { !collapsed.contains(key) }
                };

                let child_ix = match target {
                    MatchTarget::LocalBranch(_) => {
                        self.collapsed.remove("sec-local");
                        local_ix.iter().position(|&idx| idx == i).map(|p| 1 + p)
                    }
                    MatchTarget::RemoteBranch(_) => {
                        self.collapsed.remove("sec-remote");
                        let before = 1 + if expanded("sec-local", local_ix.len(), &self.collapsed) { local_ix.len() } else { 0 };
                        remote_ix.iter().position(|&idx| idx == i).map(|p| before + 1 + p)
                    }
                    MatchTarget::Tag(_) => {
                        self.collapsed.remove("sec-tags");
                        let before = 1
                            + if expanded("sec-local", local_ix.len(), &self.collapsed) { local_ix.len() } else { 0 }
                            + 1
                            + if expanded("sec-remote", remote_ix.len(), &self.collapsed) { remote_ix.len() } else { 0 };
                        tag_ix.iter().position(|&idx| idx == i).map(|p| before + 1 + p)
                    }
                    MatchTarget::Stash(_) => {
                        self.collapsed.remove("sec-stash");
                        let before = 1
                            + if expanded("sec-local", local_ix.len(), &self.collapsed) { local_ix.len() } else { 0 }
                            + 1
                            + if expanded("sec-remote", remote_ix.len(), &self.collapsed) { remote_ix.len() } else { 0 }
                            + 1
                            + if expanded("sec-tags", tag_ix.len(), &self.collapsed) { tag_ix.len() } else { 0 };
                        stash_ix.iter().position(|&idx| idx == i).map(|p| before + 1 + p)
                    }
                    _ => unreachable!(),
                };
                if let Some(ix) = child_ix {
                    self.sidebar_scroll.scroll_to_item(ix);
                }
            }
            MatchTarget::DiffHeader
            | MatchTarget::ResolverHeader
            | MatchTarget::DetailSubject
            | MatchTarget::DetailBody
            | MatchTarget::DetailAuthor
            | MatchTarget::DetailSha
            | MatchTarget::DetailParent(_) => {}
        }
    }

    pub fn commit_files(&self) -> &[ChangedFile] {
        self.detail.as_ref().map(|d| d.files.as_slice()).unwrap_or(&[])
    }

    // ───────────── toast ─────────────

    pub fn show_toast(&mut self, text: String, error: bool, cx: &mut Context<Self>) {
        self.toast_gen += 1;
        let gen_id = self.toast_gen;
        self.toast = Some(Toast { text, error, gen_id });
        if !error {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                this.update(cx, |t, cx| {
                    if t.toast.as_ref().is_some_and(|x| x.gen_id == gen_id) {
                        t.toast = None;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    // ───────────── operations ─────────────

    /// Entry point for UI actions: destructive operations ask for confirmation first.
    pub fn request_op(&mut self, op: Op, window: &mut Window, cx: &mut Context<Self>) {
        if op.is_destructive() {
            let text = match &op {
                Op::Reset { hash, mode: ResetMode::Hard } => format!(
                    "Hard reset to {}? All uncommitted changes will be lost.",
                    &hash[..hash.len().min(7)]
                ),
                Op::Discard { path, .. } => format!("Discard all changes in {path}? This cannot be undone."),
                Op::DeleteBranch { name, .. } => format!("Delete branch {name}? Unmerged commits may be lost."),
                Op::DeleteRemoteBranch { remote, name } => format!("Delete {name} from {remote}? This affects the remote repository."),
                Op::StashDrop(n) => format!("Drop {n}? This cannot be undone."),
                Op::Abort(s) => format!("Abort the {} in progress?", s.label().to_lowercase()),
                _ => format!("{}?", op.label()),
            };
            let kind = PromptKind::Confirm { op: match op {
                Op::DeleteBranch { name, .. } => Op::DeleteBranch { name, force: true },
                other => other,
            }, text };
            self.open_prompt(kind, "Are you sure?".into(), "Confirm".into(), String::new(), window, cx);
        } else {
            self.exec_op(op, window, cx);
        }
    }

    pub fn exec_op(&mut self, op: Op, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else { return };
        if self.busy.is_some() {
            return;
        }
        let label = op.label();
        self.busy = Some(label.clone());
        self.toast = None;
        cx.notify();
        let is_commit = matches!(op, Op::Commit { .. });
        self.spawn_bg(window, cx, move || op.execute(&root), move |this, res, window, cx| {
            this.busy = None;
            match res {
                Ok(_) => {
                    this.show_toast(format!("{label} — done"), false, cx);
                    if is_commit {
                        this.summary.update(cx, |i, cx| i.set_text("", window, cx));
                        this.description.update(cx, |i, cx| i.set_text("", window, cx));
                        this.amend = false;
                    }
                }
                Err(e) => this.show_toast(e.to_string(), true, cx),
            }
            this.reload(window, cx);
        });
    }

    pub fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snap) = self.snap.clone() else { return };
        let summary = self.summary.read(cx).text().trim().to_string();
        let description = self.description.read(cx).text().trim().to_string();
        let has_staged = snap.status.iter().any(|f| f.staged());
        if !self.amend && !has_staged {
            self.show_toast("Nothing staged to commit".into(), true, cx);
            return;
        }
        if summary.is_empty() && !self.amend {
            self.show_toast("Enter a commit summary".into(), true, cx);
            return;
        }
        self.exec_op(Op::Commit { summary, description, amend: self.amend }, window, cx);
    }

    pub fn toggle_amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.amend = !self.amend;
        if self.amend && self.summary.read(cx).is_empty() {
            // Prefill with the last commit message for convenience.
            if let Some(snap) = &self.snap {
                if let Some(c) = snap.commits.iter().find(|c| !c.is_wip()) {
                    let subj = c.subject.clone();
                    self.summary.update(cx, |i, cx| i.set_text(&subj, window, cx));
                }
            }
        }
        cx.notify();
    }

    pub fn fetch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.exec_op(Op::Fetch, window, cx);
    }

    pub fn pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.exec_op(Op::Pull, window, cx);
    }

    pub fn push(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snap) = self.snap.clone() else { return };
        let Some(branch) = snap.head_branch.clone() else {
            self.show_toast("Cannot push from a detached HEAD".into(), true, cx);
            return;
        };
        self.push_branch(&snap, branch, window, cx);
    }

    pub fn push_branch(&mut self, snap: &Snapshot, branch: String, window: &mut Window, cx: &mut Context<Self>) {
        let upstream = snap.local.iter().find(|b| b.name == branch).and_then(|b| b.upstream.clone());
        let op = match upstream {
            Some(u) => {
                let remote = u.split('/').next().unwrap_or("origin").to_string();
                Op::Push { remote, branch, set_upstream: false }
            }
            None => {
                let Some(remote) = snap
                    .remotes
                    .iter()
                    .find(|r| r.as_str() == "origin")
                    .or(snap.remotes.first())
                    .cloned()
                else {
                    self.show_toast("No remote configured".into(), true, cx);
                    return;
                };
                Op::Push { remote, branch, set_upstream: true }
            }
        };
        self.exec_op(op, window, cx);
    }

    pub fn checkout_remote(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snap) = self.snap.clone() else { return };
        let local = name.split_once('/').map(|(_, b)| b.to_string()).unwrap_or_else(|| name.clone());
        if snap.local.iter().any(|b| b.name == local) {
            self.exec_op(Op::Switch(local), window, cx);
        } else {
            self.exec_op(Op::CheckoutRemote(name), window, cx);
        }
    }

    pub fn stash_quick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.snap.as_ref().is_some_and(|s| s.status.is_empty()) {
            self.show_toast("No local changes to stash".into(), true, cx);
            return;
        }
        self.open_prompt(PromptKind::Stash, "Stash changes".into(), "Stash".into(), "Message (optional)".into(), window, cx);
    }

    pub fn pop_stash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.snap.as_ref().and_then(|s| s.stashes.first()).map(|s| s.name.clone()) {
            Some(n) => self.exec_op(Op::StashPop(n), window, cx),
            None => self.show_toast("No stashes".into(), true, cx),
        }
    }

    pub fn new_branch_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.selected.clone().filter(|h| h != WIP).or_else(|| self.snap.as_ref().and_then(|s| s.head_hash.clone()));
        match at {
            Some(at) => self.open_prompt(PromptKind::NewBranch { at }, "Create branch".into(), "Create".into(), "Branch name".into(), window, cx),
            None => self.show_toast("Repository has no commits yet".into(), true, cx),
        }
    }

    // ───────────── prompt & menu ─────────────

    pub fn open_prompt(&mut self, kind: PromptKind, title: String, ok_label: String, placeholder: String, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let needs_input = !matches!(kind, PromptKind::Confirm { .. });
        self.prompt = Some(Prompt { title, ok_label, placeholder, kind });
        let hint = self.prompt.as_ref().map(|p| p.placeholder.clone()).unwrap_or_default();
        self.prompt_input.update(cx, |i, cx| {
            i.set_placeholder(&hint, cx);
            i.set_text("", window, cx);
        });
        if needs_input {
            let h = self.prompt_input.focus_handle(cx);
            window.focus(&h, cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub fn close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn submit_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.prompt.take() else { return };
        let text = self.prompt_input.read(cx).text().trim().to_string();
        window.focus(&self.focus, cx);
        match p.kind {
            PromptKind::NewBranch { at } => {
                if text.is_empty() {
                    self.prompt = Some(Prompt { kind: PromptKind::NewBranch { at }, ..p });
                    return;
                }
                self.exec_op(Op::CreateBranch { name: text, at }, window, cx)
            }
            PromptKind::NewTag { at } => {
                if text.is_empty() {
                    self.prompt = Some(Prompt { kind: PromptKind::NewTag { at }, ..p });
                    return;
                }
                let push_remote = if self.push_tag_on_create {
                    self.snap.as_ref().and_then(|s| s.remotes.first().cloned())
                } else {
                    None
                };
                self.exec_op(Op::CreateTag { name: text, at, push_remote }, window, cx)
            }
            PromptKind::Stash => self.exec_op(Op::StashPush(text), window, cx),
            PromptKind::OpenRemote => {
                if text.is_empty() {
                    self.prompt = Some(Prompt { kind: PromptKind::OpenRemote, ..p });
                    return;
                }
                let mut loc = Loc::parse(&text);
                if !loc.is_remote() {
                    // Local path: expand a leading ~ and check it exists.
                    if let Some(rest) = text.strip_prefix('~') {
                        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
                            loc = Loc::local(std::path::PathBuf::from(home).join(rest.trim_start_matches(['/', '\\'])));
                        }
                    }
                    if !loc.path.exists() {
                        self.show_toast(format!("{} does not exist", loc.path.display()), true, cx);
                        self.prompt = Some(Prompt { kind: PromptKind::OpenRemote, ..p });
                        return;
                    }
                }
                cx.emit(RepoEvent::OpenInNewTab(loc));
            }
            PromptKind::Clone => {
                let dir = crate::picker::halfwidth(self.clone_dest_input.read(cx).text().trim());
                if !self.clone_multi.is_empty() {
                    self.start_clone_many(dir, p, window, cx);
                    return;
                }
                self.start_clone(crate::picker::halfwidth(&text), dir, p, window, cx);
            }
            PromptKind::Confirm { op, .. } => self.exec_op(op, window, cx),
        }
        cx.notify();
    }

    pub fn toggle_push_tag_on_create(&mut self, cx: &mut Context<Self>) {
        self.push_tag_on_create = !self.push_tag_on_create;
        save_push_tag_pref(self.push_tag_on_create);
        cx.notify();
    }

    pub fn open_menu(&mut self, pos: Point<Pixels>, items: Vec<MenuItem>, cx: &mut Context<Self>) {
        self.menu = Some(Menu { pos, items });
        cx.notify();
    }

    pub fn run_menu_action(&mut self, action: MenuAction, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        match action {
            MenuAction::Run(op) => self.request_op(op, window, cx),
            MenuAction::Prompt(kind, title, ok, ph) => self.open_prompt(kind, title, ok, ph, window, cx),
            MenuAction::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.show_toast("Copied to clipboard".into(), false, cx);
            }
        }
        cx.notify();
    }

    pub fn dialog_ok(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() {
            self.submit_prompt(window, cx);
        }
    }

    pub fn dialog_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some() {
            self.picker_back(window, cx);
        } else if self.prompt.is_some() {
            self.close_prompt(window, cx);
        } else if self.menu.is_some() {
            self.menu = None;
            cx.notify();
        } else if self.find.open {
            self.close_find(window, cx);
        } else if self.resolver.as_ref().is_some_and(|r| r.editing.is_some()) {
            self.cancel_edit(window, cx);
        } else if self.resolver.is_some() {
            self.resolver = None;
            self.refresh_find(true);
            cx.notify();
        } else if self.diff.is_some() {
            self.diff = None;
            self.refresh_find(true);
            cx.notify();
        }
    }

    // ───────────── conflict resolver ─────────────

    pub fn open_resolver(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else { return };
        let xy = self
            .snap
            .as_ref()
            .and_then(|s| s.status.iter().find(|f| f.path == path))
            .map(|f| (f.x, f.y))
            .unwrap_or(('U', 'U'));
        self.diff = None;
        self.resolver = Some(Resolver {
            path: path.clone(),
            xy,
            segments: Vec::new(),
            loading: true,
            error: None,
            editing: None,
            binary: false,
            missing: false,
        });
        self.refresh_find(true);
        cx.notify();
        let p = path.clone();
        self.spawn_bg(window, cx, move || git::read_file(&root, &p), move |this, res, _w, cx| {
            let Some(r) = this.resolver.as_mut().filter(|r| r.path == path) else { return };
            r.loading = false;
            match res {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) => r.segments = conflict::parse(&text),
                    Err(_) => r.binary = true,
                },
                Err(_) => r.missing = true,
            }
            this.refresh_find(true);
            cx.notify();
        });
    }

    pub fn set_choice(&mut self, ix: usize, choice: Choice, cx: &mut Context<Self>) {
        if let Some(r) = self.resolver.as_mut() {
            if let Some(Segment::Conflict(c)) = r.segments.get_mut(ix) {
                c.choice = choice;
            }
            r.editing = None;
        }
        self.refresh_find(true);
        cx.notify();
    }

    pub fn start_edit(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.resolver.as_mut() else { return };
        let Some(Segment::Conflict(c)) = r.segments.get(ix) else { return };
        let initial = c.resolved_text().unwrap_or_else(|| {
            let mut s = c.ours.concat();
            if !s.is_empty() && !s.ends_with('\n') {
                s.push('\n');
            }
            s + &c.theirs.concat()
        });
        r.editing = Some(ix);
        // Show the text without its final newline so the cursor lands on the last line.
        let shown = initial.strip_suffix('\n').unwrap_or(&initial).to_string();
        self.edit_input.update(cx, |i, cx| i.set_text(&shown, window, cx));
        let h = self.edit_input.focus_handle(cx);
        window.focus(&h, cx);
        self.refresh_find(true);
        cx.notify();
    }

    pub fn apply_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.edit_input.read(cx).text().to_string();
        if let Some(r) = self.resolver.as_mut() {
            if let Some(ix) = r.editing.take() {
                if let Some(Segment::Conflict(c)) = r.segments.get_mut(ix) {
                    c.choice = Choice::Custom(text);
                }
            }
        }
        window.focus(&self.focus, cx);
        self.refresh_find(true);
        cx.notify();
    }

    pub fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.resolver.as_mut() {
            r.editing = None;
        }
        window.focus(&self.focus, cx);
        self.refresh_find(true);
        cx.notify();
    }

    pub fn save_resolver(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.resolver else { return };
        match conflict::render(&r.segments) {
            Some(content) => {
                let op = Op::WriteResolved { path: r.path.clone(), content };
                self.resolver = None;
                self.refresh_find(true);
                self.exec_op(op, window, cx);
            }
            None => self.show_toast("Resolve every conflict before saving".into(), true, cx),
        }
    }

    pub fn resolver_op(&mut self, op: Op, window: &mut Window, cx: &mut Context<Self>) {
        self.resolver = None;
        self.refresh_find(true);
        self.exec_op(op, window, cx);
    }

    // ───────────── context menus ─────────────

    pub fn commit_menu(&self, hash: &str) -> Vec<MenuItem> {
        let Some(snap) = &self.snap else { return vec![] };
        let Some(c) = snap.commit(hash) else { return vec![] };
        if c.is_wip() {
            let mut v = vec![MenuItem::new("Stash changes…", MenuAction::Prompt(PromptKind::Stash, "Stash changes".into(), "Stash".into(), "Message (optional)".into()))];
            if !snap.status.is_empty() {
                v.insert(0, MenuItem::new("Stage all changes", MenuAction::Run(Op::StageAll)));
            }
            return v;
        }
        let h = c.hash.clone();
        let merge = c.parents.len() > 1;
        let cur = snap.head_branch.clone();
        let mut v = vec![
            MenuItem::new("Checkout this commit (detached)", MenuAction::Run(Op::CheckoutDetached(h.clone()))),
            MenuItem::new("Create branch here…", MenuAction::Prompt(PromptKind::NewBranch { at: h.clone() }, "Create branch".into(), "Create".into(), "Branch name".into())),
            MenuItem::new("Create tag here…", MenuAction::Prompt(PromptKind::NewTag { at: h.clone() }, "Create tag".into(), "Create".into(), "Tag name".into())),
        ];
        if let Some(remote) = snap.remotes.first() {
            for r in c.refs.iter().filter(|r| r.kind == RefKind::Tag) {
                v.push(MenuItem::new(
                    format!("Push tag {}", r.name),
                    MenuAction::Run(Op::PushTag { remote: remote.clone(), name: r.name.clone() }),
                ));
            }
        }
        v.extend([
            MenuItem::sep(),
            MenuItem::new("Cherry-pick commit", MenuAction::Run(Op::CherryPick { hash: h.clone(), merge })),
            MenuItem::new("Revert commit", MenuAction::Run(Op::Revert { hash: h.clone(), merge })),
            MenuItem::new(
                format!("Merge into {}", cur.clone().unwrap_or_else(|| "HEAD".into())),
                MenuAction::Run(Op::Merge(h.clone())),
            ),
            MenuItem::sep(),
        ]);
        let target = cur.unwrap_or_else(|| "HEAD".into());
        v.push(MenuItem::new(format!("Reset {target} to here — soft"), MenuAction::Run(Op::Reset { hash: h.clone(), mode: ResetMode::Soft })));
        v.push(MenuItem::new(format!("Reset {target} to here — mixed"), MenuAction::Run(Op::Reset { hash: h.clone(), mode: ResetMode::Mixed })));
        v.push(MenuItem::new(format!("Reset {target} to here — hard"), MenuAction::Run(Op::Reset { hash: h.clone(), mode: ResetMode::Hard })));
        v.push(MenuItem::sep());
        v.push(MenuItem::new("Copy commit SHA", MenuAction::Copy(h)));
        v
    }

    pub fn local_branch_menu(&self, name: &str) -> Vec<MenuItem> {
        let Some(snap) = &self.snap else { return vec![] };
        let is_current = snap.head_branch.as_deref() == Some(name);
        let cur = snap.head_branch.clone().unwrap_or_else(|| "HEAD".into());
        let mut v = Vec::new();
        if !is_current {
            v.push(MenuItem::new("Checkout", MenuAction::Run(Op::Switch(name.into()))));
            v.push(MenuItem::new(format!("Merge {name} into {cur}"), MenuAction::Run(Op::Merge(name.into()))));
            v.push(MenuItem::new(format!("Rebase {cur} onto {name}"), MenuAction::Run(Op::Rebase(name.into()))));
            v.push(MenuItem::sep());
        }
        if let Some(remote) = snap.remotes.first() {
            let has_up = snap.local.iter().find(|b| b.name == name).is_some_and(|b| b.upstream.is_some());
            let r = snap.local.iter().find(|b| b.name == name).and_then(|b| b.upstream.as_ref()).and_then(|u| u.split('/').next()).unwrap_or(remote).to_string();
            v.push(MenuItem::new("Push", MenuAction::Run(Op::Push { remote: r, branch: name.into(), set_upstream: !has_up })));
        }
        if !is_current {
            v.push(MenuItem::new("Delete branch", MenuAction::Run(Op::DeleteBranch { name: name.into(), force: false })));
        }
        v.push(MenuItem::sep());
        v.push(MenuItem::new("Copy branch name", MenuAction::Copy(name.into())));
        v
    }

    pub fn remote_branch_menu(&self, name: &str) -> Vec<MenuItem> {
        let Some(snap) = &self.snap else { return vec![] };
        let cur = snap.head_branch.clone().unwrap_or_else(|| "HEAD".into());
        let (remote, short) = name.split_once('/').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or_default();
        vec![
            MenuItem::new("Checkout (track remote branch)", MenuAction::Run(Op::CheckoutRemote(name.into()))),
            MenuItem::new(format!("Merge {name} into {cur}"), MenuAction::Run(Op::Merge(name.into()))),
            MenuItem::sep(),
            MenuItem::new("Delete remote branch", MenuAction::Run(Op::DeleteRemoteBranch { remote, name: short })),
            MenuItem::new("Copy branch name", MenuAction::Copy(name.into())),
        ]
    }

    pub fn tag_menu(&self, name: &str, hash: &str) -> Vec<MenuItem> {
        let remote = self.snap.as_ref().and_then(|s| s.remotes.first().cloned());
        let mut v = vec![MenuItem::new("Checkout (detached)", MenuAction::Run(Op::CheckoutDetached(hash.into())))];
        if let Some(remote) = remote {
            v.push(MenuItem::new("Push tag", MenuAction::Run(Op::PushTag { remote, name: name.into() })));
        }
        v.push(MenuItem::new("Delete tag", MenuAction::Run(Op::DeleteTag(name.into()))));
        v.push(MenuItem::sep());
        v.push(MenuItem::new("Copy tag name", MenuAction::Copy(name.into())));
        v
    }

    pub fn stash_menu(&self, name: &str) -> Vec<MenuItem> {
        vec![
            MenuItem::new("Apply stash", MenuAction::Run(Op::StashApply(name.into()))),
            MenuItem::new("Pop stash", MenuAction::Run(Op::StashPop(name.into()))),
            MenuItem::new("Drop stash", MenuAction::Run(Op::StashDrop(name.into()))),
        ]
    }
}

fn load_push_tag_pref() -> bool {
    remote::config_dir()
        .map(|d| d.join("push_tag_on_create"))
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|s| s.trim() != "0")
        .unwrap_or(true)
}

fn save_push_tag_pref(push: bool) {
    if let Some(d) = remote::config_dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("push_tag_on_create"), if push { "1\n" } else { "0\n" });
    }
}

pub fn init_actions(cx: &mut App) {
    use gpui::KeyBinding;
    cx.bind_keys([
        KeyBinding::new(modk!("q"), Quit, None),
        KeyBinding::new(modk!("o"), OpenRepo, None),
        KeyBinding::new(modk!("shift-o"), CloneRepo, None),
        KeyBinding::new(modk!("r"), Refresh, None),
        KeyBinding::new(modk!("b"), ToggleSidebar, None),
        KeyBinding::new(modk!("shift-b"), ToggleDetail, None),
        KeyBinding::new(modk!("f"), Find, None),
        KeyBinding::new(modk!("g"), FindNext, None),
        KeyBinding::new(modk!("shift-g"), FindPrev, None),
        KeyBinding::new("f3", FindNext, None),
        KeyBinding::new("shift-f3", FindPrev, None),
        KeyBinding::new(modk!("enter"), DoCommit, None),
        KeyBinding::new("enter", DialogOk, Some("Root")),
        KeyBinding::new("escape", DialogCancel, Some("Root")),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
}

/// Folder names for a batch of repositories: the repository name, or `owner-name` when two
/// selected repositories share a name.
pub fn clone_folder_names(repos: &[crate::accounts::RepoEntry]) -> Vec<String> {
    let base = |r: &crate::accounts::RepoEntry| r.full_name.rsplit('/').next().unwrap_or(&r.full_name).to_string();
    repos
        .iter()
        .map(|r| {
            let n = base(r);
            if repos.iter().filter(|o| base(o) == n).count() > 1 { r.full_name.replace('/', "-") } else { n }
        })
        .collect()
}

#[cfg(test)]
mod clone_name_tests {
    use super::clone_folder_names;
    use crate::accounts::{Account, Provider, RepoEntry};

    fn repo(full: &str) -> RepoEntry {
        RepoEntry {
            account: Account::new(Provider::GitHub, "github.com", "me"),
            full_name: full.into(),
            https_url: String::new(),
            ssh_url: String::new(),
            private: false,
            description: String::new(),
            pushed: String::new(),
        }
    }

    #[test]
    fn same_names_get_the_owner_prefix() {
        let r = [repo("a/api"), repo("b/api"), repo("a/web")];
        assert_eq!(clone_folder_names(&r), ["a-api", "b-api", "web"]);
    }
}
