//! A chat whose plugin was updated or restarted while its Claude Code ran goes on with that same Claude Code: Wings keeps
//! it running (`host::processes`), and the chat's next page takes it over (`host::adopt`) instead of starting another.
//! So does a chat whose Wings restarted or updated: Wings' terminal server ran its Claude Code (`host::spawn_surviving`).
//! A chat never starts a Claude Code on a session another one still runs (`host::processes_of`).
//!
//! The new page shows what the page before showed. The conversation comes from the session's transcript up to the entry
//! before the first message among the lines Wings kept, and the rest from those lines: Claude Code prints each message
//! under its transcript entry's uuid (measured), so nothing shows twice. Wings keeps the lines from where the page
//! before last said it had all it needed of them, which is when a turn ended. What only a page knows (your answers to
//! Claude's questions, the messages you queued, the effort you picked) and the answers to its opening requests, which
//! Claude Code doesn't print again, it keeps with the program as it goes (`ProcessInput::note`).
//!
//! Taking Claude Code over writes nothing to it: the next write is still yours.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::session::{self, Ask, Item, Queued, Session};
use wings_plugin::session_provider::Effect;

/// Of what Claude Code prints, the answers to the chat's opening requests and the lines that say how the session stands,
/// by kind, the last of each of which a page that takes it over hears once Wings let go of the lines before.
fn lasting(line: &Value) -> Option<&str> {
    match line["type"].as_str()? {
        "control_response" => {
            let id = line["response"]["request_id"].as_str()?;
            [session::INITIALIZE, session::CONTEXT, session::SETTINGS, session::USAGE, session::START_MODE, crate::mods::ATTACH, crate::remote::REQUEST].contains(&id).then_some(id)
        }
        // The panes a plugin has open, which Claude Code says once: the new page asks for each again.
        "system" if line["subtype"] == "ui_panes" => Some("ui_panes"),
        "system" if line["subtype"] == "background_tasks_changed" => Some("tasks"),
        // A message held for you waits past the turn, and how it ended takes its place.
        "system" if line["subtype"] == "peer_message_hold" => line["hold_id"].as_str(),
        "rate_limit_event" => Some("limits"),
        _ => None,
    }
}

/// The uuid of a message of the conversation, yours or Claude's, which its transcript entry has too.
fn said(line: &Value) -> Option<&str> {
    let message = matches!(line["type"].as_str(), Some("user" | "assistant")) && line["parent_tool_use_id"].is_null();
    message.then(|| line["uuid"].as_str()).flatten()
}

fn asked(line: &Value) -> Option<&str> {
    (line["type"] == "control_request" && line["request"]["subtype"] == "can_use_tool").then(|| line["request_id"].as_str()).flatten()
}

fn ask<'a>(session: &'a Session, id: &str) -> Option<&'a Ask> {
    session.items.iter().rev().find_map(|item| match item {
        Item::Ask(ask) if ask.request == id => Some(ask),
        _ => None,
    })
}

fn ask_mut<'a>(session: &'a mut Session, id: &str) -> Option<&'a mut Ask> {
    session.items.iter_mut().rev().find_map(|item| match item {
        Item::Ask(ask) if ask.request == id => Some(ask),
        _ => None,
    })
}

/// A line Claude Code printed as the new page hears it: your message it read, which the page before showed as you sent
/// it and this page hasn't, is heard as your message.
pub fn as_heard(session: &Session, line: &Value) -> Option<Value> {
    let uuid = line["uuid"].as_str().filter(|_| line["type"] == "user" && line["isReplay"] == true)?;
    let known = session.queued.iter().any(|queued| queued.uuid == uuid) || session.prompts.iter().any(|prompt| prompt.uuid == uuid);
    if known {
        return None;
    }
    let mut mine = line.clone();
    mine.as_object_mut()?.remove("isReplay");
    Some(mine)
}

/// What a chat's page keeps with its Claude Code for the page that may take it over.
#[derive(Debug, Default, PartialEq)]
pub struct Note {
    /// The last line of each lasting kind.
    pub lasting: Vec<Value>,
    /// Your answers to the questions Claude asked in the turn that runs, by request.
    pub answered: Vec<(String, bool)>,
    /// The messages you queued that Claude hasn't read yet, as uuid and text. Their pictures stay out.
    pub queued: Vec<(String, String)>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    pub cost: f64,
    /// Claude Code asks before each call, for one you allowed (`pass.rs`): the page that takes it over has it stop.
    pub asking: bool,
}

impl Note {
    /// The note a chat's page kept, none for anything else.
    pub fn read(note: &Value) -> Option<Note> {
        if note["chat"] != 1 {
            return None;
        }
        let text = |key: &str| note[key].as_str().map(str::to_owned);
        let list = |key: &str| note[key].as_array().cloned().unwrap_or_default();
        Some(Note {
            lasting: list("lasting"),
            answered: list("answered").iter().filter_map(|pair| Some((pair[0].as_str()?.to_owned(), pair[1].as_bool()?))).collect(),
            queued: list("queued").iter().filter_map(|queued| Some((queued["uuid"].as_str()?.to_owned(), queued["text"].as_str()?.to_owned()))).collect(),
            model: text("model"),
            effort: text("effort"),
            mode: text("mode"),
            cost: note["cost"].as_f64().unwrap_or(0.0),
            asking: note["asking"] == true,
        })
    }

    fn to_value(&self) -> Value {
        json!({
            "chat": 1,
            "lasting": self.lasting,
            "answered": self.answered.iter().map(|(id, yes)| json!([id, yes])).collect::<Vec<_>>(),
            "queued": self.queued.iter().map(|(uuid, text)| json!({ "uuid": uuid, "text": text })).collect::<Vec<_>>(),
            "model": self.model,
            "effort": self.effort,
            "mode": self.mode,
            "cost": self.cost,
            "asking": self.asking,
        })
    }
}

/// What a page notes of its Claude Code as it hears it.
#[derive(Default)]
pub struct Track {
    /// The lines heard of it, as Wings counts them.
    heard: u64,
    lasting: Vec<(String, Value)>,
    /// How many times `lasting` changed, so a note is sent again only when something in it did.
    changed: u32,
    /// The questions Claude asked in the turn that runs, by request.
    asked: Vec<String>,
    /// Your answers the page before had, for its questions as they are heard again.
    answers: HashMap<String, bool>,
    sent: Option<Sent>,
}

/// What the note last sent said, but its lasting lines, of which `changed` counts the changes.
#[derive(PartialEq)]
struct Sent {
    /// The session, which Wings is told with the note once Claude Code names it.
    session: Option<String>,
    answered: Vec<(String, bool)>,
    queued: Vec<String>,
    model: Option<String>,
    effort: Option<String>,
    mode: Option<String>,
    cost: u64,
    asking: bool,
    changed: u32,
}

impl Track {
    /// One line of Claude Code, after `session` took it in: the note to keep with it, when it changed, and with the number
    /// of lines heard once a turn has ended, when the transcript has all they said and Wings may let go of them.
    pub fn heard(&mut self, session: &mut Session, line: &Value) -> Option<(Value, Option<u64>)> {
        let ended = self.take(session, line);
        self.note(session, ended)
    }

