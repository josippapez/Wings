//! What differs between the agents that speak the Agent Client Protocol: the program, how it signs in and what it is called.
//! Everything else is the protocol, which `mapper.rs` and `runs.rs` carry out.

use serde_json::Value;

/// What an agent needs between `initialize` and `session/new`.
pub enum Auth {
    /// Nothing: `session/new` fails with `Authentication required` when nobody is signed in (Antigravity, OpenCode).
    None,
    /// `authenticate` with this method id (Cursor's `cursor_login`).
    Method(&'static str),
    /// `authenticate` with `cached_token` when `initialize` lists it, else the `_meta.defaultAuthMethodId` it names, saying
    /// the client is headless (Grok). Neither: nobody is signed in.
    Listed,
}

/// How the person signs in to the agent.
pub enum SignIn {
    /// The program ends once they are signed in, as `agy acp --login` does: the plugin runs it and waits.
    Exec(&'static [&'static str]),
    /// An interactive command, which opens in a terminal the person sees (`panes` in the manifest names it).
    Terminal(&'static [&'static str]),
}

pub struct Profile {
    /// The provider's id in the manifest (`agy`): the chat addresses it as `<plugin>/<id>`.
    pub id: &'static str,
    /// The plugin's id.
    pub plugin: &'static str,
    /// What the agent is called in what the person reads.
    pub name: &'static str,
    pub icon: &'static str,
    pub program: &'static str,
    pub args: &'static [&'static str],
    pub auth: Auth,
    pub sign_in: SignIn,
    /// Said after "<name> isn't signed in." when the agent refuses for want of a sign-in.
    pub sign_in_hint: &'static str,
    /// The `clientCapabilities` of `initialize`: none the agent could use to read, write or run for itself, so it does that
    /// with its own tools. Some agents take more (OpenCode asks its questions through `elicitation`).
    pub client_capabilities: fn() -> Value,
    /// It asks the person questions the chat can show (`capabilities.questions`).
    pub questions: bool,
    /// It proposes plans the person approves (`capabilities.plans`).
    pub plans: bool,
}
