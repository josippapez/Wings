//! What the chat writes to Claude Code: the lines of `claude -p --input-format stream-json`. A `Command` becomes the line
//! that says it (`encode`); the methods of `Session` keep what the chat shows and build the commands.

use super::command::{Ask, Command, Delivery, Flag, Mcp, Request, Ui};
use wings_plugin::session_provider::Effect;
use super::*;

impl Session {
    /// The lines the provider's calls write (`Provider`), as the tests read them: one string. The commands a send writes put
    /// your message in at once and go under a uuid made from `stamp` and `n`, as a queued one does, which a rewind names.
    #[cfg(test)]
    pub fn send(&mut self, text: &str, images: &[(String, String)], stamp: u64, n: u32) -> String {
        self.send_as(text, images, stamp, n, false)
    }

    /// `send`, for text that isn't what you typed: another agent's message or a prompt a tool opened the chat with. Claude
    /// Code is told so (`relayed`), so it doesn't take it for your own words.
    #[cfg(test)]
    pub fn send_as(&mut self, text: &str, images: &[(String, String)], stamp: u64, n: u32, relayed: bool) -> String {
        encode_all(self.send_commands(text, images, stamp, n, relayed))
    }

    /// The commands `send_as` writes.
    pub(super) fn send_commands(&mut self, text: &str, images: &[(String, String)], stamp: u64, n: u32, relayed: bool) -> Vec<Command> {
        let uuid = uuid(stamp, n);
        self.prompts.push(Prompt { at: self.items.len(), uuid: uuid.clone(), parent: None });
        let ids = self.keep_pictures(images);
        self.push_sent(&uuid, sent_item(text.to_owned(), ids), true);
        self.turn_open = true;
        self.working = true;
        self.suggestion = None;
        self.limit.user_spoke();
        self.naming.user_spoke();
        // The limits and the context window are asked again with each message: the chat may only write when you send
        // something, and Claude Code can report a smaller window later than the one it said at the start.
        vec![
            Command::Send { uuid, text: text.to_owned(), images: images.to_vec(), shell: self.shell.take(), relayed, delivery: Delivery::Turn },
            Command::Ask(Ask::Usage),
            Command::Ask(Ask::Context),
        ]
    }

    /// How many bytes the write of a message of `text` and `images` is: what `send_commands` writes, made the same way, so
    /// it is what `processWrite` counts against its limit.
    pub(crate) fn write_size(text: &str, images: &[(String, String)]) -> usize {
        let send = Command::Send { uuid: uuid(0, 0), text: text.to_owned(), images: images.to_vec(), shell: String::new(), relayed: false, delivery: Delivery::Turn };
        encode_all([send, Command::Ask(Ask::Usage), Command::Ask(Ask::Context)]).len()
    }

    /// The line that sends `text` while Claude works, and the message queued until Claude reads it. It goes in at
    /// Claude's next step, as a terminal's does: sent to wait for the turn's end, a message sat there for minutes while
    /// Claude ran command after command. `stamp` (the time in milliseconds) and `n` (this write's number) make its uuid:
    /// the plugin has no randomness, and the uuid must differ from the ones of this session's earlier starts, which share
    /// its transcript.
    #[cfg(test)]
    pub fn queue(&mut self, text: &str, images: Vec<(String, String)>, stamp: u64, n: u32) -> String {
        self.queue_as(text, images, stamp, n, false)
    }

    /// `queue`, for text that isn't what you typed (`send_as`).
    #[cfg(test)]
    pub fn queue_as(&mut self, text: &str, images: Vec<(String, String)>, stamp: u64, n: u32, relayed: bool) -> String {
        encode_all(self.queue_commands(text, images, stamp, n, relayed))
    }

    /// The commands `queue_as` writes.
    pub(super) fn queue_commands(&mut self, text: &str, images: Vec<(String, String)>, stamp: u64, n: u32, relayed: bool) -> Vec<Command> {
        let uuid = uuid(stamp, n);
        self.suggestion = None;
        self.limit.user_spoke();
        self.naming.user_spoke();
        let shell = self.shell.take();
        let sent = Command::Send { uuid: uuid.clone(), text: text.to_owned(), images: images.clone(), shell, relayed, delivery: Delivery::Next };
        self.queued.push(Queued { uuid, text: text.to_owned(), images, relayed, now: false });
        vec![sent]
    }

