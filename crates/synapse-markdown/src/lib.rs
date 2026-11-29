//! Markdown parsing and surgical editing for Synapse vaults.
//! Obsidian-compatible: wikilinks, embeds, block IDs, Tasks-plugin syntax, Dataview inline fields.

pub mod frontmatter;
pub mod parse;
pub mod render;
pub mod resolve;
pub mod rewrite;
pub mod tasks;
pub mod template;

pub use parse::{PARSER_VERSION, ParsedNote, parse_note};
pub use resolve::LinkResolver;
