//! Adding a computer that doesn't run Wings: a script you paste there lets this one in, and says what to type here.
//!
//! The script carries a secret made for this one time. It leaves a hash of the computer's host key with that secret, so
//! Wings knows on its first visit that it reached the computer you pasted it on, not another that answers in its place.

use std::fs;

use ring::hmac;

use crate::{
    allow::key_line,
    encode, random,
    ssh::{self, Keys},
    store::{plain_address, plain_key, plain_os, plain_user, Computer, Family, Store},
};

/// One computer being added.
#[derive(Clone)]
pub struct ByHand {
    /// The computer's id once it is added.
    id: String,
    secret: String,
    key: String,
}

/// `sam@192.168.1.20`, or with a port after a colon.
fn parse(typed: &str) -> Option<(String, String, u16)> {
    let typed = typed.trim().trim_start_matches("ssh ").trim();
    let (user, host) = typed.rsplit_once('@')?;
    let (host, port) = match host.rsplit_once(':') {
        Some((name, port)) if !name.contains(':') => (name, port.parse().ok()?),
        _ => (host.trim_matches(['[', ']']), 22),
    };
    // `ssh` takes no backslash in a name, and Windows takes a slash for one.
    let user = user.replace('\\', "/");
    (plain_user(&user) && plain_address(host)).then(|| (user, host.to_owned(), port))
}

impl ByHand {
    pub fn new(store: &Store) -> Result<ByHand, String> {
        let id: String = encode(random::<12>()).chars().filter(char::is_ascii_alphanumeric).collect();
        Ok(ByHand { id, secret: encode(random::<24>()), key: key_line(&store.public_key()?, &store.id) })
    }

    /// What to paste there: in PowerShell opened as administrator on Windows, in a terminal elsewhere.
    pub fn script(&self, family: Family) -> String {
        let script = match family {
            Family::Windows => include_str!("scripts/by_hand.ps1").replace("{{OPEN}}", concat!(include_str!("scripts/trust.ps1"), include_str!("scripts/open.ps1")).trim_end()),
            Family::Mac => include_str!("scripts/unix.sh")
                .replace("{{OFF}}", "Turn on Remote Login in System Settings, General, Sharing.")
                .replace("{{ADDRESS}}", "ipconfig getifaddr \"$(route -n get default | awk '/interface:/ { print $2 }')\""),
            Family::Linux => include_str!("scripts/unix.sh")
                .replace("{{OFF}}", "Install this computer's SSH server (openssh-server).")
                .replace("{{ADDRESS}}", "hostname -I | awk '{ print $1 }'"),
        };
        script.replace("{{KEY}}", &self.key).replace("{{TOKEN}}", &self.secret).replace("{{PAIR}}", &self.id)
    }

