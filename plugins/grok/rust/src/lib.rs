//! Runs xAI's Grok Build CLI for the chat. The chat calls this plugin's provider `grok/grok`; its main runs
//! `grok agent stdio`, which speaks the Agent Client Protocol, through the shared `acp` crate. The contract is in
//! docs/session-providers.md.

#[cfg(feature = "main")]
use acp::{Auth, Profile, SignIn};
#[cfg(feature = "main")]
use serde_json::json;

/// What `grok agent stdio` is: it lists its sign-in methods in `initialize` and wants `authenticate` before a session, and it
/// updates itself in the background unless told not to.
#[cfg(feature = "main")]
static PROFILE: Profile = Profile {
    id: "grok",
    plugin: "grok",
    name: "Grok",
    icon: "grok",
    program: "grok",
    args: &["agent", "stdio", "--no-auto-update"],
    auth: Auth::Listed,
    sign_in: SignIn::Terminal(&["login"]),
    sign_in_hint: "Run `grok login` in a terminal, then try again.",
    client_capabilities: || json!({}),
    questions: false,
    plans: false,
};

#[cfg(feature = "main")]
#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    acp::start(&PROFILE);
}

#[cfg(all(test, feature = "main"))]
mod tests;
