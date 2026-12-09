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
| `sign_in` | `account?` | starts it in a terminal or the browser |
| `list_sessions` | `folder?`, `search?`, `cursor?`, `limit` | `{sessions: [{id, title, folder, updated, parent?}], cursor?}` |
| `read_transcript` | `session`, `cursor?` | `{frames: [...], cursor?}`: the same frames as the stream, final values only |
| `snapshot` | `session` | the session's items, status, tasks and open requests now, and the `seq` they stand at; `closed[]?`: the requests answered, cancelled or expired, oldest first, each `{request, outcome, option?}` as it was asked (a provider may keep only the newest few) |
| `start` | `folder`, `model?`, `effort?`, `mode?`, `account?`, `text?`, `files?` | `{session}` |
| `resume` | `session` | `{session}` |
| `fork` | `session`, `before?` (an item id) | `{session}` |
| `send` | `session`, `text`, `files[]` (paths), `delivery` | `{item}` (the user message's item id), once the message is accepted, not when the turn ends |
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
with the folder (or `resume` with the tab's saved session), follows the session it answers, and draws every frame of it.
Your message goes as `send` (`delivery` `queue`, or `steer` while a turn runs), Stop as `interrupt`, a card's buttons as
`answer` with the option of the effect clicked (a plan's approval names its option by the mode picked, a question's
answers go in `values`, by question id), and the model, effort and mode menus as `set`. Without `provider` the chat runs
Claude Code through `claude-code/claude`, below.

## Claude Code's own (`x.claude.*` and `ext`)

Additive to the contract above. A provider's own frame types start with `x.<provider>.`, and a chat skips the ones it
doesn't know, so another chat ignores these. `claude-code/claude` is a process host: it runs the `claude -p` programs
and streams each stdout line as it is, and the chat reads the lines itself.

Calls it adds, `ext` being a provider-defined call, `{ session, name, ... }`, that fails with "No Claude Code runs
session <key>" for a key it doesn't run (`attach` answers `{ running: false }` instead):

| call | in | out |
|---|---|---|
| `start` | `folder`, `program?` (`claude` or `claude-rtk`), `flags[]` (each `--x` or `--x=y`), `input` (the opening lines, may be empty), `resume?` (refused when a run here already goes on with that session), `account` `{ session?, name?, pick, bring }` | `{ session }`: the key every frame and `ext` of this program uses. The program's arguments are `-p --input-format=stream-json --output-format=stream-json --verbose --include-partial-messages --include-hook-events --permission-prompt-tool=stdio --replay-user-messages --prompt-suggestions=true`, then `flags` |
| `ext` `write` | `text` (as it is, with its trailing `\n`) | |
| `ext` `stop` | | closes the program's input |
| `ext` `note` | `note` (kept with the program), `heard?` (once a turn has ended: the lines the chat has heard since its last start or attach, which the plugin and Wings may then let go of), `claude_session?` | |
| `ext` `attach` | | `{ running, claude_session, note, heard, lines[], program, args[], cwd }`: `heard` is the absolute index of `lines[0]`, and `lines` the ones not acknowledged. `{ running: false }` when it doesn't run |

Frames, with the key as `session` and a rising `seq`:

| type | fields |
|---|---|
| `x.claude.line` | `line` (one stdout line: JSON, or text when it isn't), `n` (its absolute index for the program, from 0 at spawn and on across restarts of the plugin). A `{ "wingsDropped": n }` line (Wings let go of lines for room) comes without an `n` |
| `x.claude.exit` | `exit` (`{ code, stderr }`) or `error` |

After a restart of Wings or of the plugin the program goes on and its next main takes it over: `attach` gives the chat
the lines it hasn't acknowledged.

Its main writes to the program without a click (a built-in integration plugin's), so Wings lets only one of its own
chats call `claude-code/claude` or follow its sessions; a chat from outside reaches providers from outside only.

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
