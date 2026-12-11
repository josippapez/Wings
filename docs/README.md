# Docs index

Read [conventions.md](conventions.md) first: it holds the project-wide rules. Then read what the task touches.

## Start here

| Doc | Read it when |
|---|---|
| [conventions.md](conventions.md) | Before any work: rules, the reason for each, and how to ship, track and commit. |
| [../README.md](../README.md) | You need what Wings is, how to install it, or the plugin starter. |
| [../CHANGELOG.md](../CHANGELOG.md) | You release Wings, or need what changed in a version. |

## docs/

| Doc | Read it when |
|---|---|
| [releasing.md](releasing.md) | You ship the app (build, sign, GitHub release), a preview, or a plugin update. |
| [signing.md](signing.md) | Keychain or privacy approvals reset on each build; you set up the local signing certificate. |
| [switch-to-native.md](switch-to-native.md) | You touch the replacement build (`WINGS_SWITCH=1`) or how desktop installs move to the native app. |
| [projects.md](projects.md) | You change Projects: homes, the coordinator chat, threads, their reports and the Threads and Context panes. |
| [session-providers.md](session-providers.md) | You change the chat or a provider plugin (Claude Code, OpenCode, Codex, Antigravity): the `wings.session.v1` calls and frames. |
| [plans/terminal-settings.md](plans/terminal-settings.md) | You add a terminal setting: what exists and what is still missing. |
| [PLAN.md](PLAN.md) | History only: the first plan (2026-10-08). Its Tauri decisions no longer apply. |
| [research/](research/) | History only: research notes from 2026-10-08 (`herdr.md`, `landscape.md`, `claude-code-integration.md`, `plugins-and-mcp.md`, `desktop-and-terminal-stack.md`). Versions and issue states are as of that date. |
| [images/](images/) | Screenshots the README uses. |

## Elsewhere

| Doc | Read it when |
|---|---|
| [../apps/native/README.md](../apps/native/README.md) | You build or run the native app, or change its terminals, updater or settings. |
| [../plugins/README.md](../plugins/README.md) | You write or change a plugin: manifest, permissions, pages, host calls, the built-in plugins. |
| [../packages/plugin-rs/README.md](../packages/plugin-rs/README.md) | You use the `wings-plugin` SDK crate. |
| [../packages/cargo-wings-plugin/README.md](../packages/cargo-wings-plugin/README.md) | You use `cargo wings-plugin` (new, dev, pack). |

## .claude/rules (always loaded)

| Rule | What it says |
|---|---|
| [builds.md](../.claude/rules/builds.md) | Build and test only through `sh scripts/build.sh`. |
| [moving-parts.md](../.claude/rules/moving-parts.md) | Anything that moves draws in a live slot, never in a page or a piece. |
| [performance.md](../.claude/rules/performance.md) | Per-frame, per-key or timer code loads the `wings-performance` skill and reports a measurement. |
| [page-design.md](../.claude/rules/page-design.md) | A page change loads `wings-page-design` and is checked in screenshots. |

## .claude/skills

| Skill | Use it when |
|---|---|
| [wings-plugin](../.claude/skills/wings-plugin/SKILL.md) | You create or change a plugin, a plugin page, or a host call. |
| [wings-page-design](../.claude/skills/wings-page-design/SKILL.md) | You add or move anything a page shows, and before calling a page change done. |
| [wings-performance](../.claude/skills/wings-performance/SKILL.md) | You touch per-frame, per-key, timer or polling code, or the user reports jank. |
| [wings-cli-sign-in](../.claude/skills/wings-cli-sign-in/SKILL.md) | A plugin's CLI (`gh`, `glab`, `az`) needs the user signed in: add a Sign in button. |
