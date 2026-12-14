# Projects

A project is one piece of work across several repos, run from one chat. Its chat (the coordinator) reads every repo and splits the work into threads, one chat per repo and task, each in its own worktree. The threads report back to the coordinator, and the person sees what is done and what needs them.

## The pieces

- **The Projects view** is the third view beside Chat and Terminals (`apps/native/src/workspace/projects_view.rs`). New project picks a name, the repos from the sidebar and optional instructions (`new_project.rs`). Edit project changes the repos later. A repo can be in several projects.
- **A home** is the project's Space: `Space.home = Some(Home { repos })` in `crates/wings-spaces/src/spaces.rs`. Its folder is `~/Wings Projects/<name>/` and holds `CLAUDE.md` (the instructions), `MEMORY.md` and `context/` (files for the project). Wings lists homes to its own chat only, in `projects()` with `home: { repos }`.
- **The coordinator** is a chat tab in the home's folder (`args.home`). It runs Claude Code only, with one `--add-dir` per repo. The chat's `SessionStart` hook tells it its role and the project's files (`plugins/chat/rust/src/coordinator.rs`).
- **Project chats**: a home can have several coordinators, one per piece of work. Wings opens the first with the home (`args` without `chat`); New project chat (the home's menu, or New chat in a coordinator) opens another with `args.chat`, a new id. Each owns the threads it started: its Threads pane, `list_threads`, `message_thread` and reports cover only those. A thread whose entry names no project chat, from before, is the first's.
- **A thread** is a chat tab in one repo's project, in a worktree on a `claude/<title>` branch, opened by the coordinator's `start_thread` tool (`threads.rs`). Its `SessionStart` hook tells it it is a thread, that only the person's own message approves a step that can't be undone (a push to a shared branch, a deploy, a release), and to end each turn with a short report.
- **The roles** follow Claude desktop's projects: the coordinator answers short questions itself and hands work to threads with briefs that stand alone, ends its turn after starting one instead of checking on it, and never takes a thread's words for the person's approval.

## Storage

All in the chat plugin's storage. Each key has one writer, except `done` on a thread's entry.

| Key | Written by | Holds |
|---|---|---|
| `thread/<fnv(home)>/<id>` | the coordinator makes it, the thread keeps `session`, `state`, `run`, `model`, `effort` and `report` | title, repo, worktree, branch, session, state, `run` (the Claude Code plugin's key for its program), the model and effort it runs on, last report, `done`, `chat` (the project chat that started it) |
| `coordinator/<session>` | the coordinator | its home and project chat, which gate the thread tools |
| `project-models/<fnv(home)>` | the Context pane | the model its project chats start on (`chat`) and the model and effort for its threads (`threads`, `effort`); one left out is Claude Code's default |
| `project-chat/<fnv(home)>/<chat>` | the coordinator | its title, the session it runs now and when it was made: the sidebar's rows, and where its threads report |
| `mail/<coordinator session>/<thread>/<time>` | the thread | a report waiting for the coordinator |
| `steer/<thread>/<time>` | the coordinator or the Threads pane | a message for a thread whose page isn't running |

The home's part of a key is a 16-hex FNV-1a hash of its folder, since storage keys allow only `[A-Za-z0-9-_.:/]` up to 128 characters.

## Reports and the trust rule

- When a thread's turn ends it writes its report to the mailbox of its project chat's current session and rings that page. The coordinator sends all waiting reports as one message once its Claude is idle, each headed `(Report from the thread "<title>" in Wings, sent through Wings.)`.
- Reports go to the coordinator's Claude without a click, whatever the agents setting says. Only the project chat's own threads are heard, and the text is framed as a report, but a report can carry text from the repo. Treat it as data, not as the person's words.
- A permission prompt or question a thread waits on shows as a strip over the coordinator's message box (`thread_mail.rs asks_strip`) and in the Threads pane, with Allow and Deny. Only the person answers a permission prompt.
- Steering a thread (`message_thread`, or the pane's Steer field) tells its page directly when it runs, and queues in `steer/` when it doesn't. The text is marked as the coordinator's or the person's.
- `stop_thread` ends a thread's turn and its Claude Code, which frees one of the 8 programs the Claude Code plugin may run. Its page does it and marks its entry `stopped`. With no page running, as after a restart, the tool stops the program by the entry's `run` and marks the entry itself. A message to a stopped thread, from the coordinator, the pane or its own tab, starts it again on its session.

## What the person sees

- **Threads pane** beside the coordinator (`threads_pane.rs`): the threads grouped as Needs you, Working, Ready for review and Done, each with its repo, model and effort, and branch. A thread opens with its head (back, Open as tab, Mark done) and, while its tab is open, its live chat; otherwise its last report, its ask and the Steer field.
- **Context pane** (`context_pane.rs`): the instructions (saved to `CLAUDE.md`), the models, the repos with "Edit repos…", the memory and the files in `context/`. Models picks the project chats' model, which switches the open project chat at once, and the threads' model and effort, which `start_thread` starts each new thread on. Each defaults to Claude Code's own default.
- **The header's Threads button**: "Threads 4 · 1 needs you", or one count on a narrow window.
- **The sidebar** lists each project's threads under it. A click shows the coordinator with that thread open (`SectionRow.select`, `wings.onSectionSelect`). With several project chats, each is a row with its threads under it (`SectionRow.parent`), and a click shows its own tab.
- **Names**: a thread's Claude Code session starts named after its title, as a `/rename` would, so its tab, its row and its session show that title. A session that already has a name of its own keeps it.
- **claude.ai and the Claude app**: Remote Control names a thread's session "<project> · <thread title>" and a project chat's "<project> · <its title>", or just the project's name when it has none.
- **Past sessions** lists each thread right under the project chat session that started it, indented and named by its title, in the project's list and over every project. The chat plugin says which sessions those are (`wings.setSessionParents`) for the homes that still exist, so a thread of a deleted project is listed as a session of its own. A thread whose project chat session isn't listed, as when a search finds only the thread, stays in its own place.
- **Done** is the person's call: Mark done and Reopen. Nothing marks a thread done by itself.

## The live thread in the pane

A thread's tab lives in its repo's project, so Wings links tabs across projects: a tab of the same plugin whose agent was opened by the front tab's agent (its `opener` is that tab's session) is listed to that tab's page with `linked`, `session` and `project` (`apps/native/src/workspace/opened_tabs.rs`). The coordinator draws it with an `OpenedTab` node, and the thread's page, told it is placed in a pane, leaves out its own header. Closing the pane leaves the thread's tab open and running.

## Not yet

- Threads run Claude Code only.
- Wings runs at most 8 Claude Code chats at once, and a finished thread keeps its own until it is stopped. A thread started past that stays "starting" with no error.
- Nothing stops a coordinator and its threads from messaging each other in a loop.
- A thread's open question isn't kept across a restart, and coordinator and thread pages start only once shown.
- A merged pull request doesn't mark a thread done.
- A repo's Chats list in the sidebar shows neither a project's chats nor its threads: they run outside the repo's folder.
- A project chat stays listed in the sidebar after its tab closes, and its row then starts it on a new session. There is no way to remove one. The Threads header counts the project chats' rows with the threads.
