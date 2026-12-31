//! macOS's discovery, `dns_sd.h` in the system library. Its answers come through a file descriptor a thread waits on.

use std::{
    collections::{BTreeMap, HashMap},
    ffi::{c_char, c_int, c_void, CStr, CString},
    io::Write,
    os::{fd::AsRawFd, unix::net::UnixStream},
    ptr,
    thread::JoinHandle,
};

use super::{Hear, Record, Seen, SERVICE};

type Ref = *mut c_void;
type OnBrowse = extern "C" fn(Ref, u32, u32, i32, *const c_char, *const c_char, *const c_char, *mut c_void);
type OnRecord = extern "C" fn(Ref, u32, u32, i32, *const c_char, u16, u16, u16, *const c_void, u32, *mut c_void);

extern "C" {
    fn DNSServiceCreateConnection(connection: *mut Ref) -> i32;
    fn DNSServiceBrowse(
        service: *mut Ref,
        flags: u32,
        interface: u32,
        kind: *const c_char,
        domain: *const c_char,
        heard: OnBrowse,
        context: *mut c_void,
    ) -> i32;
    #[rustfmt::skip]
    fn DNSServiceQueryRecord(
        service: *mut Ref,
        flags: u32,
        interface: u32,
        name: *const c_char,
        kind: u16,
        class: u16,
        heard: OnRecord,
        context: *mut c_void,
    ) -> i32;
    #[rustfmt::skip]
    fn DNSServiceRegister(
        service: *mut Ref,
        flags: u32,
        interface: u32,
        name: *const c_char,
        kind: *const c_char,
        domain: *const c_char,
        host: *const c_char,
        port: u16,
        length: u16,
        text: *const c_void,
        heard: *const c_void,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceUpdateRecord(service: Ref, record: Ref, flags: u32, length: u16, text: *const c_void, ttl: u32) -> i32;
    fn DNSServiceRefSockFD(service: Ref) -> c_int;
    fn DNSServiceProcessResult(service: Ref) -> i32;
    fn DNSServiceRefDeallocate(service: Ref);
}

const ADDED: u32 = 0x2;
const SHARED: u32 = 0x4000;
const TXT: u16 = 16;
const INTERNET: u16 = 1;
const NOT_ALLOWED: i32 = -65570;

fn check(code: i32) -> Result<(), String> {
    match code {
        0 => Ok(()),
        NOT_ALLOWED => Err("macOS doesn't let Wings look at your network. Turn Wings on in System Settings, Privacy & Security, Local Network.".into()),
        code => Err(format!("macOS couldn't look at your network ({code}).")),
    }
}

/// A record as its text on the network: each `name=value` after its length.
fn wire(record: &Record) -> Vec<u8> {
    let pairs = record.iter().map(|(name, value)| format!("{name}={value}")).filter(|pair| pair.len() < 256);
    pairs.flat_map(|pair| std::iter::once(pair.len() as u8).chain(pair.into_bytes()).collect::<Vec<_>>()).collect()
}

fn unwire(mut bytes: &[u8]) -> Record {
    let mut record = BTreeMap::new();
    while let Some((&length, rest)) = bytes.split_first() {
        let Some((pair, rest)) = rest.split_at_checked(length as usize) else { break };
        if let Some((name, value)) = std::str::from_utf8(pair).ok().and_then(|pair| pair.split_once('=')) {
            record.insert(name.to_owned(), value.to_owned());
        }
        bytes = rest;
    }
    record
}

pub struct Published(Ref);

/// It is only ever used from one place at a time.
unsafe impl Send for Published {}

impl Published {
    pub fn new(name: &str, record: &Record) -> Result<Self, String> {
        let (name, kind, text) = (CString::new(name).unwrap(), CString::new(SERVICE).unwrap(), wire(record));
        let mut service = ptr::null_mut();
        // The port says nothing: nobody connects to it.
        let port = 9u16.to_be();
        #[rustfmt::skip]
        check(unsafe {
            DNSServiceRegister(&mut service, 0, 0, name.as_ptr(), kind.as_ptr(), ptr::null(), ptr::null(), port, text.len() as u16, text.as_ptr().cast(), ptr::null(), ptr::null_mut())
        })?;
        Ok(Self(service))
    }
}

impl super::Published for Published {
    fn set(&mut self, record: &Record) -> Result<(), String> {
        let text = wire(record);
        check(unsafe { DNSServiceUpdateRecord(self.0, ptr::null_mut(), 0, text.len() as u16, text.as_ptr().cast(), 0) })
    }
}

impl Drop for Published {
    fn drop(&mut self) {
        unsafe { DNSServiceRefDeallocate(self.0) }
    }
}

/// What the callbacks work with, on the listening thread only.
struct Heard {
    hear: Hear,
    connection: Ref,
    /// The computers seen, with how many of this computer's networks each is on and the question for its record.
    found: HashMap<String, (usize, Ref)>,
}

extern "C" fn browsed(_: Ref, flags: u32, _: u32, code: i32, name: *const c_char, _: *const c_char, _: *const c_char, context: *mut c_void) {
    let heard = unsafe { &mut *context.cast::<Heard>() };
    if let Err(why) = check(code) {
        return (heard.hear)(Err(why));
    }
    let Ok(name) = unsafe { CStr::from_ptr(name) }.to_str().map(str::to_owned) else { return };
    // Wings' names are plain; anything else isn't Wings', and would need escaping in a question.
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return;
    }
    if flags & ADDED == 0 {
        if let Some((networks, _)) = heard.found.get_mut(&name) {
            *networks -= 1;
            if *networks == 0 {
                let (_, question) = heard.found.remove(&name).unwrap();
                unsafe { DNSServiceRefDeallocate(question) };
                (heard.hear)(Ok(Seen::Gone(name)));
            }
        }
        return;
    }
    if let Some((networks, _)) = heard.found.get_mut(&name) {
        *networks += 1;
        return;
    }
    let full = CString::new(format!("{name}.{SERVICE}.local.")).unwrap();
    let mut question = heard.connection;
    if check(unsafe { DNSServiceQueryRecord(&mut question, SHARED, 0, full.as_ptr(), TXT, INTERNET, answered, context) }).is_ok() {
        heard.found.insert(name, (1, question));
    }
}

