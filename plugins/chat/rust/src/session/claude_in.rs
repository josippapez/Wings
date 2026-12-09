//! Reading Claude Code: the lines `claude -p --output-format stream-json` prints, and the entries of a transcript read
//! back, into the session the chat shows.

use std::borrow::Cow;

use super::*;
use crate::dialogs::{AutoFallback, Consent};
use crate::spend::AgentProgress;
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
            cleared: std::mem::take(&mut self.cleared),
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
                sub.hear_own(line);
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
        self.hear_events(line, events);
        self.hearing = false;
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
            Event::Permission(Permission { request, call, agent, tool, input, rules, reason, caution }) => {
                let helper = self.helper_of(agent.as_deref(), call.as_deref());
                if !std::mem::replace(&mut self.asked_you, true) {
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
            Event::Reverted { what, failed, target, prefill } => {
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
            Event::Thought { text, .. } => {
                if !text.is_empty() {
                    let took = if self.thought_since > 0 { self.now.saturating_sub(self.thought_since) } else { 0 };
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
                let said = (first..self.items.len()).find(|at| matches!(self.items[*at], Item::User(_) | Item::UserImages(..)));
                if let (Some(at), Some(uuid)) = (said, uuid) {
                    self.prompts.push(Prompt { at, uuid, parent });
                }
            }
            Event::Attached { content, .. } => self.user(content),
            // Claude Code echoes each message of yours it reads when it runs with `--replay-user-messages`. The ones sent
            // while it was idle are on the page already. What a `!` command printed waits for your next message and shows
            // as one shell row.
            Event::Echo { uuid, text } => match text {
                Some(text) if self.shell.heard(&text) => {
                    self.shell_row(&text);
                }
                _ => self.echoed(&uuid),
            },
            Event::Relayed { from, said, .. } => self.items.push(Item::Note(from, said)),
            Event::HandedBack { from, name, text, note, call, at } => self.handed_back(from, name, text, note, call, at),
            Event::Failure(said) => self.items.push(Item::Error(said)),
            // After a rewind Claude Code leaves the dropped entries in the transcript and says what it cut after them.
            Event::Rewound { uuid } => {
                let cut = self.prompts.iter().find(|prompt| prompt.uuid == uuid).map(|prompt| prompt.at);
                if let Some(at) = cut {
                    self.cut(at);
                }
            }
            Event::TaskStarted { task, call } => {
                // Waking an agent with SendMessage starts it again under that message's call: the first call is its row's.
                // After a restart only the transcript knows that call.
                let call = self.agents.call_of(&task).or(call.as_deref()).unwrap_or_default().to_owned();
                if let Some(task) = self.tasks.iter_mut().find(|known| known.id == task && known.call.is_empty()) {
                    task.call = call;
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
            self.tasks.push(Task { id: entry.id.clone(), kind: entry.kind.clone(), description: entry.description.clone(), call: String::new(), started: self.now, ended: None, ended_at: 0, stopping: false, output: None, error: None, ambient: entry.ambient });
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
            if !failed {
                self.artifacts.answered(&tool.name, id, output, now, at.map(|at| at as u64).or((self.now > 0).then_some(self.now)));
            }
            refusal = failed.then(|| crate::refused::of(tool, output)).flatten();
            if let (Some(end), Some(start)) = (at, self.called.remove(id)) {
                self.ran.insert(id.to_owned(), (end - start).max(0.0) as u64);
            }
            tool.images = shots;
            self.files_touched |= matches!(tool.name.as_str(), "Edit" | "MultiEdit" | "Write" | "NotebookEdit" | "Bash") || is_subagent_tool(&tool.name);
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
        let Some(task) = self.tasks.iter_mut().find(|known| known.id == task) else {
            return true;
        };
        let answer = &response["response"];
        if response["subtype"] != "success" {
            task.error = Some(response["error"].as_str().unwrap_or("Claude Code didn't answer.").to_owned());
            if !read {
                task.stopping = false;
            }
        } else if read {
            task.output = Some(Output { text: answer["output"].as_str().unwrap_or_default().to_owned(), bytes: answer["total_bytes"].as_u64().unwrap_or(0), truncated: answer["truncated"] == true });
        }
        true
    }
}

/// Where the agent's message is that its blocks belong to, for their items' ids. Claude Code prints each block of a
/// message as a line of its own (all with the message's id, live and in a transcript alike), so a block's index is how
/// many blocks of its message came before it, on any line.
#[derive(Debug, Default)]
pub(super) struct Blocks {
    /// The message whose blocks come now: its id, else its line's uuid.
    message: String,
    /// How many of its blocks came so far.
    seen: usize,
    /// Messages that named neither, which only lines written by hand are.
    unnamed: u64,
}

impl Blocks {
    /// An agent's message's line came: `id` its message id, else `uuid` its line's. A new message counts from 0.
    fn message(&mut self, id: Option<&str>, uuid: Option<&str>) {
        let message = match id.or(uuid) {
            Some(named) => named.to_owned(),
            None => {
                self.unnamed += 1;
                format!("#{}", self.unnamed)
            }
        };
        if message != self.message {
            (self.message, self.seen) = (message, 0);
        }
    }

    /// The item id of the message's next block: `<message>/<index>`.
    fn next(&mut self) -> String {
        self.seen += 1;
        format!("{}/{}", self.message, self.seen - 1)
    }
}

/// The events in one line Claude Code printed, or one transcript entry: what its kinds that an `Event` stands for say, in
/// the order the chat takes them, else the line itself. `blocks` is where the agent's message is, read on.
pub(super) fn events<'a>(line: &'a Value, blocks: &mut Blocks) -> Vec<Event<'a>> {
    let text = |key: &str| line[key].as_str().unwrap_or_default().to_owned();
    let subtype = line["subtype"].as_str().unwrap_or_default();
    match (line["type"].as_str().unwrap_or_default(), subtype) {
        // The session's name as Claude Code keeps it in the transcript, as Wings' session lists name it.
        ("custom-title", _) => line["customTitle"].as_str().map(str::trim).filter(|title| !title.is_empty()).map(|text| Event::Title { text: text.to_owned(), chosen: true }).into_iter().collect(),
        ("ai-title", _) => line["aiTitle"].as_str().map(str::trim).filter(|title| !title.is_empty()).map(|text| Event::Title { text: text.to_owned(), chosen: false }).into_iter().collect(),
        ("system", "init") => vec![Event::Started {
            id: line["session_id"].as_str().map(str::to_owned),
            model: line["model"].as_str().map(str::to_owned),
            mode: line["permissionMode"].as_str().map(str::to_owned),
            // Only an API key bills per token: a claude.ai login is "none", as is a cloud provider.
            per_token: line["apiKeySource"].as_str().is_some_and(crate::spend::bills_per_token),
            effort_rewrites_cache: line["per_turn_effort_active"].as_bool().map(|active| !active),
        }],
        // A /loop's or a scheduled task's round starts with no message of yours: only `wakeup_source` says so.
        ("command_lifecycle", _) => vec![Event::Lifecycle { uuid: text("command_uuid"), state: text("state"), scheduled: line["wakeup_source"].is_string() }],
        ("system", "thinking_tokens") => vec![Event::Thinking { tokens: line["estimated_tokens"].as_u64().unwrap_or(0) }],
        ("system", "session_state_changed") => vec![Event::State(text("state"))],
        ("system", "background_tasks_changed") => {
            let live = line["tasks"].as_array().into_iter().flatten().filter_map(|entry| {
                let text = |key: &str| entry[key].as_str().unwrap_or_default().to_owned();
                Some(LiveTask { id: entry["task_id"].as_str()?.to_owned(), kind: text("task_type"), description: text("description"), ambient: entry["ambient"] == true })
            });
            vec![Event::Tasks(live.collect())]
        }
        // Claude Code says how much is used when that changes, as when you hit a limit. The chat itself only asks when you
        // send something, so without this it showed what was used at your last message.
        ("rate_limit_event", _) => {
            let windows = &line["rate_limit_info"]["unifiedWindows"];
            let used = LIMITS.iter().filter_map(|(label, key)| Some(Window { label, used: windows[*key]["utilization"].as_f64()? * 100.0, resets: windows[*key]["resetsAt"].as_f64().map(|at| at * 1000.0) }));
            vec![Event::Limits(used.collect())]
        }
        // It comes after the turn's result, and goes once anything else starts.
        ("prompt_suggestion", _) => vec![Event::Suggestion(line["suggestion"].as_str().filter(|text| !text.trim().is_empty()).map(str::to_owned))],
        // Claude Code no longer needs the answer: the turn was stopped, or another client answered.
        ("control_cancel_request", _) => line["request_id"].as_str().map(|id| Event::Cancelled { request: id.to_owned() }).into_iter().collect(),
        ("control_request", _) if line["request"]["subtype"] == "can_use_tool" => {
            let request = &line["request"];
            vec![Event::Permission(Permission {
                request: text("request_id"),
                call: request["tool_use_id"].as_str().map(str::to_owned),
                agent: request["agent_id"].as_str().map(str::to_owned),
                tool: request["tool_name"].as_str().unwrap_or("a tool").to_owned(),
                input: request["input"].clone(),
                // Claude Code says when a rule for this ask would be broader than the ask itself.
                rules: if request["suppress_always_allow_rule"] == true { Vec::new() } else { request["permission_suggestions"].as_array().cloned().unwrap_or_default() },
                reason: reason(request),
                caution: caution(request),
            })]
        }
        // An MCP server asks you for details or to open a link, and Claude Code waits for the answer.
        ("control_request", _) if line["request"]["subtype"] == "elicitation" => Elicitation::parse(line).map(Event::Elicitation).into_iter().collect(),
        // A refusal Claude Code can try again on another model asks what to do: retry, edit the message or give up.
        // A model on usage credits, or auto mode's billed classifier: the other kinds the chat declares.
        ("control_request", _) if line["request"]["subtype"] == "request_user_dialog" => match crate::refusal::Refusal::parse(line) {
            Some(asked) => vec![Event::Refusal(asked)],
            None => match (Consent::parse(line), AutoFallback::parse(line)) {
                (Some(asked), _) => vec![Event::Consent(asked)],
                (None, Some(asked)) => vec![Event::Fallback(asked)],
                (None, None) => Vec::new(),
            },
        },
        _ => message(line, blocks),
    }
}

/// The events in a line of the conversation itself: messages, their blocks, results, a task's course, the replies to the
/// chat's own requests. A line of any other kind says nothing the chat shows, and has none.
fn message<'a>(line: &'a Value, blocks: &mut Blocks) -> Vec<Event<'a>> {
    let at = || line["timestamp"].as_str().and_then(parse_time);
    let queued = line["attachment"]["type"] == "queued_command";
    let uuid = || line["uuid"].as_str().map(str::to_owned);
    match line["type"].as_str().unwrap_or_default() {
        // A subagent's report to this chat. Claude Code adds it in the session's name (`isMeta` in the transcript), and it
        // is read before the arms that skip such lines.
        "user" if line["origin"]["handback"] == true => handed_back(&line["origin"], at()),
        // The same report when it came while Claude worked: the transcript keeps it as an attachment of that turn.
        "attachment" if queued && line["attachment"]["origin"]["handback"] == true => handed_back(&line["attachment"]["origin"], at()),
        // A message you sent while Claude worked, or a task's notice, as a session read back has it: the transcript
        // keeps it as an attachment of the turn that read it, not as a message. What another agent sent stays out.
        // A prompt that came from somewhere else than you (a peer session, a channel, a scheduled task) is shown with its
        // sender named, in a transcript as an attachment of the turn that read it.
        "attachment" if queued && sent_by(&line["attachment"], &line["attachment"]["prompt"]).is_some() => {
            sent_by(&line["attachment"], &line["attachment"]["prompt"]).map(|(from, said)| Event::Relayed { from, said, uuid: uuid() }).into_iter().collect()
        }
        "attachment" if queued => {
            let queued = &line["attachment"];
            let yours = matches!(queued["origin"]["kind"].as_str(), None | Some("human"));
            match queued["commandMode"].as_str() {
                Some("prompt") if yours => vec![Event::Attached { content: &queued["prompt"], uuid: uuid() }],
                Some("task-notification") => vec![Event::Attached { content: &queued["prompt"], uuid: uuid() }],
                _ => Vec::new(),
            }
        }
        "user" if sent_by(line, &line["message"]["content"]).is_some() => sent_by(line, &line["message"]["content"]).map(|(from, said)| Event::Relayed { from, said, uuid: uuid() }).into_iter().collect(),
        "system" if line["subtype"] == "task_progress" => vec![Event::TaskProgress { task: line["task_id"].as_str().map(str::to_owned), call: line["tool_use_id"].as_str().map(str::to_owned), progress: agent_progress(line) }],
        "system" if line["subtype"] == "task_started" => vec![Event::TaskStarted { task: line["task_id"].as_str().unwrap_or_default().to_owned(), call: line["tool_use_id"].as_str().map(str::to_owned) }],
        "system" if line["subtype"] == "task_updated" || line["subtype"] == "task_notification" => {
            let task = line["task_id"].as_str();
            let status = line["patch"]["status"].as_str().or(line["status"].as_str()).filter(|status| ["completed", "failed", "stopped", "killed"].contains(status));
            let mut events = Vec::new();
            if let (Some(task), Some(status)) = (task, status) {
                events.push(Event::TaskEnded { task: task.to_owned(), status: status.to_owned() });
            }
            if let (true, Some(task), Some(status)) = (line["subtype"] == "task_notification", task, line["status"].as_str()) {
                events.push(Event::TaskNotice {
                    task: task.to_owned(),
                    status: status.to_owned(),
                    summary: line["summary"].as_str().unwrap_or_default().to_owned(),
                    report: line["summary_is_report"] == true,
                    call: line["tool_use_id"].as_str().map(str::to_owned),
                });
            }
            events
        }
        "control_response" => reply(&line["response"]),
        "stream_event" => stream(&line["event"]),
        // A local command that failed, which Claude Code prints as a message of Claude's of the model `<synthetic>`.
        "assistant" if local_failure(line).is_some() => local_failure(line).map(Event::Failure).into_iter().collect(),
        "assistant" => {
            let message = &line["message"];
            let mut events = vec![Event::Assistant { id: message["id"].as_str().map(str::to_owned), model: message["model"].as_str().map(str::to_owned), usage: &message["usage"], at: at() }];
            blocks.message(message["id"].as_str(), line["uuid"].as_str());
            for block in message["content"].as_array().into_iter().flatten() {
                // Every block takes its place in the message, also one the chat doesn't show.
                let item = blocks.next();
                match block["type"].as_str().unwrap_or_default() {
                    "text" => events.push(Event::Said { item, text: block["text"].as_str().unwrap_or_default().trim().to_owned(), at: at() }),
                    "thinking" => events.push(Event::Thought { item, text: block["thinking"].as_str().unwrap_or_default().trim().to_owned() }),
                    // A call is its own item, by its call id.
                    "tool_use" => events.push(Event::ToolStarted {
                        // A gateway can send a call with no name, which Claude Code answers with an error.
                        name: block["name"].as_str().filter(|name| !name.trim().is_empty()).unwrap_or(UNNAMED).to_owned(),
                        id: block["id"].as_str().unwrap_or_default().to_owned(),
                        input: &block["input"],
                        at: at(),
                    }),
                    "image" => events.push(Event::Pictures { item, pictures: images::of_block(block).into_iter().collect() }),
                    _ => {}
                }
            }
            events
        }
        "last-prompt" if line["rewound"] == true => line["cutUuid"].as_str().map(|uuid| Event::Rewound { uuid: uuid.to_owned() }).into_iter().collect(),
        // Claude Code echoes each message of yours it reads when it runs with `--replay-user-messages`.
        "user" if line["isReplay"] == true => vec![Event::Echo { uuid: line["uuid"].as_str().unwrap_or_default().to_owned(), text: line["message"]["content"].as_str().map(str::to_owned) }],
        // What Claude Code adds in a turn on its own, like a skill's text once the Skill tool loads it (`isSynthetic` as it
        // prints it, `isMeta` in the transcript), isn't yours to see as a message.
        "user" if (line["isMeta"] != true && line["isSynthetic"] != true) || (line["isMeta"] == true && unmarked(&line["message"]["content"]).is_some()) => {
            let content = match unmarked(&line["message"]["content"]) {
                Some(unmarked) => Cow::Owned(unmarked),
                None => Cow::Borrowed(&line["message"]["content"]),
            };
            // Claude Code prints a tool's structured result as `tool_use_result`, and a transcript keeps it as `toolUseResult`.
            let (result, replayed) = match &line["tool_use_result"] {
                live if live.is_object() => (live, false),
                _ => (&line["toolUseResult"], line["toolUseResult"].is_object()),
            };
            let mut events = vec![Event::UserMessage { content, uuid: line["uuid"].as_str().map(str::to_owned), parent: line["parentUuid"].as_str().map(str::to_owned), result, replayed }];
            for block in line["message"]["content"].as_array().into_iter().flatten().filter(|block| block["type"] == "tool_result") {
                let output = match &block["content"] {
                    Value::String(text) => text.clone(),
                    Value::Array(parts) => texts(parts).join("\n"),
                    _ => String::new(),
                };
                events.push(Event::ToolOutput {
                    id: block["tool_use_id"].as_str().unwrap_or_default().to_owned(),
                    output: unwrapped(&output).to_owned(),
                    // A Read of an image, a screenshot or an MCP tool gives pictures back as image blocks.
                    images: block["content"].as_array().into_iter().flatten().filter(|part| part["type"] == "image").take(images::PER_RESULT).filter_map(images::of_block).collect(),
                    failed: block["is_error"] == true,
                    at: at(),
                });
            }
            events
        }
        "result" => vec![Event::TurnDone {
            failed: line["is_error"] == true || line["subtype"].as_str().is_some_and(|subtype| subtype != "success"),
            said: line["result"].as_str().map(str::to_owned).or_else(|| line["errors"].as_array().map(|errors| texts(errors).join("\n"))),
            retryable: crate::retry::retryable(line),
            credential_ends: line["credential_expires_at"].as_str().and_then(parse_time),
            answered: line["user_message_uuids"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
            usage: &line["usage"],
            cost_total: line["total_cost_usd"].as_f64(),
            took_ms: line["duration_ms"].as_f64().filter(|_| line["num_turns"] != 0),
        }],
        _ => Vec::new(),
    }
}

/// A subagent's report, as the `origin` of the line that carries it says it. None when it has no text.
fn handed_back(origin: &Value, at: Option<f64>) -> Vec<Event<'_>> {
    let text = origin["handbackReportText"].as_str().map(str::trim).unwrap_or_default();
    if text.is_empty() {
        return Vec::new();
    }
    let text_of = |key: &str| origin[key].as_str().unwrap_or_default().to_owned();
    vec![Event::HandedBack {
        from: text_of("from"),
        name: text_of("name"),
        text: text.to_owned(),
        note: origin["handbackNote"].as_str().map(str::trim).filter(|note| !note.is_empty()).map(str::to_owned),
        call: text_of("handbackToolUseId"),
        at,
    }]
}

