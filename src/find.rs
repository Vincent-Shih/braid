//! In-view text search ("Find on screen"): matches any text currently shown across the
//! center view (commit graph, diff, or conflict resolver), the right panel (commit details or
//! working-tree changes), and the left sidebar (branches, tags, stashes).

use std::ops::Range;

use crate::app::{DiffView, Resolver};
use crate::conflict::Segment;
use crate::git::{Commit, CommitDetail, RefKind, RefLabel, Snapshot, WIP};

/// Number of unchanged context lines shown at each edge of a collapsed conflict context block.
pub const CONTEXT_EDGE: usize = 3;

/// Find all non-overlapping byte ranges in `text` matching `query`.
/// Every returned range is guaranteed to lie on valid UTF-8 character boundaries of `text`.
pub fn find_ranges(text: &str, query: &str, case_sensitive: bool) -> Vec<Range<usize>> {
    if query.is_empty() || text.is_empty() {
        return Vec::new();
    }
    if case_sensitive {
        return text.match_indices(query).map(|(s, m)| s..s + m.len()).collect();
    }
    if text.is_ascii() && query.is_ascii() {
        let hay = text.as_bytes();
        let needle = query.as_bytes();
        if needle.len() > hay.len() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut i = 0;
        let last = hay.len() - needle.len();
        while i <= last {
            if hay[i..i + needle.len()].eq_ignore_ascii_case(needle) {
                out.push(i..i + needle.len());
                i += needle.len();
            } else {
                i += 1;
            }
        }
        return out;
    }

    let lower_q = query.to_lowercase();
    if lower_q.is_empty() {
        return Vec::new();
    }
    let mut lower = String::with_capacity(text.len());
    // For each byte of `lower`, store the original char's `(start, end)` byte offsets in `text`.
    let mut map: Vec<(usize, usize)> = Vec::with_capacity(text.len());
    for (orig_start, ch) in text.char_indices() {
        let orig_end = orig_start + ch.len_utf8();
        for lc in ch.to_lowercase() {
            let mut buf = [0u8; 4];
            let s = lc.encode_utf8(&mut buf);
            lower.push_str(s);
            for _ in 0..s.len() {
                map.push((orig_start, orig_end));
            }
        }
    }

    let mut out: Vec<Range<usize>> = Vec::new();
    for (ls, m) in lower.match_indices(&lower_q) {
        let le = ls + m.len();
        if ls < map.len() && le > 0 && le <= map.len() {
            let start = map[ls].0;
            let end = map[le - 1].1;
            if out.last().is_none_or(|prev| start >= prev.end) && start < end {
                out.push(start..end);
            }
        }
    }
    out
}

/// Badges rendered on a commit row (merges a local branch and its matching remote copy into one).
pub fn commit_badges(c: &Commit) -> Vec<(RefLabel, Option<String>)> {
    c.refs
        .iter()
        .filter(|r| {
            !(r.kind == RefKind::Remote
                && c.refs.iter().any(|l| {
                    l.kind == RefKind::Local
                        && r.name.split_once('/').is_some_and(|(_, b)| b == l.name)
                }))
        })
        .map(|r| {
            let also = (r.kind == RefKind::Local)
                .then(|| {
                    c.refs.iter().find_map(|x| {
                        (x.kind == RefKind::Remote)
                            .then(|| x.name.split_once('/'))
                            .flatten()
                            .filter(|(_, b)| *b == r.name)
                            .map(|(remote, _)| remote.to_string())
                    })
                })
                .flatten();
            (r.clone(), also)
        })
        .collect()
}

/// Exact text rendered inside a commit ref badge.
pub fn ref_badge_text(label: &RefLabel, also_on: Option<&str>) -> String {
    match label.kind {
        RefKind::Local => {
            let text = if label.is_head { format!("● {}", label.name) } else { label.name.clone() };
            match also_on {
                Some(remote) => format!("{text}  ·  {remote}"),
                None => text,
            }
        }
        RefKind::Remote => label.name.clone(),
        RefKind::Tag => format!("◆ {}", label.name),
        RefKind::Detached => "● HEAD".to_string(),
    }
}

