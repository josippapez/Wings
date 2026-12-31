//! Your other computers (`wings_computers`): what Settings, Environments shows and changes, and the question on a PC when
//! another computer asks to run commands there. Finding and asking happen on threads of the crate's own, which send what
//! they hear here; signing in, Windows' setup and the keys run in the background.

use std::{collections::HashMap, path::Path, sync::Arc, time::Duration};

use gpui::{
    AnyElement, Context, Entity, FocusHandle, FontWeight, KeyDownEvent, Role, SharedString, Subscription, Task, div,
    prelude::*, px, rgb,
};
use wings_computers::{
    Allowed, Computer, Family, Store,
    allow::{self, NotOpened},
    by_hand::ByHand,
    link::{Door, Finder, Found, Knock},
    nearby::{Lan, Network},
    pair::{Answer, Asker, Me, Nearby, Opened},
    ssh,
};

use crate::{
    text_field::{FieldEvent, TextField},
    theme,
    ui::{self, Variant, behaviors::{EscapeExt, FocusRecovery, TrapTabExt}, motion},
    workspace::NotifyWorkspace,
};

use super::Workspace;

/// How long this computer shows itself to others after you turn it on.
pub(super) const SHOWN_FOR: Duration = Duration::from_secs(10 * 60);
/// How long the question shows before Allow answers, so a click meant for something else can't.
const ARM_AFTER: Duration = Duration::from_secs(1);

/// What reaches outside Wings: the network, the other computers and this one's own setup. Tests and screenshots make up
/// their own.
#[derive(Clone)]
pub struct Outside {
    pub network: Arc<dyn Network>,
    /// Whether this computer can let others in.
    pub can_let_in: bool,
    pub let_in: fn(&Asker) -> Result<Opened, NotOpened>,
    pub shut_out: fn(&str) -> Result<(), String>,
    pub check: fn(&Path, &Computer) -> Result<(), String>,
    pub leave: fn(&Path, &Computer, &str) -> Result<(), String>,
}

pub(super) struct Computers {
    outside: Outside,
    /// Read when Settings first shows them.
    pub(super) store: Option<Store>,
    pub(super) error: Option<SharedString>,
    /// What signing in to each computer said last, by its id. One without an entry is being checked.
    pub(super) checks: HashMap<String, Result<(), String>>,
    pub(super) fields: HashMap<String, Fields>,
    /// The computers whose key is being taken off, on either side.
    pub(super) removing: Vec<String>,
    pub(super) adding: Option<Adding>,
    pub(super) showing: Option<Showing>,
    /// The question on screen.
    pub(super) question: Option<Question>,
    recovery: FocusRecovery,
}

impl Default for Computers {
    fn default() -> Self {
        Self {
            outside: Outside {
                network: Arc::new(Lan),
                can_let_in: allow::possible(),
                let_in: allow::let_in,
                shut_out: allow::shut_out,
                check: ssh::check,
                leave: ssh::leave,
            },
            store: None,
            error: None,
            checks: HashMap::new(),
            fields: HashMap::new(),
            removing: Vec::new(),
            adding: None,
            showing: None,
            question: None,
            recovery: Default::default(),
        }
    }
}

/// What you can type for a computer: its name and the folder its commands begin in.
pub(super) struct Fields {
    pub(super) name: Entity<TextField>,
    pub(super) start_in: Entity<TextField>,
    _events: [Subscription; 2],
}

/// Looking for a computer to add.
pub(super) struct Adding {
    finder: Option<Finder>,
    pub(super) list: Vec<Nearby>,
    pub(super) asked: Option<Asked>,
    pub(super) error: Option<SharedString>,
    pub(super) by_hand: Option<ByHandAdding>,
    _heard: Task<()>,
}

