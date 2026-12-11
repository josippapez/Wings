//! The agents a chat can run, which the chat page's picker (`agents.rs`) and the `open_chat` tool of the main module both read.

/// The provider that runs Claude Code, as `callProvider` addresses it.
pub const PROVIDER: &str = "claude-code/claude";

/// The provider that runs Google's Antigravity CLI, which a chat can run instead of Claude Code.
pub const ANTIGRAVITY: &str = "antigravity/agy";

/// The providers that run OpenCode, Cursor's CLI agent and xAI's Grok Build.
pub const OPENCODE: &str = "opencode/opencode";
pub const CURSOR: &str = "cursor/cursor";
pub const GROK: &str = "grok/grok";

/// An agent a chat can run.
pub struct Known {
    /// `<plugin>/<id>`, as `callProvider` and a chat's `provider` arg name it.
    pub provider: &'static str,
    /// The plugin to install or turn on for it.
    pub plugin: &'static str,
    pub name: &'static str,
}

/// The agents Wings ships a plugin for, Claude Code first.
pub const KNOWN: [Known; 5] = [
    Known { provider: PROVIDER, plugin: "claude-code", name: "Claude Code" },
    Known { provider: ANTIGRAVITY, plugin: "antigravity", name: "Antigravity" },
    Known { provider: OPENCODE, plugin: "opencode", name: "OpenCode" },
    Known { provider: CURSOR, plugin: "cursor", name: "Cursor" },
    Known { provider: GROK, plugin: "grok", name: "Grok" },
];
