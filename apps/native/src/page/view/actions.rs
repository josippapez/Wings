//! What a page does with presses, shortcuts and picks, and the presses the tests and shots make.
use super::*;

impl PageView {
    /// The terminals the agent of this page's tab opened, by pane, which its `Terminal` nodes may draw, and the JSON list
    /// the page hears them as (`terminals`). Nothing is sent when it is what the page heard last.
    pub fn set_terminals(&mut self, panes: Vec<usize>, json: String, cx: &mut Context<Self>) {
        if self.terminals_told.as_deref() == Some(json.as_str()) {
            return;
        }
        if let Some(runtime) = &self.runtime {
            runtime.inbox().send(Message::Terminals, 0, json.clone());
        }
        self.terminals = panes;
        self.terminals_told = Some(json);
        cx.notify();
    }

    /// The tabs this page opened for its agent, by tab id, which its `OpenedTab` nodes may draw, and the JSON list the page
    /// hears them as (`tabs`). Nothing is sent when it is what the page heard last.
    pub fn set_tabs(&mut self, tabs: Vec<usize>, json: String, cx: &mut Context<Self>) {
        if self.tabs_told.as_deref() == Some(json.as_str()) {
            return;
        }
        if let Some(runtime) = &self.runtime {
            runtime.inbox().send(Message::Tabs, 0, json.clone());
        }
        self.tabs = tabs;
        self.tabs_told = Some(json);
        cx.notify();
    }

    /// Which of the page's tabs are linked ones: they run in other projects, so the page draws them but never owns them.
    pub fn set_linked_tabs(&mut self, linked: Vec<usize>) {
        self.linked = linked;
    }

    /// The tabs of `set_tabs` that are linked ones, by tab id.
    pub fn linked_tabs(&self) -> Vec<usize> {
        self.linked.clone()
    }

    /// The JSON list of the tabs of the page's project (`projectTabs`). Nothing is sent when it is what the page heard last,
    /// and nothing is drawn: the app draws nothing of the page from it, so the page's own answer is what draws.
    pub fn set_project_tabs(&mut self, json: String) {
        if self.project_tabs_told.as_deref() == Some(json.as_str()) {
            return;
        }
        if let Some(runtime) = &self.runtime {
            runtime.inbox().send(Message::ProjectTabs, 0, json.clone());
        }
        self.project_tabs_told = Some(json);
    }

    /// A section row that opened this page's tab named `select` (`SectionRow.select`): the page hears it as `onSectionSelect`.
    pub fn hear_section_select(&self, json: String) {
        if let Some(runtime) = &self.runtime {
            runtime.inbox().send(Message::SectionSelect, 0, json);
        }
    }

    /// Tells a page opened for another tab where it is drawn: `pane` in its opener's page, `page` as a tab of its own
    /// (`placed`), with `opener`, the tab it was opened for as `{ title, state }`, while that tab is open. Nothing is sent,
    /// and nothing drawn, when it is what the page heard last.
    pub fn set_placed(&self, placed: &'static str, opener: Option<serde_json::Value>) {
        let told = serde_json::json!({ "placed": placed, "opener": opener }).to_string();
        if self.placed_told.borrow().as_ref().is_some_and(|(_, was)| *was == told) {
            return;
        }
        if let Some(runtime) = &self.runtime {
            runtime.inbox().send(Message::Placed, 0, told.clone());
        }
        *self.placed_told.borrow_mut() = Some((placed, told));
    }

    /// The page, open already, was opened again with `args` (`viewArgs`). It hears each one, the same args twice too.
    pub fn hear_view_args(&self, args: &serde_json::Value) {
        if let Some(runtime) = &self.runtime {
            runtime.inbox().send(Message::ViewArgs, 0, args.to_string());
        }
    }

    /// The tabs of `set_tabs` whose `OpenedTab` node the page draws now: each is on screen in this page, so it is the page's to
    /// draw and nothing else's.
    pub fn docked_tabs(&self) -> Vec<usize> {
        let Some(tree) = &self.tree else { return Vec::new() };
        fn walk(nodes: &[Node], into: &mut Vec<String>) {
            for node in nodes {
                if let Node::OpenedTab(tab) = node {
                    into.push(tab.tab.clone());
                }
                for part in node.parts() {
                    walk(part, into);
                }
            }
        }
        let mut named = Vec::new();
        walk(&tree.children, &mut named);
        self.tabs.iter().copied().filter(|tab| named.iter().any(|name| *name == tab.to_string())).collect()
    }

