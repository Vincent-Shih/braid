//! Rendering for the main window.

use std::ops::Range;

use gpui::prelude::*;
use gpui::*;

use crate::app::*;
use crate::git::{self, DiffTarget, FileStatus, LineKind, Op, RefKind, RefLabel, WIP};
use crate::conflict::{self, Choice, Segment};
use crate::find::{self, FindState, MatchTarget};
use crate::graph::{GraphRow, SegKind};
use crate::scrollbar::{hscrollbar, scrollbar, with_scrollbar};
use crate::theme;

const ROW_H: f32 = 28.0;
const LANE_W: f32 = 14.0;
const MAX_LANES: usize = 14;
const SIDEBAR_W: f32 = 232.0;
const PANEL_W: f32 = 372.0;
#[cfg(target_os = "macos")]
const MONO: &str = "Menlo";
#[cfg(target_os = "windows")]
const MONO: &str = "Consolas";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const MONO: &str = "DejaVu Sans Mono";

#[cfg(target_os = "macos")]
const MOD: &str = "⌘";
#[cfg(not(target_os = "macos"))]
const MOD: &str = "Ctrl+";

fn with_alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a, ..c }
}

/// Crisp vector magnifying-glass icon drawn with GPUI primitives (avoids tiny/inconsistent
/// Unicode glyphs across macOS, Windows and Linux system fonts).
fn search_icon(sz: f32, color: Rgba) -> impl IntoElement {
    div().flex_none().w(px(sz)).h(px(sz)).child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let s = bounds.size.width.min(bounds.size.height);
                let ox = bounds.origin.x + (bounds.size.width - s) / 2.0;
                let oy = bounds.origin.y + (bounds.size.height - s) / 2.0;
                let r = s * 0.31;
                let cx = ox + s * 0.41;
                let cy = oy + s * 0.41;
                let stroke = (s * 0.115).max(px(1.4));
                let ring = Bounds::new(point(cx - r, cy - r), size(r * 2.0, r * 2.0));
                window.paint_quad(quad(ring, r, rgba(0x00000000), stroke, color, BorderStyle::default()));

                let d = r * 0.707;
                let mut handle = PathBuilder::stroke((s * 0.125).max(px(1.5)));
                handle.move_to(point(cx + d, cy + d));
                handle.line_to(point(ox + s * 0.90, oy + s * 0.90));
                if let Ok(path) = handle.build() {
                    window.paint_path(path, color);
                }
            },
        )
        .size_full(),
    )
}

/// VS Code style panel icon: an outlined square with one side strip, filled while that panel is shown.
fn panel_toggle(id: &'static str, left: bool, shown: bool) -> Stateful<Div> {
    let strip = div()
        .flex_none()
        .w(px(5.))
        .h(px(10.))
        .border_color(theme::dim())
        .when(left, |d| d.border_r_1())
        .when(!left, |d| d.border_l_1())
        .bg(if shown { theme::dim() } else { rgba(0x00000000) });
    div()
        .id(id)
        .flex_none()
        .w(px(28.))
        .h(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .child(
            div()
                .w(px(15.))
                .h(px(12.))
                .flex()
                .rounded(px(2.))
                .border_1()
                .border_color(theme::dim())
                .when(!left, |d| d.flex_row_reverse())
                .child(strip),
        )
}

pub(crate) fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1()
        .px_3()
        .h(px(28.))
        .rounded_md()
        .cursor_pointer()
        .bg(theme::panel_alt())
        .border_1()
        .border_color(theme::border())
        .text_size(px(12.))
        .hover(|s| s.bg(theme::hover()))
        .child(label.into())
}

pub(crate) fn primary_button(id: impl Into<ElementId>, label: impl Into<SharedString>, enabled: bool) -> Stateful<Div> {
    let b = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(30.))
        .rounded_md()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into());
    if enabled {
        b.cursor_pointer().bg(theme::accent()).text_color(rgb(0xffffff)).hover(|s| s.opacity(0.88))
    } else {
        b.bg(theme::panel_alt()).text_color(theme::faint())
    }
}

/// Three dots that light up in turn: shows that something is still being fetched.
fn spinner() -> impl IntoElement {
    div().flex().items_center().gap(px(4.)).children((0..3usize).map(|i| {
        div()
            .size(px(6.))
            .rounded_full()
            .bg(theme::accent())
            .with_animation(
                ("spinner-dot", i),
                Animation::new(std::time::Duration::from_millis(1100)).repeat(),
                move |dot, t| {
                    let phase = (t - i as f32 * 0.2).rem_euclid(1.0);
                    let lit = if phase < 0.5 { phase * 2.0 } else { (1.0 - phase) * 2.0 };
                    dot.opacity(0.2 + 0.8 * lit)
                },
            )
    }))
}

fn status_color(c: char) -> Rgba {
    match c {
        'A' | 'U' | '?' => theme::green(),
        'D' => theme::red(),
        'R' | 'C' => theme::purple(),
        '!' => theme::red(),
        _ => theme::yellow(),
    }
}

fn status_badge(c: char) -> Div {
    div()
        .flex_none()
        .w(px(18.))
        .h(px(18.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .bg(with_alpha(status_color(c), 0.18))
        .text_color(status_color(c))
        .text_size(px(11.))
        .font_weight(FontWeight::BOLD)
        .child(c.to_string())
}

fn highlight_style(active: bool) -> HighlightStyle {
    if active {
        HighlightStyle {
            background_color: Some(rgb(0xf0a830).into()),
            color: Some(rgb(0x16181d).into()),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        }
    } else {
        HighlightStyle {
            background_color: Some(rgba(0xe3b34144).into()),
            ..Default::default()
        }
    }
}

fn hl_ranges_text(text: String, ranges: Vec<Range<usize>>, active_occ: Option<usize>) -> AnyElement {
    if ranges.is_empty() {
        return text.into_any_element();
    }
    let runs: Vec<(Range<usize>, HighlightStyle)> = ranges
        .into_iter()
        .enumerate()
        .map(|(i, r)| (r, highlight_style(active_occ == Some(i))))
        .collect();
    StyledText::new(text).with_highlights(runs).into_any_element()
}

fn hl_text(text: String, find: &FindState, target: &MatchTarget) -> AnyElement {
    if !find.is_active() {
        return text.into_any_element();
    }
    let ranges = find::find_ranges(&text, &find.query, find.case_sensitive);
    hl_ranges_text(text, ranges, find.active_occurrence_for(target))
}

fn split_path(p: &str) -> (String, String) {
    match p.rfind('/') {
        Some(i) => (p[..=i].to_string(), p[i + 1..].to_string()),
        None => (String::new(), p.to_string()),
    }
}

fn path_label(p: &str, find: &FindState, target: &MatchTarget) -> Div {
    let (dir, file) = split_path(p);
    let (file_el, dir_el) = if !find.is_active() {
        (file.into_any_element(), dir.into_any_element())
    } else {
        let dir_len = dir.len();
        let active_occ = find.active_occurrence_for(target);
        let ranges = find::find_ranges(p, &find.query, find.case_sensitive);
        let mut dir_runs: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        let mut file_runs: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        for (i, r) in ranges.into_iter().enumerate() {
            let st = highlight_style(active_occ == Some(i));
            if r.start < dir_len {
                let end = r.end.min(dir_len);
                if r.start < end {
                    dir_runs.push((r.start..end, st));
                }
            }
            if r.end > dir_len {
                let start = r.start.saturating_sub(dir_len);
                let end = r.end - dir_len;
                if start < end {
                    file_runs.push((start..end, st));
                }
            }
        }
        let fe = if file_runs.is_empty() {
            file.into_any_element()
        } else {
            StyledText::new(file).with_highlights(file_runs).into_any_element()
        };
        let de = if dir_runs.is_empty() {
            dir.into_any_element()
        } else {
            StyledText::new(dir).with_highlights(dir_runs).into_any_element()
        };
        (fe, de)
    };
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(div().flex_none().child(file_el))
        .child(div().min_w_0().truncate().ml_2().text_color(theme::faint()).text_size(px(11.)).child(dir_el))
}

fn section_title(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::dim())
        .child(text.into())
}

fn conflict_desc(xy: (char, char)) -> &'static str {
    match xy {
        ('U', 'U') => "both modified",
        ('A', 'A') => "both added",
        ('D', 'D') => "both deleted",
        ('A', 'U') => "added by us",
        ('U', 'A') => "added by them",
        ('D', 'U') => "deleted by us",
        ('U', 'D') => "deleted by them",
        _ => "conflict",
    }
}

fn mono_row(line: &str, bg: Option<Rgba>, find: &FindState, target: &MatchTarget) -> Div {
    let t = line.trim_end_matches(['\n', '\r']);
    let content = if t.is_empty() {
        " ".into_any_element()
    } else {
        hl_text(t.to_string(), find, target)
    };
    div()
        .px_2()
        .h(px(18.))
        .flex_none()
        .font_family(MONO)
        .text_size(px(12.))
        .whitespace_nowrap()
        .when_some(bg, |d, c| d.bg(c))
        .child(content)
}

/// Unchanged text around conflicts, collapsed to a few lines of context.
fn context_block(lines: &[String], seg_ix: usize, first: bool, last: bool, find: &FindState) -> Div {
    const CTX: usize = find::CONTEXT_EDGE;
    let n = lines.len();
    let mut block = div().flex().flex_col().rounded_md().py_1().bg(theme::panel_alt()).text_color(theme::dim());
    let dots = |hidden: usize| {
        div().px_2().h(px(18.)).text_size(px(11.)).text_color(theme::faint()).child(format!("⋯ {hidden} unchanged line{} ⋯", if hidden == 1 { "" } else { "s" }))
    };
    let row = |li: usize| mono_row(&lines[li], None, find, &MatchTarget::ResolverText { seg: seg_ix, line: li });
    if n <= CTX * 2 + 2 {
        return block.children((0..n).map(row));
    }
    if !first {
        block = block.children((0..CTX).map(row));
    }
    let hidden = n - if first { 0 } else { CTX } - if last { 0 } else { CTX };
    block = block.child(dots(hidden));
    if !last {
        block = block.children((n - CTX..n).map(row));
    }
    block
}

// ───────────────────────────── graph painting ─────────────────────────────

fn paint_graph(bounds: Bounds<Pixels>, row: &GraphRow, head: bool, wip: bool, window: &mut Window) {
    let lane_x = |lane: usize| bounds.origin.x + px(LANE_W * lane.min(MAX_LANES - 1) as f32 + LANE_W / 2.0);
    let top = bounds.origin.y;
    let mid = top + bounds.size.height / 2.0;
    let bot = top + bounds.size.height;
    let cx = lane_x(row.col);

    let stroke = |window: &mut Window, fill: Background, f: &dyn Fn(&mut PathBuilder)| {
        let mut b = PathBuilder::stroke(px(2.0));
        f(&mut b);
        if let Ok(p) = b.build() {
            window.paint_path(p, fill);
        }
    };

    // Draw pass-through lines first, then curves, then the node on top.
    for seg in &row.segs {
        let color: Background = theme::lane(seg.color).into();
        // A branch line bending into another lane fades from its own colour to that lane's.
        let out_fill: Background = if seg.color == seg.end {
            color
        } else {
            linear_gradient(
                180.,
                linear_color_stop(theme::lane(seg.color), 0.),
                linear_color_stop(theme::lane(seg.end), 1.),
            )
        };
        let x = lane_x(seg.lane);
        match seg.kind {
            SegKind::Pass => stroke(window, color, &|b| {
                b.move_to(point(x, top));
                b.line_to(point(x, bot));
            }),
            SegKind::In => stroke(window, color, &|b| {
                b.move_to(point(x, top));
                if seg.lane.min(MAX_LANES - 1) == row.col.min(MAX_LANES - 1) {
                    b.line_to(point(cx, mid));
                } else {
                    b.curve_to(point(cx, mid), point(x, mid));
                }
            }),
            SegKind::Out => stroke(window, out_fill, &|b| {
                b.move_to(point(cx, mid));
                if seg.lane.min(MAX_LANES - 1) == row.col.min(MAX_LANES - 1) {
                    b.line_to(point(x, bot));
                } else {
                    b.curve_to(point(x, bot), point(x, mid));
                }
            }),
        }
    }

    let color = theme::lane(row.color);
    let r = if head { 6.5 } else { 5.0 };
    let node = Bounds::new(point(cx - px(r), mid - px(r)), size(px(r * 2.0), px(r * 2.0)));
    let (fill, border, bw) = if wip {
        (theme::bg(), theme::dim(), 2.0)
    } else if head {
        (theme::bg(), color, 3.0)
    } else {
        (color, theme::bg(), 1.5)
    };
    window.paint_quad(quad(node, px(r), fill, px(bw), border, BorderStyle::default()));
}

