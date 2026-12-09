//! The agents a new chat can run: the running plugins' session providers, one chat tab per agent chosen in the menus, and none for
//! an agent whose plugin isn't there.

use gpui::{TestApp, TestAppWindow, px, size};
use serde_json::json;

use super::{
    Active::Plugin,
    Workspace,
    tests::open_sized,
    views::ChatAgent,
    views_tests::{preview_on, set_view},
};
use crate::{
    installed::fixture::Data,
    page::runtime::fake,
    workspace::views::View,
};

/// The chat, and the provider plugins named in `agents` as `(plugin, provider id, name, icon)`.
fn data(agents: &[(&str, &str, &str, &str)]) -> Data {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true, "newTab": true }]);
    data.install_script("chat", json!({ "permissions": { "sessionChat": true }, "contributes": { "views": views } }), &fake::idle("main"), &[("chat", &fake::idle("page"))], "chat-scope");
    for (plugin, id, name, icon) in agents {
        let providers = json!([{ "id": id, "name": name, "icon": icon }]);
        data.install_script(plugin, json!({ "contributes": { "sessionProviders": providers } }), &fake::idle("main"), &[], &format!("{plugin}-scope"));
    }
    data
}

fn open(data: &Data) -> (TestApp, TestAppWindow<Workspace>) {
    let (app, mut window) = open_sized(Some(size(px(1000.0), px(640.0))), |config| config.plugins = Some(data.paths()));
    window.draw();
    preview_on(&mut window);
    set_view(&mut window, View::Chat);
    (app, window)
}

fn agent(provider: &str, name: &str, icon: &str) -> ChatAgent {
    ChatAgent { provider: provider.into(), name: name.into(), icon: icon.into() }
}

#[test]
fn the_new_chat_menus_list_the_running_providers_with_claude_code_first_and_leave_out_one_that_isnt_there() {
    let both = data(&[("antigravity", "agy", "Antigravity", "sparkles"), ("claude-code", "claude", "Claude Code", "terminal")]);
    let (_app, window) = open(&both);
    let listed = window.read(|w, _| w.chat_agents());
    assert_eq!(listed, [agent("claude-code/claude", "Claude Code", "terminal"), agent("antigravity/agy", "Antigravity", "sparkles")]);
    let alone = data(&[("claude-code", "claude", "Claude Code", "terminal")]);
    let (_app, window) = open(&alone);
    assert_eq!(window.read(|w, _| w.chat_agents()), [agent("claude-code/claude", "Claude Code", "terminal")]);
}

#[test]
fn a_new_chat_with_an_agent_is_a_tab_of_its_own_that_names_it_each_time() {
    let both = data(&[("antigravity", "agy", "Antigravity", "sparkles"), ("claude-code", "claude", "Claude Code", "terminal")]);
    let (_app, mut window) = open(&both);
    for _ in 0..2 {
        window.update(|w, window, cx| assert!(w.new_chat_with("antigravity/agy", window, cx)));
        window.draw();
    }
    window.update(|w, window, cx| assert!(w.new_chat_with("claude-code/claude", window, cx)));
    window.draw();
    let args: Vec<_> = window.read(|w, _| w.shown.plugin_tabs.iter().filter(|tab| tab.plugin == "chat").map(|tab| tab.args.clone()).collect());
    assert_eq!(args, [Some(json!({ "provider": "antigravity/agy" })), Some(json!({ "provider": "antigravity/agy" })), Some(json!({ "provider": "claude-code/claude" }))], "two chats with one agent are two tabs");
    assert!(matches!(window.read(|w, _| w.active()), Plugin(_)));
}
