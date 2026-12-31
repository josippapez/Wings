//! Chat (experimental): a coding agent (Claude Code, Antigravity) as a chat in a tab instead of a terminal. The crate builds three frames. The
//! main (`--features main`, `main_frame.rs`) puts a Chat badge on Claude's terminals, whose button moves the session
//! into a chat tab. The chat page (`--features chat`, `chat.rs` and `view.rs`) runs Claude Code headless and draws the
//! session from what it prints (`session.rs`). The subagent sidebar (`--features subagent`, which is the chat's code with
//! `subagent_sidebar.rs` as its start) is Wings' right sidebar for one subagent, and the pane sidebar (`--features pane`,
//! `pane_sidebar.rs`) is that sidebar for one pane a Claude Code plugin opened (`mod_pane.rs`). The settings page (`--features settings`,
//! `settings_page.rs`) is in Wings Settings and sets what every chat reads (`prefs.rs`).

// Each frame uses its own part of the crate.
#![allow(dead_code)]

/// What a chat tab tells main when a turn ended, so the sidebar's Chats list reads the session again.
#[cfg(any(feature = "main", feature = "chat", test))]
pub const SESSION_SAVED: &str = "session-saved";

mod artifact;
mod actions;
#[cfg(feature = "chat")]
mod auto_continue;
#[cfg(feature = "chat")]
mod actions_view;
mod blocked;
mod builtin;
#[cfg(feature = "chat")]
mod bookmarks;
#[cfg(feature = "chat")]
mod branch;
#[cfg(feature = "chat")]
mod browsing;
#[cfg(feature = "chat")]
mod chat;
mod agent_list;
#[cfg(feature = "chat")]
mod agents;
#[cfg(feature = "chat")]
mod link;
#[cfg(feature = "chat")]
mod dock;
#[cfg(feature = "chat")]
mod help_view;
#[cfg(feature = "chat")]
mod screens;
#[cfg(any(feature = "chat", test))]
mod code_view;
#[cfg(feature = "chat")]
#[cfg(feature = "chat")]
mod tool_pictures;
mod composer;
mod computer_call;
mod commands;
#[cfg(any(feature = "chat", test))]
mod conversation;
mod menu_reload;
#[cfg(any(feature = "chat", test))]
mod copy;
#[cfg(feature = "chat")]
mod code_words;
mod diff_preview;
#[cfg(feature = "chat")]
mod diff_view;
mod edits;
#[cfg(feature = "chat")]
mod edits_view;
mod elicitation;
#[cfg(feature = "chat")]
mod elicitation_view;
mod findings;
mod shared_files;
#[cfg(feature = "chat")]
mod shared_files_view;
#[cfg(feature = "chat")]
mod findings_view;
mod dialogs;
mod direct;
#[cfg(feature = "chat")]
mod dialogs_view;
mod refusal;
#[cfg(feature = "chat")]
mod refusal_view;
mod held;
#[cfg(feature = "chat")]
mod held_view;
mod folds;
#[cfg(any(feature = "chat", test))]
mod file_links;
#[cfg(any(feature = "chat", test))]
mod fork;
#[cfg(feature = "chat")]
mod fork_view;
#[cfg(any(feature = "main", all(test, not(feature = "chat"))))]
mod main_frame;
#[cfg(any(feature = "main", all(test, not(feature = "chat"))))]
mod open_chat;
mod coordinator;
mod threads;
#[cfg(feature = "chat")]
mod thread_mail;
#[cfg(feature = "chat")]
mod threads_pane;
#[cfg(feature = "chat")]
mod context_pane;
#[cfg(any(feature = "main", all(test, not(feature = "chat"))))]
mod usage_tool;
mod images;
#[cfg(feature = "chat")]
mod issues;
#[cfg(feature = "chat")]
mod limit_view;
mod limit_wait;
#[cfg(any(feature = "chat", test))]
mod mentions;
mod goal;
#[cfg(feature = "chat")]
mod goal_view;
mod notices;
mod retry;
mod scheduled;
#[cfg(any(feature = "chat", test))]
mod signin;
#[cfg(feature = "chat")]
mod scheduled_view;
#[cfg(feature = "chat")]
mod pictures_view;
mod pass;
mod plan_doc;
#[cfg(feature = "chat")]
mod plan_doc_view;
#[cfg(feature = "chat")]
mod pills;
mod plan_limit;
mod plugins;
#[cfg(feature = "chat")]
mod plugins_view;
mod prefs;
#[cfg(feature = "chat")]
mod rail;
#[cfg(feature = "chat")]
mod project_tabs;
#[cfg(feature = "chat")]
mod tab_face;
#[cfg(feature = "chat")]
mod title_menu;
#[cfg(feature = "chat")]
mod search;
mod review;
#[cfg(any(feature = "chat", test))]
mod reattach;
#[cfg(feature = "chat")]
mod rewind_view;
mod mods;
#[cfg(feature = "chat")]
mod mods_view;
#[cfg(feature = "chat")]
mod mods_markdown;
#[cfg(feature = "chat")]
mod mod_pane;
#[cfg(feature = "pane")]
mod pane_sidebar;
#[cfg(any(feature = "chat", test))]
mod refs;
mod refused;
mod remote;
#[cfg(feature = "chat")]
mod pull;
#[cfg(feature = "chat")]
mod pull_view;
#[cfg(feature = "chat")]
mod refs_view;
#[cfg(feature = "chat")]
mod link_card;
#[cfg(feature = "chat")]
mod live_output;
mod session;
#[cfg(any(feature = "chat", feature = "settings"))]
mod claude_version;
#[cfg(feature = "chat")]
mod open_in;
#[cfg(feature = "settings")]
mod settings_page;
#[cfg(any(feature = "settings", test))]
mod settings_preview;
mod instructions;
mod setup;
mod shell;
mod skills;
#[cfg(feature = "chat")]
mod skills_view;
mod spend;
#[cfg(feature = "chat")]
mod setup_view;
#[cfg(feature = "chat")]
mod status_view;
#[cfg(feature = "chat")]
mod subagent_relay;
#[cfg(feature = "subagent")]
mod subagent_sidebar;
#[cfg(feature = "chat")]
mod subagent_tab;
#[cfg(feature = "chat")]
mod subagent_view;
mod subagents;
mod peer_call;
#[cfg(feature = "chat")]
mod peers;
mod shell_cmd;
mod issue_call;
mod forge_call;
#[cfg(feature = "chat")]
mod issue_card;
#[cfg(feature = "chat")]
mod forge_card;
#[cfg(feature = "chat")]
mod terminals;
mod terminal_commands;
#[cfg(feature = "chat")]
mod tasks_view;
#[cfg(any(feature = "chat", test))]
mod checklist;
#[cfg(feature = "chat")]
mod titles_view;
mod titles;
#[cfg(feature = "chat")]
mod trust;
#[cfg(feature = "chat")]
mod uncommitted;
mod usage;
#[cfg(feature = "chat")]
mod usage_view;
#[cfg(feature = "chat")]
mod view;
#[cfg(feature = "chat")]
mod helpers_strip;
#[cfg(feature = "chat")]
mod pane;
#[cfg(feature = "chat")]
mod place;
#[cfg(feature = "chat")]
mod ring;
// The Settings page sets the view mode too.
mod view_mode;
#[cfg(feature = "chat")]
mod worktree;
mod workflow;
