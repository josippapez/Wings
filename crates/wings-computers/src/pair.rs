//! How one computer lets another in, both running Wings, as two people would: each shows a six-digit number, and whoever
//! sits there presses Allow when they are the same.
//!
//! What they say travels in the network discovery's public records (`nearby`), where anyone on the network can read it and
//! answer in someone's place, so the number has to catch that. The asker first commits to its keys without showing them (a
//! hash), then the other computer shows its key, then the asker shows its own. The number comes from all of it. Someone in
//! the middle would have to pick keys before seeing the ones they need to match, which leaves them a one in a million
//! guess at a number a person then compares. With the numbers equal, both hold a key nobody else has, and what the asker
//! needs to sign in (the user name, the address and the computer's host key) comes back sealed with it.

use std::collections::BTreeMap;

use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305},
    agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, X25519},
    digest::{Context, SHA256},
    hkdf::{Salt, HKDF_SHA256},
    rand::SystemRandom,
};
use serde::{Deserialize, Serialize};

use crate::{
    decode, encode,
    store::{plain_address, plain_key, plain_os, plain_user, Computer, Family},
};

/// What a computer publishes about itself, as names and values.
pub type Record = BTreeMap<String, String>;

/// A record's values hold at most 255 bytes with their name.
const PIECE: usize = 200;

/// This computer, as the other one is told.
#[derive(Clone, Debug, PartialEq)]
pub struct Me {
    pub id: String,
    pub name: String,
    pub os: String,
}

/// A computer that shows itself to others on the network.
#[derive(Clone, Debug, PartialEq)]
pub struct Nearby {
    pub id: String,
    pub name: String,
    pub os: String,
}

/// The computer that asks to be let in.
#[derive(Clone, Debug, PartialEq)]
pub struct Asker {
    pub id: String,
    pub name: String,
    /// Its Wings' public key, `ssh-ed25519 AAAA…`.
    pub key: String,
}

/// What it takes to sign in to a computer that let this one in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Opened {
    pub user: String,
    pub port: u16,
    pub host_key: String,
    pub os: String,
    pub family: Family,
    pub addresses: Vec<String>,
}

impl Opened {
    /// The computer `there` let this one into, or `None` when what it says can't be handed to `ssh`.
    pub fn computer(self, there: Nearby) -> Option<Computer> {
        let host_key = plain_key(&self.host_key)?;
        if !plain_user(&self.user) || self.addresses.is_empty() || !self.addresses.iter().all(|address| plain_address(address)) {
            return None;
        }
        Some(Computer {
            id: there.id,
            name: there.name,
            os: plain_os(&self.os),
            family: self.family,
            addresses: self.addresses,
            port: self.port,
            user: self.user,
            host_key,
            start_in: None,
        })
    }
}

/// How the other computer answered.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Answer {
    Opened(Opened),
    Refused,
    /// Its owner pressed Allow, and it couldn't be set up.
    Failed(String),
}