#[rustfmt::skip]
extern "C" fn answered(_: Ref, flags: u32, _: u32, code: i32, full: *const c_char, _: u16, _: u16, length: u16, text: *const c_void, _: u32, context: *mut c_void) {
    let heard = unsafe { &mut *context.cast::<Heard>() };
    if code != 0 || flags & ADDED == 0 {
        return;
    }
    let Some(name) = unsafe { CStr::from_ptr(full) }.to_str().ok().and_then(|full| full.split('.').next()) else { return };
    let text = unsafe { std::slice::from_raw_parts(text.cast(), length as usize) };
    (heard.hear)(Ok(Seen::Here(name.to_owned(), unwire(text))));
}

/// Hears the network on a thread of its own until dropped.
pub struct Listening {
    stop: UnixStream,
    thread: Option<JoinHandle<()>>,
}

impl Listening {
    pub fn new(hear: Hear) -> Result<Self, String> {
        let (stop, stopped) = UnixStream::pair().map_err(|e| e.to_string())?;
        let thread = std::thread::Builder::new().name("wings-nearby".into()).spawn(move || listen(hear, stopped)).map_err(|e| e.to_string())?;
        Ok(Self { stop, thread: Some(thread) })
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        let _ = self.stop.write_all(b"x");
        let own = self.thread.as_ref().is_some_and(|thread| thread.thread().id() == std::thread::current().id());
        if let Some(thread) = self.thread.take().filter(|_| !own) {
            let _ = thread.join();
        }
    }
}

fn listen(hear: Hear, stopped: UnixStream) {
    let mut connection = ptr::null_mut();
    if let Err(why) = check(unsafe { DNSServiceCreateConnection(&mut connection) }) {
        return hear(Err(why));
    }
    let heard = Box::into_raw(Box::new(Heard { hear, connection, found: HashMap::new() }));
    let kind = CString::new(SERVICE).unwrap();
    let mut browse = connection;
    let begun = check(unsafe { DNSServiceBrowse(&mut browse, SHARED, 0, kind.as_ptr(), ptr::null(), browsed, heard.cast()) });
    if let Err(why) = &begun {
        unsafe { ((*heard).hear)(Err(why.clone())) };
    }
    let watch = |fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    let mut fds = [watch(unsafe { DNSServiceRefSockFD(connection) }), watch(stopped.as_raw_fd())];
    while begun.is_ok() {
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
        if ready < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        if ready < 0 || fds[1].revents != 0 {
            break;
        }
        if fds[0].revents != 0 {
            if let Err(why) = check(unsafe { DNSServiceProcessResult(connection) }) {
                unsafe { ((*heard).hear)(Err(why)) };
                break;
            }
        }
    }
    // It ends the questions asked through it too.
    unsafe {
        DNSServiceRefDeallocate(connection);
        drop(Box::from_raw(heard));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_comes_back_from_its_text_and_cut_short_text_ends_it() {
        let record: Record = [("id", "a"), ("n", "R2FtaW5nIFBD")].map(|(n, v)| (n.to_owned(), v.to_owned())).into();
        let mut text = wire(&record);
        assert_eq!(unwire(&text), record);
        text.extend([200, b'x', b'=']);
        assert_eq!(unwire(&text), record);
    }
}
