//! Session providers: a plugin that declares `contributes.sessionProviders` answers calls and streams frames, and a plugin
//! with `permissions.sessionChat` (the Session chat) lists the providers, calls them and hears their frames. The host
//! sorts which plugin may do which and checks a frame's shape; it reads nothing of a frame but its session, which says
//! the chat's pages that get it (`follow`). A plugin that declares a provider gets no access to other plugins from it: it
//! can only answer the chat, and the chat is whoever the user approved for `sessionChat`.

use serde_json::{Value, json};
use wings_plugins::permissions::{may_use_session_chat, session_provider_ids};

use super::{Access, to_json};
use crate::page::runtime::Reply;

/// The most JSON a frame may hold: 4 MiB, over a large tool output (a build log, a file) and well under the 16 MiB a call's
/// arguments may take, which a frame that is behind the chat is held in memory for (`MAX_BROADCAST_BYTES_BEHIND`).
pub(super) const FRAME_MAX: usize = 4 * 1024 * 1024;

fn require_chat(access: &Access) -> Result<(), String> {
    if may_use_session_chat(&access.plugin) {
        Ok(())
    } else {
        Err(format!("{} may not use session providers", access.plugin.manifest.id))
    }
}

/// A provider of one of Wings' own plugins is a built-in integration plugin's, whose main writes to the agent CLI it runs
/// without a click: only one of Wings' own chats may call it or follow its sessions. A chat from outside still reaches
/// providers from outside.
fn may_reach(access: &Access, provider: &str) -> Result<(), String> {
    let plugin = provider.split_once('/').map_or(provider, |(plugin, _)| plugin);
    if !access.builtin && access.env.builtin(plugin) == Some(true) {
        return Err(format!("{} may not use {provider}: only Wings' own chat drives Wings' own providers", access.plugin.manifest.id));
    }
    Ok(())
}

/// `providers`: the session providers installed, for the chat.
pub(super) fn providers(access: &Access) -> Result<String, String> {
    require_chat(access)?;
    to_json(&access.env.session_providers())
}

/// `openPlugin`: Settings, Plugins at the plugin `plugin`, its page when it is installed, else the store's search for it. For
/// the chat, whose picker offers an agent whose plugin isn't on.
pub(super) fn open_plugin(access: &Access, params: &Value) -> Result<String, String> {
    require_chat(access)?;
    let plugin = params.get("plugin").and_then(Value::as_str).unwrap_or_default();
    let valid = !plugin.is_empty() && plugin.len() <= 64 && plugin.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !valid {
        return Err("openPlugin takes a plugin id: lowercase letters, digits and dashes".into());
    }
    access.env.open_plugin(plugin)?;
    Ok("null".into())
}

/// Whether `provider` names one as `<plugin>/<id>`, both parts non-empty.
fn well_formed(provider: &str) -> bool {
    provider.split_once('/').is_some_and(|(plugin, id)| !plugin.is_empty() && !id.is_empty() && !id.contains('/'))
}

/// The most characters of a session id a page may follow: a Claude Code session id is 36, and a page's name, which may
/// hold one, is up to 128 as well.
const SESSION_MAX: usize = 128;

/// `followSession` and `unfollowSession`'s `{ provider, session }`, checked, for the chat: the provider as `callProvider`
/// takes it and a session id of 1 to `SESSION_MAX` characters. Which frame may follow is `follow`'s to say.
pub(in crate::page::plugin) fn follow_params(access: &Access, method: &str, params: &Value) -> Result<(String, String), String> {
    require_chat(access)?;
    let provider = params.get("provider").and_then(Value::as_str).unwrap_or_default();
    if !well_formed(provider) {
        return Err(format!(r#"{method} takes a provider like "claude-code/claude""#));
    }
    may_reach(access, provider)?;
    let session = params.get("session").and_then(Value::as_str).unwrap_or_default();
    if session.is_empty() || session.chars().count() > SESSION_MAX {
        return Err(format!("{method} takes a session of 1 to {SESSION_MAX} characters"));
    }
    Ok((provider.to_owned(), session.to_owned()))
}

/// `callProvider`: a provider's `method` with `params`, for the chat.
pub(super) fn call_provider(access: &Access, params: &Value, reply: Reply) -> Result<(), String> {
    require_chat(access)?;
    let provider = params.get("provider").and_then(Value::as_str).unwrap_or_default();
    if !well_formed(provider) {
        return Err(r#"callProvider takes a provider like "claude-code/claude""#.into());
    }
    may_reach(access, provider)?;
    let method = params.get("method").and_then(Value::as_str).unwrap_or_default();
    if method.is_empty() || method.len() > 64 || !method.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
        return Err("callProvider takes a method of up to 64 lowercase letters, digits and _".into());
    }
    let arguments = match params.get("params") {
        Some(arguments @ Value::Object(_)) => arguments.clone(),
        None | Some(Value::Null) => json!({}),
        Some(_) => return Err("callProvider takes params as an object".into()),
    };
    access.env.call_provider(provider, method, arguments, reply);
    Ok(())
}

/// `sendFrame`: a frame the plugin streams as one of its providers, for the chat. It must be a JSON object with a `session`
/// and a `type`, both non-empty strings, in at most `FRAME_MAX` bytes. `provider` names which, and may be left out by a
/// plugin that declares one.
pub(super) fn send_frame(access: &Access, params: &Value) -> Result<String, String> {
    let id = &access.plugin.manifest.id;
    let declared: Vec<&str> = session_provider_ids(&access.plugin).collect();
    let provider = match (params.get("provider").and_then(Value::as_str), declared.as_slice()) {
        (_, []) => return Err(format!("{id} declares no session providers. Add contributes.sessionProviders to its manifest")),
        (None, [only]) => *only,
        (None, _) => return Err(format!("{id} declares several session providers: say which one streams the frame")),
        (Some(asked), _) => *declared.iter().find(|declared| **declared == asked).ok_or_else(|| format!("{id} has no session provider {asked}"))?,
    };
    let frame = params.get("frame").unwrap_or(&Value::Null);
    let text_field = |name: &str| frame.get(name).and_then(Value::as_str).is_some_and(|text| !text.is_empty());
    if !frame.is_object() {
        return Err("A frame is a JSON object".into());
    }
    if !text_field("session") || !text_field("type") {
        return Err("A frame needs a session and a type, both text".into());
    }
    let text = frame.to_string();
    if text.len() > FRAME_MAX {
        return Err(format!("A frame is up to {} MB of JSON", FRAME_MAX >> 20));
    }
    let session = frame["session"].as_str().unwrap_or_default();
    access.env.send_frame(id, provider, session, &text)?;
    Ok("null".into())
}

/// What a provider's `providerDone` says: its `error` message, or its `result`.
pub(super) fn answer(params: &Value) -> Result<String, String> {
    match params.get("error").and_then(Value::as_str) {
        Some(error) => Err(error.to_owned()),
        None => Ok(params.get("result").unwrap_or(&Value::Null).to_string()),
    }
}

#[cfg(test)]
mod tests;
