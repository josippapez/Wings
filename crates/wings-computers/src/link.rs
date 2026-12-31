//! The two sides of adding a computer, each at work on a thread of its own until it is dropped: `Finder` lists the
//! computers that show themselves and asks one, `Door` shows this one and says who asks.

use std::{
    collections::BTreeMap,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

use crate::{
    nearby::{Network, Published, Seen},
    pair::{nearby, Answer, Asker, Asking, Heard, Letting, Me, Nearby},
};

/// How long the other computer may take to show its key, its owner to answer, and Windows to install its SSH server.
const TO_SHOW: Duration = Duration::from_secs(20);
const TO_ANSWER: Duration = Duration::from_secs(180);
const TO_SET_UP: Duration = Duration::from_secs(900);
/// Windows takes a record back to change it, so one that is gone may be back at once.
const TO_COME_BACK: Duration = Duration::from_secs(5);
/// How long the asker says goodbye for.
const TO_LEAVE: Duration = Duration::from_secs(8);
/// How long an answer stays up for the asker to read it.
const TO_READ: Duration = Duration::from_secs(60);

enum Word {
    Seen(Result<Seen, String>),
    Ask(String),
    StopAsking,
    Working,
    Answer(Answer),
    End,
}

/// What the asking side hears.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    /// Every computer that shows itself now, by name.
    List(Vec<Nearby>),
    Number(String),
    /// The other computer's owner pressed Allow, and it is being set up.
    Allowed,
    Answer(Answer),
    Failed(String),
}

/// Starts `work` on a thread that ends when `End` is said.
fn work(name: &str, work: impl FnOnce(mpsc::Receiver<Word>, mpsc::Sender<Word>) + Send + 'static) -> mpsc::Sender<Word> {
    let (say, heard) = mpsc::channel();
    let own = say.clone();
    // Without a thread there is nobody to hear, and the page stays on "Looking".
    let _ = std::thread::Builder::new().name(name.into()).spawn(move || work(heard, own));
    say
}

/// The next word, or `None` when `until` came first.
fn next(heard: &mpsc::Receiver<Word>, until: Option<Instant>) -> Option<Word> {
    match until {
        Some(until) => match heard.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(word) => Some(word),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => Some(Word::End),
        },
        None => Some(heard.recv().unwrap_or(Word::End)),
    }
}

/// A question on its way: what is said, the record it is said in, and when to give up.
struct Question {
    asking: Asking,
    published: Box<dyn Published>,
    until: Instant,
}

/// Says that `question` is over, for as long as the other computer needs to hear it.
fn leave(network: &Arc<dyn Network>, me: &Me, question: Option<Question>) {
    let Some(question) = question else { return };
    let Ok(goodbye) = network.publish(&format!("wings-{}-end", me.id), &question.asking.goodbye()) else { return };
    drop(question);
    let _ = std::thread::Builder::new().name("wings-goodbye".into()).spawn(move || {
        std::thread::sleep(TO_LEAVE);
        drop(goodbye);
    });
}

pub struct Finder(mpsc::Sender<Word>);

