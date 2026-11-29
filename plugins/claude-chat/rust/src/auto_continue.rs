//! Whether chats go on by themselves once a usage limit resets: for every chat, in the settings, or for one session, on the
//! limit's card and in the "…" menu, which wins. Wings keeps both (`autoContinue`) and lets the message go without a click
//! only where one is on.

use wings_plugin::{
    host, messages, task,
    ui::{Node, checkbox},
};

use crate::{
    chat::{self, Chat},
    limit_view,
    limit_wait::{CHOICE_CHANGED, Choice},
};

pub fn start() {
    messages::on(CHOICE_CHANGED, |_| load());
}

/// Reads the choice for this chat's session, and arms a limit that waits by it.
pub(crate) fn load() {
    read(limit_view::auto);
}

/// `load` as Claude Code starts: a limit whose reset passed while the chat wasn't running goes on now.
pub(crate) fn started() {
    read(limit_view::auto_after_start);
}

fn read(then: fn()) {
    let Some(id) = chat::with(|c| c.session.id.clone()) else { return };
    task::spawn(async move {
        // A Wings that doesn't know the call has no such choice.
        if let Ok(answer) = host::auto_continue(Some(&id)).await {
            chat::with(|c| c.auto_continue = Choice::of(&answer));
            if Choice::of(&answer).on() { then() } else { limit_view::unarm_auto() }
        }
    });
}

/// Lets this session go on by itself or not, which the host takes only right after the click this runs in.
fn set_here(on: bool) {
    let Some(id) = chat::with(|c| c.session.id.clone()) else { return };
    task::spawn(async move {
        match host::set_auto_continue(Some(&id), Some(on)).await {
            Ok(answer) => {
                chat::with(|c| c.auto_continue = Choice::of(&answer));
                if on { limit_view::auto() } else { limit_view::unarm_auto() }
            }
            Err(error) => chat::with(|c| c.session.items.push(crate::session::Item::Error(format!("Couldn't change whether the chat continues by itself: {error}")))),
        }
    });
}

/// The choice on the limit's card.
pub fn tick(c: &Chat) -> Option<Node> {
    c.session.id.as_ref()?;
    Some(checkbox("Always continue by itself in this chat", c.auto_continue.on(), set_here))
}

/// The choice in the header's "…" menu.
pub fn menu_item(c: &Chat) -> Option<Node> {
    c.session.id.as_ref()?;
    let on = c.auto_continue.on();
    let label = if on { "Stop continuing after a limit" } else { "Continue by itself after a limit" };
    Some(crate::view::menu_item(label, move || set_here(!on)).prop("title", "Whether this chat goes on by itself once a usage limit resets"))
}
