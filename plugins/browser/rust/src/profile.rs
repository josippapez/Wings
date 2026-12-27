//! The browser profiles: Main, the plugin's own store, and one for each Claude account, which the chat's pages and Claude's tabs
//! on that account use. A tab with no `Profile` is in Main.

use serde_json::{Value, json};

/// What Main is called.
pub const MAIN: &str = "Main";

/// The browser profile of a Claude account: the `partition` of its web views, a store of this plugin's of its own, and the
/// account's name, none for the default account.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub partition: String,
    pub account: Option<String>,
}

impl Profile {
    /// The profile `{ partition, account }` names, or none.
    pub fn from_json(profile: &Value) -> Option<Self> {
        Some(Self { partition: profile["partition"].as_str().filter(|key| !key.is_empty())?.to_owned(), account: profile["account"].as_str().map(str::to_owned) })
    }

    pub fn to_json(&self) -> Value {
        json!({ "partition": self.partition, "account": self.account })
    }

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
        format!("{} profile: the sign-ins you, the chat and Claude's tabs share on {account}.", self.label())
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
