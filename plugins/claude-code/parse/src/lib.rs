//! What Claude Code prints, read once for everything that listens: `lines::events` turns a stream-json line or a transcript
//! entry into `Event`s (`event.rs`), and `frames::Frames` turns those into the provider-neutral `wings.session.v1` frames
//! (docs/session-providers.md). The chat (plugins/chat) and the Claude Code plugin (plugins/claude-code) both use it.

pub mod ask;
pub mod dialogs;
pub mod elicitation;
pub mod event;
pub mod ext;
pub mod frames;
pub mod images;
pub mod lines;
pub mod refusal;
pub mod retry;
pub mod said;
mod signature;
pub mod spend;
pub mod tool;
pub mod types;
pub mod usage;

#[cfg(test)]
mod frames_tests;

pub use said::{APPROVED, ATTACHED_MANY, ATTACHED_ONE, LET_THROUGH, RELAYED, Said, allowed, relayed_note, said, said_or_finished};
pub use tool::{is_shell, is_subagent_tool, program, runs_elsewhere, summarized, summary};
pub use types::*;
