//! The post-write **revision audit** that completes Drive's emulated compare-and-swap.
//!
//! **Concept.** Drive v3 has no conditional write (the G6 spike showed `If-Match` is ignored).
//! The provider checks the head revision just before uploading, but another device can still
//! upload in the gap between that check and our upload. Its revision is then silently buried
//! under ours. Drive keeps a revision history, so after uploading we list the revisions: any that
//! sit *between* the one we expected and ours were written by someone else and overwritten
//! unseen. The engine downloads and pins each one and keeps it as a conflict copy.
//!
//! Drive purges unpinned old revisions (roughly 30 days after they're superseded, or beyond
//! 100). If the expected revision itself is gone, every surviving unpinned revision is newer
//! than it (the expected one was the newest when we checked), so we treat them all as "after".
//! That errs toward an extra conflict copy, never toward a lost edit.

use synapse_sync::model::Rev;

use crate::mapping::DriveRevision;

/// Revisions written after `after`, oldest first.
pub fn after(revs: &[DriveRevision], after: &Rev) -> Vec<Rev> {
    match revs.iter().position(|r| r.id == after.0) {
        Some(i) => revs[i + 1..].iter().map(|r| Rev(r.id.clone())).collect(),
        None => revs.iter().filter(|r| !r.keep_forever).map(|r| Rev(r.id.clone())).collect(),
    }
}

/// Revisions written by others between `expected` (checked before our upload) and `ours`.
pub fn lost_between(revs: &[DriveRevision], expected: &Rev, ours: &Rev) -> Vec<Rev> {
    let mut later = after(revs, expected);
    match later.iter().position(|r| r == ours) {
        Some(j) => later.truncate(j),
        // Ours is missing from the list (shouldn't happen). Everything after `expected` except
        // the head is unaccounted for; the head is visible to the next fetch anyway.
        None => {
            later.pop();
        }
    }
    later
}

#[cfg(test)]
mod tests {
    use super::*;

    fn revs(ids: &[(&str, bool)]) -> Vec<DriveRevision> {
        ids.iter().map(|(id, keep)| DriveRevision { id: (*id).into(), keep_forever: *keep }).collect()
    }
    fn r(s: &str) -> Rev {
        Rev(s.into())
    }
    fn ids(v: Vec<Rev>) -> Vec<String> {
        v.into_iter().map(|r| r.0).collect()
    }

    #[test]
    fn no_race_loses_nothing() {
        let list = revs(&[("a", false), ("b", false), ("c", false)]);
        assert!(lost_between(&list, &r("b"), &r("c")).is_empty());
    }

    #[test]
    fn revisions_between_expected_and_ours_are_lost() {
        let list = revs(&[("a", false), ("b", false), ("x", false), ("y", false), ("ours", false), ("later", false)]);
        assert_eq!(ids(lost_between(&list, &r("b"), &r("ours"))), ["x", "y"]);
    }

    #[test]
    fn purged_expected_counts_unpinned_survivors() {
        let list = revs(&[("pinned-old", true), ("x", false), ("ours", false)]);
        assert_eq!(ids(lost_between(&list, &r("gone"), &r("ours"))), ["x"]);
        assert_eq!(ids(after(&list, &r("gone"))), ["x", "ours"]);
    }

    #[test]
    fn missing_ours_keeps_everything_but_the_head() {
        let list = revs(&[("e", false), ("x", false), ("head", false)]);
        assert_eq!(ids(lost_between(&list, &r("e"), &r("ours"))), ["x"]);
    }

    #[test]
    fn after_returns_the_tail() {
        let list = revs(&[("a", false), ("b", false), ("c", false)]);
        assert_eq!(ids(after(&list, &r("a"))), ["b", "c"]);
        assert!(after(&list, &r("c")).is_empty());
    }
}