    /// Counts the line and keeps what the note needs of it. Whether it ended a turn.
    fn take(&mut self, session: &mut Session, line: &Value) -> bool {
        self.heard += 1;
        if let Some(kind) = lasting(line) {
            let kind = kind.to_owned();
            self.lasting.retain(|(kept, _)| *kept != kind);
            // A message that was held and ended needs no keeping, and only so many wait.
            let hold = line["subtype"] == "peer_message_hold";
            let waiting = self.lasting.iter().filter(|(_, line)| line["subtype"] == "peer_message_hold").count();
            if !hold || (line["state"] == "held" && waiting < crate::held::MOST) {
                self.lasting.push((kind, if hold { crate::held::kept(line) } else { line.clone() }));
            }
            self.changed += 1;
        }
        if let Some(id) = asked(line) {
            if let (Some(yes), Some(ask)) = (self.answers.remove(id), ask_mut(session, id)) {
                ask.answer = Some(yes);
                session.answered(id, Some(if yes { Effect::AllowOnce } else { Effect::Deny }), None);
            }
            self.asked.push(id.to_owned());
        }
        let ended = line["type"] == "result" && !session.working;
        if ended {
            self.asked.clear();
            self.answers.clear();
        }
        ended
    }

    /// The note, when it differs from the one last sent or a turn has `ended`.
    pub fn note(&mut self, session: &Session, ended: bool) -> Option<(Value, Option<u64>)> {
        let mut answered = Vec::new();
        self.asked.retain(|id| match ask(session, id) {
            Some(ask) => {
                answered.extend(ask.answer.map(|yes| (id.clone(), yes)));
                true
            }
            None => false,
        });
        let sent = Sent {
            session: session.id.clone(),
            answered,
            queued: session.queued.iter().map(|queued| queued.uuid.clone()).collect(),
            model: session.model.clone(),
            effort: session.effort.clone(),
            mode: session.mode.clone(),
            cost: session.cost.to_bits(),
            asking: session.passes.asking,
            changed: self.changed,
        };
        if !ended && self.sent.as_ref() == Some(&sent) {
            return None;
        }
        let note = Note {
            lasting: self.lasting.iter().map(|(_, line)| line.clone()).collect(),
            answered: sent.answered.clone(),
            queued: session.queued.iter().map(|queued| (queued.uuid.clone(), queued.text.clone())).collect(),
            model: sent.model.clone(),
            effort: sent.effort.clone(),
            mode: sent.mode.clone(),
            cost: session.cost,
            asking: sent.asking,
        };
        self.sent = Some(sent);
        Some((note.to_value(), ended.then_some(self.heard)))
    }
}

/// Builds what the page before showed into `session`: from the transcript `entries`, the note the page before kept, if
/// it kept one, and the `lines` Wings kept of Claude Code, after a line saying it let go of some when `dropped`. The
/// track goes on from there.
pub fn rebuild(session: &mut Session, entries: &[Value], note: Option<&Note>, lines: &[Value], dropped: bool) -> Track {
    let mut track = Track::default();
    // The transcript up to the first message the lines hold. Without it there, or with lines let go of, the transcript's
    // whole, and of the lines only what it doesn't have.
    let first = lines.iter().find_map(said);
    let cut = match first {
        Some(uuid) => entries.iter().position(|entry| entry["uuid"] == uuid),
        None => Some(entries.len()),
    }
    .filter(|_| !dropped);
    let history = &entries[..cut.unwrap_or(entries.len())];
    session.read_back(entries);
    // The transcript's last turn is over when a message of the lines comes after it. Else it may be the turn under way,
    // which is closed below only when the lines say nothing more of it and Claude Code isn't working.
    let last = session.take_in_read(history);
    let last = match last {
        Some(last) if cut.is_some() => {
            session.end_read_turn(last);
            None
        }
        last => last,
    };
    let read = session.items.len();
    let shown: HashSet<&str> = match cut {
        Some(_) => HashSet::new(),
        None => entries.iter().filter_map(|entry| entry["uuid"].as_str()).collect(),
    };
    if let Some(note) = note {
        note.lasting.iter().for_each(|line| session.take_in(line));
        if note.model.is_some() {
            session.model.clone_from(&note.model);
        }
        session.effort.clone_from(&note.effort);
        if note.mode.is_some() {
            session.mode.clone_from(&note.mode);
        }
        session.cost = note.cost;
        session.passes.asking = note.asking;
        let unread = note.queued.iter().filter(|(uuid, _)| !shown.contains(uuid.as_str()));
        session.queued = unread.map(|(uuid, text)| Queued { uuid: uuid.clone(), text: text.clone(), images: Vec::new(), relayed: false, now: false }).collect();
        track.lasting = note.lasting.iter().filter_map(|line| Some((lasting(line)?.to_owned(), line.clone()))).collect();
        track.answers = note.answered.iter().cloned().collect();
    }
    // Without a note, the lines go back to when Claude Code started: of those before the turn that runs, only the lasting.
    let turn = match (cut, note) {
        (None, None) => lines.iter().rposition(|line| line["type"] == "result").map_or(0, |at| at + 1),
        _ => 0,
    };
    for (at, line) in lines.iter().enumerate() {
        let new = at >= turn && said(line).is_none_or(|uuid| !shown.contains(uuid)) && (cut.is_some() || line["type"] != "stream_event");
        if new || lasting(line).is_some() {
            let heard = as_heard(session, line);
            session.take_in(heard.as_ref().unwrap_or(line));
        }
        track.take(session, line);
    }
    if let Some(last) = last.filter(|_| !session.working && session.items.len() == read) {
        session.end_read_turn(last);
    }
    // Your answers the page before had and kept no note of: a question the turn went on past was answered.
    if note.is_none() {
        for (at, line) in lines.iter().enumerate() {
            let Some(id) = asked(line) else {
                continue;
            };
            let went_on = lines[at + 1..].iter().any(|later| later["type"] == "user" || later["status"] == "requesting");
            if let Some(ask) = ask_mut(session, id).filter(|_| went_on) {
                let yes = *ask.answer.get_or_insert(true);
                session.answered(id, Some(if yes { Effect::AllowOnce } else { Effect::Deny }), None);
            }
        }
    }
    // What the page before told you, and took from what it heard, it did then.
    session.alerts.clear();
    session.restored = None;
    session.cleared = false;
    // The page notes it all again, as it is now.
    track.sent = None;
    track
}

#[cfg(feature = "chat")]
mod page {
    //! The chat page's side: it takes its tab's Claude Code over as it opens, and notes what it hears of it.

    use std::cell::RefCell;

    use serde_json::Value;
    use wings_plugin::host::{self, Left};
    use crate::link::Input;

    use super::{Note, Track, as_heard, rebuild};
    use crate::{chat, images};

    /// The Claude Code the chat follows now, and what the page before it noted of it.
    struct Tracked {
        run: u32,
        input: Input,
        track: Track,
        /// While the lines Wings kept are still coming, after it was taken over.
        waiting: Option<Waiting>,
    }

    struct Waiting {
        /// How many Wings kept.
        count: u64,
        lines: Vec<Value>,
        dropped: bool,
        entries: Vec<Value>,
        note: Option<Note>,
    }

    thread_local! {
        static TRACKED: RefCell<Option<Tracked>> = const { RefCell::new(None) };
    }

    /// The chat's Claude Code: `-p`, not one of the short runs of a setup dialog.
    fn chat_runs(left: &Left) -> bool {
        left.program.starts_with("claude") && left.args.iter().any(|arg| arg == "-p")
    }

    /// The chat started Claude Code `run` anew.
    pub fn started(run: u32, input: Input) {
        TRACKED.with(|followed| *followed.borrow_mut() = Some(Tracked { run, input, track: Track::default(), waiting: None }));
    }

    /// Starts the chat over as the follower `run` of a Claude Code that already runs, loads what the header and panels
    /// show, and reads the transcript of its session `resume`: the entries.
    async fn begin_following(resume: Option<&str>) -> (u32, Vec<Value>) {
        let (run, cwd) = chat::with(|c| (chat::begin(c), c.cwd.clone()));
        chat::load_accounts(run, resume, cwd.clone());
        chat::load_git(run, cwd);
        let entries = match resume {
            Some(id) => {
                let read = host::transcript_cut(id, &chat::HISTORY_KINDS, chat::HISTORY_ALL, chat::HISTORY_CUT).await;
                read.ok().and_then(|entries| entries.as_array().cloned()).unwrap_or_default()
            }
            None => Vec::new(),
        };
        (run, entries)
    }

