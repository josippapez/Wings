//! The computers you added, in `computers/` in Wings' data folder: `computers.json`, Wings' own SSH key (never one of
//! yours) and the host keys of the computers it was let into.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};

use serde::{Deserialize, Serialize};

/// Which shell a computer's commands are written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    Windows,
    Mac,
    Linux,
}

/// A computer commands run on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Computer {
    pub id: String,
    pub name: String,
    /// "Windows 11".
    pub os: String,
    pub family: Family,
    /// Where it is, tried in order: its name on the network, which outlives a new address, then the address it had.
    pub addresses: Vec<String>,
    pub port: u16,
    pub user: String,
    /// `ssh-ed25519 AAAA…`, from the computer itself while it was added.
    pub host_key: String,
    /// The folder commands begin in; its home folder without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_in: Option<String>,
}

/// A computer that may run commands on this one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Allowed {
    pub id: String,
    pub name: String,
    pub key: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// This computer's own id, which others know it by.
    id: String,
    #[serde(default)]
    computers: Vec<Computer>,
    #[serde(default)]
    allowed: Vec<Allowed>,
}

#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
    pub id: String,
    pub computers: Vec<Computer>,
    pub allowed: Vec<Allowed>,
}

/// What Claude and you type for a computer called `name`: "Gaming PC" is `gaming-pc`.
pub fn handle(name: &str) -> String {
    let words: Vec<String> =
        name.to_lowercase().replace(['\'', '\u{2019}'], "").split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_owned).collect();
    if words.is_empty() {
        "computer".into()
    } else {
        words.join("-")
    }
}

impl Computer {
    /// What `wings run` takes for it.
    pub fn handle(&self) -> String {
        handle(&self.name)
    }

    /// The shell its commands are written for, as Claude is told.
    pub fn shell(&self) -> &'static str {
        match self.family {
            Family::Windows => "PowerShell",
            Family::Mac | Family::Linux => "sh",
        }
    }

    /// The name `ssh` knows its host key by, whatever address it is at.
    pub(crate) fn alias(&self) -> String {
        format!("wings-{}", self.id)
    }
}

impl Store {
    /// The folder in Wings' data folder `app_data`.
    pub fn folder(app_data: &Path) -> PathBuf {
        app_data.join("computers")
    }

