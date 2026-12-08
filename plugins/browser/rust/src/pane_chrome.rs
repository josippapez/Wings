//! The chrome of a page drawn in the pane beside its chat, in place of the toolbar: an address row in a well with the profile
//! chip and Reload, and under the web view a foot that says whose turn it is, with Take over or Give back to Claude. The board
//! (`design/session-chat`) draws it so.

use crate::{address::shown_file, agent_page, browser_page::{command, extension_button}, profile::Profile, tabs::Tab};
use wings_plugin::{
    host,
    ui::{Node, bar, by_width, icon, icon_button, icons, row, small, stack, text, well},
};

/// The address as the row shows it: without its scheme, and without the slash of a bare host.
fn shown(url: &str) -> &str {
    let url = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
    url.strip_suffix('/').filter(|rest| !rest.contains('/')).unwrap_or(url)
}

/// The chip that says which browser profile the tab keeps its sign-ins in.
fn chip(profile: &Profile) -> Node {
    Node::new("Badge")
        .prop("small", true)
        .prop("title", profile.explained())
        .child(Node::new("Icon").prop("name", "claude").prop("size", 12))
        .child(text(format!("{} profile", profile.label())).prop("size", "tiny").prop("weight", "medium"))
}

/// Own tab: the page moves out of the chat's pane into a tab of its own, and the chat points at it.
fn own_tab_button() -> Node {
    Node::new("Button")
        .prop("variant", "outline")
        .prop("size", "sm")
        .prop("label", "Own tab")
        .prop("title", "Move Claude's browser into a tab of its own")
        .on("onClick", |_| drop(host::move_to_own_tab()))
        .child(icon(24, 2.0, &icons::EXTERNAL_LINK).prop("size", 12))
        .text("Own tab")
        .key("own-tab")
}

/// The address row: a lock for https, the address, the profile chip, the extensions' buttons as the toolbar has them (the
/// person signs in for Claude here), the downloads button once the page has downloaded something, Reload (Stop while
/// it loads) and Own tab. In a pane under `NARROW` points the chip and the buttons take a line of their own under the address, which
/// they squeezed to a few letters.
pub fn address_row(tab: &Tab, downloads: impl Fn() -> Option<Node>) -> Node {
    let url = tab.url();
    let secure = url.starts_with("https://");
    let reload = || {
        if tab.state.loading { icon_button("Stop", &icons::CLOSE, || command("stop")) } else { icon_button("Reload", &icons::REFRESH_CW, || command("reload")) }
    };
    let file = shown_file(url);
    let address = || {
        let lock = secure.then(|| icon(24, 2.0, &icons::LOCK).prop("size", 12));
        let words = text(file.as_deref().unwrap_or_else(|| shown(url))).prop("size", "small").prop("truncate", true).prop("title", url).prop("grow", true);
        [lock, Some(words)].into_iter().flatten()
    };
    let buttons = || tab.state.extensions.iter().map(extension_button).chain(downloads());
    let line = || row().prop("gap", "s").prop("align", "center");
    let wide = well([line().children(address()).maybe(tab.profile.as_ref().map(chip)).children(buttons()).child(reload()).child(own_tab_button())]).prop("compact", true);
    let mut rest = buttons().peekable();
    let layout = match (tab.profile.as_ref(), rest.peek().is_some()) {
        (None, false) => wide,
        (profile, _) => {
            let under = line().prop("justify", "between").maybe(profile.map(chip)).child(line().children(rest).child(icon_button("Own tab", &icons::EXTERNAL_LINK, || drop(host::move_to_own_tab())).tooltip("Move Claude's browser into a tab of its own")));
            let narrow = well([stack().prop("gap", "xs").child(line().children(address()).child(reload())).child(under)]).prop("compact", true);
            by_width(NARROW, wide, narrow)
        }
    };
    // In a bar, which sets it in from the page's sides as the toolbar is.
    bar("none", [layout]).key("address-row")
}

/// The width of the address row under which the chip and the buttons go under the address: a 380 point pane, less the
/// bar's sides.
const NARROW: f64 = 352.0;

/// The foot under the web view.
pub fn foot(driving: bool) -> Node {
    let (words, label) = if driving { ("You're driving. Claude waits.", "Give back to Claude") } else { ("Claude is on this page", "Take over") };
    let action = Node::new("Button")
        .prop("variant", "ghost")
        .prop("size", "sm")
        .on("onClick", move |_| agent_page::take_over(!driving))
        .child(icon(24, 2.0, &icons::HAND).prop("size", 13))
        .text(label);
    bar("top", [row().prop("gap", "s").prop("align", "center").child(small(words).prop("tone", "muted").prop("grow", true)).child(action)]).prop("variant", "slim").key("foot")
}
