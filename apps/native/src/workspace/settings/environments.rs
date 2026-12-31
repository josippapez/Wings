//! Settings, Environments: your other computers, adding one, and letting others use this one. What the buttons do is in
//! `workspace/computers.rs`.

use gpui::{AnyElement, ClipboardItem, Context, Div, FontWeight, SharedString, div, prelude::*, px, rgb};
use wings_computers::{Computer, Family, pair::Nearby};

use crate::{
    theme::{self, rgba},
    ui::{self, Variant},
    workspace::{
        Workspace,
        computers::{Adding, Asked, ByHandAdding, number},
    },
};

fn muted(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.0)).line_height(px(16.5)).text_color(rgb(theme::muted_foreground())).child(text.into())
}

/// A block in a card, padded as its rows are.
fn block() -> Div {
    div().flex().flex_col().gap(px(12.0)).px(px(16.0)).py(px(12.0))
}

fn failure(why: &SharedString) -> Div {
    div().text_size(px(12.0)).line_height(px(16.5)).text_color(rgb(theme::danger())).child(why.clone())
}

impl Workspace {
    /// Settings closes or shows another section: what was typed is kept, and nothing looks for computers any more.
    pub(super) fn leave_environments(&mut self, cx: &mut Context<Self>) {
        self.apply_computer_fields(cx);
        self.stop_adding_computer(cx);
    }

    pub(super) fn environments_cards(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let state = &self.computers;
        let Some(store) = &state.store else {
            let why = state.error.clone().unwrap_or("Wings has no data folder to keep them in.".into());
            return vec![vec![block().child(failure(&why)).into_any_element()]];
        };
        let mut cards: Vec<Vec<AnyElement>> = store.computers.iter().map(|computer| self.computer_card(computer, cx)).collect();
        match &state.adding {
            Some(adding) => cards.push(match &adding.by_hand {
                Some(by_hand) => self.by_hand_card(adding, by_hand, cx),
                None => self.nearby_card(adding, cx),
            }),
            None => {
                let (label, hint) = match store.computers.is_empty() {
                    true => ("No other computers yet", "Add one, and Claude can run commands on it from any chat."),
                    false => ("Another computer", "Claude can run commands on each one you add."),
                };
                let add = ui::button("add-computer", "Add a computer", Variant::Secondary, false, "Add computer")
                    .children(ui::spot(|| "add-computer".into()))
                    .on_click(cx.listener(|this, _, _, cx| this.add_computer(cx)));
                cards.push(vec![ui::setting_row(label, hint, None, add)]);
            }
        }
        if self.can_let_in() {
            cards.push(self.this_computer_card(cx));
        }
        if let Some(why) = &state.error {
            cards.insert(0, vec![block().child(failure(why)).into_any_element()]);
        }
        cards
    }

    /// A computer you added: whether it answers, its name, where commands start and Remove.
    fn computer_card(&self, computer: &Computer, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let state = &self.computers;
        let id = computer.id.clone();
        let removing = state.removing.contains(&id);
        let check = state.checks.get(&id);
        let (said, tone) = match check {
            None => ("Checking…", theme::muted_foreground()),
            Some(Ok(())) => ("Connected", theme::done()),
            Some(Err(_)) => ("Not connected", theme::working()),
        };
        let status = div().flex_none().flex().items_center().gap(px(8.0)).child(ui::badge(Variant::Secondary, Some(tone), true, said)).children(
            matches!(check, Some(Err(_))).then(|| {
                let id = id.clone();
                ui::button(SharedString::from(format!("check-{id}")), format!("Check {} again", computer.name), Variant::Ghost, false, "Check again")
                    .on_click(cx.listener(move |this, _, _, cx| this.check_computer(&id, cx)))
            }),
        );
        let rights = match computer.family {
            Family::Windows => "Claude Code asks you first, as the chat's mode says. They run with your administrator rights there.",
            Family::Mac | Family::Linux => "Claude Code asks you first, as the chat's mode says. They run as you there.",
        };
        let mut rows = vec![
            ui::setting_row(
                computer.name.clone(),
                format!("{}, signed in as {}", computer.os, computer.user),
                check.and_then(|check| check.as_ref().err()).map(|why| why.clone().into()),
                status,
            ),
            ui::setting_row(
                "Commands from Claude",
                rights,
                None,
                div().flex_none().font_family(crate::fonts::MONO).text_size(px(12.0)).text_color(rgb(theme::muted_foreground())).child(format!("wings run {}", computer.handle())),
            ),
        ];
        if let Some(fields) = state.fields.get(&id) {
            let field = |field| ui::input(field).w(px(176.0)).flex_none();
            rows.push(ui::setting_row("Name", "What you and Claude call it.", None, field(fields.name.clone())));
            rows.push(ui::setting_row("Start in", "The folder commands begin in. Empty is your home folder there.", None, field(fields.start_in.clone())));
        }
        let label = if removing { "Removing…" } else { "Remove" };
        rows.push(ui::setting_row(
            "Remove this computer",
            "Wings can't use it any more, and its key is taken off that computer.",
            None,
            ui::button(SharedString::from(format!("remove-{id}")), format!("Remove {}", computer.name), Variant::Destructive, removing, label)
                .children(ui::spot(|| format!("remove-computer:{}", computer.name)))
                .when(!removing, |button| button.on_click(cx.listener(move |this, _, _, cx| this.remove_computer(&id, cx)))),
        ));
        rows
    }