/// The events in one of the stream's partial messages (`stream_event`).
fn stream(event: &Value) -> Vec<Event<'_>> {
    match event["type"].as_str().unwrap_or_default() {
        "content_block_start" => {
            let block = &event["content_block"];
            vec![Event::BlockStarted(match block["type"].as_str() {
                Some("tool_use") => Block::Tool(block["name"].as_str().unwrap_or(UNNAMED).to_owned()),
                Some("thinking") => Block::Thinking,
                Some("text") => Block::Text,
                _ => Block::Other,
            })]
        }
        "content_block_stop" => vec![Event::BlockStopped],
        "content_block_delta" if event["delta"]["type"] == "input_json_delta" => vec![Event::ToolInput(event["delta"]["partial_json"].as_str().unwrap_or_default().to_owned())],
        "message_start" => vec![Event::RequestSent { id: event["message"]["id"].as_str().map(str::to_owned), usage: &event["message"]["usage"] }],
        "message_delta" => vec![Event::UsageUpdate(&event["usage"])],
        "content_block_delta" if event["delta"]["type"] == "text_delta" => vec![Event::TextDelta(event["delta"]["text"].as_str().unwrap_or_default().to_owned())],
        _ => Vec::new(),
    }
}

/// How far a subagent has got, from a `task_progress` line.
fn agent_progress(line: &Value) -> AgentProgress {
    let usage = &line["usage"];
    let said = |key: &str| line[key].as_str().map(str::trim).filter(|said| !said.is_empty()).map(str::to_owned);
    AgentProgress {
        tokens: usage["total_tokens"].as_u64().unwrap_or(0),
        tool_uses: usage["tool_uses"].as_u64().unwrap_or(0),
        duration_ms: usage["duration_ms"].as_u64().unwrap_or(0),
        kind: said("subagent_type"),
        last_tool: said("last_tool_name"),
        summary: said("summary"),
    }
}

