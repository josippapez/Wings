//! Your other computers in Wings. `store` keeps the ones you added, with Wings' own SSH key; `ssh` runs commands and copies
//! files there through the system's `ssh`. A computer that runs Wings is found on the network and let in there with one
//! click: `nearby` is the systems' own network discovery, `pair` what the two computers say to each other through it, `link`
//! each side of that at work, and `allow` what letting one in changes on the computer that does. One without Wings runs a script you paste (`by_hand`).

pub mod allow;
pub mod by_hand;
pub mod link;
pub mod nearby;
pub mod pair;
pub mod ssh;
pub mod store;

pub use store::{Allowed, Computer, Family, Store};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

pub(crate) fn encode(bytes: impl AsRef<[u8]>) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

pub(crate) fn random<const N: usize>() -> [u8; N] {
    use ring::rand::SecureRandom;
    let mut bytes = [0; N];
    // The system's random source fails only when the system can't start programs either.
    ring::rand::SystemRandom::new().fill(&mut bytes).expect("no random numbers from the system");
    bytes
}

/// This computer's name as its owner knows it, for the other computer to show.
pub fn this_name() -> String {
    #[cfg(target_os = "macos")]
    let name = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(not(any(target_os = "macos", windows)))]
    let name = std::fs::read_to_string("/etc/hostname").ok();
    let name: String = name.unwrap_or_default().trim().chars().filter(|c| !c.is_control()).take(40).collect();
    if name.is_empty() {
        "Another computer".into()
    } else {
        name
    }
}

/// This computer's system, "Windows 11".
pub fn this_os() -> String {
    #[cfg(windows)]
    {
        // Windows 11 still calls itself version 10; its builds start at 22000.
        let build = allow::output("cmd", &["/c", "ver"]).and_then(|text| text.split('.').nth(2)?.trim_end_matches(']').parse::<u32>().ok());
        return if build.is_some_and(|build| build >= 22000) { "Windows 11".into() } else { "Windows 10".into() };
    }
    #[cfg(target_os = "macos")]
    return "macOS".into();
    #[cfg(not(any(target_os = "macos", windows)))]
    return "Linux".into();
}