impl Finder {
    /// Looks for computers. `ssh` is this Wings' public key, which the one asked lets in.
    pub fn new(network: Arc<dyn Network>, me: Me, ssh: String, say: impl Fn(Found) + Send + 'static) -> Finder {
        Finder(work("wings-finder", move |heard, own| {
            let _ears = match network.listen(Box::new(move |seen| drop(own.send(Word::Seen(seen))))) {
                Ok(ears) => ears,
                Err(why) => return say(Found::Failed(why)),
            };
            let mut seen: BTreeMap<String, Nearby> = BTreeMap::new();
            let mut told = None;
            let mut question: Option<Question> = None;
            loop {
                match next(&heard, question.as_ref().map(|q| q.until)) {
                    Some(Word::Seen(Err(why))) => say(Found::Failed(why)),
                    Some(Word::Seen(Ok(Seen::Gone(name)))) => {
                        // The one asked takes its record back each time it changes it.
                        let asked = question.as_ref().map(|q| &q.asking.to().id);
                        if seen.get(&name).is_some_and(|there| Some(&there.id) != asked) {
                            seen.remove(&name);
                        }
                    }
                    Some(Word::Seen(Ok(Seen::Here(name, record)))) => {
                        if let Some(there) = nearby(&record).filter(|there| there.id != me.id) {
                            seen.insert(name, there);
                        }
                        match question.as_mut().and_then(|q| q.asking.hear(&record)) {
                            // Under a new name: Windows hears of that at once, and of a changed record only seconds later.
                            Some(Heard::Number(number)) => {
                                let q = question.as_mut().unwrap();
                                match network.publish(&format!("wings-{}-asks", me.id), &q.asking.record()) {
                                    Ok(new) => {
                                        (q.published, q.until) = (new, Instant::now() + TO_ANSWER);
                                        say(Found::Number(number));
                                    }
                                    Err(why) => {
                                        question = None;
                                        say(Found::Failed(why));
                                    }
                                }
                            }
                            Some(Heard::Allowed) => {
                                question.as_mut().unwrap().until = Instant::now() + TO_SET_UP;
                                say(Found::Allowed);
                            }
                            Some(Heard::Answer(answer)) => {
                                leave(&network, &me, question.take());
                                say(Found::Answer(answer));
                            }
                            None => {}
                        }
                    }
                    Some(Word::Ask(id)) => {
                        // One question at a time: the one before is taken back.
                        leave(&network, &me, question.take());
                        let Some(asking) = seen.values().find(|there| there.id == id).and_then(|there| Asking::new(me.clone(), there.clone(), &ssh)) else {
                            say(Found::Failed("That computer isn't on your network any more.".into()));
                            continue;
                        };
                        match network.publish(&format!("wings-{}-ask", me.id), &asking.record()) {
                            Ok(published) => question = Some(Question { asking, published, until: Instant::now() + TO_SHOW }),
                            Err(why) => say(Found::Failed(why)),
                        }
                    }
                    Some(Word::StopAsking) => leave(&network, &me, question.take()),
                    Some(Word::End) => return leave(&network, &me, question.take()),
                    Some(Word::Working | Word::Answer(_)) => {}
                    None => {
                        let name = question.as_ref().map(|q| q.asking.to().name.clone());
                        leave(&network, &me, question.take());
                        if let Some(name) = name {
                            say(Found::Failed(format!("{name} didn't answer.")));
                        }
                    }
                }
                let mut list: Vec<Nearby> = seen.values().cloned().collect();
                list.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
                // Hidden and shown again, it may be there under both of its names for a moment.
                list.dedup_by(|a, b| a.id == b.id);
                if told.as_ref() != Some(&list) {
                    told = Some(list.clone());
                    say(Found::List(list));
                }
            }
        }))
    }

    /// Asks the computer `id` to let this one in.
    pub fn ask(&self, id: &str) {
        let _ = self.0.send(Word::Ask(id.to_owned()));
    }

    pub fn stop_asking(&self) {
        let _ = self.0.send(Word::StopAsking);
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        let _ = self.0.send(Word::End);
    }
}

/// What the side that lets others in hears.
#[derive(Clone, Debug, PartialEq)]
pub enum Knock {
    Asked(Asker, String),
    /// Whoever asked is gone.
    Withdrawn,
    /// The answer was read, or has been up long enough.
    Over,
    Failed(String),
}

pub struct Door(mpsc::Sender<Word>);

impl Door {
    /// Shows this computer to others until dropped or one has asked and is answered or gone, under a new name each time, as the one before may still be going.
    pub fn new(network: Arc<dyn Network>, me: Me, say: impl Fn(Knock) + Send + 'static) -> Door {
        Door(work("wings-door", move |heard, own| {
            let mut letting = Letting::new(me.clone());
            let mut published = match network.publish(&format!("wings-{}-{}", me.id, crate::encode(crate::random::<3>())), &letting.record()) {
                Ok(published) => published,
                Err(why) => return say(Knock::Failed(why)),
            };
            let _ears = match network.listen(Box::new(move |seen| drop(own.send(Word::Seen(seen))))) {
                Ok(ears) => ears,
                Err(why) => return say(Knock::Failed(why)),
            };
            // The name the asker's latest record is under, and when it is taken for gone.
            let mut asker = String::new();
            let mut gone: Option<Instant> = None;
            let mut answered: Option<Instant> = None;
            loop {
                let mut changed = false;
                match next(&heard, gone.into_iter().chain(answered).min()) {
                    Some(Word::Seen(Err(why))) => say(Knock::Failed(why)),
                    // Once Allow is pressed the question stays until it is answered, whatever the network says of it.
                    Some(Word::Seen(_)) if letting.is_working() => {}
                    Some(Word::Seen(Ok(Seen::Gone(name)))) => {
                        if letting.asker().is_some() && name == asker {
                            gone = gone.or(Some(Instant::now() + TO_COME_BACK));
                        }
                    }
                    Some(Word::Seen(Ok(Seen::Here(_, record)))) if letting.is_goodbye(&record) => gone = Some(Instant::now()),
                    Some(Word::Seen(Ok(Seen::Here(name, record)))) => {
                        let (new, asked) = letting.hear(&record);
                        if record.contains_key("ask") && record.get("id").map(String::as_str) == letting.asker() {
                            (asker, gone) = (name, None);
                        }
                        changed = new;
                        if let Some((who, number)) = asked {
                            say(Knock::Asked(who, number));
                        }
                    }
                    Some(Word::Working) => {
                        letting.working();
                        (gone, changed) = (None, true);
                    }
                    Some(Word::Answer(answer)) => {
                        letting.answer(&answer);
                        answered = Some(Instant::now() + TO_READ);
                        changed = true;
                    }
                    Some(Word::End) => return,
                    Some(Word::Ask(_) | Word::StopAsking) => {}
                    // One question a showing: another right after it could take its place under your hand.
                    None if answered.is_some() => return say(Knock::Over),
                    None if letting.is_asked() => return say(Knock::Withdrawn),
                    None => {
                        gone = None;
                        letting.reset();
                        changed = true;
                    }
                }
                if letting.is_worn_out() {
                    return say(Knock::Failed(
                        "Something on this network keeps asking to connect and stops before you can answer, so this PC is hidden again.".into(),
                    ));
                }
                if changed {
                    if let Err(why) = published.set(&letting.record()) {
                        say(Knock::Failed(why));
                    }
                }
            }
        }))
    }