    /// Whether the page draws a dialog or sheet of its own over what is in it.
    pub(super) fn covered(&self) -> bool {
        self.tree.as_ref().is_some_and(|tree| dialog_in(&tree.children).is_some() || sheet_in(&tree.children))
    }

    /// Whether the page shows a floating pane, over part of what is in it.
    pub(super) fn floating(&self) -> bool {
        self.tree.as_ref().is_some_and(|tree| float_in(&tree.children))
    }

    /// Whether that, or a floating card, is over terminals of the page, so it draws after the window's layer of them (`over_terminals`): what
    /// the window draws over the page has to draw later still.
    pub fn covers_terminals(&self) -> bool {
        self.layered() && (self.covered() || self.floating())
    }

    /// Whether the window draws terminals or tabs of the page in a layer over it.
    fn layered(&self) -> bool {
        !self.terminals.is_empty() || !self.tabs.is_empty()
    }

    /// The page's dialog, sheet or floating card `element`: in a page with terminals, which the window draws in a layer over the page, it
    /// draws after that layer.
    pub(super) fn over_terminals(&self, element: AnyElement) -> AnyElement {
        match !self.layered() {
            true => element,
            false => gpui::deferred(element).into_any_element(),
        }
    }

    /// Draws the page's terminals over it with `draw`, as the workspace does, for the screenshots of a page alone.
    #[cfg(feature = "test-support")]
    pub fn draw_terminals_for_shots(
        &mut self,
        draw: impl Fn(&mut gpui::App) -> Vec<(SharedString, AnyElement)> + 'static,
    ) {
        self.shot_terminals = Some(Rc::new(draw));
    }

    /// Draws `page` at the place of the page's `OpenedTab` `tab`, as the workspace does, for the screenshots of a page alone.
    /// Call `draw_layers_for_shots` too: it starts the window's draws.
    #[cfg(feature = "test-support")]
    pub fn draw_tab_for_shots(&mut self, tab: usize, page: gpui::Entity<PageView>) {
        self.shot_tab = Some((tab, page));
    }

    /// Puts the page on screen as the workspace does and draws the layers of what moves in it over it, for the screenshots
    /// of a page alone: a hover card's cue shows only then.
    #[cfg(feature = "test-support")]
    pub fn draw_layers_for_shots(&mut self, cx: &mut Context<Self>) {
        use ui::live::Kind;
        // A view of its own for each, as the workspace's are, so a step of one draws it and not the page.
        self.shot_layers = [Kind::ViewSpinners, Kind::Pulses, Kind::Counts, Kind::Hovers, Kind::Progress]
            .map(|kind| cx.new(|_| ui::live::Layer::new(kind)))
            .to_vec();
    }

    /// Where a `Terminal` shows: the workspace draws the terminal over this place, in the `TERMINALS` layer, so what it
    /// prints never draws the page again. One the tab wasn't handed draws a line saying so.
    pub(super) fn terminal(&self, terminal: &tree::Terminal) -> AnyElement {
        let Some(pane) = embeddable(&self.terminals, &terminal.pane) else {
            return div()
                .text_size(px(12.0))
                .text_color(rgb(theme::palette().muted_foreground))
                .child("Only a terminal this tab's agent opened shows here.")
                .into_any_element();
        };
        let place = match terminal.fill {
            true => div().w_full().flex_1().min_h_0(),
            false => div().w_full().flex_none().h(px(terminal.height)),
        };
        // A slot draws where it was placed last, so a closing pane's copy would take the terminal from where it shows now.
        if self.holding.get() && self.shows_terminal(&terminal.pane) {
            return place.into_any_element();
        }
        place.child(ui::slot(TERMINALS, terminal_slot(pane), None)).into_any_element()
    }

    /// Whether the page's tree has a `Terminal` for `pane`.
    fn shows_terminal(&self, pane: &str) -> bool {
        fn find(nodes: &[Node], pane: &str) -> bool {
            nodes.iter().any(|node| {
                matches!(node, Node::Terminal(terminal) if terminal.pane == pane)
                    || node.parts().into_iter().any(|part| find(part, pane))
            })
        }
        self.tree.as_ref().is_some_and(|tree| find(&tree.children, pane))
    }

    /// `nodes`, drawn as what a closing split pane held when `held`.
    pub(super) fn held_nodes(&self, nodes: &[Node], held: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let was = self.holding.replace(held || self.holding.get());
        let drawn = self.nodes(nodes, cx);
        self.holding.set(was);
        drawn
    }

