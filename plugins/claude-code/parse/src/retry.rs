//! Whether a failed turn is one that sending the prompt again can fix. Shapes are from Claude Code 2.1.334's schema.

use serde_json::Value;

/// HTTP statuses that say "not now": the request timed out, the account is rate limited, or the server failed or is
/// overloaded (529).
const BUSY: [u64; 7] = [408, 429, 500, 502, 503, 504, 529];

/// Claude Code's own kinds of failure that a second try can get past.
const LOST: [&str; 5] = ["connection_failed", "request_timeout", "stream_idle_timeout", "no_response", "computer_slept"];

/// Whether the failed `result` line is one that sending the prompt again can fix.
pub fn retryable(result: &Value) -> bool {
    result["api_error_status"].as_u64().is_some_and(|status| BUSY.contains(&status))
        || result["api_error_type"] == "overloaded_error"
        || result["api_error"].as_str().is_some_and(|kind| LOST.contains(&kind))
}
