//! Domain primitives shared by every Synapse crate.
//!
//! This crate must stay free of I/O, async runtimes and UI frameworks so that
//! every other crate (and future mobile shells) can depend on it.

pub mod date;
pub mod hash;
pub mod ids;
pub mod path;

pub use date::Date;
pub use hash::ContentHash;
pub use ids::{NoteId, VaultId, chunk_point_id};
pub use path::{PathError, VaultPath};