    /// The computers on your network that show themselves, and the way to add another.
    fn nearby_card(&self, adding: &Adding, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cancel = ui::button("stop-adding", "Stop adding a computer", Variant::Ghost, false, "Cancel")
            .on_click(cx.listener(|this, _, _, cx| this.stop_adding_computer(cx)));
        let hint = "On your other PC, open Wings, Settings, Environments, and turn on \"Show this PC to my other computers\". A Mac is added without Wings for now.";
        let mut rows = vec![ui::setting_row("On your network", hint, adding.error.clone(), cancel)];
        // The one asked keeps its place, also once it has answered and hidden itself.
        let mut list: Vec<&Nearby> = adding.list.iter().filter(|there| adding.asked.as_ref().is_none_or(|asked| asked.there.id != there.id)).collect();
        list.extend(adding.asked.as_ref().map(|asked| &asked.there));
        list.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        for there in list {
            rows.push(match &adding.asked {
                Some(asked) if asked.there.id == there.id => self.asked_block(asked, cx),
                asked => self.nearby_row(there, asked.is_some(), cx),
            });
        }
        if rows.len() == 1 && adding.error.is_none() {
            rows.push(block().child(muted("Looking for computers…")).into_any_element());
        }
        rows.push(ui::setting_row(
            "Not in the list?",
            "Add a computer without Wings, or on another network. You paste one command there.",
            None,
            ui::button("add-by-hand", "Add a computer without Wings", Variant::Secondary, false, "Add without Wings")
                .children(ui::spot(|| "add-by-hand".into()))
                .on_click(cx.listener(|this, _, _, cx| this.add_computer_by_hand(cx))),
        ));
        rows
    }

    fn nearby_row(&self, there: &Nearby, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let asked = there.clone();
        ui::setting_row(
            there.name.clone(),
            there.os.clone(),
            None,
            ui::button(SharedString::from(format!("connect-{}", there.id)), format!("Connect to {}", there.name), Variant::Default, busy, "Connect")
                .children(ui::spot(|| format!("connect:{}", there.name)))
                .when(!busy, |button| button.on_click(cx.listener(move |this, _, _, cx| this.ask_computer(asked.clone(), cx)))),
        )
    }

    /// The computer asked, with the number it shows too, until you say that it did.
    fn asked_block(&self, asked: &Asked, cx: &mut Context<Self>) -> AnyElement {
        let name = &asked.there.name;
        let hint = match (&asked.number, asked.allowed) {
            _ if asked.opened.is_some() => format!("{name} is ready. Add it only if it showed this number:"),
            (Some(_), true) => format!("{name} is being set up, which can take a few minutes the first time. Check that it showed this number:"),
            (Some(_), false) => format!("Waiting for your OK there. Allow it on {name} if it shows this number:"),
            (None, _) => format!("Asking {name}…"),
        };
        let row = ui::setting_row(
            name.clone(),
            hint,
            None,
            ui::button("stop-asking", "Stop asking", Variant::Ghost, false, "Stop").on_click(cx.listener(|this, _, _, cx| this.stop_asking_computer(cx))),
        );
        let confirm = asked.opened.is_some().then(|| {
            ui::button("confirm-computer", format!("{name} showed this number, add it"), Variant::Default, false, "Same number, add it")
                .children(ui::spot(|| "confirm-computer".into()))
                .on_click(cx.listener(|this, _, _, cx| this.confirm_computer(cx)))
        });
        let shown = asked.number.as_ref().map(|text| div().flex().flex_wrap().items_center().justify_between().gap(px(8.0)).px(px(16.0)).pb(px(12.0)).child(number(text)).children(confirm));
        div().flex().flex_col().child(row).children(shown).into_any_element()
    }

