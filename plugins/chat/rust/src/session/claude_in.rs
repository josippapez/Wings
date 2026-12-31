//! Reading Claude Code: the lines `claude -p --output-format stream-json` prints, and the entries of a transcript read
//! back, into the session the chat shows.

use super::*;
use event::Block;

impl Session {
    /// Takes in one line Claude Code printed, and says what it changed that the chat acts on, with what built up since the
    /// line before (`Heard`).
    pub fn hear(&mut self, line: &Value) -> Heard {
        let before = self.id.clone();
        let was_working = self.working;
        let limit_before = self.limit.kept(&self.limits);
        self.take_in(line);
        let said = Heard::of_line(line, self.now);
        Heard {
            named: self.id.clone().filter(|id| Some(id) != before.as_ref()),
            ended: was_working && !self.working,
            limit_changed: self.limit.kept(&self.limits) != limit_before,
            usage_answered: std::mem::take(&mut self.usage_heard),
            files: std::mem::take(&mut self.files_touched) || said.files,
            restored: self.restored.take(),
            take_back_again: std::mem::take(&mut self.take_back_again),
            cleared: std::mem::take(&mut self.cleared),
            moved: self.moved.take(),
            alerts: std::mem::take(&mut self.alerts),
            ..said
        }
    }

    /// Takes in one line Claude Code printed, or one transcript entry, leaving what the chat acts on for the next `hear`:
    /// a transcript read back is no news.
    pub fn take_in(&mut self, line: &Value) {
        if let Some(id) = line["session_id"].as_str().filter(|id| self.announced.as_deref() != Some(*id)) {
            self.announced = Some(id.to_owned());
        }
        self.agents.learn(line);
        self.flows.heard(line);
        crate::pass::heard(self, line);
        // A subagent's edits count for the turn that started it.
        self.edits.heard(line, self.items.len());
        // A subagent's own messages are kept apart, under the tool call that started it, and stay out of the conversation.
        if !line["parent_tool_use_id"].is_null() {
            if let Some(parent) = line["parent_tool_use_id"].as_str() {
                let now = self.now;
                let sub = self.subagents.entry(parent.to_owned()).or_default();
                (sub.now, sub.last) = (now, now);
                if sub.started == 0 {
                    sub.started = now;
                }
                let first = sub.items.len();
                sub.hear_own(line);
                for block in line["message"]["content"].as_array().into_iter().flatten() {
                    if let Some(ended) = block["tool_use_id"].as_str() {
                        self.printing.remove(ended);
                    }
                }
                // A call of its own that auto mode blocked, run again, was retried without you.
                if self.blocked.iter().any(|blocked| blocked.waits() && blocked.helper.as_deref() == Some(parent)) {
                    for item in sub.items.get(first..).unwrap_or_default() {
                        if let Item::Tool(tool) = item {
                            crate::blocked::retried(&mut self.blocked, &sub.refusals, Some(parent), tool);
                        }
                    }
                }
                let extra = sub.items.len().saturating_sub(SUBAGENT_KEPT);
                sub.items.drain(..extra);
            }
            self.list_subagent_blocks(line["parent_tool_use_id"].as_str());
            return;
        }
        // What the line says is read once, for the session and for its frames: reading it again would keep its pictures
        // for Wings twice.
        let events = events(line, &mut self.blocks);
        #[cfg(test)]
        let start = self.items.len();
        #[cfg(any(feature = "chat", test))]
        {
            // What was made outside a line (a stray item a test put in) is no row of this one.
            self.conversation.take_made();
            let (frames, _) = self.frames.opening(line);
            self.tell(frames);
        }
        (self.hearing, self.low) = (true, None);
        let first = self.items.len();
        self.hear_events(line, events);
        self.hearing = false;
        // A transcript's line says when it was written; a live one is written now.
        #[cfg(any(feature = "chat", test))]
        if self.checklist.take_changed() {
            let written = line["timestamp"].as_str().and_then(wings_plugin::format::parse_time);
            self.checklist.time(&self.conversation.tasks, written.map_or(self.now, |ms| ms as u64));
        }
        // A call auto mode blocked, run again (an agent retries one the classifier couldn't judge), was retried without you.
        if self.blocked.iter().any(crate::blocked::Blocked::waits) {
            for item in self.items.get(first..).unwrap_or_default() {
                if let Item::Tool(tool) = item {
                    crate::blocked::retried(&mut self.blocked, &self.refusals, None, tool);
                }
            }
            self.settle_ended_helpers();
        }
        // A call's line said again is in the frame of its output, which the same line brings after it.
        self.retitled.clear();
        // The rows a mod places follow a message by its uuid.
        self.mods.note_message(line, self.items.len());
        #[cfg(test)]
        {
            self.check_requests(line);
            self.check_rows(line, start);
        }
    }

    /// Takes in the entries of a transcript read back, closing each turn in them that ended with Claude's answer as a live
    /// turn ends, with a result line timed from your message to the answer: a transcript keeps no result, so no turn of a
    /// chat read back had its "Worked for" line, and none folded. A turn you stopped stays open. The last turn, which may
    /// still be under way, is left to the caller: returned when it ended with an answer, for `end_read_turn`.
    pub fn take_in_read(&mut self, entries: &[Value]) -> Option<ReadTurn> {
        let mut turn = self.read_on.take();
        for entry in entries {
            if entry["isSidechain"] == true {
                self.take_in(entry);
                continue;
            }
            // Of what a transcript keeps about the session itself, only what your slash commands printed is read back.
            if entry["type"] == "system" && entry["subtype"] != "local_command" {
                continue;
            }
            let at = entry["timestamp"].as_str().and_then(wings_plugin::format::parse_time);
            // A message that came while Claude worked is part of that turn. Once Claude has answered, it starts one.
            let queued = entry["type"] == "attachment" && entry["attachment"]["type"] == "queued_command";
            if opens_turn(entry) || (queued && turn.as_ref().is_some_and(|turn| turn.answered)) {
                if let Some(ended) = turn.take().filter(|turn| turn.answered) {
                    self.end_read_turn(ended);
                }
                turn = at.map(|at| ReadTurn { from: at, to: at, answered: false });
            } else if let Some(turn) = turn.as_mut().filter(|_| in_turn(entry)) {
                turn.to = at.unwrap_or(turn.to);
                turn.answered = answers_turn(entry);
            }
            self.take_in(entry);
        }
        self.read_on = turn.filter(|turn| !turn.answered);
        turn.filter(|turn| turn.answered)
    }