/// The call a `task_progress` line is for and how far its agent has got. None for a line that names no call.
#[cfg(test)]
pub(crate) fn progress_of(line: &Value) -> Option<(String, AgentProgress)> {
    line["tool_use_id"].as_str().map(|call| (call.to_owned(), agent_progress(line)))
}

/// What Claude Code's answer to one of the chat's own requests says, by the request it answers: an event where the
/// session format has a kind for it, else `Extension` for the parts that made the request.
fn reply(response: &Value) -> Vec<Event<'_>> {
    let answer = &response["response"];
    let id = response["request_id"].as_str().unwrap_or_default();
    let failed = response["subtype"] == "error";
    let why = || answer["error"].as_str().or(response["error"].as_str()).unwrap_or("Claude Code didn't say why.").to_owned();
    // The windows of a `get_usage` answer's `rate_limits` (percent used, ISO reset time). An answer can come without them:
    // the limits shown stay.
    let windows = |limits: &Value| {
        LIMITS.iter().filter_map(|(label, key)| Some(Window { label, used: limits[*key]["utilization"].as_f64()?, resets: limits[*key]["resets_at"].as_str().and_then(parse_time) })).collect::<Vec<_>>()
    };
    // A dialog's answer, or what Claude Code said when it failed.
    let view = || match failed {
        true => Err(response["error"].as_str().unwrap_or("Claude Code didn't answer.").to_owned()),
        false => Ok(answer),
    };
    let mut events = Vec::new();
    match id {
        INITIALIZE => {
            let text = |value: &Value, key: &str| value[key].as_str().unwrap_or_default().to_owned();
            events.push(Event::Models(
                answer["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|model| Model {
                        value: text(model, "value"),
                        name: text(model, "displayName"),
                        efforts: model["supportedEffortLevels"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
                        resolved: text(model, "resolvedModel"),
                        fast: model["supportsFastMode"] == true,
                        description: text(model, "description"),
                        overflow: model["overflow"] == true,
                    })
                    .collect(),
            ));
            events.push(Event::Commands(commands(&answer["commands"])));
        }
        // A reload brings the commands as they are now: a plugin's skills come and go with it.
        plugins::RELOAD if response["subtype"] == "success" => events.push(Event::Commands(commands(&answer["commands"]))),
        USAGE => return vec![Event::LimitsRead(windows(&answer["rate_limits"]))],
        CONTEXT => return answer["totalTokens"].as_u64().zip(answer["maxTokens"].as_u64()).map(|(used, most)| Event::ContextRead { used, most }).into_iter().collect(),
        USAGE_VIEW => return vec![Event::UsageView(view().map(|answer| (Usage::parse(answer), windows(&answer["rate_limits"]))))],
        CONTEXT_VIEW => return vec![Event::ContextView(view().map(ContextDetail::parse))],
        REWIND_FILES => return vec![Event::Reverted { what: Revert::Files, failed: (answer["canRewind"] != true).then(why), target: None, prefill: None }],
        REWIND_CONVERSATION => {
            return vec![Event::Reverted {
                what: Revert::Conversation,
                failed: (answer["rewound"] != true).then(why),
                target: answer["targetMessageUuid"].as_str().map(str::to_owned),
                prefill: answer["prefillText"].as_str().map(str::to_owned),
            }];
        }
        _ => {}
    }
    if let Some(uuid) = id.strip_prefix(REWIND_CHECK) {
        let check = match answer["canRewind"] == true {
            true => Ok(Check {
                files: answer["filesChanged"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
                added: answer["insertions"].as_u64().unwrap_or(0),
                removed: answer["deletions"].as_u64().unwrap_or(0),
            }),
            false => Err(why()),
        };
        return vec![Event::RevertCheck { uuid: uuid.to_owned(), check }];
    }
    if let Some(request) = id.strip_prefix(crate::titles::RENAME).and_then(|n| n.parse::<u32>().ok()) {
        let why = response["error"].as_str().or(answer["error"].as_str()).unwrap_or("Claude Code didn't say why.").to_owned();
        return vec![Event::Renamed { request, failed: failed.then_some(why) }];
    }
    events.push(Event::Extension { id: id.to_owned(), response });
    events
}