    /// The chat's session is `resume` now. A Claude Code started without the folder's trust (it has `args`) runs on
    /// without it, which the chat goes on saying.
    fn take_session(resume: Option<String>, args: &[String]) {
        let declined = args.iter().any(|arg| arg == crate::trust::DECLINED);
        chat::with(|c| {
            c.session.id = resume;
            if declined {
                c.trust.answer = Some(false);
            }
        });
    }

    /// Said in place of a Claude Code the tab can't start: another one runs its session.
    const TAKEN: &str = "Claude Code is already running this session elsewhere in Wings. Open it again here once it has finished.";

    /// Takes over the Claude Code this tab's page before ran, which Wings kept running through an update or restart of
    /// the plugin or of Wings. Goes one release after the Claude Code plugin shipped (0.2.202), with `Input::Here`. False when there is none, as when the tab opens after Wings started: the chat starts it
    /// then. True too when another Claude Code runs the session `resume`, which this tab mustn't start again.
    pub async fn take_over(resume: Option<String>) -> bool {
        // An older Wings doesn't know the call, or the session.
        let Ok(listed) = host::processes_of(resume.as_deref()).await else {
            return false;
        };
        let Some(here) = listed.iter().rev().find(|left| chat_runs(left)) else {
            if listed.iter().any(|left| left.elsewhere) {
                taken();
                return true;
            }
            return false;
        };
        // What Wings knows it runs, over what the tab last saved.
        let resume = here.session.clone().or(resume);
        // Read before the lines are counted, so that what it says is said before the lines Wings counts.
        let (run, entries) = begin_following(resume.as_deref()).await;
        // It may have ended meanwhile, and the chat starts it again.
        let Some(left) = host::processes().await.ok().and_then(|left| left.into_iter().rev().find(chat_runs)) else {
            return false;
        };
        take_session(resume, &left.args);
        let process = host::adopt(&left.id, move |line| arrived(run, line));
        let waiting = Waiting { count: left.kept, lines: Vec::new(), dropped: false, entries, note: Note::read(&left.note) };
        TRACKED.with(|followed| *followed.borrow_mut() = Some(Tracked { run, input: process.input().into(), track: Track::default(), waiting: Some(waiting) }));
        if left.kept == 0 {
            settle(run);
        }
        chat::follow(run, process.input().into(), process).await;
        true
    }

    /// Follows the Claude Code the Claude Code plugin runs as `key` for this tab, after the page before it closed: through
    /// an update or restart of either plugin or of Wings, as `take_over` does with one the page ran itself. False when it
    /// no longer runs, and the chat starts it again.
    pub async fn follow_again(key: &str, resume: Option<String>) -> bool {
        let Some(attached) = crate::link::attach(key).await else {
            return false;
        };
        let resume = attached.claude_session.clone().or(resume);
        let (run, entries) = begin_following(resume.as_deref()).await;
        take_session(resume, &attached.args);
        let input = Input::Provider(key.to_owned());
        let from = attached.heard + attached.lines.len() as u64;
        let waiting = Waiting { count: attached.lines.len() as u64, lines: attached.lines, dropped: false, entries, note: Note::read(&attached.note) };
        TRACKED.with(|followed| *followed.borrow_mut() = Some(Tracked { run, input: input.clone(), track: Track::default(), waiting: Some(waiting) }));
        settle(run);
        let ended = crate::link::go(run, key, from, true);
        chat::follow(run, input, ended).await;
        true
    }

    /// Another chat, or a Claude Code Wings kept from before it restarted that no tab took over, runs the tab's session.
    /// The tab says so and starts none: two on one session would both write to it. It keeps the session for when it opens
    /// again, and offers no terminal for it either.
    fn taken() {
        chat::with(|c| {
            chat::begin(c);
            c.state = chat::State::Failed(TAKEN.into());
        });
    }

    /// A line of the Claude Code taken over: one Wings kept, until they have all come, then each as it is printed.
    fn arrived(run: u32, line: &Value) {
        let dropped = line.get("wingsDropped").is_some();
        let complete = TRACKED.with(|followed| {
            let mut followed = followed.borrow_mut();
            let waiting = followed.as_mut().filter(|followed| followed.run == run)?.waiting.as_mut()?;
            if dropped {
                waiting.dropped = true;
            } else {
                waiting.lines.push(line.clone());
            }
            Some(waiting.lines.len() as u64 >= waiting.count)
        });
        match complete {
            Some(true) => settle(run),
            Some(false) => {}
            None if dropped => {}
            None => {
                let heard = chat::with(|c| as_heard(&c.session, line));
                chat::hear(run, heard.as_ref().unwrap_or(line));
            }
        }
    }

    /// Builds what the page before showed, once the lines Wings kept have all come.
    fn settle(run: u32) {
        let waiting = TRACKED.with(|followed| followed.borrow_mut().as_mut().filter(|followed| followed.run == run)?.waiting.take());
        let Some(waiting) = waiting else {
            return;
        };
        let (track, moved) = chat::with(|c| {
            c.session.now = host::now() as u64;
            let track = rebuild(&mut c.session, &waiting.entries, waiting.note.as_ref(), &waiting.lines, waiting.dropped);
            c.doing = (c.session.activity(), host::now() as u64);
            (track, c.session.moved.take())
        });
        // The session works in the worktree Claude Code moved it to, which a tab saved before that may not say.
        if let Some(folder) = moved {
            chat::move_to(run, folder);
        }
        TRACKED.with(|followed| {
            if let Some(followed) = followed.borrow_mut().as_mut().filter(|followed| followed.run == run) {
                followed.track = track;
            }
        });
        images::flush();
        chat::report_agent();
        sync();
    }

    /// One line the chat heard of its Claude Code `run`, after the session took it in.
    pub fn heard(run: u32, line: &Value) {
        let note = TRACKED.with(|followed| {
            let mut followed = followed.borrow_mut();
            let followed = followed.as_mut().filter(|followed| followed.run == run && followed.waiting.is_none())?;
            chat::with(|c| followed.track.heard(&mut c.session, line))
        });
        send(note);
    }

    /// Notes what changed by your doing, like an answer or a queued message.
    pub fn sync() {
        let note = TRACKED.with(|followed| {
            let mut followed = followed.borrow_mut();
            let followed = followed.as_mut().filter(|followed| followed.waiting.is_none())?;
            let run = followed.run;
            chat::with(|c| if c.run == run { followed.track.note(&c.session, false) } else { None })
        });
        send(note);
    }

    fn send(note: Option<(Value, Option<u64>)>) {
        let Some((note, heard)) = note else {
            return;
        };
        let session = chat::with(|c| c.session.id.clone());
        TRACKED.with(|followed| {
            if let Some(followed) = followed.borrow().as_ref() {
                followed.input.note_session(&note, heard, session.as_deref());
            }
        });
    }

    #[cfg(test)]
    mod tests {
        use std::{cell::RefCell, rc::Rc};

        use serde_json::{Value, json};
        use wings_plugin::{host, task};

        use super::take_over;
        use crate::chat;

        const SESSION: &str = "11111111-2222-4333-8444-555555555555";

        type Calls = Rc<RefCell<Vec<(String, Value)>>>;

        /// Wings, as far as the chat asks it: `processes` lists `listed`, every other call is answered with null, and what
        /// was called is kept.
        fn wings(listed: Value) -> Calls {
            let calls = Calls::default();
            let kept = calls.clone();
            host::testing::answer(move |method, params| {
                kept.borrow_mut().push((method.to_owned(), params.clone()));
                Ok(if method == "processes" { listed.clone() } else { Value::Null })
            });
            calls
        }

