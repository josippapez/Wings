//! The one Browser every plugin and the app open web pages in: beside the chat in front, or as the project's Browser tab.
//! Its page is opened once for a place. Asked again, it hears what to open (`viewArgs`) and opens it as a tab of its own.

use std::path::Path;

use gpui::{Context, Window};
use serde_json::{Value, json};

use super::{Active, Workspace};

/// Wings' own Browser, and the view its web pages are in.
const BROWSER: &str = "browser";
/// Its setting for where links open: `"system"` is the system browser. Anything else, or none, is Wings.
const OPEN_LINKS: &str = "openLinks";

/// Whether `plugin`'s `view` is Browser's page.
pub(super) fn is_browser(plugin: &str, view: &str) -> bool {
    (plugin, view) == (BROWSER, BROWSER)
}

impl Workspace {
    /// Opens a page in Browser as `args` (`{ url, profile? }`) say. In the Chat view it is the Browser docked beside the chat
    /// in front, which stays in front. Elsewhere the project's Browser tab comes to the front. The tab's id, or None when Browser
    /// isn't on.
    pub(super) fn open_web_page(&mut self, args: Value, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        let chat = self.chat_for_docking(BROWSER);
        let front = match self.shown.active {
            Active::Plugin(front) => Some(front),
            _ => None,
        };
        let tabs = || self.shown.plugin_tabs.iter().filter(|tab| is_browser(&tab.plugin, &tab.view));
        let open = match chat {
            Some(chat) => tabs().find(|tab| tab.opener == Some(chat)),
            None => tabs().find(|tab| Some(tab.id) == front || (tab.opener.is_some() && tab.opener == front)).or_else(|| tabs().rfind(|tab| tab.opener.is_none())),
        };
        let (id, own) = match open {
            Some(tab) => {
                tab.page.read(cx).hear_view_args(&args);
                (tab.id, tab.own)
            }
            None => {
                let mut args = args;
                if let Some(chat) = chat {
                    args["for"] = super::agent_terminals::page_caller(chat).into();
                }
                (self.new_plugin_tab(BROWSER, BROWSER, Some(args), cx)?, false)
            }
        };
        match chat.filter(|_| !own) {
            Some(chat) => self.dock_beside_chat(id, chat, cx),
            None => self.show(Active::Plugin(id), window, cx),
        }
        Some(id)
    }

    /// Opens the web address `url`, a link from `plugin`, in Browser when that is where links open. ⌥ held uses the other one.
    /// False when it is the system browser's to open: Browser is off, or the link is Browser's own way out of Wings.
    pub(super) fn open_link_in_browser(&mut self, plugin: &str, url: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if plugin == BROWSER || wings_plugins::fetch::web_address(url).is_none() {
            return false;
        }
        self.links_open_in_wings() != window.modifiers().alt && self.open_web_page(json!({ "url": url }), window, cx).is_some()
    }

    /// `open_link_in_browser`, else the system browser, for a link clicked in the app itself.
    pub(super) fn open_web_link(&mut self, plugin: &str, url: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if self.open_link_in_browser(plugin, url, window, cx) { Ok(()) } else { self.plugin_env.open_in_system_browser(url) }
    }

    /// Opens the web page `file`, which a page's `openLocalFile` named, in Browser when that is where links open. ⌥ held uses
    /// the other one. Its default app has it too when Wings doesn't serve it (`web::serve`) or Browser is off.
    pub(super) fn open_web_file(&mut self, file: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.links_open_in_wings() != window.modifiers().alt
            && let Ok(served) = crate::web::serve::serve(&self.config.project, &file.to_string_lossy())
            && self.open_web_page(json!({ "url": served.url }), window, cx).is_some()
        {
            return;
        }
        self.open_local_file_outside(file, false, cx);
    }

    fn links_open_in_wings(&self) -> bool {
        self.plugins.iter().find(|installed| installed.id == BROWSER).is_some_and(|browser| browser.host.stored(OPEN_LINKS) != Some(json!("system")))
    }
}
