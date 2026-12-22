//! What main and the pages say to each other, in both frames.

/// A page tells main about itself under this name, and main asks every page to again under `WHO`.
pub const ANNOUNCE: &str = "browser:page";
pub const WHO: &str = "browser:who";

/// The settings page has every page close under `CLOSE_ALL`, and each says how many tabs it had under `CLOSED` as it goes.
pub const CLOSE_ALL: &str = "browser:close-all";
pub const CLOSED: &str = "browser:closed";

/// The name a page answers main's asks under: one for each page, so only that page hears them.
pub fn cmd_name(id: &str) -> String {
    format!("browser:cmd:{id}")
}

/// The asks to use a site that wait for the person, which main publishes, and what the modal answers one with
/// (`{ id, allow }`).
pub const ACCESS: &str = "browser:access";
pub const ACCESS_ASK: &str = "browser:access:answer";

/// How often a wait looks again: the page's state changes by itself, a script has to be asked.
pub const WAIT_POLL_MS: u32 = 250;