/// The computer asked to let this one in.
pub(super) struct Asked {
    pub(super) there: Nearby,
    /// The number both computers show, once there is one.
    pub(super) number: Option<String>,
    /// Something said Allow was pressed there. Anyone on the network can say so.
    pub(super) allowed: bool,
    /// How to sign in, once it came. It counts only when you say the other computer showed the same number: whoever answers
    /// first would else be taken for it.
    pub(super) opened: Option<Opened>,
}

/// Adding a computer without Wings, with a script you paste there.
pub(super) struct ByHandAdding {
    pub(super) family: Family,
    pub(super) by_hand: ByHand,
    /// What the script says to type.
    pub(super) typed: Entity<TextField>,
    pub(super) visiting: bool,
    pub(super) copied: bool,
    _events: Subscription,
}

/// This computer showing itself to others.
pub(super) struct Showing {
    door: Door,
    /// It has its answer, and stays only until the other computer has read it.
    answered: bool,
    /// Hearing who asks, and hiding again after `SHOWN_FOR`.
    _tasks: [Task<()>; 2],
}

/// "Let MacBook connect to this PC?"
pub(super) struct Question {
    pub(super) asker: Asker,
    pub(super) number: String,
    armed: bool,
    working: bool,
    error: Option<SharedString>,
    focus: FocusHandle,
}

fn me(store: &Store) -> Me {
    Me { id: store.id.clone(), name: wings_computers::this_name(), os: wings_computers::this_os() }
}

impl Workspace {
    /// Reads your computers and signs in to each to say whether it answers, as Settings, Environments opens.
    pub(super) fn load_computers(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = &self.config.computers else { return };
        if self.computers.store.is_none() {
            // Kept from the start: this computer knows itself by its id, also after Wings starts again.
            match Store::load(folder).and_then(|store| store.keep_id().map(|()| store)) {
                Ok(store) => self.computers.store = Some(store),
                Err(why) => self.computers.error = Some(why.into()),
            }
        }
        self.sync_computer_fields(cx);
        self.check_computers(cx);
    }

    /// Whether this computer shows itself to others now.
    pub(super) fn computer_shown(&self) -> bool {
        self.computers.showing.as_ref().is_some_and(|showing| !showing.answered)
    }

    fn check_computers(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.computers.store.iter().flat_map(|store| &store.computers).map(|c| c.id.clone()).collect();
        ids.iter().for_each(|id| self.check_computer(id, cx));
    }

    pub(super) fn check_computer(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(store) = &self.computers.store else { return };
        let Some(computer) = store.computers.iter().find(|c| c.id == id).cloned() else { return };
        self.computers.checks.remove(id);
        let (id, dir, check) = (id.to_owned(), store.dir().to_owned(), self.computers.outside.check);
        let check = cx.background_executor().spawn(async move { check(&dir, &computer) });
        cx.spawn(async move |this, cx| {
            let said = check.await;
            let _ = this.update(cx, |this, cx| {
                this.computers.checks.insert(id, said);
                cx.notify_workspace();
            });
        })
        .detach();
        cx.notify_workspace();
    }

    /// Gives each computer its fields, and drops those of one that is gone.
    fn sync_computer_fields(&mut self, cx: &mut Context<Self>) {
        let computers = self.computers.store.as_ref().map(|store| store.computers.clone()).unwrap_or_default();
        self.computers.fields.retain(|id, _| computers.iter().any(|c| c.id == *id));
        for computer in computers {
            if self.computers.fields.contains_key(&computer.id) {
                continue;
            }
            let placeholder = if computer.family == Family::Windows { "C:\\Projects" } else { "~" };
            let mut field = |label: &'static str, placeholder: &'static str, text: String| {
                cx.new(|cx| {
                    let mut field = TextField::new(Role::TextInput, label, placeholder, px(176.0), cx);
                    field.text = text;
                    field
                })
            };
            let name = field("Name of this computer", "Gaming PC", computer.name.clone());
            let start_in = field("Folder commands start in", placeholder, computer.start_in.clone().unwrap_or_default());
            let events = [&name, &start_in].map(|field| {
                cx.subscribe(field, |this, _, event, cx| {
                    if matches!(event, FieldEvent::Submit { .. }) {
                        this.apply_computer_fields(cx);
                    }
                })
            });
            self.computers.fields.insert(computer.id, Fields { name, start_in, _events: events });
        }
    }

