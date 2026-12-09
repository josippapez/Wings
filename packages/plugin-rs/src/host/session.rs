//! Session providers: the channel between a plugin that provides coding agent sessions and the Session chat that draws
//! them. A provider declares `contributes.sessionProviders` in its manifest, answers the chat's calls with
//! `on_provider_call` and streams what its agent does with `send_frame`. The chat has `permissions.sessionChat`, lists the
//! providers with `providers`, calls one with `call_provider` and hears every frame with `on_provider_frame`; a page of the
//! chat follows one session with `follow_session` and hears its frames, paced, with `on_session_frames`. A provider is
//! addressed as `<plugin>/<id>`. Wings checks a frame is a JSON object with a `session` and a `type`, both text, in at
//! most 4 MB, and reads nothing else of it. Needs a Wings with session providers.

use super::{Pending, call, on};
use crate::task;
use serde_json::{Value, json};
use std::{cell::RefCell, future::Future, pin::Pin, rc::Rc};

type Answer = Pending<Result<Value, String>>;
type Handler = Rc<dyn Fn(String, Value) -> Pin<Box<dyn Future<Output = Result<Value, String>>>>>;

thread_local! {
    /// The handlers of `on_provider_call` and `on_provider_call_for`, with the provider id each is for, if one.
    static HANDLERS: RefCell<Vec<(Option<String>, Handler)>> = const { RefCell::new(Vec::new()) };
    static LISTENING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `wings.providers`: the session providers installed, each `{ provider, plugin, id, name, icon? }`, where `provider` is
/// the `<plugin>/<id>` the other calls take. Needs `permissions.sessionChat`. Ask for it when the frame starts, then hear
/// changes with `on_providers`.
pub fn providers() -> Answer {
    call("providers", json!({}))
}

/// Hears the list `providers` answers (an array) each time it changes: when a plugin that provides sessions turns on,
/// updates or is removed. Only a plugin with `permissions.sessionChat` hears it. It doesn't send the list as it is now:
/// ask for that with `providers`.
pub fn on_providers(listener: impl Fn(&Value) + 'static) {
    on("providers", move |_, list| listener(list));
}

/// `wings.callProvider`: calls the provider's `method` (up to 64 lowercase letters, digits and `_`, like `list_sessions`)
/// with `params`, an object, and answers what its handler answered. It fails with a message when the provider isn't
/// installed or its handler fails, and when it hasn't answered in 60 seconds. Needs `permissions.sessionChat`. A provider can call
/// no other plugin's.
pub fn call_provider(provider: &str, method: &str, params: &Value) -> Answer {
    call("callProvider", json!({ "provider": provider, "method": method, "params": params }))
}

/// Answers the chat's calls of this plugin's providers with `handler`, which gets the method and its params and answers
/// JSON, or an error that goes back to the chat as a message. The plugin's main runs it. A plugin that declares several
/// providers can tell them apart with `on_provider_call_for`; this answers whichever has none of its own.
pub fn on_provider_call<F, Fut>(handler: F)
where
    F: Fn(String, Value) -> Fut + 'static,
    Fut: Future<Output = Result<Value, String>> + 'static,
{
    register(None, handler);
}

/// `on_provider_call` for the provider `provider` (its `id` in the manifest) only.
pub fn on_provider_call_for<F, Fut>(provider: &str, handler: F)
where
    F: Fn(String, Value) -> Fut + 'static,
    Fut: Future<Output = Result<Value, String>> + 'static,
{
    register(Some(provider.to_owned()), handler);
}

fn register<F, Fut>(provider: Option<String>, handler: F)
where
    F: Fn(String, Value) -> Fut + 'static,
    Fut: Future<Output = Result<Value, String>> + 'static,
{
    let handler: Handler = Rc::new(move |method, params| Box::pin(handler(method, params)));
    HANDLERS.with(|handlers| handlers.borrow_mut().push((provider, handler)));
    if !LISTENING.with(|listening| listening.replace(true)) {
        on("providerCall", |token, asked| {
            let method = asked["method"].as_str().unwrap_or_default().to_owned();
            let provider = asked["provider"].as_str().unwrap_or_default().to_owned();
            let handler = HANDLERS.with(|handlers| {
                let handlers = handlers.borrow();
                let own = handlers.iter().find(|(id, _)| id.as_deref() == Some(provider.as_str()));
                own.or_else(|| handlers.iter().find(|(id, _)| id.is_none())).map(|(_, handler)| handler.clone())
            });
            let params = asked["params"].clone();
            task::spawn(async move {
                let result = match handler {
                    Some(handler) => handler(method.clone(), params).await,
                    None => Err(format!("{provider} has no handler for {method}")),
                };
                drop(call("providerDone", done_params(token, result)));
            });
        });
    }
}

/// The `providerDone` params: the `error` when the handler failed, else its `result`.
fn done_params(token: u32, result: Result<Value, String>) -> Value {
    match result {
        Ok(result) => json!({ "token": token, "result": result }),
        Err(error) => json!({ "token": token, "error": error }),
    }
}

/// `wings.sendFrame`: streams a frame from this plugin's provider to the chat, which hears it with `on_provider_frame` along
/// with this provider's `<plugin>/<id>`. A frame is a JSON object with a `session` and a `type`, both non-empty text, in
/// at most 4 MB of JSON; anything else is refused with a message. Frames reach the chat in the order they are sent. Needs one
/// provider in `contributes.sessionProviders`; a plugin with several uses `send_frame_as`. It fails when the chat is too
/// far behind to take the frame, which the provider answers by sending a `snapshot` when asked.
pub fn send_frame(frame: &Value) -> Answer {
    call("sendFrame", json!({ "frame": frame }))
}

/// `send_frame` as the provider `provider` (its `id` in the manifest), for a plugin that declares several.
pub fn send_frame_as(provider: &str, frame: &Value) -> Answer {
    call("sendFrame", json!({ "provider": provider, "frame": frame }))
}

/// Hears each frame any provider streams: the `<plugin>/<id>` that sent it and the frame. Only a plugin with
/// `permissions.sessionChat` hears them, in the main frame, and one provider's arrive in the order it sent them.
pub fn on_provider_frame(listener: impl Fn(&str, &Value) + 'static) {
    on("providerFrame", move |_, heard| listener(heard["provider"].as_str().unwrap_or_default(), &heard["frame"]));
}

/// `wings.followSession`: this page hears the frames of `session` (its id, 1 to 128 characters) that `provider`
/// (`<plugin>/<id>`) streams from now on, with `on_session_frames`. A page may follow several sessions; it stops with
/// `unfollow_session` or when it closes. Only a page of a plugin with `permissions.sessionChat` follows: main hears every
/// frame already. Needs Wings 0.2.202.
pub fn follow_session(provider: &str, session: &str) -> Answer {
    call("followSession", json!({ "provider": provider, "session": session }))
}

/// `wings.unfollowSession`: this page stops hearing the frames of `session` of `provider`, and those still on their way
/// to it are dropped. Needs Wings 0.2.202.
pub fn unfollow_session(provider: &str, session: &str) -> Answer {
    call("unfollowSession", json!({ "provider": provider, "session": session }))
}

/// Hears the frames of the sessions this page follows (`follow_session`): `listener` gets each frame's `<plugin>/<id>`
/// and the frame, in the order they were streamed. Wings hands them over in batches, at most one every 33 ms, and the
/// page builds once after each batch however many frames it held. Needs Wings 0.2.202.
pub fn on_session_frames(listener: impl Fn(&str, &Value) + 'static) {
    on("sessionFrames", move |_, batch| {
        for heard in batch.as_array().into_iter().flatten() {
            listener(heard["provider"].as_str().unwrap_or_default(), &heard["frame"]);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::{testing, tests::record};
    use super::*;
    use crate::task::run_ready;
    use std::cell::RefCell;

    #[test]
    fn each_call_sends_the_params_the_app_reads() {
        let calls = record(&[]);
        drop(providers());
        drop(call_provider("claude-code/claude", "list_sessions", &json!({ "limit": 5 })));
        drop(send_frame(&json!({ "session": "s1", "type": "turn.started" })));
        drop(send_frame_as("claude", &json!({ "session": "s1", "type": "turn.started" })));
        drop(follow_session("claude-code/claude", "s1"));
        drop(unfollow_session("claude-code/claude", "s1"));
        assert_eq!(
            *calls.borrow(),
            [
                ("providers", json!({})),
                ("callProvider", json!({ "provider": "claude-code/claude", "method": "list_sessions", "params": { "limit": 5 } })),
                ("sendFrame", json!({ "frame": { "session": "s1", "type": "turn.started" } })),
                ("sendFrame", json!({ "provider": "claude", "frame": { "session": "s1", "type": "turn.started" } })),
                ("followSession", json!({ "provider": "claude-code/claude", "session": "s1" })),
                ("unfollowSession", json!({ "provider": "claude-code/claude", "session": "s1" })),
            ]
            .map(|(method, params)| (method.to_owned(), params))
        );
    }

    #[test]
    fn the_chat_hears_the_list_and_each_frame_with_its_provider() {
        testing::answer(|_, _| Ok(Value::Null));
        let heard = Rc::new(RefCell::new(Vec::<String>::new()));
        let seen = heard.clone();
        on_providers(move |list| seen.borrow_mut().push(format!("providers {list}")));
        let seen = heard.clone();
        on_provider_frame(move |provider, frame| seen.borrow_mut().push(format!("frame {provider} {frame}")));
        super::super::deliver("providers", 0, r#"[{"provider":"a/b"}]"#.into());
        super::super::deliver("providerFrame", 0, r#"{"provider":"a/b","frame":{"session":"s","type":"x","seq":1}}"#.into());
        super::super::deliver("providerFrame", 0, r#"{"provider":"a/b","frame":{"session":"s","type":"x","seq":2}}"#.into());
        run_ready();
        assert_eq!(
            *heard.borrow(),
            [
                r#"providers [{"provider":"a/b"}]"#,
                r#"frame a/b {"seq":1,"session":"s","type":"x"}"#,
                r#"frame a/b {"seq":2,"session":"s","type":"x"}"#,
            ]
        );
    }

    #[test]
    fn a_following_page_hears_each_frame_of_a_batch_in_order() {
        testing::answer(|_, _| Ok(Value::Null));
        let heard = Rc::new(RefCell::new(Vec::<String>::new()));
        let seen = heard.clone();
        on_session_frames(move |provider, frame| seen.borrow_mut().push(format!("{provider} {}", frame["seq"])));
        let batch = r#"[{"provider":"a/b","frame":{"session":"s","type":"x","seq":1}},{"provider":"a/c","frame":{"session":"s","type":"x","seq":2}}]"#;
        super::super::deliver("sessionFrames", 0, batch.into());
        run_ready();
        assert_eq!(*heard.borrow(), ["a/b 1", "a/c 2"]);
    }

    #[test]
    fn a_provider_answers_each_call_with_its_result_or_error_by_the_calls_token() {
        let calls = record(&[]);
        on_provider_call(|method, params| async move {
            match method.as_str() {
                "models" => Ok(json!([params["account"]])),
                other => Err(format!("no {other}")),
            }
        });
        on_provider_call_for("other", |_, _| async { Ok(json!("other's")) });
        super::super::deliver("providerCall", 4, r#"{"provider":"claude","method":"models","params":{"account":"work"}}"#.into());
        super::super::deliver("providerCall", 5, r#"{"provider":"claude","method":"nope","params":{}}"#.into());
        super::super::deliver("providerCall", 6, r#"{"provider":"other","method":"models","params":{}}"#.into());
        run_ready();
        assert_eq!(
            *calls.borrow(),
            [
                ("providerDone", json!({ "token": 4, "result": ["work"] })),
                ("providerDone", json!({ "token": 5, "error": "no nope" })),
                ("providerDone", json!({ "token": 6, "result": "other's" })),
            ]
            .map(|(method, params)| (method.to_owned(), params))
        );
    }
}