        fn called(calls: &Calls, method: &str) -> Vec<Value> {
            calls.borrow().iter().filter(|(name, _)| name == method).map(|(_, params)| params.clone()).collect()
        }

        #[test]
        fn a_chat_takes_over_the_claude_code_wings_kept_for_its_session_and_starts_none() {
            let resume = format!("--resume={SESSION}");
            let calls = wings(json!([{ "id": "left-0", "token": "process-1", "program": "claude", "args": ["-p", resume], "cwd": "/p", "note": null, "kept": 0, "session": SESSION }]));
            assert!(task::block_on(take_over(Some(SESSION.into()))));
            assert_eq!(called(&calls, "processes")[0], json!({ "session": SESSION }), "it asks whether its session runs");
            assert_eq!(called(&calls, "adopt").len(), 1);
            assert!(called(&calls, "spawn").is_empty());
            assert_eq!(chat::with(|c| c.session.id.clone()).as_deref(), Some(SESSION));
            // The header's account button needs the accounts, which a chat that took over still asks for.
            task::block_on(async {});
            assert_eq!(called(&calls, "claudeAccountChoices").len(), 1, "{:?}", calls.borrow().iter().map(|(name, _)| name.clone()).collect::<Vec<_>>());
            assert_eq!(chat::with(|c| c.trust.answer), None);
        }

        /// After an update of the plugin, a chat whose Claude Code started without the folder's trust still says so.
        #[test]
        fn a_chat_that_takes_over_a_claude_code_started_without_trust_keeps_that_answer() {
            let calls = wings(json!([{ "id": "left-0", "token": "process-1", "program": "claude", "args": ["-p", "--ignore-persisted-trust"], "cwd": "/p", "note": null, "kept": 0, "session": SESSION }]));
            assert!(task::block_on(take_over(Some(SESSION.into()))));
            assert_eq!(called(&calls, "adopt").len(), 1);
            assert_eq!(chat::with(|c| c.trust.answer), Some(false));
        }

        #[test]
        fn a_chat_starts_no_claude_code_on_a_session_another_one_runs() {
            let calls = wings(json!([{ "elsewhere": true, "session": SESSION }]));
            assert!(task::block_on(take_over(Some(SESSION.into()))), "nothing for the chat to start");
            assert!(called(&calls, "adopt").is_empty() && called(&calls, "spawn").is_empty());
            assert!(chat::with(|c| matches!(&c.state, chat::State::Failed(why) if why.contains("already running this session"))));
        }

        /// Wings with the Claude Code plugin on: `processes` lists `listed`, the plugin answers `start` with the key `k1`
        /// and `attach` with `attached`, and every other call is answered with null and kept.
        fn wings_with_provider(listed: Value, attached: Value) -> Calls {
            let calls = Calls::default();
            let kept = calls.clone();
            host::testing::answer(move |method, params| {
                kept.borrow_mut().push((method.to_owned(), params.clone()));
                if method == "processes" {
                    return Ok(listed.clone());
                }
                Ok(crate::link::testing::answer_attaching(method, params, attached.clone()).unwrap_or(Value::Null))
            });
            calls
        }

        fn provider_calls(calls: &Calls, method: &str) -> Vec<Value> {
            called(calls, "callProvider").into_iter().filter(|call| call["method"] == method).collect()
        }

        /// Wings hands the page the frames of the sessions it follows, as it does a real one.
        fn frames(frames: Value) {
            host::testing::deliver("sessionFrames", 0, &frames);
        }

        fn line(n: u64, line: Value) -> Value {
            json!({ "provider": crate::link::PROVIDER, "frame": { "session": "k1", "seq": n + 1, "type": "x.claude.line", "n": n, "line": line } })
        }

        fn init(id: &str) -> Value {
            json!({ "type": "system", "subtype": "init", "session_id": id, "model": "claude-opus", "permissionMode": "default", "cwd": "/p", "tools": [] })
        }

        /// With the Claude Code plugin on, a new chat has it start Claude Code and follows the session: what it prints
        /// comes as frames, the tab keeps the key, writes go to the plugin, and its end ends the chat.
        #[test]
        fn a_chat_runs_its_claude_code_through_the_claude_code_plugin() {
            let calls = wings_with_provider(json!([]), json!({ "running": true, "heard": 0, "lines": [], "args": [] }));
            crate::link::listen();
            chat::launch_with(None, crate::fork::Launch::default());
            task::block_on(async {});
            assert!(called(&calls, "spawn").is_empty(), "the page starts no program itself");
            let start = &provider_calls(&calls, "start")[0];
            assert_eq!(start["provider"], crate::link::PROVIDER);
            let flags = start["params"]["flags"].as_array().unwrap();
            assert!(!flags.iter().any(|flag| flag == "-p"), "the plugin adds its own: {flags:?}");
            assert_eq!(called(&calls, "followSession")[0], json!({ "provider": crate::link::PROVIDER, "session": "k1" }));
            assert_eq!(called(&calls, "setTabState").last().unwrap()["state"]["claudeCodeSession"], "k1");
            frames(json!([line(0, init(SESSION))]));
            task::block_on(async {});
            assert_eq!(chat::with(|c| c.session.id.clone()).as_deref(), Some(SESSION));
            // A frame of a line the page heard already is heard once.
            frames(json!([line(0, init("other"))]));
            task::block_on(async {});
            assert_eq!(chat::with(|c| c.session.id.clone()).as_deref(), Some(SESSION));
            let writes: Vec<Value> = provider_calls(&calls, "ext").into_iter().filter(|call| call["params"]["name"] == "write").collect();
            assert!(writes.iter().all(|write| write["params"]["session"] == "k1"));
            frames(json!([{ "provider": crate::link::PROVIDER, "frame": { "session": "k1", "seq": 2, "type": "x.claude.exit", "exit": { "code": 0 } } }]));
            task::block_on(async {});
            assert!(chat::with(|c| c.input.is_none() && matches!(c.state, chat::State::Ended)));
        }

        /// The Claude Code plugin sends neutral frames beside its lines; a chat that reads the lines doesn't draw them too.
        #[test]
        fn the_neutral_frames_beside_the_lines_are_not_drawn_twice() {
            wings_with_provider(json!([]), json!({ "running": true, "heard": 0, "lines": [], "args": [] }));
            crate::link::listen();
            chat::launch_with(None, crate::fork::Launch::default());
            task::block_on(async {});
            frames(json!([line(0, init(SESSION))]));
            task::block_on(async {});
            let before = chat::with(|c| c.session.items.len());
            let neutral = |seq: u64, kind: &str, extra: Value| {
                let mut frame = json!({ "session": "k1", "seq": seq, "type": kind });
                frame.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
                json!({ "provider": crate::link::PROVIDER, "frame": frame })
            };
            frames(json!([
                neutral(5, "turn.started", json!({})),
                neutral(6, "item.updated", json!({ "item": { "id": "m1", "kind": "agent_message", "text": "hello" } })),
            ]));
            task::block_on(async {});
            assert_eq!(chat::with(|c| c.session.items.len()), before);
        }