    /// The line that takes the queued message `uuid` back, which is then gone from the queue. None when it isn't there.
    #[cfg(test)]
    pub fn unqueue(&mut self, uuid: &str, n: u32) -> Option<String> {
        lines(self.unqueue_commands(uuid, n))
    }

    /// The commands `unqueue` writes: none when the message isn't there.
    pub(super) fn unqueue_commands(&mut self, uuid: &str, n: u32) -> Vec<Command> {
        let Some(at) = self.queued.iter().position(|queued| queued.uuid == uuid) else {
            return Vec::new();
        };
        self.queued.remove(at);
        vec![Command::Cancel { uuid: uuid.to_owned(), n }]
    }

    /// The lines that take the queued message `uuid` back and send it again as one that can't wait: Claude Code moves the
    /// command running to the background and reads it at once, as when you type in its terminal. It keeps its place in the
    /// queue, under a new uuid, since Claude Code may keep the cancelled one in mind.
    #[cfg(test)]
    pub fn send_now(&mut self, uuid: &str, stamp: u64, n: u32) -> Option<String> {
        lines(self.send_now_commands(uuid, stamp, n))
    }

    /// The commands `send_now` writes: none when the message isn't there, or is on its way already.
    pub(super) fn send_now_commands(&mut self, uuid: &str, stamp: u64, n: u32) -> Vec<Command> {
        let Some(queued) = self.queued.iter_mut().find(|queued| queued.uuid == uuid && !queued.now) else {
            return Vec::new();
        };
        queued.now = true;
        let fresh = self::uuid(stamp, n);
        let again = Command::Send { uuid: fresh.clone(), text: queued.text.clone(), images: queued.images.clone(), shell: String::new(), relayed: queued.relayed, delivery: Delivery::Now };
        queued.uuid = fresh;
        vec![Command::Cancel { uuid: uuid.to_owned(), n }, again]
    }

    /// The request line that fills the usage or context dialog: one read, for the gesture that opens it.
    pub fn open_view(&mut self, panel: Panel) -> String {
        // What the dialog showed last stays until the new answer replaces it.
        self.view_error = None;
        encode(&Command::Ask(Ask::View(panel)))
    }

    /// What the chat asks Claude Code as it starts: the models and commands it has, how full the context is, your
    /// settings and how much of your plan's limits is used, to keep file checkpoints, and, with a `mode`, to start in it.
    /// With `trusted`, the folder you trusted on the trust card, which Claude Code records as its own trust dialog does.
    /// `tools` is what Claude Code's `ENABLE_TOOL_SEARCH` is set to, if anything (`prefs::tool_search`). With `checklist`,
    /// Claude has the checklist tools on any model (`prefs::checklist`).
    pub fn opening(mode: Option<&str>, trusted: Option<&str>, tools: Option<&str>, checklist: bool) -> String {
        encode(&Command::Open { mode: mode.map(str::to_owned), trusted: trusted.map(str::to_owned), tools: tools.map(str::to_owned), checklist })
    }

    /// The line that switches the session to `model`, which is then shown.
    #[cfg(test)]
    pub fn set_model(&mut self, model: &str, n: u32) -> String {
        encode_all(self.set_model_commands(model, n))
    }

    pub(super) fn set_model_commands(&mut self, model: &str, n: u32) -> Vec<Command> {
        self.model = Some(model.to_owned());
        vec![Command::SetModel { model: model.to_owned(), n }]
    }

    /// The line that sets how hard Claude thinks from the next message on.
    #[cfg(test)]
    pub fn set_effort(&mut self, effort: &str, n: u32) -> String {
        encode_all(self.set_effort_commands(effort, n))
    }

    pub(super) fn set_effort_commands(&mut self, effort: &str, n: u32) -> Vec<Command> {
        self.effort = Some(effort.to_owned());
        vec![Command::SetEffort { effort: effort.to_owned(), n }]
    }

    /// The line that switches the permission mode.
    #[cfg(test)]
    pub fn set_mode(&mut self, mode: &str, n: u32) -> String {
        encode_all(self.set_mode_commands(mode, n))
    }

