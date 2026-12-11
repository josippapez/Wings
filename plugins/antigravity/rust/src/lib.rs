//! Runs Google's Antigravity CLI for the chat. The chat calls this plugin's provider `antigravity/agy`; its main runs
//! `agy acp`, which speaks the Agent Client Protocol, through the shared `acp` crate. The contract is in
//! docs/session-providers.md.

#[cfg(feature = "main")]
use acp::{Auth, Profile, SignIn};
#[cfg(feature = "main")]
use serde_json::json;

/// What `agy acp` is: no client capabilities (agy reads, writes and runs with its own tools) and a sign-in that ends when
/// it is done.
#[cfg(feature = "main")]
static PROFILE: Profile = Profile {
    id: "agy",
    plugin: "antigravity",
    name: "Antigravity",
    icon: "sparkles",
    program: "agy",
    args: &["acp"],
    auth: Auth::None,
    sign_in: SignIn::Exec(&["acp", "--login"]),
    sign_in_hint: "Run agy in a terminal once to sign in, then try again.",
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