    /// Keeps what was typed: with Enter, and as the section or Settings closes.
    pub(super) fn apply_computer_fields(&mut self, cx: &mut Context<Self>) {
        let Some(mut store) = self.computers.store.clone() else { return };
        let before = store.computers.clone();
        for at in 0..store.computers.len() {
            let Some(fields) = self.computers.fields.get(&store.computers[at].id) else { continue };
            let typed = |field: &Entity<TextField>| field.read(cx).text.trim().to_owned();
            let (name, start_in) = (typed(&fields.name), typed(&fields.start_in));
            let id = store.computers[at].id.clone();
            if !name.is_empty() {
                store.computers[at].name = store.free_name(&name, Some(&id));
            }
            store.computers[at].start_in = (!start_in.is_empty()).then_some(start_in);
        }
        if store.computers != before {
            for computer in &store.computers {
                if let Some(fields) = self.computers.fields.get(&computer.id) {
                    fields.name.update(cx, |field, _| field.set_text(computer.name.clone()));
                }
            }
            self.keep_computers(store, cx);
        }
    }

    /// Saves `store` and shows it, or says why it couldn't be saved.
    fn keep_computers(&mut self, store: Store, cx: &mut Context<Self>) {
        self.computers.error = store.save().err().map(Into::into);
        if self.computers.error.is_none() {
            self.computers.store = Some(store);
        }
        self.sync_computer_fields(cx);
        cx.notify_workspace();
    }

    /// "Add a computer": looks for the ones that show themselves.
    pub(super) fn add_computer(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.computers.store.clone() else { return };
        self.apply_computer_fields(cx);
        let network = self.computers.outside.network.clone();
        let (say, heard) = async_channel::unbounded();
        let made = cx.background_executor().spawn(async move {
            let key = store.public_key()?;
            Ok::<_, String>(Finder::new(network, me(&store), key, move |found| drop(say.try_send(found))))
        });
        let heard = cx.spawn(async move |this, cx| {
            let finder = made.await;
            let ready = this.update(cx, |this, cx| {
                if let Some(adding) = &mut this.computers.adding {
                    match finder {
                        Ok(finder) => adding.finder = Some(finder),
                        Err(why) => adding.error = Some(why.into()),
                    }
                    cx.notify_workspace();
                }
            });
            if ready.is_err() {
                return;
            }
            while let Ok(found) = heard.recv().await {
                if this.update(cx, |this, cx| this.computer_found(found, cx)).is_err() {
                    return;
                }
            }
        });
        self.computers.adding = Some(Adding { finder: None, list: Vec::new(), asked: None, error: None, by_hand: None, _heard: heard });
        cx.notify_workspace();
    }

    pub(super) fn stop_adding_computer(&mut self, cx: &mut Context<Self>) {
        self.computers.adding = None;
        cx.notify_workspace();
    }

    /// Connect on a computer in the list.
    pub(super) fn ask_computer(&mut self, there: Nearby, cx: &mut Context<Self>) {
        if let Some(adding) = &mut self.computers.adding
            && let Some(finder) = &adding.finder
        {
            finder.ask(&there.id);
            (adding.asked, adding.error) = (Some(Asked { there, number: None, allowed: false, opened: None }), None);
            cx.notify_workspace();
        }
    }

    pub(super) fn stop_asking_computer(&mut self, cx: &mut Context<Self>) {
        if let Some(adding) = &mut self.computers.adding {
            if let Some(finder) = &adding.finder {
                finder.stop_asking();
            }
            adding.asked = None;
            cx.notify_workspace();
        }
    }