fn graph_cell(row: GraphRow, lanes: usize, head: bool, wip: bool) -> impl IntoElement {
    let w = (LANE_W * lanes.min(MAX_LANES) as f32 + 6.0).max(56.0);
    div().flex_none().w(px(w)).h(px(ROW_H)).overflow_hidden().child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| paint_graph(bounds, &row, head, wip, window),
        )
        .size_full(),
    )
}

fn ref_badge(label: &RefLabel, lane_color: Rgba, also_on: Option<&str>, find: &FindState, target: &MatchTarget) -> Div {
    let base = div()
        .flex_none()
        .px(px(6.))
        .h(px(18.))
        .flex()
        .items_center()
        .rounded_md()
        .text_size(px(11.))
        .whitespace_nowrap();
    // Glass look: solid coloured outline, same colour at low opacity as the fill, bright text.
    let glass = |b: Div, c: Rgba, fill: f32, line: f32| b.bg(with_alpha(c, fill)).border_1().border_color(with_alpha(c, line)).text_color(c);
    let content = hl_text(find::ref_badge_text(label, also_on), find, target);
    match label.kind {
        RefKind::Local => glass(base, lane_color, 0.24, 1.0).font_weight(FontWeight::SEMIBOLD).child(content),
        RefKind::Remote => glass(base, lane_color, 0.08, 0.55).child(content),
        RefKind::Tag => glass(base, theme::yellow(), 0.14, 0.9).child(content),
        RefKind::Detached => glass(base, theme::red(), 0.24, 1.0).font_weight(FontWeight::BOLD).child(content),
    }
}

// ───────────────────────────── root ─────────────────────────────