    pub(super) fn set_mode_commands(&mut self, mode: &str, n: u32) -> Vec<Command> {
        self.mode = Some(mode.to_owned());
        vec![Command::SetMode { mode: mode.to_owned(), n }]
    }

    /// The lines that switch to the model `model`, from the menu's Model group, then ask Claude Code which effort it will
    /// use on it. An effort picked in the chat stays where the model takes it; otherwise Claude Code's own for that model
    /// applies, as in a terminal. None when it is the one in use, or none is listed.
    #[cfg(test)]
    pub fn pick_model(&mut self, model: &str, n: u32) -> Option<String> {
        lines(self.pick_model_commands(model, n))
    }

    pub(super) fn pick_model_commands(&mut self, model: &str, n: u32) -> Vec<Command> {
        if !self.models.iter().any(|listed| listed.value == model) || self.current_model().map(|current| current.value.as_str()) == Some(model) {
            return Vec::new();
        }
        let mut commands = self.set_model_commands(model, n);
        commands.push(Command::Ask(Ask::Settings));
        commands
    }

    /// The lines that start a new chat on the model and effort you last picked under its account, then ask Claude Code
    /// which effort it will use. None when nothing was picked.
    #[cfg(test)]
    pub fn restore_choice(&mut self, model: Option<&str>, effort: Option<&str>, n: u32) -> Option<String> {
        lines(self.restore_choice_commands(model, effort, n))
    }

    pub(super) fn restore_choice_commands(&mut self, model: Option<&str>, effort: Option<&str>, n: u32) -> Vec<Command> {
        if model.is_none() && effort.is_none() {
            return Vec::new();
        }
        let mut commands = model.map(|model| self.set_model_commands(model, n)).unwrap_or_default();
        commands.extend(effort.map(|effort| self.set_effort_commands(effort, n)).unwrap_or_default());
        commands.push(Command::Ask(Ask::Settings));
        commands
    }

    /// The line that sets the effort `effort`, from the menu's Effort group, for a model that takes it. None when it is
    /// the one shown, or the model doesn't list it.
    #[cfg(test)]
    pub fn pick_effort(&mut self, effort: &str, n: u32) -> Option<String> {
        lines(self.pick_effort_commands(effort, n))
    }

    pub(super) fn pick_effort_commands(&mut self, effort: &str, n: u32) -> Vec<Command> {
        let listed = self.current_model().is_some_and(|model| model.efforts.iter().any(|level| level == effort));
        match listed && self.shown_effort().as_deref() != Some(effort) {
            true => self.set_effort_commands(effort, n),
            false => Vec::new(),
        }
    }

    /// The line that asks Claude to stop the turn it is on, the `n`th time you have. Messages queued behind it stay
    /// queued, as Claude Code leaves them on a plain `interrupt` (they are listed under its `still_queued`): it reads them
    /// as the next turn once this one has stopped. `cancel_queued` would drop them, which is not what Stop is for here.
    #[cfg(test)]
    pub fn interrupt(&mut self, n: u32) -> String {
        encode_all(self.interrupt_commands(n))
    }

    pub(super) fn interrupt_commands(&mut self, n: u32) -> Vec<Command> {
        self.stopping = true;
        #[cfg(any(feature = "chat", test))]
        self.frames.interrupt();
        vec![Command::Interrupt { n }]
    }

    /// The line that allows what `request` asks, which is then shown answered. With `always` it also gives the rules
    /// Claude Code suggested, so it stops asking. None when there is no such question waiting.
    pub fn allow(&mut self, request: &str, always: bool) -> Option<String> {
        self.allow_edited(request, always, None)
    }

    /// `allow`, with `edited` as the text of the field the card lets you change (`edit_key`) in place of Claude's.
    /// Claude Code runs the edited input, and tells Claude you changed it.
    pub fn allow_edited(&mut self, request: &str, always: bool, edited: Option<&str>) -> Option<String> {
        let ask = self.pending(request)?;
        ask.answer = Some(true);
        let mut input = ask.input.clone();
        if let (Some(key), Some(text)) = (edit_key(&ask.tool), edited) {
            input[key] = Value::String(text.to_owned());
        }
        let rules = if always { ask.suggestions.clone() } else { Vec::new() };
        self.answered(request, Some(if always { Effect::AllowAlways } else { Effect::AllowOnce }), None);
        Some(encode(&Command::Allow { request: request.to_owned(), input, rules }))
    }

