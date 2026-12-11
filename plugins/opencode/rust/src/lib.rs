//! Runs the OpenCode CLI for the chat. The chat calls this plugin's provider `opencode/opencode`; its main runs
//! `opencode acp`, which speaks the Agent Client Protocol, through the shared `acp` crate. The contract is in
//! docs/session-providers.md.

#[cfg(feature = "main")]
use acp::{Auth, Profile, SignIn};
#[cfg(feature = "main")]
use serde_json::json;

/// What `opencode acp` is: it asks its questions through `elicitation` when the client can show a form, and its sign-in is
/// interactive.
#[cfg(feature = "main")]
static PROFILE: Profile = Profile {
    id: "opencode",
    plugin: "opencode",
    name: "OpenCode",
    icon: "opencode",
    program: "opencode",
    args: &["acp"],
    auth: Auth::None,
    sign_in: SignIn::Terminal(&["auth", "login"]),
    sign_in_hint: "Run `opencode auth login` in a terminal, then try again.",
    client_capabilities: || json!({ "elicitation": { "form": {} } }),
    questions: true,
    plans: false,
};

#[cfg(feature = "main")]
#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    acp::start(&PROFILE);
}

#[cfg(all(test, feature = "main"))]
mod tests;
