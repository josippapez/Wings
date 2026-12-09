//! Pages that follow a session. The Session chat's main hears every frame every provider streams; a page of the chat that
//! shows one session asks for that session's frames with `followSession` and stops with `unfollowSession`, or by closing.
//!
//! A provider streams as fast as its agent writes, a frame for every few characters of a reply, and a page builds its
//! whole tree for every message it gets. So a page is never handed a frame at a time: the frames for it wait here and go
//! as one `sessionFrames` message, at most one every `BATCH_EVERY`, the pace the SDK settles process output at. The
//! first frame after a quiet spell goes at once, so a page that follows a slow stream sees each frame with no delay. The
//! pace is the host's, not the SDK's, since a plugin from outside can't be relied on to settle what it is sent.
//!
//! Each following page has one thread, which sleeps until a frame comes for it and ends when the page stops following
//! or closes. Handing a frame on never waits for a page: a provider's `sendFrame` only queues it here.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use serde_json::Value;

use super::{FrameLink, Role, calls::session_follow_params};
use crate::page::runtime::{Delivery, Inbox, Message};

/// The least time between two batches a page is handed: the SDK's `OUTPUT_FRAME_MS`, so a page builds at most some 30
/// times a second however fast a provider streams.
pub(super) const BATCH_EVERY: Duration = Duration::from_millis(33);
/// The most frames that may wait for one page, as `MAX_BROADCASTS_BEHIND` holds a frame that is behind: past it the
/// provider's `sendFrame` fails, and the chat reads the session again.
const MAX_FRAMES_HELD: usize = 1024;
/// ... and the most bytes of them, as `MAX_BROADCAST_BYTES_BEHIND`: a frame may be 4 MB.
const MAX_BYTES_HELD: usize = 64 * 1024 * 1024;
/// The most sessions one page may follow at once. A chat page shows one, with a few subagents beside it.
const MAX_SESSIONS: usize = 256;

/// The pages of a plugin that follow sessions, by frame.
#[derive(Default)]
pub(super) struct Follows(Mutex<HashMap<u64, Arc<Follower>>>);

/// One following page: what waits for it, and how its thread is woken.
struct Follower {
    held: Mutex<Held>,
    wake: Condvar,
}

/// A frame waiting for a page: the provider and session it is of, and its JSON `{ provider, frame }`.
struct Waiting {
    provider: String,
    session: String,
    text: String,
}

#[derive(Default)]
struct Held {
    /// The `(provider, session)` pairs the page follows.
    sessions: HashSet<(String, String)>,
    /// What waits for the next batch, oldest first.
    frames: Vec<Waiting>,
    /// The frames and bytes waiting or on their way, which the bounds count.
    count: usize,
    bytes: usize,
    /// When the last batch went.
    last: Option<Instant>,
    /// The page stopped following or closed: its thread ends.
    gone: bool,
}

impl super::Shared {
    /// Tells the providers of `sessions` no page follows any more to let go of them.
    pub(super) fn release_sessions(&self, sessions: Vec<(String, String)>) {
        let Some(access) = &self.access else { return };
        for (provider, session) in sessions {
            let (reply, _answer) = crate::page::runtime::Reply::channel();
            access.env.call_provider(&provider, "release", serde_json::json!({ "session": session }), reply);
        }
    }
}

/// `followSession` and `unfollowSession`, from a frame of the plugin.
pub(super) fn call(link: &FrameLink, method: &str, params: &Value) -> Result<String, String> {
    let shared = &link.shared;
    let Some(access) = &shared.access else {
        return Err(format!("{} is turned off or not installed", shared.config.id));
    };
    let (provider, session) = session_follow_params(access, method, params)?;
    if link.role != Role::Page {
        return Err("Only a page follows a session; main hears every frame already".into());
    }
    if method == "unfollowSession" {
        if shared.follows.unfollow(link.id, &provider, &session) {
            shared.release_sessions(vec![(provider, session)]);
        }
        return Ok("null".into());
    }
    let inbox = || shared.frames.lock().unwrap().iter().find(|frame| frame.id == link.id).map(|frame| frame.inbox.clone());
    shared.follows.follow(link.id, inbox, provider, session)?;
    Ok("null".into())
}

impl Follows {
    /// The page `frame` follows `session` of `provider` from now on, besides what it followed. Its first follow starts
    /// the thread that hands it its batches, on the page's inbox, which `inbox` finds while the page is open.
    fn follow(&self, frame: u64, inbox: impl FnOnce() -> Option<Inbox>, provider: String, session: String) -> Result<(), String> {
        let mut pages = self.0.lock().unwrap();
        let follower = match pages.get(&frame) {
            Some(follower) => follower.clone(),
            None => {
                // Found under the lock, so a page that closes leaves the plugin's frames before `forget` takes the lock,
                // or after this follow is in place for `forget` to end.
                let inbox = inbox().ok_or("The page isn't running")?;
                let follower = Arc::new(Follower { held: Mutex::default(), wake: Condvar::new() });
                let pacer = follower.clone();
                std::thread::Builder::new()
                    .name("session-follow".into())
                    .spawn(move || pace(&pacer, &inbox))
                    .map_err(|_| "Wings couldn't start to hand the page the session's frames")?;
                pages.insert(frame, follower.clone());
                follower
            }
        };
        let mut held = follower.held.lock().unwrap();
        if held.sessions.len() >= MAX_SESSIONS && !held.sessions.contains(&(provider.clone(), session.clone())) {
            return Err(format!("A page follows at most {MAX_SESSIONS} sessions at once"));
        }
        held.sessions.insert((provider, session));
        Ok(())
    }