/// Line indices of a `Segment::Text` block that are actually displayed by `context_block`.
pub fn visible_context_indices(n: usize, first: bool, last: bool) -> Vec<usize> {
    if n <= CONTEXT_EDGE * 2 + 2 {
        return (0..n).collect();
    }
    let mut idx = Vec::new();
    if !first {
        idx.extend(0..CONTEXT_EDGE.min(n));
    }
    if !last {
        idx.extend(n.saturating_sub(CONTEXT_EDGE)..n);
    }
    idx
}

/// Split a commit message into its displayed subject and body lines.
pub fn detail_message_parts(body: Option<&CommitDetail>, c: &Commit) -> (String, String) {
    let message = body.map(|d| d.body.as_str()).unwrap_or(c.subject.as_str());
    match message.split_once('\n') {
        Some((s, r)) => (s.to_string(), r.trim().to_string()),
        None => (message.to_string(), String::new()),
    }
}

/// Author + date string displayed in the commit detail header.
pub fn detail_author_line(body: Option<&CommitDetail>, c: &Commit) -> String {
    let author = body.map(|d| format!("{} <{}>", d.author, d.email)).unwrap_or_else(|| c.author.clone());
    format!("{author}  ·  {}", c.date)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MatchTarget {
    // Center: diff view
    DiffHeader,
    DiffLine(usize),

    // Center: conflict resolver
    ResolverHeader,
    ResolverText { seg: usize, line: usize },
    ResolverOurs { seg: usize, line: usize },
    ResolverTheirs { seg: usize, line: usize },
    ResolverResult { seg: usize, line: usize },

    // Center: commit graph
    CommitRef { row: usize, badge: usize },
    CommitSubject(usize),
    CommitAuthor(usize),
    CommitDate(usize),
    CommitSha(usize),

    // Right panel: commit details
    DetailSubject,
    DetailBody,
    DetailAuthor,
    DetailSha,
    DetailParent(usize),
    DetailFile(usize),

    // Right panel: WIP / staging
    WipConflicted(usize),
    WipUnstaged(usize),
    WipStaged(usize),

    // Left sidebar
    LocalBranch(usize),
    RemoteBranch(usize),
    Tag(usize),
    Stash(usize),
}

impl MatchTarget {
    pub fn area_label(&self) -> &'static str {
        match self {
            MatchTarget::DiffHeader | MatchTarget::DiffLine(_) => "Diff",
            MatchTarget::ResolverHeader
            | MatchTarget::ResolverText { .. }
            | MatchTarget::ResolverOurs { .. }
            | MatchTarget::ResolverTheirs { .. }
            | MatchTarget::ResolverResult { .. } => "Conflict",
            MatchTarget::CommitRef { .. }
            | MatchTarget::CommitSubject(_)
            | MatchTarget::CommitAuthor(_)
            | MatchTarget::CommitDate(_)
            | MatchTarget::CommitSha(_) => "Graph",
            MatchTarget::DetailSubject
            | MatchTarget::DetailBody
            | MatchTarget::DetailAuthor
            | MatchTarget::DetailSha
            | MatchTarget::DetailParent(_)
            | MatchTarget::DetailFile(_) => "Details",
            MatchTarget::WipConflicted(_) | MatchTarget::WipUnstaged(_) | MatchTarget::WipStaged(_) => "Changes",
            MatchTarget::LocalBranch(_)
            | MatchTarget::RemoteBranch(_)
            | MatchTarget::Tag(_)
            | MatchTarget::Stash(_) => "Sidebar",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindMatch {
    pub target: MatchTarget,
    /// 0-based occurrence index inside that field's `find_ranges(...)`.
    pub occurrence: usize,
}

#[derive(Default)]
pub struct FindState {
    pub open: bool,
    pub query: String,
    pub case_sensitive: bool,
    pub matches: Vec<FindMatch>,
    pub active: usize,
}

impl FindState {
    pub fn is_active(&self) -> bool {
        self.open && !self.query.is_empty()
    }

    pub fn current(&self) -> Option<&FindMatch> {
        self.matches.get(self.active)
    }

    pub fn active_occurrence_for(&self, target: &MatchTarget) -> Option<usize> {
        if !self.is_active() {
            return None;
        }
        self.current().filter(|m| &m.target == target).map(|m| m.occurrence)
    }

    /// Re-scan every visible area on screen and update `self.matches`.
    /// When `preserve_current` is true, tries to keep the active index on the same match.
    pub fn refresh(
        &mut self,
        snap: Option<&Snapshot>,
        selected: Option<&str>,
        detail: Option<&CommitDetail>,
        diff: Option<&DiffView>,
        resolver: Option<&Resolver>,
        sidebar_hidden: bool,
        sidebar_filter: &str,
        detail_hidden: bool,
        preserve_current: bool,
    ) {
        let prev = if preserve_current { self.current().cloned() } else { None };
        self.matches.clear();

        if !self.open || self.query.is_empty() {
            self.active = 0;
            return;
        }
        let Some(snap) = snap else {
            self.active = 0;
            return;
        };

        let q = self.query.as_str();
        let cs = self.case_sensitive;
        let mut push = |target: MatchTarget, text: &str| {
            let count = find_ranges(text, q, cs).len();
            for occurrence in 0..count {
                self.matches.push(FindMatch { target: target.clone(), occurrence });
            }
        };

        // 1. Center view (primary focus): resolver, diff, or commit graph.
        if let Some(r) = resolver {
            push(MatchTarget::ResolverHeader, &r.path);
            if !r.loading && !r.binary && !r.missing {
                let seg_len = r.segments.len();
                for (seg_ix, seg) in r.segments.iter().enumerate() {
                    match seg {
                        Segment::Text(lines) => {
                            let first = seg_ix == 0;
                            let last = seg_ix + 1 == seg_len;
                            for li in visible_context_indices(lines.len(), first, last) {
                                let t = lines[li].trim_end_matches(['\n', '\r']);
                                push(MatchTarget::ResolverText { seg: seg_ix, line: li }, t);
                            }
                        }
                        Segment::Conflict(c) => {
                            if r.editing != Some(seg_ix) {
                                for (li, l) in c.ours.iter().enumerate() {
                                    let t = l.trim_end_matches(['\n', '\r']);
                                    push(MatchTarget::ResolverOurs { seg: seg_ix, line: li }, t);
                                }
                                for (li, l) in c.theirs.iter().enumerate() {
                                    let t = l.trim_end_matches(['\n', '\r']);
                                    push(MatchTarget::ResolverTheirs { seg: seg_ix, line: li }, t);
                                }
                                if let Some(res) = c.resolved_text() {
                                    for (li, l) in res.split_inclusive('\n').enumerate() {
                                        let t = l.trim_end_matches(['\n', '\r']);
                                        push(MatchTarget::ResolverResult { seg: seg_ix, line: li }, t);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if let Some(d) = diff {
            push(MatchTarget::DiffHeader, d.target.path());
            if !d.loading && d.error.is_none() {
                for (i, line) in d.lines.iter().enumerate() {
                    push(MatchTarget::DiffLine(i), &line.text);
                }
            }
        } else {
            for (ix, c) in snap.commits.iter().enumerate() {
                let badges = commit_badges(c);
                for (bi, (r, also)) in badges.iter().take(4).enumerate() {
                    let txt = ref_badge_text(r, also.as_deref());
                    push(MatchTarget::CommitRef { row: ix, badge: bi }, &txt);
                }
                push(MatchTarget::CommitSubject(ix), &c.subject);
                push(MatchTarget::CommitAuthor(ix), &c.author);
                push(MatchTarget::CommitDate(ix), &c.date);
                if !c.is_wip() {
                    push(MatchTarget::CommitSha(ix), c.short());
                }
            }
        }

        // 2. Right panel (details or staging), when visible.
        if !detail_hidden {
            match selected {
                Some(WIP) => {
                    let mut ci = 0usize;
                    let mut ui = 0usize;
                    let mut si = 0usize;
                    for f in &snap.status {
                        if f.conflicted() {
                            push(MatchTarget::WipConflicted(ci), &f.path);
                            ci += 1;
                        }
                    }
                    for f in &snap.status {
                        if f.unstaged() && !f.conflicted() {
                            push(MatchTarget::WipUnstaged(ui), &f.path);
                            ui += 1;
                        }
                    }
                    for f in &snap.status {
                        if f.staged() {
                            push(MatchTarget::WipStaged(si), &f.path);
                            si += 1;
                        }
                    }
                }
                Some(sel) => {
                    if let Some(c) = snap.commit(sel) {
                        let body = detail.filter(|d| d.hash == sel);
                        let (subject, rest) = detail_message_parts(body, c);
                        push(MatchTarget::DetailSubject, &subject);
                        if !rest.is_empty() {
                            push(MatchTarget::DetailBody, &rest);
                        }
                        push(MatchTarget::DetailAuthor, &detail_author_line(body, c));
                        push(MatchTarget::DetailSha, c.short());
                        for (pi, p) in c.parents.iter().enumerate() {
                            push(MatchTarget::DetailParent(pi), &p[..p.len().min(7)]);
                        }
                        if let Some(d) = body {
                            for (fi, f) in d.files.iter().enumerate() {
                                push(MatchTarget::DetailFile(fi), &f.path);
                            }
                        }
                    }
                }
                None => {}
            }
        }

        // 3. Left sidebar, when visible (respecting the live sidebar filter).
        if !sidebar_hidden {
            let matches_filter = |text: &str| {
                sidebar_filter.is_empty() || !find_ranges(text, sidebar_filter, false).is_empty()
            };
            for (i, b) in snap.local.iter().enumerate() {
                if matches_filter(&b.name) {
                    push(MatchTarget::LocalBranch(i), &b.name);
                }
            }
            for (i, b) in snap.remote.iter().enumerate() {
                if matches_filter(&b.name) {
                    push(MatchTarget::RemoteBranch(i), &b.name);
                }
            }
            for (i, t) in snap.tags.iter().enumerate() {
                if matches_filter(&t.name) {
                    push(MatchTarget::Tag(i), &t.name);
                }
            }
            for (i, s) in snap.stashes.iter().enumerate() {
                if matches_filter(&s.message) {
                    push(MatchTarget::Stash(i), &s.message);
                }
            }
        }

        if let Some(prev) = prev {
            if let Some(pos) = self.matches.iter().position(|m| *m == prev) {
                self.active = pos;
                return;
            }
        }
        if self.matches.is_empty() {
            self.active = 0;
        } else if self.active >= self.matches.len() {
            self.active = 0;
        }
    }

    pub fn step(&mut self, delta: isize) -> Option<MatchTarget> {
        let n = self.matches.len();
        if n == 0 {
            return None;
        }
        self.active = (self.active as isize + delta).rem_euclid(n as isize) as usize;
        Some(self.matches[self.active].target.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{Branch, ChangedFile, Commit, DiffLine, DiffTarget, FileStatus, LineKind, Loc, Stash, Tag};
    use std::collections::HashMap;
    use std::sync::Arc;

    #[test]
    fn find_ranges_ascii_case_insensitive_and_sensitive() {
        assert_eq!(find_ranges("Hello hello HELLO", "hello", false), vec![0..5, 6..11, 12..17]);
        assert_eq!(find_ranges("Hello hello HELLO", "hello", true), vec![6..11]);
        assert_eq!(find_ranges("aaaa", "aa", false), vec![0..2, 2..4]);
        assert!(find_ranges("abc", "", false).is_empty());
        assert!(find_ranges("", "abc", false).is_empty());
    }

    #[test]
    fn find_ranges_unicode_and_cjk_boundaries() {
        let s = "修復 GitHub 帳號綁定與 github 搜尋";
        let r = find_ranges(s, "github", false);
        assert_eq!(r.len(), 2);
        assert_eq!(&s[r[0].clone()], "GitHub");
        assert_eq!(&s[r[1].clone()], "github");

        let r2 = find_ranges(s, "帳號綁定", false);
        assert_eq!(r2.len(), 1);
        assert_eq!(&s[r2[0].clone()], "帳號綁定");

        // Turkish dotted İ lowercases to two UTF-8 code points (i + combining dot): must stay on valid boundaries.
        let tr = "A\u{0130}B";
        let r3 = find_ranges(tr, "i", false);
        for range in &r3 {
            assert!(tr.is_char_boundary(range.start));
            assert!(tr.is_char_boundary(range.end));
        }
    }

    #[test]
    fn visible_context_indices_matches_collapsed_block() {
        assert_eq!(visible_context_indices(5, false, false), vec![0, 1, 2, 3, 4]);
        assert_eq!(visible_context_indices(20, false, false), vec![0, 1, 2, 17, 18, 19]);
        assert_eq!(visible_context_indices(20, true, false), vec![17, 18, 19]);
        assert_eq!(visible_context_indices(20, false, true), vec![0, 1, 2]);
    }

    fn sample_snap() -> Snapshot {
        let c0 = Commit {
            hash: "abcdef1234567890".into(),
            parents: vec!["1111111222222222".into()],
            author: "Alice".into(),
            time: 0,
            date: "2026-12-14".into(),
            subject: "Add search bar feature".into(),
            refs: vec![RefLabel { kind: RefKind::Local, name: "feature/search".into(), is_head: true }],
        };
        let mut index = HashMap::new();
        index.insert(c0.hash.clone(), 0);
        Snapshot {
            root: Loc::local("/tmp/repo"),
            head_branch: Some("feature/search".into()),
            head_hash: Some(c0.hash.clone()),
            commits: vec![c0],
            local: vec![Branch {
                name: "feature/search".into(),
                hash: "abcdef1234567890".into(),
                is_head: true,
                upstream: None,
                ahead: 0,
                behind: 0,
                gone: false,
            }],
            remote: vec![],
            tags: vec![Tag { name: "v1.0-search".into(), hash: "abcdef1234567890".into() }],
            stashes: vec![Stash { name: "stash@{0}".into(), message: "WIP search prototype".into() }],
            status: vec![FileStatus { path: "src/find.rs".into(), orig: None, x: ' ', y: 'M' }],
            remotes: vec![],
            state: None,
            index,
            truncated: false,
        }
    }

    #[test]
    fn refresh_collects_graph_details_and_sidebar_in_order() {
        let snap = sample_snap();
        let detail = CommitDetail {
            hash: "abcdef1234567890".into(),
            author: "Alice".into(),
            email: "alice@example.com".into(),
            body: "Add search bar feature\n\nSearch any text on screen.".into(),
            files: vec![ChangedFile { status: 'A', path: "src/search.rs".into(), old_path: None }],
        };
        let mut f = FindState { open: true, query: "search".into(), ..Default::default() };
        f.refresh(Some(&snap), Some("abcdef1234567890"), Some(&detail), None, None, false, "", false, false);

        let targets: Vec<MatchTarget> = f.matches.iter().map(|m| m.target.clone()).collect();
        assert_eq!(
            targets,
            vec![
                MatchTarget::CommitRef { row: 0, badge: 0 },
                MatchTarget::CommitSubject(0),
                MatchTarget::DetailSubject,
                MatchTarget::DetailBody,
                MatchTarget::DetailFile(0),
                MatchTarget::LocalBranch(0),
                MatchTarget::Tag(0),
                MatchTarget::Stash(0),
            ]
        );
        // Wrap-around navigation
        assert_eq!(f.step(-1), Some(MatchTarget::Stash(0)));
        assert_eq!(f.step(1), Some(MatchTarget::CommitRef { row: 0, badge: 0 }));
    }

    #[test]
    fn refresh_respects_hidden_panels_and_diff_mode() {
        let snap = sample_snap();
        let diff = DiffView {
            target: DiffTarget::Unstaged { path: "src/find.rs".into() },
            lines: Arc::new(vec![DiffLine {
                kind: LineKind::Add,
                old_no: None,
                new_no: Some(1),
                text: "let search = search_fn();".into(),
            }]),
            loading: false,
            error: None,
            scroll: gpui::UniformListScrollHandle::new(),
        };
        let mut f = FindState { open: true, query: "search".into(), ..Default::default() };
        f.refresh(Some(&snap), Some(WIP), None, Some(&diff), None, true, "", true, false);
        assert_eq!(f.matches.len(), 2);
        assert_eq!(f.matches[0], FindMatch { target: MatchTarget::DiffLine(0), occurrence: 0 });
        assert_eq!(f.matches[1], FindMatch { target: MatchTarget::DiffLine(0), occurrence: 1 });
    }
}
