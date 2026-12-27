//! The chrome of a page drawn in the pane beside its chat: the strip of tabs with Expand and Close, an address row that keeps the
//! address wide, and under an agent's tab a foot that says whose turn it is. And the profile chip, which the toolbar has too.

use crate::{
    agent_page,
    browser_page::{command, open_in_profile},
    profile::{MAIN, Profile},
    tabs::Tab,
};
use wings_plugin::{
    host::{self, AccountChoice},
    ui::{Node, bar, icon, icon_button, icons, menu, menu_heading, menu_separator, row, slot, small, stack, text},
};

/// Lucide's `maximize-2` and `chevron-down`.
const EXPAND: [&str; 4] = ["M15 3h6v6", "m21 3-7 7", "m3 21 7-7", "M9 21H3v-6"];
const CHEVRON_DOWN: [&str; 1] = ["m6 9 6 6 6-6"];

/// The profiles a page can be opened in: Main, then each Claude account's, with what the menu says under it.
fn profiles(accounts: &[AccountChoice]) -> Vec<(Option<Profile>, String)> {
    let of = |account: &AccountChoice| {
        let said = account.email.as_ref().map_or_else(|| "Claude account".to_owned(), |email| format!("Claude account {email}"));
        (Some(Profile::of_account(account.name.as_deref())), said)
    };
    std::iter::once((None, "Your own browsing".to_owned())).chain(accounts.iter().map(of)).collect()
}

/// The chip that names the profile the tab keeps its sign-ins in, and opens a menu to open the page in another.
pub fn profile_menu(tab: &Tab, accounts: &[AccountChoice]) -> Node {
    let profile = tab.profile.as_ref();
    let name = profile.map_or_else(|| MAIN.to_owned(), Profile::label);
    let explained = profile.map_or_else(|| "Main profile: your own browsing.".to_owned(), Profile::explained);
    let words = text(name.as_str()).prop("size", "small");
    let face = row().prop("gap", "xs").prop("align", "center").child(words).child(icon(24, 2.0, &CHEVRON_DOWN).prop("size", 12));
    let trigger = Node::new("Button").prop("variant", "ghost").prop("size", "sm").prop("label", format!("{name} profile")).prop("title", explained).child(face);
    let items = profiles(accounts).into_iter().map(|(other, said)| {
        let here = other.as_ref().map(|other| &other.partition) == profile.map(|profile| &profile.partition);
        let key = other.as_ref().map_or_else(|| "main".to_owned(), |other| other.partition.clone());
        let name = other.as_ref().map_or_else(|| MAIN.to_owned(), Profile::label);
        Node::new("Button")
            .key(format!("profile-{key}"))
            .prop("description", said)
            .prop("pressed", here)
            .on("onClick", move |_| {
                if !here {
                    open_in_profile(other.clone());
                }
            })
            .text(name)
    });
    let heading = if tab.blank { "Browse in" } else { "Open this page in" };
    let manage = Node::new("Button").key("manage-profiles").on("onClick", |_| drop(host::open_settings())).text("Manage profiles");
    menu(trigger, std::iter::once(menu_heading(heading)).chain(items).chain([menu_separator(), manage]), true).key("profile")
}

/// The buttons at the end of the pane's tabs, which move the page out of it: Expand to a tab of its own, and Close, which puts it
/// away with its tabs.
pub fn strip(tabs: Node) -> Node {
    let expand = icon_button("Expand to a full tab", &EXPAND, || drop(host::move_to_own_tab()));
    let close = icon_button("Close", &icons::CLOSE, || drop(host::put_away())).tooltip("Close. Its tabs stay until you open it again");
    tabs.child(slot("actions", row().prop("gap", "xs").prop("align", "center").child(expand).child(close)))
}

/// The least width of the address and the buttons round it, in points. Beside it goes `rest`, where the pane has the room: in one
/// 300 points wide the address was 16.
const ADDRESS_LEAST: f64 = 250.0;

/// The address row: Back, Reload (Stop while it loads), the address and the profile, then `rest`, the extensions and the menu, on a
/// line of their own in a narrow pane.
pub fn address_row(tab: &Tab, accounts: &[AccountChoice], address: Node, rest: impl IntoIterator<Item = Node>) -> Node {
    let reload = if tab.state.loading { icon_button("Stop", &icons::CLOSE, || command("stop")) } else { icon_button("Reload", &icons::REFRESH_CW, || command("reload")) };
    let line = row()
        .prop("gap", "xs")
        .prop("align", "center")
        .child(icon_button("Back", &icons::CHEVRON_LEFT, || command("back")).disabled(!tab.state.can_go_back))
        .child(reload)
        .child(stack().prop("grow", true).child(address))
        .child(profile_menu(tab, accounts));
    let rest = row().prop("gap", "xs").prop("align", "center").children(rest);
    let both = row().prop("gap", "xs").prop("align", "center").prop("justify", "end").prop("wrap", true);
    // In a bar, which sets it in from the page's sides as the toolbar is.
    bar("none", [both.child(stack().prop("grow", true).prop("minWidth", ADDRESS_LEAST).child(line)).child(rest)]).key("address-row")
}

/// The foot under the web view of an agent's tab.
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