    /// The line that denies `request` with `message`, which Claude reads: what you wrote, or else a plain no.
    pub fn deny(&mut self, request: &str, message: &str) -> Option<String> {
        let ask = self.pending(request)?;
        ask.answer = Some(false);
        self.answered(request, Some(Effect::Deny), None);
        let message = Some(message.trim()).filter(|message| !message.is_empty()).unwrap_or("The user said no to this in the chat.");
        Some(encode(&Command::Deny { request: request.to_owned(), message: message.to_owned() }))
    }

    /// The line that answers the questions of `request` with what `draft` holds. None when one has no answer yet, or
    /// there is no such question waiting.
    pub fn submit(&mut self, request: &str, draft: &Draft) -> Option<String> {
        let ask = self.pending(request)?;
        let answers = draft.answers(&ask.input["questions"])?;
        ask.answer = Some(true);
        let mut input = ask.input.clone();
        input["answers"] = Value::Object(answers);
        let annotations = draft.annotations(&ask.input["questions"]);
        if !annotations.is_empty() {
            input["annotations"] = Value::Object(annotations);
        }
        self.answered(request, Some(Effect::AllowOnce), None);
        Some(encode(&Command::Allow { request: request.to_owned(), input, rules: Vec::new() }))
    }

    /// The lines that approve the plan of `request` and switch to `mode`: both in one write, as one click makes them.
    pub fn approve_plan(&mut self, request: &str, mode: &str, n: u32) -> Option<String> {
        // Closed with the mode it goes on in, which names its option, before `allow` would close it as allowed once.
        self.pending(request)?;
        self.answered(request, None, Some(mode));
        let allow = self.allow(request, false)?;
        Some(allow + &encode_all(self.set_mode_commands(mode, n)))
    }

    /// Opens the rewind dialog for your message `uuid`, and the dry run that asks which files restoring the code to before
    /// it would change, which only reads. None for a message Claude Code knows by no uuid.
    pub fn open_rewind(&mut self, uuid: &str) -> Option<String> {
        let prompt = self.prompts.iter().find(|prompt| prompt.uuid == uuid)?;
        let text = match self.items.get(prompt.at) {
            Some(Item::User(said) | Item::UserImages(said, _)) => said.clone(),
            _ => String::new(),
        };
        self.rewind = Some(Rewind { uuid: uuid.to_owned(), text, check: None, waiting: Vec::new(), error: None });
        Some(encode(&Command::RewindCheck { uuid: uuid.to_owned() }))
    }

    /// The requests a choice in the rewind dialog makes, in the one write its click allows: the code back to before the
    /// message, the conversation, or both, code first. None while an earlier choice waits, and for code until the dry run
    /// has listed the files it changes.
    pub fn restore(&mut self, how: Restore) -> Option<String> {
        // Claude Code refuses to cut a conversation with messages after the one named that it can't tell you saw.
        let seen = self.prompts.last()?.uuid.clone();
        let rewind = self.rewind.as_mut().filter(|rewind| rewind.waiting.is_empty())?;
        let code = how != Restore::Conversation;
        if code && !matches!(&rewind.check, Some(Ok(check)) if !check.files.is_empty()) {
            return None;
        }
        let uuid = rewind.uuid.clone();
        let mut commands = Vec::new();
        if code {
            commands.push(Command::RewindCode { uuid: uuid.clone() });
            rewind.waiting.push(REWIND_FILES);
        }
        if how != Restore::Code {
            commands.push(Command::RewindConversation { uuid, seen });
            rewind.waiting.push(REWIND_CONVERSATION);
        }
        rewind.error = None;
        Some(encode_all(commands))
    }

    /// The request that reads the end of what the background task `id` printed, from your click on it. None for a task
    /// whose output Claude Code doesn't keep.
    pub fn read_task(&mut self, id: &str) -> Option<String> {
        let task = self.tasks.iter_mut().find(|task| task.id == id && task.has_output())?;
        task.error = None;
        Some(encode(&Command::ReadTask { id: id.to_owned() }))
    }

