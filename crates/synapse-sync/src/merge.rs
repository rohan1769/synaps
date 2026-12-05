//! Conservative automatic merging of concurrently edited Markdown (sync-architecture §5.3,
//! research §4.6).
//!
//! **Concept, three-way merge (diff3):** given the last common version (the *base*) and two
//! edited versions, compute what each side changed relative to the base as "hunks" (a range of
//! base lines and the lines that replace it). If the two sides' hunks never overlap or touch, both
//! can be applied, and the result contains everyone's edits. If they overlap or touch, a human must
//! decide, so we refuse and the engine writes a conflict copy instead. We never write `<<<<<<<`
//! markers into notes.
//!
//! **Append-only special case:** daily notes and inbox lists are usually edited by appending at the
//! end on both devices. Those appends touch (same position), so plain diff3 would refuse; when
//! *both* sides only appended, we keep both appends (remote first, then local).

use similar::{Algorithm, DiffOp, capture_diff_slices};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeKind {
    Diff3,
    AppendUnion,
}

/// A successful merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    pub text: String,
    pub kind: MergeKind,
}

/// Merge `local` and `remote` against `base`. Returns `None` if a safe merge isn't possible.
pub fn merge3(base: &[u8], local: &[u8], remote: &[u8]) -> Option<Merged> {
    let (base, local, remote) =
        (std::str::from_utf8(base).ok()?, std::str::from_utf8(local).ok()?, std::str::from_utf8(remote).ok()?);
    let merged = append_union(base, local, remote)
        .map(|text| Merged { text, kind: MergeKind::AppendUnion })
        .or_else(|| diff3(base, local, remote).map(|text| Merged { text, kind: MergeKind::Diff3 }))?;
    sane(base, local, remote, &merged.text).then_some(merged)
}

/// One side's change: replace base lines `start..end` with `lines`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hunk<'a> {
    start: usize,
    end: usize,
    lines: Vec<&'a str>,
}

fn split_lines(s: &str) -> Vec<&str> {
    s.split_inclusive('\n').collect()
}

