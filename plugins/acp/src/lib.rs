//! What the plugins that run an Agent Client Protocol agent share (docs/session-providers.md, ACP providers). A plugin
//! gives `start` its `Profile`; this runs the agent's programs for the chat, takes them over after a restart, and turns what
//! they say into `wings.session.v1` frames.

mod mapper;
mod profile;
mod runs;

pub use profile::{Auth, Profile, SignIn};
pub use runs::start;
#[cfg(any(test, feature = "test-support"))]
pub use runs::testing;