    /// The requests that read what the running commands among `calls` have printed: one each, but for those still waiting for
    /// an answer, so it can be empty. None when Claude Code can't be asked about any of them.
    pub fn read_printing(&mut self, calls: &[String]) -> Option<String> {
        let mut known = calls.iter().filter_map(|call| self.printing.remove_entry(call)).collect::<Vec<_>>();
        let lines = encode_all(known.iter_mut().filter_map(|(_, printing)| (!std::mem::replace(&mut printing.asked, true)).then(|| Command::ReadTask { id: printing.task.clone() })));
        let any = !known.is_empty();
        self.printing.extend(known);
        any.then_some(lines)
    }

    /// The request that stops the background task `id`, from your click on its Stop. None once it has ended, and while
    /// it is being stopped.
    pub fn stop_task(&mut self, id: &str) -> Option<String> {
        let task = self.tasks.iter_mut().find(|task| task.id == id && task.ended.is_none() && !task.stopping)?;
        task.stopping = true;
        task.error = None;
        Some(encode(&Command::StopTask { id: id.to_owned() }))
    }
}

/// The lines that say `commands`, in one write; None when there are none.
pub(crate) fn lines(commands: Vec<Command>) -> Option<String> {
    (!commands.is_empty()).then(|| encode_all(commands))
}

/// The lines that say `commands`, in one write.
pub(crate) fn encode_all(commands: impl IntoIterator<Item = Command>) -> String {
    commands.into_iter().map(|command| encode(&command)).collect()
}

/// The line Claude Code reads for `command`.
pub(crate) fn encode(command: &Command) -> String {
    match command {
        Command::Send { uuid, text, images, shell, relayed, delivery } => {
            let content = crate::shell::with_context(content(text, images), shell);
            let mut message = json!({ "type": "user", "message": { "role": "user", "content": content }, "parent_tool_use_id": null, "uuid": uuid });
            match delivery {
                Delivery::Turn => {}
                Delivery::Next => message["priority"] = json!("next"),
                Delivery::Now => {
                    message["priority"] = json!("now");
                    // Claude Code puts work aside for a message only when a person sent it.
                    if !relayed {
                        message["origin"] = json!({ "kind": "human" });
                    }
                }
            }
            relay(&mut message, *relayed);
            line(&message)
        }
        Command::Cancel { uuid, n } => request(&format!("cancel-{n}"), json!({ "subtype": "cancel_async_message", "message_uuid": uuid })),
        Command::Interrupt { n } => request(&format!("interrupt-{n}"), json!({ "subtype": "interrupt" })),
        Command::SetModel { model, n } => request(&format!("model-{n}"), json!({ "subtype": "set_model", "model": model })),
        Command::SetEffort { effort, n } => request(&format!("effort-{n}"), json!({ "subtype": "apply_flag_settings", "settings": { "effortLevel": effort } })),
        Command::SetMode { mode, n } => request(&format!("mode-{n}"), json!({ "subtype": "set_permission_mode", "mode": mode })),
        Command::Ask(Ask::Context) => request(CONTEXT, json!({ "subtype": "get_context_usage" })),
        Command::Ask(Ask::Usage) => request(USAGE, json!({ "subtype": "get_usage" })),
        Command::Ask(Ask::Settings) => request(SETTINGS, json!({ "subtype": "get_settings" })),
        // No request lists the models alone. A second `initialize` keeps the mode and model, runs no hooks and answers
        // mid-turn, in about 10 ms (measured on 2.1.354).
        Command::Ask(Ask::Models) => request(MODELS, initialize()),
        // Without `skip_behaviors`, so what fills the limits comes too.
        Command::Ask(Ask::View(Panel::Usage)) => request(USAGE_VIEW, json!({ "subtype": "get_usage" })),
        Command::Ask(Ask::View(Panel::Context)) => request(CONTEXT_VIEW, json!({ "subtype": "get_context_usage", "detail": "full" })),
        Command::Allow { request, input, rules } => {
            let mut response = json!({ "behavior": "allow", "updatedInput": input });
            if !rules.is_empty() {
                response["updatedPermissions"] = Value::Array(rules.clone());
            }
            answer_line(request, response)
        }
        Command::Deny { request, message } => answer_line(request, json!({ "behavior": "deny", "message": message })),
        Command::RewindCheck { uuid } => request(&format!("{REWIND_CHECK}{uuid}"), json!({ "subtype": "rewind_files", "user_message_id": uuid, "dry_run": true })),
        Command::RewindCode { uuid } => request(REWIND_FILES, json!({ "subtype": "rewind_files", "user_message_id": uuid })),
        Command::RewindConversation { uuid, seen } => request(REWIND_CONVERSATION, json!({ "subtype": "rewind_conversation", "target_message_uuid": uuid, "last_seen_user_message_uuid": seen })),
        Command::ReadTask { id } => request(&format!("{TASK_OUTPUT}{id}"), json!({ "subtype": "get_task_output", "task_id": id })),
        Command::StopTask { id } => request(&format!("{TASK_STOP}{id}"), json!({ "subtype": "stop_task", "task_id": id })),
        Command::Request { id, request: asked } => request(id, asked_of(asked)),
        Command::Ui { id, ui } => request(id, ui_of(ui)),
        Command::Answer { request, response } => answer_line(request, response.clone()),
        Command::Shell { command } => line(&json!({ "type": "bash_command", "command": command })),
        Command::Open { mode, trusted, tools, checklist } => opening(mode.as_deref(), trusted.as_deref(), tools.as_deref(), *checklist),
    }
}