fn hunks<'a>(base: &[&'a str], other: &[&'a str]) -> Vec<Hunk<'a>> {
    let mut out: Vec<Hunk<'a>> = Vec::new();
    for op in capture_diff_slices(Algorithm::Myers, base, other) {
        let (start, end, new) = match op {
            DiffOp::Equal { .. } => continue,
            DiffOp::Delete { old_index, old_len, .. } => (old_index, old_index + old_len, &other[0..0]),
            DiffOp::Insert { old_index, new_index, new_len } => {
                (old_index, old_index, &other[new_index..new_index + new_len])
            }
            DiffOp::Replace { old_index, old_len, new_index, new_len } => {
                (old_index, old_index + old_len, &other[new_index..new_index + new_len])
            }
        };
        // coalesce ops that are adjacent in the base (e.g. delete immediately followed by insert)
        if let Some(last) = out.last_mut()
            && last.end == start
        {
            last.end = end;
            last.lines.extend_from_slice(new);
            continue;
        }
        out.push(Hunk { start, end, lines: new.to_vec() });
    }
    out
}

fn diff3(base: &str, local: &str, remote: &str) -> Option<String> {
    let b = split_lines(base);
    let l = split_lines(local);
    let r = split_lines(remote);
    let mut hl = hunks(&b, &l).into_iter().peekable();
    let mut hr = hunks(&b, &r).into_iter().peekable();
    let mut out = String::with_capacity(local.len().max(remote.len()));
    let mut pos = 0; // next base line to copy
    loop {
        let next = match (hl.peek(), hr.peek()) {
            (None, None) => break,
            (Some(_), None) => hl.next()?,
            (None, Some(_)) => hr.next()?,
            (Some(x), Some(y)) => {
                // touching or overlapping hunks conflict, unless both sides made the identical change
                if x.start <= y.end && y.start <= x.end {
                    if x == y {
                        hr.next();
                        hl.next()?
                    } else {
                        return None;
                    }
                } else if x.start < y.start {
                    hl.next()?
                } else {
                    hr.next()?
                }
            }
        };
        for line in &b[pos..next.start] {
            out.push_str(line);
        }
        for line in &next.lines {
            out.push_str(line);
        }
        pos = next.end;
    }
    for line in &b[pos..] {
        out.push_str(line);
    }
    Some(out)
}

fn append_union(base: &str, local: &str, remote: &str) -> Option<String> {
    if !(base.is_empty() || base.ends_with('\n')) {
        return None;
    }
    let a = local.strip_prefix(base)?;
    let b = remote.strip_prefix(base)?;
    if a.is_empty() || b.is_empty() {
        return None; // one side unchanged: not a concurrent append (plain propagation handles it)
    }
    let mut out = String::with_capacity(base.len() + a.len() + b.len() + 1);
    out.push_str(base);
    out.push_str(b);
    if !b.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(a);
    Some(out)
}

/// Post-merge sanity checks: frontmatter that parsed before must still parse, and the result
/// can't be longer than both edits combined (guards against duplicated blocks).
fn sane(base: &str, local: &str, remote: &str, merged: &str) -> bool {
    let parses = |s: &str| synapse_markdown::frontmatter::split(s).frontmatter.is_none_or(|f| f.values.is_some());
    if (parses(base) || parses(local) || parses(remote)) && !parses(merged) {
        return false;
    }
    let lines = |s: &str| s.lines().count();
    lines(merged) <= lines(local) + lines(remote)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn m(base: &str, local: &str, remote: &str) -> Option<String> {
        merge3(base.as_bytes(), local.as_bytes(), remote.as_bytes()).map(|m| m.text)
    }

    #[test]
    fn non_overlapping_edits_merge() {
        let base = "a\nb\nc\nd\ne\n";
        assert_eq!(m(base, "A\nb\nc\nd\ne\n", "a\nb\nc\nd\nE\n").unwrap(), "A\nb\nc\nd\nE\n");
    }

    #[test]
    fn overlapping_or_adjacent_edits_refuse() {
        let base = "a\nb\nc\n";
        assert_eq!(m(base, "a\nX\nc\n", "a\nY\nc\n"), None);
        assert_eq!(m(base, "a\nX\nc\n", "a\nb\nY\n"), None, "adjacent lines are treated as a conflict");
    }

    #[test]
    fn identical_changes_on_both_sides_merge() {
        let base = "a\nb\nc\nd\n";
        assert_eq!(m(base, "a\nB\nc\nd\n", "a\nB\nc\nD\n").unwrap(), "a\nB\nc\nD\n");
    }

    #[test]
    fn both_appended_keeps_both_remote_first() {
        let base = "# 2026-12-05\n- one\n";
        let merged =
            merge3(base.as_bytes(), b"# 2026-12-05\n- one\n- mine\n", b"# 2026-12-05\n- one\n- theirs\n").unwrap();
        assert_eq!(merged.kind, MergeKind::AppendUnion);
        assert_eq!(merged.text, "# 2026-12-05\n- one\n- theirs\n- mine\n");
    }

    #[test]
    fn broken_frontmatter_is_refused() {
        let base = "---\ntitle: a\n---\nbody\nmore\nlines\n";
        let local = "---\ntitle: a\ntags: [x\n---\nbody\nmore\nlines\n"; // invalid YAML on one side
        let remote = "---\ntitle: a\n---\nbody\nmore\nlines changed\n";
        assert_eq!(m(base, local, remote), None);
    }

    #[test]
    fn non_utf8_refuses() {
        assert!(merge3(b"a\n", b"\xff\n", b"b\n").is_none());
    }

    /// Lines with unique tokens so we can check "nothing lost".
    fn doc(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("base{i}\n")).collect()
    }

    proptest! {
        /// Edits in disjoint, non-adjacent regions always merge, and keep both sides' lines.
        #[test]
        fn disjoint_edits_always_merge(n in 6usize..30, split in 2usize..4, edit_l in 0usize..100, edit_r in 0usize..100) {
            let base = doc(n);
            let cut = n * split / 5; // local edits strictly before `cut - 1`, remote at or after `cut + 1`
            prop_assume!(cut >= 2 && cut + 2 < n);
            let li = edit_l % (cut - 1);
            let ri = cut + 1 + edit_r % (n - cut - 1);
            let mut local = base.clone();
            local[li] = "LOCAL\n".into();
            let mut remote = base.clone();
            remote[ri] = "REMOTE\n".into();
            let merged = m(&base.concat(), &local.concat(), &remote.concat());
            prop_assert!(merged.is_some());
            let merged = merged.unwrap();
            prop_assert!(merged.contains("LOCAL\n") && merged.contains("REMOTE\n"));
            prop_assert_eq!(merged.lines().count(), n);
        }

        /// The same line changed differently never auto-merges.
        #[test]
        fn same_line_conflict_never_merges(n in 1usize..20, i in 0usize..20) {
            let base = doc(n);
            let i = i % n;
            let mut local = base.clone();
            local[i] = "L\n".into();
            let mut remote = base.clone();
            remote[i] = "R\n".into();
            prop_assert_eq!(m(&base.concat(), &local.concat(), &remote.concat()), None);
        }

        /// A merge is symmetric in content apart from union ordering: if A+B merges, B+A merges.
        #[test]
        fn merge_is_symmetric(n in 3usize..15, a in 0usize..15, b in 0usize..15) {
            let base = doc(n);
            let mut l = base.clone();
            l[a % n] = "X\n".into();
            let mut r = base.clone();
            r.insert(b % n, "Y\n".into());
            let lr = m(&base.concat(), &l.concat(), &r.concat());
            let rl = m(&base.concat(), &r.concat(), &l.concat());
            prop_assert_eq!(lr.is_some(), rl.is_some());
            if let (Some(x), Some(y)) = (lr, rl) { prop_assert_eq!(x, y); }
        }
    }
}
