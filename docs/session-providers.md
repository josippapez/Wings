# Session provider contract (`wings.session.v1`)

What a session provider plugin answers and streams so the Session chat can draw any coding agent. Wings carries the
calls and frames between the two plugins (plugins/README.md, Session providers). The Rust SDK builds and reads them with
`wings_plugin::session_provider`. Every provider runs the user's own CLI or local server, signed in with their account:
Claude Code as `claude -p` stream-json in the terminal server, OpenCode as its local server (HTTP and an SSE stream,
Basic auth with its password), Codex as `codex app-server` (JSON-RPC over stdio).

## Frames

Times (`at`, `updated`, `resets_at`, `retry_at`) are ms since 1970.

Every event is one JSON frame: `{ "session": "<id>", "seq": <n>, "turn": "<id>"?, "type": "<type>", ... }`. `seq` rises by
one per session. Unknown `type`s and unknown item `kind`s are skipped, so a newer provider works with an older chat.

| type | fields |
|---|---|
| `session.started` | `folder`, `branch?`, `model`, `mode`, `account?`, `parent?` (a subagent's or fork's source session) |
| `session.title` | `title`, `chosen` (the person named it, which wins over the agent's) |
| `session.status` | `state`: `idle` \| `working` \| `waiting_approval` \| `waiting_input` \| `retrying` \| `error`, `detail?`, `retry_at?` |
| `turn.started` | `turn?` |
| `item.updated` | `item`: the whole item, below. Sent when it appears and each time it changes. |
| `item.delta` | `id`, `field` (`text` \| `output` \| `thinking`), `offset`, `chunk` |
| `request.opened` | `request`: `id`, `kind` (`permission` \| `question` \| `plan` \| `form`), `item?` (the tool call it is about), `title` (the card's heading, like "Claude wants to run a command"), `detail?`, `options[]`, `questions[]?` (`{id, header?, text, options[{label, description?, preview? (Markdown shown while it is the one looked at), value? (what the answer carries, when not the label)}], multiple, description?, required?, input? (`text` \| `number` \| `integer` \| `boolean`: what a form's field without choices takes)}`), `feedback` (true: a typed reason can go with the answer), `reason?` (why the agent asks, in its words), `caution?` (true: the reason is a warning), `at?` (ms since 1970: when it was asked), `edit?` (`{key, label, lines}`: the input field the person can change before allowing), `url?` (the link a form asks the person to open) |
| `request.closed` | `id`, `outcome`: `answered` \| `cancelled` \| `expired`, `option?` |
| `tasks` | `items[]`: `id`, `text`, `status` (`pending` \| `running` \| `done` \| `cancelled`), `active?` (what it reads as while it runs, like "Running the tests"). The whole list each time; an empty list clears it. |
| `usage` | `context?` `{used, window}`, `tokens?` `{last, total}`, `cost?` (USD), `limits[]?` `{label, used (percent, 0 to 100), resets_at}`, `cache_until?` (ms since 1970: when the prompt cache goes cold) |
| `notice` | `level` (`info` \| `warning` \| `error`), `text`, `retry_at?`, `id?` (a later notice with the same id takes its place), `after?` (the item it is about: drawn right after it instead of at the end) |
| `suggestion` | `text?`: what the person might say next |
| `turn.done` | `status`: `completed` \| `interrupted` \| `failed`, `error?`, `duration_ms`, `usage?`, `spend?` (what the turn itself spent: `{input, output, cache_read, cache_write, cost?}`, tokens and its share of the cost in USD) |
| `items.cut` | `after?`: the conversation was cut back (a rewind, a fresh start): every item and notice after this item is gone, and all of them without it |

An option is `{ id, label, effect, warning? }`, `effect` one of `allow_once`, `allow_session`, `allow_always`, `deny`,
`deny_and_stop`, `other`. The chat draws the options in the order given and keys its buttons on `effect`.

### Items

Every item: `id`, `kind`, `status` (`pending` \| `running` \| `done` \| `failed` \| `stopped`), `parent?` (the item it
belongs to, as a subagent's calls), `at` (ms), `after?` (a new item goes right after this one instead of at the end; `""` puts it at the very start), `pictures[]?` (the ids of the pictures it holds, as given to Wings with
`host::register_image`: one sent with a message, one a tool gave back, one in the agent's reply).

| kind | fields |
|---|---|
| `user_message` | `text`, `files[]`, `delivery`, `from_elsewhere` (sent from another device or the terminal), `from?` (who sent it when it isn't the person's own words, like "From the release session" or "Scheduled task"). Each text the person sent is an item of its own. |
| `assistant_message` | `text`, `phase?` (`commentary` \| `answer`). Pictures in a reply with no words are one with an empty `text`. |
| `reasoning` | `text?`, `summary?`, `tokens?`, `duration_ms?` |
| `tool` | `name`, `action` (`read` \| `edit` \| `run` \| `search` \| `fetch` \| `web` \| `mcp` \| `other`), `title`, `input` (the provider's JSON), `output?`, `exit_code?`, `summary?`, `by_person?` (true: the person ran it, like a shell command from the message box) |
| `file_change` | `changes[]`: `path`, `change` (`add` \| `edit` \| `delete` \| `rename`), `patch`, `added`, `removed` |
| `plan` | `markdown` (a proposed plan; approving it is a `plan` request) |
| `subagent` | `name`, `session` (its own session id), `summary?`, `note?` (the agent's warning about the summary, shown above it) |
| `compaction` | `summary?`, `trigger?` (`auto` \| `manual`), `tokens_before?`, `tokens_after?` |
| `note` | `title`, `text`: something added for the person to read under a title, like what a command printed in their name or a summary of what happened while they were away |
| `divider` | `text`: a line across the conversation, like "Scheduled run · 09:00" |
| `job` | `job` (`agent` \| `command` \| `monitor` \| `task`), `title`, `outcome` (the provider's word, like `completed` or `failed`), `duration_ms?`, `report?`, `call?` (the tool call that started it), `task?` (the job's own id, which its output is read and it is stopped by): a background job ended |
| `allowed` | `what` ("this command"), `detail` (the command): the person allowed an action the agent's guard blocked |

## Calls

The chat calls these through Wings. Each answers JSON or fails with a message the chat shows.

| call | in | out |
|---|---|---|
| `describe` | | `id`, `name`, `icon`, `version`, `capabilities` (below) |
| `accounts` | | `[{id, label, email?, plan?}]` |
| `sign_in` | `account?`, `folder?` | starts it in a terminal or the browser; `{done, notice?}` when the provider can tell whether it ended signed in |
| `list_sessions` | `folder?`, `search?`, `cursor?`, `limit` | `{sessions: [{id, title, folder, updated, parent?}], cursor?}` |
| `read_transcript` | `session`, `cursor?` | `{frames: [...], cursor?}`: the same frames as the stream, final values only |
| `snapshot` | `session` | the session's items, status, tasks and open requests now, and the `seq` they stand at; `closed[]?`: the requests answered, cancelled or expired, oldest first, each `{request, outcome, option?}` as it was asked (a provider may keep only the newest few) |
| `start` | `folder`, `model?`, `effort?`, `mode?`, `account?`, `text?`, `files?` | `{session}` |
| `resume` | `session`, `folder?` (the chat's folder, for a provider that loads a session there) | `{session}` |
| `fork` | `session`, `before?` (an item id) | `{session}` |
| `send` | `session`, `text`, `files[]` (paths), `pictures[]?` (`id`, the picture's id in Wings, `media_type` and `data` in base64), `delivery` | `{item}` (the user message's item id, which holds the pictures' ids), once the message is accepted, not when the turn ends. An agent that takes no pictures refuses a send with some, saying so |
| `interrupt` | `session` | |
| `answer` | `session`, `request`, `option`, `feedback?`, `values?` (a question's or form's answers) | |
| `models` | `account?` | `[{id, label, efforts[], default_effort?, default}]` |
| `modes` | | `[{id, label, description?}]` (Claude's Ask first, Plan, Auto; OpenCode's agents; Codex's approval policies) |
| `set` | `session`, `model?`, `effort?`, `mode?` | |
| `commands` | `session?` | `[{name, description?, hint?}]` |
| `usage` | `session` | the `usage` frame's fields |
| `diff` | `session`, `turn?` | `[{path, change, patch, added, removed}]` |
| `release` | `session` | Wings calls it, not the chat: the last chat page that followed the session closed (its tab closed). A provider that runs the agent itself may stop it after a grace, unless a page follows it again meanwhile (the page that opens in place of the closed one after an update). Claude Code's waits 60 s |

`capabilities`: `fork`, `steer`, `resume`, `compact`, `revert`, `questions`, `plans`, `edit_before_allow`, `limits`,
`cost`, `transcript`, `streams_tool_output`, `turn_ids` (`strong` \| `weak` \| `none`). The chat leaves out what a provider
lacks instead of naming providers.

## How the chat runs a provider

A chat tab opened with `provider` (`<plugin>/<id>`) in its args runs its session through that provider: it calls `start`
with the folder and follows the session it answers, or, for the tab's saved session, follows it first and then calls
`resume` with it and the folder, and draws every frame of it. Frames sent before a chat follows a session reach no chat:
a provider tells a session's conversation as `resume` goes on with it (a chat that has the frames drops them as
replays), and starts a new session's frames with the chat's first call on it.
Your message goes as `send` (`delivery` `queue`, or `steer` while a turn runs), Stop as `interrupt`, a card's buttons as
`answer` with the option of the effect clicked (a plan's approval names its option by the mode picked, a question's
answers go in `values`, by question id), and the model, effort and mode menus as `set`. Without `provider` the chat runs
Claude Code through `claude-code/claude`, below.

## Which agent a new chat runs

The chat lists the agents Wings ships a plugin for (Claude Code, Antigravity, OpenCode, Cursor, Grok) and offers the choice in the message box and on the
empty screen, until the first message. It needs nothing of a provider beyond the contract above, and asks for nothing before a
session exists:

- **Which agents are there.** `providers` lists the plugins that run. One that is installed but off, or not installed, isn't in it:
  the message box's menu shows it as "Add <agent> plugin" and the empty screen lists it under "Add an agent", and `host::open_plugin(<plugin id>)` opens Settings, Plugins at it. The title bar's
  New tab menu reads `sessionProviders` of the running plugins' manifests itself.
- **Models.** A chat starts its session as it opens, before any message, so `models` (without a session) answers by then: the chat
  calls it once `start` or `resume` answers and lists what it says in the model menu, the entry with `default` true as the one
  shown. A provider answers `[]` until it knows them.
- **Signed in.** An ACP agent has no status call and a provider has no `accounts` answer yet, so an agent counts as signed in.
  Claude Code's status is read from its account. A `start` that fails with a message holding "isn't signed in" makes the chat
  offer Sign in, which is the chat's own `claude auth login` for Claude Code and the provider's `sign_in` call (`{folder}`) for the
  others. It answers `{done: true}` once the person is signed in (the chat then switches), or `{done: false, notice}` when the
  sign-in goes on elsewhere (an interactive login the provider opened in a terminal, or the command to run), and the chat shows
  the notice; picking the agent again tries it. A provider call is cut off after 60 s, so a sign-in that takes longer (agy's
  browser one) answers the notice at 50 s and keeps running.
- **Last agent.** The chat keeps the agent it sent a first message to in its own storage (`last-agent`), and a new chat starts
  with it while its plugin runs. A chat opened with a `provider` arg, a session to resume, a prompt or an account keeps what it names.

## Claude Code's own (`x.claude.*` and `ext`)

Additive to the contract above. A provider's own frame types start with `x.<provider>.`, and a chat skips the ones it
doesn't know, so another chat ignores these. `claude-code/claude` is a process host: it runs the `claude -p` programs,
streams each stdout line as it is (`x.claude.line`), and beside each line the frames it makes: the contract's own, and the
`x.claude.*` below for what only Claude Code has, so a chat can draw a Claude Code session from the frames alone. The chat
reads the lines for now (the crate `plugins/claude-code/parse`: `frames.rs`, `ext.rs`).

Calls it adds, `ext` being a provider-defined call, `{ session, name, ... }`, that fails with "No Claude Code runs
session <key>" for a key it doesn't run (`attach` answers `{ running: false }` instead):

| call | in | out |
|---|---|---|
| `start` | `folder`, `program?` (`claude` or `claude-rtk`), `flags[]` (each `--x` or `--x=y`), `input` (the opening lines, may be empty), `resume?` (a run here that goes on with that session, from its start, and that no chat follows is answered instead, with `running` true and `input` unread; one a chat follows is refused; a fork starts its own), `account` `{ session?, name?, pick, bring }` | `{ session, running? }`: the key every frame and `ext` of this program uses. The program's arguments are `-p --input-format=stream-json --output-format=stream-json --verbose --include-partial-messages --include-hook-events --permission-prompt-tool=stdio --replay-user-messages --prompt-suggestions=true`, then `flags` |
| `ext` `write` | `text` (as it is, with its trailing `\n`) | |
| `ext` `stop` | | closes the program's input |
| `ext` `note` | `note` (kept with the program), `heard?` (once a turn has ended: the lines the chat has heard since its last start or attach, which the plugin and Wings may then let go of), `claude_session?` | |
| `ext` `follow` | | a chat still follows the program, which a new main would otherwise stop after 60 s |
| `ext` `attach` | | `{ running, claude_session, note, heard, lines[], more, program, args[], cwd }`: `heard` is the absolute index of `lines[0]`, and `lines` the ones not acknowledged, about 4 MB of them: with `more`, `lines` gives the rest. `{ running: false }` when it doesn't run |
| `ext` `lines` | `from` | `{ lines[], more }`: the lines not acknowledged from the absolute index `from` on, about 4 MB of them. Wings stops a main whose turn runs too long, with every Claude it runs, so a long turn's lines never go in one answer |

Frames, with the key as `session` and a rising `seq`:

| type | fields |
|---|---|
| `x.claude.line` | `line` (one stdout line: JSON, or text when it isn't), `n` (its absolute index for the program, from 0 at spawn and on across restarts of the plugin). A `{ "wingsDropped": n }` line (Wings let go of lines for room) comes without an `n` |
| `x.claude.exit` | `exit` (`{ code, stderr }`) or `error` |
| `x.claude.adopted` | the plugin started again and took the program over: a chat that still follows it answers with `ext follow` |

After a restart of Wings or of the plugin the program goes on and its next main takes it over: `attach` gives the chat
the lines it hasn't acknowledged.

### What the neutral frames say of Claude Code

Beside the contract's frames of the messages, calls, cards, tasks and usage (the tables above), each line also makes
these, with the texts the chat shows:

| line | frame |
|---|---|
| `status` `compacting`, `compact_boundary` | `session.status` `working` with `detail` "Compacting the conversation", until `compact_boundary` ends it; the boundary is a `compaction` item (`trigger`, `tokens_before`, `tokens_after`). A transcript's summary entry (`isCompactSummary`) is one too, without them |
| a `thinking` block that `narration_block_indexes` lists, or whose signature says `narration` | an `assistant_message` item: what Claude said between its calls |
| `api_retry` | `session.status` `retrying` with `detail` ("Retrying in 3s, attempt 2 of 5") and `retry_at`; the next message of Claude's ends it |
| `hook_started`, `hook_response` | `session.status` `working` with `detail` "Running lint hook"; a failed hook (not a stop hook, which `stop_hook_summary` says) is a notice |
| `api_error`, `model_fallback`, `model_refusal_fallback`, `model_refusal_no_fallback`, `notification`, `informational`, `per_turn_effort_changed`, `stop_hook_summary`, `memory_saved`, `instruction_size_warning`, `file_attachments_missing`, `agents_killed` | `notice` `info`, left out when it repeats the one before |
| `session_writes_lost` | `notice` `error` |
| `permission_denied` | `notice` `warning` with `after` the call it is about (and `x.claude.blocked` for auto mode) |
| `away_summary` | a `note` item "While you were away" |
| `session_title_changed` | `session.title` |
| a scheduled round starting | a `divider` item "Scheduled run · 09:00" |
| `task_notification` of a task the live set had | a `job` item, `outcome` Claude Code's word, `report` when it says one or the task did not complete |
| `last-prompt` `rewound`, or a conversation rewind's answer naming its message | `items.cut` after the item before that message |
| `conversation_reset` | `items.cut` with no `after`, `tasks` empty, then `x.claude.reset` |
| a `result` | `turn.done` with `spend` (its usage when it has output tokens, `cost` the session's total less the turn before's) |
| the program ends | `turn.done` (`interrupted`, or `failed` with the exit code) when a turn was open, then `session.status` `idle`, or `error` when it failed |

### Frames of its own

| type | fields |
|---|---|
| `x.claude.session` | `per_token` (billed by the token: an API key), `effort_rewrites_cache?`. After each `session.started` |
| `x.claude.turn` | `retryable` (a second try can get past the error), `credential_ends?` (ms: when the login ends), `answered[]` (the uuids of the messages it read), `cost_total?`. After each `turn.done` |
| `x.claude.stream` | `kind`: `block` (`block` `text` \| `thinking` \| `tool` \| `other`, `tool?`: a block of the message starts), `stop` (it ended), `tool_input` (`chunk`: more of the call's input being written), `thinking_tokens` (`tokens`) |
| `x.claude.lifecycle` | `uuid`, `state` (`queued` \| `started` \| `completed` \| `cancelled`), `scheduled` (a round of a loop or a scheduled task, with no message of yours) |
| `x.claude.echo` | `uuid`, `text?`: Claude Code read a message of yours again (`text` is what a `!` command printed) |
| `x.claude.reply` | `id`, `response`: Claude Code's `control_response` to a request of the chat's, as it gave it (`initialize`: models and commands; usage, context, rewind, rename, settings, plugin, hook, memory and permission answers). Read by what made the request |
| `x.claude.dialog` | `state` `asked` with `request`, `dialog_kind` (`refusal_fallback_prompt`, `fable_overage_consent_prompt`, `auto_mode_server_fallback`) and `payload` as Claude Code sent them, or `cancelled` with `request` (Claude Code no longer needs the answer) |
| `x.claude.blocked` | `call?`, `tool`, `agent?`, `said`: auto mode's classifier refused the call |
| `x.claude.task` | `kind`: `live` (`tasks[]`: `id`, `kind`, `description`, `ambient`, `parent?`: the whole set), `started` (`task`, `call?`, `parent?`), `progress` (`task?`, `call?`, `tokens`, `tool_uses`, `duration_ms`, `agent?`, `last_tool?`, `summary?`, `workflow?`), `ended` (`task`, `status`), `notice` (`task`, `status`, `call?`, `summary`, `report`) |
| `x.claude.subagent` | `call`, `frame`: a neutral frame of the subagent's own session, the one that started it by `call`. Its `seq` counts in that session |
| `x.claude.held` | the `peer_message_hold` line's fields: a message another session sent that Claude Code holds until you answer |
| `x.claude.ui` | `event` (`ui_status`, `ui_toast`, `ui_notify`, `ui_panes`, `ui_prompt_read`, ...), `data`: what a Claude Code plugin shows or asks, as the line says it |
| `x.claude.reset` | `conversation`: the new session's id after `/clear`, `/new`, `/reset` |

Not framed yet (the chat reads them from the lines): `/goal`'s state, which Claude Code says as text of a local command's reply;
`post_turn_summary`; the `workflow_progress` of a task beyond `x.claude.task`; and the permission mode a `/plan` goes on in.

Its main writes to the program without a click (a built-in integration plugin's), so Wings lets only one of its own
chats call `claude-code/claude` or follow its sessions; a chat from outside reaches providers from outside only.

## ACP agents (`antigravity/agy`, `opencode/opencode`, `cursor/cursor`, `grok/grok`)

The four are built-in integration plugins like Claude Code's, one thin crate each over the shared `packages/acp` crate: a
`Profile` (names, program and args, how it signs in, what the client advertises) and `acp::start`. What follows holds for all
of them; the differences come after the tables.

The main runs `agy acp`, Google's Antigravity CLI as an Agent Client
Protocol server (JSON-RPC 2.0 over stdio, https://agentclientprotocol.com), one program per session, in Wings' terminal
server (`spawn_for_session`), and turns what it says into the frames above. It offers the client no capabilities (no `fs`,
no `terminal`), so agy reads, writes and runs with its own tools.

| contract | ACP |
|---|---|
| `start` | `initialize` (`protocolVersion` 1, `clientCapabilities` `{}`, `clientInfo`), `session/new` (`cwd`, `mcpServers` `[]`): the session is its `sessionId` |
| `resume` | the program that runs it tells the chat the session so far; else a new program `session/load` (`sessionId`, `cwd`, `mcpServers`), which replays the conversation as `session/update` |
| `send` | `session/prompt` (`sessionId`, `prompt`: a `text` block and a `resource_link` per file); one waits while a turn runs |
| `interrupt` | the open permission requests answered `{"outcome": "cancelled"}`, then the `session/cancel` notification |
| `answer` | the `session/request_permission` answered `{"outcome": "selected", "optionId"}` |
| `set` | `mode`: `session/set_mode` (`modeId`); `model`, `effort`: `session/set_config_option` (`configId` `model` or `thought_level`, `value`) |
| `models`, `modes`, `commands` | the config options, `modes.availableModes`, `available_commands_update` agy last sent |

| `session/update` | frame |
|---|---|
| `user_message_chunk`, `agent_message_chunk`, `agent_thought_chunk` | a `user_message` item; an `assistant_message` or `reasoning` item, `item.updated` then `item.delta`s, whole once a chunk of another kind, a tool call or the turn's end comes (agy sends no `messageId`) |
| `tool_call`, `tool_call_update` | a `tool` item, the updates merged in: `kind` to `action` (`execute` run, `edit`/`delete`/`move` edit, `read`, `search`, `fetch`), `rawInput` as `input`, text content, diffs and text `rawOutput` as `output` |
| `session/request_permission` | `request.opened` (`permission`, the tool call as `item`), option kinds `allow_once`, `allow_always`, `reject_once`/`reject_always` (deny) |
| `plan` | `tasks` |
| `usage_update` | `usage` (`context` from `used`/`size`, `cost` when in USD) |
| `session_info_update` | `session.title` |
| `current_mode_update`, `config_option_update` | `session.started` again with the mode and model |
| the `session/prompt` answer | `turn.done`: `end_turn` completed, `cancelled` interrupted, `refusal` failed; `usage` as `spend` |

Where the agents differ, the profile says it and the mapper handles the method by name:

| | Antigravity | OpenCode | Cursor | Grok |
|---|---|---|---|---|
| program | `agy acp` | `opencode acp` | `cursor-agent acp` | `grok agent stdio --no-auto-update` |
| authenticates | not at all | not at all | `authenticate` `cursor_login` | the `cached_token` method `initialize` lists, else its `defaultAuthMethodId`, with `_meta.headless` |
| `sign_in` | `agy acp --login`, waited for | `opencode auth login` in a terminal | `cursor-agent login` in a terminal | `grok login` in a terminal |
| client advertises | nothing | `elicitation.form` | `_meta.parameterizedModelPicker` | nothing |
| extra requests | none | `elicitation/create`, a form request | `cursor/ask_question` a question, `cursor/create_plan` a plan, `cursor/update_todos` `tasks`, `cursor/task` a subagent item | none |

All four take effort from the config option of category `thought_level` and modes from `modes.availableModes`, else the option of
category `mode` (set with `session/set_config_option`); `list_sessions` is `session/list` and `fork` `session/fork` when
`initialize` says the agent has them; usage comes from the prompt answer's `usage` or `_meta.usage` and the `usage_update`
cost. OpenCode's `_meta` is read too: `opencode/child-session` (a subagent's session, under its parent), `opencode/retry` and
`opencode/compaction` (a notice item). Only OpenCode's is recorded from a real run (`plugins/opencode/rust/fixtures/`); Cursor's and
Grok's follow their documentation and are tested on hand-made lines.

After a restart of Wings or of the plugin the next main takes the program over: Wings replays all it printed (the main
never acknowledges lines), and the note it keeps (the session, folder, model, mode, the last `seq` sent and what the
person did: messages sent, cards answered, Stop) lets the new main come to the same frames, sending only those past that
`seq`. Wings calls `release` when the last chat page closes; the program stops 60 s later unless one follows it again. A
program that starts, or that a new main takes over, counts as released until a chat attaches or says it follows it.

## Where a provider adds its own

Header chips (Claude Code's Remote Control), composer chips (fast mode), side panel sections (Claude limits, OpenCode
cost), a card for a tool the chat doesn't know, and its settings page. These are page nodes the provider sends, as
plugins already do, in a later version of the contract.

## How each provider fills it

| | Claude Code | OpenCode | Codex |
|---|---|---|---|
| run | `claude -p --output-format stream-json` in the terminal server | local server, `GET /api/event` SSE, Basic auth | `codex app-server`, JSON-RPC over stdio |
| items | assistant and user messages, tool_use and tool_result, stream_event deltas | message parts: text, reasoning, tool states; `session.text.delta` | `item/started`, `item/completed`, `item/*/delta` |
| requests | can_use_tool with rule suggestions; AskUserQuestion; ExitPlanMode | `permission.asked` (once, always, reject); `form.created` | `item/*/requestApproval` (accept, accept for session, decline, cancel); `requestUserInput`; MCP elicitation |
| tasks | TodoWrite | the todo tool | `turn/plan/updated` |
| turn ids | none | none (steps, idle markers) | `turnId` |
| sessions | transcripts under `~/.claude/projects` | `GET /api/session`, fork | `thread/list`, `thread/resume`, `thread/fork` |
| usage | context, rate limit windows | cost and tokens per step | tokens, context window, rate limits |

## Not settled

- Whether the chat or the provider keeps "allow for this session" when the agent can't (OpenCode has no session grant;
  T3 writes session rules and answers once).
- Pending requests across a Wings restart: none of the three keeps them, so the chat shows them as expired.
- Provider-drawn chips and sections: left for a later version.
