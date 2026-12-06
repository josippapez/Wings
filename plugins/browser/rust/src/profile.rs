//! The browser profile of a Claude account, which an agent's tab keeps its cookies in. The Browser tool side tells it with each
//! call (`agent_tools.rs`) and the page applies it (`tabs.rs`).

/// The browser profile of the Claude account an agent's tab runs under: the `partition` of its web view, a store of this
/// plugin's of its own, and the account's name for the chip ("default account" when none).
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub partition: String,
    pub account: Option<String>,
}

impl Profile {
    /// The account as the chip names it: its name with a capital, or "Default".
    pub fn label(&self) -> String {
        let name = self.account.as_deref().unwrap_or("default");
        let mut chars = name.chars();
        chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
    }

    /// What the chip says on hover.
    pub fn explained(&self) -> String {
        let account = match &self.account {
            Some(_) => format!("your {} account", self.label()),
            None => "your default account".to_owned(),
        };
        format!("Claude's own browser profile for {account}. Your sign-ins in the Browser aren't shared with it.")
    }

    /// The profile of a Claude account, `None` being the default one. The partition is the account's name in lowercase letters,
    /// digits and dashes, at most 32, as Claude chat names the store of its artifacts (a view takes 1 to 32 of `a-z`, `0-9`, `-`).
    pub fn of_account(account: Option<&str>) -> Self {
        let Some(name) = account else { return Self { partition: "default".into(), account: None } };
        let mut key = String::new();
        for c in name.to_lowercase().chars() {
            let c = if c.is_ascii_lowercase() || c.is_ascii_digit() { c } else { '-' };
            if c != '-' || !(key.is_empty() || key.ends_with('-')) {
                key.push(c);
            }
        }
        key.truncate(32);
        let key = key.trim_end_matches('-');
        Self { partition: if key.is_empty() { "account".into() } else { key.to_owned() }, account: Some(name.to_owned()) }
    }
}