    /// Where an `OpenedTab` shows: the workspace draws the tab's own page over this place, in the `TABS` layer, so what it
    /// does (a load, a spinner, typing) never draws this page again. One the page didn't open draws a line saying so.
    pub(super) fn opened_tab(&self, node: &tree::OpenedTab) -> AnyElement {
        let Some(tab) = node.tab.parse().ok().filter(|tab| self.tabs.contains(tab)) else {
            return div()
                .relative()
                .children(ui::spot(|| format!("opened-tab-line:{}", node.tab)))
                .text_size(px(12.0))
                .text_color(rgb(theme::palette().muted_foreground))
                .child("Only a tab this page opened shows here.")
                .into_any_element();
        };
        let place = match node.fill {
            true => div().w_full().flex_1().min_h_0(),
            false => div().w_full().flex_none().h(px(node.height)),
        };
        place.child(ui::slot(TABS, tab_slot(tab), None)).into_any_element()
    }

    /// Where a `WebView` shows: the system's web engine draws the page over this place (`crate::web`), so nothing the web
    /// page does draws this page again. A plugin whose manifest doesn't ask for `webView` gets a line saying so.
    pub(super) fn web_view(&self, web: &tree::WebView, cx: &mut Context<Self>) -> AnyElement {
        if web.hidden && self.web_profile.is_some() && !web.name.is_empty() {
            // Out of the flow, so it takes no room, not even a gap, and leaves no place for the window's draw.
            return div().absolute().size_0().into_any_element();
        }
        if self.web_profile.is_none() || web.name.is_empty() {
            return div()
                .text_size(px(12.0))
                .text_color(rgb(theme::palette().muted_foreground))
                .child("Web pages show here only for a plugin that asks to show them, with a name for each.")
                .into_any_element();
        }
        if cfg!(windows) {
            return div()
                .text_size(px(12.0))
                .text_color(rgb(theme::palette().muted_foreground))
                .child(crate::web::NOT_ON_WINDOWS)
                .into_any_element();
        }
        let place = match web.fill {
            true => div().w_full().flex_1().min_h_0(),
            false => div().w_full().flex_none().h(px(web.height)),
        };
        place.child(crate::web::slot(cx.entity_id(), web.name.clone().into())).into_any_element()
    }

