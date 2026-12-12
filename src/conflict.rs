//! Parsing and rendering of git conflict markers (`<<<<<<<`, `|||||||`, `=======`, `>>>>>>>`).
//! Lines keep their original line endings so a fully-resolved file round-trips byte for byte.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    Unresolved,
    Ours,
    Theirs,
    /// Ours followed by theirs.
    Both,
    /// Theirs followed by ours.
    BothReversed,
    Custom(String),
}

#[derive(Clone, Debug)]
pub struct Conflict {
    pub ours_label: String,
    pub theirs_label: String,
    pub ours: Vec<String>,
    pub base: Option<Vec<String>>,
    pub theirs: Vec<String>,
    pub choice: Choice,
}

#[derive(Clone, Debug)]
pub enum Segment {
    Text(Vec<String>),
    Conflict(Conflict),
}

fn marker_label(line: &str, marker: &str) -> Option<String> {
    let l = line.trim_end_matches(['\n', '\r']);
    // A marker is exactly 7 chars followed by end-of-line or a space (+ label).
    let rest = l.strip_prefix(marker)?;
    if rest.is_empty() {
        Some(String::new())
    } else {
        rest.strip_prefix(' ').map(|s| s.trim().to_string())
    }
}

pub fn parse(text: &str) -> Vec<Segment> {
    #[derive(PartialEq)]
    enum St {
        Text,
        Ours,
        Base,
        Theirs,
    }
    let mut segs: Vec<Segment> = Vec::new();
    let mut text_buf: Vec<String> = Vec::new();
    let mut st = St::Text;
    let mut cur = Conflict {
        ours_label: String::new(),
        theirs_label: String::new(),
        ours: vec![],
        base: None,
        theirs: vec![],
        choice: Choice::Unresolved,
    };
    // Lines of an unterminated conflict, so malformed input is preserved verbatim.
    let mut raw_conflict: Vec<String> = Vec::new();

    for line in text.split_inclusive('\n') {
        match st {
            St::Text => {
                if let Some(label) = marker_label(line, "<<<<<<<") {
                    if !text_buf.is_empty() {
                        segs.push(Segment::Text(std::mem::take(&mut text_buf)));
                    }
                    cur = Conflict {
                        ours_label: label,
                        theirs_label: String::new(),
                        ours: vec![],
                        base: None,
                        theirs: vec![],
                        choice: Choice::Unresolved,
                    };
                    raw_conflict = vec![line.to_string()];
                    st = St::Ours;
                } else {
                    text_buf.push(line.to_string());
                }
            }
            St::Ours | St::Base | St::Theirs => {
                raw_conflict.push(line.to_string());
                if st == St::Ours && marker_label(line, "|||||||").is_some() {
                    cur.base = Some(vec![]);
                    st = St::Base;
                } else if (st == St::Ours || st == St::Base) && marker_label(line, "=======").is_some() {
                    st = St::Theirs;
                } else if st == St::Theirs && marker_label(line, ">>>>>>>").is_some() {
                    cur.theirs_label = marker_label(line, ">>>>>>>").unwrap_or_default();
                    segs.push(Segment::Conflict(std::mem::replace(
                        &mut cur,
                        Conflict {
                            ours_label: String::new(),
                            theirs_label: String::new(),
                            ours: vec![],
                            base: None,
                            theirs: vec![],
                            choice: Choice::Unresolved,
                        },
                    )));
                    raw_conflict.clear();
                    st = St::Text;
                } else {
                    match st {
                        St::Ours => cur.ours.push(line.to_string()),
                        St::Base => cur.base.as_mut().unwrap().push(line.to_string()),
                        _ => cur.theirs.push(line.to_string()),
                    }
                }
            }
        }
    }
    // Unterminated conflict: keep as plain text rather than losing data.
    text_buf.extend(raw_conflict);
    if !text_buf.is_empty() {
        segs.push(Segment::Text(text_buf));
    }
    segs
}

fn with_newline(lines: &[String]) -> String {
    let mut s: String = lines.concat();
    if !s.is_empty() && !s.ends_with('\n') {
        s.push('\n');
    }
    s
}

impl Conflict {
    pub fn resolved_text(&self) -> Option<String> {
        Some(match &self.choice {
            Choice::Unresolved => return None,
            Choice::Ours => self.ours.concat(),
            Choice::Theirs => self.theirs.concat(),
            Choice::Both => with_newline(&self.ours) + &self.theirs.concat(),
            Choice::BothReversed => with_newline(&self.theirs) + &self.ours.concat(),
            Choice::Custom(t) => {
                let mut s = t.clone();
                if !s.is_empty() && !s.ends_with('\n') {
                    s.push('\n');
                }
                s
            }
        })
    }
}