    /// The page `frame` stops following `session` of `provider`: what of it waits is dropped, and once it follows
    /// nothing its thread ends. True when it followed the session and no other page does now, as `forget` says of the
    /// sessions of a page that closes: the provider is told of it (`release`).
    fn unfollow(&self, frame: u64, provider: &str, session: &str) -> bool {
        let mut pages = self.0.lock().unwrap();
        let Some(follower) = pages.get(&frame).cloned() else { return false };
        let mut held = follower.held.lock().unwrap();
        let key = (provider.to_owned(), session.to_owned());
        let followed = held.sessions.remove(&key);
        let (mut count, mut bytes) = (held.count, held.bytes);
        held.frames.retain(|waiting| {
            let keep = waiting.provider != provider || waiting.session != session;
            if !keep {
                count -= 1;
                bytes -= waiting.text.len();
            }
            keep
        });
        (held.count, held.bytes) = (count, bytes);
        if held.sessions.is_empty() {
            pages.remove(&frame);
            end(held, &follower);
        }
        followed && !pages.iter().any(|(other, page)| *other != frame && page.held.lock().unwrap().sessions.contains(&key))
    }

    /// How many pages follow a session now.
    #[cfg(test)]
    pub(super) fn following(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    /// The page `frame` closed: it follows nothing more. Answers the sessions it followed that no other page of the plugin
    /// follows now, which their providers are told of (`release`).
    pub(super) fn forget(&self, frame: u64) -> Vec<(String, String)> {
        let mut pages = self.0.lock().unwrap();
        let Some(follower) = pages.remove(&frame) else { return Vec::new() };
        let held = follower.held.lock().unwrap();
        let mut released: Vec<(String, String)> = held.sessions.iter().cloned().collect();
        released.retain(|key| !pages.values().any(|other| other.held.lock().unwrap().sessions.contains(key)));
        end(held, &follower);
        released
    }

    /// Hands `text`, the JSON `{ provider, frame }` of a frame of `session` that `provider` streamed, to every page that
    /// follows that session, for its next batch. False when one of them has `MAX_FRAMES_HELD` frames or
    /// `MAX_BYTES_HELD` bytes waiting already, and misses it. Never waits for a page.
    pub(super) fn hand(&self, provider: &str, session: &str, text: &str) -> bool {
        let followers: Vec<Arc<Follower>> = self.0.lock().unwrap().values().cloned().collect();
        let key = (provider.to_owned(), session.to_owned());
        let mut taken = true;
        for follower in followers {
            let mut held = follower.held.lock().unwrap();
            if held.gone || !held.sessions.contains(&key) {
                continue;
            }
            if held.count >= MAX_FRAMES_HELD || held.bytes + text.len() > MAX_BYTES_HELD {
                taken = false;
                continue;
            }
            held.count += 1;
            held.bytes += text.len();
            held.frames.push(Waiting { provider: key.0.clone(), session: key.1.clone(), text: text.to_owned() });
            follower.wake.notify_one();
        }
        taken
    }
}

/// Ends a follower's thread, and lets go of what waited for its page.
fn end(mut held: MutexGuard<'_, Held>, follower: &Follower) {
    held.gone = true;
    held.frames.clear();
    follower.wake.notify_one();
}

/// The thread of one following page: hands it what waits as one batch, at most one every `BATCH_EVERY`, until the page
/// stops following. A batch its inbox has no room for goes again on the next tick; a page that stopped gets no more.
fn pace(follower: &Follower, inbox: &Inbox) {
    let mut held = follower.held.lock().unwrap();
    loop {
        if held.gone {
            return;
        }
        if held.frames.is_empty() {
            held = follower.wake.wait(held).unwrap();
            continue;
        }
        let since = held.last.map_or(BATCH_EVERY, |last| last.elapsed());
        if since < BATCH_EVERY {
            held = follower.wake.wait_timeout(held, BATCH_EVERY - since).unwrap().0;
            continue;
        }
        let batch = std::mem::take(&mut held.frames);
        held.last = Some(Instant::now());
        drop(held);
        let delivery = inbox.send_in_order(Message::SessionFrames, 0, batch_text(&batch));
        held = follower.held.lock().unwrap();
        match delivery {
            Delivery::Queued => {
                held.count -= batch.len();
                held.bytes -= batch.iter().map(|waiting| waiting.text.len()).sum::<usize>();
            }
            Delivery::Full if !held.gone => {
                // Ahead of what came while it was on its way, so one provider's frames stay in order.
                let came = std::mem::replace(&mut held.frames, batch);
                held.frames.extend(came);
            }
            Delivery::Full | Delivery::Stopped => return end(held, follower),
        }
    }
}

/// The JSON array of a batch's `{ provider, frame }` objects, in order.
fn batch_text(batch: &[Waiting]) -> String {
    let length = batch.iter().map(|waiting| waiting.text.len() + 1).sum::<usize>() + 1;
    let mut text = String::with_capacity(length);
    text.push('[');
    for (n, waiting) in batch.iter().enumerate() {
        if n > 0 {
            text.push(',');
        }
        text.push_str(&waiting.text);
    }
    text.push(']');
    text
}