/// The body of the control request that says `asked`.
fn asked_of(asked: &Request) -> Value {
    match asked {
        Request::Settings => json!({ "subtype": "get_settings" }),
        Request::ContextUsage => json!({ "subtype": "get_context_usage" }),
        Request::McpStatus => json!({ "subtype": "mcp_status" }),
        Request::SkillsDialog => json!({ "subtype": "get_skills_dialog" }),
        Request::ReloadSkills => json!({ "subtype": "reload_skills" }),
        Request::ReloadPlugins => json!({ "subtype": "reload_plugins", "refuse_if_busy": true }),
        Request::PermissionRules => json!({ "subtype": "list_permission_rules" }),
        Request::HooksListing => json!({ "subtype": "get_hooks_listing" }),
        Request::MemoryDialog => json!({ "subtype": "get_memory_dialog" }),
        Request::Status => json!({ "subtype": "get_status" }),
        Request::Export => json!({ "subtype": "export_conversation" }),
        Request::Plan => json!({ "subtype": "get_plan" }),
        Request::Background { call } => json!({ "subtype": "background_tasks", "tool_use_id": call }),
        Request::SuggestTitle { about } => json!({ "subtype": "generate_session_title", "description": about }),
        Request::Rename { title, session } => {
            let mut asked = json!({ "subtype": "rename_session", "title": title, "source": "host" });
            if let Some(session) = session {
                asked["session_id"] = session.as_str().into();
            }
            asked
        }
        Request::Side { question, history: None } => json!({ "subtype": "side_question", "question": question }),
        Request::Side { question, history: Some(history) } => json!({ "subtype": "side_question", "question": question, "history": history }),
        Request::Flag(Flag::Plugins(enabled)) => json!({ "subtype": "apply_flag_settings", "settings": { "enabledPlugins": enabled } }),
        Request::Flag(Flag::Ultracode(on)) => json!({ "subtype": "apply_flag_settings", "settings": { "ultracode": on } }),
        Request::Flag(Flag::Fast(on)) => json!({ "subtype": "apply_flag_settings", "settings": { "fastMode": on } }),
        Request::Flag(Flag::OutputStyle(name)) => json!({ "subtype": "apply_flag_settings", "settings": { "outputStyle": name } }),
        // A second `initialize` without `hooks`, as the model menu's, leaves them as they are. A call whose callback times out is
        // refused, so it waits a day (s): Claude Code goes on while Wings is closed, and the chat answers as it opens again.
        Request::AskBeforeCalls(callback) => {
            let mut initialize = initialize();
            initialize["hooks"] = callback.map_or(json!({}), |id| json!({ "PreToolUse": [{ "hookCallbackIds": [id], "timeout": 86_400 }] }));
            initialize
        }
        Request::Server { name, act: Mcp::Toggle(on) } => json!({ "subtype": "mcp_toggle", "serverName": name, "enabled": on }),
        Request::Server { name, act: Mcp::Reconnect } => json!({ "subtype": "mcp_reconnect", "serverName": name }),
        Request::Server { name, act: Mcp::SignIn } => json!({ "subtype": "mcp_authenticate", "serverName": name }),
        Request::Server { name, act: Mcp::SignOut } => json!({ "subtype": "mcp_clear_auth", "serverName": name }),
        Request::PeerDelivery => json!({ "subtype": "set_peer_delivery", "shows_held_messages": true }),
        Request::DecideHeld { hold, deliver, always } => {
            let mut body = json!({ "subtype": "decide_held_peer_message", "hold_id": hold, "decision": if *deliver { "deliver" } else { "drop" } });
            if let Some(always) = always {
                body["always"] = always.clone();
            }
            body
        }
        Request::Remote { on, name } => {
            let mut asked = json!({ "subtype": "remote_control", "enabled": on });
            if let Some(name) = name {
                asked["name"] = json!(name);
            }
            asked
        }
        Request::UndoFiles { uuid } => json!({ "subtype": "rewind_files", "user_message_id": uuid }),
    }
}