// What Claude Code puts in your name, read as rows.

/// What Claude Code puts before text it was sent as `isSynthetic`, in the transcript, where it files the message as
/// `isMeta`: a resumed chat shows the message from what follows it.
const NOT_USER: &str = "[MESSAGE FROM NON-USER SOURCE - NOT USER INPUT]\n";

/// The `content` of a transcript entry that holds text another agent relayed, without Claude Code's marker. None for any
/// other entry.
pub(super) fn unmarked(content: &Value) -> Option<Value> {
    let text = content.as_str()?.strip_prefix(NOT_USER)?;
    Some(json!(text))
}

/// A text in your name as the chat shows it: what you wrote, or a note for what Claude Code wrote in your name, which
/// starts with a tag of its own: a background task's notice, a reminder, a slash command or what it printed. The
/// caveat Claude Code puts before a command's output says nothing to you, and shows nothing.
pub(super) fn said(text: &str) -> Option<Item> {
    let text = text.trim();
    let tag = text.strip_prefix('<').and_then(|rest| rest.split_once('>')).map(|(tag, _)| tag).filter(|tag| {
        tag.starts_with(|c: char| c.is_ascii_lowercase()) && tag.chars().all(|c| c.is_ascii_lowercase() || c == '-')
    });
    let Some(tag) = tag else {
        if let Some(note) = crate::actions::relayed_note(text) {
            return Some(Item::Notice(note));
        }
        if let Some((what, said)) = crate::blocked::allowed(text) {
            return Some(Item::Allowed(what, said));
        }
        return (!text.is_empty()).then(|| Item::User(text.to_owned()));
    };
    let inner = |name: &str| text.split_once(&format!("<{name}>"))?.1.split_once(&format!("</{name}>")).map(|(inside, _)| inside.trim());
    let title = match tag {
        "local-command-caveat" => return None,
        "task-notification" => match inner("summary") {
            Some(summary) => summary.to_owned(),
            None => "A background task finished".to_owned(),
        },
        "system-reminder" => "Reminder".to_owned(),
        "command-name" | "command-message" => format!("Ran {}", inner("command-name").unwrap_or("a command")),
        "local-command-stdout" => "Command output".to_owned(),
        // What a command that failed printed, as the transcript has it as one of your messages.
        "local-command-stderr" => return Some(Item::Error(format!("Command failed: {}", untagged(text)))),
        "bash-input" => format!("Ran {}", inner("bash-input").unwrap_or("a shell command")),
        "bash-stdout" | "bash-stderr" => "Shell output".to_owned(),
        // A tag of your own, like a bit of HTML you pasted.
        _ => return Some(Item::User(text.to_owned())),
    };
    Some(Item::Note(cut(&title, SUMMARY_KEPT), cut(&untagged(text), OUTPUT_KEPT)))
}