    /// Visits the computer at what the script said to type, makes sure it is the one it ran on, and gives it back.
    pub fn visit(&self, store: &Store, typed: &str, family: Family) -> Result<Computer, String> {
        let (user, host, port) = parse(typed).ok_or("Type what the script says at its end, like sam@192.168.1.20.")?;
        let mut computer = Computer {
            id: self.id.clone(),
            name: host.clone(),
            os: String::new(),
            family,
            addresses: vec![host],
            port,
            user,
            host_key: String::new(),
            start_in: None,
        };
        let proof = format!("wings-{}", self.id);
        // An empty first line when the script never ran there.
        let ask = match family {
            Family::Windows => {
                format!("$f=\"$env:ProgramData\\ssh\\{proof}\";\"$(Get-Content $f -ErrorAction Ignore)\";$env:COMPUTERNAME;(Get-CimInstance Win32_OperatingSystem).Caption;Remove-Item $f -ErrorAction Ignore")
            }
            Family::Mac => {
                format!("cat ~/.ssh/{proof} 2>/dev/null || echo; scutil --get ComputerName; echo \"macOS $(sw_vers -productVersion)\"; rm -f ~/.ssh/{proof}")
            }
            Family::Linux => format!("cat ~/.ssh/{proof} 2>/dev/null || echo; hostname; . /etc/os-release; echo \"$PRETTY_NAME\"; rm -f ~/.ssh/{proof}"),
        };
        let hosts = store.dir().join(format!("meeting-{}", self.id));
        let said = ssh::output(&Keys { key: store.key_file(), hosts: hosts.clone(), checking: "accept-new" }, &computer, &ask);
        let met = fs::read_to_string(&hosts).unwrap_or_default();
        let _ = fs::remove_file(&hosts);
        let said = said.map_err(|why| match why.contains(ssh::NOT_LET_IN) {
            true => format!("{} {} yet. Run the script there first, and check the name before the @.", computer.name, ssh::NOT_LET_IN),
            false => why,
        })?;
        let mut lines = said.lines().map(str::trim);
        let host_key = met.split_once(' ').and_then(|(_, key)| plain_key(key)).ok_or("That computer has no ed25519 key.")?;
        if !self.proves(&host_key, lines.next().unwrap_or_default()) {
            return Err("That isn't the computer the script ran on. Paste it there again, then type what it says.".into());
        }
        let name: String = lines.next().unwrap_or_default().chars().filter(|c| !c.is_control()).take(40).collect();
        if !name.is_empty() {
            computer.addresses.insert(0, format!("{}.local", name.to_lowercase().trim_end_matches(".local")));
            computer.name = name;
        }
        computer.os = plain_os(lines.next().unwrap_or_default().trim_start_matches("Microsoft "));
        computer.host_key = host_key;
        Ok(computer)
    }

    fn proves(&self, host_key: &str, proof: &str) -> bool {
        let Some((_, blob)) = host_key.split_once(' ') else { return false };
        let bytes: Option<Vec<u8>> = (0..proof.len() / 2).map(|n| u8::from_str_radix(proof.get(n * 2..n * 2 + 2)?, 16).ok()).collect();
        bytes.is_some_and(|bytes| hmac::verify(&hmac::Key::new(hmac::HMAC_SHA256, self.secret.as_bytes()), blob.as_bytes(), &bytes).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::{folder, KEY};

    #[test]
    fn what_the_script_says_to_type_is_understood() {
        assert_eq!(parse(" sam@192.168.1.20\n"), Some(("sam".into(), "192.168.1.20".into(), 22)));
        assert_eq!(parse("WORK\\sam@pc:2222"), Some(("WORK/sam".into(), "pc".into(), 2222)));
        assert_eq!(parse("Ana Kovač@pc"), Some(("Ana Kovač".into(), "pc".into(), 22)));
        assert_eq!(parse("sam@fe80::1"), Some(("sam".into(), "fe80::1".into(), 22)));
        for bad in ["192.168.1.20", "sam@", "@pc", "sam@-oProxyCommand=x", "sam@a b", "sam@pc:x", "${HOME}@pc", "%h@pc", "sam@%h", "a\"b@pc"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn each_script_is_whole_and_only_the_computer_it_ran_on_proves_itself() {
        let dir = folder("by-hand");
        let store = Store::load(&dir).unwrap();
        let by_hand = ByHand::new(&store).unwrap();
        for family in [Family::Windows, Family::Mac, Family::Linux] {
            let script = by_hand.script(family);
            assert!(!script.contains("{{"), "{script}");
            assert!(script.contains(&by_hand.key) && script.contains(&by_hand.secret), "{script}");
        }
        let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, by_hand.secret.as_bytes()), KEY.split_once(' ').unwrap().1.as_bytes());
        let proof: String = tag.as_ref().iter().map(|byte| format!("{byte:02x}")).collect();
        assert!(by_hand.proves(KEY, &proof));
        let another = KEY.replace("AgME", "AgMF");
        assert_ne!(another, KEY);
        assert!(!by_hand.proves(KEY, "") && !by_hand.proves(KEY, "zz") && !by_hand.proves(&another, &proof));
        fs::remove_dir_all(dir).unwrap();
    }
}