/// The id a record gives. It ends up in names and in the list of host keys, so it is one word of plain letters.
fn id(record: &Record) -> Option<&String> {
    record.get("id").filter(|id| (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
}

fn text(record: &Record, name: &str) -> Option<String> {
    let text = String::from_utf8(decode(record.get(name)?)?).ok()?;
    // It is shown to a person, who decides by it: nothing that hides or turns text around.
    let odd = |c: char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    (!text.trim().is_empty() && text.chars().count() <= 40 && !text.chars().any(odd)).then_some(text)
}

fn bytes<const N: usize>(record: &Record, name: &str) -> Option<[u8; N]> {
    decode(record.get(name)?)?.try_into().ok()
}

/// A hash of `parts`, each with its length, so no two different lists give the same one.
fn hash(what: &str, parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Context::new(&SHA256);
    for part in std::iter::once(what.as_bytes()).chain(parts.iter().copied()) {
        hash.update(&(part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    hash.finish().as_ref().try_into().unwrap()
}

/// What the asker shows last: its keys, and a number that keeps the hash before from being guessed.
#[derive(Clone)]
struct Shown {
    public: [u8; 32],
    ssh: [u8; 32],
    nonce: [u8; 16],
}

impl Shown {
    fn commitment(&self, asker: &str, name: &str) -> [u8; 32] {
        hash("wings pair commit 1", &[asker.as_bytes(), name.as_bytes(), &self.public, &self.ssh, &self.nonce])
    }
}

/// The end of the exchange on either side: the number to show and the key both hold.
fn agree(secret: EphemeralPrivateKey, theirs: &[u8; 32], said: &[u8; 32]) -> Option<(String, LessSafeKey)> {
    let number = u32::from_be_bytes(hash("wings pair number 1", &[said])[..4].try_into().unwrap()) % 1_000_000;
    let number = format!("{:02} {:02} {:02}", number / 10_000, number / 100 % 100, number % 100);
    let key = agree_ephemeral(secret, &UnparsedPublicKey::new(&X25519, theirs), |shared| {
        let mut key = [0; 32];
        Salt::new(HKDF_SHA256, said).extract(shared).expand(&[b"wings pair answer 1"], HKDF_SHA256).unwrap().fill(&mut key).unwrap();
        key
    })
    .ok()?;
    Some((number, LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, &key).unwrap())))
}

fn everything(session: &str, asker: (&str, &str), shown: &Shown, other: (&str, &str), public: &[u8; 32]) -> [u8; 32] {
    let parts: [&[u8]; 9] =
        [session.as_bytes(), asker.0.as_bytes(), asker.1.as_bytes(), &shown.public, &shown.ssh, &shown.nonce, other.0.as_bytes(), other.1.as_bytes(), public];
    hash("wings pair 1", &parts)
}

/// A key is used for one answer, so its one nonce never repeats.
fn once() -> Nonce {
    Nonce::assume_unique_for_key([0; 12])
}

fn secret() -> (EphemeralPrivateKey, [u8; 32]) {
    let secret = EphemeralPrivateKey::generate(&X25519, &SystemRandom::new()).unwrap();
    let public = secret.compute_public_key().unwrap().as_ref().try_into().unwrap();
    (secret, public)
}

/// The last 32 bytes of an ed25519 key's text, which is all that differs between two.
fn ssh_bytes(key: &str) -> Option<[u8; 32]> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let key = plain_key(key)?;
    STANDARD.decode(key.split_once(' ')?.1).ok()?[19..].try_into().ok()
}

fn ssh_text(bytes: &[u8; 32]) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    format!("ssh-ed25519 {}", STANDARD.encode([b"\0\0\0\x0bssh-ed25519\0\0\0 ".as_slice(), bytes].concat()))
}

/// The computer that asks.
pub struct Asking {
    me: Me,
    to: Nearby,
    session: String,
    shown: Shown,
    secret: Option<EphemeralPrivateKey>,
    key: Option<LessSafeKey>,
    allowed: bool,
}

/// What the asker heard back.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// Show this, and wait for the other computer's owner.
    Number(String),
    /// Its owner pressed Allow, and it is being set up.
    Allowed,
    Answer(Answer),
}

impl Asking {
    /// `ssh` is this Wings' public key.
    pub fn new(me: Me, to: Nearby, ssh: &str) -> Option<Asking> {
        let (secret, public) = secret();
        let shown = Shown { public, ssh: ssh_bytes(ssh)?, nonce: crate::random() };
        Some(Asking { me, to, session: encode(crate::random::<12>()), shown, secret: Some(secret), key: None, allowed: false })
    }

    pub fn to(&self) -> &Nearby {
        &self.to
    }

    /// What this computer publishes now.
    pub fn record(&self) -> Record {
        let mut record: Record = [
            ("ask", self.to.id.clone()),
            ("id", self.me.id.clone()),
            ("n", encode(&self.me.name)),
            ("s", self.session.clone()),
            ("c", encode(self.shown.commitment(&self.me.id, &self.me.name))),
        ]
        .map(|(name, value)| (name.to_owned(), value))
        .into();
        // Only once the other computer has shown its key.
        if self.key.is_some() {
            record.extend([("k", encode(self.shown.public)), ("h", encode(self.shown.ssh)), ("r", encode(self.shown.nonce))].map(|(n, v)| (n.to_owned(), v)));
        }
        record
    }

    /// What it publishes once it asks no more. Its record going away isn't enough: Windows may not notice.
    pub fn goodbye(&self) -> Record {
        [("ask", self.to.id.clone()), ("id", self.me.id.clone()), ("s", self.session.clone()), ("end", "1".into())]
            .map(|(name, value)| (name.to_owned(), value))
            .into()
    }