    /// Takes in what the Claude Code before wrote after the transcript was read back (`read_back`), as one still ending
    /// does while the chat starts it again: of the newest `entries`, those after the last one read, up to the first the
    /// new Claude Code said (`heard`, the uuids of its lines) or read of the chat.
    pub fn take_in_missed(&mut self, entries: &[Value], heard: &[String]) {
        let Some(at) = self.read_to.as_ref().and_then(|last| entries.iter().rposition(|entry| entry["uuid"] == last.as_str())) else {
            return;
        };
        let new = |entry: &&Value| !entry["uuid"].as_str().is_some_and(|uuid| heard.iter().any(|heard| heard == uuid) || self.prompts.iter().any(|prompt| prompt.uuid == uuid));
        let missed: Vec<Value> = entries[at + 1..].iter().take_while(new).cloned().collect();
        self.keep_read(&missed);
        if let Some(last) = self.take_in_read(&missed) {
            self.end_read_turn(last);
        }
        self.stop_replayed();
    }

    /// Closes a turn read back that ended with Claude's answer (`take_in_read`), as its result line would have.
    pub fn end_read_turn(&mut self, turn: ReadTurn) {
        let took = (turn.to - turn.from).max(0.0).round();
        self.take_in(&json!({ "type": "result", "subtype": "success", "is_error": false, "duration_ms": took, "num_turns": 1, "result": "" }));
    }

    /// Every card the session keeps waiting has its request open in the conversation the cards draw from, and every
    /// request open there has its card: a card the conversation lacked wouldn't be drawn, and the turn would wait on it.
    #[cfg(test)]
    pub(crate) fn check_requests(&self, line: &Value) {
        let mut waiting: Vec<&str> = self.items.iter().filter_map(|item| if let Item::Ask(Ask { request, answer: None, .. }) = item { Some(request.as_str()) } else { None }).collect();
        waiting.extend(self.ops.elicitations.iter().map(|asked| asked.request.as_str()));
        let mut open: Vec<&str> = self.conversation.requests.iter().map(|request| request.id.as_str()).collect();
        (waiting.sort(), open.sort());
        assert_eq!(waiting, open, "the cards waiting and the requests open differ after {line}");
    }

    /// Lists the blocks the subagent that call `parent` started hit, read from its failed results, in Recently blocked
    /// (`blocked.rs`). The block's own `permission_denied` line does it first when Claude Code prints one; the same call is
    /// kept once.
    pub(super) fn list_subagent_blocks(&mut self, parent: Option<&str>) {
        let Some((parent, sub)) = parent.and_then(|parent| Some((parent, self.subagents.get(parent)?))) else {
            return;
        };
        let name = self.items.iter().find_map(|item| match item {
            Item::Tool(tool) if tool.id == parent => Some(tool.summary.as_str()),
            _ => None,
        });
        let found: Vec<_> = sub
            .refusals
            .iter()
            .filter(|refusal| refusal.kind == crate::refused::Kind::Blocked && !self.blocked.iter().any(|kept| kept.tool_id == refusal.tool_id))
            .filter_map(|refusal| {
                let tool = sub.items.iter().find_map(|item| match item {
                    Item::Tool(tool) if tool.id == refusal.tool_id => Some(tool),
                    _ => None,
                })?;
                Some(crate::blocked::of_subagent(&format!("Auto mode blocked {}: {}", refusal.tool, refusal.reason), tool, name.unwrap_or_default(), self.now).of_helper(parent))
            })
            .collect();
        for blocked in found {
            crate::blocked::keep(self, blocked);
        }
    }

    /// Settles what the helpers that have ended left waiting (`blocked::helper_ended`).
    fn settle_ended_helpers(&mut self) {
        let mut helpers: Vec<String> = self.blocked.iter().filter(|blocked| blocked.waits()).filter_map(|blocked| blocked.helper.clone()).collect();
        helpers.dedup();
        for helper in helpers {
            let ended = match self.tasks.iter().find(|task| task.call == helper) {
                Some(task) => task.ended.is_some(),
                None => self.items.iter().any(|item| matches!(item, Item::Tool(tool) if tool.id == helper && !self.runs(tool))),
            };
            if let Some(sub) = self.subagents.get(&helper).filter(|_| ended) {
                crate::blocked::helper_ended(&mut self.blocked, &sub.refusals, &helper);
            }
        }
    }

    pub(super) fn hear_own(&mut self, line: &Value) {
        let events = events(line, &mut self.blocks);
        self.hear_events(line, events);
    }

    /// Takes in one of its own lines, whose `events` were read from it.
    fn hear_events(&mut self, line: &Value, events: Vec<Event>) {
        // Every turn starts with this status, also one a finished background task starts by itself, and Claude Code prints
        // none outside a turn. Its `init` line comes with it, but the chat's own scenes print that one to start a session.
        if line["type"] == "system" && line["subtype"] == "status" && line["status"] == "requesting" {
            self.turn_open = true;
            self.settle();
        }
        let from = self.items.len();
        self.limit.heard(line);
        self.naming.heard(line);
        if notices::hear(self, line) {
            return self.paired(from);
        }
        let mut logged = None;
        if self.mods.hear(line, self.now, &mut logged) {
            // A plugin's log line is a notice in the conversation, which Claude doesn't read.
            self.items.extend(logged.map(Item::Notice));
            let said = self.show_raised();
            self.alerts.extend(said);
            return self.paired(from);
        }
        self.paired(from);
        for event in events {
            let event = self.from_elsewhere(event);
            let from = self.items.len();
            // Each part's frames go in with the rows the session makes of it, so the two pair part by part. The session
            // reads it first: what it sends along the way (a queued message read) comes before the part's own rows.
            #[cfg(any(feature = "chat", test))]
            let mut said = if self.hearing { self.frames.said(&event, self.now) } else { Vec::new() };
            self.apply(event);
            #[cfg(any(feature = "chat", test))]
            {
                use wings_plugin::session_provider::{Event as Said, ItemBody};
                let spend = self.turn_spend.take();
                for event in &mut said {
                    match event {
                        Said::TurnDone { spend: spent, .. } => *spent = spend.clone(),
                        Said::ItemUpdated(item) => {
                            if let (ItemBody::Tool { title, .. }, Some((_, said))) = (&mut item.body, self.retitled.iter().find(|(id, _)| *id == item.id)) {
                                title.clone_from(said);
                            }
                        }
                        _ => {}
                    }
                }
                // Numbered after what the session told while it read the part.
                let frames = self.frames.made(said);
                self.tell(frames);
            }
            self.paired(from);
        }
    }

