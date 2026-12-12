//! Window-level container: a strip of repository tabs, each backed by its own `RepoView`.
//! Local and SSH repositories can be open side by side.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::*;

use crate::app::{RepoEvent, RepoView};
use crate::git::Loc;
use crate::theme;

actions!(workspace, [NewTab, CloseTab, NextTab, PrevTab]);

struct Tab {
    view: Entity<RepoView>,
    _subs: Vec<Subscription>,
}

pub struct Workspace {
    tabs: Vec<Tab>,
    active: usize,
    last_title: String,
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
        let mut w = Self { tabs: Vec::new(), active: 0, last_title: String::new() };
        if initial.is_empty() {
            w.add_tab(None, window, cx);
        } else {
            for loc in initial {
                w.add_tab(Some(loc), window, cx);
            }
            w.activate(0, window, cx);
        }
        w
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
            bar = bar.child(
                div()
                    .id(("tab", i))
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

        div()
            .key_context("Workspace")
            .on_action(cx.listener(|this, _: &NewTab, w, cx| this.add_tab(None, w, cx)))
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
            .child(div().flex_1().min_h_0().child(view))
    }
}
