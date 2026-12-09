//! What a turn spends, as far as reading the lines needs it: how far a subagent has got, the prompt cache's clock and
//! how the session is billed.

use serde_json::Value;

/// How long the prompt cache lasts after the last request that used it.
pub const CACHE_5M: u64 = 5 * 60_000;
pub const CACHE_1H: u64 = 60 * 60_000;

/// How far a subagent has got, from its `task_progress` lines.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct AgentProgress {
    pub tokens: u64,
    pub tool_uses: u64,
    pub duration_ms: u64,
    /// Its kind (`subagent_type`, like "Explore"), the tool it called last (`last_tool_name`) and its own one-line status
    /// (`summary`, which Claude Code only writes when its agent progress summaries are on). A line that lacks one leaves
    /// what the last line said.
    pub kind: Option<String>,
    pub last_tool: Option<String>,
    pub summary: Option<String>,
}

/// The prompt cache's clock, which the session's frames say as when it goes cold (`usage.cache_until`).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct CacheClock {
    /// When the last request was sent (ms), and whether it wrote a one-hour cache. 0: none heard yet.
    pub requested: u64,
    pub hour: bool,
}

impl CacheClock {
    /// A request was sent at `at` (ms) with this `usage`: the cache clock restarts, and the lifetime is the one it wrote.
    pub fn requested_at(&mut self, at: u64, usage: &Value) {
        self.requested = at;
        self.note_cache(usage);
    }

    /// What a request wrote to the cache says how long it lasts; one that only read it says nothing.
    pub fn note_cache(&mut self, usage: &Value) {
        let written = &usage["cache_creation"];
        if written["ephemeral_1h_input_tokens"].as_u64().unwrap_or(0) > 0 {
            self.hour = true;
        } else if written["ephemeral_5m_input_tokens"].as_u64().unwrap_or(0) > 0 {
            self.hour = false;
        }
    }

    /// When the cache goes cold (ms), None before any request.
    pub fn until(&self) -> Option<u64> {
        (self.requested > 0).then(|| self.requested + if self.hour { CACHE_1H } else { CACHE_5M })
    }
}

/// Whether an `init`'s `apiKeySource` is a key billed per token.
pub fn bills_per_token(source: &str) -> bool {
    matches!(source, "ANTHROPIC_API_KEY" | "apiKeyHelper" | "/login managed key")
}