    /// The script to paste on a computer without Wings, and what it says to type here.
    fn by_hand_card(&self, adding: &Adding, by_hand: &ByHandAdding, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let script: SharedString = by_hand.by_hand.script(by_hand.family).into();
        let families = [(Family::Windows, "Windows"), (Family::Mac, "Mac"), (Family::Linux, "Linux")];
        let system = ui::segmented(families.map(|(family, label)| {
            ui::segment(SharedString::from(format!("by-hand-{label}")), label, by_hand.family == family)
                .children(ui::spot(move || format!("by-hand:{label}")))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_by_hand(
                        |adding, _| {
                            if let Some(by_hand) = &mut adding.by_hand {
                                (by_hand.family, by_hand.copied) = (family, false);
                            }
                        },
                        cx,
                    )
                }))
        }));
        let (first, does): (&str, &[&str]) = match by_hand.family {
            Family::Windows => (
                "1. Open PowerShell there as administrator and paste this",
                &["Installs Microsoft's SSH server, with password sign-in off, unless the PC has one", "Lets this computer's key in", "Opens it to its own network only"],
            ),
            Family::Mac => ("1. Paste this in Terminal there", &["Lets this computer's key in", "Needs Remote Login on, in System Settings, General, Sharing"]),
            Family::Linux => ("1. Paste this in a terminal there", &["Lets this computer's key in", "Needs the SSH server (openssh-server) installed"]),
        };
        let step = |text: &'static str| div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).child(text);
        let copy = {
            let script = script.clone();
            ui::button("copy-script", "Copy the script", Variant::Secondary, false, if by_hand.copied { "Copied" } else { "Copy" }).children(ui::spot(|| "copy-script".into())).on_click(
                cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(script.to_string()));
                    this.change_by_hand(|adding, _| adding.by_hand.iter_mut().for_each(|by_hand| by_hand.copied = true), cx)
                }),
            )
        };
        let code = div()
            .id("by-hand-script")
            .max_h(px(148.0))
            .overflow_y_scroll()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(rgba(0xffffff0f))
            .font_family(crate::fonts::MONO)
            .text_size(px(11.0))
            .line_height(px(16.0))
            .child(script);
        let typed = !by_hand.typed.read(cx).text.trim().is_empty() && !by_hand.visiting;
        let connect = ui::button("visit-computer", "Connect", Variant::Default, !typed, if by_hand.visiting { "Connecting…" } else { "Connect" })
            .children(ui::spot(|| "visit-computer".into()))
            .when(typed, |button| button.on_click(cx.listener(|this, _, _, cx| this.visit_computer(cx))));
        let back = ui::button("by-hand-back", "Back to the computers on your network", Variant::Ghost, false, "Back")
            .on_click(cx.listener(|this, _, _, cx| this.change_by_hand(|adding, _| (adding.by_hand, adding.error) = (None, None), cx)));
        vec![
            ui::setting_row("Add a computer without Wings", "You run one command there, once.", None, back),
            block()
                .child(div().flex().flex_wrap().items_center().justify_between().gap(px(8.0)).child(step(first)).child(system))
                .child(code)
                .child(
                    div()
                        .flex()
                        .items_end()
                        .justify_between()
                        .gap(px(16.0))
                        .child(div().min_w_0().flex().flex_col().gap(px(2.0)).children(does.iter().map(|line| muted(format!("• {line}")))))
                        .child(copy),
                )
                .into_any_element(),
            block()
                .child(step("2. Type what it says at the end"))
                .child(div().flex().items_center().gap(px(8.0)).child(ui::input(by_hand.typed.clone()).flex_1().min_w_0()).child(connect))
                .children(adding.error.as_ref().map(failure))
                .into_any_element(),
        ]
    }

    /// Showing this computer to others, and who may run commands on it.
    fn this_computer_card(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let state = &self.computers;
        let on = self.computer_shown();
        let hint = if on {
            "Shown for 10 minutes. On your other computer, open Settings, Environments, press Add computer and pick this one. You allow it here."
        } else {
            "So one of them can ask to run commands here. You allow each one on this PC first."
        };
        let mut rows = vec![ui::setting_row(
            "Show this PC to my other computers",
            hint,
            None,
            ui::switch("show-computer", on).children(ui::spot(|| "show-computer".into())).on_click(cx.listener(move |this, _, _, cx| this.show_computer(!on, cx))),
        )];
        for other in state.store.iter().flat_map(|store| &store.allowed) {
            let removing = state.removing.contains(&other.key);
            let key = other.key.clone();
            rows.push(ui::setting_row(
                other.name.clone(),
                "Claude on it can run commands here, with your administrator rights.",
                None,
                ui::button(SharedString::from(format!("shut-out-{}", other.id)), format!("Remove {}", other.name), Variant::Destructive, removing, if removing { "Removing…" } else { "Remove" })
                    .when(!removing, |button| button.on_click(cx.listener(move |this, _, _, cx| this.shut_computer_out(&key, cx)))),
            ));
        }
        rows
    }
}