pub fn conflict_count(segs: &[Segment]) -> usize {
    segs.iter().filter(|s| matches!(s, Segment::Conflict(_))).count()
}

pub fn unresolved_count(segs: &[Segment]) -> usize {
    segs.iter()
        .filter(|s| matches!(s, Segment::Conflict(c) if c.choice == Choice::Unresolved))
        .count()
}

/// Final file text, or `None` while any conflict is unresolved.
pub fn render(segs: &[Segment]) -> Option<String> {
    let mut out = String::new();
    for s in segs {
        match s {
            Segment::Text(lines) => out.push_str(&lines.concat()),
            Segment::Conflict(c) => out.push_str(&c.resolved_text()?),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "head\n<<<<<<< HEAD\nmine1\nmine2\n=======\ntheirs1\n>>>>>>> feature\ntail\n";

    #[test]
    fn parses_blocks_and_labels() {
        let s = parse(SAMPLE);
        assert_eq!(s.len(), 3);
        let Segment::Conflict(c) = &s[1] else { panic!() };
        assert_eq!(c.ours_label, "HEAD");
        assert_eq!(c.theirs_label, "feature");
        assert_eq!(c.ours, vec!["mine1\n", "mine2\n"]);
        assert_eq!(c.theirs, vec!["theirs1\n"]);
        assert_eq!(conflict_count(&s), 1);
        assert_eq!(unresolved_count(&s), 1);
        assert!(render(&s).is_none());
    }

    #[test]
    fn each_choice_renders() {
        let mut s = parse(SAMPLE);
        let set = |s: &mut Vec<Segment>, ch: Choice| {
            if let Segment::Conflict(c) = &mut s[1] {
                c.choice = ch
            }
        };
        set(&mut s, Choice::Ours);
        assert_eq!(render(&s).unwrap(), "head\nmine1\nmine2\ntail\n");
        set(&mut s, Choice::Theirs);
        assert_eq!(render(&s).unwrap(), "head\ntheirs1\ntail\n");
        set(&mut s, Choice::Both);
        assert_eq!(render(&s).unwrap(), "head\nmine1\nmine2\ntheirs1\ntail\n");
        set(&mut s, Choice::BothReversed);
        assert_eq!(render(&s).unwrap(), "head\ntheirs1\nmine1\nmine2\ntail\n");
        set(&mut s, Choice::Custom("custom".into()));
        assert_eq!(render(&s).unwrap(), "head\ncustom\ntail\n");
        set(&mut s, Choice::Custom(String::new()));
        assert_eq!(render(&s).unwrap(), "head\ntail\n");
    }

    #[test]
    fn handles_diff3_base_and_multiple_blocks() {
        let t = "a\n<<<<<<< HEAD\nx\n||||||| base\no\n=======\ny\n>>>>>>> other\nb\n<<<<<<< HEAD\n1\n=======\n2\n>>>>>>> other\n";
        let s = parse(t);
        assert_eq!(conflict_count(&s), 2);
        let Segment::Conflict(c) = &s[1] else { panic!() };
        assert_eq!(c.base.as_deref(), Some(&["o\n".to_string()][..]));
        assert_eq!(c.ours, vec!["x\n"]);
    }

    #[test]
    fn missing_trailing_newline_does_not_merge_lines_for_both() {
        let t = "<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> o";
        let mut s = parse(t);
        if let Segment::Conflict(c) = &mut s[0] {
            c.choice = Choice::Both
        }
        assert_eq!(render(&s).unwrap(), "ours\ntheirs\n");
    }

    #[test]
    fn crlf_and_roundtrip_without_conflicts() {
        let t = "a\r\nb\r\n";
        assert_eq!(render(&parse(t)).unwrap(), t);
        let t2 = "<<<<<<< HEAD\r\nx\r\n=======\r\ny\r\n>>>>>>> o\r\n";
        let mut s = parse(t2);
        if let Segment::Conflict(c) = &mut s[0] {
            c.choice = Choice::Theirs
        }
        assert_eq!(render(&s).unwrap(), "y\r\n");
    }

    #[test]
    fn unterminated_marker_is_preserved_and_lookalikes_ignored() {
        let t = "ok\n<<<<<<< HEAD\nhalf\n";
        let s = parse(t);
        assert_eq!(conflict_count(&s), 0);
        assert_eq!(render(&s).unwrap(), t);
        let t2 = "x = a <<<<<<< b\n======== not a marker\n";
        assert_eq!(conflict_count(&parse(t2)), 0);
        assert_eq!(render(&parse(t2)).unwrap(), t2);
    }
}