    /// What Claude Code read of yours that this chat didn't send (`--replay-user-messages` echoes every message it reads),
    /// like one from your phone, is your message as a transcript gives it: the same event, so the rows and the frames
    /// make it the way they make that. An echo of one the chat sent or queued is the one already shown.
    fn from_elsewhere<'a>(&self, event: Event<'a>) -> Event<'a> {
        static NO_RESULT: Value = Value::Null;
        let Event::Echo { uuid, content, yours: true } = &event else {
            return event;
        };
        // What Claude Code echoes that isn't a message (a command's output, a notice) stays as it was: dropped.
        let texts: Vec<&str> = match content {
            Value::String(text) => vec![text.as_str()],
            _ => content.as_array().into_iter().flatten().filter_map(|block| block["text"].as_str().filter(|_| block["type"] == "text")).collect(),
        };
        let shell = !texts.iter().all(|text| claude_code_parse::said_or_finished(text).iter().all(|said| matches!(said, claude_code_parse::Said::User(_))));
        let known = uuid.is_empty() || self.queued.iter().any(|queued| queued.uuid == *uuid) || self.prompts.iter().any(|prompt| prompt.uuid == *uuid);
        if shell || known {
            return event;
        }
        Event::UserMessage { content: std::borrow::Cow::Borrowed(content), uuid: Some(uuid.clone()), parent: None, result: &NO_RESULT, replayed: false }
    }

    /// Pairs the rows of one of the session's own lines from `from` on with the entries its frames made.
    fn paired(&mut self, from: usize) {
        #[cfg(any(feature = "chat", test))]
        if self.hearing {
            self.pair(from);
        }
        #[cfg(not(any(feature = "chat", test)))]
        let _ = from;
    }

    /// Shows what an agent told the chat.
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::Started { id, model, mode, per_token, effort_rewrites_cache } => {
                self.id = id;
                // It names the model in full (`claude-opus-5-5`), which more than one choice stands for: the one picked, or
                // your settings', stays shown while it is that model.
                if self.current_model().map(|model| model.resolved.as_str()) != model.as_deref() {
                    self.model = model;
                }
                self.mode = mode.or(self.mode.take());
                self.meter.per_token = per_token;
                if let Some(rewrites) = effort_rewrites_cache {
                    self.effort_rewrites_cache = rewrites;
                }
            }
            // One you gave it with /rename wins over the one Claude Code made up.
            Event::Title { text, chosen } => {
                if chosen {
                    self.title = Some(text);
                    self.titled = true;
                } else if !self.titled {
                    self.title = Some(text);
                }
            }
            Event::Suggestion(text) => self.suggestion = text,
            Event::Limits(windows) => {
                for Window { label, used, resets } in windows {
                    self.set_limit(label, used, resets);
                }
            }
            Event::Thinking { tokens } => self.meter.thinking(tokens),
            Event::State(state) => self.changed(&state),
            Event::Lifecycle { uuid, state, scheduled } => {
                // A round of a /loop or a scheduled task starts with no message of yours.
                if state == "started" && scheduled {
                    self.items.push(Item::Divider(format!("Scheduled run · {}", wings_plugin::format::clock(self.now as f64))));
                }
                match state.as_str() {
                    "queued" | "started" if !self.lifecycle.iter().any(|known| *known == uuid) => self.lifecycle.push(uuid),
                    "completed" | "cancelled" => self.lifecycle.retain(|known| *known != uuid),
                    _ => {}
                }
                self.settle();
            }
            Event::Tasks(live) => self.tasks_now(&live),
            Event::Cancelled { request } => {
                if let Some(ask) = self.pending(&request) {
                    ask.answer = Some(false);
                }
                self.withdraw_elicitation(&request);
                self.withdraw_refusal(&request);
                self.withdraw_dialog(&request);
            }
            Event::Permission(Permission { request, call, agent, tool, input, rules, reason, caution, waits }) => {
                let helper = self.helper_of(agent.as_deref(), call.as_deref());
                if waits && !std::mem::replace(&mut self.asked_you, true) {
                    self.alerts.push((format!("Claude needs you: {tool}"), summary(&tool, &input)));
                }
                let detail = ask_detail(&tool, &input);
                // The time it waited for you is not the time it ran.
                if let Some(call) = &call {
                    self.called.remove(call);
                }
                if tool == "ExitPlanMode" {
                    self.plans.asked(&request, call.as_deref(), &input);
                }
                self.items.push(Item::Ask(Ask {
                    request,
                    summary: summary(&tool, &input),
                    detail: cut(&detail, ASK_KEPT),
                    cut_short: detail.len() > ASK_KEPT,
                    reason,
                    caution,
                    suggestions: rules,
                    tool,
                    input,
                    preview: Default::default(),
                    asked: self.now,
                    answer: None,
                    helper,
                    waits,
                }));
            }
            Event::Elicitation(asked) => {
                if !std::mem::replace(&mut self.asked_you, true) {
                    self.alerts.push((format!("{} asks you", asked.server), cut(&asked.message, SUMMARY_KEPT)));
                }
                self.ops.elicitations.push(asked);
            }
            Event::Refusal(asked) => {
                if !std::mem::replace(&mut self.asked_you, true) {
                    self.alerts.push((asked.title(), cut(&asked.guidance, SUMMARY_KEPT)));
                }
                self.ops.refusals.push(asked);
            }
            Event::Consent(asked) => self.ask_consent(asked),
            Event::Fallback(asked) => self.ask_fallback(asked),
            Event::TurnDone { failed, said, retryable, credential_ends, answered, usage, cost_total, took_ms } => {
                self.status = None;
                self.writing = None;
                self.retryable = false;
                if let Some(ends) = credential_ends {
                    self.login_ends = Some(ends);
                }
                // With `session_state_changed` its `idle` ends the turn, else the result does. The messages it answered are
                // done, whether or not their `completed` line comes.
                self.turn_open = self.reports_state && self.turn_open;
                self.lifecycle.retain(|known| !answered.iter().any(|uuid| uuid == known));
                self.settle();
                self.live.clear();
                // The turn's own spend: its usage as the result says it, else what its messages added up to, and its share of
                // the session's running cost.
                let counted = self.meter.end_turn();
                let mut spend = Some(Spend::of(usage)).filter(|spend| spend.output > 0).unwrap_or(counted);
                spend.cost = cost_total.map(|total| total - self.cost).filter(|cost| *cost > 0.0);
                self.turn_spend = Some(wings_plugin::session_provider::TurnSpend { input: spend.input, output: spend.output, cache_read: spend.cache_read, cache_write: spend.cache_write, cost: spend.cost });
                self.cost = cost_total.unwrap_or(self.cost);
                // A stopped turn ends as an error, with Claude Code's diagnostics as its text.
                if std::mem::take(&mut self.stopping) {
                    self.items.push(Item::Stopped);
                } else if failed {
                    let said = said.filter(|s| !s.is_empty()).unwrap_or_else(|| "The turn ended with an error.".into());
                    // Claude Code also writes some errors, like a hit limit, as its reply: shown once, as the error.
                    if matches!(self.items.last(), Some(Item::Text(text)) if text.trim() == said.trim()) {
                        self.items.pop();
                        self.drawn.remove_row(self.items.len());
                        self.low = Some(self.low.map_or(self.items.len(), |low| low.min(self.items.len())));
                    }
                    self.items.push(Item::Error(said));
                    self.retryable = retryable;
                } else if let Some(ms) = took_ms {
                    // As Claude Code timed the turn. A result of no turns, like one for a background task answered along
                    // with another, did no work of its own.
                    self.items.push(Item::Worked(ms as u64, spend));
                }
                // A question in the next turn tells you again. "Finished" waits for the next turn's own output: a
                // turn can end with more than one result line.
                self.asked_you = false;
            }
            Event::Models(models) => self.models = models,
            Event::Commands(commands) => self.commands = commands,
            Event::LimitsRead(windows) => {
                self.limits_answered = true;
                self.usage_heard = true;
                for Window { label, used, resets } in windows {
                    self.set_limit(label, used, resets);
                }
            }
            Event::UsageView(answer) => {
                self.usage_heard = true;
                match answer {
                    Ok((usage, windows)) => {
                        self.view_error = usage.is_none().then(|| "Claude Code's answer had no usage in it.".to_owned());
                        self.usage_view = usage;
                        // The panel beside the dialog shows the same fresh numbers.
                        for Window { label, used, resets } in windows {
                            self.set_limit(label, used, resets);
                        }
                    }
                    Err(why) => self.view_error = Some(why),
                }
            }
            Event::ContextView(Ok(detail)) => {
                // The side panel's meter follows what the dialog says, so the two never disagree.
                if let Some(detail) = &detail {
                    self.context = Some((detail.used, detail.most));
                }
                self.view_error = detail.is_none().then(|| "Claude Code's answer had no context in it.".to_owned());
                self.context_view = detail;
            }
            Event::ContextView(Err(why)) => self.view_error = Some(why),
            Event::ContextRead { used, most } => self.context = Some((used, most)),
            Event::RevertCheck { uuid, check } => {
                if let Some(rewind) = self.rewind.as_mut().filter(|rewind| rewind.uuid == uuid) {
                    rewind.check = Some(check);
                }
            }
            Event::Reverted { what: Revert::Conversation, busy: true, .. } if self.take_back_later() => {}
            Event::Reverted { what, failed, target, prefill, .. } => {
                // The chat asks git again after a restore of the code, whether or not it went through.
                self.files_touched |= what == Revert::Files;
                self.reverted(what, failed, target, prefill);
            }
            Event::Renamed { request, failed } => self.naming.renamed(request, failed, &mut self.title, &mut self.titled, &mut self.items),
            Event::Extension { id, response } => self.extension(&id, response),
            Event::BlockStarted(block) => {
                self.status = None;
                self.writing = match &block {
                    Block::Tool(name) => Some(Writing { tool: name.clone(), ..Default::default() }),
                    _ => None,
                };
                self.thinking = block == Block::Thinking;
                if self.thinking {
                    self.thought_since = self.now;
                }
                if block == Block::Text {
                    self.live.clear();
                }
            }
            Event::BlockStopped => {
                self.thinking = false;
                self.writing = None;
            }
            Event::ToolInput(part) => {
                if let Some(writing) = &mut self.writing {
                    writing.push(&part);
                }
            }
            // The request has gone out; the message's usage so far follows in `UsageUpdate`. The prompt cache's clock it
            // restarts is the frames' (`Frames::cache`).
            Event::RequestSent { id, usage } => self.meter.message(id.as_deref(), usage),
            Event::UsageUpdate(usage) => self.meter.update(usage),
            Event::TextDelta(text) => self.live.push_str(&text),
            Event::Assistant { id, model, usage, .. } => {
                self.suggestion = None;
                self.status = None;
                self.meter.message(id.as_deref(), usage);
                if let Some(model) = model {
                    self.reported_model = Some(model);
                }
                // What the window holds now: everything sent in, cached or not, and what came out.
                let used: u64 = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"].iter().filter_map(|key| usage[*key].as_u64()).sum();
                if let Some((_, most)) = self.context.filter(|_| used > 0) {
                    self.context = Some((used, most));
                }
            }
            Event::Said { text, at, .. } => {
                self.live.clear();
                if !text.is_empty() {
                    self.artifacts.said(&text, self.items.len());
                    self.push_done(Item::Text(text), at);
                }
            }
            Event::Thought { text, took, .. } => {
                if !text.is_empty() {
                    let took = took.unwrap_or(if self.thought_since > 0 { self.now.saturating_sub(self.thought_since) } else { 0 });
                    self.items.push(Item::Thought(cut(&text, OUTPUT_KEPT), took));
                }
                self.thought_since = 0;
            }
            Event::ToolStarted { id, name, input, at } => {
                self.track(&name, &id, input);
                self.artifacts.called(&name, &id, input, self.items.len(), at.map(|at| at as u64).or((self.now > 0).then_some(self.now)));
                self.mods.tool_called(&id, input);
                // A command in the background answers at once, so what it took is not when its answer came.
                if let (Some(at), false) = (at, input["run_in_background"] == true) {
                    self.called.insert(id.clone(), at);
                }
                // A subagent's report to its caller is its last word: whole, as a reply, where a call's one-line
                // summary cut it to 200 characters.
                if name == HANDBACK
                    && let Some(report) = input["message"].as_str().map(str::trim).filter(|report| !report.is_empty())
                {
                    self.push_done(Item::Text(report.to_owned()), at);
                    return;
                }
                self.items.push(Item::Tool(Tool { id, summary: summary(&name, input), detail: detail(&name, input), input: input_of(&name, input), name, output: None, images: Vec::new() }));
            }
            Event::Pictures { pictures, .. } => self.items.push(Item::Images(pictures)),
            Event::ToolOutput { id, output, images, failed, at } => self.tool_output(&id, &output, images, failed, at),
            Event::UserMessage { content, uuid, parent, result, replayed } => {
                // In a transcript, an entry that follows what one of your messages followed took its place: the
                // conversation was rewound to before that message, which Claude Code leaves in the file.
                let replaced = parent.as_deref().and_then(|parent| self.prompts.iter().find(|prompt| prompt.parent.as_deref() == Some(parent))).map(|prompt| prompt.at);
                if let Some(at) = replaced {
                    self.cut(at);
                }
                let first = self.items.len();
                self.mods.tool_answered(&content, result, replayed);
                self.user(&content);
                crate::scheduled::answered(self, &content, result, replayed);
                self.served_skill(&content, result);
                self.moved_by(&content, result);
                let said = (first..self.items.len()).find(|at| matches!(self.items[*at], Item::User(_) | Item::UserImages(..)));
                if let (Some(at), Some(uuid)) = (said, uuid) {
                    self.prompts.push(Prompt { at, uuid, parent });
                }
            }
            Event::Attached { content, .. } => self.user(content),
            // Claude Code echoes each message of yours it reads when it runs with `--replay-user-messages`. The ones sent
            // while it was idle are on the page already. What a `!` command printed waits for your next message and shows
            // as one shell row.
            Event::Echo { uuid, content, .. } => match content.as_str() {
                Some(text) if self.shell.heard(text) => {
                    self.shell_row(text);
                }
                _ => self.echoed(&uuid),
            },
            Event::Relayed { from, said, .. } => self.items.push(Item::Note(from, said)),
            Event::HandedBack { from, name, text, note, call, at } => self.handed_back(from, name, text, note, call, at),
            Event::Compacted { .. } => self.items.push(Item::Divider(notices::compacted(None, None, None))),
            Event::Failure(said) => self.items.push(Item::Error(said)),
            // After a rewind Claude Code leaves the dropped entries in the transcript and says what it cut after them.
            Event::Rewound { uuid } => {
                let cut = self.prompts.iter().find(|prompt| prompt.uuid == uuid).map(|prompt| prompt.at);
                if let Some(at) = cut {
                    self.cut(at);
                }
            }
            Event::TaskStarted { task, call } => {
                if let Some(call) = &call {
                    let helper = self.subagents.iter().find(|(_, sub)| sub.runs_command(call)).map(|(helper, _)| helper.clone());
                    if helper.is_some() || self.runs_command(call) {
                        self.printing.insert(call.clone(), Printing { task: task.clone(), helper, output: None, asked: false });
                    }
                }
                // Waking an agent with SendMessage starts it again under that message's call: the first call is its row's.
                // After a restart only the transcript knows that call.
                let first = self.agents.call_of(&task).map(str::to_owned);
                // Started under a call other than its first: woken by SendMessage. Under its first call it's a foreground
                // agent, which its own tool row tracks.
                let woken = first.is_some() && call.is_some() && call != first;
                let call = first.clone().or(call).unwrap_or_default();
                if let Some(known) = self.tasks.iter_mut().find(|known| known.id == task && known.call.is_empty()) {
                    known.call = call;
                } else if let Some(first) = first.filter(|_| woken && !self.tasks.iter().any(|known| known.id == task)) {
                    // An agent a restart left no task for, woken by SendMessage: its row is its first call's, whether or not
                    // Claude Code lists it among the live tasks before or after this line.
                    let description = self.items.iter().find_map(|item| match item {
                        Item::Tool(tool) if tool.id == first => Some(tool.summary.clone()),
                        _ => None,
                    });
                    self.tasks.push(Task { id: task, kind: "local_agent".into(), description: description.unwrap_or_default(), call: first, started: self.now, ended: None, ended_at: 0, stopping: false, output: None, error: None, ambient: false });
                }
            }
            Event::TaskProgress { task, call, progress } => {
                // A resumed agent's progress comes under the call that woke it, but its row is under the call that started it.
                let first = self.tasks.iter().find(|known| task.as_deref() == Some(known.id.as_str())).map(|known| known.call.clone()).filter(|call| !call.is_empty());
                if let Some(call) = first.or(call) {
                    self.meter.progress(&call, progress);
                }
            }
            // A task's end, from its update and its notice, whichever comes first.
            Event::TaskEnded { task, status } => {
                if let Some(task) = self.tasks.iter_mut().find(|known| known.id == task) {
                    task.ended = Some(status);
                    task.ended_at = self.now;
                    task.stopping = false;
                }
            }
            Event::TaskNotice { task, status, summary, report, call } => self.task_finished(&task, status, &summary, report, call.as_deref()),
        }
    }

    /// Claude Code's `session_state_changed`: `idle` is its own word that the turn, and what follows it, is over.
    pub(super) fn changed(&mut self, state: &str) {
        self.reports_state = true;
        match state {
            "idle" => {
                self.turn_open = false;
                self.lifecycle.clear();
            }
            "running" | "requires_action" => self.turn_open = true,
            _ => {}
        }
        self.settle();
    }

    /// Claude Code read the message `uuid`: from the queue into the conversation.
    pub(super) fn echoed(&mut self, uuid: &str) {
        if let Some(at) = self.queued.iter().position(|queued| queued.uuid == uuid) {
            let queued = self.queued.remove(at);
            self.read_queued(queued);
        }
    }

    /// The live set of background tasks, as `background_tasks_changed` gives it whole. One that left it has ended; one
    /// that ended and is back is a new run.
    pub(super) fn tasks_now(&mut self, live: &[LiveTask]) {
        for task in &mut self.tasks {
            let entry = live.iter().find(|entry| entry.id == task.id);
            let listed = entry.is_some();
            // `ambient` can change while the task lives.
            if let Some(entry) = entry {
                task.ambient = entry.ambient;
            }
            match (listed, task.ended.is_some()) {
                (false, false) => (task.ended, task.ended_at) = (Some("ended".into()), self.now),
                (true, true) => (task.ended, task.ended_at, task.started, task.output) = (None, 0, self.now, None),
                _ => continue,
            }
            task.stopping = false;
        }
        for entry in live {
            if self.tasks.iter().any(|task| task.id == entry.id) {
                continue;
            }
            // A page that takes Claude Code over hears no `task_started`: only the transcript knows an agent's call.
            let call = self.agents.call_of(&entry.id).unwrap_or_default().to_owned();
            self.tasks.push(Task { id: entry.id.clone(), kind: entry.kind.clone(), description: entry.description.clone(), call, started: entry.started.unwrap_or(self.now), ended: None, ended_at: 0, stopping: false, output: None, error: None, ambient: entry.ambient });
        }
    }

    /// The line for a background task's notice in the stream, with how long it ran, and a note for you when you are
    /// elsewhere. Only tasks heard of in the live set count: a command that ran in the foreground sends a notice too.
    pub(super) fn task_finished(&mut self, id: &str, status: String, summary: &str, report: bool, call: Option<&str>) {
        let Some(task) = self.tasks.iter().find(|task| task.id == id) else {
            return;
        };
        let report = if report || status != "completed" { summary } else { "" };
        let finished = Finished {
            task: task.id.clone(),
            call: call.unwrap_or(task.call.as_str()).to_owned(),
            kind: task_kind(&task.kind),
            description: task.description.clone(),
            status,
            took: Some(self.now.saturating_sub(task.started)).filter(|_| task.started > 0),
            report: cut(report, OUTPUT_KEPT),
        };
        self.items.push(Item::Finished(finished));
    }

    /// The hand-backs among transcript `entries`, which a chat reads at the end of a turn as Claude Code may print no line
    /// for one: each shows once, whatever number of times it is read.
    /// The names the transcript gives the session: Claude Code writes the one it makes up (`ai-title`) there and doesn't
    /// print it, so a live chat named its tab and its Agents row after the first message.
    pub fn hear_titles(&mut self, entries: &[Value]) {
        for entry in entries.iter().filter(|entry| matches!(entry["type"].as_str(), Some("ai-title" | "custom-title"))) {
            self.take_in(entry);
        }
    }

    pub fn hear_handbacks(&mut self, entries: &[Value]) {
        for entry in entries.iter().filter(|entry| entry["origin"]["handback"] == true || entry["attachment"]["origin"]["handback"] == true) {
            self.take_in(entry);
        }
    }

    /// A subagent's hand-back as an item of its own, once: the live line and the transcript's entry for the same call are one.
    pub(super) fn handed_back(&mut self, from: String, name: String, text: String, note: Option<String>, call: String, at: Option<f64>) {
        let key = if call.is_empty() { &text } else { &call };
        if self.reports_seen.iter().any(|seen| seen == key) {
            return;
        }
        self.reports_seen.push(key.to_owned());
        self.push_done(Item::Report(Report { from, name, text, note, call }), at);
    }

    /// Claude Code's answer to one of its own requests, which no neutral event stands for.
    fn extension(&mut self, id: &str, response: &Value) {
        let answer = &response["response"];
        if let Some(refused) = crate::remote::answered(&mut self.remote, id, response) {
            self.items.extend(refused.map(Item::Notice));
            return;
        }
        if self.plugins.answered(id, response)
            || self.ops.answered(id, response, &mut self.items)
            || crate::held::answered(self, id, response)
            || self.edits.answered(id, response, &self.prompts, &mut self.items)
            || self.answered_task(id, response)
            || self.setup.answered(id, response)
            || self.skills.answered(id, response)
            || self.plans.answered(id, response)
            || self.cmds.answered(id, response)
            || self.mods.answered(id, response)
            || self.naming.answered(id, response)
        {
            return;
        }
        match id {
            INITIALIZE => {
                self.options.initialized(answer);
                self.mode = answer["current_permission_mode"].as_str().map(str::to_owned).or(self.mode.take());
            }
            // It is answered after `initialize` and the init line, which still say the mode Claude Code started in.
            START_MODE if response["subtype"] == "success" => self.mode = self.start_mode.clone().or(self.mode.take()),
            // Your settings, merged as Claude Code reads them: the model and effort the chat shows until you pick
            // others, as a terminal's Claude starts on them.
            SETTINGS => {
                let settings = &answer["effective"];
                if self.model.is_none() {
                    self.model = settings["model"].as_str().map(str::to_owned);
                }
                self.default_effort = settings["effortLevel"].as_str().map(str::to_owned);
                self.options.applied(&answer["applied"]);
                self.model_efforts = settings["modelSettings"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(model, set)| Some((model.clone(), set["effortLevel"].as_str()?.to_owned())))
                    .collect();
                let applied = &answer["applied"];
                if let Some(model) = applied["model"].as_str() {
                    let effort = applied["effort"].as_str().map(str::to_owned);
                    let set_somewhere = self.effort.is_some() || self.default_effort.is_some() || self.model_efforts.iter().any(|(name, _)| name == model);
                    if let (Some(effort), false) = (&effort, set_somewhere) {
                        self.model_defaults.retain(|(name, _)| name != model);
                        self.model_defaults.push((model.to_owned(), effort.clone()));
                    }
                    self.applied_effort = Some((model.to_owned(), effort));
                }
            }
            _ => {}
        }
    }

    /// What the call `id` printed.
    fn tool_output(&mut self, id: &str, output: &str, shots: Vec<String>, failed: bool, at: Option<f64>) {
        let now = self.items.len();
        let tool = self.items.iter_mut().rev().find_map(|item| match item {
            Item::Tool(tool) if tool.id == id => Some(tool),
            _ => None,
        });
        let mut refusal = None;
        if let Some(tool) = tool {
            tool.output = Some((cut(output, OUTPUT_KEPT), failed));
            self.printing.remove(id);
            if !failed {
                self.artifacts.answered(&tool.name, id, output, now, at.map(|at| at as u64).or((self.now > 0).then_some(self.now)));
            }
            refusal = failed.then(|| crate::refused::of(tool, output)).flatten();
            if let (Some(end), Some(start)) = (at, self.called.remove(id)) {
                self.ran.insert(id.to_owned(), (end - start).max(0.0) as u64);
            }
            tool.images = shots;
            self.files_touched |= matches!(tool.name.as_str(), "Edit" | "MultiEdit" | "Write" | "NotebookEdit" | "Bash" | "PowerShell") || is_subagent_tool(&tool.name);
        }
        if let Some(refusal) = refusal {
            crate::refused::keep(self, refusal);
        }
        if let Some(at) = self.creating.iter().position(|(call, ..)| call == id) {
            let (_, text, active) = self.creating.remove(at);
            // "Task #3 created successfully: ..."
            let number = output.strip_prefix("Task #").and_then(|rest| rest.split_whitespace().next());
            if let (Some(number), false) = (number, failed) {
                self.todos.push(Todo { id: number.to_owned(), text, active, progress: Progress::Pending });
            }
        }
    }

    pub(super) fn user(&mut self, content: &Value) {
        if let Some(text) = content.as_str() {
            if self.shell_row(text) {
                return;
            }
            return self.items.extend(said_or_finished(text));
        }
        let first = self.items.len();
        let mut pictures: Vec<String> = Vec::new();
        for block in content.as_array().into_iter().flatten() {
            match block["type"].as_str().unwrap_or_default() {
                "image" => pictures.extend(images::of_block(block)),
                // What Claude Code writes in your name when a turn is stopped, which `Stopped` shows.
                "text" if block["text"].as_str().is_some_and(|text| text.starts_with("[Request interrupted by user")) => {}
                "text" => {
                    let text = block["text"].as_str().unwrap_or_default();
                    if !self.shell_row(text) {
                        self.items.extend(said_or_finished(text));
                    }
                }
                _ => {}
            }
        }
        if !pictures.is_empty() {
            // The pictures belong to the text of that message, else they are a message of their own.
            match self.items[first..].iter().position(|item| matches!(item, Item::User(_))) {
                Some(at) => {
                    if let Item::User(text) = &mut self.items[first + at] {
                        let text = std::mem::take(text);
                        self.items[first + at] = Item::UserImages(text, pictures);
                    }
                }
                None => self.insert_item(first, Item::UserImages(String::new(), pictures)),
            }
        }
    }

    /// Records one terminal row from a `!` command. Input starts its row and output completes it.
    pub(super) fn shell_row(&mut self, text: &str) -> bool {
        let text = text.trim();
        if !(text.starts_with("<bash-input>") || text.starts_with("<bash-stdout>")) {
            return false;
        }
        let inner = |name: &str| text.split_once(&format!("<{name}>"))?.1.split_once(&format!("</{name}>")).map(|(inside, _)| inside.trim());
        if let Some(command) = inner("bash-input") {
            let id = format!("shell-{}", self.items.len());
            self.items.push(Item::Shell(Tool {
                id,
                name: "Shell".into(),
                summary: format!("$ {command}"),
                output: None,
                detail: Detail::Plain,
                input: Input::default(),
                images: Vec::new(),
            }));
            return true;
        }
        let Some(stdout) = inner("bash-stdout") else {
            return false;
        };
        let stderr = inner("bash-stderr").unwrap_or_default();
        let code = inner("bash-exit-code").and_then(|code| code.parse::<i32>().ok()).unwrap_or_default();
        let failed = code != 0;
        // As a Bash call's output reads: the exit code first when it failed, then what it printed, unlabelled.
        let exit = failed.then(|| format!("Exit code {code}")).unwrap_or_default();
        let output = [exit.as_str(), stdout, stderr].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n");
        if let Some(at) = self.items.iter().rposition(|item| matches!(item, Item::Shell(Tool { output: None, .. }))) {
            if let Item::Shell(shell) = &mut self.items[at] {
                shell.output = Some((cut(output.trim_end(), OUTPUT_KEPT), failed));
            }
            self.said_again(at);
        }
        true
    }

    /// Keeps the checklist up with the calls that change it.
    pub(super) fn track(&mut self, tool: &str, id: &str, input: &Value) {
        self.scheduled.called(tool, id, input);
        let text = |key: &str| input[key].as_str().map(str::to_owned);
        match tool {
            "TodoWrite" => {
                if let Some(todos) = input["todos"].as_array() {
                    self.todos = todos
                        .iter()
                        .enumerate()
                        .filter_map(|(n, todo)| {
                            let content = todo["content"].as_str()?.to_owned();
                            Some(Todo {
                                id: (n + 1).to_string(),
                                active: todo["activeForm"].as_str().unwrap_or(&content).to_owned(),
                                text: content,
                                progress: progress(todo["status"].as_str().unwrap_or_default()),
                            })
                        })
                        .collect();
                }
            }
            "TaskCreate" => {
                if let Some(subject) = text("subject") {
                    let active = text("activeForm").unwrap_or_else(|| subject.clone());
                    self.creating.push((id.to_owned(), subject, active));
                }
            }
            "TaskUpdate" => {
                let task = input["taskId"].as_str().map(str::to_owned).or_else(|| input["taskId"].as_u64().map(|n| n.to_string()));
                let Some(at) = task.and_then(|task| self.todos.iter().position(|todo| todo.id == task)) else {
                    return;
                };
                if input["status"] == "deleted" {
                    self.todos.remove(at);
                    return;
                }
                let todo = &mut self.todos[at];
                if let Some(status) = input["status"].as_str() {
                    todo.progress = progress(status);
                }
                if let Some(subject) = text("subject") {
                    todo.text = subject;
                }
                if let Some(active) = text("activeForm") {
                    todo.active = active;
                }
            }
            "ExitPlanMode" => self.plans.seen(id, input),
            _ => {}
        }
    }

    /// The conversation or the code was restored, or `failed` with why it could not be: the rewind dialog goes on to its
    /// next request, or closes.
    fn reverted(&mut self, what: Revert, failed: Option<String>, target: Option<String>, prefill: Option<String>) {
        let id = match what {
            Revert::Files => REWIND_FILES,
            Revert::Conversation => REWIND_CONVERSATION,
        };
        let error = failed.map(|why| match what {
            Revert::Files => format!("Couldn't restore the code: {why}"),
            Revert::Conversation => format!("Couldn't restore the conversation: {why}"),
        });
        if what == Revert::Files && error.is_none() {
            if let Some(rewind) = &self.rewind {
                self.edits.mark_undone(&self.prompts, &rewind.uuid);
            }
        }
        if what == Revert::Conversation && error.is_none() {
            // Claude Code cut its conversation before the message, and gives its text back to send again.
            let target = target.as_deref().or(self.rewind.as_ref().map(|rewind| rewind.uuid.as_str()));
            let prompt = target.and_then(|target| self.prompts.iter().find(|prompt| prompt.uuid == target)).cloned();
            if let Some(prompt) = prompt {
                let said = match self.items.get(prompt.at) {
                    Some(Item::User(said) | Item::UserImages(said, _)) => said.clone(),
                    _ => String::new(),
                };
                self.restored = Some(prefill.unwrap_or(said));
                self.cut(prompt.at);
            }
        }
        let done = match self.rewind.as_mut() {
            Some(rewind) => {
                rewind.waiting.retain(|waiting| *waiting != id);
                rewind.error = error.or(rewind.error.take());
                rewind.waiting.is_empty() && rewind.error.is_none()
            }
            // The dialog was closed before the answer came, so a failure shows in the conversation.
            None => {
                self.items.extend(error.map(Item::Error));
                false
            }
        };
        if done {
            self.rewind = None;
        }
    }

    /// Claude Code's answer to a read or a stop of a background task. False for any other request.
    pub(super) fn answered_task(&mut self, id: &str, response: &Value) -> bool {
        let (task, read) = match (id.strip_prefix(TASK_OUTPUT), id.strip_prefix(TASK_STOP)) {
            (Some(task), _) => (task, true),
            (_, Some(task)) => (task, false),
            _ => return false,
        };
        let answer = &response["response"];
        // One that failed stays asked: Claude Code no longer has the task, and its result is on its way.
        if let Some(printing) = self.printing.values_mut().find(|printing| read && printing.task == task && response["subtype"] == "success") {
            printing.output = Some(output_of(answer));
            printing.asked = false;
        }
        let Some(task) = self.tasks.iter_mut().find(|known| known.id == task) else {
            return true;
        };
        if response["subtype"] != "success" {
            task.error = Some(response["error"].as_str().unwrap_or("Claude Code didn't answer.").to_owned());
            if !read {
                task.stopping = false;
            }
        } else if read {
            task.output = Some(output_of(answer));
        }
        true
    }
}

