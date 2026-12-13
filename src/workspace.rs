//! Window-level container: a strip of repository tabs, each backed by its own `RepoView`.
//! Local and SSH repositories can be open side by side.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::*;

use crate::app::{RepoEvent, RepoView};
use crate::git::Loc;
use crate::theme;
use crate::ui::{button, primary_button};
use crate::updater;

actions!(workspace, [NewTab, CloseTab, NextTab, PrevTab, CheckForUpdates]);

/// What the strip under the tabs is showing about updates.
enum UpdateState {
    Idle,
    /// A short message ("up to date", an error); dismissable.
    Note { text: String, error: bool },
    Available(updater::Release),
    /// Installed by something else (Homebrew, a Linux package): show what to run.
    Manual { release: updater::Release, text: String, command: Option<String> },
    Busy(String),
    Ready(updater::Release),
}

/// What is being dragged while a tab is moved: its position and a title for the drag preview.
#[derive(Clone)]
struct DraggedTab {
    from: usize,
    title: String,
}

impl Render for DraggedTab {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .h(px(28.))
            .flex()
            .items_center()
            .rounded_md()
            .bg(theme::panel())
            .border_1()
            .border_color(theme::accent())
            .text_color(theme::text())
            .text_size(px(12.))
            .opacity(0.9)
            .child(self.title.clone())
    }
}

struct Tab {
    view: Entity<RepoView>,
    _subs: Vec<Subscription>,
}

pub struct Workspace {
    tabs: Vec<Tab>,
    active: usize,
    last_title: String,
    update: UpdateState,
    prepared: Option<updater::Prepared>,
}

/// New order after moving the item at `from` to index `to` (`to` may equal the length, meaning
/// "to the end"), as indexes into the old order, plus where the active item ends up.
fn reordered<T>(items: &[T], active: usize, from: usize, to: usize) -> (Vec<usize>, usize) {
    let mut order: Vec<usize> = (0..items.len()).collect();
    if from >= items.len() {
        return (order, active);
    }
    let moved = order.remove(from);
    order.insert(to.min(order.len()), moved);
    let active = order.iter().position(|&i| i == active.min(items.len().saturating_sub(1))).unwrap_or(0);
    (order, active)
}

fn session_file() -> Option<PathBuf> {
    crate::remote::config_dir().map(|d| d.join("session"))
}