    /// Allow was pressed: the asker is told this computer is being set up.
    pub fn working(&self) {
        let _ = self.0.send(Word::Working);
    }

    pub fn answer(&self, answer: Answer) {
        let _ = self.0.send(Word::Answer(answer));
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        let _ = self.0.send(Word::End);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{nearby::Pretend, pair::Opened, store::tests::KEY, Family};

    fn me(id: &str, name: &str) -> Me {
        Me { id: id.into(), name: name.into(), os: "Windows 11".into() }
    }

    fn wait<T>(heard: &mpsc::Receiver<T>) -> T {
        heard.recv_timeout(Duration::from_secs(3)).expect("nothing heard")
    }

    #[test]
    fn a_computer_is_found_asked_and_lets_the_other_in() {
        let network = Pretend::default();
        let (say, at_pc) = mpsc::channel();
        let door = Door::new(Arc::new(network.clone()), me("pc", "Gaming PC"), move |knock| drop(say.send(knock)));
        let (say, at_laptop) = mpsc::channel();
        let finder = Finder::new(Arc::new(network.clone()), me("laptop", "MacBook"), KEY.into(), move |found| drop(say.send(found)));
        let list = loop {
            let Found::List(list) = wait(&at_laptop) else { panic!("not a list") };
            if !list.is_empty() {
                break list;
            }
        };
        assert_eq!(list, [Nearby { id: "pc".into(), name: "Gaming PC".into(), os: "Windows 11".into() }]);
        finder.ask("pc");
        let Found::Number(number) = wait(&at_laptop) else { panic!("no number") };
        assert_eq!(wait(&at_pc), Knock::Asked(Asker { id: "laptop".into(), name: "MacBook".into(), key: KEY.into() }, number));
        door.working();
        assert_eq!(wait(&at_laptop), Found::Allowed);
        // Someone says goodbye in the laptop's name, to have the answer sealed for them instead.
        let session = network.records().into_iter().find_map(|record| (record.contains_key("ask")).then(|| record["s"].clone())).unwrap();
        let goodbye = [("ask", "pc"), ("id", "laptop"), ("s", session.as_str()), ("end", "1")].map(|(name, value)| (name.to_owned(), value.to_owned())).into();
        let _forged = network.publish("wings-forged", &goodbye).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(at_pc.try_recv().is_err());
        let opened = Opened {
            user: "sam".into(),
            port: 22,
            host_key: KEY.into(),
            os: "Windows 11".into(),
            family: Family::Windows,
            addresses: vec!["192.0.2.7".into()],
        };
        door.answer(Answer::Opened(opened.clone()));
        assert_eq!(wait(&at_laptop), Found::Answer(Answer::Opened(opened)));
        // It read the answer, so it no longer asks, and the PC stops waiting.
        assert_eq!(wait(&at_pc), Knock::Over);
    }

    #[test]
    fn a_question_taken_back_leaves_the_other_screen() {
        let network = Pretend::default();
        let (say, at_pc) = mpsc::channel();
        let _door = Door::new(Arc::new(network.clone()), me("pc", "Gaming PC"), move |knock| drop(say.send(knock)));
        let (say, at_laptop) = mpsc::channel();
        let finder = Finder::new(Arc::new(network.clone()), me("laptop", "MacBook"), KEY.into(), move |found| drop(say.send(found)));
        while !matches!(wait(&at_laptop), Found::List(list) if !list.is_empty()) {}
        finder.ask("pc");
        assert!(matches!(wait(&at_pc), Knock::Asked(..)));
        finder.stop_asking();
        assert_eq!(wait(&at_pc), Knock::Withdrawn);
        // Another question can't take its place: the PC is hidden.
        finder.ask("pc");
        assert_eq!(at_pc.recv_timeout(Duration::from_secs(3)), Err(mpsc::RecvTimeoutError::Disconnected));
    }
}
