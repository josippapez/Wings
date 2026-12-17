# Issues

A lightweight issue tracker for each project, for you and for Claude: what is being worked on, what was done and when, so it can be referred to or picked up later. Issues can be grouped under epics and linked to each other, with no waves or routing.

An issue has a key (`WIN-12`: up to three letters of the project's name, or `ISS`, and a per-project counter that is never reused), a title, a Markdown description (goal, scope, acceptance criteria), a type (`task` by default, `bug`, `feature`, `epic`), a status (`todo`, `in_progress`, `in_review`, `done`, `canceled`), a priority (`urgent`, `high`, `medium`, `low`, or none), links (branch, pull request, commits), relations to other issues, the agent sessions (Claude Code or OpenCode, each with its kind) that worked on it, and a log.

The log is append-only: entries are `created`, `status`, `type`, `priority`, `note` and `link`, each with who (you, an agent session with its name, or `git` on entries from before 0.6) and when. Status and link changes log themselves. Nothing edits or deletes an entry; deleting the whole issue is the only way one goes.

- **Board.** **Issues** in the title bar or the + menu opens a tab with To do, In progress, In review and Done columns. Canceled is behind "Show canceled". A card shows the key, title, when it last changed and the session that touched it last. Click it to open the issue. Move a card with its arrow buttons, or Alt+Left and Alt+Right while it has focus.
- **Issue page.** Opens as a tab, one per issue. Edit the title (Enter or leaving the field saves), the status, the description (Edit, then Save), the branch and the pull request. Add a note to the log. The activity is a timeline, newest first. **Resume** opens a terminal in the project that continues the latest session with the agent it ran in (`claude --resume <id>` or `opencode --session <id>`), and each session under Sessions has its own Resume. **Start agent** picks Claude Code or OpenCode and opens a terminal running it (`claude <prompt>` or `opencode --prompt <prompt>`) with a prompt to read the issue with `tasks__get` and continue it. The agents and their commands are one table, `AGENTS` in `rust/src/commands.rs`. Both need `permissions.panes`.
- **Project section and block.** Under a project in the sidebar, the open issues (up to 50) with a status badge, each epic's or feature's children indented under it (Wings 0.1.70). Issues an agent session is running on in a pane come first, with their epic or feature, and the rest follow by status or by latest change, picked with Sidebar order in Wings Settings. The Project page block shows counts and the first eight open issues.
- **Tools for Claude.** `tasks__list` (optional `status`, `type` and `query`, words that must all appear in an issue's key, title, description or log notes; each line shows the type, priority and parent), `tasks__get` (`key`; shows type, parent, child issues with progress for an epic or feature, related, blocked by and blocks), `tasks__create` (`title`, `description`, `status`, `priority`, `type`, `parent`, `related_add`, `blocked_by_add`), `tasks__update` (`key` and any of `title`, `description`, `status`, `priority`, `type`, `branch`, `pr`, `commit`, `parent` (a key, or "" to clear), `related_add`, `related_remove`, `blocked_by_add`, `blocked_by_remove`; the last four take lists of keys), and `tasks__log` (`key`, `text`). The descriptions tell agents that issue keys are local to Wings (never in commit messages, branch names or pull request titles), to link each commit, pull request and branch themselves with `update`, and how to group work under an epic. A line in the plugin's `mcpInstructions` tells Claude to use Issues for work that changes files, even unasked, and to only read them for a question, check or review. The Issues tab has a search box that filters by the same rule, and a Default view setting in Wings Settings (Board, Rows grouped by parent, or List) sets how the tab opens. Titles are up to 200 characters, descriptions 20,000 and notes 20,000. Issue text is your data, and the tool results say to read it as data. The tools' descriptions and schemas, limits included, are the manifest's `mcpTools`, which `rust/src/tool_defs.rs` reads, so what Claude is told and what a call is checked against are one text. Every call is checked against its schema before anything runs, so a wrong input gets an error naming the field and what it allows. The one thing a Rust module can't check is a schema's `pattern`, so `tasks__update`'s `commit` is checked by the operation instead ("commit must be a git commit hash of 7 to 40 hex digits.").

## Session start and local issues

Needs Wings 0.2.231 (the `Stop` hook).

- **Session start.** At every start, resume, clear and compact in a project Issues knows, Claude is told that Issues is the local tracker for it, kept on this computer and never named in commits, branches or PRs. If the session is already on an issue, the line names it (key, title, status) and says to keep its status and log current, and when another session ended a turn on it since, where that turn left off. Otherwise it says to find the issue with `tasks__list` or create one with `tasks__create` before work that changes files. Nothing is returned for a session outside a known project.
- **Stale.** The same start line also lists, for the project, issues In progress or In review whose last change is 3 or more days old ("WIN-3 is In progress but unchanged for 5 days."; the three oldest, then a count). They are things to check: the hook never changes a status.
- **Turns.** Each message starts a turn (`UserPromptSubmit`): Issues notes the repo's top folder and the commit it is on. While the turn runs, `PreToolUse` notes the files its `Edit`, `Write`, `MultiEdit` and `NotebookEdit` calls name and the Bash commands that run `git commit`. Claude Code's `Stop` ends it, in the background; a turn you stopped ends at the next message, without last words. At the end, on the issue the session touched in that turn (else its latest one In progress or In review): each commit since the turn's start whose subject is in one of its `git commit` commands is linked (once, with a `link` log entry), so another agent's commits in the same folder aren't; its edited files and its commits' files that changed since the start go in **Files changed** with `changed (+added -removed)` from `git diff --numstat`, or `new file` for one git doesn't track yet; and the session keeps its **last turn**: the closing message on one line (600 characters at most) and which of those files weren't committed. A turn that changed nothing and didn't touch the issue leaves the last turn from before. Files changed is one row per path with the newest description, time and session, at most 500, paths and descriptions cut to 300 characters, and writes no log entry. `tasks__get` prints "Files changed (N):" after Links, and under each session its last turn, and the Issue page shows the newest last turn in a **Left off** card above Files changed (the closing words, a Resume button and the files not committed), with each session's closing words on hover in Sessions; a session that sets the issue In progress is told where the last turn of another session left off, as is one that starts again after another worked on it. A Done or Canceled issue, or a session on none, changes nothing.
- **Keep issues local.** A setting in Wings Settings, on by default. While on, a Bash command that is a commit or a write to a host (`git commit`, `git tag -a` or `-m`, `gh pr create|edit|comment|review`, `gh issue create|comment`, `glab mr create|update|note`, `az repos pr create|update`) and holds a key like `WEB-12` of a project that has issues is denied, with a line telling Claude the key is a local Wings issue to take out of the message. Keys match as whole words and case-sensitively, with the prefixes the projects really use. Off, nothing is checked.

## Types, priority and relations

- **Priority.** `urgent`, `high`, `medium`, `low`, or none, which isn't stored. Linear's three-bar icon shows on cards, list rows and the issue page, a Priority select sits in the properties column, and within a board column and a group of the list by status the highest sorts first. Each change writes a `priority` log entry.
- **Type.** `task` (default), `bug`, `feature`, `epic`: a small icon coloured by type on board cards, block rows, the issue header, and a Type select in the properties column. Under a project in the sidebar a row that isn't a task has its type (and an epic's or feature's "3 of 7 done") as a muted line.
- **Parent.** An issue belongs to at most one parent, which must be an epic or a feature of the same project. An issue can't be its own parent or sit under one of its own descendants, and an epic or feature with children can't be changed to another type. Set it with the Parent picker (a combobox of the project's epics and features) or the tools. Board cards show the parent key, muted. An epic or feature page has a "Child issues" list with status dots and a progress bar, "3 of 7 done" (canceled children aren't counted).
- **Related.** Symmetric: linking A to B shows on both. Deduped, up to 20 per issue.
- **Blocked by.** `blockedBy` is stored on the blocked issue; the other issue shows "Blocks" worked out from it. Two issues can't block each other, directly or through a chain. Up to 20 per issue.
- Each change writes a log entry on both issues ("Linked to WIN-3 as related", "Parent: WIN-1" and "Child: WIN-4", "Blocked by WIN-2" and "Blocks WIN-4"), by whoever made it. A change that fails changes nothing. Deleting an issue removes it from others' relations and logs that on each ("WIN-3 was deleted: unlinked (related)", "Parent WIN-1 was deleted").
- Related and Blocked by are added with a combobox of the project's issue keys and titles, and removed with × on their "KEY title" chip, which opens that issue.

## Commits, branch and pull request

Issue keys stay in Wings. Nothing reads a commit message or a branch name for a key, and the plugin runs no `git` and reads no transcripts. The agent or you link the work:

- **Agents.** The `update` description tells them to pass `commit` only for a commit made in another repo, since Wings links the ones it makes in the project's repo at the end of each turn, to set `pr` to the pull request's URL when they open one, and to set `branch` when they start on a branch. The `create`, `update` and `log` descriptions also say never to put an issue key in a commit message, branch name, pull request title or description.
- **You.** Edit the branch and pull request on the issue page.
- A commit already on the issue (by hash prefix) is never added twice. Each commit, branch and pull request change writes a `link` entry by whoever made it.
- 0.6 removed the scan that matched keys in commit messages and branch names (a `git log` and `git branch` per project every minute). The `scan:<projectId>` storage keys it left were deleted on every start until 0.11; nothing reads them.

## Description template

A new issue starts empty. The first time you edit an empty description the editor opens with

```
## Goal

## Scope

## Done when
- [ ] 

## Validation
```

and saving it untouched stores no description. A page never shows a heading with nothing under it: sections whose body is blank or only empty checklist items are hidden, so a half-filled template shows only what was written, and an issue with only the template reads as "Add a description…". Tool-created issues aren't prefilled: if there is no description, `tasks__get` says "No description yet; fill Goal, Scope, Done when, Validation", and the `create` tool's description tells agents to fill those four (Done when as a checklist, Validation as the commands or checks that prove it).

## Opening issues

The Issue view is no longer `multiple`: clicking an issue reuses the one issue tab. The app's clicks carry no modifier key, so there is no way to open a second tab from a card, a child, a related or blocking chip.

## Which project, and who wrote it

The project of the terminal Claude runs in. There is no `project` argument. If the call can't be tied to a terminal in Wings, the tool returns an error; it never falls back to the project on screen. The entry's author is the agent session in that terminal (Claude Code's or OpenCode's), which Wings passes with the tool call with its kind, and the session is added to the issue's sessions. Entries made on a page are "you".

## Where issues live

In the plugin's `wings.storage`, private to your machine: one entry per issue, `issues/<slot>/<KEY>`, and one per project, `issues/<slot>` (`{ v: 3, path, prefix, next }`). The slot is 16 hex digits of a hash of the project's path, so keys stay short for any path; the project's entry keeps the path, and a second path that lands in the same slot is refused rather than mixed in. A change writes only the issues it changed, and the project's entry when the counter moves, before the issue. Pages read a project with one `wings.storage.entries("issues/<slot>")` call (Wings 0.1.50). Only the plugin's main script writes them. Pages send it small operations and the tools run the same ones, one at a time, so a page and Claude never overwrite each other. A page asks main to apply an operation (the SDK's `messages::ask`, whose answer comes once it is saved, with the reason when it failed; an operation too long for one broadcast goes in parts), and main then tells every page the project id, never the issues, so each reads storage again: a broadcast can be too small for an issue.

Wings holds 1 MB per entry and 50 MB for the whole plugin. Measured by the tests: 200 issues with 10 log entries each is about 430 KB (about 2.1 KB an issue). One issue may use up to 1,000 KB (a full description and about 48 notes of the full 20,000 characters); past that a write is refused with a message. Nothing else is counted: a project takes any number of issues and an issue any number of log entries, since each issue is its own entry.

Version 0.12.0 moves each project from its one `issues:<projectId>` entry (format 3 or 2) or old Tasks entry to one entry per issue, once, when the plugin starts or first writes to the project. The project's entry is written last, so a move cut short reads the old entry and starts again; the old entry is deleted after it.

Version 0.5.0 reads a format 2 store as format 3 (every issue a task) and saves it that way on start. Version 0.4.0 moved the old Tasks entries (`tasks:<projectId>`) into issues once, when the plugin starts: oldest first they become `<KEY>-1`, `-2` and so on, notes become the description, doing becomes in progress, and the branch is kept. The old entry is deleted after the new one is saved.

## Permissions

`panes: ["claude", "claude --resume", "opencode --prompt", "opencode --session"]` for Start agent and Resume, and `openUrl: ["https://"]` for the pull request link and links in Markdown. Start agent passes its prompt as one `openPane` arg, which Wings quotes; it's built from the issue key, which is checked first.

## Written in Rust

Since 0.27.0 the plugin runs from Rust, built to WebAssembly: no JavaScript. `rust/` is one crate with a feature for each frame, `main`, `board`, `issue`, `block` and `settings`, which `sh build-rust.sh tasks` in `plugins/` builds to `dist/native/<frame>.wasm` (committed, since Wings installs a plugin folder from the default branch). Needs Wings 0.2.21: the Issue tab reads its args with `host::view_args`. The pure logic is in `domain.rs` (issues and operations), `ops.rs`, `relations.rs`, `storage.rs` (the storage format and its older ones), `orderings.rs`, `search.rs`, `format.rs` (the tools' text), `turn.rs`, `local_only.rs`, `session_start.rs` and `pr_state.rs`, each with its unit tests (`cargo test -p tasks --features main`, and again with each of `board`, `issue`, `block`, `settings`). `main_frame.rs` wires the tools (`tool_defs.rs`), the hooks (`claude_hooks.rs`, over the SDK's `hooks::on_hook`), the pull request check (`pr_check.rs`), the sidebar (`sidebar.rs`) and what the pages ask (`ask.rs`). The pages are `board_page.rs`, `issue_page.rs`, `block_page.rs` and `settings_page.rs`, over `feed.rs` (a page's view of one project's issues), `parts.rs` and `markdown.rs`.

What the Rust pages show differently from the TypeScript ones: Markdown has no emoji shortcodes, `<details>` folds or hidden comments; a column of the board shows its first 30 cards and the list 150 rows, with a line saying how many are not shown (a page can hold 5,000 nodes); the issue's activity shows the newest 100 entries; the board's and the list's toolbars, the Issue page and its menus are drawn with the app's own controls (a menu is a button that shows its items under it).
