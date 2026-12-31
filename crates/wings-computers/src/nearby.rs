//! The systems' own network discovery (Bonjour, `dns_sd` on macOS and `dnsapi` on Windows), which their firewalls already
//! let through: Wings opens no port of its own, so nothing asks to allow one. Each computer publishes a small record under
//! `_wings-pair._tcp` and hears the others', and the same records carry the pairing (`pair`).

use crate::pair::Record;

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac as system;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;

#[cfg(any(target_os = "macos", windows))]
const SERVICE: &str = "_wings-pair._tcp";

/// What came or went on the network, by the name it is published under.
#[derive(Clone, Debug, PartialEq)]
pub enum Seen {
    Here(String, Record),
    Gone(String),
}

pub type Hear = Box<dyn Fn(Result<Seen, String>) + Send + Sync>;

/// A record this computer publishes until it is dropped.
pub trait Published: Send {
    fn set(&mut self, record: &Record) -> Result<(), String>;
}

/// The network, or a made-up one in a test.
pub trait Network: Send + Sync {
    fn publish(&self, name: &str, record: &Record) -> Result<Box<dyn Published>, String>;
    /// Hears what others publish, this computer's own records among them, until what it gives back is dropped.
    fn listen(&self, hear: Hear) -> Result<Box<dyn Send>, String>;
}

/// The real one.
pub struct Lan;

#[cfg(any(target_os = "macos", windows))]
impl Network for Lan {
    fn publish(&self, name: &str, record: &Record) -> Result<Box<dyn Published>, String> {
        Ok(Box::new(system::Published::new(name, record)?))
    }

    fn listen(&self, hear: Hear) -> Result<Box<dyn Send>, String> {
        Ok(Box::new(system::Listening::new(hear)?))
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
impl Network for Lan {
    fn publish(&self, _: &str, _: &Record) -> Result<Box<dyn Published>, String> {
        Err("Wings can't look for computers on this system yet.".into())
    }

    fn listen(&self, _: Hear) -> Result<Box<dyn Send>, String> {
        Err("Wings can't look for computers on this system yet.".into())
    }
}

/// A made-up network that everyone holding it is on, for tests and screenshots.
#[derive(Clone, Default)]
pub struct Pretend(std::sync::Arc<std::sync::Mutex<PretendState>>);

#[derive(Default)]
struct PretendState {
    records: std::collections::BTreeMap<String, Record>,
    ears: Vec<(u64, std::sync::Arc<Hear>)>,
    next: u64,
}

impl Pretend {
    /// Everyone hears that `name` now publishes `record`, or nothing any more.
    pub fn say(&self, name: &str, record: Option<Record>) {
        let ears: Vec<_> = {
            let mut state = self.0.lock().unwrap();
            match &record {
                Some(record) => state.records.insert(name.to_owned(), record.clone()),
                None => state.records.remove(name),
            };
            state.ears.iter().map(|(_, ear)| ear.clone()).collect()
        };
        let seen = record.map_or_else(|| Seen::Gone(name.to_owned()), |record| Seen::Here(name.to_owned(), record));
        ears.iter().for_each(|ear| ear(Ok(seen.clone())));
    }

    /// What is published now.
    pub fn records(&self) -> Vec<Record> {
        self.0.lock().unwrap().records.values().cloned().collect()
    }
}

struct PretendPublished(Pretend, String);

impl Published for PretendPublished {
    fn set(&mut self, record: &Record) -> Result<(), String> {
        self.0.say(&self.1, Some(record.clone()));
        Ok(())
    }
}

impl Drop for PretendPublished {
    fn drop(&mut self) {
        self.0.say(&self.1, None);
    }
}

struct PretendListening(Pretend, u64);

impl Drop for PretendListening {
    fn drop(&mut self) {
        self.0 .0.lock().unwrap().ears.retain(|(id, _)| *id != self.1);
    }
}

impl Network for Pretend {
    fn publish(&self, name: &str, record: &Record) -> Result<Box<dyn Published>, String> {
        self.say(name, Some(record.clone()));
        Ok(Box::new(PretendPublished(self.clone(), name.to_owned())))
    }

    fn listen(&self, hear: Hear) -> Result<Box<dyn Send>, String> {
        // In one go, or what is published between the two is never heard.
        let mut state = self.0.lock().unwrap();
        state.next += 1;
        let id = state.next;
        state.records.iter().for_each(|(name, record)| hear(Ok(Seen::Here(name.clone(), record.clone()))));
        state.ears.push((id, std::sync::Arc::new(hear)));
        drop(state);
        Ok(Box::new(PretendListening(self.clone(), id)))
    }
}