/// What a slash command that failed says, from the line Claude Code prints for it: the text goes to `stderr`, or its
/// `local_command_outcome` is `failed`. It names the command, `/boom failed: ...`, as `local_command_run` has it.
pub(super) fn local_failure(line: &Value) -> Option<String> {
    let source = line["local_command_source"].as_str()?;
    if !source.contains("<local-command-stderr>") && line["local_command_outcome"]["kind"] != "failed" {
        return None;
    }
    let said = untagged(source);
    let said = if said.is_empty() { texts(line["message"]["content"].as_array()?).join("\n") } else { said };
    Some(match line["local_command_run"]["command"].as_str().filter(|command| !command.is_empty()) {
        Some(command) => format!("/{command} failed: {said}"),
        None => format!("Command failed: {said}"),
    })
}

/// Who sent a prompt that isn't yours, and what it said, from the line or attachment that has it (`origin.kind` of Claude Code
/// 2.1.334: `peer` another session, `channel` an MCP server's channel, `task-notification` with the subkind
/// `scheduled-trigger` a scheduled task's stored prompt, which also carries `scheduledTaskId`). None for yours, for a
/// background task's own notice, and for the kinds other parts read (a hand-back, the coordinator's messages).
pub(super) fn sent_by(line: &Value, content: &Value) -> Option<(String, String)> {
    let origin = &line["origin"];
    let text = match content {
        Value::String(text) => text.clone(),
        other => texts(other.as_array()?).join("\n"),
    };
    let named = |name: &Value| name.as_str().map(str::trim).filter(|name| !name.is_empty()).map(str::to_owned);
    let scheduled = origin["subkind"] == "scheduled-trigger" || line["scheduledTaskId"].as_str().is_some();
    let from = match origin["kind"].as_str()? {
        "human" => return None,
        _ if scheduled => "Scheduled task".to_owned(),
        "peer" if origin["handback"] != true => format!("From {}", named(&origin["name"]).or_else(|| named(&origin["from"])).unwrap_or_else(|| "another session".into())),
        "channel" => format!("From {}", named(&origin["server"]).unwrap_or_else(|| "a channel".into())),
        _ => return None,
    };
    // The decoded body when Claude Code gives it, else the text inside the `<agent-message>` the envelope wraps it in.
    let said = origin["body"].as_str().map(str::to_owned).or_else(|| {
        let (_, rest) = text.split_once("<agent-message")?;
        Some(rest.split_once('>')?.1.split("</agent-message>").next()?.to_owned())
    });
    let said = said.unwrap_or(text);
    let said = said.trim();
    (!said.is_empty()).then(|| (from, cut(said, OUTPUT_KEPT)))
}