pub(super) use claude_code_parse::lines::{Blocks, events};
#[cfg(test)]
pub(crate) use claude_code_parse::lines::progress_of;

impl From<claude_code_parse::Said> for Item {
    fn from(said: claude_code_parse::Said) -> Item {
        use claude_code_parse::Said;
        match said {
            Said::User(text) => Item::User(text),
            Said::Notice(text) => Item::Notice(text),
            Said::Allowed(what, said) => Item::Allowed(what, said),
            Said::Note(title, text) => Item::Note(title, text),
            Said::Error(text) => Item::Error(text),
            Said::Finished(finished) => Item::Finished(finished),
        }
    }
}

/// `said`, but a background task's notices, which a transcript has as one of your messages, each become the line where the
/// task ended. A notice with no status, like a monitor's event, stays a note.
pub(super) fn said_or_finished(text: &str) -> Vec<Item> {
    claude_code_parse::said_or_finished(text).into_iter().map(Item::from).collect()
}

/// A turn of a transcript read back: from your message (`from`) to its last entry (`to`), in ms since the epoch, and whether
/// that entry is Claude's answer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReadTurn {
    pub from: f64,
    pub to: f64,
    pub answered: bool,
}

fn output_of(answer: &Value) -> Output {
    Output { text: answer["output"].as_str().unwrap_or_default().to_owned(), bytes: answer["total_bytes"].as_u64().unwrap_or(0), truncated: answer["truncated"] == true }
}

