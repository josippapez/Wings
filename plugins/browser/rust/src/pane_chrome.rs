//! The chrome of a page drawn in the pane beside its chat, in place of the toolbar: an address row in a well with the profile
//! chip and Reload, and under the web view a foot that says whose turn it is, with Take over or Give back to Claude. The board
//! (`design/session-chat`) draws it so.

use crate::{address::shown_file, agent_page, browser_page::{command, extension_button}, profile::Profile, tabs::Tab};
use wings_plugin::ui::{Node, bar, icon, icon_button, icons, row, small, text, well};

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

/// The address row: a lock for https, the address, the profile chip, the extensions' buttons as the toolbar has them (the
/// person signs in for Claude here), the downloads button once the page has downloaded something, and Reload (Stop while
/// it loads).
pub fn address_row(tab: &Tab, downloads: Option<Node>) -> Node {
    let url = tab.url();
    let secure = url.starts_with("https://");
    let reload = if tab.state.loading {
        icon_button("Stop", &icons::CLOSE, || command("stop"))
    } else {
        icon_button("Reload", &icons::REFRESH_CW, || command("reload"))
    };
    let file = shown_file(url);
    let address = text(file.as_deref().unwrap_or_else(|| shown(url))).prop("size", "small").prop("truncate", true).prop("title", url).prop("grow", true);
    let well = well([row()
        .prop("gap", "s")
        .prop("align", "center")
        .maybe(secure.then(|| icon(24, 2.0, &icons::LOCK).prop("size", 12)))
        .child(address)
        .maybe(tab.profile.as_ref().map(chip))
        .children(tab.state.extensions.iter().map(extension_button))
        .maybe(downloads)
        .child(reload)])
    .prop("compact", true);
    // In a bar, which sets it in from the page's sides as the toolbar is.
    bar("none", [well]).key("address-row")
}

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
