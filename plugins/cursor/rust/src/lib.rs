//! Runs Cursor's CLI agent for the chat. The chat calls this plugin's provider `cursor/cursor`; its main runs
//! `cursor-agent acp`, which speaks the Agent Client Protocol with Cursor's own extensions (`cursor/ask_question`,
//! `cursor/create_plan`, `cursor/update_todos`), through the shared `acp` crate. The contract is in
//! docs/session-providers.md.

#[cfg(feature = "main")]
use acp::{Auth, Profile, SignIn};
#[cfg(feature = "main")]
use serde_json::json;

/// What `cursor-agent acp` is: it wants `authenticate` with `cursor_login` before a session, and `parameterizedModelPicker`
/// gives the model and its fast mode as options of their own.
#[cfg(feature = "main")]
static PROFILE: Profile = Profile {
    id: "cursor",
    plugin: "cursor",
    name: "Cursor",
    icon: "cursor",
    program: "cursor-agent",
    args: &["acp"],
    auth: Auth::Method("cursor_login"),
    sign_in: SignIn::Terminal(&["login"]),
    sign_in_hint: "Run `cursor-agent login` in a terminal, then try again.",
    client_capabilities: || json!({ "_meta": { "parameterizedModelPicker": true } }),
    questions: true,
    plans: true,
};

#[cfg(feature = "main")]
#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    acp::start(&PROFILE);
}

#[cfg(all(test, feature = "main"))]
mod tests;