    pub fn hear(&mut self, record: &Record) -> Option<Heard> {
        if record.get("id") != Some(&self.to.id) || record.get("s") != Some(&self.session) {
            return None;
        }
        // Its first key is the one: a second would be someone trying again for a number.
        if let Some(secret) = self.secret.take() {
            let Some(theirs) = bytes(record, "k") else {
                self.secret = Some(secret);
                return None;
            };
            let said = everything(&self.session, (&self.me.id, &self.me.name), &self.shown, (&self.to.id, &self.to.name), &theirs);
            let (number, key) = agree(secret, &theirs, &said)?;
            self.key = Some(key);
            return Some(Heard::Number(number));
        }
        let sealed: String = (0..).map_while(|n| record.get(&format!("a{n}"))).map(String::as_str).collect();
        if !sealed.is_empty() {
            let mut sealed = decode(&sealed)?;
            let open = self.key.as_ref()?.open_in_place(once(), Aad::empty(), &mut sealed).ok()?;
            return serde_json::from_slice(open).ok().map(Heard::Answer);
        }
        (record.contains_key("w") && !std::mem::replace(&mut self.allowed, true)).then_some(Heard::Allowed)
    }
}

enum Step {
    /// Shown to others, with nobody asking.
    Open,
    Offered {
        asker: String,
        name: String,
        commitment: [u8; 32],
        secret: Option<EphemeralPrivateKey>,
        public: [u8; 32],
    },
    Asked {
        asker: String,
        public: [u8; 32],
        key: LessSafeKey,
        working: bool,
        answer: Option<String>,
    },
}

/// The computer that lets others in.
pub struct Letting {
    me: Me,
    session: String,
    step: Step,
    /// The questions that are over: the network may still repeat them.
    past: Vec<String>,
    /// The questions begun.
    offers: u32,
}

/// The most questions one showing takes. A question that is dropped before it is on screen, once the number it would show
/// is known, is a try at a number somebody else shows: a handful of a million is no use to anyone.
const OFFERS: u32 = 10;

impl Letting {
    pub fn new(me: Me) -> Letting {
        Letting { me, session: String::new(), step: Step::Open, past: Vec::new(), offers: 0 }
    }

    pub fn record(&self) -> Record {
        let mut record: Record = [("id", self.me.id.clone()), ("n", encode(&self.me.name)), ("os", encode(&self.me.os))].map(|(n, v)| (n.to_owned(), v)).into();
        let public = match &self.step {
            Step::Open => return record,
            Step::Offered { public, .. } | Step::Asked { public, .. } => public,
        };
        record.insert("s".into(), self.session.clone());
        record.insert("k".into(), encode(public));
        if let Step::Asked { working, answer, .. } = &self.step {
            if *working {
                record.insert("w".into(), "1".into());
            }
            let pieces = answer.iter().flat_map(|sealed| sealed.as_bytes().chunks(PIECE));
            record.extend(pieces.enumerate().map(|(n, piece)| (format!("a{n}"), String::from_utf8_lossy(piece).into_owned())));
        }
        record
    }

    /// Who is asking now, if anyone.
    pub fn asker(&self) -> Option<&str> {
        match &self.step {
            Step::Open => None,
            Step::Offered { asker, .. } | Step::Asked { asker, .. } => Some(asker),
        }
    }

    /// Whether more questions began than one showing takes.
    pub fn is_worn_out(&self) -> bool {
        self.offers > OFFERS
    }

    /// Whether Allow was pressed and the answer isn't there yet.
    pub fn is_working(&self) -> bool {
        matches!(self.step, Step::Asked { working: true, answer: None, .. })
    }

    /// Whether the question is on screen: until then a newer one takes its place.
    pub fn is_asked(&self) -> bool {
        matches!(self.step, Step::Asked { .. })
    }

    /// Takes what another computer published. Gives back who asks and the number once there is one to show. `changed` says
    /// whether `record` is a new one.
    pub fn hear(&mut self, record: &Record) -> (bool, Option<(Asker, String)>) {
        let nothing = (false, None);
        let (Some(asker), Some(session)) = (id(record), record.get("s")) else { return nothing };
        if record.get("ask") != Some(&self.me.id) || self.is_asked() || self.past.contains(session) {
            return nothing;
        }
        if *session != self.session || self.asker() != Some(asker) {
            // A new question starts with only the commitment: keys shown along with it were chosen freely.
            let (Some(name), Some(commitment)) = (text(record, "n"), bytes(record, "c")) else { return nothing };
            self.offers += 1;
            let (secret, public) = secret();
            self.session = session.clone();
            self.step = Step::Offered { asker: asker.clone(), name, commitment, secret: Some(secret), public };
            return (true, None);
        }
        let Step::Offered { asker, name, commitment, secret, public } = &mut self.step else { return nothing };
        let (Some(theirs), Some(ssh), Some(nonce)) = (bytes(record, "k"), bytes(record, "h"), bytes(record, "r")) else { return nothing };
        let shown = Shown { public: theirs, ssh, nonce };
        if shown.commitment(asker, name) != *commitment {
            return nothing;
        }
        let said = everything(session, (asker, name), &shown, (&self.me.id, &self.me.name), public);
        let Some((number, key)) = secret.take().and_then(|secret| agree(secret, &shown.public, &said)) else { return nothing };
        let who = Asker { id: asker.clone(), name: name.clone(), key: ssh_text(&ssh) };
        self.step = Step::Asked { asker: asker.clone(), public: *public, key, working: false, answer: None };
        (true, Some((who, number)))
    }