        /// A tab whose page closed while the Claude Code plugin ran its Claude Code (an update of the chat, a restart of
        /// Wings) follows it again: from the lines no page said it had, with the note the page before kept, and starts
        /// none.
        #[test]
        fn a_chat_follows_the_claude_code_the_plugin_still_runs_for_it() {
            let lines = json!([init(SESSION)]);
            let calls = wings_with_provider(json!([]), json!({ "running": true, "claude_session": SESSION, "note": null, "heard": 5, "lines": lines, "args": ["-p"] }));
            crate::link::listen();
            // It follows until Claude Code ends, which it doesn't here.
            task::spawn(async { assert!(crate::reattach::follow_again("k1", None).await) });
            task::block_on(async {});
            assert!(provider_calls(&calls, "start").is_empty() && called(&calls, "spawn").is_empty());
            assert_eq!(chat::with(|c| c.session.id.clone()).as_deref(), Some(SESSION));
            assert!(chat::with(|c| matches!(c.state, chat::State::Running)));
            // Line 5 was in what `attach` gave; line 6 is new.
            frames(json!([line(5, init("stale")), line(6, json!({ "type": "system", "subtype": "status", "status": "requesting" }))]));
            task::block_on(async {});
            assert_eq!(chat::with(|c| c.session.id.clone()).as_deref(), Some(SESSION));
            assert!(chat::with(|c| c.session.working), "the new line was heard");
        }

        /// A long turn's lines come in pieces: all of them in one answer had Wings stop every Claude the plugin ran.
        #[test]
        fn a_chat_that_follows_again_takes_a_long_turns_lines_in_pieces() {
            let calls = Calls::default();
            let kept = calls.clone();
            host::testing::answer(move |method, params| {
                kept.borrow_mut().push((method.to_owned(), params.clone()));
                if params["params"]["name"] == "lines" {
                    let reply = json!({ "type": "assistant", "uuid": "a7", "message": { "id": "m7", "content": [{ "type": "text", "text": "Both done." }] } });
                    return Ok(json!({ "lines": [reply], "more": false }));
                }
                let attached = json!({ "running": true, "claude_session": SESSION, "note": null, "heard": 5, "lines": [init(SESSION), { "type": "system" }], "more": true, "args": ["-p"] });
                Ok(crate::link::testing::answer_attaching(method, params, attached).unwrap_or(Value::Null))
            });
            task::spawn(async { assert!(crate::reattach::follow_again("k1", None).await) });
            task::block_on(async {});
            let asked: Vec<Value> = provider_calls(&calls, "ext").into_iter().filter(|call| call["params"]["name"] == "lines").map(|call| call["params"]["from"].clone()).collect();
            assert_eq!(asked, [json!(7)]);
            assert!(chat::with(|c| format!("{:?}", c.session.items).contains("Both done.")));
        }

        /// The Claude Code before was still writing its last reply as the chat, having read the transcript, started it
        /// again: that reply never showed.
        #[test]
        fn a_chat_that_starts_again_shows_what_the_claude_code_before_wrote_after_it_read_the_transcript() {
            let entry = |uuid: &str, kind: &str, at: &str, content: Value| json!({ "type": kind, "uuid": uuid, "timestamp": format!("2026-01-05T10:00:{at}Z"), "message": { "id": uuid, "role": kind, "content": content } });
            let mut entries = vec![
                entry("u1", "user", "00", json!("Is it slower?")),
                entry("a1", "assistant", "05", json!([{ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "ls" } }])),
            ];
            let read = json!(entries);
            entries.push(entry("u2", "user", "06", json!([{ "type": "tool_result", "tool_use_id": "t1", "content": "out" }])));
            entries.push(entry("a2", "assistant", "09", json!([{ "type": "text", "text": "It isn't slower." }])));
            // The new one's own first message, which its line brings.
            entries.push(entry("n1", "assistant", "20", json!([{ "type": "text", "text": "Going on." }])));
            let grown = json!(entries);
            let calls = Calls::default();
            let kept = calls.clone();
            host::testing::answer(move |method, params| {
                kept.borrow_mut().push((method.to_owned(), params.clone()));
                if method == "transcript" {
                    let started = kept.borrow().iter().any(|(_, params)| params["method"] == "start");
                    return Ok(if started { grown.clone() } else { read.clone() });
                }
                Ok(crate::link::testing::answer(method, params).unwrap_or(Value::Null))
            });
            crate::link::listen();
            chat::launch_with(Some(SESSION.into()), crate::fork::Launch::default());
            task::block_on(async {});
            assert!(chat::with(|c| matches!(c.state, chat::State::Running)), "the chat doesn't wait for it");
            frames(json!([line(0, json!({ "type": "assistant", "uuid": "n1", "message": { "id": "n1", "content": [{ "type": "text", "text": "Going on." }] } }))]));
            task::block_on(async {});
            let shown = chat::with(|c| {
                assert_eq!(c.session.turn_tools().filter(|tool| c.session.was_interrupted(tool)).count(), 0, "the command ended");
                format!("{:?}", c.session.items)
            });
            assert_eq!((shown.matches("It isn't slower.").count(), shown.matches("Going on.").count()), (1, 1), "{shown}");
            assert!(shown.find("It isn't slower.") < shown.find("Going on."), "{shown}");
        }

        /// What the page before kept of a chat whose Claude Code took the attach.
        fn note_of_an_attached_chat() -> Value {
            let mut session = crate::session::Session::default();
            let mut track = super::super::Track::default();
            let attached = json!({ "type": "control_response", "response": { "subtype": "success", "request_id": crate::mods::ATTACH, "response": { "surfaces": ["desktop"] } } });
            session.take_in(&attached);
            track.heard(&mut session, &attached).unwrap().0
        }

        /// How often Claude Code was asked for the field that takes your messages straight to a subagent (`direct.rs`).
        fn asked_for_the_direct_field(calls: &Calls) -> usize {
            crate::link::testing::writes(&calls.borrow()).iter().filter(|text| text.contains(&format!("\"instance_id\":\"{}\"", crate::direct::PANE))).count()
        }

        /// After an update your messages to subagents went through the main Claude: the field was only asked for as the next
        /// line came, which in a chat that waits for you is after your message.
        #[test]
        fn a_chat_that_follows_again_asks_for_what_its_mods_show_at_once() {
            let calls = wings_with_provider(json!([]), json!({ "running": true, "claude_session": SESSION, "note": note_of_an_attached_chat(), "heard": 5, "lines": [], "args": ["-p"] }));
            crate::link::listen();
            task::spawn(async { assert!(crate::reattach::follow_again("k1", None).await) });
            task::block_on(async {});
            assert_eq!(asked_for_the_direct_field(&calls), 1);
        }

        /// The same while Claude works: a line that came as the page read the transcript was heard before the page could write,
        /// and what was to be asked for then was never asked for.
        #[test]
        fn a_line_that_comes_as_a_chat_follows_again_leaves_nothing_of_its_mods_unasked() {
            let calls = Calls::default();
            let kept = calls.clone();
            let note = note_of_an_attached_chat();
            host::testing::answer(move |method, params| {
                kept.borrow_mut().push((method.to_owned(), params.clone()));
                if method == "transcript" {
                    frames(json!([line(5, json!({ "type": "system", "subtype": "status", "status": "requesting" }))]));
                }
                let attached = json!({ "running": true, "claude_session": SESSION, "note": note, "heard": 5, "lines": [], "args": ["-p"] });
                Ok(crate::link::testing::answer_attaching(method, params, attached).unwrap_or(Value::Null))
            });
            crate::link::listen();
            task::spawn(async { assert!(crate::reattach::follow_again("k1", None).await) });
            task::block_on(async {});
            assert!(called(&calls, "transcript").len() == 1 && chat::with(|c| c.session.working), "the line came meanwhile, and was heard");
            assert_eq!(asked_for_the_direct_field(&calls), 1);
        }