/// `said`, but a background task's notices, which a transcript has as one of your messages, each become the line where the
/// task ended. A notice with no status, like a monitor's event, stays a note.
pub(super) fn said_or_finished(text: &str) -> Vec<Item> {
    if !text.trim_start().starts_with("<task-notification>") {
        return said(text).into_iter().collect();
    }
    text.split("<task-notification>")
        .skip(1)
        .filter_map(|block| {
            let inner = |name: &str| block.split_once(&format!("<{name}>"))?.1.split_once(&format!("</{name}>")).map(|(inside, _)| inside.trim());
            let (status, summary) = (inner("status"), inner("summary"));
            // `Agent "Survey" finished`, `Background command "Build" completed (exit code 0)`: the name is the quoted part.
            let described = summary.and_then(|summary| {
                let open = summary.find(['"', '“'])?;
                let rest = &summary[open..];
                let (quote, rest) = rest.split_at(rest.chars().next()?.len_utf8());
                let close = rest.find(if quote == "“" { '”' } else { '"' })?;
                Some((summary.starts_with("Agent "), summary.starts_with("Monitor"), rest[..close].to_owned()))
            });
            let (Some(status), Some((agent, monitor, description))) = (status, described) else {
                return said(&format!("<task-notification>{block}"));
            };
            let kind = if agent { "Agent" } else if monitor { "Monitor" } else { "Command" };
            // An agent's report reaches Claude as a message of its own, and the notice says it isn't repeated.
            let report = inner("result").filter(|report| !report.contains("not repeated here")).or(summary.filter(|_| status != "completed")).unwrap_or_default();
            Some(Item::Finished(Finished {
                task: inner("task-id").unwrap_or_default().to_owned(),
                call: inner("tool-use-id").unwrap_or_default().to_owned(),
                kind,
                description,
                status: status.to_owned(),
                took: inner("duration_ms").and_then(|ms| ms.parse().ok()),
                report: cut(report, OUTPUT_KEPT),
            }))
        })
        .collect()
}

/// `text` without its tags, and without the lines they leave empty.
pub(super) fn untagged(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        match rest[open..].find('>') {
            Some(close) => rest = &rest[open + close + 1..],
            None => {
                rest = &rest[open..];
                break;
            }
        }
    }
    out.push_str(rest);
    out.lines().map(str::trim_end).filter(|line| !line.trim().is_empty()).collect::<Vec<_>>().join("\n")
}
