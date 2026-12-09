//! Runs Google's Antigravity CLI for the chat. The chat calls this plugin's provider `antigravity/agy`; its main runs
//! `agy acp`, which speaks the Agent Client Protocol (JSON-RPC over stdio, https://agentclientprotocol.com), and turns
//! what it says into `wings.session.v1` frames (`acp.rs`). The contract is in docs/session-providers.md.

#[cfg(feature = "main")]
mod acp;
#[cfg(feature = "main")]
mod runs;

#[cfg(feature = "main")]
#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    runs::start();
}