        /// You allowed a call, and Wings restarted before it ran: Claude Code goes on asking until it is told to stop, and a call
        /// it asked about with no page there waits, or is refused in the end. One the page before answered isn't answered twice.
        #[test]
        fn a_chat_that_follows_again_answers_the_call_that_waits_and_has_claude_code_stop_asking() {
            let asked = |id: &str| json!({ "type": "control_request", "request_id": format!("q-{id}"), "request": { "subtype": "hook_callback", "callback_id": crate::pass::CALLBACK, "input": { "tool_name": "Bash", "tool_use_id": id, "tool_input": { "command": "ls" } } } });
            let ran = json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": "a" }] } });
            let mut before = crate::session::Session::default();
            before.passes.asking = true;
            let (note, _) = super::super::Track::default().note(&before, false).unwrap();
            let calls = wings_with_provider(json!([]), json!({ "running": true, "claude_session": SESSION, "note": note, "heard": 5, "lines": [init(SESSION), asked("t1"), ran, asked("t2")], "args": ["-p"] }));
            crate::link::listen();
            task::spawn(async { assert!(crate::reattach::follow_again("k1", None).await) });
            task::block_on(async {});
            let written = crate::link::testing::writes(&calls.borrow()).join("");
            assert!(written.contains(r#""hooks":{}"#) && written.contains("q-t2") && !written.contains("q-t1"), "{written}");
        }

        /// A chat that follows its Claude Code again works in the worktree Claude Code moved the session to, though the tab
        /// was saved in the folder it started in.
        #[test]
        fn a_chat_that_follows_again_works_in_the_worktree_its_session_moved_to() {
            let call = json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "w1", "name": "EnterWorktree", "input": {} }] } });
            let entered = json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "w1", "content": "Entered" }] }, "tool_use_result": { "worktreePath": "/p-worktrees/badge" } });
            let lines = json!([init(SESSION), call, entered]);
            let calls = wings_with_provider(json!([]), json!({ "running": true, "claude_session": SESSION, "note": null, "heard": 5, "lines": lines, "args": ["-p"] }));
            crate::link::listen();
            chat::with(|c| c.cwd = "/p".into());
            task::spawn(async { assert!(crate::reattach::follow_again("k1", None).await) });
            task::block_on(async {});
            assert_eq!(chat::with(|c| c.cwd.clone()), "/p-worktrees/badge");
            assert_eq!(called(&calls, "setTabState").last().unwrap()["state"]["cwd"], "/p-worktrees/badge", "it opens there again");
        }

        /// A chat that went into a worktree before Wings could move tabs asks as it follows its Claude Code again, so its
        /// tab leaves the project it started in for the worktree's.
        #[test]
        fn a_chat_already_in_its_worktree_moves_its_tab_there_as_it_follows_again() {
            let call = json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "w1", "name": "EnterWorktree", "input": {} }] } });
            let entered = json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "w1", "content": "Entered" }] }, "tool_use_result": { "worktreePath": "/p-worktrees/badge" } });
            let lines = json!([init(SESSION), call, entered]);
            let calls = wings_with_provider(json!([]), json!({ "running": true, "claude_session": SESSION, "note": null, "heard": 5, "lines": lines, "args": ["-p"] }));
            crate::link::listen();
            chat::with(|c| c.cwd = "/p-worktrees/badge".into());
            task::spawn(async { assert!(crate::reattach::follow_again("k1", None).await) });
            task::block_on(async {});
            assert_eq!(called(&calls, "moveTab").last().map(|params| params["folder"].clone()), Some(json!("/p-worktrees/badge")));
        }

        /// A chat whose page ran its Claude Code itself when Wings was updated to one with the Claude Code plugin takes it
        /// over as before, and the plugin starts none on its session.
        #[test]
        fn a_chat_running_at_the_update_carries_on_with_its_own_claude_code() {
            let resume = format!("--resume={SESSION}");
            let calls = wings_with_provider(
                json!([{ "id": "left-0", "token": "process-1", "program": "claude", "args": ["-p", resume], "cwd": "/p", "note": null, "kept": 0, "session": SESSION }]),
                json!({ "running": false }),
            );
            assert!(task::block_on(take_over(Some(SESSION.into()))));
            assert_eq!(called(&calls, "adopt").len(), 1);
            assert!(provider_calls(&calls, "start").is_empty());
        }

        /// Without the Claude Code plugin the chat starts nothing, and says what to turn on.
        #[test]
        fn a_chat_without_the_claude_code_plugin_starts_nothing_and_says_so() {
            let calls = wings(json!([]));
            chat::launch_with(Some(SESSION.into()), crate::fork::Launch::default());
            task::block_on(async {});
            assert!(called(&calls, "spawn").is_empty() && called(&calls, "callProvider").is_empty());
            assert!(chat::with(|c| matches!(&c.state, chat::State::Failed(why) if why == chat::NO_PROVIDER)));
        }

        /// A double click launched twice before the first start: two Claude Codes ran the session, and the tab followed one.
        #[test]
        fn a_chat_launched_twice_at_once_starts_one_claude_code_with_the_first_message() {
            let calls = wings_with_provider(json!([]), json!({ "running": true, "heard": 0, "lines": [], "args": [] }));
            chat::with(|c| c.first_prompt = Some("carry on".into()));
            chat::launch_with(Some(SESSION.into()), crate::fork::Launch::default());
            chat::launch_with(Some(SESSION.into()), crate::fork::Launch::default());
            task::block_on(async {});
            let spawned = crate::link::testing::spawned(&calls.borrow());
            assert_eq!(spawned.len(), 1);
            assert!(spawned[0]["input"].as_str().unwrap().contains("carry on"), "{}", spawned[0]["input"]);
        }

        /// Wings where the Claude Code plugin answers every start with the key `k0`: the first `new` ones as started, the
        /// rest as running the session already with no chat following it. `launched` runs as the first start is on its way.
        fn wings_handing_back(new: usize, launched: impl Fn() + 'static) -> Calls {
            let calls = Calls::default();
            let kept = calls.clone();
            host::testing::answer(move |method, params| {
                kept.borrow_mut().push((method.to_owned(), params.clone()));
                if params["method"] == "start" {
                    let starts = crate::link::testing::spawned(&kept.borrow()).len();
                    if starts == 1 {
                        launched();
                    }
                    return Ok(json!({ "session": "k0", "running": starts > new }));
                }
                let attached = json!({ "running": true, "claude_session": SESSION, "heard": 0, "lines": [], "args": [] });
                Ok(crate::link::testing::answer_attaching(method, params, attached).unwrap_or(Value::Null))
            });
            calls
        }

        fn stops(calls: &Calls) -> Vec<Value> {
            provider_calls(calls, "ext").into_iter().filter(|call| call["params"]["name"] == "stop").collect()
        }

        /// A tab started its session again while the Claude Code it started before its page was replaced still ran:
        /// two ran the session, and the tab followed neither. It follows that one, and sends its message to it.
        #[test]
        fn a_chat_handed_the_claude_code_that_runs_its_session_follows_it_and_sends_the_first_message() {
            let calls = wings_handing_back(0, || {});
            chat::with(|c| c.first_prompt = Some("carry on".into()));
            chat::launch_with(Some(SESSION.into()), crate::fork::Launch::default());
            task::block_on(async {});
            assert!(chat::with(|c| matches!(&c.input, Some(crate::link::Input::Provider(key)) if key == "k0")));
            assert!(crate::link::testing::writes(&calls.borrow()).iter().any(|text| text.contains("carry on")));
        }

        /// A second click landed while the first start was on its way: the first stopped the Claude Code it started, which
        /// the second was following.
        #[test]
        fn a_chat_launched_again_as_it_started_follows_the_claude_code_it_started() {
            let calls = wings_handing_back(1, || chat::launch_with(Some(SESSION.into()), crate::fork::Launch::default()));
            chat::launch_with(Some(SESSION.into()), crate::fork::Launch::default());
            task::block_on(async {});
            assert!(stops(&calls).is_empty(), "{:?}", stops(&calls));
            assert!(chat::with(|c| matches!(&c.input, Some(crate::link::Input::Provider(key)) if key == "k0")));
        }

        #[test]
        fn a_chat_resuming_a_session_has_the_claude_code_plugin_start_it_with_remote_control_on() {
            let calls = wings_with_provider(json!([]), json!({ "running": true, "heard": 0, "lines": [], "args": [] }));
            chat::launch_with(Some(SESSION.into()), crate::fork::Launch::default());
            task::block_on(async {});
            let spawned = crate::link::testing::spawned(&calls.borrow());
            assert_eq!(spawned.len(), 1);
            assert!(called(&calls, "spawn").is_empty());
            assert!(spawned[0]["flags"].as_array().unwrap().contains(&json!(format!("--resume={SESSION}"))));
            // Remote Control is on in every new chat unless you turned the setting off.
            assert!(spawned[0]["input"].as_str().unwrap().contains(r#""enabled":true,"subtype":"remote_control""#), "{}", spawned[0]["input"]);
            assert_eq!(chat::with(|c| c.session.remote.clone()), crate::remote::Remote::Connecting);
        }

        const HOME: &str = "/home/u/Wings Projects/Shop";

        /// Starts this chat's Claude Code as Wings, with the home `HOME` called Shop, going on with `resume` whose transcript
        /// is `transcript`, and gives the control requests it opens with, in order.
        fn opening_requests(resume: Option<&str>, transcript: Value) -> Vec<Value> {
            let calls = Calls::default();
            let kept = calls.clone();
            host::testing::answer(move |method, params| {
                kept.borrow_mut().push((method.to_owned(), params.clone()));
                match method {
                    "projects" => Ok(json!([{ "id": HOME, "name": "Shop", "path": HOME, "home": { "repos": ["/work/shop-web"] } }])),
                    "transcript" => Ok(transcript.clone()),
                    _ => Ok(crate::link::testing::answer_attaching(method, params, json!({ "running": true, "heard": 0, "lines": [], "args": [] })).unwrap_or(Value::Null)),
                }
            });
            chat::launch_with(resume.map(str::to_owned), crate::fork::Launch::default());
            task::block_on(async {});
            let spawned = crate::link::testing::spawned(&calls.borrow());
            let input = spawned[0]["input"].as_str().unwrap().to_owned();
            input.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).filter(|line| line["type"] == "control_request").map(|line| line["request"].clone()).collect()
        }

        #[test]
        fn a_thread_starts_named_after_its_title_and_on_claude_ai_under_the_projects_name() {
            crate::threads::kv::set(&crate::threads::thread_key(HOME, "t1"), &json!({ "title": "Add a cart badge", "home": HOME }));
            chat::with(|c| c.thread = Some(("t1".into(), HOME.into())));
            let asked = opening_requests(None, Value::Null);
            let renamed = asked.iter().position(|request| request["subtype"] == "rename_session").expect("the session is named");
            assert_eq!(asked[renamed], json!({ "subtype": "rename_session", "title": "Add a cart badge", "source": "host" }));
            let remote = asked.iter().position(|request| request["subtype"] == "remote_control").unwrap();
            assert_eq!(asked[remote], json!({ "subtype": "remote_control", "enabled": true, "name": "Shop · Add a cart badge" }));
            assert!(renamed < remote, "named before Remote Control takes a name");
            // Once Claude Code takes the name, the tab and the Agents row are the thread's title, not its task.
            let answer = json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "rename-session-1" } });
            chat::with(|c| drop(c.session.hear(&answer)));
            assert_eq!(chat::with(|c| chat::name(c)).as_deref(), Some("Add a cart badge"));
        }

        #[test]
        fn a_thread_whose_session_has_a_name_of_its_own_keeps_it() {
            crate::threads::kv::set(&crate::threads::thread_key(HOME, "t1"), &json!({ "title": "Add a cart badge", "home": HOME }));
            chat::with(|c| c.thread = Some(("t1".into(), HOME.into())));
            let asked = opening_requests(Some(SESSION), json!([{ "type": "custom-title", "customTitle": "Cart badge, take two" }]));
            assert!(!asked.iter().any(|request| request["subtype"] == "rename_session"));
            assert_eq!(asked.iter().find(|request| request["subtype"] == "remote_control").unwrap()["name"], "Shop · Add a cart badge");
        }

        #[test]
        fn a_project_chat_is_on_claude_ai_under_the_projects_name() {
            chat::with(|c| c.home = Some(HOME.into()));
            let asked = opening_requests(None, Value::Null);
            assert!(!asked.iter().any(|request| request["subtype"] == "rename_session"), "only a thread is named");
            assert_eq!(asked.iter().find(|request| request["subtype"] == "remote_control").unwrap()["name"], "Shop", "no title of its own yet");
            assert_eq!(crate::remote::project_name("Shop", Some("Saved carts")), "Shop · Saved carts");
        }
    }
}