    fn computer_found(&mut self, found: Found, cx: &mut Context<Self>) {
        let Some(adding) = &mut self.computers.adding else { return };
        match found {
            Found::List(list) => adding.list = list,
            Found::Number(number) => {
                if let Some(asked) = &mut adding.asked {
                    asked.number = Some(number);
                }
            }
            Found::Allowed => {
                if let Some(asked) = &mut adding.asked {
                    asked.allowed = true;
                }
            }
            Found::Failed(why) => (adding.asked, adding.error) = (None, Some(why.into())),
            Found::Answer(Answer::Opened(opened)) => {
                if let Some(asked) = &mut adding.asked {
                    asked.opened = Some(opened);
                }
            }
            Found::Answer(Answer::Refused | Answer::Failed(_)) if adding.asked.is_none() => {}
            Found::Answer(answer) => {
                let name = adding.asked.take().map(|asked| asked.there.name).unwrap_or_default();
                let why = if let Answer::Failed(why) = answer { format!("{name}: {why}") } else { format!("{name} was asked, and the answer was no.") };
                adding.error = Some(why.into());
            }
        }
        cx.notify_workspace();
    }

    /// "Yes, add it": the other computer showed the same number.
    pub(super) fn confirm_computer(&mut self, cx: &mut Context<Self>) {
        let Some(adding) = &mut self.computers.adding else { return };
        let Some(Asked { there, opened: Some(opened), .. }) = adding.asked.take_if(|asked| asked.opened.is_some()) else { return };
        let name = there.name.clone();
        match opened.computer(there) {
            Some(computer) => self.computer_added(computer, cx),
            None => {
                adding.error = Some(format!("{name} answered with something Wings can't use.").into());
                cx.notify_workspace();
            }
        }
    }

    fn computer_added(&mut self, computer: Computer, cx: &mut Context<Self>) {
        let Some(mut store) = self.computers.store.clone() else { return };
        let id = store.add(computer);
        self.computers.adding = None;
        self.keep_computers(store, cx);
        self.check_computer(&id, cx);
    }

    /// "Add a computer without Wings".
    pub(super) fn add_computer_by_hand(&mut self, cx: &mut Context<Self>) {
        let (Some(store), Some(adding)) = (&self.computers.store, &mut self.computers.adding) else { return };
        match ByHand::new(store) {
            Ok(by_hand) => {
                let typed = cx.new(|cx| {
                    let mut field = TextField::new(Role::TextInput, "What the script says to type", "sam@192.168.1.20", px(176.0), cx);
                    field.fill = true;
                    field
                });
                let events = cx.subscribe(&typed, |this, _, event, cx| match event {
                    FieldEvent::Submit { .. } => this.visit_computer(cx),
                    _ => cx.notify_workspace(),
                });
                adding.error = None;
                adding.by_hand = Some(ByHandAdding { family: Family::Windows, by_hand, typed, visiting: false, copied: false, _events: events });
            }
            Err(why) => adding.error = Some(why.into()),
        }
        cx.notify_workspace();
    }

    /// Changes what is shown while a computer is added by hand.
    pub(super) fn change_by_hand(&mut self, change: impl FnOnce(&mut Adding, &mut Context<Self>), cx: &mut Context<Self>) {
        if let Some(adding) = &mut self.computers.adding {
            change(adding, cx);
            cx.notify_workspace();
        }
    }