/// What is in a mod's field, typed (`change`) or submitted, with the component and instance to find the field again by.
fn ui_input(kind: &str, plugin: &str, handle: u64, value: &str, key: &str, again: Option<&(String, String)>) -> Value {
    let mut body = json!({ "subtype": "ui_input", "plugin": plugin, "handle": handle, "kind": kind, "value": value, "key": key, "surface": crate::mods::SURFACE, "client_id": crate::mods::CLIENT });
    if let Some((component, instance)) = again {
        body["component"] = json!(component);
        body["instance_id"] = json!(instance);
    }
    body
}

/// The body of the control request that says `ui`, to the surface the chat attached as.
fn ui_of(ui: &Ui) -> Value {
    use crate::mods::{CLIENT, SURFACE};
    match ui {
        Ui::Attach => json!({
            "subtype": "ui_attach", "surface": SURFACE, "client_id": CLIENT,
            "viewport": { "columns": 100, "rows": 40, "isFullscreen": true },
            "answers": ["ui_prompt_read", "ui_prompt_fill"], "draws": ["Progress"],
        }),
        Ui::Render { component, instance, props } => json!({ "subtype": "ui_render", "surface": SURFACE, "client_id": CLIENT, "component": component, "instance_id": instance, "props": props }),
        Ui::Submit { plugin, handle, value, key, again } => ui_input("submit", plugin, *handle, value, key, again.as_ref()),
        Ui::Change { plugin, handle, value, key, again } => ui_input("change", plugin, *handle, value, key, again.as_ref()),
        Ui::Select { plugin, handle, value, key } => json!({ "subtype": "ui_select", "plugin": plugin, "handle": handle, "value": value, "key": key, "surface": SURFACE, "client_id": CLIENT }),
        Ui::Press { plugin, handle, key, href, n } => {
            let press_id = format!("p{n}");
            let mut body = match href {
                Some(href) => json!({ "subtype": "ui_press", "plugin": plugin, "handle": handle, "href": href, "surface": SURFACE, "client_id": CLIENT, "press_id": press_id }),
                None => json!({ "subtype": "ui_press", "plugin": plugin, "handle": handle, "surface": SURFACE, "client_id": CLIENT, "press_id": press_id }),
            };
            if let Some(key) = key {
                body["key"] = json!(key);
            }
            body
        }
        Ui::Close { pane } => json!({ "subtype": "ui_close", "id": pane, "client_id": CLIENT }),
        Ui::PaneShow { pane } => json!({ "subtype": "ui_pane_show", "id": pane, "surface": SURFACE, "client_id": CLIENT }),
        Ui::PaneFocus { pane } => json!({ "subtype": "ui_pane_focus", "id": pane, "surface": SURFACE, "client_id": CLIENT }),
    }
}

/// Without `forwardSubagentText`, Claude Code prints a subagent's calls and results but not what it says or thinks.
/// Without `supportedDialogKinds`, Claude Code ends a refusal as an error instead of asking what to do.
fn initialize() -> Value {
    json!({ "subtype": "initialize", "forwardSubagentText": true, "supportedDialogKinds": crate::dialogs::KINDS })
}

/// The request for the models Claude Code offers now, for the model menu as it opens.
pub(crate) fn read_models() -> String {
    encode(&Command::Ask(Ask::Models))
}