#[cfg(feature = "chat")]
pub use page::{follow_again, heard, started, sync, take_over};

#[cfg(test)]
mod tests {
    use super::*;

    /// A turn as Claude Code 2.1.327 printed it.
    const TURN: &str = include_str!("../../../claude-code/parse/tests/turn.jsonl");

    fn lines(text: &str) -> Vec<Value> {
        text.lines().filter(|line| !line.trim().is_empty()).map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    fn first(written: &str) -> Value {
        serde_json::from_str(written.lines().next().unwrap()).unwrap()
    }

    /// Claude Code's echo of a message you sent, as `--replay-user-messages` prints it.
    fn echo(sent: &Value) -> Value {
        json!({ "type": "user", "isReplay": true, "uuid": sent["uuid"], "message": sent["message"], "parent_tool_use_id": null })
    }

    /// The transcript entry Claude Code writes for a message it printed: the same message under the same uuid.
    fn entry(line: &Value) -> Value {
        json!({ "type": line["type"], "uuid": line["uuid"], "message": line["message"] })
    }

    fn ask(id: &str) -> Value {
        json!({ "type": "control_request", "request_id": id, "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "du -sh ." } } })
    }

    fn text_delta(text: &str) -> Value {
        json!({ "type": "stream_event", "event": { "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": text } }, "parent_tool_use_id": null })
    }

    /// The page before: a turn that ended, then one that runs, where you allowed a command, Claude asks for another, and
    /// you queued a message. What it heard of Claude Code, the transcript Claude Code wrote, the note it kept, and the
    /// lines Wings kept past it.
    struct Before {
        session: Session,
        entries: Vec<Value>,
        note: Value,
        kept: Vec<Value>,
    }

    /// The page before as it hears Claude Code: what it printed, the note last kept, and how many lines Wings let go of.
    struct Page {
        session: Session,
        track: Track,
        printed: Vec<Value>,
        note: Value,
        forgot: u64,
    }

    impl Page {
        fn hear(&mut self, line: Value) {
            self.session.hear(&line);
            if let Some((note, heard)) = self.track.heard(&mut self.session, &line) {
                self.note = note;
                self.forgot = heard.unwrap_or(self.forgot);
            }
            self.printed.push(line);
        }

        /// What the chat notes after a write of yours.
        fn sync(&mut self) {
            if let Some((note, _)) = self.track.note(&self.session, false) {
                self.note = note;
            }
        }
    }

    fn requesting() -> Value {
        json!({ "type": "system", "subtype": "status", "status": "requesting" })
    }

    fn before() -> Before {
        let mut page = Page { session: Session::default(), track: Track::default(), printed: Vec::new(), note: Value::Null, forgot: 0 };
        let mut entries = Vec::new();
        page.hear(json!({ "type": "control_response", "response": { "subtype": "success", "request_id": session::INITIALIZE, "response": {
            "models": [{ "value": "haiku", "displayName": "Haiku", "resolvedModel": "claude-haiku-5-5" }], "commands": [{ "name": "review", "description": "Review" }] } } }));
        let one = first(&page.session.send("How many files?", &[], 1, 1));
        entries.push(entry(&one));
        page.hear(echo(&one));
        for line in lines(TURN) {
            if said(&line).is_some() {
                entries.push(entry(&line));
            }
            page.hear(line);
        }
        let two = first(&page.session.send("And their sizes?", &[], 2, 2));
        entries.push(entry(&two));
        page.hear(echo(&two));
        page.hear(requesting());
        page.hear(ask("r1"));
        page.session.allow("r1", false).unwrap();
        page.sync();
        page.hear(requesting());
        page.hear(text_delta("Checking the sizes"));
        page.hear(ask("r2"));
        page.session.queue("and the dates", Vec::new(), 3, 3);
        page.sync();
        let kept = page.printed[page.forgot as usize..].to_vec();
        Before { session: page.session, entries, note: page.note, kept }
    }

    #[test]
    fn a_page_that_takes_claude_code_over_shows_what_the_page_before_did_and_hears_on() {
        let before = before();
        assert!(before.session.working);
        let note = Note::read(&before.note).unwrap();
        // Wings let go of the turn that ended.
        assert!(before.kept.iter().all(|line| line["type"] != "result"));
        let mut after = Session::default();
        let mut track = rebuild(&mut after, &before.entries, Some(&note), &before.kept, false);
        assert_eq!(after.items, before.session.items);
        assert_eq!(after.live, "Checking the sizes");
        assert!(after.working);
        assert_eq!(after.queued, [Queued { uuid: before.session.queued[0].uuid.clone(), text: "and the dates".into(), images: Vec::new(), relayed: false, now: false }]);
        assert_eq!(after.commands.len(), 1, "Claude Code's answer to the opening, kept in the note");
        assert_eq!((after.model.as_deref(), after.cost), (before.session.model.as_deref(), before.session.cost));
        // It goes on with the same Claude Code: the queued message is read, Claude answers, and the turn ends.
        let queued = json!({ "type": "user", "isReplay": true, "uuid": after.queued[0].uuid, "parent_tool_use_id": null,
            "message": { "role": "user", "content": [{ "type": "text", "text": "and the dates" }] } });
        let answer = json!({ "type": "assistant", "uuid": "a-sizes", "parent_tool_use_id": null, "message": { "role": "assistant", "content": [{ "type": "text", "text": "4 KB each." }] } });
        let end = json!({ "type": "result", "subtype": "success", "is_error": false, "total_cost_usd": 0.01 });
        let mut forgot = None;
        for line in [queued, answer, end] {
            after.hear(&line);
            forgot = track.heard(&mut after, &line).and_then(|(_, heard)| heard).or(forgot);
        }
        assert!(!after.working && after.queued.is_empty());
        assert_eq!(after.items.iter().filter(|item| matches!(item, Item::User(_))).count(), 3);
        assert_eq!(after.items.last(), Some(&Item::Text("4 KB each.".into())));
        assert_eq!(forgot, Some(before.kept.len() as u64 + 3), "Wings may let go of all it kept and heard since");
    }

    /// A message another session sent was told of in a turn that ended, whose lines Wings let go of, so its card was lost.
    #[test]
    fn a_message_held_for_you_is_still_there_until_it_ended() {
        let hold = |id: &str, state: &str| json!({ "type": "system", "subtype": "peer_message_hold", "state": state, "hold_id": id, "from": "session_ab12", "can_deliver": true, "outcome": "denied" });
        let mut page = Page { session: Session::default(), track: Track::default(), printed: Vec::new(), note: Value::Null, forgot: 0 };
        for line in [hold("h1", "held"), hold("h2", "held"), hold("h2", "dropped"), json!({ "type": "result", "subtype": "success", "is_error": false })] {
            page.hear(line);
        }
        assert_eq!(page.forgot, 4, "Wings let go of the lines");
        let mut after = Session::default();
        rebuild(&mut after, &[], Note::read(&page.note).as_ref(), &[], false);
        assert_eq!(page.track.lasting.len(), 1, "the one that ended is let go of");
        assert_eq!(after.ops.held.iter().map(|held| held.id.as_str()).collect::<Vec<_>>(), ["h1"]);
    }

    #[test]
    fn the_questions_you_answered_stay_answered_and_the_one_that_waits_still_waits() {
        let before = before();
        let mut after = Session::default();
        rebuild(&mut after, &before.entries, Note::read(&before.note).as_ref(), &before.kept, false);
        let answers: Vec<_> = after.items.iter().filter_map(|item| match item { Item::Ask(ask) => Some((ask.request.as_str(), ask.answer)), _ => None }).collect();
        assert_eq!(answers, [("r1", Some(true)), ("r2", None)]);
        let open: Vec<&str> = after.conversation.requests.iter().map(|request| request.id.as_str()).collect();
        assert_eq!(open, ["r2"], "the card of the one answered is closed in the conversation too");
        assert!(after.alerts.is_empty(), "the page before told you already");
    }

    #[test]
    fn without_a_note_the_lines_since_claude_code_started_show_the_same() {
        let before = before();
        // A page of an older build keeps no note, so Wings keeps every line.
        let mut printed = vec![];
        let mut session = Session::default();
        let one = first(&session.send("How many files?", &[], 1, 1));
        printed.push(echo(&one));
        printed.extend(lines(TURN));
        let two = first(&session.send("And their sizes?", &[], 2, 2));
        printed.extend([echo(&two), requesting(), ask("r1"), requesting(), ask("r2")]);
        let mut after = Session::default();
        rebuild(&mut after, &before.entries, None, &printed, false);
        let users = after.items.iter().filter(|item| matches!(item, Item::User(_))).count();
        assert_eq!(users, 2, "each message once");
        let answers: Vec<_> = after.items.iter().filter_map(|item| match item { Item::Ask(ask) => Some((ask.request.as_str(), ask.answer)), _ => None }).collect();
        assert_eq!(answers, [("r1", Some(true)), ("r2", None)], "a question the turn went on past was answered");
        assert_eq!(after.conversation.requests.iter().map(|request| request.id.as_str()).collect::<Vec<_>>(), ["r2"]);
        assert!(after.working);
    }

    #[test]
    fn with_lines_let_go_of_the_transcript_says_what_was_said_and_nothing_shows_twice() {
        let before = before();
        let mut after = Session::default();
        rebuild(&mut after, &before.entries, Note::read(&before.note).as_ref(), &before.kept, true);
        let texts = after.items.iter().filter(|item| matches!(item, Item::Text(_))).count();
        let users = after.items.iter().filter(|item| matches!(item, Item::User(_))).count();
        assert_eq!((users, texts), (2, 1));
        assert!(after.working);
    }

    #[test]
    fn a_note_is_sent_when_something_in_it_changed_and_at_the_end_of_a_turn() {
        let mut session = Session::default();
        let mut track = Track::default();
        let status = requesting();
        session.hear(&status);
        assert!(track.heard(&mut session, &status).is_some(), "the first note");
        session.hear(&text_delta("Hi"));
        assert_eq!(track.heard(&mut session, &text_delta("Hi")), None, "nothing in it changed");
        let end = json!({ "type": "result", "subtype": "success", "is_error": false });
        session.hear(&end);
        let (note, heard) = track.heard(&mut session, &end).unwrap();
        assert_eq!(heard, Some(3));
        assert_eq!(Note::read(&note).unwrap(), Note::default());
        assert_eq!(Note::read(&json!({ "token": "x" })), None, "another page's note");
    }
}