    /// Connects to what the script said to type.
    pub(super) fn visit_computer(&mut self, cx: &mut Context<Self>) {
        let (Some(store), Some(adding)) = (self.computers.store.clone(), &mut self.computers.adding) else { return };
        let Some(adding_by_hand) = adding.by_hand.as_mut().filter(|adding| !adding.visiting) else { return };
        (adding_by_hand.visiting, adding.error) = (true, None);
        let (by_hand, typed, family) = (adding_by_hand.by_hand.clone(), adding_by_hand.typed.read(cx).text.clone(), adding_by_hand.family);
        let visit = cx.background_executor().spawn(async move { by_hand.visit(&store, &typed, family) });
        cx.spawn(async move |this, cx| {
            let visited = visit.await;
            let _ = this.update(cx, |this, cx| {
                // Cancelled meanwhile: nothing is added.
                let Some(adding) = &mut this.computers.adding else { return };
                let Some(by_hand) = &mut adding.by_hand else { return };
                by_hand.visiting = false;
                match visited {
                    Ok(computer) => return this.computer_added(computer, cx),
                    Err(why) => adding.error = Some(why.into()),
                }
                cx.notify_workspace();
            });
        })
        .detach();
        cx.notify_workspace();
    }

    /// "Remove this computer": takes Wings' key off it, then forgets it, also when it doesn't answer.
    pub(super) fn remove_computer(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(store) = &self.computers.store else { return };
        let Some(computer) = store.computers.iter().find(|c| c.id == id).cloned() else { return };
        self.computers.removing.push(id.to_owned());
        let store = store.clone();
        let name = computer.name.clone();
        let leave = self.computers.outside.leave;
        let left = cx.background_executor().spawn(async move { leave(store.dir(), &computer, &store.public_key()?) });
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let left = left.await;
            let _ = this.update(cx, |this, cx| {
                this.computers.removing.retain(|gone| *gone != id);
                let Some(mut store) = this.computers.store.clone() else { return };
                store.computers.retain(|c| c.id != id);
                this.computers.checks.remove(&id);
                this.keep_computers(store, cx);
                if left.is_err() && this.computers.error.is_none() {
                    let side = format!("{name} is removed here. It didn't answer, so it still lets this computer in: take it off there too, in its Settings, Environments.");
                    this.computers.error = Some(side.into());
                }
            });
        })
        .detach();
        cx.notify_workspace();
    }

    /// "Show this PC to my other computers".
    pub(super) fn show_computer(&mut self, on: bool, cx: &mut Context<Self>) {
        self.computers.showing = None;
        self.computers.error = None;
        if let Some(store) = self.computers.store.clone().filter(|_| on) {
            let (say, heard) = async_channel::unbounded();
            let door = Door::new(self.computers.outside.network.clone(), me(&store), move |knock| drop(say.try_send(knock)));
            let task = cx.spawn(async move |this, cx| {
                while let Ok(knock) = heard.recv().await {
                    if this.update(cx, |this, cx| this.computer_knocked(knock, cx)).is_err() {
                        return;
                    }
                }
            });
            let hide = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SHOWN_FOR).await;
                let _ = this.update(cx, |this, cx| {
                    // A question on screen keeps it up until it is answered.
                    if this.computers.question.is_none() {
                        this.computers.showing = None;
                        cx.notify_workspace();
                    }
                });
            });
            self.computers.showing = Some(Showing { door, answered: false, _tasks: [task, hide] });
        }
        cx.notify_workspace();
    }

    fn computer_knocked(&mut self, knock: Knock, cx: &mut Context<Self>) {
        match knock {
            Knock::Asked(asker, number) => {
                let focus = cx.focus_handle();
                self.computers.question = Some(Question { asker, number: number.clone(), armed: false, working: false, error: None, focus: focus.clone() });
                // The dialog takes the keys, so Escape says no. Nothing here has a window at hand.
                let workspace = cx.entity();
                let id = workspace.entity_id();
                cx.defer(move |cx| {
                    cx.with_window(id, |window, cx| {
                        workspace.update(cx, |this, cx| this.computers.recovery.open(&focus, window, cx))
                    });
                });
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(ARM_AFTER).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(question) = this.computers.question.as_mut().filter(|question| question.number == number) {
                            question.armed = true;
                            cx.notify_workspace();
                        }
                    });
                })
                .detach();
            }
            Knock::Withdrawn => {
                self.computers.showing = None;
                if self.computers.question.as_ref().is_some_and(|question| !question.working) {
                    self.close_computer_question(cx);
                }
            }
            Knock::Over => self.computers.showing = None,
            Knock::Failed(why) => (self.computers.showing, self.computers.error) = (None, Some(why.into())),
        }
        cx.notify_workspace();
    }

    fn close_computer_question(&mut self, cx: &mut Context<Self>) {
        let Some(question) = self.computers.question.take() else { return };
        let workspace = cx.entity();
        let (id, focus) = (workspace.entity_id(), question.focus.clone());
        cx.defer(move |cx| {
            cx.with_window(id, |window, cx| {
                workspace.update(cx, |this, cx| {
                    if !this.computers.recovery.restore_within(&focus, window, cx) {
                        this.show_again(window, cx);
                    }
                })
            });
        });
        self.leave("computer-asks", question, motion::POPUP_IN, cx);
        cx.notify_workspace();
    }

    /// Allow or Don't allow. Either way this computer hides again: the next one is let in anew.
    pub(super) fn answer_computer(&mut self, allow: bool, cx: &mut Context<Self>) {
        let Some(question) = self.computers.question.as_mut().filter(|question| !question.working) else { return };
        let answered = question.error.is_some();
        let Some(showing) = self.computers.showing.as_mut().filter(|_| !answered) else {
            return self.close_computer_question(cx);
        };
        if !allow {
            showing.door.answer(Answer::Refused);
            showing.answered = true;
            return self.close_computer_question(cx);
        }
        if !question.armed {
            return;
        }
        question.working = true;
        showing.door.working();
        let (asker, let_in) = (question.asker.clone(), self.computers.outside.let_in);
        // Listed before the setup starts, which goes on when Wings closes: its key can then always be taken off again.
        let mut known = false;
        if let Some(mut store) = self.computers.store.clone() {
            known = store.allowed.iter().any(|had| had.key == asker.key);
            store.allowed.retain(|had| had.key != asker.key);
            store.allowed.push(Allowed { id: asker.id.clone(), name: asker.name.clone(), key: asker.key.clone() });
            self.keep_computers(store, cx);
        }
        let opened = cx.background_executor().spawn(async move { (let_in(&asker), asker) });
        cx.spawn(async move |this, cx| {
            let (opened, asker) = opened.await;
            let _ = this.update(cx, |this, cx| this.computer_let_in(opened, &asker.key, known, cx));
        })
        .detach();
        cx.notify_workspace();
    }

    /// The setup is through. `known` says whether the computer with `key` was let in before.
    fn computer_let_in(&mut self, opened: Result<Opened, NotOpened>, key: &str, known: bool, cx: &mut Context<Self>) {
        // Off the list again only when its key surely never got here.
        if opened.as_ref().is_err_and(|not| !not.let_in)
            && !known
            && let Some(mut store) = self.computers.store.clone()
        {
            store.allowed.retain(|had| had.key != key);
            self.keep_computers(store, cx);
        }
        let answer = match opened {
            Ok(opened) => {
                self.close_computer_question(cx);
                Answer::Opened(opened)
            }
            Err(NotOpened { why, .. }) => {
                if let Some(question) = &mut self.computers.question {
                    (question.working, question.error) = (false, Some(why.clone().into()));
                }
                Answer::Failed(why)
            }
        };
        if let Some(showing) = &mut self.computers.showing {
            showing.door.answer(answer);
            showing.answered = true;
        }
        cx.notify_workspace();
    }

    /// Takes the key of a computer that may run commands here off this one.
    pub(super) fn shut_computer_out(&mut self, key: &str, cx: &mut Context<Self>) {
        self.computers.removing.push(key.to_owned());
        let (key, shut_out) = (key.to_owned(), self.computers.outside.shut_out);
        let out = cx.background_executor().spawn(async move { (shut_out(&key), key) });
        cx.spawn(async move |this, cx| {
            let (out, key) = out.await;
            let _ = this.update(cx, |this, cx| {
                this.computers.removing.retain(|gone| *gone != key);
                match (out, this.computers.store.clone()) {
                    (Ok(()), Some(mut store)) => {
                        store.allowed.retain(|had| had.key != key);
                        this.keep_computers(store, cx);
                    }
                    (Ok(()), None) => {}
                    (Err(why), _) => this.computers.error = Some(why.into()),
                }
                cx.notify_workspace();
            });
        })
        .detach();
        cx.notify_workspace();
    }

    /// "Let MacBook connect to this PC?", with the number the other computer shows.
    pub(super) fn computer_question_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let question = self.computers.question.as_ref()?;
        let name = &question.asker.name;
        let title: SharedString = format!("Let {name} connect to this PC?").into();
        let (backdrop, panel) = ui::dialog("computer-asks", title.clone(), &question.focus, 440.0, None);
        let muted = |text: String| div().text_size(px(13.0)).text_color(rgb(theme::muted_foreground())).child(text);
        let footer = if question.error.is_some() {
            ui::dialog_footer().child(
                ui::button("computer-asks-close", "Close", Variant::Secondary, false, "Close")
                    .on_click(cx.listener(|this, _, _, cx| this.answer_computer(false, cx))),
            )
        } else {
            let ready = question.armed && !question.working;
            ui::dialog_footer()
                .child(
                    ui::button("computer-asks-deny", "Don't allow", Variant::Ghost, question.working, "Don't allow")
                        .children(ui::spot(|| "computer-asks-deny".into()))
                        .when(!question.working, |button| button.on_click(cx.listener(|this, _, _, cx| this.answer_computer(false, cx)))),
                )
                .child(
                    ui::button("computer-asks-allow", "Allow", Variant::Default, !ready, if question.working { "Setting up…" } else { "Allow" })
                        .children(ui::spot(|| "computer-asks-allow".into()))
                        .when(ready, |button| button.on_click(cx.listener(|this, _, _, cx| this.answer_computer(true, cx)))),
                )
        };
        Some(
            backdrop
                .child(ui::dialog_panel(
                    panel
                        .trap_tab(&question.focus)
                        .on_escape(cx.listener(|this, _: &KeyDownEvent, _, cx| this.answer_computer(false, cx)))
                        .child(
                            ui::dialog_body()
                                .child(ui::dialog_header(
                                    title,
                                    muted("Claude on that computer can then run any command here and copy files, with your administrator rights.".into()),
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .gap(px(4.0))
                                        .py(px(8.0))
                                        .child(muted(format!("Allow it only if {name} shows this number")))
                                        .child(number(&question.number)),
                                )
                                .child(match &question.error {
                                    Some(why) => div().text_size(px(13.0)).text_color(rgb(theme::danger())).child(why.clone()),
                                    None if question.working => muted("Windows asks for your permission once, then sets up its SSH server. That can take a few minutes the first time.".into()),
                                    None => muted("Windows asks for your permission next.".into()),
                                })
                                .child(footer),
                        ),
                ))
                .into_any_element(),
        )
    }

    /// Whether Settings offers to show this computer to others.
    pub(super) fn can_let_in(&self) -> bool {
        self.computers.outside.can_let_in
    }

    /// Settings, Environments, with `outside` made up, for tests and screenshots.
    #[cfg(feature = "test-support")]
    pub fn sample_environments(&mut self, outside: Outside, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.computers.outside = outside;
        self.sample_settings_section("Environments", window, cx);
    }
}

/// The number both computers show.
pub(super) fn number(text: &str) -> gpui::Div {
    div().text_size(px(28.0)).line_height(px(36.0)).font_weight(FontWeight::SEMIBOLD).child(text.to_owned())
}

#[cfg(all(test, feature = "test-support"))]
#[path = "computers_tests.rs"]
mod tests;