/// Whether a transcript entry is a message Claude answers in a turn of its own: yours, one sent from elsewhere or a
/// subagent's report. Not a call's result, what Claude Code adds on its own, a compaction's summary or where you stopped.
fn opens_turn(entry: &Value) -> bool {
    if entry["type"] != "user" {
        return false;
    }
    if entry["origin"]["handback"] == true {
        return true;
    }
    let content = &entry["message"]["content"];
    let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
    let stopped = blocks.iter().chain(std::iter::once(content)).any(|block| block["text"].as_str().or(block.as_str()).is_some_and(|text| text.starts_with("[Request interrupted by user")));
    entry["isMeta"] != true && entry["isSynthetic"] != true && entry["isCompactSummary"] != true && !stopped && !blocks.iter().any(|block| block["type"] == "tool_result")
}

/// Whether a transcript entry is part of a turn's work: Claude's, or a call's result. Not what Claude Code notes beside it,
/// like the session's name, which it writes after the answer.
fn in_turn(entry: &Value) -> bool {
    entry["type"] == "assistant" || (entry["type"] == "user" && entry["isMeta"] != true && entry["isSynthetic"] != true && entry["isCompactSummary"] != true)
}

/// Whether a transcript entry ends a turn as its answer: words of Claude's with no call after them.
fn answers_turn(entry: &Value) -> bool {
    let message = &entry["message"];
    let blocks = message["content"].as_array().map(Vec::as_slice).unwrap_or_default();
    entry["type"] == "assistant"
        && message["model"] != "<synthetic>"
        && blocks.iter().any(|block| block["type"] == "text" && block["text"].as_str().is_some_and(|text| !text.trim().is_empty()))
        && !blocks.iter().any(|block| block["type"] == "tool_use")
}