impl Render for RepoView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.snap.is_some() { self.main_area(cx).into_any_element() } else { self.welcome(cx).into_any_element() };
        let viewport = window.viewport_size();

        div()
            .key_context("Root")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &OpenRepo, w, cx| this.open_dialog(w, cx)))
            .on_action(cx.listener(|this, _: &CloneRepo, w, cx| this.open_clone_dialog(w, cx)))
            .on_action(cx.listener(|this, _: &BrowseRepos, w, cx| this.open_repo_browser(w, cx)))
            .on_action(cx.listener(|this, _: &Refresh, w, cx| this.reload(w, cx)))
            .on_action(cx.listener(|this, _: &ToggleDetail, _, cx| {
                this.detail_hidden = !this.detail_hidden;
                this.refresh_find(true);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_hidden = !this.sidebar_hidden;
                this.refresh_find(true);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleGraphOrder, w, cx| this.toggle_graph_order(w, cx)))
            .on_action(cx.listener(|this, _: &Find, w, cx| this.open_find(w, cx)))
            .on_action(cx.listener(|this, _: &FindNext, _, cx| this.find_step(1, cx)))
            .on_action(cx.listener(|this, _: &FindPrev, _, cx| this.find_step(-1, cx)))
            .on_action(cx.listener(|this, _: &DoCommit, w, cx| {
                if this.picker.is_some() {
                    this.picker_open_here(w, cx)
                } else {
                    this.commit(w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &DialogOk, w, cx| this.dialog_ok(w, cx)))
            .on_action(cx.listener(|this, _: &DialogCancel, w, cx| this.dialog_cancel(w, cx)))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .text_color(theme::text())
            .text_size(px(13.))
            .font_family(".SystemUIFont")
            .child(self.toolbar(cx))
            .children(self.state_banner(cx))
            .child(div().flex_1().min_h_0().flex().child(body))
            .child(self.status_bar())
            .children(self.menu_overlay(viewport, cx))
            .children(self.prompt_overlay(cx))
            .children(self.picker_overlay(cx))
            .children(self.git_missing_overlay(cx))
    }
}

impl RepoView {
    fn welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let recents = crate::remote::cached_recent_repos();
        let checked_n = self.welcome_checked.len();
        let mut recent_list = div()
            .id("welcome-recent-list")
            .flex()
            .flex_col()
            .max_h(px(300.))
            .overflow_y_scroll()
            .track_scroll(&self.welcome_scroll);
        for (i, loc) in recents.iter().enumerate() {
            let ticked = self.welcome_checked.contains(loc);
            let name = loc.name();
            let host_badge = loc.host.as_deref().map(crate::remote::host_display_name);
            let path_label = if loc.is_remote() {
                loc.path.display().to_string()
            } else {
                crate::remote::compact_local_path(&loc.path)
            };
            let loc_open = loc.clone();
            let loc_toggle = loc.clone();
            let loc_remove = loc.clone();
            recent_list = recent_list.child(
                div()
                    .id(("welcome-recent", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .h(px(34.))
                    .cursor_pointer()
                    .when(ticked, |d| d.bg(theme::selected()))
                    .hover(|s| s.bg(theme::hover()))
                    .child(
                        div()
                            .id(("welcome-recent-check", i))
                            .flex_none()
                            .w(px(20.))
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .text_color(if ticked { theme::accent() } else { theme::dim() })
                            .hover(|s| s.bg(theme::panel_alt()).text_color(theme::text()))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.welcome_toggle_recent(loc_toggle.clone(), cx);
                            }))
                            .child(if ticked { "☑" } else { "☐" }),
                    )
                    .when_some(host_badge, |d, h| {
                        d.child(
                            div()
                                .flex_none()
                                .px_1()
                                .rounded_sm()
                                .bg(with_alpha(theme::purple(), 0.2))
                                .text_color(theme::purple())
                                .text_size(px(10.))
                                .child(format!("SSH {h}")),
                        )
                    })
                    .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(name))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(11.)).text_color(theme::faint()).child(path_label))
                    .child(
                        div()
                            .id(("welcome-recent-remove", i))
                            .flex_none()
                            .w(px(20.))
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .text_size(px(12.))
                            .text_color(theme::faint())
                            .hover(|s| s.bg(theme::panel_alt()).text_color(theme::red()))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.welcome_remove_recent(loc_remove.clone(), cx);
                            }))
                            .child("×"),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.open_recent_repo(loc_open.clone(), w, cx);
                    })),
            );
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_4()
            .px_6()
            .child(div().text_size(px(28.)).font_weight(FontWeight::BOLD).child("Braid"))
            .child(div().text_color(theme::dim()).child("A fast, visual Git client built with Rust + GPUI"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        primary_button("welcome-open", format!("Open Repositories…  {MOD}O"), true)
                            .px_5()
                            .on_click(cx.listener(|this, _, w, cx| this.open_dialog(w, cx))),
                    )
                    .child(button("welcome-remote", "Browse Local / SSH…").on_click(cx.listener(|this, _, w, cx| this.open_remote_dialog(w, cx))))
                    .child(button("welcome-clone", format!("Clone…  {MOD}\u{21e7}O")).on_click(cx.listener(|this, _, w, cx| this.open_clone_dialog(w, cx)))),
            )
            .when(!recents.is_empty(), |d| {
                let open_label = if checked_n == 1 { "Open 1 repo".to_string() } else { format!("Open {checked_n} repos") };
                d.child(
                    div()
                        .w(px(580.))
                        .max_w_full()
                        .mt_2()
                        .flex()
                        .flex_col()
                        .rounded_lg()
                        .bg(theme::panel())
                        .border_1()
                        .border_color(theme::border())
                        .overflow_hidden()
                        .child(
                            div()
                                .px_3()
                                .h(px(34.))
                                .flex()
                                .items_center()
                                .gap_2()
                                .border_b_1()
                                .border_color(theme::border())
                                .child(div().flex_1().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::dim()).child("Recent Repositories"))
                                .when(checked_n == 0, |d| {
                                    d.child(div().text_size(px(11.)).text_color(theme::faint()).child("Click to open  ·  checkbox to multi-select"))
                                })
                                .when(checked_n > 0, |d| {
                                    d.child(
                                        div()
                                            .id("welcome-recent-clear")
                                            .flex_none()
                                            .px_2()
                                            .h(px(22.))
                                            .flex()
                                            .items_center()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .text_size(px(11.))
                                            .text_color(theme::dim())
                                            .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                                            .on_click(cx.listener(|this, _, _, cx| this.welcome_clear_checked(cx)))
                                            .child("Clear"),
                                    )
                                    .child(
                                        div()
                                            .id("welcome-recent-open-selected")
                                            .flex_none()
                                            .px_2()
                                            .h(px(22.))
                                            .flex()
                                            .items_center()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .bg(theme::accent())
                                            .text_size(px(11.))
                                            .text_color(rgb(0xffffff))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .hover(|s| s.opacity(0.88))
                                            .on_click(cx.listener(|this, _, w, cx| this.welcome_open_checked(w, cx)))
                                            .child(open_label),
                                    )
                                }),
                        )
                        .child(div().relative().child(recent_list).child(scrollbar("welcome-recent-bar", self.welcome_scroll.clone()))),
                )
            })
            .when(recents.is_empty(), |d| {
                d.child(div().text_size(px(11.)).text_color(theme::faint()).child("Tip: Open supports selecting multiple local folders at once, or use Browse Local / SSH… to tick repositories."))
            })
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.snap.clone();
        let (branch, ahead, behind) = match &snap {
            Some(s) => {
                let cb = s.current_branch();
                (
                    s.head_branch.clone().unwrap_or_else(|| "detached HEAD".into()),
                    cb.map_or(0, |b| b.ahead),
                    cb.map_or(0, |b| b.behind),
                )
            }
            None => (String::new(), 0, 0),
        };
        let repo_name = snap
            .as_ref()
            .map(|s| s.root.name())
            .unwrap_or_default();
        let remote_host = self.host();
        let has = snap.is_some();
        let pull_label = if behind > 0 { format!("↓ Pull {behind}") } else { "↓ Pull".into() };
        let push_label = if ahead > 0 { format!("↑ Push {ahead}") } else { "↑ Push".into() };

        div()
            .flex_none()
            .h(px(46.))
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .bg(theme::panel())
            .border_b_1()
            .border_color(theme::border())
            .when(has, |d| {
                d.child(panel_toggle("tb-sidebar", true, !self.sidebar_hidden).on_click(cx.listener(|this, _, _, cx| {
                    this.sidebar_hidden = !this.sidebar_hidden;
                    this.refresh_find(true);
                    cx.notify();
                })))
            })
            .child(button("tb-open", "Open").on_click(cx.listener(|this, _, w, cx| this.open_dialog(w, cx))))
            .child(button("tb-remote", "Path / SSH…").on_click(cx.listener(|this, _, w, cx| this.open_remote_dialog(w, cx))))
            .child(button("tb-clone", "Clone…").on_click(cx.listener(|this, _, w, cx| this.open_clone_dialog(w, cx))))
            .when(has, |d| {
                d.child(
                    div()
                        .ml_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when_some(remote_host, |d, h| d.child(div().px_2().rounded_md().bg(with_alpha(theme::purple(), 0.2)).text_color(theme::purple()).text_size(px(11.)).child(format!("SSH {h}"))))
                        .child(div().font_weight(FontWeight::BOLD).child(repo_name))
                        .child(div().text_color(theme::faint()).child("/"))
                        .child(div().text_color(theme::accent()).child(format!("⎇ {branch}"))),
                )
            })
            .child(div().flex_1())
            .when(has, |d| {
                d.child(button("tb-fetch", "⟳ Fetch").on_click(cx.listener(|this, _, w, cx| this.fetch(w, cx))))
                    .child(button("tb-pull", pull_label).on_click(cx.listener(|this, _, w, cx| this.pull(w, cx))))
                    .child(button("tb-push", push_label).on_click(cx.listener(|this, _, w, cx| this.push(w, cx))))
                    .child(div().w(px(1.)).h(px(20.)).mx_1().bg(theme::border()))
                    .child(button("tb-branch", "⎇ Branch").on_click(cx.listener(|this, _, w, cx| this.new_branch_here(w, cx))))
                    .child(button("tb-stash", "Stash").on_click(cx.listener(|this, _, w, cx| this.stash_quick(w, cx))))
                    .child(button("tb-pop", "Pop").on_click(cx.listener(|this, _, w, cx| this.pop_stash(w, cx))))
                    .child(button("tb-refresh", "Refresh").on_click(cx.listener(|this, _, w, cx| this.reload(w, cx))))
                    .child(panel_toggle("tb-detail", false, !self.detail_hidden).on_click(cx.listener(|this, _, _, cx| {
                        this.detail_hidden = !this.detail_hidden;
                        this.refresh_find(true);
                        cx.notify();
                    })))
            })
    }

    fn find_trigger_btn(&self, id: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let icon_color = if self.find.open { theme::accent() } else { theme::dim() };
        div()
            .id(id)
            .flex_none()
            .w(px(24.))
            .h(px(22.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .cursor_pointer()
            .when(self.find.open, |d| d.bg(with_alpha(theme::accent(), 0.22)))
            .when(!self.find.open, |d| d.hover(|s| s.bg(theme::hover())))
            .on_click(cx.listener(|this, _, w, cx| {
                if this.find.open {
                    this.close_find(w, cx);
                } else {
                    this.open_find(w, cx);
                }
            }))
            .child(search_icon(14., icon_color))
    }

    fn find_floating(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.find.open || self.snap.is_none() {
            return None;
        }
        let has_query = !self.find.query.is_empty();
        let total = self.find.matches.len();
        let count_text = if !has_query {
            String::new()
        } else if total == 0 {
            "No matches".to_string()
        } else {
            format!("{} / {total}", self.find.active + 1)
        };
        let area = self.find.current().map(|m| m.target.area_label());
        let can_step = total > 0;
        let top_y = if self.resolver.is_some() {
            46.0
        } else if self.diff.is_some() {
            42.0
        } else {
            34.0
        };
        let nav_btn = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .flex_none()
                .w(px(24.))
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .border_1()
                .border_color(theme::border())
                .bg(theme::panel())
                .text_size(px(11.))
                .when(can_step, |d| d.cursor_pointer().text_color(theme::text()).hover(|s| s.bg(theme::hover())))
                .when(!can_step, |d| d.text_color(theme::faint()))
                .child(label)
        };

        Some(
            div()
                .absolute()
                .top(px(top_y))
                .right(px(14.))
                .flex()
                .items_center()
                .gap(px(6.))
                .px_2()
                .py(px(6.))
                .rounded_lg()
                .bg(theme::panel_alt())
                .border_1()
                .border_color(theme::border())
                .shadow_lg()
                .occlude()
                .child(search_icon(14., theme::dim()))
                .child(div().w(px(210.)).child(self.find_input.clone()))
                .child(
                    div()
                        .id("find-case")
                        .flex_none()
                        .h(px(24.))
                        .px(px(6.))
                        .flex()
                        .items_center()
                        .rounded_md()
                        .cursor_pointer()
                        .border_1()
                        .border_color(if self.find.case_sensitive { theme::accent() } else { theme::border() })
                        .bg(if self.find.case_sensitive { with_alpha(theme::accent(), 0.2) } else { theme::panel() })
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if self.find.case_sensitive { theme::accent() } else { theme::dim() })
                        .hover(|s| s.bg(theme::hover()))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_find_case(cx)))
                        .child("Aa"),
                )
                .when(!count_text.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(if total == 0 { theme::red() } else { theme::dim() })
                            .child(count_text),
                    )
                })
                .when_some(area, |d, a| {
                    d.child(
                        div()
                            .flex_none()
                            .px(px(6.))
                            .h(px(18.))
                            .flex()
                            .items_center()
                            .rounded_md()
                            .bg(theme::panel())
                            .border_1()
                            .border_color(theme::border())
                            .text_size(px(10.))
                            .text_color(theme::dim())
                            .child(a),
                    )
                })
                .child(nav_btn("find-prev", "↑").when(can_step, |d| d.on_click(cx.listener(|this, _, _, cx| this.find_step(-1, cx)))))
                .child(nav_btn("find-next", "↓").when(can_step, |d| d.on_click(cx.listener(|this, _, _, cx| this.find_step(1, cx)))))
                .child(
                    div()
                        .id("find-close")
                        .flex_none()
                        .w(px(22.))
                        .h(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .cursor_pointer()
                        .text_color(theme::dim())
                        .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                        .on_click(cx.listener(|this, _, w, cx| this.close_find(w, cx)))
                        .child("×"),
                ),
        )
    }

    fn state_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let snap = self.snap.as_ref()?;
        let state = snap.state?;
        let conflicts = snap.status.iter().filter(|f| f.conflicted()).count();
        let msg = if conflicts > 0 {
            format!(
                "{} in progress — {conflicts} conflicted file{}. Click Resolve on each file below, then Continue.",
                state.label(),
                if conflicts == 1 { "" } else { "s" }
            )
        } else {
            format!("{} in progress — no conflicts remain. Continue to finish.", state.label())
        };
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .bg(with_alpha(theme::yellow(), 0.16))
                .border_b_1()
                .border_color(with_alpha(theme::yellow(), 0.5))
                .child(div().flex_1().text_color(theme::yellow()).child(format!("⚠ {msg}")))
                .child(button("banner-continue", "Continue").on_click(cx.listener(move |this, _, w, cx| this.request_op(Op::Continue(state), w, cx))))
                .child(button("banner-abort", "Abort").on_click(cx.listener(move |this, _, w, cx| this.request_op(Op::Abort(state), w, cx)))),
        )
    }

    fn status_bar(&self) -> impl IntoElement {
        let (text, color) = if let Some(b) = &self.busy {
            (format!("⏳ {b}…"), theme::accent())
        } else if let Some(t) = &self.toast {
            (t.text.lines().next().unwrap_or("").to_string(), if t.error { theme::red() } else { theme::green() })
        } else {
            (String::new(), theme::dim())
        };
        let right = self
            .snap
            .as_ref()
            .map(|s| {
                let n = s.commits.iter().filter(|c| !c.is_wip()).count();
                format!("{} · {n}{} commits", s.root.display(), if s.truncated { "+" } else { "" })
            })
            .unwrap_or_default();
        div()
            .flex_none()
            .h(px(24.))
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .bg(theme::panel())
            .border_t_1()
            .border_color(theme::border())
            .text_size(px(11.))
            .child(div().flex_1().min_w_0().truncate().text_color(color).child(text))
            .child(div().flex_none().text_color(theme::faint()).child(right))
    }

    // ───────────────────────────── main area ─────────────────────────────

    fn main_area(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .when(!self.sidebar_hidden, |d| d.child(self.sidebar(cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .relative()
                    .child(self.center(cx))
                    .children(self.find_floating(cx)),
            )
            .when(!self.detail_hidden, |d| d.child(self.right_panel(cx)))
    }

    // ───────────────────────────── sidebar ─────────────────────────────

    fn sidebar_header(&self, key: &'static str, title: &str, shown: usize, total: usize, expanded: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let count_str = if !self.sidebar_filter.is_empty() {
            format!("{shown}/{total}")
        } else {
            total.to_string()
        };
        div()
            .id(key)
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(28.))
            .mt_1()
            .cursor_pointer()
            .hover(|s| s.bg(theme::hover()))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.collapsed.remove(key) {
                    this.collapsed.insert(key);
                }
                cx.notify();
            }))
            .child(div().w(px(10.)).text_color(theme::faint()).text_size(px(10.)).child(if expanded { "▼" } else { "▶" }))
            .child(section_title(title.to_uppercase()))
            .child(div().text_size(px(11.)).text_color(theme::faint()).child(count_str))
    }

    fn sidebar_text(&self, text: String, target: &MatchTarget) -> AnyElement {
        if self.find.is_active() {
            return hl_text(text, &self.find, target);
        }
        if !self.sidebar_filter.is_empty() {
            let ranges = find::find_ranges(&text, &self.sidebar_filter, false);
            return hl_ranges_text(text, ranges, None);
        }
        text.into_any_element()
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(snap) = self.snap.clone() else { return div().into_any_element() };
        let filter = self.sidebar_filter.as_str();
        let filtering = !filter.is_empty();
        let matches = |s: &str| !filtering || !find::find_ranges(s, filter, false).is_empty();

        let local: Vec<(usize, &git::Branch)> = snap.local.iter().enumerate().filter(|(_, b)| matches(&b.name)).collect();
        let remote: Vec<(usize, &git::Branch)> = snap.remote.iter().enumerate().filter(|(_, b)| matches(&b.name)).collect();
        let tags: Vec<(usize, &git::Tag)> = snap.tags.iter().enumerate().filter(|(_, t)| matches(&t.name)).collect();
        let stashes: Vec<(usize, &git::Stash)> = snap.stashes.iter().enumerate().filter(|(_, s)| matches(&s.message)).collect();

        let is_expanded = |key: &'static str, count: usize| {
            if filtering { count > 0 } else { !self.collapsed.contains(key) }
        };

        let item = |id: (&'static str, usize)| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2()
                .pl(px(26.))
                .pr_3()
                .h(px(24.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
        };

        let mut col = div()
            .id("sidebar-scroll")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .pb_4();

        // Local branches
        let exp_local = is_expanded("sec-local", local.len());
        col = col.child(self.sidebar_header("sec-local", "Local", local.len(), snap.local.len(), exp_local, cx));
        if exp_local {
            for (i, b) in &local {
                let i = *i;
                let (name, hash) = (b.name.clone(), b.hash.clone());
                let (n2, n3) = (name.clone(), name.clone());
                col = col.child(
                    item(("lb", i))
                        .when(b.is_head, |d| d.text_color(theme::accent()).font_weight(FontWeight::SEMIBOLD))
                        .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                            if e.click_count() >= 2 {
                                this.request_op(Op::Switch(n2.clone()), w, cx);
                            } else {
                                this.select(hash.clone(), true, w, cx);
                            }
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            let items = this.local_branch_menu(&n3);
                            this.open_menu(e.position, items, cx);
                        }))
                        .child(div().flex_none().w(px(12.)).text_size(px(10.)).child(if b.is_head { "●" } else { "○" }))
                        .child(div().flex_1().min_w_0().truncate().child(self.sidebar_text(name, &MatchTarget::LocalBranch(i))))
                        .when(b.ahead > 0, |d| d.child(div().text_size(px(11.)).text_color(theme::green()).child(format!("↑{}", b.ahead))))
                        .when(b.behind > 0, |d| d.child(div().text_size(px(11.)).text_color(theme::yellow()).child(format!("↓{}", b.behind)))),
                );
            }
        }

        // Remote branches
        let exp_remote = is_expanded("sec-remote", remote.len());
        col = col.child(self.sidebar_header("sec-remote", "Remote", remote.len(), snap.remote.len(), exp_remote, cx));
        if exp_remote {
            for (i, b) in &remote {
                let i = *i;
                let (name, hash) = (b.name.clone(), b.hash.clone());
                let (n2, n3) = (name.clone(), name.clone());
                col = col.child(
                    item(("rb", i))
                        .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                            if e.click_count() >= 2 {
                                this.checkout_remote(n2.clone(), w, cx);
                            } else {
                                this.select(hash.clone(), true, w, cx);
                            }
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            let items = this.remote_branch_menu(&n3);
                            this.open_menu(e.position, items, cx);
                        }))
                        .child(div().flex_none().w(px(12.)).text_size(px(10.)).text_color(theme::faint()).child("☁"))
                        .child(div().flex_1().min_w_0().truncate().child(self.sidebar_text(name, &MatchTarget::RemoteBranch(i)))),
                );
            }
        }

        // Tags
        let exp_tags = is_expanded("sec-tags", tags.len());
        col = col.child(self.sidebar_header("sec-tags", "Tags", tags.len(), snap.tags.len(), exp_tags, cx));
        if exp_tags {
            for (i, t) in &tags {
                let i = *i;
                let (name, hash) = (t.name.clone(), t.hash.clone());
                let (n2, h2) = (name.clone(), hash.clone());
                col = col.child(
                    item(("tg", i))
                        .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                            if e.click_count() >= 2 {
                                this.request_op(Op::CheckoutDetached(h2.clone()), w, cx);
                            } else {
                                this.select(hash.clone(), true, w, cx);
                            }
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            let h = this.snap.as_ref().and_then(|s| s.tags.iter().find(|t| t.name == n2).map(|t| t.hash.clone())).unwrap_or_default();
                            let items = this.tag_menu(&n2, &h);
                            this.open_menu(e.position, items, cx);
                        }))
                        .child(div().flex_none().w(px(12.)).text_size(px(10.)).text_color(theme::yellow()).child("◆"))
                        .child(div().flex_1().min_w_0().truncate().child(self.sidebar_text(name, &MatchTarget::Tag(i)))),
                );
            }
        }

        // Stashes
        let exp_stash = is_expanded("sec-stash", stashes.len());
        col = col.child(self.sidebar_header("sec-stash", "Stashes", stashes.len(), snap.stashes.len(), exp_stash, cx));
        if exp_stash {
            for (i, s) in &stashes {
                let i = *i;
                let name = s.name.clone();
                let (n1, n2) = (name.clone(), name.clone());
                col = col.child(
                    item(("st", i))
                        .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                            if e.click_count() >= 2 {
                                this.request_op(Op::StashApply(n1.clone()), w, cx);
                            }
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            let items = this.stash_menu(&n2);
                            this.open_menu(e.position, items, cx);
                        }))
                        .child(div().flex_none().w(px(12.)).text_size(px(10.)).text_color(theme::purple()).child("▣"))
                        .child(div().flex_1().min_w_0().truncate().child(self.sidebar_text(s.message.clone(), &MatchTarget::Stash(i)))),
                );
            }
        }

        if filtering && local.is_empty() && remote.is_empty() && tags.is_empty() && stashes.is_empty() {
            col = col.child(div().px_3().py_2().text_size(px(12.)).text_color(theme::faint()).child("No matching branches, tags or stashes"));
        }

        let filter_bar = div()
            .flex_none()
            .px_2()
            .py(px(6.))
            .border_b_1()
            .border_color(theme::border())
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .id("sb-filter-icon")
                    .flex_none()
                    .w(px(20.))
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, w, cx| {
                        let h = this.sidebar_filter_input.focus_handle(cx);
                        w.focus(&h, cx);
                    }))
                    .child(search_icon(14., if filtering { theme::accent() } else { theme::dim() })),
            )
            .child(div().flex_1().min_w_0().child(self.sidebar_filter_input.clone()))
            .when(filtering, |d| {
                d.child(
                    div()
                        .id("sb-filter-clear")
                        .flex_none()
                        .w(px(20.))
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .cursor_pointer()
                        .text_color(theme::dim())
                        .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                        .on_click(cx.listener(|this, _, w, cx| this.clear_sidebar_filter(w, cx)))
                        .child("×"),
                )
            });

        div()
            .flex_none()
            .w(px(SIDEBAR_W))
            .h_full()
            .bg(theme::panel())
            .border_r_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .child(filter_bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(col.track_scroll(&self.sidebar_scroll))
                    .child(scrollbar("sidebar-bar", self.sidebar_scroll.clone())),
            )
            .into_any_element()
    }

    // ───────────────────────────── center: graph / diff ─────────────────────────────

    fn center(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.resolver.is_some() {
            return self.resolver_view(cx).into_any_element();
        }
        if self.diff.is_some() {
            return self.diff_view(cx).into_any_element();
        }
        let count = self.snap.as_ref().map_or(0, |s| s.commits.len());
        let graph_w = LANE_W * self.graph_lanes.min(MAX_LANES) as f32 + 6.0;

        let order_btn = |id: &'static str, label: &'static str, target: git::GraphOrder| {
            let active = self.graph_order == target;
            div()
                .id(id)
                .px_2()
                .h(px(18.))
                .flex()
                .items_center()
                .rounded_sm()
                .cursor_pointer()
                .text_size(px(10.5))
                .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                .when(active, |d| d.bg(with_alpha(theme::accent(), 0.22)).text_color(theme::accent()))
                .when(!active, |d| d.text_color(theme::faint()).hover(|s| s.text_color(theme::text()).bg(theme::hover())))
                .on_click(cx.listener(move |this, _, w, cx| this.set_graph_order(target, w, cx)))
                .child(label)
        };
        let order_switch = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded_md()
            .bg(theme::bg())
            .border_1()
            .border_color(theme::border())
            .child(order_btn("ord-date", "Date", git::GraphOrder::Date))
            .child(order_btn("ord-topo", "Topo", git::GraphOrder::Topo));

        let header = div()
            .flex_none()
            .h(px(28.))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .bg(theme::panel())
            .border_b_1()
            .border_color(theme::border())
            .text_size(px(11.))
            .text_color(theme::dim())
            .font_weight(FontWeight::SEMIBOLD)
            .child(div().flex_none().w(px(graph_w.max(56.))).whitespace_nowrap().overflow_hidden().child("GRAPH"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pr_1()
                    .child("COMMIT MESSAGE")
                    .child(order_switch),
            )
            .child(div().flex_none().w(px(130.)).child("AUTHOR"))
            .child(div().flex_none().w(px(116.)).child("DATE"))
            .child(div().flex_none().w(px(58.)).child("SHA"))
            .child(self.find_trigger_btn("graph-find-btn", cx));

        let list = uniform_list(
            "commits",
            count,
            cx.processor(|this, range: Range<usize>, _w, cx| {
                range.map(|ix| this.commit_row(ix, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.list)
        .size_full();

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(div().flex_1().min_h_0().relative().child(list).child(scrollbar("graph-bar", self.list.0.borrow().base_handle.clone())))
            .into_any_element()
    }

    fn commit_row(&self, ix: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let snap = self.snap.as_ref().expect("snapshot");
        let c = &snap.commits[ix];
        let row = self.rows[ix].clone();
        let selected = self.selected.as_deref() == Some(c.hash.as_str());
        let is_head = snap.head_hash.as_deref() == Some(c.hash.as_str());
        let wip = c.is_wip();
        let hash = c.hash.clone();
        let hash2 = c.hash.clone();
        let lane_color = theme::lane(row.color);
        // Show "main · origin" as one badge when a local branch and its remote copy sit together.
        let badges = find::commit_badges(c);
        let extra = badges.len().saturating_sub(4);

        div()
            .id(("commit", ix))
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .h(px(ROW_H))
            .cursor_pointer()
            .when(selected, |d| d.bg(theme::selected()))
            .when(!selected, |d| d.hover(|s| s.bg(theme::hover())))
            .on_click(cx.listener(move |this, _, w, cx| this.select(hash.clone(), false, w, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                this.select(hash2.clone(), false, w, cx);
                let items = this.commit_menu(&hash2);
                this.open_menu(e.position, items, cx);
            }))
            .child(graph_cell(row, self.graph_lanes, is_head && !wip, wip))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .overflow_hidden()
                    .children(badges.into_iter().take(4).enumerate().map(|(bi, (r, also))| {
                        ref_badge(&r, lane_color, also.as_deref(), &self.find, &MatchTarget::CommitRef { row: ix, badge: bi })
                    }))
                    .when(extra > 0, |d| d.child(div().flex_none().text_size(px(11.)).text_color(theme::faint()).child(format!("+{extra}"))))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(wip, |d| d.text_color(theme::dim()).italic())
                            .when(c.parents.len() > 1, |d| d.text_color(theme::dim()))
                            .child(hl_text(c.subject.clone(), &self.find, &MatchTarget::CommitSubject(ix))),
                    ),
            )
            .child(div().flex_none().w(px(130.)).truncate().text_color(theme::dim()).child(hl_text(c.author.clone(), &self.find, &MatchTarget::CommitAuthor(ix))))
            .child(div().flex_none().w(px(116.)).text_color(theme::dim()).text_size(px(12.)).child(hl_text(c.date.clone(), &self.find, &MatchTarget::CommitDate(ix))))
            .child(
                div()
                    .flex_none()
                    .w(px(58.))
                    .font_family(MONO)
                    .text_size(px(11.))
                    .text_color(theme::faint())
                    .child(if wip {
                        "".into_any_element()
                    } else {
                        hl_text(c.short().to_string(), &self.find, &MatchTarget::CommitSha(ix))
                    }),
            )
            .child(div().flex_none().w(px(24.)))
    }

    // ───────────────────────────── diff view ─────────────────────────────

    fn diff_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = self.diff.as_ref().expect("diff");
        let adds = d.lines.iter().filter(|l| l.kind == LineKind::Add).count();
        let dels = d.lines.iter().filter(|l| l.kind == LineKind::Del).count();
        let title = d.target.path().to_string();
        let kind = match &d.target {
            DiffTarget::Commit { .. } => "",
            DiffTarget::Unstaged { .. } => "Unstaged",
            DiffTarget::Staged { .. } => "Staged",
            DiffTarget::Untracked { .. } => "New file",
        };

        let header = div()
            .flex_none()
            .h(px(36.))
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .bg(theme::panel())
            .border_b_1()
            .border_color(theme::border())
            .child(button("diff-back", "← Back to graph").on_click(cx.listener(|this, _, _, cx| this.close_diff(cx))))
            .child(div().font_family(MONO).text_size(px(12.)).child(hl_text(title, &self.find, &MatchTarget::DiffHeader)))
            .when(!kind.is_empty(), |d| d.child(div().px_2().rounded_md().bg(theme::panel_alt()).text_size(px(11.)).text_color(theme::dim()).child(kind)))
            .child(div().flex_1())
            .child(div().text_color(theme::green()).child(format!("+{adds}")))
            .child(div().text_color(theme::red()).child(format!("−{dels}")))
            .child(self.find_trigger_btn("diff-find-btn", cx));

        let body: AnyElement = if d.loading {
            div().p_4().text_color(theme::dim()).child("Loading diff…").into_any_element()
        } else if let Some(e) = &d.error {
            div().p_4().text_color(theme::red()).child(e.clone()).into_any_element()
        } else if d.lines.is_empty() {
            div().p_4().text_color(theme::dim()).child("No textual changes (empty or binary file).").into_any_element()
        } else {
            let lines = d.lines.clone();
            let diff_find = self.find.is_active().then(|| {
                let active_line = match self.find.current() {
                    Some(m) => match m.target {
                        MatchTarget::DiffLine(li) => Some((li, m.occurrence)),
                        _ => None,
                    },
                    None => None,
                };
                (self.find.query.clone(), self.find.case_sensitive, active_line)
            });
            // Widest line (CJK counts double) decides the scrollable width.
            let longest = lines
                .iter()
                .enumerate()
                .max_by_key(|(_, l)| l.text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>())
                .map(|(i, _)| i);
            uniform_list("diff-lines", lines.len(), move |range: Range<usize>, _w, _cx| {
                range
                    .map(|i| {
                        let l = &lines[i];
                        let (bg, sign, color) = match l.kind {
                            LineKind::Add => (Some(theme::add_bg()), "+", theme::green()),
                            LineKind::Del => (Some(theme::del_bg()), "−", theme::red()),
                            LineKind::Hunk => (Some(theme::hunk_bg()), "", theme::accent()),
                            LineKind::Meta => (None, "", theme::dim()),
                            LineKind::Context => (None, " ", theme::text()),
                        };
                        let num = |n: Option<u32>| {
                            div()
                                .flex_none()
                                .w(px(46.))
                                .pr_2()
                                .flex()
                                .justify_end()
                                .text_color(theme::faint())
                                .child(n.map(|n| n.to_string()).unwrap_or_default())
                        };
                        let line_el = match &diff_find {
                            Some((q, cs, active)) => {
                                let ranges = find::find_ranges(&l.text, q, *cs);
                                let active_occ = active.filter(|(li, _)| *li == i).map(|(_, o)| o);
                                hl_ranges_text(l.text.clone(), ranges, active_occ)
                            }
                            None => l.text.clone().into_any_element(),
                        };
                        div()
                            .id(("dl", i))
                            .flex()
                            .h(px(19.))
                            .min_w_full()
                            .font_family(MONO)
                            .text_size(px(12.))
                            .when_some(bg, |d, c| d.bg(c))
                            .child(num(l.old_no))
                            .child(num(l.new_no))
                            .child(div().flex_none().w(px(16.)).text_color(color).child(sign))
                            .child(div().flex_none().pr_4().whitespace_nowrap().text_color(color).child(line_el))
                    })
                    .collect::<Vec<_>>()
            })
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .with_width_from_item(longest)
            .track_scroll(&d.scroll)
            .size_full()
            .into_any_element()
        };

        let diff_bar = self.diff.as_ref().map(|d| d.scroll.0.borrow().base_handle.clone());
        div().size_full().flex().flex_col().child(header).child(
            div().flex_1().min_h_0().relative().child(body).when_some(diff_bar, |d, h| d.child(scrollbar("diff-bar", h.clone())).child(hscrollbar("diff-hbar", h))),
        )
    }

    // ───────────────────────────── right panel ─────────────────────────────

    fn right_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let inner: AnyElement = match self.selected.as_deref() {
            Some(WIP) => self.staging_panel(cx).into_any_element(),
            Some(_) => self.detail_panel(cx).into_any_element(),
            None => div().p_4().text_color(theme::dim()).child("Select a commit to see its details.").into_any_element(),
        };
        div()
            .flex_none()
            .w(px(PANEL_W))
            .h_full()
            .bg(theme::panel())
            .border_l_1()
            .border_color(theme::border())
            .child(inner)
    }

    fn detail_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.snap.clone().expect("snap");
        let Some(sel) = self.selected.clone() else { return div().into_any_element() };
        let Some(c) = snap.commit(&sel) else { return div().into_any_element() };
        let body = self.detail.as_ref().filter(|d| d.hash == sel);
        let files = body.map(|d| d.files.clone()).unwrap_or_default();
        let (subject, rest) = find::detail_message_parts(body, c);
        let author_line = find::detail_author_line(body, c);

        let file_rows: Vec<AnyElement> = files
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let target = DiffTarget::Commit { hash: sel.clone(), path: f.path.clone() };
                let active = self.diff.as_ref().is_some_and(|d| d.target == target);
                div()
                    .id(("cf", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .h(px(26.))
                    .cursor_pointer()
                    .when(active, |d| d.bg(theme::selected()))
                    .hover(|s| s.bg(theme::hover()))
                    .on_click(cx.listener(move |this, _, w, cx| this.show_diff(target.clone(), w, cx)))
                    .child(status_badge(f.status))
                    .child(path_label(&f.path, &self.find, &MatchTarget::DetailFile(i)))
                    .into_any_element()
            })
            .collect();

        let parents: Vec<AnyElement> = c
            .parents
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let p2 = p.clone();
                let short_p = p[..p.len().min(7)].to_string();
                div()
                    .id(("parent", i))
                    .font_family(MONO)
                    .text_size(px(11.))
                    .text_color(theme::accent())
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .on_click(cx.listener(move |this, _, w, cx| this.select(p2.clone(), true, w, cx)))
                    .child(hl_text(short_p, &self.find, &MatchTarget::DetailParent(i)))
                    .into_any_element()
            })
            .collect();

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(14.)).child(hl_text(subject, &self.find, &MatchTarget::DetailSubject)))
                    .when(!rest.is_empty(), |d| d.child(div().text_color(theme::dim()).max_h(px(120.)).overflow_hidden().child(hl_text(rest, &self.find, &MatchTarget::DetailBody))))
                    .child(div().text_size(px(12.)).text_color(theme::dim()).child(hl_text(author_line, &self.find, &MatchTarget::DetailAuthor)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(px(11.))
                            .text_color(theme::faint())
                            .child("commit")
                            .child(div().font_family(MONO).child(hl_text(c.short().to_string(), &self.find, &MatchTarget::DetailSha)))
                            .when(!parents.is_empty(), |d| d.child("parent").children(parents)),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .child(section_title(format!(
                        "{} CHANGED FILE{}",
                        files.len(),
                        if files.len() == 1 { "" } else { "S" }
                    ))),
            )
            .child(with_scrollbar(
                "files-bar",
                self.files_scroll.clone(),
                div()
                    .id("commit-files")
                    .size_full()
                    .track_scroll(&self.files_scroll)
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .when(self.detail_loading && body.is_none(), |d| {
                        d.child(div().px_3().text_color(theme::dim()).child("Loading…"))
                    })
                    .when(!(self.detail_loading && body.is_none()), |d| d.children(file_rows)),
            ))
            .into_any_element()
    }

    fn file_row(&self, id: (&'static str, usize), f: &FileStatus, staged: bool, find_target: MatchTarget, cx: &mut Context<Self>) -> Stateful<Div> {
        let target = if staged {
            DiffTarget::Staged { path: f.path.clone() }
        } else if f.untracked() {
            DiffTarget::Untracked { path: f.path.clone() }
        } else {
            DiffTarget::Unstaged { path: f.path.clone() }
        };
        let letter = if f.conflicted() {
            '!'
        } else if staged {
            f.x
        } else if f.untracked() {
            'U'
        } else {
            f.y
        };
        let active = self.diff.as_ref().is_some_and(|d| d.target == target);
        let path = f.path.clone();
        let (p1, p2, p3) = (path.clone(), path.clone(), path.clone());
        let untracked = f.untracked();

        let small = |id: (&'static str, usize), label: &'static str| {
            div()
                .id(id)
                .flex_none()
                .w(px(22.))
                .h(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .cursor_pointer()
                .text_color(theme::dim())
                .hover(|s| s.bg(theme::border()).text_color(theme::text()))
                .child(label)
        };

        let actions = div()
            .flex_none()
            .flex()
            .items_center()
            .invisible()
            .group_hover("file-row", |s| s.visible())
            .when(!staged, |d| {
                d.child(small(("disc", id.1), "↶").on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    this.request_op(Op::Discard { path: p1.clone(), untracked }, w, cx);
                })))
            })
            .child(
                small(("act", id.1), if staged { "−" } else { "+" }).on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    let op = if staged { Op::Unstage(vec![p2.clone()]) } else { Op::Stage(vec![p2.clone()]) };
                    this.exec_op(op, w, cx);
                })),
            );

        div()
            .id(id)
            .group("file-row")
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(26.))
            .cursor_pointer()
            .when(active, |d| d.bg(theme::selected()))
            .hover(|s| s.bg(theme::hover()))
            .on_click(cx.listener(move |this, _, w, cx| {
                let _ = &p3;
                this.show_diff(target.clone(), w, cx)
            }))
            .child(status_badge(letter))
            .child(path_label(&path, &self.find, &find_target))
            .child(actions)
    }

    fn staging_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.snap.clone().expect("snap");
        let unstaged: Vec<&FileStatus> = snap.status.iter().filter(|f| f.unstaged() && !f.conflicted()).collect();
        let conflicted: Vec<&FileStatus> = snap.status.iter().filter(|f| f.conflicted()).collect();
        let staged: Vec<&FileStatus> = snap.status.iter().filter(|f| f.staged()).collect();

        let group_header = |title: String, label: &'static str, id: &'static str, op: Op, enabled: bool, cx: &mut Context<Self>| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .px_3()
                .h(px(32.))
                .bg(theme::panel_alt())
                .border_y_1()
                .border_color(theme::border())
                .child(section_title(title))
                .when(enabled, |d| {
                    d.child(
                        div()
                            .id(id)
                            .px_2()
                            .py(px(2.))
                            .rounded_md()
                            .cursor_pointer()
                            .text_size(px(11.))
                            .text_color(theme::accent())
                            .hover(|s| s.bg(theme::hover()))
                            .on_click(cx.listener(move |this, _, w, cx| this.exec_op(op.clone(), w, cx)))
                            .child(label),
                    )
                })
        };

        let cf_rows: Vec<AnyElement> = conflicted
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let path = f.path.clone();
                let active = self.resolver.as_ref().is_some_and(|r| r.path == f.path);
                div()
                    .id(("cfl", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .h(px(26.))
                    .cursor_pointer()
                    .when(active, |d| d.bg(theme::selected()))
                    .hover(|s| s.bg(theme::hover()))
                    .on_click(cx.listener(move |this, _, w, cx| this.open_resolver(path.clone(), w, cx)))
                    .child(status_badge('!'))
                    .child(path_label(&f.path, &self.find, &MatchTarget::WipConflicted(i)))
                    .child(div().flex_none().text_size(px(11.)).text_color(theme::red()).child("Resolve →"))
                    .into_any_element()
            })
            .collect();
        let un_rows: Vec<AnyElement> = unstaged
            .iter()
            .enumerate()
            .map(|(i, f)| self.file_row(("uf", i), f, false, MatchTarget::WipUnstaged(i), cx).into_any_element())
            .collect();
        let st_rows: Vec<AnyElement> = staged
            .iter()
            .enumerate()
            .map(|(i, f)| self.file_row(("sf", i), f, true, MatchTarget::WipStaged(i), cx).into_any_element())
            .collect();

        let can_commit = (!staged.is_empty() || self.amend)
            && (self.amend || !self.summary.read(cx).is_empty())
            && self.busy.is_none();
        let summary_len = self.summary.read(cx).text().chars().count();
        let branch = snap.head_branch.clone().unwrap_or_else(|| "detached HEAD".into());
        let commit_label = if self.amend { format!("Amend commit on {branch}") } else { format!("Commit changes to {} file{}", staged.len(), if staged.len() == 1 { "" } else { "s" }) };

        let form = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .border_t_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(section_title("COMMIT MESSAGE"))
                    .child(div().text_size(px(11.)).text_color(if summary_len > 72 { theme::yellow() } else { theme::faint() }).child(format!("{summary_len}/72"))),
            )
            .child(self.summary.clone())
            .child(self.description.clone())
            .child(
                div()
                    .id("amend")
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(theme::dim())
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_amend(w, cx)))
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(14.))
                            .rounded_sm()
                            .border_1()
                            .border_color(if self.amend { theme::accent() } else { theme::faint() })
                            .when(self.amend, |d| d.bg(theme::accent()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.))
                            .text_color(rgb(0xffffff))
                            .child(if self.amend { "✓" } else { "" }),
                    )
                    .child("Amend previous commit"),
            )
            .child(
                primary_button("commit-btn", commit_label, can_commit)
                    .when(can_commit, |d| d.on_click(cx.listener(|this, _, w, cx| this.commit(w, cx)))),
            )
            .child(div().text_size(px(11.)).text_color(theme::faint()).child(format!("{MOD}↵ to commit")));

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{} changed file{} on {branch}", snap.status.len(), if snap.status.len() == 1 { "" } else { "s" }))),
            )
            .child(with_scrollbar(
                "wip-bar",
                self.wip_scroll.clone(),
                div()
                    .id("wip-scroll")
                    .size_full()
                    .track_scroll(&self.wip_scroll)
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .when(!conflicted.is_empty(), |d| {
                        d.child(group_header(format!("CONFLICTED FILES ({})", conflicted.len()), "", "conflict-hdr", Op::StageAll, false, cx))
                            .children(cf_rows)
                    })
                    .child(group_header(format!("UNSTAGED FILES ({})", unstaged.len()), "Stage all", "stage-all", Op::StageAll, !unstaged.is_empty(), cx))
                    .children(un_rows)
                    .child(group_header(format!("STAGED FILES ({})", staged.len()), "Unstage all", "unstage-all", Op::UnstageAll, !staged.is_empty(), cx))
                    .children(st_rows),
            ))
            .child(form)
    }

    // ───────────────────────────── conflict resolver ─────────────────────────────

    fn resolver_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let r = self.resolver.as_ref().expect("resolver");
        let total = conflict::conflict_count(&r.segments);
        let left = conflict::unresolved_count(&r.segments);
        let can_save = total > 0 && left == 0;
        let (pa, pb, pc) = (r.path.clone(), r.path.clone(), r.path.clone());

        let header = div()
            .flex_none()
            .h(px(40.))
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .bg(theme::panel())
            .border_b_1()
            .border_color(theme::border())
            .child(button("rv-back", "← Back").on_click(cx.listener(|this, _, _, cx| {
                this.resolver = None;
                this.refresh_find(true);
                cx.notify();
            })))
            .child(div().font_family(MONO).text_size(px(12.)).child(hl_text(r.path.clone(), &self.find, &MatchTarget::ResolverHeader)))
            .child(
                div()
                    .px_2()
                    .rounded_md()
                    .bg(with_alpha(theme::red(), 0.18))
                    .text_color(theme::red())
                    .text_size(px(11.))
                    .child(conflict_desc(r.xy)),
            )
            .child(div().flex_1())
            .when(total > 0, |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(if left == 0 { theme::green() } else { theme::yellow() })
                        .child(format!("{} of {total} resolved", total - left)),
                )
            })
            .child(button("rv-ours", "Take ours (file)").on_click(cx.listener(move |this, _, w, cx| {
                this.resolver_op(Op::TakeSide { path: pa.clone(), ours: true }, w, cx)
            })))
            .child(button("rv-theirs", "Take theirs (file)").on_click(cx.listener(move |this, _, w, cx| {
                this.resolver_op(Op::TakeSide { path: pb.clone(), ours: false }, w, cx)
            })))
            .child(
                primary_button("rv-save", "Save & stage", can_save)
                    .px_4()
                    .when(can_save, |d| d.on_click(cx.listener(|this, _, w, cx| this.save_resolver(w, cx)))),
            )
            .child(self.find_trigger_btn("rv-find-btn", cx));

        let body: AnyElement = if r.loading {
            div().p_4().text_color(theme::dim()).child("Reading file…").into_any_element()
        } else if r.binary || r.missing || total == 0 {
            let msg = if r.binary {
                "This file is binary, so it cannot be merged block by block. Pick a whole side above."
            } else if r.missing {
                "The file does not exist in the working tree (it was deleted on one side). Keep it by taking a side above, or confirm the deletion."
            } else {
                "No conflict markers were found in this file. If it already looks right, mark it as resolved."
            };
            let (pk, pd) = (pc.clone(), pc.clone());
            div()
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .child(div().text_color(theme::dim()).child(msg))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .when(!r.missing, |d| {
                            d.child(button("rv-keep", "Mark as resolved (stage)").on_click(cx.listener(move |this, _, w, cx| {
                                this.resolver_op(Op::ResolveKeep(pk.clone()), w, cx)
                            })))
                        })
                        .child(button("rv-del", "Delete file").on_click(cx.listener(move |this, _, w, cx| {
                            this.resolver_op(Op::ResolveDelete(pd.clone()), w, cx)
                        }))),
                )
                .into_any_element()
        } else {
            let mut col = div().id("resolver-scroll").size_full().track_scroll(&self.resolver_scroll).overflow_y_scroll().flex().flex_col().gap_3().p_3();
            let mut n = 0;
            for (i, seg) in r.segments.iter().enumerate() {
                match seg {
                    Segment::Text(lines) => {
                        let first = i == 0;
                        let last = i + 1 == r.segments.len();
                        col = col.child(context_block(lines, i, first, last, &self.find));
                    }
                    Segment::Conflict(c) => {
                        n += 1;
                        col = col.child(self.conflict_card(i, n, c, cx));
                    }
                }
            }
            with_scrollbar("resolver-bar", self.resolver_scroll.clone(), col).into_any_element()
        };

        div().size_full().flex().flex_col().child(header).child(div().flex_1().min_h_0().child(body))
    }

    fn conflict_card(&self, i: usize, n: usize, c: &conflict::Conflict, cx: &mut Context<Self>) -> impl IntoElement {
        let editing = self.resolver.as_ref().is_some_and(|r| r.editing == Some(i));
        let resolved = c.choice != Choice::Unresolved;
        let status = match &c.choice {
            Choice::Unresolved => "Unresolved".to_string(),
            Choice::Ours => "Resolved: ours".into(),
            Choice::Theirs => "Resolved: theirs".into(),
            Choice::Both => "Resolved: ours + theirs".into(),
            Choice::BothReversed => "Resolved: theirs + ours".into(),
            Choice::Custom(_) => "Resolved: edited by hand".into(),
        };
        let accent = if resolved { theme::green() } else { theme::yellow() };
        let ours_title = format!("Ours  ·  {}", if c.ours_label.is_empty() { "current" } else { &c.ours_label });
        let theirs_title = format!("Theirs  ·  {}", if c.theirs_label.is_empty() { "incoming" } else { &c.theirs_label });
        let side = |id: &'static str, title: String, lines: &[String], tint: Rgba, chosen: bool, ours: bool| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .rounded_md()
                .overflow_hidden()
                .border_1()
                .border_color(if chosen { theme::accent() } else { theme::border() })
                .child(div().px_2().h(px(22.)).flex().items_center().bg(with_alpha(tint, 0.22)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(
                    div()
                        .id((id, i))
                        .py_1()
                        .bg(with_alpha(tint, 0.08))
                        .overflow_x_scroll()
                        .children(lines.iter().enumerate().map(|(li, l)| {
                            let target = if ours {
                                MatchTarget::ResolverOurs { seg: i, line: li }
                            } else {
                                MatchTarget::ResolverTheirs { seg: i, line: li }
                            };
                            mono_row(l, None, &self.find, &target)
                        }))
                        .when(lines.is_empty(), |d| d.child(div().px_2().h(px(18.)).text_size(px(11.)).text_color(theme::faint()).child("(empty)"))),
                )
        };
        let mini = |id: &'static str, label: &'static str| button((id, i), label).h(px(24.)).px_2();

        let mut card = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded_lg()
            .bg(theme::panel())
            .border_1()
            .border_color(with_alpha(accent, 0.55))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().font_weight(FontWeight::BOLD).child(format!("Conflict {n}")))
                    .child(div().text_size(px(11.)).text_color(accent).child(status))
                    .child(div().flex_1())
                    .child(mini("cb-o", "Accept ours").on_click(cx.listener(move |this, _, _, cx| this.set_choice(i, Choice::Ours, cx))))
                    .child(mini("cb-t", "Accept theirs").on_click(cx.listener(move |this, _, _, cx| this.set_choice(i, Choice::Theirs, cx))))
                    .child(mini("cb-b", "Both").on_click(cx.listener(move |this, _, _, cx| this.set_choice(i, Choice::Both, cx))))
                    .child(mini("cb-r", "Both (reversed)").on_click(cx.listener(move |this, _, _, cx| this.set_choice(i, Choice::BothReversed, cx))))
                    .child(mini("cb-e", "Edit…").on_click(cx.listener(move |this, _, w, cx| this.start_edit(i, w, cx)))),
            );

        if editing {
            card = card
                .child(self.edit_input.clone())
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(button(("ed-c", i), "Cancel").on_click(cx.listener(|this, _, w, cx| this.cancel_edit(w, cx))))
                        .child(
                            primary_button(("ed-a", i), "Use this text", true)
                                .px_4()
                                .on_click(cx.listener(|this, _, w, cx| this.apply_edit(w, cx))),
                        ),
                );
        } else {
            card = card.child(
                div()
                    .flex()
                    .gap_2()
                    .child(side("ours-col", ours_title, &c.ours, theme::green(), matches!(c.choice, Choice::Ours | Choice::Both | Choice::BothReversed), true))
                    .child(side("theirs-col", theirs_title, &c.theirs, theme::accent(), matches!(c.choice, Choice::Theirs | Choice::Both | Choice::BothReversed), false)),
            );
            if let Some(res) = c.resolved_text() {
                let lines: Vec<String> = res.split_inclusive('\n').map(str::to_string).collect();
                card = card.child(
                    div()
                        .rounded_md()
                        .overflow_hidden()
                        .border_1()
                        .border_color(with_alpha(theme::green(), 0.5))
                        .child(div().px_2().h(px(22.)).flex().items_center().bg(with_alpha(theme::green(), 0.18)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).child("Result"))
                        .child(
                            div()
                                .id(("res-col", i))
                                .py_1()
                                .overflow_x_scroll()
                                .children(lines.iter().enumerate().map(|(li, l)| mono_row(l, None, &self.find, &MatchTarget::ResolverResult { seg: i, line: li })))
                                .when(lines.is_empty(), |d| d.child(div().px_2().h(px(18.)).text_size(px(11.)).text_color(theme::faint()).child("(nothing — these lines are removed)"))),
                        ),
                );
            }
        }
        card
    }

    // ───────────────────────────── overlays ─────────────────────────────

    fn menu_overlay(&self, viewport: Size<Pixels>, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let menu = self.menu.as_ref()?;
        const W: f32 = 270.0;
        let h: f32 = menu.items.iter().map(|i| if i.action.is_some() { 28.0 } else { 9.0 }).sum::<f32>() + 8.0;
        let x = menu.pos.x.min(viewport.width - px(W + 8.)).max(px(4.));
        let y = menu.pos.y.min(viewport.height - px(h + 8.)).max(px(4.));

        let mut list = div()
            .absolute()
            .left(x)
            .top(y)
            .w(px(W))
            .py_1()
            .rounded_lg()
            .bg(theme::panel_alt())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .occlude();
        for (i, item) in menu.items.iter().enumerate() {
            match item.action.clone() {
                None => list = list.child(div().my(px(4.)).h(px(1.)).bg(theme::border())),
                Some(action) => {
                    let danger = matches!(&action, MenuAction::Run(op) if op.is_destructive());
                    list = list.child(
                        div()
                            .id(("mi", i))
                            .h(px(28.))
                            .mx_1()
                            .px_3()
                            .flex()
                            .items_center()
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(if danger { theme::red() } else { theme::text() })
                            .hover(|s| s.bg(theme::selected()))
                            .on_click(cx.listener(move |this, _, w, cx| this.run_menu_action(action.clone(), w, cx)))
                            .child(item.label.clone()),
                    );
                }
            }
        }
        Some(
            div()
                .absolute()
                .size_full()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }))
                .child(list),
        )
    }

    fn picker_overlay(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        use crate::picker::{Item, Stage, browse_loc, join_browse_path};
        let p = self.picker.as_ref()?;
        let rows = self.picker_rows(cx);
        let mut header: Option<String> = None;
        let mut browse_header: Option<(Option<String>, String)> = None;
        let mut hint = "↑↓ select   Enter choose   Esc close".to_string();
        let mut status: Option<(String, bool)> = None;
        let mut loading: Option<String> = None;
        let mut input = self.prompt_input.clone();
        let mut show_rows = true;
        let mut current_dir_is_repo = false;
        let is_renaming = matches!(p.stage, Stage::RenameHost { .. });
        let checked_repos_n = match &p.stage {
            Stage::Browse { .. } | Stage::Hosts => p.checked_repos.len(),
            _ => 0,
        };
        let select_all_state = self.picker_browse_select_all_state(cx);
        match &p.stage {
            Stage::Hosts => {
                if checked_repos_n > 0 {
                    hint = format!("{checked_repos_n} selected   Enter choose   {MOD}Enter open selected   Esc close");
                }
            }
            Stage::Connecting { host } => {
                status = Some((format!("Connecting to {}…", crate::remote::host_label_with_target(host)), false));
                show_rows = false;
            }
            Stage::Password { host, error, .. } => {
                header = Some(format!("Password for {}", crate::remote::host_label_with_target(host)));
                status = error.clone().map(|e| (e, true));
                input = self.password_input.clone();
                show_rows = false;
                hint = "Enter connect   Esc back   (kept in memory only, until you quit)".into();
            }
            Stage::RenameHost { target, .. } => {
                header = Some(format!("Name SSH host  ·  {target}"));
                show_rows = false;
                status = Some((
                    "Give this host a friendly name so it's easy to pick next time. Leave empty to use the original address.".into(),
                    false,
                ));
                hint = "Enter save   Esc cancel".into();
            }
            Stage::Repos => {
                let n = p.cloud.accounts.len();
                header = Some(if n == 0 {
                    "Link an account to pick repositories from a list".to_string()
                } else {
                    p.cloud.accounts.iter().map(|a| a.label()).collect::<Vec<_>>().join("   ")
                });
                status = if let Some(e) = p.cloud.errors.first() {
                    Some((e.clone(), true))
                } else if n > 0 && p.cloud.pending == 0 && p.cloud.repos.is_empty() {
                    Some(("No repositories found. Only projects you are a member of are listed (a group membership counts).".into(), false))
                } else {
                    None
                };
                if !p.cloud.loading.is_empty() {
                    let found = p.cloud.repos.len();
                    loading = Some(format!(
                        "Loading {}…{}",
                        p.cloud.loading.join(", "),
                        if found > 0 { format!("   ({found} repositories so far)") } else { String::new() }
                    ));
                }
                hint = match (n, p.cloud.checked.len()) {
                    (0, _) => "↑↓ select   Enter choose   Esc close".into(),
                    (_, 0) => format!("↑↓ select   Enter tick/untick   {MOD}Enter clone   Esc close   (type “sign out” to remove an account)"),
                    (_, k) => format!("{k} selected   Enter tick/untick   {MOD}Enter clone selected   Esc close"),
                };
            }
            Stage::SignIn { provider, code, error } => {
                header = Some(format!("Sign in to {}", provider.name()));
                show_rows = false;
                status = Some(match (error, code) {
                    (Some(e), _) => (e.clone(), true),
                    (None, Some(c)) => (
                        format!(
                            "Enter the code {} at {}. The code is already copied, and your browser should have opened. Waiting for you to approve… (the code is valid for {} minutes)",
                            c.user_code, c.verification_uri, (c.expires_in / 60).max(1)
                        ),
                        false,
                    ),
                    (None, None) => ("Contacting the sign-in server…".into(), false),
                });
                hint = "Esc cancel".into();
            }
            Stage::GitLabHost => {
                header = Some("Add a GitLab account with an access token".into());
                show_rows = false;
                status = Some(("Type the address of your GitLab server (gitlab.com works too), then press Enter.".into(), false));
                hint = "Enter continue   Esc back".into();
            }
            Stage::GitLabToken { host, error } => {
                header = Some(format!("Access token for {host}"));
                input = self.password_input.clone();
                show_rows = false;
                status = Some(match error {
                    Some(e) => (e.clone(), true),
                    None => (
                        "Create a token with the read_api, read_repository and write_repository permissions (your browser opened the page), paste it here and press Enter.".into(),
                        false,
                    ),
                });
                hint = "Enter sign in   Esc back   (the token is kept in the system keychain)".into();
            }
            Stage::Browse { host, listing, error } => {
                let path = listing.as_ref().map_or("…", |l| l.path.as_str()).to_string();
                current_dir_is_repo = listing.as_ref().is_some_and(|l| l.is_repo);
                browse_header = Some((host.clone(), path));
                status = match (error, listing) {
                    (Some(e), _) => Some((e.clone(), true)),
                    (None, None) => Some(("Loading folders…".into(), false)),
                    (None, Some(l)) if l.dirs.is_empty() => Some(("No sub-folders".into(), false)),
                    _ => None,
                };
                hint = if checked_repos_n > 0 {
                    format!("{checked_repos_n} selected   Enter select/deselect   {MOD}Enter open selected   Esc back")
                } else {
                    format!("Enter select repo / open folder   {MOD}Enter open   Esc back")
                };
            }
        }
        let selected = p.selected;
        let checked_n = if matches!(p.stage, Stage::Repos) { p.cloud.checked.len() } else { 0 };
        let browse_ctx = match &p.stage {
            Stage::Browse { host, listing: Some(l), .. } => Some((host.as_deref(), l.path.as_str())),
            _ => None,
        };
        let mut list = div().id("picker-list").flex().flex_col().max_h(px(360.)).overflow_y_scroll().track_scroll(&self.picker_scroll);
        if show_rows {
            for (i, r) in rows.iter().enumerate() {
                let sel = i == selected;
                let (icon, checked_icon) = match &r.item {
                    Item::BrowseLocal => ("⌂", false),
                    Item::Parent => ("↰", false),
                    Item::Dir { name, is_repo: true } => {
                        let ticked = browse_ctx.is_some_and(|(h, dir)| {
                            p.checked_repos.contains(&browse_loc(h, &join_browse_path(h, dir, name)))
                        });
                        (if ticked { "☑" } else { "☐" }, ticked)
                    }
                    Item::Dir { .. } => ("▸", false),
                    Item::Host { .. } | Item::Connect(_) => ("⌁", false),
                    Item::Recent(_) | Item::OpenLoc(_) | Item::Local(_) => ("●", false),
                    Item::GoTo(_) => ("→", false),
                    Item::Repo(r) => {
                        let ticked = p.cloud.checked.contains(&r.key());
                        (if ticked { "☑" } else { "☐" }, ticked)
                    }
                    Item::AddAccount(..) | Item::AddToken(_) => ("＋", false),
                    Item::SignOut(_) => ("⎋", false),
                };
                let host_actions = match &r.item {
                    Item::Host { target, saved } => Some((target.clone(), *saved)),
                    _ => None,
                };
                list = list.child(
                    div()
                        .id(("picker-row", i))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .h(px(30.))
                        .cursor_pointer()
                        .when(sel, |d| d.bg(theme::selected()))
                        .hover(|s| s.bg(theme::hover()))
                        .child(
                            div()
                                .w(px(14.))
                                .text_color(if checked_icon { theme::accent() } else { theme::dim() })
                                .child(icon),
                        )
                        .child(div().flex_none().text_color(theme::text()).child(r.title.clone()))
                        .when_some(r.badge, |d, b| {
                            d.child(div().px_1().rounded_sm().bg(theme::panel_alt()).text_size(px(10.)).text_color(theme::accent()).child(b))
                        })
                        .child(div().flex_1().min_w_0().truncate().text_size(px(11.)).text_color(theme::faint()).child(r.detail.clone()))
                        .when_some(host_actions, |d, (target, saved)| {
                            let t_rename = target.clone();
                            let t_remove = target;
                            d.child(
                                div()
                                    .id(("picker-rename", i))
                                    .flex_none()
                                    .px_2()
                                    .h(px(20.))
                                    .flex()
                                    .items_center()
                                    .rounded_sm()
                                    .text_size(px(11.))
                                    .text_color(theme::dim())
                                    .hover(|s| s.bg(theme::panel_alt()).text_color(theme::text()))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        cx.stop_propagation();
                                        this.picker_start_rename(t_rename.clone(), w, cx);
                                    }))
                                    .child("Rename"),
                            )
                            .when(saved, |d| {
                                d.child(
                                    div()
                                        .id(("picker-forget", i))
                                        .flex_none()
                                        .w(px(20.))
                                        .h(px(20.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_sm()
                                        .text_size(px(12.))
                                        .text_color(theme::faint())
                                        .hover(|s| s.bg(theme::panel_alt()).text_color(theme::red()))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.picker_remove_saved_host(t_remove.clone(), cx);
                                        }))
                                        .child("×"),
                                )
                            })
                        })
                        .on_click(cx.listener(move |this, ev: &ClickEvent, w, cx| {
                            this.picker_click_row(i, ev.click_count(), w, cx);
                        })),
                );
            }
            if rows.is_empty() && status.is_none() {
                list = list.child(div().px_3().py_2().text_color(theme::faint()).child("No matches"));
            }
        }
        Some(
            div()
                .absolute()
                .size_full()
                .occlude()
                .bg(rgba(0x00000088))
                .flex()
                .items_start()
                .justify_center()
                .pt(px(90.))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, w, cx| this.close_picker(w, cx)))
                .child(
                    div()
                        .w(px(640.))
                        .flex()
                        .flex_col()
                        .rounded_lg()
                        .bg(theme::panel())
                        .border_1()
                        .border_color(theme::border())
                        .shadow_lg()
                        .overflow_hidden()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .when_some(browse_header, |d, (host, path)| {
                            let path_title = match host.as_deref() {
                                Some(h) => {
                                    let display = crate::remote::host_display_name(h);
                                    if display != h { format!("{display} ({h}):{path}") } else { format!("{h}:{path}") }
                                }
                                None => crate::remote::compact_local_path(std::path::Path::new(&path)),
                            };
                            let back_label = if host.is_some() { "← Hosts" } else { "← Back" };
                            d.child(
                                div()
                                    .px_3()
                                    .pt_2()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("picker-hosts-back")
                                            .flex_none()
                                            .px_2()
                                            .h(px(20.))
                                            .flex()
                                            .items_center()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .bg(theme::panel_alt())
                                            .border_1()
                                            .border_color(theme::border())
                                            .text_size(px(11.))
                                            .text_color(theme::dim())
                                            .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                                            .on_click(cx.listener(|this, _, w, cx| this.picker_back(w, cx)))
                                            .child(back_label),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(11.))
                                            .font_family(MONO)
                                            .text_color(theme::dim())
                                            .child(path_title),
                                    )
                                    .when_some(select_all_state, |d, (count, all_selected)| {
                                        let label = if all_selected {
                                            "Deselect all".to_string()
                                        } else {
                                            format!("Select all ({count})")
                                        };
                                        d.child(
                                            div()
                                                .id("picker-select-all")
                                                .flex_none()
                                                .px_2()
                                                .h(px(20.))
                                                .flex()
                                                .items_center()
                                                .rounded_sm()
                                                .cursor_pointer()
                                                .bg(theme::panel_alt())
                                                .border_1()
                                                .border_color(theme::border())
                                                .text_size(px(11.))
                                                .text_color(theme::dim())
                                                .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                                                .on_click(cx.listener(|this, _, _, cx| this.picker_toggle_all_visible_repos(cx)))
                                                .child(label),
                                        )
                                    })
                                    .when_some(host, |d, h| {
                                        let named = crate::remote::host_display_name(&h) != h;
                                        d.child(
                                            div()
                                                .id("picker-browse-rename")
                                                .flex_none()
                                                .px_2()
                                                .h(px(20.))
                                                .flex()
                                                .items_center()
                                                .rounded_sm()
                                                .cursor_pointer()
                                                .bg(theme::panel_alt())
                                                .border_1()
                                                .border_color(theme::border())
                                                .text_size(px(11.))
                                                .text_color(theme::dim())
                                                .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                                                .on_click(cx.listener(move |this, _, w, cx| {
                                                    this.picker_start_rename(h.clone(), w, cx);
                                                }))
                                                .child(if named { "Rename" } else { "Name host" }),
                                        )
                                    }),
                            )
                        })
                        .when_some(header, |d, h| {
                            d.child(div().px_3().pt_2().text_size(px(11.)).font_family(MONO).text_color(theme::dim()).child(h))
                        })
                        .child(div().px_3().py_2().border_b_1().border_color(theme::border()).child(input))
                        .when_some(status, |d, (s, err)| {
                            d.child(div().px_3().py_2().text_color(if err { theme::red() } else { theme::dim() }).child(s))
                        })
                        .when_some(loading, |d, text| {
                            d.child(
                                div()
                                    .px_3()
                                    .py_2()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_color(theme::dim())
                                    .child(spinner())
                                    .child(div().flex_1().truncate().child(text)),
                            )
                        })
                        .child(div().relative().child(list).child(scrollbar("picker-bar", self.picker_scroll.clone())))
                        .child(
                            div()
                                .px_3()
                                .h(px(28.))
                                .flex()
                                .items_center()
                                .gap_2()
                                .border_t_1()
                                .border_color(theme::border())
                                .text_size(px(11.))
                                .text_color(theme::faint())
                                .child(div().flex_1().truncate().child(hint))
                                .when(is_renaming, |d| {
                                    d.child(
                                        div()
                                            .id("picker-save-rename")
                                            .flex_none()
                                            .px_2()
                                            .h(px(20.))
                                            .flex()
                                            .items_center()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .bg(theme::accent())
                                            .text_color(rgb(0xffffff))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .hover(|s| s.opacity(0.88))
                                            .on_click(cx.listener(|this, _, w, cx| this.picker_submit_rename(w, cx)))
                                            .child("Save"),
                                    )
                                })
                                .when(checked_repos_n > 0, |d| {
                                    let label = if checked_repos_n == 1 {
                                        "Open 1 repo".to_string()
                                    } else {
                                        format!("Open {checked_repos_n} repos")
                                    };
                                    d.child(
                                        div()
                                            .id("picker-clear-remote")
                                            .flex_none()
                                            .px_2()
                                            .h(px(20.))
                                            .flex()
                                            .items_center()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .text_color(theme::dim())
                                            .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                                            .on_click(cx.listener(|this, _, _, cx| this.picker_clear_checked(cx)))
                                            .child("Clear"),
                                    )
                                    .child(
                                        div()
                                            .id("picker-open-remote-selected")
                                            .flex_none()
                                            .px_2()
                                            .h(px(20.))
                                            .flex()
                                            .items_center()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .bg(theme::accent())
                                            .text_color(rgb(0xffffff))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .hover(|s| s.opacity(0.88))
                                            .on_click(cx.listener(|this, _, w, cx| this.picker_open_selected(w, cx)))
                                            .child(label),
                                    )
                                })
                                .when(checked_repos_n == 0 && current_dir_is_repo, |d| {
                                    d.child(
                                        div()
                                            .id("picker-open-current-repo")
                                            .flex_none()
                                            .px_2()
                                            .h(px(20.))
                                            .flex()
                                            .items_center()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .bg(theme::accent())
                                            .text_color(rgb(0xffffff))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .hover(|s| s.opacity(0.88))
                                            .on_click(cx.listener(|this, _, w, cx| this.picker_open_current_dir(w, cx)))
                                            .child("Open this repo"),
                                    )
                                })
                                .when(checked_n > 0, |d| {
                                    d.child(
                                        div()
                                            .id("picker-clone-selected")
                                            .flex_none()
                                            .px_2()
                                            .h(px(20.))
                                            .flex()
                                            .items_center()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .bg(theme::accent())
                                            .text_color(rgb(0xffffff))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .hover(|s| s.opacity(0.88))
                                            .on_click(cx.listener(|this, _, w, cx| this.picker_clone_selected(w, cx)))
                                            .child(format!("Clone {checked_n} selected")),
                                    )
                                }),
                        ),
                ),
        )
    }

    fn prompt_overlay(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let p = self.prompt.as_ref()?;
        let confirm_text = match &p.kind {
            PromptKind::Confirm { text, .. } => Some(text.clone()),
            _ => None,
        };
        let danger = matches!(&p.kind, PromptKind::Confirm { .. });
        let is_open_path = matches!(&p.kind, PromptKind::OpenRemote);
        let is_clone = matches!(&p.kind, PromptKind::Clone);
        let tag_remote = if matches!(&p.kind, PromptKind::NewTag { .. }) {
            self.snap.as_ref().and_then(|s| s.remotes.first().cloned())
        } else {
            None
        };
        let multi = is_clone && !self.clone_multi.is_empty();
        let ok_label = if tag_remote.is_some() && self.push_tag_on_create {
            "Create & Push".to_string()
        } else {
            p.ok_label.clone()
        };
        let clone_preview = if is_clone {
            let name = git::repo_name_from_url(&crate::picker::halfwidth(self.prompt_input.read(cx).text()));
            let dir = crate::picker::halfwidth(self.clone_dest_input.read(cx).text().trim());
            if multi {
                if dir.is_empty() { String::new() } else { format!("Will create a folder for each repository in {}", crate::remote::expand_tilde(&dir).display()) }
            } else if name.is_empty() || dir.is_empty() {
                String::new()
            } else {
                format!("Will create {}", crate::remote::expand_tilde(&dir).join(name).display())
            }
        } else {
            String::new()
        };
        let mut ok = div()
            .id("prompt-ok")
            .px_4()
            .h(px(30.))
            .flex()
            .items_center()
            .rounded_md()
            .cursor_pointer()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(0xffffff))
            .bg(if danger { theme::red() } else { theme::accent() })
            .hover(|s| s.opacity(0.88))
            .child(ok_label);
        ok = ok.on_click(cx.listener(|this, _, w, cx| this.submit_prompt(w, cx)));

        let _ = git::LOG_LIMIT;
        Some(
            div()
                .absolute()
                .size_full()
                .occlude()
                .bg(rgba(0x00000088))
                .flex()
                .items_start()
                .justify_center()
                .pt(px(120.))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, w, cx| this.close_prompt(w, cx)))
                .child(
                    div()
                        .w(px(if is_clone { 560. } else { 420. }))
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .rounded_lg()
                        .bg(theme::panel())
                        .border_1()
                        .border_color(theme::border())
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(div().font_weight(FontWeight::BOLD).text_size(px(15.)).child(p.title.clone()))
                        .map(|d| match confirm_text {
                            Some(t) => d.child(div().text_color(theme::dim()).child(t)),
                            None => d
                                .when(!multi, |d| d.child(self.prompt_input.clone()))
                                .when_some(tag_remote, |d, remote| {
                                    let checked = self.push_tag_on_create;
                                    d.child(
                                        div()
                                            .id("tag-push-toggle")
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .cursor_pointer()
                                            .text_size(px(12.))
                                            .text_color(theme::dim())
                                            .on_click(cx.listener(|this, _, _, cx| this.toggle_push_tag_on_create(cx)))
                                            .child(
                                                div()
                                                    .w(px(14.))
                                                    .h(px(14.))
                                                    .rounded_sm()
                                                    .border_1()
                                                    .border_color(if checked { theme::accent() } else { theme::faint() })
                                                    .when(checked, |d| d.bg(theme::accent()))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(10.))
                                                    .text_color(rgb(0xffffff))
                                                    .child(if checked { "✓" } else { "" }),
                                            )
                                            .child(format!("Also push tag to {remote}")),
                                    )
                                })
                                .when(multi, |d| {
                                    let names = crate::app::clone_folder_names(&self.clone_multi);
                                    let shown = names.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
                                    let more = names.len().saturating_sub(6);
                                    d.child(
                                        div()
                                            .px_3()
                                            .py_2()
                                            .rounded_md()
                                            .bg(theme::panel_alt())
                                            .border_1()
                                            .border_color(theme::border())
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(div().font_weight(FontWeight::BOLD).child(format!("{} repositories selected", names.len())))
                                            .child(div().text_size(px(12.)).text_color(theme::dim()).child(if more > 0 { format!("{shown} and {more} more") } else { shown })),
                                    )
                                })
                                .when(is_clone, |d| {
                                    d.child(
                                        div().flex().child(
                                            button("clone-accounts", "Choose from my accounts…")
                                                .on_click(cx.listener(|this, _, w, cx| this.open_repo_browser(w, cx))),
                                        ),
                                    )
                                })
                                .when(is_clone, |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(div().text_size(px(11.)).text_color(theme::dim()).child("Clone into folder"))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(div().flex_1().child(self.clone_dest_input.clone()))
                                                    .child(button("clone-browse", "Browse…").on_click(cx.listener(|this, _, w, cx| this.browse_clone_dest(w, cx)))),
                                            )
                                            .child(
                                                div()
                                                    .h(px(16.))
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_ellipsis()
                                                    .text_size(px(11.))
                                                    .text_color(theme::faint())
                                                    .child(clone_preview.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(theme::dim())
                                                    .child(if multi { "Each repository is cloned with the account it was listed under." } else { "HTTPS or SSH address. Sign-in uses your SSH keys / ssh-agent or your git credential helper." }),
                                            ),
                                    )
                                })
                                .when(is_open_path, |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .text_size(px(11.))
                                            .text_color(theme::dim())
                                            .child("Accepted formats:")
                                            .child(div().font_family(MONO).child("user@host:/home/me/project     SSH (scp style)"))
                                            .child(div().font_family(MONO).child("ssh://user@host/home/me/project"))
                                            .child(div().font_family(MONO).child("myserver:~/project            host from ~/.ssh/config"))
                                            .child(div().font_family(MONO).child("/Users/me/project  or  ~/project   local folder"))
                                            .child(div().pt_1().child("SSH uses your keys / ssh-agent; password prompts are not supported.")),
                                    )
                                }),
                        })
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_2()
                                .child(button("prompt-cancel", "Cancel").on_click(cx.listener(|this, _, w, cx| this.close_prompt(w, cx))))
                                .child(ok),
                        ),
                ),
        )
    }

    /// Shown at startup when `git` cannot be run: explains how to install it.
    fn git_missing_overlay(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.git_missing {
            return None;
        }
        let cmds: &[&str] = if cfg!(target_os = "macos") {
            &["xcode-select --install", "brew install git"]
        } else if cfg!(target_os = "windows") {
            &["winget install --id Git.Git -e", "or download the installer from git-scm.com"]
        } else {
            &["sudo apt install git        (Debian, Ubuntu)", "sudo dnf install git        (Fedora)", "sudo pacman -S git         (Arch)"]
        };
        Some(
            div()
                .absolute()
                .size_full()
                .occlude()
                .bg(rgba(0x000000aa))
                .flex()
                .items_start()
                .justify_center()
                .pt(px(120.))
                .child(
                    div()
                        .w(px(520.))
                        .p_5()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .rounded_lg()
                        .bg(theme::panel())
                        .border_1()
                        .border_color(theme::border())
                        .shadow_lg()
                        .child(div().font_weight(FontWeight::BOLD).text_size(px(16.)).child("Git is not installed"))
                        .child(div().text_color(theme::dim()).child(
                            "Braid uses the git command on this computer to work with repositories, and could not find it. Install Git, then press \"Check again\".",
                        ))
                        .child(
                            div()
                                .p_3()
                                .rounded_md()
                                .bg(theme::bg())
                                .border_1()
                                .border_color(theme::border())
                                .font_family(MONO)
                                .text_size(px(12.))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(cmds.iter().map(|c| div().child(c.to_string()))),
                        )
                        .child(div().text_size(px(11.)).text_color(theme::faint()).child(
                            "Repositories on an SSH server do not need Git on this computer, so you can still continue without it.",
                        ))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_2()
                                .child(button("git-continue", "Continue without Git").on_click(cx.listener(|this, _, _, cx| {
                                    this.git_missing = false;
                                    cx.notify();
                                })))
                                .child(button("git-download", "Download Git").on_click(cx.listener(|_, _, _, cx| {
                                    cx.open_url("https://git-scm.com/downloads");
                                })))
                                .child(primary_button("git-recheck", "Check again", true).px_4().on_click(cx.listener(|this, _, _, cx| {
                                    this.git_missing = git::locate_git().is_none();
                                    cx.notify();
                                }))),
                        ),
                ),
        )
    }
}