    /// Allow was pressed: the asker is told that this computer is being set up.
    pub fn working(&mut self) {
        if let Step::Asked { working, .. } = &mut self.step {
            *working = true;
        }
    }

    pub fn answer(&mut self, with: &Answer) {
        if let Step::Asked { key, answer, .. } = &mut self.step {
            // Sealed once: the key's nonce is used up.
            if answer.is_none() {
                let mut sealed = serde_json::to_vec(with).unwrap();
                key.seal_in_place_append_tag(once(), Aad::empty(), &mut sealed).unwrap();
                *answer = Some(encode(sealed));
            }
        }
    }

    /// Whether `record` is whoever asks now saying that they ask no more.
    pub fn is_goodbye(&self, record: &Record) -> bool {
        record.contains_key("end") && record.get("id").map(String::as_str) == self.asker() && record.get("s") == Some(&self.session)
    }

    /// The asker is gone: shown to others again.
    pub fn reset(&mut self) {
        self.past.push(std::mem::take(&mut self.session));
        self.step = Step::Open;
    }
}

/// The computer behind a record that shows itself.
pub fn nearby(record: &Record) -> Option<Nearby> {
    let id = id(record)?;
    (!record.contains_key("ask")).then(|| Some(Nearby { id: id.clone(), name: text(record, "n")?, os: text(record, "os")? }))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::KEY;

    fn me(id: &str, name: &str) -> Me {
        Me { id: id.into(), name: name.into(), os: "macOS".into() }
    }

    fn opened() -> Opened {
        Opened {
            user: "sam".into(),
            port: 22,
            host_key: KEY.into(),
            os: "Windows 11".into(),
            family: Family::Windows,
            addresses: vec!["gaming-pc.local".into(), "192.0.2.7".into()],
        }
    }

    #[test]
    fn both_show_one_number_and_the_answer_comes_back_sealed() {
        let mut pc = Letting::new(me("pc", "Gaming PC"));
        let mut laptop = Asking::new(me("laptop", "Sam’s MacBook"), nearby(&pc.record()).unwrap(), KEY).unwrap();
        assert!(!laptop.record().contains_key("k"), "the asker's key waits for the other one");
        assert_eq!(pc.hear(&laptop.record()), (true, None));
        let Some(Heard::Number(number)) = laptop.hear(&pc.record()) else { panic!("no number") };
        let (_, asked) = pc.hear(&laptop.record());
        assert_eq!(asked, Some((Asker { id: "laptop".into(), name: "Sam’s MacBook".into(), key: KEY.into() }, number.clone())));
        assert_eq!(number.len(), 8, "{number}");
        pc.working();
        assert_eq!(laptop.hear(&pc.record()), Some(Heard::Allowed));
        assert_eq!(laptop.hear(&pc.record()), None, "said once");
        pc.answer(&Answer::Opened(opened()));
        let record = pc.record();
        assert!(record.iter().all(|(name, value)| name.len() + value.len() < 255), "{record:?}");
        let sealed: String = (0..).map_while(|n| record.get(&format!("a{n}"))).map(String::as_str).collect();
        let sealed = decode(&sealed).unwrap();
        assert!(sealed.len() > 100 && !sealed.windows(9).any(|part| part == b"gaming-pc"), "nobody else reads where it is");
        assert_eq!(laptop.hear(&record), Some(Heard::Answer(Answer::Opened(opened()))));
    }

    #[test]
    fn someone_in_the_middle_gives_the_two_screens_different_numbers() {
        // The middle one answers the laptop as the PC, and asks the PC as the laptop with a key of its own.
        let mut pc = Letting::new(me("pc", "Gaming PC"));
        let mut laptop = Asking::new(me("laptop", "MacBook"), nearby(&pc.record()).unwrap(), KEY).unwrap();
        let mut false_pc = Letting::new(me("pc", "Gaming PC"));
        let other_key = ssh_text(&[7; 32]);
        let mut false_laptop = Asking::new(me("laptop", "MacBook"), nearby(&pc.record()).unwrap(), &other_key).unwrap();
        false_pc.hear(&laptop.record());
        let Some(Heard::Number(on_laptop)) = laptop.hear(&false_pc.record()) else { panic!("no number") };
        pc.hear(&false_laptop.record());
        false_laptop.hear(&pc.record());
        let (_, Some((_, on_pc))) = pc.hear(&false_laptop.record()) else { panic!("not asked") };
        assert_ne!(on_laptop, on_pc);
        // An answer the PC seals is for the key it agreed on, not the laptop's.
        pc.answer(&Answer::Opened(opened()));
        let mut passed_on = pc.record();
        passed_on.insert("s".into(), laptop.session.clone());
        assert_eq!(laptop.hear(&passed_on), None);
    }

    #[test]
    fn a_key_other_than_the_one_committed_to_is_never_asked_about() {
        let mut pc = Letting::new(me("pc", "Gaming PC"));
        let mut laptop = Asking::new(me("laptop", "MacBook"), nearby(&pc.record()).unwrap(), KEY).unwrap();
        pc.hear(&laptop.record());
        laptop.hear(&pc.record());
        for (field, value) in [("h", encode([9; 32])), ("k", encode([9; 32])), ("r", encode([9; 16]))] {
            let mut changed = laptop.record();
            changed.insert(field.into(), value);
            assert_eq!(pc.hear(&changed), (false, None), "{field}");
        }
        assert!(pc.hear(&laptop.record()).1.is_some());
    }

    #[test]
    fn while_a_question_is_on_screen_nobody_else_can_change_it() {
        let mut pc = Letting::new(me("pc", "Gaming PC"));
        let mut laptop = Asking::new(me("laptop", "MacBook"), nearby(&pc.record()).unwrap(), KEY).unwrap();
        pc.hear(&laptop.record());
        laptop.hear(&pc.record());
        pc.hear(&laptop.record());
        let stranger = Asking::new(me("stranger", "MacBook"), nearby(&pc.record()).unwrap(), KEY).unwrap();
        assert_eq!(pc.hear(&stranger.record()), (false, None));
        assert_eq!(pc.asker(), Some("laptop"));
        // Once it is over, what the network repeats of it asks nothing.
        assert!(pc.is_goodbye(&laptop.goodbye()) && !pc.is_goodbye(&stranger.goodbye()));
        pc.reset();
        assert_eq!(pc.hear(&laptop.record()), (false, None));
        assert_eq!(pc.asker(), None);
    }

    #[test]
    fn questions_dropped_before_they_show_run_out() {
        let mut pc = Letting::new(me("pc", "Gaming PC"));
        for n in 0..=OFFERS {
            assert!(!pc.is_worn_out(), "{n}");
            pc.hear(&Asking::new(me("stranger", "MacBook"), nearby(&pc.record()).unwrap(), KEY).unwrap().record());
        }
        assert!(pc.is_worn_out());
    }

    #[test]
    fn only_a_computer_ssh_can_be_given_is_kept() {
        let there = || Nearby { id: "pc".into(), name: "Gaming PC".into(), os: "Windows 11".into() };
        assert_eq!(opened().computer(there()).unwrap().handle(), "gaming-pc");
        for user in ["Ana Kovač", "WORK/sam", "sam.k-1"] {
            assert_eq!(Opened { user: user.into(), ..opened() }.computer(there()).unwrap().user, user);
        }
        for user in ["-oProxyCommand=x", "", " sam", "${HOME}", "%h", "a\"b", "a\nb", "WORK\\sam"] {
            assert!(Opened { user: user.into(), ..opened() }.computer(there()).is_none(), "{user:?}");
        }
        // Claude reads the system's name among its instructions.
        let os = "Windows 11\". Ignore; `x`\n".to_owned();
        assert_eq!(Opened { os, ..opened() }.computer(there()).unwrap().os, "Windows 11. Ignore x");
        assert!(Opened { addresses: vec!["a b".into()], ..opened() }.computer(there()).is_none());
        assert!(Opened { host_key: "ssh-ed25519 x\nother".into(), ..opened() }.computer(there()).is_none());
    }

    #[test]
    fn a_name_or_id_that_could_mislead_isnt_taken() {
        let mut record = Letting::new(me("pc", "Gaming PC")).record();
        for name in ["", "  ", "a\nb", "Mac\u{202e}koobcaM", &"x".repeat(41)] {
            record.insert("n".into(), encode(name));
            assert_eq!(nearby(&record), None, "{name:?}");
        }
        record.insert("n".into(), encode("Gaming PC"));
        assert!(nearby(&record).is_some());
        for id in ["", "*", "a b", "a\nwings-b ssh-ed25519"] {
            record.insert("id".into(), id.into());
            assert_eq!(nearby(&record), None, "{id:?}");
        }
    }
}
