//! Runs Claude Code for the Claude chat. The chat calls this plugin's provider `claude-code/claude`; its main starts or
//! takes over the `claude -p` programs and streams every line one prints back as a frame. It doesn't read the lines:
//! the chat does. The contract is in docs/session-providers.md.

#[cfg(feature = "main")]
mod runs;

#[cfg(feature = "main")]
#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    runs::start();
}
