//! Plugin pages, drawn with the native UI kit.
//!
//! A page is a WebAssembly module. It runs in its own thread (`runtime`), which sends a tree each time the page
//! renders (`tree`), and `PageView` draws that tree and sends clicks back by handler id. Like Ink or React Native, the
//! page never touches a DOM.
//!
//! A plugin is a main and its pages (`plugin`): each runs in its own thread, and they talk through
//! `wings.broadcast` and share `wings.storage`, as on the desktop.

#[cfg(all(test, feature = "test-support"))]
mod card_fill_tests;
#[cfg(all(test, feature = "test-support"))]
mod cutoff_tests;
#[cfg(feature = "ui")]
pub mod diagram;
#[cfg(all(test, feature = "test-support"))]
mod float_slots_tests;
#[cfg(feature = "ui")]
pub mod images;
#[cfg(feature = "ui")]
pub mod links;
#[cfg(all(test, feature = "test-support"))]
mod live_tests;
#[cfg(all(test, feature = "test-support"))]
mod menu_search_tests;
#[cfg(all(test, feature = "test-support"))]
mod prompt_rail_tests;
pub mod log;
pub mod plugin;
pub mod runtime;
#[cfg(all(test, feature = "test-support"))]
mod tests;
pub mod tree;
#[cfg(feature = "ui")]
mod view;

#[cfg(feature = "ui")]
pub use view::{HEAD_HEIGHT, HeadChanged, HeadPlace, PageView, TABS, TERMINALS, tab_slot, terminal_slot};
