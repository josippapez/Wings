//! A web browser in a tab, drawn by WebKit: an address bar that searches, history suggestions, cookies kept between runs,
//! sign-in copied from another browser on this Mac and Safari web extensions.
//!
//! The crate builds four frames. The main script (`--features main`, `main_frame.rs`) has nothing to do: the plugin
//! needs one to load. Each browser tab (`--features browser`, `browser_page.rs`) and the settings page
//! (`--features settings`, `settings_page.rs`) read what is kept (history, settings) from storage themselves. The modal
//! (`--features access`, `access_page.rs`) asks the person to let agents use a site.

// Each frame uses its own part of the crate.
#![allow(dead_code)]

#[cfg(feature = "main")]
mod access;
#[cfg(feature = "access")]
mod access_page;
mod address;
mod agent_demo;
mod agent_input;
mod agent_js;
#[cfg(feature = "settings")]
mod agent_settings;
#[cfg(feature = "browser")]
mod agent_page;
mod agent_webmcp;
#[cfg(feature = "main")]
mod agent_tools;
#[cfg(feature = "browser")]
mod browser_page;
#[cfg(feature = "browser")]
mod claude_ai;
#[cfg(feature = "browser")]
mod downloads;
#[cfg(feature = "settings")]
mod engine_settings;
mod extension;
mod history;
#[cfg(feature = "main")]
mod main_frame;
mod settings;
#[cfg(feature = "settings")]
mod settings_page;
#[cfg(feature = "settings")]
mod site_settings;
mod profile;
mod protocol;
mod start_page;
#[cfg(feature = "browser")]
mod pane_chrome;
#[cfg(feature = "browser")]
mod tabs;
mod wait;
