//! Windows' discovery, `DnsServiceBrowse` and `DnsServiceRegister` in `dnsapi.dll`. They answer on threads of the system's.

use std::{
    ffi::c_void,
    ptr,
    sync::{mpsc, Arc},
    time::Duration,
};

use windows_sys::{
    core::PWSTR,
    Win32::NetworkManagement::Dns::{
        DnsFree, DnsFreeRecordList, DnsServiceBrowse, DnsServiceBrowseCancel, DnsServiceConstructInstance, DnsServiceDeRegister, DnsServiceFreeInstance,
        DnsServiceRegister, DNS_RECORDW, DNS_SERVICE_BROWSE_REQUEST, DNS_SERVICE_BROWSE_REQUEST_0, DNS_SERVICE_CANCEL, DNS_SERVICE_INSTANCE,
        DNS_SERVICE_REGISTER_REQUEST,
    },
};

use super::{Hear, Record, Seen, SERVICE};

const PENDING: u32 = 9506;
const CANCELLED: u32 = 1223;
const TXT: u16 = 16;
/// Windows answers these within a second; one that never does isn't waited for longer.
const ANSWER: Duration = Duration::from_secs(5);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

unsafe fn text(at: PWSTR) -> String {
    if at.is_null() {
        return String::new();
    }
    let length = (0..).take_while(|n| *at.add(*n) != 0).count();
    String::from_utf16_lossy(std::slice::from_raw_parts(at, length))
}

fn failed(code: u32) -> String {
    format!("Windows couldn't look at your network ({code}).")
}

unsafe extern "system" fn done(status: u32, context: *const c_void, instance: *const DNS_SERVICE_INSTANCE) {
    if !instance.is_null() {
        DnsServiceFreeInstance(instance);
    }
    // Its own copy: the one it was given is freed as soon as this is heard.
    let said = (*context.cast::<mpsc::Sender<u32>>()).clone();
    let _ = said.send(status);
}

pub struct Published {
    name: String,
    instance: *mut DNS_SERVICE_INSTANCE,
}

/// The instance is only ever used from one place at a time.
unsafe impl Send for Published {}

impl Published {
    pub fn new(name: &str, record: &Record) -> Result<Self, String> {
        let mut published = Self { name: name.to_owned(), instance: ptr::null_mut() };
        published.register(record)?;
        Ok(published)
    }

    fn ask(&mut self, ask: impl FnOnce(&DNS_SERVICE_REGISTER_REQUEST) -> u32) -> Result<(), String> {
        let (said, heard) = mpsc::channel::<u32>();
        let said = Box::into_raw(Box::new(said));
        let request = Box::into_raw(Box::new(DNS_SERVICE_REGISTER_REQUEST {
            Version: 1,
            pServiceInstance: self.instance,
            pRegisterCompletionCallback: Some(done),
            pQueryContext: said.cast(),
            ..Default::default()
        }));
        let code = match ask(unsafe { &*request }) {
            PENDING => match heard.recv_timeout(ANSWER) {
                Ok(code) => code,
                // Windows may still read all of it, so none is freed.
                Err(_) => {
                    self.instance = ptr::null_mut();
                    return Err("Windows didn't answer about your network.".into());
                }
            },
            code => code,
        };
        unsafe {
            drop(Box::from_raw(request));
            drop(Box::from_raw(said));
        }
        if code == 0 {
            Ok(())
        } else {
            Err(failed(code))
        }
    }

    fn register(&mut self, record: &Record) -> Result<(), String> {
        let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "wings".into());
        let (name, host) = (wide(&format!("{}.{SERVICE}.local", self.name)), wide(&format!("{host}.local")));
        let (keys, values): (Vec<_>, Vec<_>) = record.iter().map(|(name, value)| (wide(name), wide(value))).unzip();
        let at = |texts: &[Vec<u16>]| texts.iter().map(|text| text.as_ptr()).collect::<Vec<_>>();
        // The port says nothing: nobody connects to it.
        let instance = unsafe {
            DnsServiceConstructInstance(
                name.as_ptr(),
                host.as_ptr(),
                ptr::null(),
                ptr::null(),
                9,
                0,
                0,
                keys.len() as u32,
                at(&keys).as_ptr(),
                at(&values).as_ptr(),
            )
        };
        if instance.is_null() {
            return Err("Windows couldn't show this computer to others.".into());
        }
        self.instance = instance;
        self.ask(|request| unsafe { DnsServiceRegister(request, ptr::null_mut()) })
    }

    fn unregister(&mut self) {
        if !self.instance.is_null() {
            let _ = self.ask(|request| unsafe { DnsServiceDeRegister(request, ptr::null_mut()) });
            // None is left where Windows still holds it.
            if !self.instance.is_null() {
                unsafe { DnsServiceFreeInstance(self.instance) };
                self.instance = ptr::null_mut();
            }
        }
    }
}

impl super::Published for Published {
    /// Windows has no call to change a record, so it is taken back and published anew.
    fn set(&mut self, record: &Record) -> Result<(), String> {
        self.unregister();
        self.register(record)
    }
}

impl Drop for Published {
    fn drop(&mut self) {
        self.unregister();
    }
}

unsafe extern "system" fn browsed(status: u32, context: *const c_void, records: *const DNS_RECORDW) {
    // The last word of a search: what hears it goes, once no other call still uses it.
    if status == CANCELLED {
        return drop(Arc::from_raw(context.cast::<Hear>()));
    }
    Arc::increment_strong_count(context.cast::<Hear>());
    let hear = Arc::from_raw(context.cast::<Hear>());
    if status != 0 {
        return hear(Err(failed(status)));
    }
    let mut at = records;
    while let Some(record) = at.as_ref() {
        at = record.pNext;
        if record.wType != TXT {
            continue;
        }
        let name = text(record.pName);
        let Some(name) = name.split('.').next().map(str::to_owned) else { continue };
        if record.dwTtl == 0 {
            hear(Ok(Seen::Gone(name)));
            continue;
        }
        let txt = &record.Data.TXT;
        let strings = std::slice::from_raw_parts(txt.pStringArray.as_ptr(), txt.dwStringCount as usize);
        let pairs = strings.iter().filter_map(|pair| text(*pair).split_once('=').map(|(name, value)| (name.to_owned(), value.to_owned())));
        hear(Ok(Seen::Here(name, pairs.collect())));
    }
    if !records.is_null() {
        DnsFree(records.cast(), DnsFreeRecordList);
    }
}

/// The handle to stop with, at the place Windows was given for it.
pub struct Listening(Box<DNS_SERVICE_CANCEL>);

/// Nothing but dropping it uses the pointer.
unsafe impl Send for Listening {}

impl Listening {
    pub fn new(hear: Hear) -> Result<Self, String> {
        let hear = Arc::into_raw(Arc::new(hear));
        let kind = wide(&format!("{SERVICE}.local"));
        let request = DNS_SERVICE_BROWSE_REQUEST {
            Version: 1,
            QueryName: kind.as_ptr(),
            Anonymous: DNS_SERVICE_BROWSE_REQUEST_0 { pBrowseCallback: Some(browsed) },
            pQueryContext: hear.cast_mut().cast(),
            ..Default::default()
        };
        let mut cancel = Box::new(DNS_SERVICE_CANCEL::default());
        let code = unsafe { DnsServiceBrowse(&request, &mut *cancel) } as u32;
        if code != PENDING {
            drop(unsafe { Arc::from_raw(hear) });
            return Err(failed(code));
        }
        Ok(Self(cancel))
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        unsafe { DnsServiceBrowseCancel(&*self.0) };
    }
}