    /// The page sent a new tree: its web views are the `WebView`s in it, and each hears what its node's `onState` is.
    pub(super) fn sync_web(&mut self, nodes: &[Node], cx: &mut Context<Self>) {
        let Some(profile) = self.web_profile.clone() else { return };
        // A Chromium page's window sends these keys to Wings when they are pressed in it (`chromium::keys`).
        crate::web::claim(cx.entity_id(), claiming_in(nodes).map(|page| page.claims.iter().map(|claim| (claim.key.clone(), claim.keeps_page)).collect()).unwrap_or_default());
        fn webs<'a>(nodes: &'a [Node], into: &mut Vec<&'a tree::WebView>) {
            for node in nodes {
                if let Node::WebView(web) = node {
                    into.push(web);
                }
                for part in node.parts() {
                    webs(part, into);
                }
            }
        }
        let mut found = Vec::new();
        webs(nodes, &mut found);
        found.retain(|web| !web.name.is_empty());
        if found.is_empty() && self.web_told.is_none() {
            return;
        }
        self.web_handlers = found
            .iter()
            .map(|web| {
                let handlers = WebHandlers {
                    state: web.on_state.clone(),
                    result: web.on_result.clone(),
                    popup: web.on_popup.clone(),
                    close: web.on_close.clone(),
                    download: web.on_download.clone(),
                };
                (SharedString::from(web.name.clone()), handlers)
            })
            .collect();
        let told = self.web_told.get_or_insert_with(|| {
            let (told, hear) = async_channel::unbounded::<(SharedString, crate::web::Heard)>();
            self._web_events = Some(cx.spawn(async move |view, cx| {
                while let Ok((name, heard)) = hear.recv().await {
                    let sent = view.update(cx, |view, _| {
                        if let Some((handler, payload)) = view.web_handler(&name, heard) {
                            view.send(&handler, Some(&payload));
                        }
                    });
                    if sent.is_err() {
                        break;
                    }
                }
            }));
            told
        });
        let specs: Vec<crate::web::Spec> = found
            .iter()
            .map(|web| crate::web::Spec {
                name: web.name.clone().into(),
                url: web.url.clone(),
                keep_data: web.keep_data,
                partition: web.partition.clone(),
                commands: web.commands.clone(),
                hidden: web.hidden,
                live: web.live,
                popup: web.popup,
                popups: web.on_popup.is_some(),
                downloads: web.on_download.is_some(),
            })
            .collect();
        let runtime = self.runtime.as_ref();
        crate::web::update(cx.entity_id(), &profile, &specs, told, self.web_scripts, &mut || runtime.is_some_and(|runtime| runtime.take_gesture()));
    }

    /// The handler of the web view `name` that hears `heard`, and what it hears. A download whose view is gone (its tab
    /// closed while it went on) is heard by another view of the page that hears downloads.
    fn web_handler(&self, name: &SharedString, heard: crate::web::Heard) -> Option<(String, serde_json::Value)> {
        use crate::web::Heard;
        let handlers = self.web_handlers.get(name);
        let (handler, payload) = match heard {
            Heard::State(state) => (handlers?.state.clone(), serde_json::to_value(&state).unwrap_or_default()),
            Heard::Result { token, result: Ok(value) } => (handlers?.result.clone(), serde_json::json!({ "token": token, "value": value })),
            Heard::Result { token, result: Err(error) } => (handlers?.result.clone(), serde_json::json!({ "token": token, "error": error })),
            Heard::Popup { popup, url, background } => (handlers?.popup.clone(), serde_json::json!({ "url": url, "background": background, "popup": popup })),
            Heard::Blocked { url } => (handlers?.popup.clone(), serde_json::json!({ "url": url, "blocked": true })),
            Heard::Closed => (handlers?.close.clone(), serde_json::Value::Null),
            Heard::Download(report) => {
                let mut payload = serde_json::to_value(&report).unwrap_or_default();
                match handlers.and_then(|handlers| handlers.download.clone()) {
                    Some(own) => (Some(own), payload),
                    // The view hearing it isn't the one that started it: the page keeps it only if it heard of it before.
                    None => {
                        payload["rerouted"] = serde_json::Value::Bool(true);
                        (self.web_handlers.values().find_map(|handlers| handlers.download.clone()), payload)
                    }
                }
            }
        };
        Some((handler?, payload))
    }

    /// Tells the page the agents of other tabs (`agents`) or of terminals (`panes`) as Wings lists them, for the screenshots.
    #[cfg(feature = "test-support")]
    pub fn tell_host(&self, message: Message, json: String) {
        if let Some(runtime) = &self.runtime {
            runtime.inbox().send(message, 0, json);
        }
    }

    /// Tells the page what its web view `name` says of itself, as WebKit would, for the screenshots, which have no web
    /// engine. False when the page has no such web view.
    #[cfg(feature = "test-support")]
    pub fn tell_web_state(&self, name: &str, state: &serde_json::Value) -> bool {
        self.tell_web(name, "state", state)
    }

    /// Tells the page an event of its web view `name` (`state`, `result`, `popup`, `close` or `download`), as an engine would, for
    /// the screenshots. False when the page has no such web view or it doesn't hear that.
    #[cfg(feature = "test-support")]
    pub fn tell_web(&self, name: &str, event: &str, payload: &serde_json::Value) -> bool {
        let handlers = self.web_handlers.get(name);
        let handler = handlers.and_then(|handlers| match event {
            "state" => handlers.state.clone(),
            "result" => handlers.result.clone(),
            "popup" => handlers.popup.clone(),
            "close" => handlers.close.clone(),
            "download" => handlers.download.clone(),
            _ => None,
        });
        handler.is_some_and(|handler| {
            self.send(&handler, Some(payload));
            true
        })
    }

    /// The links in the text of `id`, found once for each text and set of links rather than each time the page draws.
    pub(super) fn found_links(&self, id: u64, text: &str, rules: &[wings_plugins::links::Rule], generation: u64) -> Rc<Vec<wings_plugins::links::Found>> {
        let mut cache = self.found_links.borrow_mut();
        // A long chat's texts come and go: a bound on what is kept, past which it starts over.
        if cache.generation != generation || cache.by_text.len() > 4096 {
            cache.generation = generation;
            cache.by_text.clear();
        }
        if let Some((seen, found)) = cache.by_text.get(&id)
            && seen.as_str() == text
        {
            return found.clone();
        }
        let found = Rc::new(wings_plugins::links::find(text, rules));
        cache.by_text.insert(id, (text.to_owned(), found.clone()));
        found
    }

    pub(super) fn send(&self, handler: &str, payload: Option<&serde_json::Value>) {
        if let Some(runtime) = &self.runtime {
            runtime.dispatch(handler, payload);
        }
    }

    /// `send` for a click, a key press or a pick, which lets the page copy right after.
    pub(super) fn act(&self, handler: &str, payload: Option<&serde_json::Value>) {
        self.gesture_at.set(Some(Instant::now()));
        if let Some(runtime) = &self.runtime {
            runtime.dispatch_gesture(handler, payload);
        }
    }

    /// Clicks the button whose `shortcut` is `keystroke`, and says whether one had it. While a dialog is open only its
    /// buttons count, as only they can be clicked.
    pub fn press_shortcut(&self, keystroke: &gpui::Keystroke) -> bool {
        let mods = keystroke.modifiers;
        let Some(tree) = self.tree.as_ref().filter(|_| mods.platform || mods.control) else {
            return false;
        };
        let nodes = dialog_in(&tree.children).map_or(&tree.children[..], |dialog| &dialog.children[..]);
        match shortcut_in(nodes, keystroke) {
            Some(handler) => {
                self.act(&handler, None);
                true
            }
            None => false,
        }
    }

    /// Gives the page the key it takes for itself (`Page::claims`), if `keystroke` is one: its `onShortcut` hears
    /// `{ "key": "<as it wrote it>" }`, and the key goes no further. Says whether it was one. While a dialog shows, no key is
    /// the page's but the dialog's.
    pub fn claim_shortcut(&self, keystroke: &gpui::Keystroke) -> bool {
        let Some(tree) = self.tree.as_ref().filter(|_| keystroke.modifiers.platform || keystroke.modifiers.control) else {
            return false;
        };
        if dialog_in(&tree.children).is_some() {
            return false;
        }
        let Some((page, claim)) = claiming_in(&tree.children).and_then(|page| Some((page, claim_of(page, keystroke)?))) else {
            return false;
        };
        let Some(handler) = page.on_shortcut.as_deref() else { return false };
        self.act(handler, Some(&serde_json::json!({ "key": claim.name })));
        true
    }

    /// Sends the page's `onTextScale` the `step` (`bigger`, `smaller` or `reset`), and says whether it has one.
    pub fn scale_text(&self, step: &str) -> bool {
        let Some(handler) = self.tree.as_ref().and_then(|tree| text_scale_in(&tree.children)) else {
            return false;
        };
        self.act(&handler, Some(&serde_json::json!({ "step": step })));
        true
    }

    /// Whether a click or a key of yours has reached the page.
    #[cfg(test)]
    pub(in super::super) fn acted(&self) -> bool {
        self.gesture_at.get().is_some()
    }

    /// The tab that shows this page: while it has the keyboard, as it does once you open the tab, the page may move it
    /// into a field of its own.
    pub fn set_host_focus(&mut self, focus: gpui::FocusHandle) {
        self.host_focus = Some(focus);
    }

    /// Whether the page may move the keyboard into itself, as a dialog, a sheet or a field with `autoFocus` does: when
    /// the keyboard is in the page or on its tab already, nothing has it, or you just clicked or typed in the page. A
    /// page never takes it from a terminal or another page you are typing in.
    pub(in super::super) fn may_take_keyboard(&self, window: &gpui::Window, cx: &gpui::App) -> bool {
        let focused = window.focused(cx);
        // Right after you used the page, while the keyboard is where it was as you pressed in it: a click in a terminal
        // since then takes it back.
        let recent = self.gesture_at.get().is_some_and(|at| at.elapsed() < GESTURE_TAKES_KEYBOARD);
        if recent && self.pressed_with.borrow().as_ref().is_some_and(|before| *before == focused) {
            return true;
        }
        let Some(focused) = focused else {
            return true;
        };
        self.holds(&focused, cx)
    }

    /// Whether the keyboard is in the page or on its tab: what holds it is one of the page's own parts.
    pub fn has_keyboard(&self, window: &gpui::Window, cx: &gpui::App) -> bool {
        window.focused(cx).is_some_and(|focused| self.holds(&focused, cx))
    }

    /// What can hold the keyboard in the page: its fields, menus, chips, action rows, zooming pictures, dialog and sheets, or
    /// its tab.
    /// Compared by handle, as a window that hasn't drawn yet can't say what holds what.
    fn holds(&self, focused: &gpui::FocusHandle, cx: &gpui::App) -> bool {
        let focused = focused.clone();
        self.host_focus.as_ref() == Some(&focused)
            || focused == self.dialog_focus
            || focused == self.popup_focus
            || focused == self.menu_focus
            || self.holds_search_menu(&focused, cx)
            || self.holds_rail_search(&focused, cx)
            || self.inputs.borrow().values().any(|state| state.field.read(cx).focus_handle(cx) == focused)
            || self.former_inputs.borrow().iter().any(|field| *field == focused)
            || self.sheet_focus.borrow().values().any(|handle| *handle == focused)
            || self.chip_focus.borrow().values().any(|handle| *handle == focused)
            || self.actions_focus.borrow().values().any(|handle| *handle == focused)
            || self.zooms.borrow().values().any(|zoomed| *zoomed.focus_handle() == focused)
    }

    pub(super) fn toggle_disclosure(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.open.remove(&id) {
            self.open.insert(id);
        }
        cx.notify();
    }

    pub(super) fn toggle_menu(&mut self, id: u64, cx: &mut Context<Self>) {
        let was_open = std::mem::take(&mut self.pressed_open) || self.menu == Some(id);
        self.menu = (!was_open).then_some(id);
        // A row of the menu that opened its levels starts shut.
        self.menu_folds.retain(|(menu, _)| *menu != id);
        cx.notify();
    }

    pub(super) fn toggle_menu_fold(&mut self, id: u64, row: usize, cx: &mut Context<Self>) {
        if !self.menu_folds.remove(&(id, row)) {
            self.menu_folds.insert((id, row));
        }
        cx.notify();
    }

    /// The person picked an open `Menu`'s item, whose click is `handler`, by a click or Enter: the menu closes, the
    /// keyboard goes back to its button, and the page hears the click.
    pub(super) fn pick_menu_item(&mut self, handler: &str, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.menu_recovery.restore(&self.menu_focus, window, cx);
        self.act(handler, None);
        cx.notify();
    }

    /// The person picked `value`: the page hears it as the select's `onChange` does, with `{"value": ...}`.
    pub(super) fn pick(&mut self, on_change: Option<&str>, value: &str, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(handler) = on_change {
            self.act(handler, Some(&serde_json::json!({ "value": value })));
        }
        cx.notify();
    }

    /// The person picked a combobox's option, whose chip's click is `handler`: the page hears that click, and the list
    /// goes away until the field changes again.
    pub(super) fn pick_suggestion(&mut self, handler: &str, cx: &mut Context<Self>) {
        self.suggestions_closed = true;
        self.highlight = None;
        self.act(handler, None);
        cx.notify();
    }

    /// Presses the `nth` button labelled `label`, by its text or an icon button's name, as a click would. False when
    /// the page has no such button.
    #[cfg(feature = "test-support")]
    pub fn press(&self, label: &str, nth: usize) -> bool {
        fn find<'a>(nodes: &'a [Node], label: &str, found: &mut Vec<&'a str>) {
            for node in nodes {
                if let Node::Button(button) = node
                    && (plain_text(&button.children).trim() == label
                        || button.label.as_deref() == Some(label))
                    && let Some(handler) = &button.on_click
                {
                    found.push(handler);
                }
                if let Node::Toast(toast) = node
                    && label == "Dismiss"
                    && let Some(handler) = &toast.on_dismiss
                {
                    found.push(handler);
                }
                for part in node.parts() {
                    find(part, label, found);
                }
            }
        }
        let mut found = Vec::new();
        if let Some(tree) = &self.tree {
            find(&tree.children, label, &mut found);
        }
        found.get(nth).is_some_and(|handler| {
            self.act(handler, None);
            true
        })
    }

    /// Clicks the first `Image` whose label starts with `label`. False when the page has none that takes a click.
    #[cfg(feature = "test-support")]
    pub fn press_image(&self, label: &str) -> bool {
        fn find<'a>(nodes: &'a [Node], label: &str) -> Option<&'a str> {
            nodes.iter().find_map(|node| match node {
                Node::Image(picture) if picture.label.as_deref().is_some_and(|name| name.starts_with(label)) => picture.on_click.as_deref(),
                node => node.parts().into_iter().find_map(|part| find(part, label)),
            })
        }
        let handler = self.tree.as_ref().and_then(|tree| find(&tree.children, label));
        handler.is_some_and(|handler| {
            self.act(handler, None);
            true
        })
    }

    /// Opens or closes the first disclosure whose summary starts with `summary`, as a click on its line would. False when
    /// the page has none.
    /// Presses the More of the first expandable text that is cut short, as a click on it would. False when none is.
    #[cfg(feature = "test-support")]
    pub fn press_more(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.text_cut.iter().filter(|(_, cut)| **cut).map(|(id, _)| *id).min() else { return false };
        self.text_open.insert(id);
        cx.notify();
        true
    }

    #[cfg(feature = "test-support")]
    pub fn press_disclosure(&mut self, summary: &str, cx: &mut Context<Self>) -> bool {
        fn find<'a>(nodes: &'a [Node], summary: &str) -> Option<&'a tree::Disclosure> {
            nodes.iter().find_map(|node| match node {
                Node::Disclosure(disclosure) if plain_text(&disclosure.summary).trim().starts_with(summary) => Some(disclosure),
                node => node.parts().into_iter().find_map(|part| find(part, summary)),
            })
        }
        let Some(disclosure) = self.tree.as_ref().and_then(|tree| find(&tree.children, summary)).cloned() else {
            return false;
        };
        let open = disclosure.open.unwrap_or_else(|| self.open.contains(&disclosure.id));
        match &disclosure.on_open_change {
            Some(handler) => self.act(handler, Some(&serde_json::json!({ "open": !open }))),
            None => self.toggle_disclosure(disclosure.id, cx),
        }
        true
    }

    /// Presses "Show source" under the first diagram. False when the page has none.
    #[cfg(feature = "test-support")]
    pub fn press_diagram_source(&mut self, cx: &mut Context<Self>) -> bool {
        fn find(nodes: &[Node]) -> Option<u64> {
            nodes.iter().find_map(|node| match node {
                Node::Diagram(diagram) => Some(diagram.id),
                node => node.parts().into_iter().find_map(find),
            })
        }
        let Some(id) = self.tree.as_ref().and_then(|tree| find(&tree.children)) else {
            return false;
        };
        self.toggle_disclosure(id, cx);
        true
    }

    /// Opens the `nth` menu whose button is labelled `label`, by its text or its name, as a click on it would. False
    /// when the page has no such menu.
    #[cfg(feature = "test-support")]
    pub fn open_menu(&mut self, label: &str, nth: usize, cx: &mut Context<Self>) -> bool {
        fn find(nodes: &[Node], label: &str, found: &mut Vec<u64>) {
            for node in nodes {
                if let Node::Menu(menu) = node
                    && let Some(Node::Button(button)) = menu.trigger.first()
                    && (plain_text(&button.children).trim() == label
                        || button.label.as_deref() == Some(label))
                {
                    found.push(menu.id);
                }
                for part in node.parts() {
                    find(part, label, found);
                }
            }
        }
        let mut found = Vec::new();
        if let Some(tree) = &self.tree {
            find(&tree.children, label, &mut found);
        }
        let Some(id) = found.get(nth).copied() else {
            return false;
        };
        self.menu = Some(id);
        cx.notify();
        true
    }

    /// Presses the `nth` row that opens (`aria-expanded`) and shows `text`, as a click would. False when the page has none.
    #[cfg(feature = "test-support")]
    pub fn press_row(&self, text: &str, nth: usize) -> bool {
        fn find<'a>(nodes: &'a [Node], text: &str, found: &mut Vec<&'a str>) {
            for node in nodes {
                if let Node::ListButton(row) = node
                    && row.expanded.is_some()
                    && plain_text(&row.button.children).contains(text)
                    && let Some(handler) = &row.button.on_click
                {
                    found.push(handler);
                }
                for part in node.parts() {
                    find(part, text, found);
                }
            }
        }
        let mut found = Vec::new();
        if let Some(tree) = &self.tree {
            find(&tree.children, text, &mut found);
        }
        found.get(nth).is_some_and(|handler| {
            self.act(handler, None);
            true
        })
    }

    /// Picks prompt `index` on the first prompt rail, as a click on its row would. False when the page has none.
    #[cfg(feature = "test-support")]
    pub fn press_rail(&self, index: usize) -> bool {
        fn find(nodes: &[Node]) -> Option<&str> {
            nodes.iter().find_map(|node| match node {
                Node::PromptRail(rail) => rail.on_select.as_deref(),
                other => other.parts().into_iter().find_map(find),
            })
        }
        let handler = self.tree.as_ref().and_then(|tree| find(&tree.children));
        handler.is_some_and(|handler| {
            self.act(handler, Some(&serde_json::json!({ "index": index })));
            true
        })
    }

    /// Presses the first `ListButton` that shows `text`, as a click would. False when the page has none.
    #[cfg(feature = "test-support")]
    pub fn press_list_button(&self, text: &str) -> bool {
        fn find<'a>(nodes: &'a [Node], text: &str) -> Option<&'a str> {
            nodes.iter().find_map(|node| match node {
                Node::ListButton(row) if plain_text(&row.button.children).contains(text) => {
                    row.button.on_click.as_deref()
                }
                other => other.parts().into_iter().find_map(|part| find(part, text)),
            })
        }
        let handler = self
            .tree
            .as_ref()
            .and_then(|tree| find(&tree.children, text));
        handler.is_some_and(|handler| {
            self.act(handler, None);
            true
        })
    }

    /// Picks the chip of `Chips` that shows `label`, as a click would. False when the page has no such chip.
    #[cfg(feature = "test-support")]
    pub fn press_chip(&self, label: &str) -> bool {
        fn find(nodes: &[Node], label: &str) -> Option<(String, String)> {
            nodes.iter().find_map(|node| match node {
                Node::Chips(chips) => chips
                    .options
                    .iter()
                    .find(|option| option.label.starts_with(label))
                    .zip(chips.on_change.clone())
                    .map(|(option, handler)| (handler, option.value.clone())),
                other => other.parts().into_iter().find_map(|part| find(part, label)),
            })
        }
        let found = self
            .tree
            .as_ref()
            .and_then(|tree| find(&tree.children, label));
        found.is_some_and(|(handler, value)| {
            self.act(&handler, Some(&serde_json::json!({ "value": value })));
            true
        })
    }

    /// Turns on the `Chip` or the `Checkbox` that shows `label`, or the switch named `label`, as a click on it would, unless it's on already, or presses
    /// the icon `Button` named `label`. False when the page has no such chip, tick or button.
    #[cfg(feature = "test-support")]
    pub fn turn_on_chip(&self, label: &str) -> bool {
        /// Whether it is on, and what a click sends: nothing for a chip, the new state for a tick.
        fn find(nodes: &[Node], label: &str) -> Option<(bool, Option<String>, Option<serde_json::Value>)> {
            nodes.iter().find_map(|node| match node {
                Node::Button(button)
                    if button.chip && plain_text(&button.children).starts_with(label) =>
                {
                    Some((button.pressed, button.on_click.clone(), None))
                }
                Node::Checkbox(tick) if plain_text(&tick.children).starts_with(label) || (tick.switch && tick.label == label) => {
                    Some((tick.checked, tick.on_change.clone(), Some(serde_json::json!({ "checked": true }))))
                }
                // An icon button, by the name it is read out by, like a header's New issue.
                Node::Button(button) if !button.chip && button.label.as_deref() == Some(label) => {
                    Some((false, button.on_click.clone(), None))
                }
                other => other.parts().into_iter().find_map(|part| find(part, label)),
            })
        }
        let found = self
            .tree
            .as_ref()
            .and_then(|tree| find(&tree.children, label));
        found.is_some_and(|(on, handler, payload)| {
            if let (false, Some(handler)) = (on, handler) {
                self.act(&handler, payload.as_ref());
            }
            true
        })
    }

    /// The id of the select named `label`, or showing it, while the page has one.
    #[cfg(feature = "test-support")]
    pub fn select_named(&self, label: &str) -> Option<u64> {
        fn find(nodes: &[Node], label: &str) -> Option<u64> {
            nodes.iter().find_map(|node| match node {
                Node::Select(select) if select.label == label || select.shown() == label => {
                    Some(select.id)
                }
                other => other.parts().into_iter().find_map(|part| find(part, label)),
            })
        }
        self.tree.as_ref().and_then(|tree| find(&tree.children, label))
    }

    /// Opens the menu of the select named `label`, or showing it, as a click on it would. False when the page has no
    /// such select.
    #[cfg(feature = "test-support")]
    pub fn open_select(&mut self, label: &str, cx: &mut Context<Self>) -> bool {
        let found = self.select_named(label);
        if let Some(id) = found {
            self.menu = Some(id);
            cx.notify();
        }
        found.is_some()
    }

    /// Tab and Shift-Tab go to the page's next and previous control, as in a browser, and round to its first and last
    /// instead of leaving it: a popover's page shares the window with the panes behind it.
    pub(super) fn tab(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        if event.keystroke.key != "tab" || mods.number_of_modifiers() != u8::from(mods.shift) {
            return;
        }
        let page = cx.entity_id().to_string();
        let dialog = self.dialog_shown.is_some().then(|| self.dialog_focus.clone());
        let inside = |window: &Window, cx: &gpui::App| match &dialog {
            // A dialog keeps the keyboard in it, as a modal does.
            Some(dialog) => dialog.contains_focused(window, cx),
            None => window
                .context_stack()
                .iter()
                .any(|context| context.get(PAGE_CONTEXT).is_some_and(|id| **id == page)),
        };
        crate::ui::behaviors::cycle_until(inside, mods.shift, window, cx);
        window.prevent_default();
        cx.stop_propagation();
    }
}

/// What a `WebView`'s node hears, by its handlers.
#[derive(Default)]
pub(super) struct WebHandlers {
    state: Option<String>,
    result: Option<String>,
    popup: Option<String>,
    close: Option<String>,
    download: Option<String>,
}
