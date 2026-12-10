//! Runs Claude Code for the Claude chat. The chat calls this plugin's provider `claude-code/claude`; its main starts or
//! takes over the `claude -p` programs and streams every line one prints back as a frame, and beside each the
//! `wings.session.v1` frames and the `x.claude.*` ones it makes (`neutral.rs`), read by `claude-code-parse`. The chat still reads the lines itself.
//! The contract is in docs/session-providers.md.

#[cfg(feature = "main")]
mod neutral;
#[cfg(feature = "main")]
mod runs;

#[cfg(feature = "main")]
#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    runs::start();
}
