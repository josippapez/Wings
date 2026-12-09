//! The chat is the built-in plugin whose manifest asks for `sessionChat`, whatever its id.

use serde_json::json;

use super::{plugin_tests::open_plugins, project_sections::section_key};
use crate::{
    installed::fixture::Data,
    page::runtime::fake::{self, idle},
};

fn install(data: &Data, id: &str, session_chat: bool) {
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    let manifest = json!({
        "permissions": { "sessionChat": session_chat },
        "contributes": { "views": views, "projectSections": [{ "id": "chats", "title": "Chats" }] },
    });
    data.install_script(id, manifest, &idle("main"), &[("chat", &fake::idle("page"))], &format!("{id}-scope"));
}

#[test]
fn a_plugin_asking_for_session_chat_is_the_chat_whatever_its_id_and_one_named_claude_chat_without_it_is_not() {
    let data = Data::temp();
    install(&data, "claude-chat", false);
    install(&data, "session-chat", true);
    data.make_builtin("session-chat");
    let (_app, window) = open_plugins(&data, &std::sync::Arc::default(), |_| {});
    window.read(|w, _| {
        assert!(w.has_chat());
        assert!(w.is_chat_page("session-chat", "chat"));
        assert!(!w.is_chat_page("claude-chat", "chat"));
        assert!(w.is_chats_section(&section_key("session-chat", "chats")));
        assert!(!w.is_chats_section(&section_key("claude-chat", "chats")));
    });

    let data = Data::temp();
    install(&data, "claude-chat", false);
    let (_app, window) = open_plugins(&data, &std::sync::Arc::default(), |_| {});
    window.read(|w, _| assert!(!w.has_chat(), "no plugin asks to be the chat"));
}

#[test]
fn a_plugin_from_outside_that_asks_for_session_chat_is_never_the_chat() {
    let data = Data::temp();
    install(&data, "outside", true);
    install(&data, "session-chat", true);
    data.make_builtin("session-chat");
    let (_app, window) = open_plugins(&data, &std::sync::Arc::default(), |_| {});
    window.read(|w, _| {
        assert!(w.is_chat_page("session-chat", "chat"));
        assert!(!w.is_chat_page("outside", "chat"), "an outside plugin is not the chat, though it is installed first");
    });

    let data = Data::temp();
    install(&data, "outside", true);
    let (_app, window) = open_plugins(&data, &std::sync::Arc::default(), |_| {});
    window.read(|w, _| assert!(!w.has_chat(), "only an outside plugin asks to be the chat"));
}
