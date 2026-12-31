# Wings

A terminal workspace for coding agents such as Claude Code and opencode. Your projects sit in a sidebar next to the agents running in them, and every project has tabs and split panes of real terminals.

![Wings with three projects in the sidebar, a Claude Code pane with its todo card, a dev server and a git log](docs/images/hero.png)

Wings is a native macOS app written in Rust. [GPUI](https://gpui.rs), Zed's UI framework, draws its window, and its terminals run on libghostty-vt, Ghostty's terminal library. Plugins run in a QuickJS sandbox, with no browser. It is MIT licensed. It is inspired by [Herdr](https://herdr.dev), a terminal (TUI) multiplexer for coding agents.

## Features

### Know what every agent is doing

The sidebar lists your projects and the agents in each one, and shows whether an agent is working, waiting or needs you. Sort projects by hand, by when you added them, by when you last worked on them or by name, and pin the ones you want on top; projects you haven't touched for 3 days, with no agent running, fold into an Older group. Press ⌘J to jump to the agent that needs you. A global shortcut, ⌃⌥J by default, brings Wings forward and goes there from any app. You can change it in Settings, Keyboard.

Each agent has a one-line summary of what it's working on, written on your Mac by Apple's on-device model or a local Ollama model. A notification list keeps track of the times an agent needed you or finished.

### Tabs and split panes

Each project has tabs, and each tab can split into panes. Rename, reorder and move them by dragging or from the right-click menus. Tabs, splits and the font size come back on the next launch, and panes that were running Claude Code resume their session. A terminal an agent opens shows below it, beside it or floating over it, as you pick in Settings, Agents.

### Agents use Wings too

Wings adds its MCP server to Claude Code and OpenCode when it starts. An agent can then list the other panes and read what they show, open a tab and run a command in it, message the agent in another pane, search past sessions, and send you a notification. Plugin tools come along, and `wings <plugin> <tool>` runs them from the command line.

### Your other computers

Settings, Environments adds a computer you own, like a Windows PC next to your Mac. With Wings on both, each shows the same number: you press Allow on the one that is asked, then add it on the other. Wings then sets up Windows' own SSH server there and signs in with a key of its own. For a computer without Wings you paste one command on it. From then on Claude can run commands and copy files there from any chat, with the same questions as for commands here, and you can too: `wings run gaming-pc '<command>'`, `wings copy <file> gaming-pc:<path>`. Letting a Mac with Wings be used this way isn't in yet: add it with the pasted command.

### Command palette

⌘K opens a palette for commands, projects, tabs, agents and sessions. It lists every shortcut. The Tab, Pane and View menus show them too.

![The command palette listing agents that need you, agents and commands with their shortcuts](docs/images/palette.png)

### Issues

The Issues plugin keeps a local tracker for each project, with types, specs, priorities, links to commits and PRs, and an activity log. See the issues on a board, as rows by epic, or as a list. Claude Code reads and writes them through tools, and a session start line tells it to track its work there. A setting keeps issue keys out of its commits and PRs.

![The Issues board for a project with columns for to do, in progress, in review and done](docs/images/issues.png)

### Review and history

- Diff review: comment on lines of a diff and send the comments to the agent in that repo.
- Past sessions: browse history and resume a session.
- Worktrees: start an agent in a new git worktree from a project's right-click menu, and list or clean up worktrees with the Worktrees plugin.
- Project page: each project has a page of facts, sections and blocks that plugins add to. Agents can read and write it too.

### Plugins

A plugin adds badges, sidebars, tabs, blocks and actions to Wings, and can answer Claude Code hooks. Plugins run in a sandbox and can only do what you approved. This repo has plugins for:

- Changes: changed files per pane, the repo's history and a commit graph.
- Claude accounts: which Claude Code account each project uses, starting Claude as another account, and adding one.
- Dev servers: a badge with the port while a program in a pane listens on one.
- Disk usage: a map of what takes the space on a disk, to find big folders and move them to the Trash.
- HUD: Claude Code usage.
- Issues: the tracker above.
- PR tracker: the pull request for each pane's branch with its checks, each project's open pull requests in the sidebar, and a tab to read and reply to its review comments.
- Schedules: starts an agent with a prompt on a schedule, and offers to start one in a new worktree for each ticket assigned to you.
- Worktrees.

## Install

Download the latest build from the [releases page](https://github.com/josippapez/Wings/releases) (macOS). Wings checks for new releases on start and every six hours, and offers "Install and restart" in the app.

The app is signed with a self-signed certificate and is not notarized, so the first time you open it macOS shows a Gatekeeper warning. Right-click Wings in Applications and choose Open. See [docs/releasing.md](docs/releasing.md).

## Build from source

You need Rust (`rustup`) and Zig 0.17 or newer, which builds the terminal library. Building the repo's plugins (`sh plugins/build-rust.sh`) also needs `rustup target add wasm32-unknown-unknown`, and packaging a release needs Node and pnpm for its signing tool.

```sh
cd apps/native
cargo run --bin wings-native              # run the app
cargo test --features test-support        # tests
WINGS_SWITCH=1 sh scripts/build-mac-app.sh  # build Wings.app
```

More about the app is in [apps/native/README.md](apps/native/README.md). Signing and releasing are in [docs/signing.md](docs/signing.md), [docs/releasing.md](docs/releasing.md) and [docs/switch-to-native.md](docs/switch-to-native.md). The earlier Tauri app is gone from the repo; copies of it still installed update to the native app.

## Plugins

A plugin is a folder with a `wings-plugin.json` and a Rust crate that builds to WebAssembly, run in a sandbox and limited to the permissions it declares. See [plugins/README.md](plugins/README.md) for installing plugins and for the ones in this repo.

### Build a plugin

You need Rust. Install the SDK's author commands and the WebAssembly target once:

```sh
cargo install cargo-wings-plugin
rustup target add wasm32-unknown-unknown
```

```sh
cargo wings-plugin new my-plugin   # a starter plugin in ./my-plugin: manifest, a Rust crate with a main and a sidebar page, a release workflow
cd my-plugin
cargo wings-plugin dev             # rebuilds on each save and has the running Wings restart the plugin
cargo wings-plugin pack            # writes my-plugin.wings-plugin, the file Wings installs
```

To share it, push the repo to GitHub and tag a release (`git tag v0.1.0 && git push origin v0.1.0`): the starter's workflow attaches the `.wings-plugin` file. Anyone installs it by pasting the repo link into Plugins, Add plugin in Wings. The SDK is the [`wings-plugin`](https://crates.io/crates/wings-plugin) crate: its API is on [docs.rs](https://docs.rs/wings-plugin), and the manifest, permissions and every host call are in [plugins/README.md](plugins/README.md). The sources are in `packages/plugin-rs` and `packages/cargo-wings-plugin`.

## License

MIT. See [LICENSE](LICENSE).
