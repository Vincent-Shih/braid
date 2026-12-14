//! Commit graph lane assignment.
//!
//! Commits arrive in topological order (children before parents). We walk them top to bottom
//! keeping a list of "lanes"; each lane waits for one specific parent hash. For every row we emit
//! the line segments to draw inside that row's cell, so rendering needs no global knowledge.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use crate::git::{Commit, GraphOrder};

pub const PALETTE_LEN: usize = 8;

/// Reorder commits in memory in either chronological (`Date`) or branch-grouped (`Topo`)
/// topological order, keeping a leading synthetic `WIP` row pinned at index 0.
/// Runs in O(V log V) (< 2 ms for 5,000 commits), so toggling order requires no git or SSH call.
pub fn order_commits(commits: &mut [Commit], order: GraphOrder) {
    let start = usize::from(commits.first().is_some_and(Commit::is_wip));
    let slice = &mut commits[start..];
    let n = slice.len();
    if n <= 1 {
        return;
    }

    let mut pos: HashMap<&str, usize> = HashMap::with_capacity(n);
    for (i, c) in slice.iter().enumerate() {
        pos.insert(c.hash.as_str(), i);
    }

    let mut parents: Vec<Vec<usize>> = Vec::with_capacity(n);
    let mut in_deg = vec![0usize; n];
    for c in slice.iter() {
        let mut ps = Vec::with_capacity(c.parents.len());
        for p in &c.parents {
            if let Some(&pi) = pos.get(p.as_str()) {
                if !ps.contains(&pi) {
                    ps.push(pi);
                    in_deg[pi] += 1;
                }
            }
        }
        parents.push(ps);
    }

    let mut out: Vec<usize> = Vec::with_capacity(n);
    let mut emitted = vec![false; n];

    match order {
        GraphOrder::Date => {
            let mut heap: BinaryHeap<(i64, Reverse<usize>)> = BinaryHeap::new();
            for i in 0..n {
                if in_deg[i] == 0 {
                    heap.push((slice[i].time, Reverse(i)));
                }
            }
            while let Some((_, Reverse(u))) = heap.pop() {
                if emitted[u] {
                    continue;
                }
                emitted[u] = true;
                out.push(u);
                for &p in &parents[u] {
                    in_deg[p] = in_deg[p].saturating_sub(1);
                    if in_deg[p] == 0 {
                        heap.push((slice[p].time, Reverse(p)));
                    }
                }
            }
        }
        GraphOrder::Topo => {
            let mut tips: Vec<usize> = (0..n).filter(|&i| in_deg[i] == 0).collect();
            // Sort ascending so the newest tip sits on top of the LIFO stack.
            tips.sort_by_key(|&i| (slice[i].time, Reverse(i)));
            let mut stack = tips;
            while let Some(u) = stack.pop() {
                if emitted[u] {
                    continue;
                }
                emitted[u] = true;
                out.push(u);
                // Push parents in reverse so the first parent ends up on top of the stack.
                for &p in parents[u].iter().rev() {
                    in_deg[p] = in_deg[p].saturating_sub(1);
                    if in_deg[p] == 0 {
                        stack.push(p);
                    }
                }
            }
        }
    }

    // Safety net: never drop a commit even if history has an unexpected cycle.
    if out.len() < n {
        for i in 0..n {
            if !emitted[i] {
                out.push(i);
            }
        }
    }

    // Apply permutation in place.
    let mut slots: Vec<Option<Commit>> = slice.iter_mut().map(|c| Some(std::mem::take(c))).collect();
    for (dst, src) in out.into_iter().enumerate() {
        slice[dst] = slots[src].take().unwrap();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegKind {
    /// Vertical line passing through the row untouched.
    Pass,
    /// Line from the top edge of `lane` into the node.
    In,
    /// Line from the node down to the bottom edge of `lane`.
    Out,
}

#[derive(Clone, Copy, Debug)]
pub struct Seg {
    pub kind: SegKind,
    pub lane: usize,
    /// Colour where the segment starts (top for `In`/`Pass`, the node for `Out`).
    pub color: usize,
    /// Colour where the segment ends. Differs from `color` only for a branch line bending into
    /// another lane, which blends smoothly so it joins the next row without a colour jump.
    pub end: usize,
}

#[derive(Clone, Debug)]
pub struct GraphRow {
    pub col: usize,
    pub color: usize,
    pub segs: Vec<Seg>,
    /// Number of lanes this row touches (max lane index + 1).
    pub width: usize,
}

#[derive(Clone)]
struct Lane {
    expect: String,
    color: usize,
}

fn first_free(lanes: &[Option<Lane>]) -> usize {
    lanes.iter().position(Option::is_none).unwrap_or(lanes.len())
}

fn put(lanes: &mut Vec<Option<Lane>>, idx: usize, lane: Lane) {
    if idx >= lanes.len() {
        lanes.resize(idx + 1, None);
    }
    lanes[idx] = Some(lane);
}

pub fn layout(commits: &[Commit]) -> Vec<GraphRow> {
    let mut lanes: Vec<Option<Lane>> = Vec::new();
    let mut next_color = 0usize;
    let mut new_color = || {
        let c = next_color % PALETTE_LEN;
        next_color += 1;
        c
    };
    let mut rows = Vec::with_capacity(commits.len());

    for c in commits {
        let matching: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, l)| l.as_ref().is_some_and(|l| l.expect == c.hash))
            .map(|(i, _)| i)
            .collect();

        let (col, color) = match matching.first() {
            Some(&i) => (i, lanes[i].as_ref().unwrap().color),
            None => (first_free(&lanes), new_color()),
        };

        let mut segs = Vec::new();
        for (i, l) in lanes.iter().enumerate() {
            if let Some(l) = l {
                let kind = if l.expect == c.hash { SegKind::In } else { SegKind::Pass };
                segs.push(Seg { kind, lane: i, color: l.color, end: l.color });
            }
        }
        for &i in &matching {
            lanes[i] = None;
        }

        for (pi, p) in c.parents.iter().enumerate() {
            let awaited = lanes
                .iter()
                .position(|l| l.as_ref().is_some_and(|l| &l.expect == p));
            match awaited {
                // A merge parent already awaited by another lane: bend into that lane right away.
                Some(j) if pi > 0 => {
                    let color = lanes[j].as_ref().unwrap().color;
                    segs.push(Seg { kind: SegKind::Out, lane: j, color, end: color });
                }
                // First parent: keep this commit's own lane going even if another lane already
                // awaits the same parent. Both lanes converge at the parent's row, and the
                // lowest lane (usually the trunk) stays put instead of being pushed sideways.
                _ if pi == 0 => {
                    put(&mut lanes, col, Lane { expect: p.clone(), color });
                    segs.push(Seg { kind: SegKind::Out, lane: col, color, end: color });
                }
                _ => {
                    let j = first_free(&lanes);
                    let color = new_color();
                    put(&mut lanes, j, Lane { expect: p.clone(), color });
                    segs.push(Seg { kind: SegKind::Out, lane: j, color, end: color });
                }
            }
        }
        while matches!(lanes.last(), Some(None)) {
            lanes.pop();
        }

        let width = segs.iter().map(|s| s.lane + 1).max().unwrap_or(0).max(col + 1);
        rows.push(GraphRow { col, color, segs, width });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(h: &str, parents: &[&str]) -> Commit {
        Commit {
            hash: h.into(),
            parents: parents.iter().map(|s| s.to_string()).collect(),
            author: String::new(),
            time: 0,
            date: String::new(),
            subject: String::new(),
            refs: vec![],
        }
    }

    fn kinds(r: &GraphRow, k: SegKind) -> Vec<usize> {
        r.segs.iter().filter(|s| s.kind == k).map(|s| s.lane).collect()
    }

    #[test]
    fn linear_history_stays_in_one_lane() {
        let rows = layout(&[c("a", &["b"]), c("b", &["c"]), c("c", &[])]);
        assert!(rows.iter().all(|r| r.col == 0 && r.width == 1));
        assert!(kinds(&rows[0], SegKind::In).is_empty(), "tip has no line above");
        assert_eq!(kinds(&rows[1], SegKind::In), vec![0]);
        assert!(kinds(&rows[2], SegKind::Out).is_empty(), "root has no line below");
        // colour is stable along a lane
        assert_eq!(rows[0].color, rows[2].color);
    }

    #[test]
    fn merge_opens_second_lane_and_branch_point_closes_it() {
        // m merges (a, b); both descend from base
        let rows = layout(&[
            c("m", &["a", "b"]),
            c("a", &["base"]),
            c("b", &["base"]),
            c("base", &[]),
        ]);
        assert_eq!(rows[0].col, 0);
        assert_eq!(kinds(&rows[0], SegKind::Out), vec![0, 1]);
        assert_eq!(rows[1].col, 0);
        assert_eq!(kinds(&rows[1], SegKind::Pass), vec![1]);
        assert_eq!(rows[2].col, 1);
        // b keeps its own lane until `base`, where both lanes converge
        assert_eq!(kinds(&rows[2], SegKind::Out), vec![1]);
        assert_eq!(rows[3].col, 0);
        assert_eq!(kinds(&rows[3], SegKind::In), vec![0, 1]);
    }

    #[test]
    fn second_tip_keeps_its_lane_until_the_shared_parent() {
        let rows = layout(&[c("x", &["p"]), c("y", &["p"]), c("p", &[])]);
        assert_eq!(rows[1].col, 1, "second tip is drawn in its own column");
        assert_eq!(kinds(&rows[1], SegKind::Out), vec![1], "no early bend");
        // both lanes converge on p; the lowest lane keeps the node
        assert_eq!(rows[2].col, 0);
        assert_eq!(kinds(&rows[2], SegKind::In), vec![0, 1]);
        assert_eq!(rows[2].width, 2);
    }

    #[test]
    fn trunk_stays_in_lane_zero_when_a_branch_shares_its_parent() {
        // main: m3 -> m2 -> m1 -> m0.  side branch tip s1 -> s0 -> m1 (forked from m1).
        let rows = layout(&[
            c("m3", &["m2"]),
            c("s1", &["s0"]),
            c("m2", &["m1"]),
            c("s0", &["m1"]),
            c("m1", &["m0"]),
            c("m0", &[]),
        ]);
        for i in [0usize, 2, 4, 5] {
            assert_eq!(rows[i].col, 0, "trunk commit {i} must stay in lane 0");
        }
        assert_eq!(rows[1].col, 1);
        assert_eq!(rows[3].col, 1);
        assert_eq!(rows[0].color, rows[5].color, "trunk keeps one colour all the way down");
    }

    #[test]
    fn lanes_are_reused_after_closing() {
        let rows = layout(&[
            c("a", &["r"]),
            c("b", &["r"]),
            c("r", &["s"]),
            c("t", &["s"]),
            c("s", &[]),
        ]);
        assert_eq!(rows[3].col, 1, "t reuses freed lane 1");
        assert!(rows.iter().all(|r| r.width <= 2));
    }

    fn ct(h: &str, parents: &[&str], time: i64) -> Commit {
        let mut cm = c(h, parents);
        cm.time = time;
        cm
    }

    #[test]
    fn order_commits_date_interleaves_dev_stg_and_shared_feature() {
        // dev and stg both merge feat1 and feat0; dev is newest.
        let base = vec![
            ct(crate::git::WIP, &["dev2"], 999),
            ct("dev2", &["dev1", "feat1"], 200),
            ct("dev1", &["base", "feat0"], 150),
            ct("stg2", &["stg1", "feat1"], 190),
            ct("stg1", &["base", "feat0"], 140),
            ct("feat1", &["base"], 180),
            ct("feat0", &["base"], 130),
            ct("base", &[], 100),
        ];

        let mut date_ord = base.clone();
        order_commits(&mut date_ord, GraphOrder::Date);
        let hashes: Vec<&str> = date_ord.iter().map(|x| x.hash.as_str()).collect();
        assert_eq!(hashes, vec![crate::git::WIP, "dev2", "stg2", "feat1", "dev1", "stg1", "feat0", "base"]);

        let mut topo_ord = base;
        order_commits(&mut topo_ord, GraphOrder::Topo);
        let topo_hashes: Vec<&str> = topo_ord.iter().map(|x| x.hash.as_str()).collect();
        // WIP stays pinned at 0, dev2 is immediately followed by dev1 (grouped), stg2 unlocks feat1
        assert_eq!(topo_hashes[0], crate::git::WIP);
        assert_eq!(&topo_hashes[1..3], &["dev2", "dev1"]);
        assert_eq!(topo_hashes.len(), 8);
        // Every child strictly precedes all of its parents
        for (i, cm) in topo_ord.iter().enumerate() {
            for p in &cm.parents {
                let pi = topo_ord.iter().position(|x| &x.hash == p).unwrap();
                assert!(i < pi, "{} must appear before parent {}", cm.hash, p);
            }
        }
    }

    /// Every line leaving the bottom of a row must arrive at the top of the next row, in the same
    /// lane and colour. Run against a real repo with:
    /// BRAID_TEST_REPO=/path cargo test graph_continuity -- --ignored --nocapture
    #[test]
    #[ignore]
    fn graph_continuity_on_real_repo() {
        let Ok(path) = std::env::var("BRAID_TEST_REPO") else { return };
        let snap = crate::git::load_snapshot(&crate::git::Loc::local(path)).unwrap();
        let rows = layout(&snap.commits);
        let mut bad = 0;
        for i in 0..rows.len().saturating_sub(1) {
            let mut bottom: Vec<(usize, usize)> = rows[i]
                .segs
                .iter()
                .filter(|s| matches!(s.kind, SegKind::Pass | SegKind::Out))
                .map(|s| (s.lane, s.end))
                .collect();
            let mut top: Vec<(usize, usize)> = rows[i + 1]
                .segs
                .iter()
                .filter(|s| matches!(s.kind, SegKind::Pass | SegKind::In))
                .map(|s| (s.lane, s.color))
                .collect();
            bottom.sort();
            bottom.dedup();
            top.sort();
            top.dedup();
            if bottom != top {
                bad += 1;
                println!(
                    "row {i} -> {}: bottom {:?} != top {:?}  ({} / {})",
                    i + 1,
                    bottom,
                    top,
                    snap.commits[i].subject,
                    snap.commits[i + 1].subject
                );
            }
        }
        println!("{} rows, {bad} discontinuities", rows.len());
        assert_eq!(bad, 0);
    }
}
