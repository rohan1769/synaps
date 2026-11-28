//! Stable identifiers.
//!
//! * Notes and vaults use **ULIDs**: 128-bit, sortable by creation time, generated offline on
//!   any device without coordination (important for multi-device sync).
//! * Derived objects (chunks) use **UUIDv5**: a hash of a namespace plus a name, so the same
//!   input always yields the same ID and re-indexing is idempotent.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use ulid::Ulid;
use uuid::Uuid;

/// Namespace for Synapse's deterministic (v5) UUIDs. Never change it: doing so would
/// change every derived ID and force a full re-index.
pub const SYNAPSE_NAMESPACE: Uuid = Uuid::from_u128(0x6c2f_1f0e_5a3b_4f6e_9d1c_7e8a_2b4c_d105);

macro_rules! ulid_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(Ulid);

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = String::deserialize(d)?;
                s.parse().map_err(serde::de::Error::custom)
            }
        }

        impl $name {
            /// Generate a new identifier for "now".
            #[allow(clippy::new_without_default)]
            pub fn new() -> Self {
                Self(Ulid::generate())
            }

            /// Underlying ULID.
            pub fn as_ulid(&self) -> Ulid {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = ulid::DecodeError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Ulid::from_string(s.trim()).map(Self)
            }
        }
    };
}

ulid_id!(NoteId, "Stable identity of a note, stored in its frontmatter as `id:`.");
ulid_id!(VaultId, "Stable identity of a vault, stored in `.synapse/vault.json`.");

/// Deterministic Qdrant point ID for a chunk: `UUIDv5(ns, "{vault}/{doc}/{chunk_key}")`.
///
/// `doc_id` is a string because attachments are identified by content hash, not by ULID.
pub fn chunk_point_id(vault: VaultId, doc_id: &str, chunk_key: &str) -> Uuid {
    Uuid::new_v5(&SYNAPSE_NAMESPACE, format!("{vault}/{doc_id}/{chunk_key}").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_id_round_trips_through_text() {
        let id = NoteId::new();
        let parsed: NoteId = id.to_string().parse().unwrap();
        assert_eq!(id, parsed);
    }

    #[test]
    fn note_ids_sort_by_creation_time() {
        let a = NoteId::new();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let b = NoteId::new();
        assert!(a < b);
    }

    #[test]
    fn chunk_point_id_is_deterministic_and_input_sensitive() {
        let v: VaultId = "01JDQ7ZK3M8Y6T2VQX9F4N5B1C".parse().unwrap();
        let a = chunk_point_id(v, "01JDQ80000000000000000000A", "intro#0");
        let b = chunk_point_id(v, "01JDQ80000000000000000000A", "intro#0");
        let c = chunk_point_id(v, "01JDQ80000000000000000000A", "intro#1");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.get_version_num(), 5);
    }
}