/// What the chat asks Claude Code as it starts (`Command::Open`).
fn opening(mode: Option<&str>, trusted: Option<&str>, tools: Option<&str>, checklist: bool) -> String {
    // Without `CLAUDE_CODE_REPORT_FINDINGS`, /code-review prints its findings as text instead of calling `ReportFindings`.
    let mut env = json!({ "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING": "1", "CLAUDE_CODE_REPORT_FINDINGS": "1" });
    if let Some(search) = tools {
        env["ENABLE_TOOL_SEARCH"] = json!(search);
    }
    if checklist {
        env["CLAUDE_CODE_ENABLE_TODO_TOOLS"] = json!("1");
    }
    let mode = mode.map(|mode| request(START_MODE, json!({ "subtype": "set_permission_mode", "mode": mode })));
    let mut initialize = initialize();
    if let Some(directory) = trusted {
        initialize["workspaceTrust"] = json!({ "accepted": true, "directory": directory });
    }
    [
        request(INITIALIZE, initialize),
        encode(&Command::Ask(Ask::Context)),
        encode(&Command::Ask(Ask::Settings)),
        encode(&Command::Ask(Ask::Usage)),
        // Claude Code leaves a thinking block's text empty unless it is asked for a summary of it. Without
        // `max_thinking_tokens` the thinking budget stays as it was.
        request(THINKING, json!({ "subtype": "set_max_thinking_tokens", "thinking_display": "summarized" })),
        // A terminal's Claude Code keeps them for /rewind by itself; with -p it answers "File rewinding is not
        // enabled." unless this variable is set, which its flag settings do as well as the environment.
        request(CHECKPOINTS, json!({ "subtype": "apply_flag_settings", "settings": { "env": env } })),
        // Claude Code's plugins show their status lines, toasts and panes to the chat as a surface of their own.
        crate::mods::attach(),
        // Messages other sessions send this chat that Claude Code holds back wait for you, not for a deadline.
        crate::held::opening(),
    ]
    .into_iter()
    .chain(mode)
    .collect()
}

/// The answer to the callback `request` about a call: let through when `allowed`, or nothing said of it.
pub(crate) fn answer_callback(request: &str, allowed: bool) -> String {
    let response = if allowed { json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "allow", "permissionDecisionReason": "You allowed this call in Wings" } }) } else { json!({}) };
    answer_line(request, response)
}

/// Claude Code's answer to the question `request`.
fn answer_line(request: &str, response: Value) -> String {
    line(&json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request, "response": response } }))
}

pub(super) fn line(message: &Value) -> String {
    format!("{message}\n")
}

/// Marks the user message `message` as text you didn't write, when it is: `isSynthetic` has Claude Code count it as not
/// yours, and `client_composed` has it deliver text that starts with `/` as written instead of running it as a command
/// (Agent SDK docs, `SDKUserMessage`).
pub(super) fn relay(message: &mut Value, relayed: bool) {
    if relayed {
        message["isSynthetic"] = json!(true);
        message["client_composed"] = json!(true);
    }
}

/// The line for the request `asked` of the chat's, answered under `id`.
pub(crate) fn ask(id: &str, asked: Request) -> String {
    encode(&Command::Request { id: id.to_owned(), request: asked })
}

/// The line for a request to the plugins' surface, answered under `id`.
pub(crate) fn ui(id: &str, ui: Ui) -> String {
    encode(&Command::Ui { id: id.to_owned(), ui })
}

/// The line that answers the agent's question `request` with `response`.
pub(crate) fn answer(request: &str, response: Value) -> String {
    encode(&Command::Answer { request: request.to_owned(), response })
}

/// The line that has the agent run `command` in the chat's folder.
pub(crate) fn shell(command: &str) -> String {
    encode(&Command::Shell { command: command.to_owned() })
}

pub(crate) fn cancel(uuid: &str, n: u32) -> String {
    encode(&Command::Cancel { uuid: uuid.to_owned(), n })
}

/// A uuid (version 4 in shape, which the protocol wants) made from the time in milliseconds and a number.
pub(super) fn uuid(stamp: u64, n: u32) -> String {
    format!("{:08x}-{:04x}-4000-8000-{:012x}", (stamp >> 16) as u32, stamp & 0xffff, n)
}

/// A request of the chat's to Claude Code, answered under `id`.
fn request(id: &str, request: Value) -> String {
    line(&json!({ "type": "control_request", "request_id": id, "request": request }))
}