    /// What was saved. An unreadable file is an error, not an empty list: saving would then forget every computer.
    pub fn load(dir: &Path) -> Result<Store, String> {
        let file = dir.join("computers.json");
        let saved: Saved = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("Couldn't read {}: {e}", file.display()))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Saved { id: crate::encode(crate::random::<9>()), ..Default::default() },
            Err(e) => return Err(format!("Couldn't read {}: {e}", file.display())),
        };
        Ok(Store { dir: dir.to_path_buf(), id: saved.id, computers: saved.computers, allowed: saved.allowed })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn save(&self) -> Result<(), String> {
        let saved = Saved { id: self.id.clone(), computers: self.computers.clone(), allowed: self.allowed.clone() };
        let hosts: String = self.computers.iter().map(|c| format!("{} {}\n", c.alias(), c.host_key)).collect();
        let write = || -> io::Result<()> {
            make_folder(&self.dir)?;
            write_whole(&self.dir.join("known_hosts"), hosts.as_bytes())?;
            write_whole(&self.dir.join("computers.json"), &serde_json::to_vec_pretty(&saved)?)
        };
        write().map_err(|e| format!("Couldn't save your computers: {e}"))
    }

    /// Saves the id made for this computer the first time.
    pub fn keep_id(&self) -> Result<(), String> {
        if self.dir.join("computers.json").exists() {
            Ok(())
        } else {
            self.save()
        }
    }

    /// The computer `wings run <name>` means: its handle, or its name as you wrote it.
    pub fn find(&self, name: &str) -> Option<&Computer> {
        let wanted = handle(name);
        self.computers.iter().find(|c| c.handle() == wanted)
    }

    /// Adds `computer`, or takes its new details when it was added before, under a name no other computer has. Gives back
    /// its id. A computer says its own id, so only the host key shows that it is the one added before: another with that id
    /// is a computer of its own, or it would take the place of yours.
    pub fn add(&mut self, mut computer: Computer) -> String {
        // Ignoring case, as `ssh` does when it looks a host key up by that id.
        let before = self.computers.iter().position(|c| c.id.eq_ignore_ascii_case(&computer.id));
        match before.filter(|at| self.computers[*at].host_key == computer.host_key) {
            Some(at) => {
                computer.name = self.computers[at].name.clone();
                computer.start_in = self.computers[at].start_in.clone();
                self.computers[at] = computer.clone();
            }
            None => {
                if before.is_some() {
                    computer.id = crate::encode(crate::random::<9>());
                }
                computer.name = self.free_name(&computer.name, None);
                self.computers.push(computer.clone());
            }
        }
        computer.id
    }

    /// `name`, with a number after it when another computer than `except` would answer to it.
    pub fn free_name(&self, name: &str, except: Option<&str>) -> String {
        let taken = |name: &str| self.computers.iter().any(|c| Some(c.id.as_str()) != except && c.handle() == handle(name));
        std::iter::once(name.to_owned()).chain((2..).map(|n| format!("{name} {n}"))).find(|name| !taken(name)).unwrap()
    }

    pub fn key_file(&self) -> PathBuf {
        self.dir.join("key")
    }

    /// Wings' public key as `ssh-ed25519 AAAA…`, made the first time it is asked for.
    pub fn public_key(&self) -> Result<String, String> {
        let (key, public) = (self.key_file(), self.dir.join("key.pub"));
        if !public.exists() {
            make_folder(&self.dir).map_err(|e| format!("Couldn't make {}: {e}", self.dir.display()))?;
            // A key without its public half is one whose making was cut short.
            let _ = fs::remove_file(&key);
            let mut keygen = Command::new(crate::ssh::program("ssh-keygen"));
            keygen.args(["-q", "-t", "ed25519", "-N", "", "-C", "wings", "-f"]).arg(&key);
            let out = crate::ssh::hidden(&mut keygen).output().map_err(|e| format!("Couldn't run ssh-keygen: {e}"))?;
            if !out.status.success() {
                return Err(format!("Couldn't make an SSH key: {}", String::from_utf8_lossy(&out.stderr).trim()));
            }
        }
        let text = fs::read_to_string(&public).map_err(|e| format!("Couldn't read {}: {e}", public.display()))?;
        plain_key(&text).ok_or_else(|| format!("{} isn't an SSH key", public.display()))
    }

    /// What Claude is told of these computers when a session starts, or nothing with none.
    pub fn told(&self) -> Option<String> {
        let first = self.computers.first()?.handle();
        let list: Vec<String> = self.computers.iter().map(|c| format!("{} ({}, {})", c.handle(), c.os, c.shell())).collect();
        Some(format!(
            "The user's other computers: {}. In Bash, `wings run {first} '<command>'` runs a command there, `wings copy <file> {first}:<path>` copies, either way.",
            list.join(", ")
        ))
    }
}

/// Whether `text` can be a user name for `ssh`: letters of any language, digits and what Windows and Unix allow in one, but
/// nothing `ssh` or a shell reads as more than text.
pub(crate) fn plain_user(text: &str) -> bool {
    !text.starts_with('-') && text.trim() == text && !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || " ._-@+/".contains(c))
}

/// Whether `text` can be an address: a name or numbers.
pub(crate) fn plain_address(text: &str) -> bool {
    !text.starts_with('-') && !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || ".-_:".contains(c))
}

/// A system's name as Claude is told it, in its instructions: words and numbers only.
pub(crate) fn plain_os(text: &str) -> String {
    let words: String = text.chars().filter(|c| c.is_alphanumeric() || " .-".contains(*c)).take(40).collect();
    words.trim().to_owned()
}