/// Repositories that were open when the app last ran (first line is the active tab index).
pub fn load_session() -> Vec<Loc> {
    let Some(text) = session_file().and_then(|f| std::fs::read_to_string(f).ok()) else {
        return Vec::new();
    };
    text.lines()
        .skip(1)
        .map(Loc::parse)
        .filter(|l| l.is_remote() || l.path.exists())
        .collect()
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, initial: Vec<Loc>) -> Self {
        let mut w = Self { tabs: Vec::new(), active: 0, last_title: String::new(), update: UpdateState::Idle, prepared: None };
        if initial.is_empty() {
            w.add_tab(None, window, cx);
        } else {
            for loc in initial {
                w.add_tab(Some(loc), window, cx);
            }
            w.activate(0, window, cx);
        }
        if updater::auto_check_enabled() {
            w.check_updates(false, window, cx);
        }
        w
    }

    fn spawn_bg<T: Send + 'static>(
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

    /// Looks for a newer release. At start-up (`manual == false`) problems and "up to date" stay
    /// silent; from the menu the answer is always shown.
    fn check_updates(&mut self, manual: bool, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.update, UpdateState::Busy(_) | UpdateState::Ready(_)) {
            return;
        }
        if manual {
            self.update = UpdateState::Note { text: "Checking for updates…".into(), error: false };
            cx.notify();
        }
        self.spawn_bg(window, cx, updater::check, move |this, res, _w, cx| {
            let current = updater::current();
            this.update = match res {
                Ok(rel) if updater::is_newer(&rel.version, &current) => {
                    if !manual && updater::skipped_version().as_deref() == Some(rel.version.as_str()) {
                        UpdateState::Idle
                    } else {
                        UpdateState::Available(rel)
                    }
                }
                Ok(_) if manual => UpdateState::Note { text: format!("Braid {current} is the latest version."), error: false },
                Err(e) if manual => UpdateState::Note { text: format!("Could not check for updates: {e}"), error: true },
                _ => UpdateState::Idle,
            };
            cx.notify();
        });
    }

    /// The user said yes: download, verify, and get ready to install.
    fn start_update(&mut self, rel: updater::Release, window: &mut Window, cx: &mut Context<Self>) {
        let method = updater::method();
        if let updater::Method::Manual { text, command } = method {
            self.update = UpdateState::Manual { release: rel, text, command };
            cx.notify();
            return;
        }
        self.update = UpdateState::Busy(format!("Downloading Braid {}…", rel.version));
        cx.notify();
        let r = rel.clone();
        self.spawn_bg(window, cx, move || updater::prepare(&r, &method), move |this, res, _w, cx| {
            match res {
                Ok(p) => {
                    this.prepared = Some(p);
                    this.update = UpdateState::Ready(rel);
                }
                Err(e) => this.update = UpdateState::Note { text: format!("The update was not installed: {e}"), error: true },
            }
            cx.notify();
        });
    }

    fn restart_to_update(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.prepared.take() else { return };
        match updater::apply(&p) {
            Ok(()) => cx.quit(),
            Err(e) => {
                self.update = UpdateState::Note { text: format!("The update was not installed: {e}"), error: true };
                cx.notify();
            }
        }
    }

    fn update_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let current = updater::current();
        let row = || {
            div()
                .flex_none()
                .min_h(px(36.))
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .bg(theme::panel_alt())
                .border_b_1()
                .border_color(theme::border())
                .text_size(px(12.))
                .text_color(theme::text())
        };
        let dismiss = |cx: &mut Context<Self>| {
            button("update-later", "Later").on_click(cx.listener(|this, _, _, cx| {
                this.update = UpdateState::Idle;
                cx.notify();
            }))
        };
        Some(match &self.update {
            UpdateState::Idle => return None,
            UpdateState::Note { text, error } => row()
                .child(div().flex_1().text_color(if *error { theme::red() } else { theme::dim() }).child(text.clone()))
                .child(button("update-ok", "OK").on_click(cx.listener(|this, _, _, cx| {
                    this.update = UpdateState::Idle;
                    cx.notify();
                })))
                .into_any_element(),
            UpdateState::Busy(text) => row().child(div().flex_1().text_color(theme::dim()).child(text.clone())).into_any_element(),
            UpdateState::Available(rel) => {
                let (r1, v) = (rel.clone(), rel.version.clone());
                let page = rel.page.clone();
                row()
                    .child(div().flex_1().child(format!("Braid {} is available. You have {current}.", rel.version)))
                    .child(button("update-notes", "What's new").on_click(cx.listener(move |_, _, _, cx| cx.open_url(&page))))
                    .child(primary_button("update-now", "Update", true).px_3().h(px(28.)).text_size(px(12.)).on_click(cx.listener(move |this, _, w, cx| this.start_update(r1.clone(), w, cx))))
                    .child(dismiss(cx))
                    .child(button("update-skip", "Skip this version").on_click(cx.listener(move |this, _, _, cx| {
                        updater::skip_version(&v);
                        this.update = UpdateState::Idle;
                        cx.notify();
                    })))
                    .into_any_element()
            }
            UpdateState::Manual { release, text, command } => {
                let page = release.page.clone();
                let cmd = command.clone();
                row()
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(format!("Braid {}: {text}", release.version))
                            .when_some(command.clone(), |d, c| d.child(div().px_2().rounded_sm().bg(theme::bg()).font_family("Menlo").child(c))),
                    )
                    .when_some(cmd, |d, c| {
                        d.child(button("update-copy", "Copy command").on_click(cx.listener(move |_, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(c.clone()))
                        })))
                    })
                    .child(button("update-page", "Releases page").on_click(cx.listener(move |_, _, _, cx| cx.open_url(&page))))
                    .child(dismiss(cx))
                    .into_any_element()
            }
            UpdateState::Ready(rel) => row()
                .child(div().flex_1().child(format!("Braid {} is ready. Restart to finish updating.", rel.version)))
                .child(primary_button("update-restart", "Restart now", true).px_3().h(px(28.)).text_size(px(12.)).on_click(cx.listener(|this, _, _, cx| this.restart_to_update(cx))))
                .child(button("update-ready-later", "Later").on_click(cx.listener(|this, _, _, cx| {
                    // Keep the downloaded update; the banner is hidden until the next check.
                    this.update = UpdateState::Idle;
                    cx.notify();
                })))
                .into_any_element(),
        })
    }

    fn add_tab(&mut self, loc: Option<Loc>, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| RepoView::new(window, cx));
        let subs = vec![
            cx.subscribe_in(&view, window, |this, view, ev: &RepoEvent, window, cx| match ev {
                RepoEvent::OpenInNewTab(loc) => this.open_loc(Some(view.clone()), loc.clone(), window, cx),
            }),
            cx.observe(&view, |_, _, cx| cx.notify()),
        ];
        if let Some(loc) = loc {
            view.update(cx, |v, cx| v.open(loc, window, cx));
        }
        self.tabs.push(Tab { view, _subs: subs });
        let last = self.tabs.len() - 1;
        self.activate(last, window, cx);
    }

    /// Open `loc`, reusing an existing tab for the same repo or an empty tab when possible.
    fn open_loc(&mut self, from: Option<Entity<RepoView>>, loc: Loc, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| {
            let v = t.view.read(cx);
            !v.is_blank() && v.loc().as_ref() == Some(&loc)
        }) {
            self.activate(i, window, cx);
            return;
        }
        if let Some(v) = from {
            if v.read(cx).is_blank() {
                v.update(cx, |v, cx| v.open(loc, window, cx));
                self.save_session(cx);
                return;
            }
        }
        self.add_tab(Some(loc), window, cx);
    }

    fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        if self.active < self.tabs.len() && self.active != ix {
            self.tabs[self.active].view.update(cx, |v, cx| v.set_active(false, window, cx));
        }
        self.active = ix;
        let view = self.tabs[ix].view.clone();
        view.update(cx, |v, cx| v.set_active(true, window, cx));
        let handle = view.read(cx).focus.clone();
        window.focus(&handle, cx);
        self.save_session(cx);
        cx.notify();
    }

    fn close(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        self.tabs.remove(ix);
        if self.tabs.is_empty() {
            self.active = 0;
            self.add_tab(None, window, cx);
            return;
        }
        let next = if self.active > ix || self.active >= self.tabs.len() {
            self.active.saturating_sub(1).min(self.tabs.len() - 1)
        } else {
            self.active
        };
        self.active = usize::MAX; // force set_active(true) on the survivor
        self.activate(next, window, cx);
    }

    /// Move the tab at `from` so that it ends up at index `to` (`to` may be one past the last
    /// tab, meaning "to the end"). The active tab stays the same repository.
    fn move_tab(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from >= self.tabs.len() || from == to {
            return;
        }
        let ids: Vec<EntityId> = self.tabs.iter().map(|t| t.view.entity_id()).collect();
        let (order, active) = reordered(&ids, self.active, from, to);
        let mut old: Vec<Option<Tab>> = std::mem::take(&mut self.tabs).into_iter().map(Some).collect();
        self.tabs = order.into_iter().filter_map(|i| old[i].take()).collect();
        self.active = active;
        self.save_session(cx);
        cx.notify();
    }

    fn save_session(&self, cx: &App) {
        let Some(f) = session_file() else { return };
        let locs: Vec<String> = self
            .tabs
            .iter()
            .filter_map(|t| {
                let v = t.view.read(cx);
                (!v.is_blank()).then(|| v.loc()).flatten().map(|l| l.display())
            })
            .collect();
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, format!("{}\n{}", self.active, locs.join("\n")));
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active.min(self.tabs.len().saturating_sub(1));
        let view = self.tabs[active].view.clone();
        let title = view.read(cx).window_title();
        if title != self.last_title {
            window.set_window_title(&title);
            self.last_title = title;
        }

        let tabs: Vec<(usize, String, Option<String>, bool)> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let v = t.view.read(cx);
                (i, v.title(), v.host(), i == active)
            })
            .collect();

        let mut bar = div()
            .flex_none()
            .h(px(36.))
            .flex()
            .items_end()
            .gap_1()
            .px_2()
            .bg(theme::bg())
            .border_b_1()
            .border_color(theme::border());
        for (i, title, host, is_active) in tabs {
            let ghost = DraggedTab { from: i, title: title.clone() };
            bar = bar.child(
                div()
                    .id(("tab", i))
                    .on_drag(ghost, |d, _offset, _w, cx| cx.new(|_| d.clone()))
                    .drag_over::<DraggedTab>(|s, _, _, _| s.bg(theme::hover()).border_l_2().border_color(theme::accent()))
                    .on_drop(cx.listener(move |this, d: &DraggedTab, _w, cx| {
                        cx.stop_propagation();
                        this.move_tab(d.from, i, cx)
                    }))
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl_3()
                    .pr_1()
                    .h(px(30.))
                    .min_w(px(110.))
                    .max_w(px(240.))
                    .rounded_t_md()
                    .cursor_pointer()
                    .border_t_2()
                    .border_color(if is_active { theme::accent() } else { gpui::transparent_black().into() })
                    .when(is_active, |d| d.bg(theme::panel()).text_color(theme::text()))
                    .when(!is_active, |d| d.text_color(theme::dim()).hover(|s| s.bg(theme::hover())))
                    .on_click(cx.listener(move |this, _, w, cx| this.activate(i, w, cx)))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, w, cx| this.close(i, w, cx)))
                    .when_some(host, |d, h| {
                        d.child(
                            div()
                                .flex_none()
                                .px_1()
                                .rounded_sm()
                                .bg(Rgba { a: 0.2, ..theme::purple() })
                                .text_color(theme::purple())
                                .text_size(px(10.))
                                .child(format!("SSH {h}")),
                        )
                    })
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).child(title))
                    .child(
                        div()
                            .id(("tab-x", i))
                            .flex_none()
                            .w(px(20.))
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .text_size(px(12.))
                            .text_color(theme::faint())
                            .hover(|s| s.bg(theme::border()).text_color(theme::text()))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.close(i, w, cx)
                            }))
                            .child("✕"),
                    ),
            );
        }
        bar = bar.child(
            div()
                .id("tab-new")
                .mb(px(3.))
                .w(px(26.))
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                .text_color(theme::dim())
                .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                .on_click(cx.listener(|this, _, w, cx| this.add_tab(None, w, cx)))
                .child("+"),
        );
        // Dropping on the empty space after the last tab moves the tab to the end.
        bar = bar.child(
            div()
                .id("tab-tail")
                .flex_1()
                .h_full()
                .drag_over::<DraggedTab>(|s, _, _, _| s.border_b_2().border_color(theme::accent()))
                .on_drop(cx.listener(|this, d: &DraggedTab, _w, cx| {
                    let end = this.tabs.len();
                    this.move_tab(d.from, end, cx)
                })),
        );

        div()
            .key_context("Workspace")
            .on_action(cx.listener(|this, _: &NewTab, w, cx| this.add_tab(None, w, cx)))
            .on_action(cx.listener(|this, _: &CheckForUpdates, w, cx| this.check_updates(true, w, cx)))
            .on_action(cx.listener(|this, _: &CloseTab, w, cx| {
                let a = this.active;
                this.close(a, w, cx)
            }))
            .on_action(cx.listener(|this, _: &NextTab, w, cx| {
                let n = (this.active + 1) % this.tabs.len();
                this.activate(n, w, cx)
            }))
            .on_action(cx.listener(|this, _: &PrevTab, w, cx| {
                let n = (this.active + this.tabs.len() - 1) % this.tabs.len();
                this.activate(n, w, cx)
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .child(bar)
            .children(self.update_banner(cx))
            .child(div().flex_1().min_h_0().child(view))
    }
}

#[cfg(test)]
mod tests {
    use super::reordered;

    #[test]
    fn dragging_a_tab_reorders_and_active_follows_its_repository() {
        let t = ["a", "b", "c", "d"];
        // a dropped on c lands at index 2.
        assert_eq!(reordered(&t, 0, 0, 2), (vec![1, 2, 0, 3], 2));
        // d -> onto a: d goes first.
        assert_eq!(reordered(&t, 1, 3, 0), (vec![3, 0, 1, 2], 2));
        // b (active) -> end.
        assert_eq!(reordered(&t, 1, 1, 4), (vec![0, 2, 3, 1], 3));
        // moving a tab that is not active shifts the active index only if it crosses it.
        assert_eq!(reordered(&t, 3, 0, 2), (vec![1, 2, 0, 3], 3));
        assert_eq!(reordered(&t, 2, 0, 3), (vec![1, 2, 3, 0], 1));
        // out-of-range source leaves everything alone.
        assert_eq!(reordered(&t, 2, 9, 0), (vec![0, 1, 2, 3], 2));
    }
}
