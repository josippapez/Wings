# Conventions

Project-wide rules. Each has its reason in a clause. Linked docs own the details.

## Public and general

- **No client specifics.** Wings is a general app and the repo is public. No client or company names, org, project or repo names, people, real ticket, PR or build numbers, or domains in code, comments, tests, fixtures, docs, plugins or commits. Use placeholders (`o`, `My Project`, `r`, `1234`). Grep your diff and message for such terms before committing, and tell every subagent up front.
- **Nothing private in the repo:** no emails, machine paths or personal notes.
- **Never overtake the user's settings.** Where Wings adds itself to Claude Code (MCP, hooks, status line), it chains in front of what the user has and never replaces it, and Disconnect restores the file as it was. See `crates/wings-connect/src/settings.rs`.

## Breaking changes

- **No backward compatibility.** Wings is internal and every plugin is ours: break cleanly and update our plugins. No aliases, fallbacks or old-API shims, and no CSS or code kept for old hosts. Revisit if Wings gets outside users.
- **Exception: the user's data.** A change that would lose what a user already has migrates it in place. Example: an installed `claude-chat` becomes `chat` on start, keeping its approval, storage, secrets, sign-ins, saved tabs and running chats; a plugin's storage file was split into a folder on first use (`plugins/README.md`, `wings.storage`).
- `minWingsVersion` is for a plugin that needs something only a newer app has, so older apps don't install it. It is not a way to keep old behaviour.

## Shipping

- Release the app by [releasing.md](releasing.md).
- **Plugins in this repo** (`plugins/<id>`): bump `version` in its `wings-plugin.json`, rebuild its modules without `--quick` (they are committed, the install has no build step), and push `main`. Wings offers the update when `version` goes up. Set `minWingsVersion` when it needs a newer app.
- **Plugins in their own repo:** Wings updates them from the repo's newest GitHub release, not from `main`. Bump `version`, push, `cargo wings-plugin pack`, then `gh release create v<version> <id>.wings-plugin -R <owner>/<repo> --target main --generate-notes`. A push without the release reaches nobody. See `plugins/README.md`.
- **SDK crates** (`packages/plugin-rs` is `wings-plugin`, `packages/cargo-wings-plugin`): plugins outside this repo take them from crates.io. When what a crate ships changes, bump its version in the same change and tell the owner to publish, since publishing needs their sign-in.

## Tests

- A regression test for a fix, which fails on the old code, and a few cases for shared helpers many plugins use. No quotas ("a test per plugin"), and never more test code than feature code. Scope "Done when" in an issue to the tests the change needs.
- Moving parts and per-frame code have their own required tests and measurement: [moving-parts.md](../.claude/rules/moving-parts.md), [performance.md](../.claude/rules/performance.md).

## Design and UI

- **Mockup before UI code.** A design proposal or redesign idea gets a before/after mockup (an HTML page) and the owner's pick before any code edit. "Yes, do it" on a list of proposals means "show me", not "ship it".
- **Direction:** a modern, very fluid app with clear hover and press states and motion. Quiet sidebar and chrome in the manner of Notion and devin.ai (icon and label rows, soft hovers, small status dots), pill tabs and terminals as rounded cards with their own header actions. Never use a deprecated API, option or icon: check for `@deprecated` and compiler warnings first. The app is native GPUI (`apps/native`) and plugins describe screens as data; the old Tauri web view, shadcn, Base UI and Tailwind no longer apply.
- Pages: [page-design.md](../.claude/rules/page-design.md) and the `wings-page-design` skill. Anything that moves: [moving-parts.md](../.claude/rules/moving-parts.md).
- **The PR tab mirrors the host UI** (Azure DevOps, GitHub): same content and structure as the host's own PR Overview, with better layout and readability. Never hide, group or fold content (bot comments, pushes) because it looks noisy. When a host view looks crammed, compare with a screenshot of the host and ask before removing anything.
- **Provider icons:** one central set of icons in `apps/native/assets/icons`, and one table that gives each provider its icon and colour. A plugin names its icon (in `wings-plugin.json` or `plugin-icons.json`, see `plugins/README.md`) and never ships its own copy of a provider's mark. The chat and the plugins draw the same mark for a provider.

## Sessions and the chat

- The chat is provider-neutral: it draws any coding agent from the frames of a session provider plugin and knows no provider by name. Provider specifics live in the provider plugin, under `x.<provider>.*` frames. Contract: [session-providers.md](session-providers.md).

## Parallel agents in one checkout

- Build and test only through `sh scripts/build.sh` ([builds.md](../.claude/rules/builds.md)). Never set `CARGO_TARGET_DIR`, and don't build in a worktree.
- **Stage by path** (`git add <file>`, `git commit <file>`), never `git add -A` or `git commit -a`: the tree holds other agents' unfinished work.
- **A compile error in a file you didn't touch is another agent's.** Say so; don't fix it.
- A `--quick` plugin build is for trying and screenshots only. A hook refuses a commit that holds one.
- Edit only the files your task owns. New scope that arrives while an agent is busy goes to a new agent, in a worktree if their files overlap, not onto the busy one.
- Tell every subagent the no-client-specifics rule and the build rule in its brief.

## Tracker

The Wings Issues plugin (`plugins/tasks`) is the issue tracker, local to Wings. Use it from Bash in a Wings terminal, in the project of that pane; arguments are `key=value`.

```sh
wings tasks list [status=todo|in_progress|in_review|done|canceled|all] [type=...] [query=...]
wings tasks get key=WEB-12
wings tasks create title="..." description="Goal ... Scope ... Done when ... Validation ..." [type=task|bug|feature|epic] [status=...] [priority=urgent|high|medium|low] [parent=KEY]
wings tasks update key=WEB-12 status=in_progress [priority=... branch=... pr=... commit=...]
wings tasks log key=WEB-12 text="what changed or what blocks it"
```

- Before a task that changes files, find its issue with `list` or `create` one. A question, check or review gets none.
- Move the status as the work moves, and `log` a note when a turn changed files or finished, paused or blocked the work. Link the branch, PR and commits with the `update` fields.
- **Never put a tracker key in a commit message, branch name or PR.** Keys stay local; the plugin's setting denies such commands by default.

## Usage limits

To work until a usage threshold ("stop at 85% of the weekly limit"), read the numbers with `wings chat usage` (a chat's own account by default, `account=<name>` for another). It reports each account's 5-hour and weekly use, their reset times and how old the numbers are. Don't read claude-hud's status-line file: it isn't written in a Wings chat.

## Commits

Read `git log --oneline -30` and match it.

- One plain sentence: `Component: what changed`, for example `Chat: Ask Claude on an artifact goes back to the chat that opened it`. Name the component first (`Chat`, `Claude Code`, `Plugin SDK`, `Workspace`, `Plugin host`) and describe the change, not the file.
- Version bumps lead with the version: `Wings 0.2.204: pick the agent for a new chat, ...`, `Chat 0.97.2: rebuild the modules`.
- No tracker keys and no attribution lines. Commit only your own files, by path, and don't push unless asked.