/// `ssh-ed25519 AAAA…` out of a public key line, without its comment. Nothing else passes: it ends up in the file that
/// says who may sign in.
pub fn plain_key(line: &str) -> Option<String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let mut words = line.split_whitespace();
    let (kind, blob) = (words.next()?, words.next()?);
    let bytes = STANDARD.decode(blob).ok()?;
    (kind == "ssh-ed25519" && bytes.len() == 51 && bytes.starts_with(b"\0\0\0\x0bssh-ed25519\0\0\0 ")).then(|| format!("{kind} {blob}"))
}

fn make_folder(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Writes `bytes` to `path` whole or not at all, for you only.
fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("wings-tmp");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4f";

    pub(crate) fn computer(id: &str, name: &str) -> Computer {
        Computer {
            id: id.into(),
            name: name.into(),
            os: "Windows 11".into(),
            family: Family::Windows,
            addresses: vec!["gaming-pc.local".into(), "192.0.2.7".into()],
            port: 22,
            user: "sam".into(),
            host_key: KEY.into(),
            start_in: None,
        }
    }

    pub(crate) fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wings-computers-{name}-{}", crate::encode(crate::random::<6>())));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn computers_are_kept_and_found_by_the_name_you_gave_them() {
        let dir = folder("kept");
        let mut store = Store::load(&dir).unwrap();
        store.add(computer("a", "Gaming PC"));
        store.add(computer("b", "gaming pc"));
        store.save().unwrap();
        let store = Store::load(&dir).unwrap();
        assert_eq!(store.computers.iter().map(Computer::handle).collect::<Vec<_>>(), ["gaming-pc", "gaming-pc-2"], "two never answer to one name");
        assert_eq!(store.find("Gaming PC").unwrap().id, "a");
        assert_eq!(store.find("gaming-pc-2").unwrap().id, "b");
        assert_eq!(handle("Sam’s MacBook Pro"), "sams-macbook-pro");
        assert!(store.find("laptop").is_none());
        assert_eq!(fs::read_to_string(dir.join("known_hosts")).unwrap(), format!("wings-a {KEY}\nwings-b {KEY}\n"));
        assert!(store.told().unwrap().contains("gaming-pc (Windows 11, PowerShell)"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn adding_a_computer_again_keeps_your_name_and_folder_for_it() {
        let dir = folder("again");
        let mut store = Store::load(&dir).unwrap();
        store.add(Computer { start_in: Some("C:\\Projects".into()), ..computer("a", "Gaming PC") });
        store.add(Computer { user: "alex".into(), ..computer("a", "DESKTOP-1") });
        let kept = [Computer { start_in: Some("C:\\Projects".into()), user: "alex".into(), ..computer("a", "Gaming PC") }];
        assert_eq!(store.computers, kept);
        // Another computer that says the same id: yours stays as it is.
        let id = store.add(Computer { host_key: KEY.replace("AgME", "AgMF"), ..computer("a", "Gaming PC") });
        assert_eq!((&store.computers[..1], store.computers[1].name.as_str(), store.computers[1].id == id), (&kept[..], "Gaming PC 2", id != "a"));
        // Nor does it pass for yours with the id in capitals, which `ssh` reads as the same.
        let id = store.add(Computer { host_key: KEY.replace("AgME", "AgMG"), ..computer("A", "Gaming PC") });
        assert_ne!(id.to_lowercase(), "a");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_cant_be_read_is_an_error_so_saving_never_forgets_it() {
        let dir = folder("broken");
        fs::write(dir.join("computers.json"), "{ not json").unwrap();
        assert!(Store::load(&dir).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_plain_key_passes_as_one() {
        assert_eq!(plain_key(&format!("{KEY} sam@laptop\n")).as_deref(), Some(KEY));
        for bad in ["", "ssh-rsa AAAAB3NzaC1yc2E=", "ssh-ed25519 AAAA", "command=\"x\" ssh-ed25519 AAAA", &format!("ssh-ed25519 {}", &KEY[20..])] {
            assert_eq!(plain_key(bad), None, "{bad}");
        }
    }
}
