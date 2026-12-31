# Changelog

What changed in each Wings release, newest first.

## 0.2.259 · 2026-12-31

- **Allow on a Windows PC works again**: with a newer SSH server it ended with "Something other than this PC's SSH server answers in its place", as Wings couldn't read that server's key.
- **A computer no longer finds itself** under "Add a computer" after Wings starts again.
- **Letting in a second computer works with Windows' permission prompt turned off**, also when the PC's SSH server isn't running.

## 0.2.258 · 2026-12-31

- **Connecting a Windows PC checks more before it trusts the PC's SSH server**: another account on the same PC could have put a key of its own among the ones Wings lets in. Wings now stops when anybody but the PC's administrators could have changed the server's files, and says which folder to delete. It also leaves the settings of a server that isn't running alone, and asks you to start it if it's yours.
- **A PC that takes passwords isn't opened to your network**, also when it takes them only from some people or hasn't been restarted since you turned them off.
- **No other computer can pose as one you added**: on Windows, another account could have added a key that Wings then took for that computer's.
- **The chat never leaves out what a command does here**: a line that runs a command on another computer and something on this one shows whole, and the folder a command ran in there shows before it.
- **"Always allow" isn't offered for commands on another computer**, as it allowed every command there. Each one asks.
- **Chat 0.129.2** and **Claude Code 0.2.16** bring the last two.

## 0.2.257 · 2026-12-31

- **Add your other computers, and Claude can run commands on them**: Settings, Environments finds a Windows PC on your network that runs Wings. Turn on "Show this PC to my other computers" there, press Connect here, press Allow on the PC when both show the same number, and confirm it here. Wings sets up Windows' own SSH server on the PC and signs in with a key of its own. From then on Claude can run commands and copy files there from any chat, with the same questions as for commands here, and the chat says which computer each command ran on. You can too: `wings run gaming-pc '<command>'`, `wings copy <file> gaming-pc:<path>` and `wings computers`, also with Wings closed.
- **Or paste one command**: "Add without Wings" gives you a script for a Windows PC, a Mac or a Linux computer that doesn't run Wings or isn't on your network. A Mac with Wings is added this way for now too.
- **Your PC's own SSH server stays yours**: if it runs already and lets people sign in with a password, Wings doesn't open it to your network and says what to change first. When the last computer you let in is removed on the PC, the opening in its firewall goes too.
- **An update no longer stops Claude in your chats**: updating the chat during a long turn could stop the Claude Code plugin, and with it Claude in every open chat. A long turn is now handed over in pieces, and if the plugin does stop, the running Claudes go on.
- **No reply goes missing**: a chat that had to start Claude again could miss the last thing it wrote before. It now shows.
- **Chat 0.129.1** and **Claude Code 0.2.15** bring the last two. Update both while no Claude is working, as that one update still goes the old way.

## 0.2.256 · 2026-12-29

- **The usage dialog shows when Anthropic gives you extra usage**: while a promotion like 2x runs, the session and weekly limits have a badge, with when it ends above them. Their bars are split into your usual limit and the extra one, and say which of the two you're on. It goes away when the promotion ends. Fable's weekly limit has no badge.
- **Chat 0.124.0** brings the above and needs this Wings for it.
- **Plugins since 0.2.255**: Chat 0.123.0 shows a running command's output in a subagent's tab and sidebar too.
- **For plugins**: `wings-plugin` 0.4.11 has an account's running promotion in `host::accounts`, and a gauge takes a badge and a bar in parts.

## 0.2.255 · 2026-12-28

- **Watch a command while it runs**: open a running command in a chat and its newest 20 lines come in as it prints, with how long it has run on its line. When it ends, the output stays where it is. Nothing shows for about the first 3 seconds, as Claude Code doesn't share a command's output before that.
- **Open on a web page Claude shared opens it in the Browser beside the chat**, not in your default browser. Hold ⌥ for the other one. It still goes to your default browser when links open there in the Browser's settings, or when the file is outside the project and the temporary folders. The page can't read your other files, as in your default browser, so one that saves to local storage or loads its scripts as modules may not fully work: open that one with ⌥.
- **Chat 0.122.0** brings the first of these.

## 0.2.254 · 2026-12-28

- **A chat shows long texts whole**: a subagent's report, Claude's replies and thinking, a command and what it printed, and a background agent's summary were cut at 4,000 characters, some of them only once you reopened the chat. They now keep up to 200,000. An edit keeps 2,000 lines of its diff instead of 40.
- **Long output still starts folded**: a block of more than 20 lines, and now one very long line too, shows its start or its end with a button for the rest.
- **Chat 0.121.0** and **Claude Code 0.2.10** bring the above.

## 0.2.253 · 2026-12-27

- **One Browser for everything, beside the chat**: signing in with `/login`, artifacts, links in a chat and the pages Claude opens are all tabs of the one Browser docked beside the chat, with the extensions you added, like your password manager. Expand gives it a tab of its own. Close puts it away and keeps its tabs, and the Browser button at the top of the chat brings it back. With the Browser off, pages open in your system browser.
- **A profile for each Claude account**: Main is your own browsing, and each Claude account keeps its own sign-ins, shared by the claude.ai pages its chats open and Claude's tabs. The menu by the address opens a page in another profile. The claude.ai sign-ins you had in the chat move there.
- **Browser settings**: pick whether links open in Wings or in your system browser, and clear one profile alone or all of them, a removed account's too. On a claude.ai page in WebKit, where its sign-in doesn't work, a button switches to Chromium.
- **For plugins**: the `browserExtensions` permission is gone. A plugin of Wings' own opens pages in the Browser instead.
- **Chat 0.120.0** and **Browser 0.16.0** bring the above and need this Wings. Both ask for your approval again: Chat opens pages in the Browser, and Browser reads your Claude accounts' names and emails.

## 0.2.252 · 2026-12-27

- **Your message to a subagent goes straight to it**: with Chat 0.119.0 and Claude Code 0.2.9, what you type in a subagent's sidebar or tab, or send with its Message button, reaches it at once, also while Claude works, and wakes it if it has finished. Claude no longer spends a turn passing it on, and is only told that you wrote to it. If the subagent can't be reached, your text goes back in the box with the reason. With an older Claude Code that can't do this, Claude passes it on as before.

## 0.2.251 · 2026-12-25

- **Settings, Tools installs the tools you're missing**: each command-line tool that isn't on your computer, like Claude Code or the GitHub CLI, has an Install button, and Install all does them in one go. They install in a new tab, where you see what they do and can answer a password prompt, and Wings tells you once they're there. On a Mac, the GitHub, GitLab and Azure tools and Git need Homebrew.
- **On Windows (beta)**: Wings finds a tool you install while it's open, without a restart, starts OpenCode under Windows' default script policy, and no longer opens a terminal window called wings-embed.
- **Plugins since 0.2.250**: Chat 0.118.1 takes a flagged message out of the conversation when you pick "Edit prompt", so your reworded message isn't flagged because of it.

## 0.2.250 · 2026-12-24

- **An agent can set a wake-up call for itself**: with Schedules 0.12.0 an agent picks a time and a message, and Wings sends it into the same session then, in a terminal or a chat. It opens no tab and starts no agent, so you aren't asked, and the Schedules page lists each one to change, pause or delete. The session has to be open: a call that can't get in is tried again for an hour, then a notification says so. It needs "Let agents message each other" in Settings, Agents: without it the message waits in the session's message box.
- **Agents can add schedules without asking you**: two switches at the bottom of the Schedules page, for the project you're in and for every project, both off until you turn them on. While one is on, agents add and change that project's schedules without the "Allow this?" dialog, the ones you made too. Changing another session's wake-up call still asks.
- **Plugins since 0.2.249**: Chat 0.118.0 shows what a slash command printed when you reopen a chat, and shows a message from a plugin as the plugin's. Chat and Schedules ask for your approval again: Chat reads the session's own entries, and Schedules sends messages to agents. Their tabs come back once you approve. Chat 0.117.3 and 0.117.4 show what Claude says between its calls as messages, not thoughts, and all the text of a tool's output that Claude read.

## 0.2.249 · 2026-12-24

- **Another agent's message reaches a busy chat**: a chat that had fallen behind its agent lost the messages other agents sent it ("The tab's page didn't get the message"). It now gets them next, ahead of the output that waits.
- **Plugins since 0.2.248**: Chat 0.117.2 stays quick in a long chat with many messages to helpers and other agents, which kept a core busy and fell minutes behind. Send now sends a message once, and shows "Sending now" until Claude takes it. Chat 0.117.1 scrolls the approval prompts of several helpers above the message box, and closes one once its helper has run the command or ended.

## 0.2.248 · 2026-12-23

- **The chat's prompt rail opens into a list you can scroll and search**: in a long chat the wheel over the rail moved the conversation, so the prompts outside the rail couldn't be reached. The rail now shows up to 21 lines around the prompt you're reading, and pointing at them opens a list of the chat's prompts by day. The search looks through your prompts and the start of the replies, and a click on a prompt goes to it.
- **The folder button in the chat's branch card works**: it did nothing, as Wings showed only files in Finder. It now shows the project's folder.
- **Plugins since 0.2.247**: Chat 0.117.0 has the days in the prompt list, and makes a path in a reply a link also when a command made the file during the chat.

## 0.2.247 · 2026-12-22

- **A plugin's popover is over the sidebar's times**: while the chat had a card or dialog open over its terminals, the times of the Agents list showed through a popover like Cyclops'.
- **A page can close its own tab in any project**: `closeTab` did nothing for a tab of a project that wasn't on screen.
- **Browser extensions stop once the last web page closes**: a password manager like Bitwarden kept running, about 100 MB, until Wings quit. It now stops 10 seconds after the last page closes and starts again with the next one, and keeps what it stored. A vault set to lock after a time may lock up to 5 minutes late while no page is open.
- **Plugins since 0.2.246**: Browser 0.15.0 has Close all in its settings, which closes every open Browser tab, yours and agents', in every open project and window. Chat 0.116.12 folds a finished turn's long list of progress notes to its last three, always shows an edit to allow as a diff, and has a tidier menu and new chat. Chat 0.116.13 closes the sidebar when you pop a subagent out into a tab, whose header is now one line. Chat 0.116.14 keeps a background subagent in the Helpers list after a plugin update, a restart or a reload. HUD 0.11.2 counts the context share of 1M tokens on the models that have them.

## 0.2.246 · 2026-12-21

- **A plugin update that needs a newer Wings says so**: it was left out, so Settings, Plugins said everything was up to date. Its row and page now say which Wings it needs, with an Update Wings button, it counts under Updates, and Check for updates says it too.
- **Plugins since 0.2.245**: Chat 0.116.11 takes a message while the agent is still starting: the message box was locked until then, and a message you send now goes by itself once the agent runs. Steps that failed or were interrupted are marked with a cross, not a red tick.

## 0.2.245 · 2026-12-21

- **The chat's model menu is up to date when you open it**: opening it asks Claude Code for its models again, and looks for a Claude Code installed since the chat started. A quiet chat then starts again on the new one, on the same conversation, and the menu stays open meanwhile. A page's `Select` can now hear its menu open (`onOpen`).
- **A link in a clickable row opens only the link**: it clicked the row too. Dragging over a row's words to select them no longer clicks the row either.
- **Plugins since 0.2.244**: Chat 0.116.9 moves a quiet chat to a newly installed Claude Code by itself, within a minute while Wings is in front, so new models show without a restart by hand. Chat 0.116.10 reads the models again as the model menu opens, and sets a finished turn's progress notes apart, each a row that opens the turn's steps on a click.

## 0.2.244 · 2026-12-21

- **Blocked MCP servers show in the chat's MCP dialog, and you can unblock them**: Claude Code hides a server that `deniedMcpServers` in your settings blocks, `/mcp` included, so a server set up in every account could be missing with no sign of why. The dialog now lists the servers your account's settings block under "Blocked in your settings", each with an Unblock button, and shows entries that block by command or address, and your organization's, without changing them. A server's "…" menu has Block. A change goes into the `settings.json` of the account the chat runs under, which Wings syncs to the accounts that share its setup, and takes effect when Claude Code starts again: a running chat keeps its servers, and the dialog says so and offers Restart Claude Code. A `settings.json` that isn't valid JSON is refused, not overwritten.
- **Show a file in Finder from a chat**: a right-click on a file a reply names offers Show in Finder and Copy path. It showed no menu, as the link didn't carry the file's path.
- **Plugins since 0.2.243**: Chat 0.116.8 has the blocked servers in its MCP dialog, and Show in Finder on a file link. The plugin SDK 0.4.7 adds `host::claude_mcp_blocks` and `host::set_claude_mcp_blocked`.

## 0.2.243 · 2026-12-21

- **Removing a worktree's project keeps the chat that moved into it**: a chat whose tab followed its session into a worktree's project goes back to the project it came from when you remove that project from the sidebar, instead of closing with it. That holds after a restart too.
- **Plugins since 0.2.242**: PR tracker 0.41.0 shows the pictures in an Azure DevOps pull request's description and comments, downloaded with your `az` sign-in, where it showed only their alt text. Updating it asks you to approve it again, for the `az` token and the downloads from dev.azure.com. Chat 0.116.7 starts a chat again in the folder its session started in when the worktree it moved to was deleted, as Claude Code does, and moves its tab back there.

## 0.2.242 · 2026-12-21

- **A chat goes with its session into a worktree**: when Claude Code moves a chat's session into a worktree, the chat's tab moves into that worktree's project, and back when it leaves. Its title's menu then lists the worktree's terminals and tabs, and the sidebar lists the chat under the worktree.
- **Plugins since 0.2.241**: Chat 0.116.4 follows its session into the worktree Claude Code moves it to, so the card shows the worktree's branch and changes. Chat 0.116.5 compares a worktree with no pull request against the branch it was made from, not main, and a short plugin status line no longer pushes the header's buttons under each other. Chat 0.116.6 moves its tab with it, and a chat already in a worktree moves there when it starts again.

## 0.2.241 · 2026-12-21

- **Tables keep long words in their column**: a long name in code or in bold, as in a table in a subagent's reply, no longer runs over the next column or gets cut off at the table's edge. A table too wide for the chat scrolls sideways.
- **Plugins since 0.2.240**: Chat 0.116.2 keeps a finished turn's progress notes in view, small and muted on a thread under "Worked for", so the answer is the only full-size text. Opening the account ring in the header no longer closes the card of where the chat works.

## 0.2.240 · 2026-12-20

- **Closing the palette with nothing open leaves nothing open**: picking a command like Check for Updates, or closing the palette, a dialog or a floating terminal while the Chat view shows "Nothing open", no longer opens Issues.
- **Plugins since 0.2.239**: Chat 0.116.1 lists no helpers in the place card, as the Helpers strip over the message box and each helper's call already open them.

## 0.2.239 · 2026-12-20

- **An HTML file opens in the browser**: a file the chat links to that is HTML has Open in Wings Browser in its header, and its arrow opens it in your default browser.
- **The file viewer slides in**: a file opened from a chat widens in beside the tab, as a diff opened from the sidebar does.
- **The prompt rail sits in the middle**: its marks are centred top to bottom and grow both ways, and a rail with more than fit still scrolls.
- **Plugins since 0.2.238**: Chat 0.116.0 folds a finished turn's progress notes with its steps under "Worked for", so the line sits over the answer and counts the notes, while a reply on the way that answers something stays out. The side panel is gone: what it showed, background tasks included, is in the card under the header's "wings · main" button, which shows a dot while a task runs, and a pull request shows there once, with its other actions in a menu.

## 0.2.238 · 2026-12-19

- **A link no plugin opens goes to the browser**: a link in a chat to a GitHub issue, or any page no plugin handles, opens in your browser. Before, it showed "Couldn't open the link" and opened nothing.

## 0.2.237 · 2026-12-18

- **An extension's popup closes itself on WebKit**: Bitwarden's popup now closes once you pop its vault out into a window of its own, as any extension popup that closes itself does. Before, it stayed open.
- **Plugins since 0.2.236**: Chat 0.115.0 keeps every reply Claude wrote in a finished turn and folds only the commands, edits and thoughts under "Worked for", so an answer Claude gave partway through a turn, like the answer to the first of two questions, no longer hides until you open the work.

## 0.2.236 · 2026-12-18

- **Menus and dialogs over a WebKit page**: a Browser page on WebKit stays in view while a menu, a tooltip or a dialog lies over it, instead of disappearing until it closes, and a dialog dims it like the rest of the window.
- **VoiceOver reaches WebKit pages**: VoiceOver and other accessibility tools can now move through a WebKit page, and the field you click in it is the one they announce.
- **Extensions open their own windows on WebKit**, as they already did under Chromium: Bitwarden's passkey window when a site asks for a passkey, its popped-out vault, and an extension's options page. A website an extension tries to open still doesn't open.

## 0.2.235 · 2026-12-18

- **A file a chat names opens in Wings**: a click on a file link in a chat shows the file beside the chat, where View changes shows, scrolled to the line it names and with that line marked. A Markdown file shows as a page, with a switch to its source. Open in your editor is a button at its top, with your other editors in the menu beside it, and a ⌘-click on the link still opens it in your editor straight away. Plugins open a file this way with `wings.showFile`.

## 0.2.234 · 2026-12-18

- **An update on offer doesn't stop Wings checking for a newer one**: once Wings found an update, it never checked again, not even when you asked, so it kept offering that version after a newer one came out. Checking for updates now looks again and offers the newest, and the check every few hours does too, quietly. A check that fails keeps the update it found before.
- **Plugins since 0.2.233**: PR tracker 0.39.0 opens an Azure DevOps pull request in about a second, less than half the time it took, and shows a pull request you opened before at once while it reads it again.
  PR tracker 0.40.0 redesigns the pull request page: the title, author, branches and a copyable checkout command at the top, then Summary, Timeline and Code tabs with the checks at the end of the tab bar. Summary folds its description, checks and comments, newest comment first. The page shows its layout while it loads, and a refresh that fails keeps the comments it shows instead of emptying them.

## 0.2.233 · 2026-12-18

- **OpenCode turns are recorded too**: when an OpenCode session in a Wings pane finishes a turn, Wings links the commits it made to the issue it worked on, fills Files changed and keeps its closing words, as it does for Claude Code. Wings reads this from OpenCode's own event stream, so nothing in OpenCode's settings changes.
- **Plugins since 0.2.232**: Chat 0.113.0 makes an address in your message a link, with the card of a pull request, issue or work item the chat has read.

## 0.2.232 · 2026-12-18

- **Issues turns back on after the 0.2.231 update**: Wings 0.2.231 skipped an Issues plugin older than 0.35.0, because it still listed the journal hook Wings dropped, so Issues was off, missing from Plugins and never offered its update. Wings now loads it as it was, approval kept, never calls that hook, and offers the update.

## 0.2.231 · 2026-12-17

- **Wings records each agent turn itself**: when Claude Code finishes a turn, in a terminal or a chat tab, Wings links the commits it made to the issue it worked on, fills the issue's Files changed with what changed in each file, and keeps where the turn left off: the agent's closing words and the files it hadn't committed. The next agent on the issue is told where it was left, and the issue page shows it in a Left off card above Files changed. This used to need a change journal from outside Wings. Wings adds a background hook to Claude Code's settings for it, on its next start.
- **No more `wings journal`**: Wings no longer sets itself up as an outside change journal's sink.
- **Plugins since 0.2.230**: Issues 0.35.0 records the turns.

## 0.2.230 · 2026-12-17

- **A card floating over the browser stays whole**: a card a page floats beside itself, like the chat's card of where it works, went under the browser's web page where the two met, so only its top showed. The web page now leaves room for it, as it does for a menu.
- **Plugins since 0.2.229**: Chat 0.112.0 draws Claude's actions (an issue created, moved or noted, a pull request opened, checked or merged, a message to another agent) as one line each, and actions one after another share one card, a line each.

## 0.2.229 · 2026-12-17

- **A worktree shows the agent working in it**: an agent that makes a worktree keeps running in its own folder and works in the worktree from there, so the worktree's row in the sidebar showed nothing of it. A worktree now remembers the agent that made it: its row shows that agent's state, like the working spinner, and is lit while that agent's chat or terminal is on screen, or while the worktree is the project shown. It applies to worktrees made from this version on.

## 0.2.228 · 2026-12-17

- **A link in a page's text can show a card**: a plugin can give a link inside a line of text a card of what it points to, which opens under the link while the pointer rests on it, the line staying one piece of text. The chat uses it for pull requests, merge requests, issues and work items.
- **Plugins since 0.2.227**: Chat 0.111.0 shows a card under a link to a pull request, merge request, issue or work item on GitHub, GitLab or Azure DevOps while the pointer rests on it, and opens the link in the plugin that handles it, else in the browser. PR tracker 0.38.1 opens GitLab merge request links, on gitlab.com and the GitLab hosts glab is signed in to. Chat 0.110.0 compares Changes with the branch the pull request goes to on every forge, and the card of where the chat works stays as you left it. PR tracker 0.37.2 names the branch a pull request goes to on every forge. Chat 0.109.4 shows a turn's own changes from Review on its changes card.

## 0.2.227 · 2026-12-17

- **Replacing a plugin no longer crashes Wings**: installing a plugin over a copy from somewhere else, like a file over a GitHub install, crashed Wings when no page had opened in WebKit since launch, as when the Browser runs on Chromium. It now installs and starts the plugin.
- **A plugin's card can be tinted**: a card takes a `tone`, which tints it the way a notice is tinted, for something that's on, like a time tracker's running timers.
- **Plugins since 0.2.226**: Chat 0.109.3 takes its terminal command table from Claude Code 2.1.351.

## 0.2.226 · 2026-12-16

- **Idle chats show in the Agents list at launch**: after a quit that ended every program, like a force quit, a chat whose Claude Code had stopped stayed out of the Agents list until you opened its project. Each chat tab now remembers its agent, so its row shows at launch without loading the chat, and a click opens its project and tab. A project shows its chats this way once you've opened it on this version.

## 0.2.225 · 2026-12-16

- **A renewed MCP token reaches your other Claude accounts**: an account that uses your default setup got the default's MCP servers once, and kept the first copy after that. A server whose token changed in the default (an app reinstalling its server, say) kept failing with 401 in the other accounts. Wings now follows the default's `.claude.json` while it runs and updates the servers it copied, and keeps a server the account has of its own.
- **Plugins since 0.2.224**: Chat 0.109.2 moves the model menu along when a refusal fallback moves the session to another model. Chat 0.109.1 keeps the card of where the chat works open on a click outside it. Schedules 0.11.11 takes a one-off schedule off the list once it has started.

## 0.2.224 · 2026-12-16

- **A click outside a chat's card closes it**: the card under a chat's header, and the usage card, closed on a click in the conversation only. A click on the header, the sidebar or another pane now closes them too. A click on a button still does what the button does, so the card's own button still opens and closes it.

## 0.2.223 · 2026-12-16

- **A Sessions view in the sidebar**: the sidebar's header switches between Repos and Sessions. Sessions shows a card under "Live" for each agent that needs you, is working or has a new reply, and folds the rest under "Settled" at the foot. Clicking one opens it.
- **Plugins since 0.2.222**: Chat 0.109.0 rebuilds the branch button's card: it adds project scripts that run in a terminal beside the chat, and compares the changes with the branch the pull request targets. The Live pane is gone, and running background tasks show as a small "N tasks" button in the header. Chat 0.108.1 adds /restart and a Restart Claude Code button in the MCP dialog, which load servers added to Claude Code's settings. Chat 0.108.0 sends a picture pasted in an OpenCode, Cursor, Grok or Antigravity chat to that agent. Changes 0.18.2 never shows another project's repo in the sidebar.

## 0.2.222 · 2026-12-16

- **A paste too big to send is refused**: a chat sends at most 8 MB to its agent, and a text paste past that went into the message box and then failed at the send. The box now leaves it out and says the message would be too big.
- **Plugins since 0.2.221**: Chat 0.107.1 gives a claude.ai connector that needs a sign-in a Sign in button that opens claude.ai's Connectors page, then offers the reload that loads it. A picture that would make the message too big isn't added, and a send that is too big, to Claude or another agent, stays in the box and says why. Chat 0.106.2 follows the Claude Code that already runs a session instead of starting a second, and Claude Code 0.2.4 stops one no chat attaches to after a minute.

## 0.2.221 · 2026-12-15

- **The prompt rail's card says when Claude answered**: hovering a prompt's tick on the rail shows the time Claude finished answering it.
- **Plugins since 0.2.220**: Chat 0.106.0 folds a finished turn's work under a "Worked for" line over its answer, keeps Claude's thoughts in the step list, shows the last lines of a command's output, puts Fork and Rewind under an answer with the time it finished, marks a message sent while Claude works as Steer and a stopped turn as "You stopped it", opens a card of the chat's folder, editor, branch, pull request and changes from the branch button, and gives the side pane a + menu.

## 0.2.220 · 2026-12-14

- **Cmd-C copies a double-clicked word in a chat**: while the message box had the keyboard, a word you double-clicked in the messages showed as selected, but Cmd-C copied nothing and left the old clipboard in place. Only right-click Copy worked.

## 0.2.219 · 2026-12-14

- **Big pictures paste and attach**: a screenshot over 3.75 MB was dropped without a word, both on paste and from the attach button. It's now scaled down to the size Claude looks at, and a file that can't be sent says why in the message box.
- **Past sessions folds a project's threads** under the project chat that started them, named by their titles, and counts them in the project.
- **Projects**: New project chat in a project's menu opens another project chat with threads of its own. Clicking a thread in Agents opens it in its project chat and keeps the sidebar in Projects.
- **Browse lists the official plugins** even when a folder in the repo has no manifest, and says when the list couldn't load instead of "Nothing to install".
- **Plugins since 0.2.218**: Chat 0.105.0 asks at the foot of the chat for a call auto mode blocked, allows several project chats per project, gives the project chat and its threads Claude desktop's rules with a stop tool and per-project models, names threads by their titles (on claude.ai as "project · title"), and no longer shows another project's chat in "Waiting for a reply" after a restart. **wings-plugin 0.4.1** adds `setSessionParents`, and `pick_images` says why a file can't be sent.

## 0.2.218 · 2026-12-12

- **An empty Projects list has no scroll shade**: with no projects, the list showed the shade that says more rows are below.

## 0.2.217 · 2026-12-11

- **Wings no longer keeps a core busy at rest**: with the current repo below the fold of the sidebar's Repos list, the list drew itself again on every frame, about 40% of a core while nothing happened. It draws once now, and shows its top shade while scrolled.
- **GPUI 0.3.16**, the UI library Wings draws with: frames draw about 10% faster.

## 0.2.216 · 2026-12-11

- **Projects**: a third view beside Chat and Terminals for work that spans several repos. New project picks the repos from your sidebar and makes a folder in `~/Wings Projects` for its instructions, memory and files. Its chat reads every repo, splits the work into threads (a chat per repo, each in its own worktree) and gets a report from each thread when its turn ends.
- **Threads and Context panes**: beside a project's chat, Threads groups its threads by what they need and opens one with its live chat, or its last report, its question and a field to steer it; Context edits the instructions and shows the repos, memory and files. Each project lists its threads under it in the sidebar.
- **The sidebar's toggle sits in its bottom row** while the sidebar is open, and the view switch moves right on a narrow sidebar instead of sitting across its edge. On a window under 800 points the title bar's "needs you" shows only its count. The sidebar's repo list is now called Repos.
- **Chat 0.101.0** needs this Wings: the project chat, its threads and the two panes. **wings-plugin 0.3.7** adds `onSectionSelect` and `editProject`.

## 0.2.215 · 2026-12-11

- **A closed account's Browser lets go of its memory**: once the last Browser tab of a Claude account's profile closes, the profile unloads and its extensions stop, so they no longer hold memory until Wings quits. The next tab of that account loads them again. The profile of the first page Wings opened stays loaded.
- **Plugins since 0.2.214**: Chat 0.100.3 shows messages you send from your phone, pasted pictures as thumbnails, and spaces a quote's paragraphs; Browser 0.13.4 shows a download in Finder after its tab closed; Claude Code 0.2.3 keeps a chat reopened during an update from being refused as running elsewhere.

## 0.2.214 · 2026-12-11

- **Tables fit what they hold**: a table in a chat or a page is as wide as its cells, so a short column no longer sits at the far edge, and its columns grow with the chat's Text size, so a code in Large text isn't cut off.

## 0.2.213 · 2026-12-11

- **Open on a card to another chat works**: a chat's card for a message to another chat names that chat and its Open shows it, in any project. The card showed the tab's id and Open did nothing.
- **Browser 0.13.3**: once Claude closes its last tab in the Browser beside a chat, the blank tab left keeps the chat account's profile, so an extension signed in there, like Bitwarden, stays signed in.

## 0.2.212 · 2026-12-11

- **OpenCode, Cursor and Grok in the chat**: a new chat's agent picker offers them next to Claude Code and Antigravity. Turn on their plugins in Settings, Plugins. **OpenCode 0.1.0**, **Cursor 0.1.0** and **Grok 0.1.0** come with it.
- **Messages between agents are cards**: when Claude messages another agent or opens a chat for one, the chat shows a card with the agent, its state and Open. A strip over the message box lists who Claude is still waiting on, and the answer shows as a reply card instead of looking like your own message. A message to one of the chat's helpers is a card too.
- **Issues and pull requests as cards**: Wings Issues updates and gh pull request, issue and release commands show as cards with the title and state.
- **Steps named right**: Chrome DevTools and browse steps show as browser steps, and a shell command that writes a file, like `cat > notes.md` or `sed -i`, shows as a write or edit of that file.
- **Claude Code 2.1.345**: /changelog works in the chat, a permission request Claude Code doesn't wait on no longer asks you, and a session brought from another account goes on. **Claude Code 0.2.1** comes with it.
- **Chat 0.100.0** needs this Wings. A new chat's mark in the sidebar now follows the agent you pick.

## 0.2.211 · 2026-12-10

- **A tidy tab menu**: a tab named for a long command no longer stretches the chat's tab menu across the window. The menu keeps its width and cuts the name short.
- **Lists show they scroll**: the sidebar's projects, the Plugins list, the command palette and the tab menus fade at an edge while more rows run on past it.
- **‹ Live is back over a terminal beside the chat**: with nothing live it hides the terminal and keeps it open, for the Terminals button and the tab menu. Comes with **Chat 0.99.10**.

## 0.2.210 · 2026-12-10

- **Project info from a chat**: Claude in a Chat tab can read and write the project's info. It used to say that only works from a Wings terminal.

## 0.2.209 · 2026-12-10

- **Chat and Terminals views for everyone**: the switch between them is always in the title bar, no longer a preview in Settings, Experimental. You start in Terminals.
- **One sidebar**: the sidebar always lists your projects. The Sessions style, with its Working, Ready and Recent lists, is gone. Inbox and Past sessions stay.
- **A chat's Changes show the whole repo**: the Changes button counts every uncommitted file in the repo, not only what the chat edited, and opens them in the diff viewer. Comes with **Chat 0.99.9**.

## 0.2.208 · 2026-12-10

- **Agents list shows only agents**: a chat's helpers no longer appear under it. Chats an agent opened still nest under it.
- **Terminal agents nest too**: an agent like OpenCode, started in a terminal another agent opened, sits under that agent, also after a restart.
- **Open in your editor from the "…" menu**: the Open in button left the chat's header and the Terminals view's project bar. It's a row in each one's "…" menu now, one per editor.
- **Chat 0.99.8** needs this Wings.

## 0.2.207 · 2026-12-10

- **A tidier agents list**: agents sit under their project, one line each. A chat another agent opened sits under it, and a chat's helpers show under it while they run, with finished ones folded into one line.
- **Antigravity's own mark in the agents list**: an Antigravity chat no longer shows the Claude mark.
- **A shorter tab menu**: the chat's tab menu is one list of what's open, and everything you can start is behind one New... item with its own search. Typing in the menu shows matching things to start too.
- **New terminal stays beside the chat**: it no longer switches you to the terminals view.
- **Notifications open their agent**: clicking a blocked-command or permission notification opens that chat.
- **Browser extensions stay signed in**: your Browser tabs always get their extensions, even when another page started the browser first, so a sign-in in one survives a restart. Sign in to them once more after this update.
- **Chat 0.99.6** needs this Wings. An Antigravity chat opened by an agent with a prompt now sends it.

## 0.2.206 · 2026-12-10

- **Agents of every project after a restart**: chats in projects you hadn't opened yet are loaded at launch, so their running agents show in the agents list again.
- **The picture viewer shows the picture**: in a chat with terminals or tabs open, the viewer's picture area was blank for every picture.
- **Helpers that run again after a restart**: a helper picked up again after the chat restarted shows in the strip above the message box. Comes with **Chat 0.99.1**.

## 0.2.205 · 2026-12-10

- **Real agent marks**: Claude Code shows the orange Claude spark and Antigravity its own blue logo, in the agent picker, the chat header, the sidebar and Settings, Plugins. Wings keeps one set of AI provider marks that every place uses.
- **Ask Claude goes back to its chat**: Ask Claude on an artifact a chat opened puts the artifact in that chat's message box, after what you'd typed. An artifact no chat opened still starts a new chat.
- **A blocked command tells you**: when auto mode blocks a command, in the chat or in a helper, you get a notification with your notification sound, as for a permission request.
- **Pictures reach helpers**: a picture pasted in a helper's tab is saved as a file and its path goes along with your message, so the helper can open it.
- **Issues from a chat**: `wings tasks` and other Wings commands now work from a Chat tab's Claude, in the chat's project.
- **Usage for agents**: `wings chat usage` tells an agent each account's 5-hour and weekly use, when they reset, and how old the numbers are.
- **Memory**: long file names no longer run into the token counts and buttons; each row is a short name over its note, with icon buttons.
- **Chat 0.99.0** needs this Wings.

## 0.2.204 · 2026-12-09

- **Pick the agent for a new chat**: an empty chat lets you choose Claude Code or Antigravity in the message box and on its empty screen, and a new chat starts with the one you used last. An agent that isn't signed in offers Sign in, and one that isn't installed offers Get, which opens Settings at its plugin. The + button and the chat's title menu can start a chat on each installed agent. New Antigravity chat is gone from the More menu.
- **Ask Claude on an artifact stays in Wings**: it opens a Claude Code chat beside the artifact with the artifact already in the message box, instead of claude.ai's web chat.
- **A smaller helpers strip**: each helper is one line, the finished ones fold into one line you can open, the list shows about four rows before it scrolls, and the strip folds itself once nothing is working.
- **Chat 0.98.0** and **Claude Code 0.2.0** come with it.

## 0.2.203 · 2026-12-09

- **The fork menu points at the right message**: after a message was put in earlier in a chat, forking from a later one of yours could start one message off.
- **Long chats keep up**: following a chat with thousands of messages takes a fraction of the time it did per update.
- **A provider's frames stop with the chat**: a chat that stops following a session while Wings catches up no longer gets that session's frames.
- **Antigravity chats**: an action only Claude Code has, like a style or fast mode, is skipped quietly instead of showing an error.
- **Antigravity installs**: installing it failed with "session provider icon \"sparkles\" must be one of …". **Antigravity 0.1.1** needs this Wings.
- **Chat 0.97.2** and **Claude Code 0.1.1** come with it.

## 0.2.202 · 2026-12-09

- **Antigravity in the chat**: a chat can now run Google's Antigravity CLI (agy) as well as Claude Code. Turn on the Antigravity plugin in Settings, Plugins, then pick New Antigravity chat in the chat's More menu. Replies stream in, its requests to run commands or edit files show as cards to allow or deny, Stop cancels, and a closed chat opens again where it was. Antigravity is listed with its install and sign-in, and a terminal running agy is recognised.
- **Claude chat is now Chat**: the plugin is named Chat, and a chat on another provider names that provider in the message box, the empty screen, its cards and notes, and wears its mark instead of Claude's. Your installed chat becomes the new one in place on first start, with its approval, settings, bookmarks, claude.ai sign-ins, open chats and running sessions. Agents call `chat__open_chat` and the command is `wings chat …`: update any allow rule or script that names `claude-chat`.
- **Helpers above the message box**: the helpers Claude starts in a turn are listed in a strip above the message box, folded to "Helpers · 2 working · 1 needs you", open to Needs you, Working and Finished with what each is doing now. A helper's permission request or auto-mode block waits in its row with its buttons, Stop is in the strip, and the header's running pill opens and closes it. The Live panel keeps only quick work: commands, tests, changes, the checklist and Claude's browser.
- **Always allow for a helper's blocked command**: a command auto mode blocked in a helper can be allowed for good from its card.
- **Claude Code runs through its own plugin**: the chat runs Claude Code through the Claude Code plugin, installed and approved with it, which keeps a running session through a restart of Wings.
- **Artifacts download**: a file you download or export from a claude.ai artifact is saved to Downloads and listed under the page, with Open, Show in Finder and Stop. An artifact that's already open shows its tab instead of opening another.
- **Close key**: Cmd+W closes the docked page that has focus, such as the browser beside a chat, and asks before closing a chat that's working.
- **Fixes**: the usage popover's bars no longer stay on screen after it closes; a long terminal title no longer stretches the chat's title menu or wraps the side pane's head; deny on a provider's card never sends its first option.
- **Chat 0.97.0**, **Claude Code 0.1.0** and **Antigravity 0.1.0** need this Wings. **Browser 0.13.2**, **changes 0.18.1** and **schedules 0.11.10** come with it.

## 0.2.201 · 2026-12-09

- **One head across the Chat view**: every page there that isn't a chat now has the chat's own head: a status dot, its title as a pill and the project's name, in place of the breadcrumbs. The pill opens a menu of the project's chats, terminals and pages, with New chat, New terminal and Search everything.
- **Running terminals with no chat open**: Settings, Experimental, "Project tabs rail" draws the project's tabs down the left of every Chat view page, so terminals are reachable with no chat open. Pressed with a chat in front, a terminal opens beside it, otherwise it shows on its own. Off by default. It replaces Claude chat's own rail setting.
- **Pages open beside the chat**: with a chat in front, an issue or any page opened from the sidebar opens in the chat's side panel instead of replacing the chat.
- **The code review sits beside the chat**: in the conversation it's a small card with its counts, Show beside the chat and Apply fixes. The findings list is in the side panel, open ones by file with a Fix button each, and opens there by itself when a review arrives.
- **Every terminal is a tab**: a terminal Claude opens from a chat is an ordinary terminal tab shown beside the chat, like one you pick, with Full screen and Close. Give back is gone.
- **A crash in Claude's browser**: answering a request with a fake response (mock_network) could crash Wings.
- **Plainer browser errors**: a script stopped by the page loading a new document, or still running after 30 s, now says so and what to do.
- **Tools answer in short plain text**: changes, disk and tasks print a line per item instead of JSON. The tasks list leaves closed issues out unless asked (status=all), changes' changed_files takes all=true for every file, and recent_commits prints full hashes.
- **Claude chat 0.96.0** brings the above. It needs this Wings. **Browser 0.13.1**, **changes 0.18.0**, **disk 0.4.9** and **tasks 0.34.0** come with it.

## 0.2.200 · 2026-12-09

- **A turn's end sounds again**: a Claude chat's turn ending plays the notification sound again, also in the chat you're looking at, as a terminal agent's does now. A chat that finishes again before you look sounds once. Stopping a turn yourself sounds too.
- **Needs you goes once you've looked**: a chat whose turn ended needing you no longer says so after you open it, unless a permission card still waits.
- **Close tabs from a chat's title menu**: each of the project's other tabs has an X in the menu, which closes it as the tab strip does.
- **Restart after a Claude Code update**: once Claude Code is updated, every open chat still on the old version shows Restart in its header, which starts it again on the same conversation. It waits while Claude works.
- **Plugin pages**: `closeProjectTab` closes another tab of the project, and a searchable menu's item can have an X with `onClose`.
- **Claude chat 0.95.0** brings the above. It needs this Wings. **wings-plugin 0.3.2** adds `close_project_tab`.

## 0.2.199 · 2026-12-08

- **A terminal moved to full screen shows at once**: moving a terminal from the panel beside a chat to full screen left it blank until the panel finished closing.

## 0.2.198 · 2026-12-08

- **Terminals stay in the chat**: in the Chat view, picking a terminal from a chat's title menu or tab rail no longer switches to the Terminals view. It opens in the panel beside the chat, next to Claude's browser, with a tab for each. Full screen puts it in the conversation's place under a breadcrumb back to the chat, and a narrow window opens it so. Give back returns it to its own tab.
- **The chat's title looks like a button**: it's a chip with a border, lit while its menu is open. The menu says terminals open beside the chat and marks the ones that are.
- **Artifacts keep their names when a chat reopens**: a reopened chat's Artifacts list showed bare ids for artifacts made through an artifacts MCP server.
- **Plugin pages**: a terminal picked from the Chat view is lent to the page that asked, which draws it, and `undockProjectTab` gives it back. A Menu can draw its trigger as a chip.
- **Claude chat 0.94.0** brings the above. It needs this Wings.

## 0.2.197 · 2026-12-08

- **Claude's browser and its chat point to each other**: moved into a tab of its own, the chat's pane says where it went, with Go to tab and Bring it back here, and the tab names its chat, with its state and a Back beside the chat button. While Claude works there, its card says what it's doing, with Watch. Beside the chat, the browser now takes all the room the conversation leaves, so it grows when you hide the sidebar.
- **Switch tabs from a chat**: click a chat's title to search the project's chats, terminals and pages, see which are working or waiting on you, and switch, open a new chat or terminal, or carry what you typed to Search everything. A dot on the title says another tab is at work. A rail of the tabs down the chat's left edge can be turned on in Claude chat's settings, Appearance.
- **The Artifacts list names its artifacts**: each row shows the artifact's name, its kind's icon and "Kind · age", also for artifacts published through an artifacts MCP server, which were listed by the end of their link. A deleted artifact leaves the list.
- **Changes shows what isn't committed**: the Changes button and pane list only Claude's edits that aren't committed yet, with Side by side and Wrap at the pane's top.
- **Nothing cut off beside a long command**: a long running command's line is cut short beside its Run in background button, and a cut-short line keeps its running time right after the ellipsis.
- **Plugin pages**: can see their project's tabs and switch to one, open the palette, move a tab they opened into a tab of its own and back, and use a searchable menu with headings, separators, dots and a description under an item. A Stack can scroll sideways as one.
- **Claude chat 0.93.0** and **Browser 0.13.0** bring the above. They need this Wings. Claude chat's experimental Code Mode switch is gone.

## 0.2.196 · 2026-12-08

- **Issues' tools are terminal commands**: Claude runs `wings tasks list`, `get`, `create`, `update` and `log` in Bash, so their descriptions, about 8,700 characters, no longer load into every session. Each issue still records the session that touched it.
- **Tasks 0.33.0** and **Schedules 0.11.9**: the session-start note, the instructions and the prompts that start work on an issue name the commands.

## 0.2.195 · 2026-12-08

- **New chat from a project's Chats**: each project's Chats in the sidebar has a + that starts a chat in that project, in a tab of its own, so a chat that's working is never replaced. It takes the place of All, which started a new chat too. A plugin's project section can have one as well, with `new` in its manifest.
- **Claude chat 0.92.5**: its Chats section has the +. It needs this Wings.

## 0.2.194 · 2026-12-08

- **A narrow Browser pane keeps its address readable**: beside a chat, under 380 points wide, the profile and your extensions' buttons move to a line under the address, which they squeezed to a few letters. Wider panes look as before.
- **Browser 0.12.3**: the address row of a page beside a chat takes that second line. It needs this Wings.

## 0.2.193 · 2026-12-08

- **An agent's Browser tab has your extensions**: a page Claude opens in the Browser loads the extensions you added there, so when it hands you a sign-in you can fill it with your password manager. They went missing when agent tabs moved to their Claude account's own profile. Each profile keeps its own copy, so unlock a password manager once in it.
- **Browser 0.12.2**: a page beside a chat shows your extensions' buttons in its address bar.
- **Claude chat 0.92.4**: an experimental Code Mode switch under New chats, where Claude writes JavaScript that makes several tool calls in one step.

## 0.2.192 · 2026-12-08

- **A running time is never cut off**: when a counting time grows wider, from "9s" to "10s", it gets its room at once, so a tool card's "13s" no longer loses its last letter.
- **Claude accounts 0.8.1**: Sign out is an outlined button and Remove is red with a trash can, so both read as buttons.

## 0.2.191 · 2026-12-08

- **The sidebar's summary line is easier to read**: what an agent just did, under its name, is drawn in the full muted colour, at least 4.5:1 in every theme instead of 2.7:1 to 3.7:1.
- **Session providers**: requests can carry the card's heading, why they're asked, a warning, when they were asked, a field to edit before allowing and a link; questions a description, an input kind, previews and values; items pictures, a relayed message's sender and a hand-back's note.
- **Claude chat 0.92.3**: the approval, question, plan and form cards, your messages, Claude's replies, pictures, thoughts and subagent reports draw from the shared session format, a step towards one chat for every coding agent. Nothing changes on screen.

## 0.2.190 · 2026-12-07

- **Text with a tooltip wraps beside its button**: a plugin's growing text with a tooltip no longer pushes the button next to it past its card in a narrow sidebar or popover.
- **Session providers**: a `tasks` item can say what it reads as while it runs (`active`), an empty list clears the checklist, and `usage` can say when the prompt cache goes cold (`cache_until`).
- **Claude accounts 0.8.0**: remove an account you don't use. It asks first, moves the projects that use it back to the default account and puts its folder in the Trash. The not-signed-in warning wraps beside Sign in instead of running off the card, and Start buttons add the account's name when two accounts are signed in with the same email.
- **Claude chat 0.92.2**: the checklist and the usage rings draw from the shared session format, as a step towards one chat for every coding agent. Nothing changes on screen.

## 0.2.189 · 2026-12-07

- **The open agent stands out in the sidebar**: its row takes its project's color, a light tint with an edge in that color, in Dark and Light, instead of a dark well on the dark sidebar.
- **Pictures take the arrow keys as they open**: a zooming picture in a dialog has the keyboard at once and after each switch, with no click first.
- **Rows that scroll sideways**: a plugin's row can stay on one line, scroll sideways and bring a chosen item into view.
- **Claude chat 0.92.1**: the picture viewer switches with ← and → as soon as it opens, and its strip of pictures is one line that scrolls and keeps the current one in view, however many the chat holds. The Changes pane shows diffs side by side when that's your Diff layout setting, and its footer switches between Side by side and One column for all its files. Needs Wings 0.2.189.

## 0.2.188 · 2026-12-07

- **Each project has a color**: it's given when you add the project, shown as a tile on its row and a mark on its agents' rows, and the current project's card takes it, so you can tell which one you're in.
- **The Chat view lists every project's chats**, not only the chats of the project you're in.
- **A plugin with no status shows its hover card** when you point at its chip in the sidebar, like Cyclops, with its actions.
- **Pictures zoom and pan**: a plugin's picture can zoom by scroll, pinch, keys, buttons and a double-click, pan by dragging, and show a map of where you are. Zooming never redraws the page. Copy, Save and Open come with it. A dialog can fill the page.
- **Diffs mark the words that changed**: a plugin's removed and added lines of one change get the same word marks as the sidebar's diff viewer.
- **Claude chat 0.92.0**:
  - **Picture viewer**: it opens full-window on the picture you click, with every picture in the chat in a strip, arrows, and ← and →. Zoom and pan need this Wings.
  - **Changed words**: the Changes pane and edit cards mark the words that changed.
  - **Changes**: the pane opens as wide as the page allows.
  - **Header**: a crowded header turns the plugin status into an icon first, then the branch, then the other labels, so nothing overlaps.
  - **Accounts**: the account list picks up a sign-in or sign-out each time you open it.
  - **Cards keep their text inside**: an approval in a subagent, a refused command's Live card and a command's exit badge stay inside their cards.

## 0.2.187 · 2026-12-06

- **Five more chat backgrounds**: Sunrise, a warm glow rising from below the composer. Low mist, smoke along the bottom only. Marble, thin veins like polished stone. Terraces, contour steps filled a shade deeper each. Ember pixels, Ember haze's glows in big dithered pixels. Muted text keeps 4.5:1 contrast on each, in Light and Dark.
- **Spinners and times stay inside a closing pane**: they fade and clip with the pane as it slides in and out, instead of hanging where it was and spilling past its edge.
- **The prompt rail no longer jiggles** while a side pane opens or closes.
- **Drawings in more than one colour**: a plugin's `Svg` can give each shape its own tone.
- **Session providers**: a plugin can offer coding-agent sessions to a chat plugin you approve, through a new `wings.session.v1` contract. Nothing uses it yet.
- **Claude chat 0.91.0**: the account button shows this chat, the next 5 hours and the week as three rings, each in its bar's colour. Live shows only the calls that change or run something, and leaves out reads, searches and listings unless they fail. The background setting adds the five new looks.

## 0.2.186 · 2026-12-06

- **New chat backgrounds**: four shader backgrounds replace the pixel patterns and the old gradients. Ember haze is a warm glow in two corners, Ink current is slow smoke, Contour drift is hairline contour lines with a wandering light, and Dither dusk is a big-pixel dither. Muted text keeps 4.5:1 contrast on every one, in Light and Dark. A page that names an old background gets Dither dusk for a pixel pattern and Ember haze for a gradient.
- **Claude chat 0.90.0**: the background setting lists Plain and the four new looks, and Ember haze is the default. A saved pixel pattern turns into Dither dusk, and a saved gradient into Ember haze.
- **Claude chat 0.89.0**: a finished chat no longer shows as working in the sidebar, and every Live card has the same header.

## 0.2.185 · 2026-12-06

- **Side panes slide in and out**: a pane beside the chat slides in and fades, and the chat eases over instead of jumping. Menus, pop-up menus and hover cards fade out too, and the sidebar's plugin list rises in. Cards that leave a plugin's list fade and fold away. Reduce motion keeps only the fades.
- **Dragging a pane's edge does half the work**: the chat beside it draws once per step instead of twice.
- **The prompt rail shows beside an open pane** whenever there is room left of the chat.
- **Downloads work in more places**: a page can start another download after you click it, a link a page opens in a new window downloads, and in WebKit a page's own `blob:` and `data:` downloads save. A window that only held a download closes once it is done.
- **Every plugin is in the sidebar's plugin list**, including ones with no status like Cyclops, and each can be pinned.
- **Split buttons**: a plugin can join two buttons into one split button.
- **Claude chat 0.88.0**: the Live pane has a card for each running workflow and background task, with their steps, and its cards keep their place, fade in and out, and look closer to the design. A running card shows only its time. Claude's browser opens the pane wide and keeps its own width. A permission card counts how long it has waited, and Allow and its menu are one split button. The Session panel setting is gone: session details are in the side pane.
- **Browser 0.12.1**: Claude's browser in the chat has a downloads button and shows the list when a file downloads.

## 0.2.184 · 2026-12-06

- **The chat stays put when a side pane opens**: opening session details, Changes, Live or another pane keeps the chat's left edge where it was and narrows the column instead. Only a window too narrow for both moves it. Resizing the window with no pane open no longer redraws the whole chat.
- **Agents open local files in the Browser**: an agent can open a file from the project's folder or a temporary folder in its own Browser tab, so it no longer starts a web server to look at its own pages. Hidden files and folders and key files are refused. Your own tabs are unchanged.
- **Plugins show what's running**: in the Chat view, a plugin's icon in the sidebar's plugin line turns into a spinner while it works, and its hover card counts the time. Disk usage scans, PR checks, scheduled runs and Share links use it.
- **Icons in menus**: a plugin's menu can show an icon before each item.
- **Fixes**: the usage card covers the side pane cleanly, and its bars show in Light. The Changes pane scrolls inside the window. A text that only counts time shows it.
- **Claude chat 0.87.0**: tool calls show a small picture of what they did, like search matches, a diff's size, test results or a push that was rejected. The Live pane shows a live card for each running search, test run and helper. Live opens whenever something starts and closes by itself when nothing runs, unless you opened it with its new button, first in the top row. A helper in Live opens its conversation. The branch button sits next to the ring with its list under it. The model button shows the effort again. The "…" menu has icons. Claude's browser in the side pane has an address row, its account's profile and Take over.
- **Browser 0.12.0**: agents open local files in their tabs. Each Claude account's page has a browser profile of its own.
- **Disk usage 0.4.8, PR tracker 0.37.1, Schedules 0.11.8, Share 0.3.2**: show a spinner and a counting time on the plugin line while a scan, a check, a run or a link is going.

## 0.2.183 · 2026-12-05

- **Claude's browser beside the chat**: when a chat's Claude opens a web page, the page opens as a tab of its own right after the chat. In the Chat view it stays out of sight for the chat to show beside it; in the Terminals view you go to it, as before.
- **Claude chat 0.86.0**: a side pane comes in by itself once per chat when Claude makes a plan, starts a helper or has a call blocked, with a card for each: blocked calls first, with Allow and retry, then the checklist, then the newest. A card opens into its full view, and Live goes back. It stays closed once you close it, and never comes in when the window is too narrow. Claude's browser gets a Browser button in the top row and a card in the conversation, and docks live in the side pane; Open in Browser shows it full size. A blocked call's notice in the conversation wraps instead of running past the edge.
- **Browser 0.11.0**: a chat's Claude gets a page of its own beside its chat, without the tab strip or the pop-out.

## 0.2.182 · 2026-12-05

- **Pick light or dark yourself**: a button beside Settings at the bottom of the sidebar switches between Light, Dark and following the system, and Dark brings back the dark theme you chose. The same three are in the command palette.
- **The sidebar matches the design**: in the Wings theme with transparency off, the sidebar and the top row are a shade lighter than the page.
- **New chat first in the Chat view**: the sidebar's first row is New chat, also on ⌘N, and chats in the sidebar show Claude's mark, with a spinner while one works.
- **The usage card opens over a chat's terminals**: it was hidden under a running terminal docked beside the chat.
- **Claude chat 0.85.0**: Changes shows every changed file's diff at once, each one folding, in place of a file picker, and Keep is gone. Calls auto mode blocked get a "blocked" button in the top row, with a pane to allow and retry each. Helpers says how many are running and lists those first, then the newest, a line each. In a narrow chat the top row keeps to icons and counts instead of overflowing. You can show your usage numbers beside the ring, from its card or Settings. The left panel is gone, and the side pane has no line beside it.

## 0.2.181 · 2026-12-05

- **Shortcuts work again in the Chat view**: after a click on the Dock icon, a click outside a menu, or coming back from the Terminals view, ⌘K and the other window shortcuts did nothing until you clicked into the page. The window now gives the keys back to what is on screen.
- **A gauge scrolled out of sight stays hidden**: on a page like Disk usage, a gauge scrolled up drew over the top row.
- **Claude chat 0.84.0**: the chat's top row has a button for what changed, the checklist and the helpers, each opening a pane beside the chat, never over it, that can widen. Changes shows a tab per file with its diff, and Undo all and Keep. Usage is a ring round the account, and its menu lists your accounts and how much of this chat, the next 5 hours and the week is used. The side panel is replaced by these panes. A file Claude made and then deleted no longer shows as changed. Wings asks you to approve the plugin's permissions again, as it now checks that changed files still exist.

## 0.2.180 · 2026-12-05

- **Breadcrumbs in the Chat view**, in the Chat and Terminals views preview: a tab a chat opened, like an artifact, shows project › chat › artifact in the top row, and a click on a step goes back to it. A subagent's chat shows its parent chat before its own title.
- **The open plugin is lit, and ⌘W closes it**: in the Chat view, the plugin icon above the sidebar's footer lights while its page is open, and ⌘W closes that page. Other shortcuts reach the page too.
- **Open in your editor, with a menu**: the Chat view's top row says Open in VS Code (or your editor), with your other editors in its menu. In a narrow window it's one icon that opens the same menu.
- **An Experimental tab in Settings**: the Chat and Terminals views switch moved there from General.
- **A focused field stays readable**: it keeps its fill and gets a clear ring, where it turned blue and dimmed its placeholder.
- **The Artifacts pill lights as a whole** when you point at it, and so does the Plan pill when it lists several plans.

## 0.2.179 · 2026-12-05

- **One top row in the Chat view**, in the Chat and Terminals views preview: the Chat view showed Wings' project row and then the chat's own header. The chat's header is now the window's top row, level with the sidebar's buttons, with Open in your editor at its end, and dragging its empty space moves the window. The Project page and Issues keep the project row.

## 0.2.178 · 2026-12-05

- **Plugin icons above the sidebar's footer, in the Chat and Terminals views preview**: each pinned plugin shows its icon with a dot when something needs a look. Point at it for a card with what it says and an Open button. Plugins opens a list of every plugin, for all projects and for this one, to pin and unpin. With the sidebar hidden, the title bar says how many need you. Dev servers (0.7.0), Issues (0.32.0), Pull requests (0.37.0), HUD (0.11.1), Schedules (0.11.7), Share (0.3.1) and Disk (0.4.7) fill it in.

## 0.2.177 · 2026-12-05

- **Files Claude sends open inside Wings**: a Markdown file a chat sends, like a report, opened in its default app, which was Xcode on many Macs. Markdown now shows rendered in the right panel beside the chat, and text files show as text, each with Open in default app and Show in Finder. HTML, PDF, pictures and other files still open in their default app.
- **Project rows in the Chat and Terminals views preview**: a plugin's row shows its value at its end, coloured only for a warning or a failure. Point at a row to hide it in this project, and Show hidden brings it back. In the Terminals view each project lists its terminals, with what their agent is doing.
- **Removing your last project no longer leaves its page behind**: with the views preview on, the next project you added could open on the removed project's Issues or Project page.

## 0.2.176 · 2026-12-05

- **Signing in works again after macOS goes back to the login window**: when the Mac returned to the login window without restarting, for example after the window system crashed, a chat's Sign in finished in the browser but Claude Code still said "Not logged in". Its terminals kept running in the old login, which can't reach the Keychain. Wings now starts new terminals and chats in a terminal server of the new login, and the old ones keep running until you close them.
- **Chat and Terminals views, a feature preview**: turn it on in Settings, General, Feature previews. A switch in the title bar (⌘⇧B) changes between Chat, a full-height page with no tab strip, and Terminals, today's tabs. Each view remembers its last tab in each project.

## 0.2.175 · 2026-12-04

- **The first artifact tab after a restart loads**: the first claude.ai artifact opened for an account after Wings started could stay blank, and Reload didn't help. The same went for the first page of any web view with its own sign-ins.

## 0.2.174 · 2026-12-04

- **Tapping a link opens it**: with tap to click on, a tap on a link in a chat reply or any page text did nothing, so a claude.ai artifact link never opened. It does now.
- **Scrolling a project page card scrolls the card**: the wheel over a block taller than its card scrolled the whole project page too.
- **GPUI 0.3.15**, the UI library Wings draws with.

## 0.2.173 · 2026-12-04

- **The project page is a board**: its sections and blocks sit in up to three columns that follow the window's width. Drag a card by its handle to move it, and make it one, two or three columns wide.
- **Cards look like GitHub's**: rounded cards with a tinted title bar, and colour on statuses, with merged PRs in purple (PR tracker 0.36.0).
- **Edit CLAUDE.md from Claude chat** (Claude chat 0.83.0): open the project's or your own memory file in an editor, or have Claude draft it, and save it from there.
- **/cd and /subtask** (Claude chat 0.83.0): /cd moves the chat to another folder, and /subtask hands a task to a new chat beside this one.
- **Merge when ready** (Claude chat 0.83.0, PR tracker 0.36.0): the chat's pull request can merge itself once its checks pass, and Fix CI and Address review comments send Claude the failing steps or the open review comments.

## 0.2.172 · 2026-12-04

- **Your agents no longer ask you before answering each other**: while Wings runs, a message one of your sessions sends another through Wings counts as yours, so the other one replies or takes the task without asking. It still asks before a push, release, delete, sending anything to other people or a settings change.

## 0.2.171 · 2026-12-04

- **Signing in with a passkey on your phone or tablet no longer crashes Wings**: macOS now asks for Bluetooth access instead.
- **The chat goes on after you sign in again** (Claude chat 0.82.0): Claude Code started again after a sign-in showed "Claude Code didn't get that", because the model and effort you picked couldn't be sent without a click. They now go with its start.
- **The side panel counts only this folder's changes** (Claude chat 0.82.0): files Claude changed outside the chat's folder, or that git ignores, show as "+N elsewhere" instead of in the count.

## 0.2.170 · 2026-12-04

- **Claude chat's Sign in opens beside the chat** (Claude chat 0.80.0): Claude Code's sign-in page opens in a tab next to the chat, signed in as that chat's claude.ai account, instead of in your default browser. Authorize there and the chat is signed in.
- **"Continue when it resets" goes again**: since Claude chat 0.67.1 Wings refused every message that continued on its own, so the chat showed it sent and never went on.
- **The chat sits in the middle** (Claude chat 0.80.0) of the space between the side panels when both are open.
- **Usage pills float over the chat in a narrow window** (Claude chat 0.80.0), when the panel sits above the conversation, instead of taking a row of their own.

## 0.2.169 · 2026-12-04

- **Wings no longer crashes over and over after you open a claude.ai artifact**: once an artifact tab had loaded the Browser's extensions, the next start crashed as soon as a web page opened, and kept doing so.

## 0.2.168 · 2026-12-04

- **Zoom the whole window**: Cmd-= and Cmd-- zoom everything in the window from 50% to 200%, web pages included, and Cmd-0 puts it back. The terminal font moved to Cmd-Option-= and Cmd-Option--, and the Browser zooms a page on the same Cmd-Option keys (Browser 0.10.3).
- **Usage pills show whether a limit will run out before it resets** (Claude chat 0.79.0, HUD 0.11.0): amber when you're on course to use about 90% by the reset, red when you'll hit it first. Pointing at a pill says it in words.
- **Bitwarden and the Browser's other extensions work in claude.ai artifacts** (Claude chat 0.78.0): the artifact tab borrows the Browser's extensions, so you can sign in with your password manager. Claude chat asks once for the new permission.
- **A reopened chat keeps its model and effort**: resuming a chat comes back on the model and effort last picked in it, and a new chat starts on the last ones you picked.
- **Pages and Settings rise in** instead of jumping.

## 0.2.167 · 2026-12-04

- **Things come in and go out instead of jumping**: panes, tabs, toasts, plugin dialogs and sidebar rows fade and rise in, and fade out where they were. Dragged rows and tabs slide the others out of the way. Reduce motion keeps only the fades.
- **Google sign-in works in claude.ai artifacts**: "Continue with Google" showed a white page. Its sign-in window now opens in the artifact tab.
- **The Sessions sidebar follows the sidebar's sort**, and its menu has a Sort by section.
- **Subagent pages fold calls and thoughts into one line** (Claude chat 0.77.1), as the chat does.
- **The HUD's context share is of the whole window** (HUD 0.10.5).

## 0.2.166 · 2026-12-03

- **Pages can go full screen**: a page in a plugin's web view that asks for full screen, like a Claude presentation's Present, now fills the screen. Escape brings it back. Before, Wings refused the request.

## 0.2.165 · 2026-12-03

- **claude.ai artifacts open in Wings** (Claude chat 0.74.0): clicking an artifact link in a chat opens it in a tab beside the chat, signed in as that chat's Claude account. Each account keeps its own sign-in, so your personal and work artifacts open side by side without logging out.
- **Plan and Artifacts pills in Claude chat**: above the message box, like the Claude mobile app. Artifacts lists the chat's artifacts and opens one.

## 0.2.164 · 2026-12-03

- **claude.ai opens in the Browser again**: Cloudflare's "Verifying..." check no longer hangs forever.

## 0.2.163 · 2026-12-03

- **Usage pills light up as a whole**: pointing at Context, 5-hour or Week in Claude chat lights the whole pill, not a smaller box inside it.
- **Work item is no longer in Wings' plugin list.** Its features moved to a private plugin.

## 0.2.162 · 2026-12-03

- **Softer depth**: lighter shadows, and cards only a little darker than the page, so nothing stands out too far.
- **Show or hide plugin sidebar sections in Settings**: Settings, Appearance lists each section a plugin adds under your projects, with a switch that hides it everywhere.
- **Background tasks and approvals fold into one line** (Claude chat 0.73.0): "9 background tasks finished · 3 approvals", which opens to the list. A failed task or a block waiting on you still shows on its own.

## 0.2.161 · 2026-12-03

- **A Light theme**: Settings, Appearance, Theme has Light, and "Follow the system" shows Light while macOS is in light mode and your chosen theme while it's dark.
- **Past sessions in the Sessions sidebar**: under the running ones, your recent sessions are listed newest first, and a click resumes one.
- **Hide a plugin's sidebar section everywhere**: a plugin's page in Plugins has a switch for each section it adds under your projects.
- **Choose a project's tools at session start in Settings**: Settings, Agents lists your projects, each with a Choose button.
- **Update all in Settings, Tools** updates every command-line tool that has an update, one after another.
- **Files Claude shares show in the reply** (Claude chat 0.72.0): images show inline, and other files can be opened or shown in Finder.
- **Less CPU while Claude writes**: plugin pages rebuild what they send to Wings about four times faster, so a long chat no longer keeps two cores busy.
- **A chat Schedules opens uses your model** (Claude chat 0.72.1): it starts on the model and effort you last picked, with no "Claude Code didn't get that" error.

## 0.2.160 · 2026-12-03

- **A new look, made of one material**: what you can press or have chosen is raised, where you type or already are is sunk, and panels, menus and dialogs float. Tabs, buttons, switches, fields, Settings, the sidebar, lists and plugin pages all follow it, and cards sit a step darker than what's around them.
- **The window is flatter**: a thin line runs between the sidebar and the panes, under the tabs and under the project bar, and tabs, pages and a docked diff fill their space edge to edge instead of sitting in a rounded card.
- **Geist and Geist Mono** are the app's typefaces.
- **Choose which tools load at the start, per project**: a project's sessions can load a different set of Wings tools up front than the rest.
- **The sidebar is solid by default**, so it matches the theme exactly. "Transparent sidebar and title bar" in Settings, Appearance turns the glass back on.
- **Choose Stable or Preview updates**: Settings, General, "Updates" set to Preview also offers preview releases, which come out earlier to try what's next.
- **Claude's checklist shows for every model** (Claude chat 0.71.0): newer models get the checklist tools too, shown over the message box as Claude works through a longer task. Settings, Claude chat, Chats turns it off.

## 0.2.159 · 2026-12-02

- **The usage pills float on their own** under the session panel, without a dark box behind them.

## 0.2.158 · 2026-12-02

- **Plugin settings can have pages**: they sit under the plugin's row in Settings. Claude chat's are split into Chats, Appearance, Usage limits and Claude Code (Claude chat 0.70.0).
- **Usage floats under the session panel** (Claude chat 0.70.0): Context, 5-hour and Week are three raised pills under it, each in its own colour, with the time to its reset.
- **The project list gives back scroll it no longer needs**: after going to a project, the list scrolls back up once it has room again. A list you scrolled yourself stays put.

## 0.2.157 · 2026-12-02

- **Claude chat can sit wider** (Claude chat 0.69.0): Settings, Appearance, "Chat width" takes Reading, Wide or Full, and "Mentions and subagents" can move those two lists into a panel left of the chat in a wide tab.
- **Images reach subagents** (Claude chat 0.69.0): paste or attach images in a subagent's message box, and Claude passes them on.
- **Chats can read and publish claude.ai artifacts**: a link to an artifact in a chat is something Claude can open now.
- **Choose how Claude loads its tools** (Claude chat 0.69.0): "While they fit" loads them all at the start until they take a tenth of the context, and searches for them past that.
- **Wings' most used tools load at the start on their own**: Issues and open pane stay in Claude's context while the rest, the browser among them, wait for a search. A plugin can mark its own tools with `alwaysLoad`.
- **The selected project slides** to the one you pick in the sidebar, like the tab highlight.
- **Project rows are easier to hit**: a row without a branch line is as tall as one with it.
- **The browser passes Cloudflare's check**: pages no longer see it as automated.
- **Percentages show as whole numbers**, like 28% in place of 28.407565%.

## 0.2.156 · 2026-12-02

- **Switching tabs and projects moves**: the tab highlight slides to the tab you picked, and the content fades in. Reduce motion turns both off.
- **Wings opens with its logo**: the gold cursor draws its wings, then lifts off the window, once per launch.
- **Projects can open with Claude chat**: Settings, General, "Projects open with" takes Terminal, Project page or a plugin page, for any project that opens with no tabs.
- **Pinned plugin buttons can be reordered**: arrows by each pinned one in the bar's "…" menu move it along the bar.
- **Indexing past sessions fills the Settings row again**, with a count like 310/929 beside its shortcut while it runs.
- **Project sections start folded** to their first row and a count, so one project's lists don't push the next off the sidebar.
- **A shell at its prompt is named after its folder**, not "zsh".
- **Gauges wait empty while their number loads**, then grow to it (Claude chat 0.68.0's usage rows show at once).
- **Claude chat 0.68.0**: a turn's calls and the thoughts between them fold into one line, Copy sits under the turn's answer only, plugins' status lines move to the header, "No checks" is no longer green, and the folder and branch leave the tab's title.

## 0.2.155 · 2026-12-02

- **Opening Effort in the chat's model menu no longer opens More models**: each folding row of a menu opens on its own.
- **The side panel's context meter matches the Context dialog** (Claude chat 0.67.1). It used the window size Claude Code reported at the start, so it could say 38% while the dialog said 92%.

## 0.2.154 · 2026-12-02

- **/code-review findings show as a card** (Claude chat 0.67.0), grouped by file, with Fix this one and Apply fixes.
- **Edit a proposed change before you allow it** (Claude chat 0.67.0): Edit on a Write, Edit or Bash permission card.
- **Option previews in Claude's questions** (Claude chat 0.67.0): the option you pick shows its preview, and you can add notes for Claude.
- **Claude Code's usage-credits and auto mode notices** (Claude chat 0.67.0) show as cards you can answer.

## 0.2.153 · 2026-12-02

- **Cmd-Shift-Enter picks Always allow** on a permission card (Claude chat 0.66.0), even with the cursor in the message box. Cmd-Shift-A from 0.65.0 selected the message box's text instead.
- **A link shows where it goes** when the pointer rests on it.
- **Each /loop or scheduled round starts with a Scheduled run line** (Claude chat 0.66.0) and its time. The header from 0.65.0 never showed.

## 0.2.152 · 2026-12-02

- **Try again after an overload or a lost connection** (Claude chat 0.65.0): a button under the error sends your last message again.
- **The jump-to-latest arrow shows whenever you scroll up** in a chat, not only far back in a long one.
- **A header for each scheduled task or /loop round** (Claude chat 0.65.0), with its time and what it runs.
- **Subagents name their type and latest step** (Claude chat 0.65.0) in the side panel while they run.
- **Changes counts and reviews only what Claude changed in this chat** (Claude chat 0.65.0), and comments in that review go with your next message.
- **Quote and Side question on words you select** in a reply (Claude chat 0.65.0), from the right-click menu.
- **Code in your messages and Claude's questions shows as code** (Claude chat 0.65.0).
- **A risky command's permission card says why in a warning** (Claude chat 0.65.0), and Cmd-Shift-A picks Always allow.

## 0.2.151 · 2026-12-02

- **A long message of yours shows whole in a reopened chat**: reopening a chat cut it to 4,000 characters, so it showed cut off with no Show all.

## 0.2.150 · 2026-12-02

- **Mermaid diagrams in chat** (Claude chat 0.64.0): flowcharts, sequence, class, state, ER, Gantt and pie diagrams draw as pictures, with Show source under each. One that can't be drawn shows its source.
- **The effort picker shows the effort Claude Code uses** (Claude chat 0.64.0): it marked High as recommended for every model. Older models sit under More models.
- **A long message folds** (Claude chat 0.64.0), with Show all to read it whole: one past 20,000 characters was cut off.
- **Per account menus in Claude chat settings use the width they have.**
- **A slash command that fails shows its error** (Claude chat 0.64.0), and a message another agent sent names who sent it.
- **When Claude declines a request** (Claude chat 0.64.0), the card offers Edit prompt and Retry with another model.
- **The working line says what Claude is writing** (Claude chat 0.64.0) while a file edit streams in.

## 0.2.149 · 2026-12-01

- **Long lines in a code block scroll sideways**, with a thin bar under them: they were cut off at the block's edge. A swipe sideways no longer moves the chat up or down, and scrolling over a wide table no longer moves it sideways.
- **Wrap long lines in code** (Claude chat 0.63.0): a Wrap button by a block's Copy button, or Settings, Claude chat, Appearance, for every chat.
- **An agent's Browser page put back in a tab shows**: it could stay black, with the page still drawn for the window that had closed.
- **Agents can message a chat whose last message asks you something** (Claude chat 0.63.0): Wings refused it as if a permission card were open. A chat with a card open still takes no message.

## 0.2.148 · 2026-12-01

- **Changes side by side**: the button by Wrap in a sidebar's diff sets the old lines beside the new ones, and stays as you left it.
- **The words that changed in a line are marked**, in every diff, and a changed line's ground and number stand out more.
- **A copy of a quote is its words**, with no `>` before each line.
- **An agent keeps the Browser window it opened** while you look at another project (Browser 0.10.2), and putting one of its tabs back keeps the others.

## 0.2.147 · 2026-12-01

- **A copy of formatted text is Markdown** (Claude chat 0.62.0, PR tracker 0.35.7, Issues 0.31.16): bold, code, links, quotes, lists, tables and headings, with the lines between them. Before, only a selection that took in a block of code was. Words inside one piece of code, link or bold word still copy as those words alone.
- **Choose when Claude gets its tools** (Claude chat 0.62.0): all at the start, with no search first, or as needed, for every chat and per project, in Settings, Claude chat.
- **Messages from other sessions that Claude Code holds back wait for your answer** (Claude chat 0.62.0): a card shows who sent it and what it says, with Deny, Deliver and Always deliver. They expired unseen.
- **An agent's Browser window closes with its last tab** (Browser 0.10.1): it stayed open, blank, for you to close. Agents are told to put a window back in a tab or close it when they are done.
- **Pointing at a reply no longer draws the chat again**: 3 ms instead of 60 in a test of 400 replies.
- **Programs Wings starts no longer hold Chromium's files open.**
- **A tool update that leaves a program running, or a check that won't end, no longer hangs.**

## 0.2.146 · 2026-11-30

- **Point at a reply to see when it was done** (Claude chat 0.61.0): the time shows beside its Copy button, with the date on another day, also in a session you open again.
- **Recently blocked keeps a block until you allow or dismiss it** (Claude chat 0.60.1): it left the list after five minutes, acted on or not. A new conversation in the tab starts with an empty list.

## 0.2.145 · 2026-11-30

- **Agents log what a page's code does** (Browser 0.10.0): an expression at a line, each time it runs, without stopping the page. Logpoints come off when the page shows a password or card field, when the tab leaves the site, and before you sign in or show the agent something, and the tab's notice says so, with Reset.
- **Agents find what a page keeps in memory** (Browser 0.10.0): a snapshot by class, what grew between two, and what keeps an object alive. None is taken of a page that has shown a password or card field, and a saved one holds no text.
- **Fake responses always come off before you sign in** (Browser 0.10.0): ones set on a page too busy to answer in time weren't counted, so a handoff left them on.
- **A running subagent's time no longer runs under its "blocked" badge**: a line that counts now wraps when there is no room for it, as one that stands still does.

## 0.2.144 · 2026-11-30

- **Agents can fake the data a page fetches** (Browser 0.9.0): to try its error, empty or loading states without a server. Only fetched data is faked, never the page or its scripts, only on the site they were set on, never on a site with your imported sign-ins, and not while you sign in or show the agent something. The tab's notice says so, with Reset.
- **Agents can fake their tab's location** (Browser 0.9.0): the page gets the place it asks for. Wings never grants the permission, so no site gets your real location from it.
- **Agents save a page as a PDF** (Browser 0.9.0), except a page that has shown a password or card field.
- **Agents act on an element by a CSS selector** (Browser 0.9.0), with no snapshot first, and read the styles of text that has no ref (Browser 0.8.1).
- **Agents reload a page past the cache** (Browser 0.9.0).
- **Page timings count requests by what they are** (Browser 0.8.1): a linked stylesheet once counted as "other".

## 0.2.143 · 2026-11-30

- **Agents can test a page as a phone, in dark mode or on a slow network** (Browser 0.8.0): in their own tab, also by size, reduced motion, contrast, print, a slow CPU or another user agent. The tab says what it emulates, with Reset.
- **Agents read a page's CSS and speed, and picture all of it** (Browser 0.8.0): an element's computed styles and the rules that set them, with their file and line, the page's own timings, and a picture of the whole page, one element or a part. Password fields stay painted over.
- **Agents' clicks say what happened** (Browser 0.8.0): a click on a disabled or covered button said "Clicked". It now says what is in the way, and a click that opens a tab, a dialog or another address says so. A click that opened a confirm box no longer hangs the page's tools.
- **Agents read more of a page** (Browser 0.8.0): frames, what sits inside a site's own elements, an image button's name, and states like expanded or required. Folded content no longer reads as open, and a long page reads past its first part.
- **Old refs no longer point at the wrong thing** (Browser 0.8.0): after a page loaded again, a ref from before could name another element. Tools no longer say "still loading" after Back, and open pages get a plugin update's new tools.
- **Sign out of a Claude account** (Claude accounts 0.7.0): for an account you signed in to with the wrong login. Each account's email stands out in the list.
- **A new login on a Claude account gets its own usage**: an account signed out and in again as someone else kept the old login's used-up limit, and its sessions were told to stop until it reset.

## 0.2.142 · 2026-11-30

- **A press on the page closes a menu over it**: the … menu in the Chromium Browser stayed open when you clicked the page beside it.
- **A dialog no longer makes the page under it shorter**: a Browser page lost 10 points at its foot while one was open.
- **Agents click a dropdown's options** (Browser 0.7.3): reading a page lists them, and a click on one chooses it. 0.7.2 also keeps a dropdown's menu shut whatever name its key is pressed by.

## 0.2.141 · 2026-11-30

- **Menus over a Chromium page take clicks**: the … menu's items, a notice or a dialog over a page in the Chromium Browser showed, but a click on one went to the page under it. A press on a page dimmed by a dialog closes the dialog.
- **Agents choose from a dropdown without opening it** (Browser 0.7.1): a page's dropdown could open over whatever you had in front. Agents now read its options and choose one directly, and an option it doesn't have changes nothing and says so, where it could report success and pick another.
- **"Your turn" goes away when its agent goes on** (Browser 0.7.1): the banner stayed over the page after the agent had stopped waiting for your Done.
- **Agents wait for you as long as they asked**: a step asked of you was cut off after five minutes with "Wings isn't running". Claude sessions open during the update need a restart to get this.

## 0.2.140 · 2026-11-30

- **A Sessions sidebar**: every agent in one list of cards, with its state, age, project, branch and what it does, grouped by status, project or date, or not at all. Projects stays the default. Switch with the button beside the sidebar's heading, in Settings, Text, or with "Sidebar: Sessions" in the command palette.
- **A long Agents list no longer hides the projects**: it scrolls, and the first projects and Settings stay in view. Agents' ages line up at the right.
- **Terminals sit in a rounded card**, as chats and pages do. Panes of a split still share one line, and floating terminals are round at the bottom too.
- **Search in a chat marks the words it found** (Claude chat 0.60.0): in messages, tool calls and code, and solid in the match you are at.
- **Code in a chat copies as code** (Claude chat 0.60.0): select a code block with words around it and it copies as Markdown, the code fenced, with lists, bold and links kept; inside one block you get the code alone. A code block in a quote has its Copy button and looks like any other, a drag past a block's edge takes the whole line rather than the line above, and an empty line copies empty.
- **A chat says when your Claude login is about to end** (Claude chat 0.60.0): from ten days before, as Claude Code does, with Sign in beside it, which leaves Claude running.
- **A page's header buttons wrap in a narrow tab**: a plan's main button ran off the right edge.

## 0.2.139 · 2026-11-30

- **Letting agents use a site opens that site only**: a sign-in with it on another site, like "Continue with", opened the other site too. That site now asks on its own, and so does one reached by a link.
- **Clear browsing data no longer empties the list of sites agents ask about**: in 0.2.138 it could while a sign-in was still there. A site opens to agents with its switch in Browser settings or when you answer their ask.
- **Turning off continuing by itself stops a chat that waits on it** (Claude chat 0.59.1).
- **A work item with a crafted comment no longer ends its page** (Work item 0.14.1).

## 0.2.138 · 2026-11-29

- **Agents ask before they use a site you imported sign-ins for** (Browser 0.7.0): an agent kept out of a site asks you in a dialog that names the site, the agent and why. Allow lets agents use that site signed in as you, and Browser settings lists every such site with a switch. Opening an address from a blocked site no longer blocks it too, and Clear browsing data empties the list.
- **Chats can continue by themselves after a usage limit** (Claude chat 0.59.0): turn it on for every chat in its settings under Plan limit, or for one chat on the limit's card or in its … menu. It also continues when the limit reset while Wings was closed.
- **Pictures Claude reads show without opening the line** (Claude chat 0.59.0): with File reads on, a folded "Read 4 files" shows its pictures under it, in a subagent's page too.
- **A terminal beside the chat stays visible under a dialog**: it vanished while a dialog like Usage was open.
- **Work items read better** (Work item 0.14.0): descriptions and criteria are grouped under their headings, pasted addresses are links, italics and strikethrough are kept, and mentions in comments show the person's name.

## 0.2.132 · 2026-11-28

- **Downloads in the Browser** (Browser 0.5.0): links and files a site sends now download to your Downloads folder, never over a file that's there, with progress, Open and Show in Finder in a list under the page. A page can't start more than one download by itself; click its link for the rest. Agents see their downloads with the new `downloads` tool.
- **Pop-ups and new-tab links open as tabs**: a link that opens a new window, or a sign-in pop-up, opens as a tab beside its page and can still talk to it, so "Sign in with…" pop-ups finish and close themselves. Cmd-click opens a tab in the background. A pop-up a page opens without a click is blocked, with a note saying so.
- **Chromium 158 for the Browser**: the Chromium engine moves to Chromium 158.0.8127.89, which fixes a critical Chrome security issue (CVE-2026-134401). If you use Chromium, Browser settings shows Update: it downloads 154 MB once, and the Browser uses WebKit until then.

## 0.2.130 · 2026-11-28

- **No more crash soon after launch with the Chromium engine**: when Chromium started while Wings was busy, as it is reading your past Claude sessions right after launch, Wings could crash. Chromium now takes over memory handling the way Chrome itself sets it up.
- **Agent tools that wait for you aren't cut off after 2 minutes** (Browser 0.4.1): an agent asking you to show it something or to sign in got told the Browser didn't answer after 2 minutes, while you were still at it. They now wait as long as they asked, up to an hour.

## 0.2.129 · 2026-11-27

- **Quitting no longer crashes with a stuck page**: when a Browser page on the Chromium engine was busy and didn't let itself close, Wings crashed as it quit, also when it restarted for an update. It now quits cleanly.
- **Settings for the agent tools** (Browser 0.4.0): Browser settings has an Agent tools section, with when agents' unused tabs close (10, 30 or 60 minutes, or never) and the folders agents may use for files, added with a folder picker. A folder others can write to, your home folder or the whole disk is refused.
- **A clearer banner when an agent asks you to show it something** (Browser 0.3.1): it says it's recording your steps and for which agent, counts them, and has Done and Cancel. An agent waiting for you to sign in shows "Your turn" with its name.

## 0.2.128 · 2026-11-27

- **The Browser does what the browse MCP does for agents** (Browser 0.3.0, Chromium engine):
  - upload sets a page's file input from files or inline content;
  - screenshot_diff compares the page with an earlier screenshot and marks what changed in red;
  - recording records an agent's tab to an .mp4 video;
  - demonstrate lets you show an agent a flow, then hands it the steps;
  - webmcp lists and runs the tools a page offers agents.
- **Agents' tabs close themselves** once left unused for 10 minutes. The one on screen and your own tabs stay.
- **File access is limited as in browse**: these tools only read and write files in temporary folders and the folders listed in `WINGS_BROWSER_FILE_ROOTS`. Settings for this come later.
- **An agent's tab keeps working while the Browser isn't on screen**, so its recordings and screenshots no longer stall, even for a tab restored at launch.

## 0.2.127 · 2026-11-27

- **Browser tabs, and a tab group for each agent**: the Browser page has tabs on one line, with New tab, and each agent that uses the Browser gets a group of its own, named after its session, for its tabs. An agent never takes over your tabs or another agent's, and only brings its tab forward when the Browser shows nothing else, when you're already watching its group, or when it needs you to sign in. Agents can open a new tab in their group and list, switch and close their own tabs. Tabs and groups come back after a restart (Browser 0.2.0).
- **Agents work in background tabs**: an agent's tab keeps working while another tab or another Wings tab is on screen, so its screenshots and page reads no longer time out.
- **Less memory once the Browser is closed**: closing the last Browser tab now ends its page's process too, Chromium no longer keeps a spare page process ready, and Wings stops keeping extensions' background workers awake. Chromium itself stays loaded until Wings quits, since it can't be started again in the same run.

## 0.2.126 · 2026-11-27

- **Dialogs over a Chromium page**: Settings, the add-extension dialog or a page's own dialog no longer blank the Browser page under them. The page stays in view, dimmed like the rest of the window, and a click on it closes the dialog as a click on the backdrop does.

## 0.2.125 · 2026-11-27

- **Menus and tooltips over a Chromium page**: a menu or tooltip that opens over a page in the Chromium Browser no longer turns the page black. The page stays in view around it, and clicks on the menu reach it.
- **No tooltip over its own menu**: a menu's button, like the Browser's … or "Open in…", no longer shows its tooltip over the menu it opened.

## 0.2.124 · 2026-11-27

- **Bitwarden as your default password manager**: when an extension may ask to change the Browser's privacy settings, as Bitwarden does to become the default password manager, Wings' add dialog now has an "Add with privacy settings" button. With it, Bitwarden's Continue works under Chromium. Plain Add still leaves those settings alone. An extension added before this needs removing and adding again to get the button.
- **Clear one site's data**: the Browser page's … menu has "Clear data for <site>". It removes that site's cookies and storage in both engines and signs you out of it, and other sites and your extensions keep theirs (Browser 0.1.6).

## 0.2.123 · 2026-11-27

- **Passkeys through Bitwarden**: "Sign in with a passkey" on a site opens Bitwarden's passkey window again instead of Chromium's own dialog. Wings closed every window an extension opened, so Bitwarden's window vanished as it opened. An extension's own pages now open in a window of their own, for any extension, and a website an extension tries to open still closes.
- **Shift in a Chromium page**: pressing Shift, Cmd or another modifier key on its own in a Chromium page quit Wings. It doesn't any more.

## 0.2.122 · 2026-11-27

- **Chromium extensions after an update**: when Wings restarted itself to update, Chromium loaded no extensions in that run, so Bitwarden had no button and adding it again failed. They load now.
- **Errors you can see**: Browser settings shows an error as a small card floating at the foot of the page, wherever you've scrolled, with a close button, instead of at the bottom of a long page. Any plugin page can show one now (Browser 0.1.5).
- **Changes on a big branch**: the Changes sidebar compares a branch with where it most likely started, develop as well as the default branch, so a branch off develop no longer lists thousands of files it never touched. Its list stops at 400 rows with a "Showing N of M" line, and switching repos no longer leaves the old repo's files under the new name (Changes 0.17.9).
- **Account switch back in Claude chat's top bar**: the account you're using shows as a pill with its email, and two accounts with one email say which is which (Claude chat 0.55.14).

## 0.2.121 · 2026-11-27

- **Chromium for the Browser**: in Browser settings, Engine, pick Chromium to run Chrome extensions like Bitwarden the way Chrome does, sign-in, popup and autofill included. It downloads once (147 MB, 343 MB on disk), isn't part of the app, and Wings checks every file before each start. Remove takes it off again. WebKit stays the default, and sign-ins and site data don't carry over between the two (Browser 0.1.4).
- **Under Chromium**: extensions get only the permissions you allowed when you added them, and their popups open under their button and close on Escape or a click elsewhere. Agent tools and the password guard work as with WebKit, Wings' shortcuts work while a page has the keyboard, and Chromium makes no calls to Google and saves no passwords of its own.
- **Approve a helper's blocked action**: Recently blocked in Claude chat also lists a helper's blocked actions, named after the helper, with Allow and retry (Claude chat 0.55.13).

## 0.2.120 · 2026-11-26

- **Bitwarden no longer freezes after you sign in**: an extension's background opening a live connection froze the whole extension in this macOS's WebKit, so sign-in, the popup and autofill all stopped. Extensions' backgrounds can no longer open one; Bitwarden then picks up changes on its regular sync instead of live. Remove and add Bitwarden again once to get the fix.

## 0.2.119 · 2026-11-26

- **Bitwarden signs in and fills**: its popup gets past loading to the login screen, and it can fill login forms and show its menu in a page's fields. Extensions get a small compatibility file for what this macOS's WebKit lacks; the add dialog says so. Remove and add Bitwarden again once to get it.
- **Blocked actions in Claude chat**: the session panel lists actions the safety check refused, this chat's and its helpers', with the reason, and marks the helper that hit one (Claude chat 0.55.11).

## 0.2.118 · 2026-11-26

- **The right permission for another browser's data**: when macOS blocks Wings from reading a browser's extensions or cookies, the Browser now says to turn that browser on under Wings in System Settings, Privacy & Security, Files & Folders. That one toggle is enough, so Full Disk Access isn't needed.

## 0.2.117 · 2026-11-26

- **Bitwarden opens in the Browser**: its popup showed only a spinner, because Chrome's copy of Bitwarden couldn't tell which browser it was in. An extension's own pages now say they're Chrome, so its popup and background start. On this macOS, filling a login form from Bitwarden may still not work, because WebKit lacks an API its autofill uses.
- **Look says when macOS blocks it**: if macOS doesn't let Wings read another browser's extensions, the Browser settings name that browser and say to turn on Full Disk Access, instead of claiming there are none. A blocked browser stays in the sign-in import list too, so importing explains the same.
- **Removing an extension asks in a dialog** over the page, not in a card below everything (Browser 0.1.3).

## 0.2.116 · 2026-11-26

- **Extension buttons in the Browser**: each extension you added shows its icon and badge in the toolbar, and a click opens its popup under the button. Typing goes into the popup and comes back to Wings when it closes. A second click closes it (Browser 0.1.2).
- **Extensions are checked before they load**: Wings loads an extension only if its whole folder is unchanged since you added it, and it seals that record with a key in your Keychain. It grants only the permissions and sites the add dialog showed. Extensions added before this version have to be added again. The add dialog explains the sensitive permissions and says when an extension reaches the sites you imported sign-ins for.
- **Removing an extension removes its data**, and uninstalling the Browser removes its cookies, site data and extensions.
- **Imported sign-ins last until Wings quits** unless you turn on "Keep imported sign-ins after Wings quits". While kept, they're stored unencrypted on this Mac, and the setting says so.
- **Agents can't run scripts on pages with a password, card or one-time-code field**, even after "Show password", and screenshots cover card and one-time-code fields. Agents can still read the page outline, click and type there.
- **Fixes**: in the Browser settings, the list from Look stays after you add an extension, Look shows an error instead of nothing when it fails, and extension icons no longer touch their names. A plugin can remove an extension or clear site data only right after your click.

## 0.2.115 · 2026-11-26

- **Typing works again with the Browser on**: once a Browser tab had opened or a web page was clicked, keys typed into a chat or a terminal went nowhere. A page now takes the keyboard only when you click into it, and gives it back when you click elsewhere in Wings or switch tabs.
- **Jump to the latest** is a small round arrow floating at the foot of the conversation instead of a row of its own (Claude chat 0.55.10).
- **Issue details**: one compact card with lines between its groups, commits fold after three, Files changed no longer overlaps, and status, priority and type line up with their labels (Issues 0.31.12).

## 0.2.114 · 2026-11-26

- **Browser** (new, off until you turn it on in Plugins): a WebKit browser in a tab, for searching, browsing and previewing your dev servers. A new tab lists the servers running in the project and your recent pages. Pop it out into its own window and put it back. It can bring in your sign-ins from Chrome, Arc, Brave, Edge, Vivaldi, Firefox or Safari when you click to import them, and add extensions from those browsers or the stores (macOS 15.4 or later). Agents can open, read, click, type, resize and screenshot pages through its tools. A page signed in with imported cookies tells an agent only its site.
- **Readable Markdown**: tables are real tables, and chat and Issues show nested quotes, italic and struck text, task checkboxes, numbered lists with bullets under them, and code blocks that scroll sideways with their language named.
- **Claude chat header**: three groups, with the mode as a menu and rename, fork, past sessions, account and settings under "…", so a narrow chat keeps more of its name (Claude chat 0.55.9).
- **Issues**: an issue's details are quiet rows with an icon button for each change, and go above the description in a narrow tab. List groups are plain labels, and board cards fit what they hold (Issues 0.31.10).
- **PR tracker 0.35.4**: one badge per status, the arrow last on a check's row, and a review comment's code with + and − and both line numbers.
- **Disk usage 0.4.5**: the map's files are a quiet fill, the folder's size shows once, and Move to Trash appears once something is collected.
- **Past sessions**: the sheet runs the window's full height, each row's details line up under its title, and Resume sits on the row's own colour. Plugin settings in Settings have a heading and the app's margins.
- **Fixes**: a chat message with thousands of nested quotes no longer crashes the page reading it. Changes, Claude accounts, HUD, Schedules, Share, Work item and Worktrees are rebuilt on this version's plugin kit.

## 0.2.113 · 2026-11-26

- **Themes**: Settings, Appearance has six dark themes (Wings stays the default), and terminals take the theme's background. A terminal background of your own, from a swatch or a hex code, wins over the theme.
- **Solid sidebar and title bar**: a switch turns off their see-through glass.
- **Claude chat model menu**: each model is listed once with what it's for, and Effort is its own row with the levels that model takes (Claude chat 0.55.8).
- **Plugin pages read like the app's**: reading pages share one centred column with their header lined up to it, lists and boards fill the tab, and plugin menus can show headings, checks and second lines.
- **Faster Issues**: Issues reads only the issue that changed, not every issue, after each change (Issues 0.31.9).
- **Fixes**: a plugin page no longer stays on "Loading…" when it asked something as it started on a busy Mac; long Past sessions titles use the whole row; the Issues empty state is centred; the find bar's field sits inside its bar.

## 0.2.112 · 2026-11-25

- **Plugin settings match the app's**: a plugin's settings put each control in one column on the right, and an on/off setting is a switch, as in Issues 0.31.6's settings.
- **One error card**: Disk, Issues and Schedules show a load error the same way, with a retry where there is one.
- **Plugin updates**: PR tracker 0.35.1's Pull requests section drops its count line and keeps Refresh beside the filters; Claude chat 0.55.5 reads git through the shared helper; Disk 0.4.2; Schedules 0.11.1.

## 0.2.111 · 2026-11-25

- **Plugins look more like the app**: a plugin page with a header draws it edge to edge, as Changes and Worktrees now do; section headings line up with the card under them; a badge with no style of its own is a quiet pill.
- **Plugin updates**: Issues 0.31.5 no longer crashes on a long link with accented letters; Changes 0.17.4's View all is a button; Work item 0.13.1's type dots use the app's colours; Claude accounts 0.6.1's project title is page sized.

## 0.2.110 · 2026-11-25

- **Tabs shrink before they scroll**: tabs get narrower, down to 100 points, before the strip scrolls, so five tabs fit a 1000 point window instead of cutting the first to a letter.
- **Cleaner Issues board**: a card's delete and move buttons show while the pointer is on the card (Issues 0.31.4), and plugin pages can do the same for their own cards.
- **Checkboxes you can see**: an unchecked box in a plugin page has a clear edge, where it was nearly invisible.
- **Issues 0.31.3**: an issue with no description offers to add one under its title, not in the middle of the page.

## 0.2.109 · 2026-11-25

- **Past sessions without automated runs**: sessions a program started through the Agent SDK, like automated security reviews, no longer fill Past sessions and its search. Your chats and terminal sessions stay.
- **Issues 0.31.2**: a commit or pull request command with a character like "…" or "é" no longer crashes Issues, and a line of em dashes in an issue no longer crashes its page.

## 0.2.108 · 2026-11-25

- **Faster past session search**: a search no longer lists every session folder first, only the ones where a session came or went, and it scores past sessions about 8 times faster. A busy disk no longer stalls a search for seconds.
- **Segmented switches fade**: choosing Files or Graph, Changes, Branch or History, and the like moves the highlight with a short fade instead of a jump.
- **Changes 0.17.3**: the totals sit in a plain line with a small View all, so the files start higher.

## 0.2.107 · 2026-11-25

- **Live tooltips**: the Settings button's tooltip counts on while indexing, instead of keeping the number it showed first.
- **Tab pages**: the project bar's line no longer runs past the rounded corner of a tab page like Claude chat.
- **Room in the message box**: a plugin's output style goes by its own name ("Concise output"), and the agent picker is a robot button until you pick an agent, so every button shows whole. Claude chat 0.55.4.
- **Motion**: switches slide and folding chevrons turn, at once under Reduce motion.
- **A log of errors**: opened from the Finder, Wings keeps its errors in wings.log in its data folder.

## 0.2.106 · 2026-11-25

- **Better past session search**: common words in a search barely count now, so a long session no longer comes first just because it contains every word of your question somewhere. Searching by meaning and by words are blended the way the docs search does it. Exact searches, like an id, a quoted phrase or a rare word, still find their session first.
- **Dropdowns close on a second click**: clicking the button of an open dropdown or menu closes it instead of opening it again, in Settings, the new-tab menu, project sorting, the Add menu, plugin menus, Open in… and Past sessions.

## 0.2.105 · 2026-11-25

- **Indexing shows on the Settings button**: while past sessions are indexed, the sidebar's Settings button fills up from left to right, and pointing anywhere on it shows how many are done. The update button's hover text now shows anywhere on it too.
- **Less indexing while you work**: a session that is still being written is indexed once it has been quiet for five minutes, not again every minute.
- **Huge queued messages stay small**: a long paste waiting for Claude shows its first line with More, opens in a box that scrolls inside the card, and its hover text is cut short. Claude chat 0.55.3.

## 0.2.104 · 2026-11-25

- **Search past sessions by meaning**: Past sessions and the agents' history search now also find a session by what it was about, not only by its words, with a small model that runs on this Mac. Wings indexes your past Claude Code and OpenCode sessions in the background, subagents included, and pauses while you type. A thin line under Settings in the sidebar shows how far it has got, with the count on hover, and Settings, Agents has its status and an off switch. The model (34 MB) downloads once, the first time.

## 0.2.103 · 2026-11-25

- **Long branch names fit**: in the Changes graph and History, a branch or tag name too long for its row ends in "…" and shows whole on hover. A commit with several names shows one and a "+N" listing the rest, so its message always stays readable. Any plugin's badge now shortens the same way and can carry a hover text.
- **Changes 0.17.2**: the above.

## 0.2.102 · 2026-11-25

- **Pinned plugins**: pinning a plugin to the top bar works again, and every pinned one shows. When their names would take more than half the bar or don't fit, they switch to icons, and the ones that still don't fit go in the "…" menu. The right panel's header is as tall as the project bar beside it.
- **Agents don't move you**: a terminal an agent opens no longer takes you to it, also when the agent runs in a Claude chat tab or opens it in a project you haven't opened yet.
- **Claude chat 0.55.0**: drag the edge of the terminal column beside a chat to resize it, double-click it to reset. `/login` and the "Not logged in" line start the sign-in for the chat's account, then the chat picks up again and resends your message. After Reconnect in the MCP dialog, a server shows "Connecting" and then its real status. An idle chat with terminals beside it no longer redraws every frame.
- **Claude accounts 0.6.0**: a signed-out account says "Not signed in" with a Sign in button, and the inbox tells you when an account gets signed out.

## 0.2.101 · 2026-11-25

- **Flush panes**: panes sit edge to edge and share one thin line instead of floating as separate cards, and the plugin panel on the right matches. "Open in Zed" is one outlined button, and plugin buttons show their names until the bar gets narrow.
- **Narrow windows fit**: the project bar, pane headers, an agent's terminal columns, the find bar and the project page give up words and buttons in turn (behind a "…" menu) instead of running past their edge. Menus taller than the window scroll. A pane's title shows its shell's name again.
- **Sidebar text size**: Settings, Text, Sidebar text has Small, Default and Large, and the default is a step smaller than before.
- **One chime per finished agent**: an agent whose background commands keep ending no longer chimes each time; it chimes once until you look at it or open the inbox.
- **Palette**: a recent session says when it was ("5 minutes ago") instead of a timestamp.
- **Claude chat 0.54.0**: terminals Claude opens dock beside the chat. An agent can open a chat on another of your accounts and hand it a session or a task, and message it right away. A chat takes the name Claude gives its session. An opened command says how long it ran, background ones too. Text another agent sends a chat is marked as not yours. What you type as a chat opens isn't lost.
- **For plugin authors**: opening a tab answers its id (`{ "tabId": "tab-N" }`), the one `send_to_agent` takes.

## 0.2.100 · 2026-11-24

- **A selection in Claude chat stays while the chat updates**: text you are selecting with the mouse is no longer lost when a new message, a tool call or the status line redraws the chat.
- **Copying a list or a table reads right**: a list item's bullet or number stays on the line with its text, and a table row's cells stay on one line.
- **Changes 0.17.1**: its icon buttons are the same size as every other plugin's. **Issues 0.31.1**: a long change from an issue's page is sent in parts instead of being refused.
- **For plugin authors**: the SDK has the parts plugins kept rebuilding (`icon_button`, `setting`, `section_label`, `toolbar_titled`, `ui::icons` and more), and `messages::ask`/`answer`, `publish`/`want` and `approvals::Approvals` for a page that asks its main. `cargo test --all-features` runs every frame's tests.

## 0.2.99 · 2026-11-24

- **Plugins: Update all is back on the Installed tab** whenever updates are waiting, as well as on Updates.

## 0.2.98 · 2026-11-24

- **Claude accounts is a Wings plugin now**: it lives with the others and updates with them. A copy you installed from its own repo moves over by itself and keeps its approval and saved data.
- **Claude accounts 0.5.0**: the above.

## 0.2.97 · 2026-11-24

- **An agent can close a terminal it opened in a project that isn't on screen**: it closes there, and you stay on the project, tab and pane you were on. When it was that project's front tab, the tab beside it is in front when you go back.

## 0.2.96 · 2026-11-24

- **A new Plugins page**: Installed, Browse and Updates with a search, an Add plugin menu for a GitHub link or a file, calmer rows with one status each, and a page per plugin with what it adds to Wings, what it can reach and its README. In a narrow window, Settings shows its sections as icons.
- **Sidebar polish**: a project or agent that finished while you were away is bold until you open it, the current project and its worktrees share one card, the Projects header has a filter menu (hide idle projects or worktrees), and agent rows show the model and how long ago they changed.
- **Wings opens where you left it**: its size, place and screen are kept when it quits, and it opens centered when that screen is gone.
- **Claude accounts stay in step**: a change to the default account's settings reaches the accounts that share its setup right away.
- **Claude Code plugin panes read like Wings panels**: one header named after the pane, the content from the top, a plugin's choices as full-width rows that wrap, picked-one-of filters as a segmented control, and no plugin can pin a row to the pane's foot. Long button labels wrap instead of being cut short.
- **Issues: no caps**: a project takes any number of issues and an issue any number of log entries. Board columns, the list and an issue's activity show more with Show more, the issue's … menu opens over the page, and deleting asks in a dialog.
- **Bigger limits**: plugin pages hold 20,000 elements (boards draw only the cards in view), a plugin keeps 500 MB, pages send each other up to 1 MB, a text box holds 200,000 characters, a copy takes 16 MB, the inbox keeps 1,000 notifications, and an agent reads the last 2,000 lines of a pane. A terminal keeps output across restarts in step with your scrollback setting, up to 10 MB.
- **Claude chat**: every picture shows, not only the newest 12. A long permission request can be read whole and allowed. A subagent's tab reads its whole run. A resumed chat says when its earliest messages weren't loaded. A review comment that can't be kept says so. @-mentions know up to 200,000 files.
- **PR tracker**: a review comment's code no longer loads forever, and a CI run's log shows earlier lines with Show earlier.
- **HUD** lists every Claude session, and one that ended says so instead of showing another session's numbers.
- **Schedules**: a run in a Claude chat keeps its prompt's lines, up to 20,000 characters. **Changes** opens diffs up to 8 MB.
- **Safer plugins**: Wings signs the plugin code it keeps compiled and prunes what no plugin uses, counts a plugin's calls against its time budget, bounds what one plugin can hold, and runs a plugin's calls on threads of its own. A plugin that stops says what happened. After an update, the first plugin page asks once for keychain access to "dev.wings.app.wasm-cache"; Deny only turns the cache off.
- **Terminal server v10**: terminals and chats running now stay on the old server until they end.
- **Build a plugin with cargo**: `cargo install cargo-wings-plugin`, then `cargo wings-plugin new`. The SDK is `wings-plugin` on crates.io. The npm packages and the old TypeScript code are gone.
- **Claude chat 0.53.0, Issues 0.31.0, PR tracker 0.35.0, HUD 0.10.0, Schedules 0.11.0, Changes 0.17.0, Share 0.2.1**: the above.

## 0.2.95 · 2026-11-24

- **Claude chat: a picture shown large is centered** in its dialog, which plugin rows can now ask for.
- **Claude chat: a picture in a subagent's sidebar opens over the chat**, at the chat's size, instead of inside the narrow sidebar.
- **Claude chat: a Claude Code plugin's pane can fill its height**: a box that grows (`flexGrow`, Ink's `Spacer`) or is 100% high takes the room left, so a pane's buttons can sit at its foot.
- **Claude chat 0.52.0**: the above.

## 0.2.94 · 2026-11-24

- **A Claude Code plugin's pane opens in its chat's project**: a pane a chat in another project opened, like a teach-back lesson, showed in the sidebar of the project on screen. It now opens in the chat's own project's sidebar.
- **No errors when a plugin opens its pane**: the chat telling Claude Code which pane shows and has the keys was refused, as nothing had been clicked, and showed two errors in the chat.
- **Claude chat: a cleaner plugins and MCP dialog**: each group is a card with lines between its rows, a status is a dot and a word at the row's end, a tool takes one line, and a server's tools past 40 open with Show more instead of a count you couldn't open. Servers that need a sign-in in a terminal say so once.
- **Claude chat 0.51.0**: the above.

## 0.2.93 · 2026-11-24

- **Claude chat: "Continue when it resets" continues**: at the reset Wings refused the message, since nothing had been clicked right before it, and the chat showed it sent and kept spinning. Your click on the button now arms that one message with Wings, which lets it go at the reset. After a restart of Wings the card asks for the click again. A message Claude Code never got says so instead of spinning.
- **Agents in one-off terminals**: an agent started in a terminal from the sidebar's Terminal row shows in the Agents list, named after the terminal's folder, and a click opens that terminal.
- **Fewer Wings tools in Claude's list**: rarely used tools (disk usage, failing checks, changed files, schedules, project info, worktrees, performance) are commands Claude runs with Bash instead of MCP tools, which leaves 21 of 45 in its tool list. `wings tools` lists every command and `wings call <tool>` runs any of them. Plugins mark a tool `cliOnly` in their manifest.
- **"Load Wings tools at session start" applies to every Claude account**: it only ever changed the default account's setup.
- **Share** (new plugin, off until you turn it on): Claude can share an app running on a local port at a public OpenTunnel link, after you allow it in Wings. A terminal whose app is shared shows the link with Open, Copy and Stop, and the link comes down when the app stops. Needs `opentunnel` (`brew install anomalyco/tap/opentunnel`).
- **Claude chat 0.50.0**: the above.

## 0.2.92 · 2026-11-24

- **Claude chats are kept apart from the terminal server for real**: 0.2.90 moved each chat's Claude into a process group of its own, but the terminal server that was already running kept its old code through the update. This release brings terminal server v9: terminals and chats that run now stay on the old server until they end, and new ones start on the new server.

## 0.2.91 · 2026-11-24

- **Claude chat: plugins installed with another show as installed**: after an install, the plugins dialog reads its list again, so plugins that came with the one you installed no longer offer Install.
- **Claude chat: a notification says whether it reached your phone**: its row reads "Push requested", or why it wasn't pushed.
- **Claude chat: a skill served by an MCP server** has an MCP badge on its row.
- **Claude chat: a tool call with no name** shows as "Unnamed tool", and a refused call's error shows without Claude Code's `<tool_use_error>` tags.
- **Claude chat 0.49.0**: the above.

## 0.2.90 · 2026-11-24

- **Claude chats keep running through updates again**: a chat whose terminal server had stopped ran Claude inside Wings, so the next update or restart ended it. It now starts a new terminal server instead. Chats now run in their own process group, so nothing a chat starts can stop the server and every other chat with it. Wings logs the server's starts, failures and endings in `terminal-server/app.log`.
- **Claude chat: questions read better**: each option is a row with its whole description under its label, the header is quiet text, Something else is the last option and opens a field, and there's one main button.
- **Claude chat: commands anywhere in a message**: type `/` after a space to complete a command partway through your message. Tab inserts the top match, the arrows pick one, and Enter still sends what you typed.
- **Claude chat: a command cut off by a restart** shows as interrupted, instead of spinning forever.
- **Claude chat: a pasted picture isn't lost** when the message box moves as the tab narrows.
- **Tools**: the "Check what Claude chat needs" button is gone.
- **Claude chat 0.48.0**: the above.

## 0.2.89 · 2026-11-23

- **Tools update in place**: Update runs in the tool's row with a spinner and keeps Settings open, then shows the new version. If it fails, or needs a password, the row shows the last lines of what it said with Run in terminal and Try again.
- **Tools from another Homebrew tap**, like OpenCode, show their newest version and update by their full name, instead of "couldn't look up the newest".
- **Claude chat: Open a terminal an agent used**: a call that opened, read or messaged a terminal has an Open button that shows it, and says so once that terminal is closed.
- **Claude chat 0.47.0**: the above.

## 0.2.88 · 2026-11-23

- **Claude chats restart in their own folder**: after an update or restart, a chat in a project that wasn't on screen started Claude Code in the project that was. A chat now saves its folder, an older chat takes it from its session, and a plugin tab is told its own project rather than the one on screen.
- **Ultracode in the model menu**: a switch at the end of Claude chat's model menu, and the model button shows "· Ultracode" in an accent colour while it's on.
- **Slash commands typed fast open**: Enter or Tab in a message box no longer picks from a list drawn before your last key, so `/mcp`, `/hooks` or `/usage` typed quickly opens its dialog, as picking them from the list now does too.
- **Scrolling to the top of a long Claude chat loads older messages again** and keeps your place.
- **Claude chat**: with the session panel in Wings' sidebar the header no longer cuts the title and folder to "…", and file names in the Memory dialog are no longer cut before their description.
- **Claude chat 0.46.0**: the above.

## 0.2.87 · 2026-11-23

- **Tools in Settings**: the command-line programs Wings and your turned-on plugins run, each with your version and the newest, and an Update for the ones installed with Homebrew or Claude's installer, which runs in a terminal tab. Wings checks when it starts and every six hours, and the Tools entry counts the updates waiting. Claude Code's row lists what's new since the version you last read, and in the Wings project opens a Claude chat that compares those changes with what Claude chat supports.
- **Scheduled runs open in the background**: a run, in a Claude chat or a terminal, opens in its own project and leaves the project you're looking at on screen. A chat run used to open in the project on screen.
- **Agents set up the worktrees they make**: Claude can copy a project's local files into a worktree it made itself and run the project's setup command there, once you allow it.
- **Messaging an agent works again after arrows and shortcuts**: arrows, Page Up and Down, Backspace and shortcuts like Ctrl-P no longer count as unsent text, which kept Wings from writing to an agent whose prompt was empty.
- **The keyboard reaches more places**: plugin popup menus, right-click menus and Settings selects take Up and Down, Home and End, a typed letter and Enter, and Escape closes an open select before the dialog. The plugin review and the setup approval take the keyboard when they open and keep Tab inside, as the command palette and the history sheet now do. Escape closes the diff viewer without reaching what's under it, and Page Up, Page Down and letters move through its file list.
- **Cut-off text shows whole on hover** in menus, the sidebar, agent names and the diff file list.
- **Claude chat**:
  - `/goal` shows a bar above the message box with the goal, how long it has run, its missed checks and the latest reason, and Clear. The chat notes each missed check and when the goal is met.
  - Scheduled tasks and `/loop` wakeups read as plain rows, and the side panel lists them with Stop.
  - Skills and MCP prompts that load mid-chat show in the slash menu, and a model's refusal and the retry on another model are noted.
  - An Ultracode button beside the model menu, workflow runs as a tree of their phases and agents, and a new chat can start as one of your Claude Code agents.
  - `!command` runs a shell command and hands Claude its output with your next message. `/skills` lists the skills and sets how Claude sees each.
  - A long chat that names many issues no longer stops with "the page's tree has over 5000 nodes" when you scroll up: Mentioned lists the newest that fit and counts the rest, and Subagents the newest 60.
  - A picture you sent stays yours: a picture in another chat tab no longer takes its place.
  - A long background command's finished line is cut to fit, with all of it on hover, and a long pull request name in Mentioned keeps its number.
  - In a narrow tab the title keeps its room beside the Update pill, and the account shows as its icon. Search shows plain arrows when nothing matches, an allowed block reads "· Allowed", bookmarks show no markdown backticks, the plan page's bar no longer squeezes a title, and the usage note and a failed start's banner no longer touch what's beside them.
- **Claude chat 0.45.0, Schedules 0.10.1**: the above.

## 0.2.86 · 2026-11-22

- **Claude chat moves aside only as far as it needs**: with the session panel open, the chat stays centred where it already clears the panel, and in a narrower tab moves left just enough, keeping the prompt rail. 0.2.85 moved it the panel's whole width even when there was room.
- **Claude chat 0.43.4**: the above.

## 0.2.85 · 2026-11-22

- **Claude chat's panel stops covering the chat**: where the tab has room, the open session panel moves the conversation and the message box aside, so long lines, code and errors no longer run under it. A chat with a prompt rail keeps its rail: it moves aside once there's room for both.
- **Every Claude chat setting shows in the sample chat**: searches, web fetches, subagent calls, other tools, summaries, notes from Claude Code and subagent reports now change the session preview in Settings too.
- **Claude chat 0.43.3**: the above.

## 0.2.84 · 2026-11-22

- **One look across the plugins**: Issues, Schedules, PR tracker, Work item, Changes, Disk usage and Worktrees follow the same design as Claude chat and Settings. Headers name the page with its context greyed after it, actions are icon buttons with tooltips, choices between views are segmented tracks, toggles are checkboxes, and lists are rows in one card instead of a card each.
- **Issues**: New issue is a + button that opens a full-width line under the filters; view, sort and toggles sit in a bar under the header.
- **Long checkbox labels wrap** instead of running past their card in a narrow sidebar.
- **Issues 0.30.0, Schedules 0.10.0, PR tracker 0.34.0, Work item 0.13.0, Changes 0.16.0, Disk usage 0.4.0, Worktrees 0.8.0**: the above.

## 0.2.83 · 2026-11-22

- **Very long chats open**: a plugin page gets ten times as long for each step, so a Claude chat reading back a session with many screenshots no longer stops with "the page ran for too long".

## 0.2.82 · 2026-11-21

- **Long chats keep working**: a plugin page may now use up to 512 MB, up from 64 MB. A long Claude chat with many screenshots ran out of room and stopped with an error.

## 0.2.81 · 2026-11-21

- **The hover cue follows the pointer**: the bar under the pointer while a card is on its way moves with the pointer instead of staying where it first came onto the row.
- **Every Claude chat checkbox has its example**: each fold under "What starts open" shows what it opens again, and turning on Remote Control in new chats shows the message box's Remote button.
- **Per-account limits wrap cleanly**: each Pause and Stop label stays beside its menu in a narrow window.
- **Claude chat 0.43.2**: the above.

## 0.2.80 · 2026-11-21

- **Settings rows fit at any width**: a control too wide to sit beside its setting's name goes under it instead of squeezing the name to a letter a line. Issues' settings were unreadable in a narrow window.
- **Claude chat settings breathe**: the sample chat and the options keep a gap at the line between them, and the "where the session panel sits" sample draws properly in both places.
- **Issues' default view is a menu**: Board, Board by epic and List, with what each shows in the text beside it.
- **Claude chat 0.43.1, Issues 0.29.2**: the above.

## 0.2.79 · 2026-11-21

- **Claude chat in the bar**: Claude chat has its own plugin button. Its Subagent, Claude Code pane and Claude session sidebars no longer show there, since they only make sense opened from a chat.
- **Dithered background by default**: new chats start on the ordered dither. A first chat says once that Settings can make it plain.
- **Bigger plugin settings**: a plugin's settings page opens in a larger dialog. Claude chat's shows a live sample chat beside its options, and one column when narrow.
- **Tidier settings pages**: PR tracker and Issues settings use the same rows and cards as Wings' own.
- **Claude chat 0.43.0, PR tracker 0.33.2, Issues 0.29.1**: the above.

## 0.2.78 · 2026-11-21

- **The command palette sits in the middle**: it's centred top to bottom in the window, and its top stays put while you type and the list shrinks.
- **Claude chat 0.42.1**: Settings shows what each fold checkbox opens, with a preview that follows the tick, in one "What starts open" list that now includes subagent reports.

## 0.2.77 · 2026-11-21

- **Side panels scroll to the end**: a short list inside the panel no longer catches the wheel, so the panel scrolls past it without nudging the list first.
- **The hover cue sits below the pointer**: the loading bar shows clearly under the cursor, above it near the window's bottom edge, and lists no longer cut it off. Clicking a row while its card loads cancels the card, and clicking closes an open one.
- **Subagent reports in the chat**: a report a subagent hands back shows in the chat that started it, in full, with an Open button for the subagent. A setting starts them folded. Long reports stay whole when a chat reloads.
- **Every tool call opens on a click**: clicking any tool row shows the whole call, every input in full and then the output. Also for rows a mod draws.
- **Claude chat 0.42.0**: the above.

## 0.2.76 · 2026-11-21

- **Hover cards wait a moment**: a card opens after 0.6 s, with a thin bar under the pointer that fills while it waits. Moving away before it fills opens nothing, so passing over a list no longer pops a card for every row. Once one is open, the next row's opens at once.
- **Claude chat 0.41.1**: each account's pause and stop can be turned off, or on when the shared setting is off.

## 0.2.75 · 2026-11-21

- **Side panel lists show everything**: Claude chat's Mentioned, Subagents, Bookmarks and Plans sections list every row and scroll inside themselves past about eight rows, where they cut to "N earlier". Plugin pages can cap a scroll's height the same way.
- **The message box stops growing**: past 12 lines it scrolls inside, with the wheel and with the caret.
- **Copy buttons go back**: "Copied" turns back into the copy icon after 2 seconds.
- **Subagent tabs show what was sent**: a message the chat's Claude sends a subagent shows in its tab as it's sent, and one you type there shows as on its way until it arrives. The subagent's final report reads in full.
- **Tool rows open on a click**: clicking a tool call's row opens it, with the whole input, and hovering a cut summary shows all of it. In chats and subagent tabs.
- **Pause and stop per account**: with more than one Claude account, each can have its own pause and stop percentages in Claude chat's settings.
- **New backgrounds**: Black and white, Ocean, Meadow and Dusk pixels, Pixel blocks, Ordered dither, Grainy gradient and Grainy lagoon. Moire is gone, and a chat that used it shows the plain ground.
- **Claude chat 0.41.0**: the above.

## 0.2.74 · 2026-11-21

- **Issues know which chat worked on them**: an issue a Claude chat touches records that chat's session again, so each turn's commits and changed files are linked to it.
- **`wings performance` says what redraws the whole window**: it lists each place that did, with how often, next to the frames and renders.

## 0.2.73 · 2026-11-21

- **A working chat stays light**: a chat's status changing, on every tool call while Claude works, redraws the sidebar and tab strip and no longer rebuilds the chat page. Sidebar lists that change redraw only the sidebar.

## 0.2.72 · 2026-11-21

- **Lighter typing in Claude chat**: a key that changes nothing else on the page no longer rebuilds the chat. The plugin's CPU while you type drops from about a fifth of a core to almost nothing.
- **Quotes copy cleanly**: the bar beside a quote is drawn as a border, so selecting a quote copies only its words. In Claude chat, Tasks and PR tracker.
- **Counters fit their line**: "Thinking · 12s" no longer wraps or leaves a gap as the count grows.
- **Quieter in the background**: Wings looks for running agents less often while it's behind other apps and none is working, and reads your home folder only when it changes. Pixel backgrounds cost less per step.
- **Claude chat 0.40.0, Tasks 0.28.2, PR tracker 0.33.1**: the above.

## 0.2.71 · 2026-11-21

- **Typing stays light in real chats**: a page that answers a key late, as a busy chat does, no longer redraws the page for it, and a panel floating near the message box no longer slows typing. In a chat with a task running, a key costs 2 ms instead of 9.
- **Counters don't redraw the page**: a running task's or subagent's "Running · 12s" ticks on its own, where it redrew the whole chat each second.
- **The session panel keeps its edge**: in a narrow tab it ends above the message box, and when it's taller than the room it has, it keeps its border and scrolls inside. It stands off the page with the dialogs' fill and shadow.
- **Claude chat 0.39.0**: the above.

## 0.2.70 · 2026-11-20

- **Typing stays light everywhere**: a key in any text field, the chat's message box, a plugin page's filter or the command palette, now redraws the field and not the part of the window around it. In a long chat a key at typing pace went from about 14 ms to 2.5 ms.
- **Stop near the limit works**: the setting can now stop a chat's turn without a click.
- **Usage**: opening a chat's usage view refreshes its side panel and Wings' sidebar with the same numbers.
- **Claude chat settings** show previews of each choice and are laid out like Wings' own Settings, with lines between rows. Plugin pages can group rows that way too.
- **Seven new backgrounds**: Topography, Flow lines, Grid, Dot matrix, Silk, Cells and Moire.
- **Claude chat 0.38.0**: the above.

## 0.2.69 · 2026-11-20

- **Usage in the sidebar stays current with less asking**: Claude chat passes on the usage Claude Code reports with its replies, in the background too, and Wings skips its own once-a-minute check for an account a chat just reported. The plan limit's note reads the same numbers.
- **An approval shows as what you allowed**: Allow and retry shows a check and the command, not the long message auto mode needs (Claude chat 0.36.1).
- **Claude chat 0.37.0**: the above.

## 0.2.68 · 2026-11-20

- **Past sessions show their first message again** under sessions Wings named, like the ones run from Claude chat.
- **Typing in a long chat does a little less work**: each character's width is measured once instead of on every redraw.
- **Pausing near the plan limit works in chats**: Wings now reads the usage of each chat's account, and Claude hears the note with every tool call, in subagents too. Before, a Wings with only chats open had no usage numbers, so the note never came.
- **Stop the chat's turn near the limit**: a new setting in Claude chat's settings (off by default) stops Claude's turn as the Stop button does once your 5-hour or weekly usage passes the share you pick, and again when the limit is used up. The pause note's share is yours to pick too, from 70% to 100%.
- **Messages you send a subagent stay in its view**, also after it loads again, and ones still on their way show at the end.
- **Claude chat 0.36.0**: no Open in terminal button, and the above.

## 0.2.67 · 2026-11-20

- **Typing in a long chat is light**: a long page lays out only the messages on screen, so a key in a 120-message chat lays out 9 of them, not all. Any plugin page with a long list gets it.
- **A performance readout**: "Performance Readout" in the command palette shows Wings' CPU, frames per second and what redraws. Agents read the same with the `performance` tool or `wings performance`.
- **Claude Code plugins show more**: notifications, rows placed in the conversation, progress bars and fields that update as you type. A plugin's command typed while Claude works says it runs when Claude finishes.
- **Claude chat (0.35.0)**: the side panel folds into a pill with the project, branch and changes; built-in commands like /usage and /plugins come from one list, and a plugin's command of the same name goes to the plugin; diffs in a sidebar are one column; a subagent woken again shows running.
- **Fixed**: a refused plugin call is now written to the plugins' log.

## 0.2.66 · 2026-11-20

- **Plugin panes load**: a Claude Code plugin's pane, like the feedback plugin's inbox from /feedback-inbox, opens in the sidebar with all of it. A large pane was refused on its way there and stayed on its loading mark. Closing the pane in Wings closes it in Claude Code too (Claude chat 0.34.0).

## 0.2.65 · 2026-11-20

- **Spinners cost nothing while Claude works**: they turn in macOS's own animation layer over the window, so a working chat no longer redraws the window 30 times a second for them. Under a menu or dialog they turn as before.
- **Typing in a chat draws less**: a key draws the conversation once, not twice, when the chat only echoes what you typed.
- **Tab picks a suggestion**: with / commands, @ mentions or # issues listed under the message box, Tab takes the highlighted one instead of typing a tab.
- **Up brings queued messages back**: messages typed while Claude works come back into the box to edit, as in Claude Code (Claude chat 0.33.1).
- **Issues**: Claude names an issue's fields right on its first try (Issues 0.28.1).

## 0.2.64 · 2026-11-20

- **Cheaper frames in a busy window**: Wings moves to GPUI 0.3.13, which no longer re-sorts every button and field on screen in each frame. A long chat at work draws a frame in about half the time.

## 0.2.63 · 2026-11-20

- **Fewer redraws while idle**: Claude chat's session panel turns its spinners without redrawing itself, a plugin sending the same badge, status or sidebar rows again no longer redraws the window, and the glow behind an empty chat moves 10 times a second instead of 30.
- **Verbose follows your list**: Thinking is back in Claude chat's What Verbose opens and now applies in Verbose, and notes from Claude Code (hook output, saved memories) can start open or shut too.

## 0.2.62 · 2026-11-20

- **Far less power while idle**: a spinning status dot anywhere no longer rebuilds the sidebar, title bar and main column 30 times a second. Wings sat at about a third of a CPU core with nothing happening.
- **Backgrounds fill the chat**: the GPU background was drawn upside down, which left a strip at the bottom of the chat and showed it faintly behind the title bar.
- **View modes in Settings**: Claude chat's Output setting is now Normal, Thinking or Verbose, the same switch as the chat's header and Ctrl-O. "What Verbose opens" picks which kinds of output Verbose shows open.
- **Claude Code's version in the top bar**: a quiet pill shows the version, and turns into an Update button when a newer one is out.
- **Queued checks say so**: a check waiting to start reads "queued", not "running", and the side panel names each one and how long it has waited.
- **A smaller pull request section**: hidden when the branch has no pull request, with a Create PR button beside the branch button instead.
- **Fixed**: picking a menu option that hangs below the Settings window closed Settings.

## 0.2.61 · 2026-11-20

- **A working chat costs far less power**: its spinners, working dots and "Working…" line move in a layer of their own, so they no longer redraw the whole conversation 30 times a second. While Claude worked, that kept Wings at about a full CPU core.
- **Backgrounds drawn under the window**: Pixel drift and the gradients draw in a GPU layer beneath Wings, so a step no longer redraws the window. Three new pixel backgrounds: Pixel rain, Checker shimmer and Embers.
- **The plan as a document**: every plan Claude proposes stays open as a page after you approve or reject it, from the side panel or the plan card. Comment on any part, and the comments go back to Claude.
- **Search and bookmarks in a chat**: Cmd-Shift-F finds text in the conversation and jumps between matches. Bookmark any message and jump back from the side panel, also after a restart. A Normal, Thinking or Verbose view switch sits in the header (Ctrl-O cycles it).
- **More @ mentions**: folders, line ranges like `@src/cart.ts#L10-20`, and open terminals, whose recent output goes along with your message once you allow Claude chat to read terminal output.
- **Pull request in the side panel**: the chat's branch shows its pull request with review and checks, and buttons to open it, see why checks fail, merge it (after you confirm), or ask Claude to create one.
- **Allow what auto mode blocked**: a blocked action has "Allow and retry", and the side panel lists what was recently blocked.
- **Questions one at a time**: when Claude asks several, the card steps through them, and Enter in "Something else" moves on or sends. Long questions wrap.
- **Claude Code's version and updates**: Claude chat's settings show the version you run, whether a newer one is out, and an Update Claude Code button.
- **Fixed**: the Side by side button on diffs did nothing, a background change was sometimes lost while Claude was answering, and numbered lists in a plan all read "1.".

## 0.2.60 · 2026-11-20

- **Gradient backgrounds**: Claude chat's Background setting adds five softly moving gradients (Halo, Pensive, Mint, Interstella, Nighty night), drawn by real GPU shaders. Like Pixel drift they move only while Wings is in front and stand still under Reduce motion.
- **Comment on the change**: Review changes in Claude chat's side panel opens everything changed, against the default branch or another local branch. A + on any line starts a comment, and your comments go to Claude with your next message.
- **Side panel sections fold**, and stay folded after a restart, in the chat and in Wings' sidebar.
- **Usage at a glance**: the status line counts tokens while Claude works, each subagent shows its tool calls, each reply says how long it took and how many tokens it used (and its cost on an API key), and the panel shows how long the prompt cache stays warm.
- **Wait out a usage limit**: when a limit stops Claude, a card says when it resets and can continue the task then.
- **Rename a chat** from its header, or let Claude Code suggest a name. Each chat's state follows Claude Code's own summary of the turn.
- **Notes Claude Code sends**: an action auto mode blocked, a hook that failed or stopped Claude, memories saved, missing attachments, and a warning when the disk was too full to save the conversation.

## 0.2.59 · 2026-11-20

- **Pixel drift**: a Background setting in Claude chat puts a dim, slowly moving pixel pattern behind the whole chat. It moves only while Wings is in front and stands still under Reduce motion, and a step redraws the pattern alone, not the conversation.
- **Start a chat in a worktree**: a Worktree button beside the branch button makes a worktree of the project for the chat's first message, listed under the project like the ones Wings makes.
- **Run a schedule in Claude chat**: a Claude schedule can open its run as a chat tab that starts with the prompt, instead of a terminal. If the chat can't open, it runs in a terminal and the run says why.
- **# finds an issue**: typing # in Claude chat's message box lists the project's issues and the repo's open GitHub issues, and a pick puts its key or number in.
- **Plugins can call programs on this computer**: a plugin may ask for http addresses on this Mac with a port, which the approval dialog lists apart from web addresses. A plain address only reads; each write is its own entry in the dialog. Tokens never go there, and no redirect is followed.
- **Dialogs keep the keyboard**: Tab and Shift-Tab stay inside an open dialog, and closing it gives the keyboard back to what had it. Escape closes every dialog the same way.
- **Fewer notifications from Claude chat**: only when Claude asks for permission or a question waits for you, not after every turn or finished subagent.
- **Mentioned issues follow their status** in Claude chat's side panel, and a long tool row from a Claude Code plugin is cut short at the conversation's edge.

## 0.2.58 · 2026-11-20

- **A new Claude chat opens in the middle of the tab**, with "What should Claude do?" over a soft glow that drifts slowly. It stands still under Reduce motion and while Wings is in the background.
- **Edit and Write requests show a real diff** before you allow them: the lines around the change with their numbers, colours, and a button that opens it in the diff viewer. A new file reads as all added.
- **Side by side diffs in Claude chat**, for edit requests and finished edits, with a button on the card to switch between one column and two.
- **Switch branches from the message box**: the branch button finds local and remote branches as you type and switches to the one you pick. Git's own message shows when it refuses.
- **Stop with a message queued stops the turn and runs your message next**, as Claude Code does. With nothing queued it just stops.
- **Agents keep their place in the sidebar** when you click one, instead of jumping to the top.
- **Long file names stay on one line** in the Edited files card, and the folder before them is cut short first.
- **Claude chat says when changing effort starts costing a fresh prompt cache**, which Claude Code reports when the server stops taking effort with each message.
- **Escape in a dialog closes only the dialog**: in Settings and the sidebar's remove dialog it also reached the terminal under it.

## 0.2.57 · 2026-11-19

- **Remote Control is on in every new Claude chat**, with a setting in Claude chat's settings to leave it off.
- **The prompt rail glides** from one prompt to the next as you scroll, instead of jumping.
- **No square corners behind rounded cards**: a plugin page in a tab or sidebar card, and a terminal's bottom corners, follow the card's curve.
- **Pictures and the right-click menu work in a subagent's pane**, and a closed subagent tab still names its model.
- **Menus, lists and cards open where there's room**: they flip above their button near the window's foot, stay inside the window, close the same way on Escape or a press outside, and give the keyboard back. Page menus move with the arrow keys and pick with Enter.
- **Plugins get list rows, sections and dialog actions from Wings**, laid out on one edge with the actions in one order, so pages stop drifting apart. Claude chat's subagents, background tasks, mentions, folders and permission dialogs use them.

## 0.2.56 · 2026-11-19

- **Claude chat's account button stays in its header after Wings updates or restarts**, for a chat that goes on with the Claude Code it ran before.
- **A wrapped line in a code block goes on under its indent**, not at the block's left edge, and a copy keeps each line's indent.
- **Inline code reads as a chip**: a rounded background a little shorter than the line, so code on lines one under the other keeps apart.

## 0.2.55 · 2026-11-19

- **Remote Control in Claude chat**: /remote-control or the button by the model menu turns it on, and its menu opens the session on claude.ai, copies the link or turns it off.
- **Select text across paragraphs and messages** in plugin pages by dragging, and select inside code blocks. Cmd-C copies it all.
- **The session panel is back in the chat** by default. A Session panel setting moves it to Wings' right sidebar, which now shows your usage as soon as you switch accounts, before your first message.
- **Claude chat looks more like the rest of Wings**: one width for the usage meters, rows and headings on one edge, buttons instead of plain-text actions in dialogs, aligned status pills and columns in the plugins, MCP, hooks and permissions dialogs, and a cleaner rewind dialog.
- **Clearer words in Claude chat**: "Running" while calls still run, failed background tasks counted as failed, model names instead of ids, and a one-line message when Claude Code stops.
- **Dialogs keep a margin from the window's edges**, and a large picture fits its dialog.
- **Page menus with no room below open upward**, and the right sidebar's header lines up with the project bar.

## 0.2.54 · 2026-11-19

- **Claude chat's account sits in its header**: a profile button names the account the chat runs under, and its menu checks it and lets you pick another.
- **Claude chat's side panel is a Wings sidebar** on the right, beside Changes and the others, so the conversation has the whole tab. It follows the chat in front.
- **Past sessions in Claude chat opens Wings' own Past sessions**, with search, all projects and running sessions. Resume there goes on in the chat.
- **Open in terminal swaps the chat tab for a terminal** instead of leaving an empty chat behind.
- **New chat, resume and fork open in a new tab while the chat is busy**, so a running turn keeps going.
- **The chat's header shows its state** with the same dot as a terminal pane's, and the folder and branch after the title. A long title is cut short instead of running under the buttons.
- **Shortcuts in Claude chat**: ⇧⌘N new chat, ⌘Y past sessions, ⌥⌘B the session sidebar, ⌥⌘T open in terminal. ⌘+, ⌘− and ⌘0 size the chat's text.
- **Edited files open in the diff viewer** from a turn's Edited card, **memory and settings files open in your editor**, and **pull requests open in Wings' pull request tab**.
- **Other agents can find and message a Claude chat** through Wings' session tools, as they can a terminal's.
- **Clicks in a plugin page go ahead of work it has queued**, and are no longer dropped while Claude streams.

## 0.2.53 · 2026-11-19

- **Start a Claude chat under another Claude account.** The message box has an account menu when you have more than one. In a new chat it restarts under the account you pick, and in a chat with messages it opens a new chat beside it.
- **Mod panes open in their own sidebar**, full height, instead of squeezed into Claude chat's side panel, which now lists them with Open. A pane a mod opens, like Feedback, shows there on its own.
- **Mod rows stay inside the conversation.** A long tool call row from a mod is cut short at the edge, and a mod's buttons wrap onto a new line instead of running over each other.
- **Claude chat's side panel scrolls** when it is taller than the window.
- **The Changes sidebar follows the chat on screen**, so it shows the project the chat works in, not the last terminal's. The commit graph, pull requests and sprint pages follow it too.
- **More shows on a queued message only when it is cut off.**
- **View changes works when Claude edits the same file more than once in a turn.**
- **The Usage dialog keeps showing your usage credits** after they turn off at the monthly limit.

## 0.2.52 · 2026-11-19

- **Claude Code mods can restyle Claude chat**: a tool call's row (with its line under the result), your messages and Claude's, and the line that shows what Claude is doing.
- **Right-click in Claude chat opens a menu**: copy or open a link, copy a code block, and the rows your mods add, like "Summarize this page", which can fill the message box for you.
- **Select text in plugin pages** by dragging (double-click takes a word) and copy it with Cmd-C or from Claude chat's right-click menu.
- **A mod's theme colours Claude chat**: its text, surfaces, accents and a still backdrop.
- **Mods can add to Claude's questions and restyle a folded run of tool calls** ("Ran 2 commands").
- **The MCP servers dialog is easier to read.** Each server shows its status as a badge, and its tool count opens to list the tools with what each does. Servers that need a sign-in fold into one line when there are many.
- **The Usage dialog is easier to scan**: each limit stands apart, tips show as cards, skills, plugins, MCP servers and agents sit under their own headings, and the session's totals are grouped.

## 0.2.51 · 2026-11-19

- **Claude chat shows your Claude Code mods**, as Claude Code Desktop does: a plugin's status line and toasts over the message box, its log lines in the conversation, what it adds to the hint line and mode labels under the message box, and the panes it opens in the side panel, with buttons, text fields and dropdowns that work.
- **Tabs come back after you approve a plugin update.** When an update asks for more access, the plugin's tabs close until you approve it, and now reopen once you do.
- **Claude chat's Mentioned list only has the pull requests and issues you and Claude wrote**, not ones a command printed while looking at another project.

## 0.2.50 · 2026-11-19

- **Claude chat lists the pull requests and issues a conversation mentions** in its side panel, newest first. Hover one for a card with its title, status, author, branch, checks and review, and click a pull request to open it in the browser. Issues come from Wings Issues, GitHub pull requests from `gh` and Azure DevOps ones from `az`, so Wings asks you to approve that access once.
- **A large picture in Claude chat fits its viewer** instead of being cut off when a sidebar is open.

## 0.2.49 · 2026-11-19

- **Claude chat's prompt rail stops above the message box** instead of running down beside it.
- **A long prompt rail scrolls** rather than squeeze every tick into the window: ticks stay at least 12 points apart.
- **The rail's mark stays on the message you're reading** while older messages load above it.

## 0.2.48 · 2026-11-19

- **Claude chat shows a long session all the way back.** Scroll up and older messages keep loading, where it used to stop at "Older messages aren't shown here". Scroll back down and newer ones return. **Jump to the latest**, over the message box, or sending a message takes you straight to the end.
- **Plugin pages keep your place** when what's above or below the part you're reading changes.

## 0.2.47 · 2026-11-19

- **Claude chat keeps running through a Wings update or restart.** Its Claude Code runs in Wings' terminal server, like your terminals, and the reopened tab picks it back up. Two tabs never run the same session at once: the second one says it's already running elsewhere.
- **Claude can make a worktree through Wings**, for a new branch or one that already exists, like a pull request's. It gets your project's local files and setup command, as a worktree you make yourself does.
- **The setup command in a terminal Claude opens runs only if you let Claude run commands in new tabs.** Otherwise it waits for the next terminal you open there.
- **/plugins, /mcp, /usage, /context and the other commands Claude chat answers itself show in the slash menu**, and commands that start with what you typed come first.

## 0.2.46 · 2026-11-19

- **Text in narrow pages lines up with their header and message box**, as in the subagent sidebar, instead of running close to the edge.
- **The prompt rail marks the message you're reading**: the one above a line a third down the view, and the last one once you're at the end, where it marked the one before.

## 0.2.45 · 2026-11-19

- **Claude pauses near your plan's limit.** When your 5-hour or weekly usage passes 90%, Claude is told to finish the step it's on and ask you before more work, in every Claude Code session in Wings. Past the limit it's told to stop, since more work is billed as extra usage. Turn it off in Claude chat's settings.
- **Choose what Detailed opens**: runs of tool calls, command output, file reads, edits, search results, web fetches, subagents, thinking and summaries each have a checkbox in Claude chat's settings.
- **Code is highlighted in Claude chat**: code blocks in replies, files Claude reads or writes, and edits.
- **Long code blocks fold** after 20 lines, with "Show N more lines" to open the rest.
- **A file Claude reads shows its content** in the chat, folded like any output.
- The prompt rail leaves a little room before the conversation.

## 0.2.44 · 2026-11-19

- **A new prompt rail in Claude chat**, right against the left of the conversation: a tick for each message you sent, the one in view longer. Hover a tick to see the message and the start of Claude's reply, and click it to jump there.
- **Commands read on one line in Claude chat**, without the long gaps an indented script left in them.

## 0.2.43 · 2026-11-19

- **A Claude chat you open again shows its whole history**, with the messages you sent while Claude was working. Before, a long session showed only its last few messages.
- **The side panel stays open until you press its button.** A click elsewhere in the chat no longer closes it, and the button no longer reopens what that click closed.

## 0.2.42 · 2026-11-19

- **Updating a plugin keeps your sessions.** Its tabs and sidebars reload in place with the new version, and a Claude chat in the middle of a turn keeps going.
- **The Changes sidebar shows every file's diff in one scroll**, with unchanged lines folded until you open them, a picker for uncommitted or branch changes, and a button that opens each file in your editor.
- **The right sidebar holds several pages**, one above the other: Cmd+click a sidebar button to add it below the open one, and drag the line between them.
- **Claude chat:**
  - A rail at the left jumps between the messages you sent.
  - The side panel shows by default, and its header button hides it or shows it at any width.
  - A subagent opens in the right sidebar beside the chat, with a button to pop it out into a tab.
  - Each turn that changed files ends with "Edited N files", with Undo and View changes.
  - File names in Claude's replies open in your editor at the line.
  - The side panel's Changes count matches the Changes sidebar, new files included, and updates as Claude edits.
  - A suggested message taken with Tab comes back when you empty the message box.
- **Folds show what they hold indented under their title**, so a command sits inside "Ran 2 commands" and its output inside the command.

## 0.2.41 · 2026-11-18

- **Subagents open in a tab of their own** in Claude chat, right after the chat's tab: read what the subagent does as it goes, and message it from there. Back to chat stays at the top.
- **Claude chat shows working while Claude works.** The Agents list said idle while Claude thought or ran a command, and in turns a finished background task started.
- **Finished agents and commands show in the conversation** with their time, Open and their summary, and the side panel marks them done. You get a notification when you're in another tab.
- **Claude chat's side panel floats** over the right of the tab instead of pushing the conversation aside. When there's no room it waits behind a header button with a count of what's running.
- **Fork asks first**, and a forked chat says what it came from. Rewind and Fork sit under your message, so they no longer overlap it.
- **A diff from the Changes sidebar opens in the sidebar**, which widens over your panes with a back button. The terminals keep their size.

## 0.2.40 · 2026-11-18

- **Pictures in Claude chat.** Pictures you attach, files Claude reads and screenshots show in the conversation, also in a resumed chat. A click shows one large.
- **Terminals Claude opens from a chat show in its side panel**, live, with Open in a tab and Close, instead of opening out of sight.
- **Links in Claude chat.** An issue key opens that issue in Wings while Issues is on, and a localhost address opens in your browser.
- **More of Claude Code in the chat:** /clear clears the chat, a compaction leaves a divider, retries and API errors show instead of "Working", /rename names the tab, and Claude's thinking folds under its turn. Replies and code blocks have a copy button, and /export, /status, /btw and `/plan <task>` work.
- **Keys and modes:** Esc stops Claude, Up and Down bring back earlier messages, Shift-Tab changes the mode, and fast mode and the output style sit beside the model.
- **Session tools:** fork the chat, or fork from one of your messages; add a folder with /add-dir; move a running command to the background; send a background agent a message; reconnect, sign in to and sign out of MCP servers; and answer an MCP server's questions in a form.
- **Fixed:** under a named Claude account, /permissions and /hooks named `~/.claude/settings.json` as the file they change. They name that account's file now.

## 0.2.39 · 2026-11-18

- **Claude chat works with every Claude Code account.** A session from your work account resumes in a chat instead of failing with "No conversation found": the chat runs Claude Code under the account the session is in, and a new chat under its project's account, as a terminal there does. Its past sessions name the account when it isn't the default.
- **Resume a Claude session in a chat from Past sessions.** The session's menu has "Resume in Claude chat" next to "Resume in this tab", while the Claude chat plugin is on. A plugin view declares it can with `resumes` in its manifest.
- **Claude chat's /hooks, /memory and /permissions can change things.** Add or remove a permission rule, remove a hook, or turn auto memory on or off. Each change shows what it will write, and to which file, before you confirm it.
- **/usage, /cost and /context open as dialogs** over the chat, and the side panel's context and limit rows open them too.

## 0.2.38 · 2026-11-18

- **Rewind in Claude chat.** Each of your messages has a Rewind button with Claude Code's own choices: restore the code, the conversation, or both. It lists the files it writes back before you confirm, and a restored message comes back in the box to edit.
- **Background tasks in Claude chat's side panel**, like a dev server or a test watcher Claude started, each with how long it has run and Stop. A click shows what it printed.
- **Claude chat's message box keeps the keyboard** when Claude Code rebuilds it. Since 0.2.37 it could lose it, and what you typed went nowhere.

## 0.2.37 · 2026-11-18

- **Claude chat looks like part of Wings.** Its tab is named after the session, as a terminal's tab after what runs in it, and its card starts with a slim header like a terminal pane's, with icon buttons in place of the old bar.
- **Claude chat's past sessions open as a sheet** like Past sessions: search them with the words marked, narrow them to today, 7 or 30 days or a branch, and Resume one in the chat.
- **/plugins finds and installs plugins** from your marketplaces in a Discover view, with search and one Install click.
- **A plugin page can't take the keyboard from a terminal you're typing in.** Its dialogs, sheets and fields that focus themselves only take it when it is in the page or its tab already, or right after you clicked or typed in the page.
- **For plugin authors:** a page can show a `Sheet` from the right edge, name its own tab with `wings.setTabTitle`, have a slim `Bar`, mark searched words in a `Text` and show the Claude mark as an `Icon`, and `wings.pastSessions` says how many messages matched. See `plugins/README.md`.

## 0.2.36 · 2026-11-18

- **Claude chat lists your Claude sessions in the sidebar.** A Chats section under each project shows its newest five, and a click continues one in a chat tab. A session a terminal runs is marked running.
- **A side panel next to the chat** shows the folder and branch, what changed (a click opens the Changes sidebar), how full the context is, your 5-hour and weekly limits, and the subagents with their transcripts.
- **The limits are right after a long turn.** They followed only your messages, so a turn that used up the 5-hour limit still showed 67%. A hit limit also shows once instead of twice.
- **A new message box:** attach images with the paperclip, one picker for model and effort, Claude Code's suggested next message in grey that Tab fills in, "Worked for" after each turn, and a "Waiting on 2 subagents" line with Stop.
- **/plugins and /mcp open a dialog** to turn plugins on or off for the chat and MCP servers on or off for the project. **/usage, /cost and /context** open a detailed view, and **/exit** closes the chat.
- **Claude chat settings:** the permission mode new chats start in, Compact or Detailed tool calls, and Small, Default or Large text.
- **Older messages load as you scroll up**, and long tooltips and queued messages show in full.
- **For plugin authors:** a page can show a `Dialog`, scale its text with `textScale`, take Tab in a text box, open a file picker for images with `wings.pickFiles`, and close its own tab with `wings.closeTab`. See `plugins/README.md`.

## 0.2.35 · 2026-11-18

- **Paste images into Claude chat.** Cmd+V puts a screenshot in the message box as a chip, sent with your message.
- **Slash commands and @-files in a list over the message box**, which the arrow keys move through and Enter picks from.
- **Messages you send while Claude works reach it at its next step**, as in a terminal, instead of after the whole turn. Send now has Claude read one at once.
- **Long paths in Claude's replies wrap** instead of running past the edge.
- **Claude chat keeps the model you picked**, hides a skill's text that showed as your message, keeps tool runs folded until you open them, and shows a failed command's error under it.

## 0.2.34 · 2026-11-18

- **Claude chat shows in the sidebar's Agents.** Like a terminal's Claude: working with what it runs, needs you while it asks something, or done. A click goes to its tab.
- **Claude chat starts on your default model and effort**, per model as your Claude Code settings give them, and shows your 5-hour and weekly usage by the context, as a terminal's status line does.
- **For plugin authors:** a tab page can list the agent it runs in the sidebar with `wings.setAgent`. See `plugins/README.md`.

## 0.2.33 · 2026-11-18

- **Agents can add schedules again.** The "Allow this?" question Schedules asks before an agent adds or changes a schedule never showed, so every request timed out. Plugin dialogs now open over the window. Schedules 0.8.1 also tells the agent straight away if Wings can't ask you, instead of making it wait.

## 0.2.32 · 2026-11-18

- **Claude chat's hooks and MCP servers work.** Claude Code in a chat couldn't find programs like node or npx, so its hooks failed and MCP servers didn't connect. Programs a plugin starts now get your shell's PATH.
- **One Stop or Send button in Claude chat's message box.** It's Stop while Claude works and nothing is typed, else Send.

## 0.2.31 · 2026-11-18

- **Claude chat shows what Claude is doing, and for how long.** A line under the conversation says "Running pnpm test · 16s", "Reading checkout.ts" or "Calling wings", and counts up, as Claude Code's own status line does.
- **Smarter permission prompts in Claude chat.** Always allow adds the rule Claude Code suggests, so it stops asking; Deny takes a reason that Claude reads. The card shows the whole command, or the change an edit makes, with hidden characters written out; one too long to show can't be allowed there.
- **Claude's questions and plans get their own cards.** Pick an answer from the options or write your own; approve a plan, approve it and let Claude make edits without asking, or send it back with what to change.
- **Type while Claude works.** What you send waits in a queue above the message box, where Send now gets it to Claude at its next step and × takes it back. Stop clears the queue too.
- **Claude chat tells you when it needs you.** A notification when Claude asks something or finishes a turn, while you're looking at something else.
- **Tool calls drawn by kind.** Edits show their lines added and removed, a written file its lines, a failed command its exit code, and Claude's checklist stays above the message box with what's done.
- **@ mentions files.** Typing @ in the message box lists the project's files that match.
- **Schedules can run once on a date.** Pick "On a date" in the form, or give an agent a date: it runs once at that time, and if Wings was closed then, when Wings next starts.
- **For plugin authors:** a `Text` with `since` ends with how long ago that was and counts it up, without the page sending anything each second.

## 0.2.30 · 2026-11-18

- **Claude chat opens long sessions.** One with a long history stayed on Loading, as it was more than a page may draw: the chat now shows the newest messages that fit, and builds a tool's output only when you open it.
- **Claude chat looks and works more like a chat app.** Your messages are bubbles on the right; Claude's tool calls fold into one line per run, like "Ran 2 commands · Read 3 files"; what Claude Code adds in your name, like a background task's notice, is a quiet line of its own; "Thinking" shimmers while it thinks; new messages rise in. The message box is one rounded box with the model, effort and permission mode in it, how full the context is, and a round send button that turns into Stop. Typing / lists the slash commands.
- **Past sessions in Claude chat.** Sessions lists this project's Claude Code sessions, with a search, and opens one in the tab. New chat starts afresh.
- **Back to a terminal.** Open in terminal goes on with the chat's session in a terminal, once Claude Code in the chat has ended. A Claude terminal's Chat badge won't move a session while Claude is working in it.

## 0.2.29 · 2026-11-18

- **Claude chat (experimental): Claude Code in a chat tab instead of a terminal.** Turn on the Claude chat plugin, then open a chat from the + menu, or click the Chat badge on a Claude terminal to carry its session on in a chat. Replies stream in, tool calls show as cards, permission prompts have Allow and Deny buttons, Enter sends and Shift+Enter starts a new line. A session started with `claude-rtk` goes on with `claude-rtk`.
- **Red messages in plugin pages have a red border.** They had a green one.
- **Long text in plugin pages isn't cut short.** A paragraph stopped at 2,000 characters.
- **For plugin authors:** a plugin can keep a program running and talk to it (`wings.spawn`), close a terminal (`wings.closePane`), keep a scroll area at its end, and send a text box on Enter. See `plugins/README.md`. What a plugin sends a program needs your click or key in its page just before, so a plugin can't answer Claude's permission prompts for you, and it closes a terminal only when you click that terminal's badge.

## 0.2.28 · 2026-11-17

- **Clicking Claude's notification takes you to its pane.** Wings opens on the project, tab and pane of the Claude that sent it.
- **An agent opening a terminal no longer moves you.** The project, tab and pane you're on stay on screen and keep the keys. The terminal opens beside the agent, or as a new tab in its project.

## 0.2.27 · 2026-11-17

- **Notifications come from Wings, and clicking one opens Wings.** They used to go through a script, so macOS showed them as Script Editor's and a click opened Script Editor. The first one asks once whether Wings may send notifications.

## 0.2.26 · 2026-11-16

- **Disk usage's ⋯ menu opens as a menu.** Its Add to Collector, Reveal in Finder and Quick Look showed as loose buttons stacked in the row and ran past the window's edge. They now open in a box under the ⋯, which a pick, a click outside or Escape closes. Plugin pages can use the same menu. Disk usage 0.3.1 needs this Wings.

## 0.2.25 · 2026-11-16

- **A sleeping agent comes back the way you started it.** An agent started through a wrapper script like `claude-rtk` resumed as plain `claude`, without what the wrapper sets. Wings now resumes it through the wrapper. It finds scripts with `claude` in their name that only set variables and end in `exec claude "$@"`. Agents already asleep before this update wake as plain `claude` once.

## 0.2.24 · 2026-11-16

- **Claude Code's `/usage` stops saying "Usage endpoint is rate limited".** Wings asked Anthropic for your usage limits every 5 seconds, which ran into Anthropic's rate limit for both. It now asks once a minute, and after a rate limit it waits as long as Anthropic says.

## 0.2.23 · 2026-11-15

- **A floating terminal resizes from any edge or corner.** Only a hidden square in its top-left corner did before.
- **A menu picks which of an agent's floating terminals shows.** With several in the panel, its header names the one on show. Click it for the others.

## 0.2.22 · 2026-11-13

- **Wings runs no JavaScript.** Plugins run as WebAssembly only, and the JavaScript engine is gone from the app. A plugin that only has a JavaScript build says "Built for JavaScript" in Settings, Plugins and in the sidebar, and needs an update. Sprint board 0.11.0 and Claude accounts 0.4.0 are written in Rust.
- **The HUD's limits are live.** Wings asks Anthropic for each signed-in account's usage every 5 seconds while it's in front, as Claude Code's /usage does, instead of waiting for a session to report. An account whose sign-in has expired keeps the numbers its sessions report.
- **The first launch offers the official plugins.** A new install asks once whether to install them, and each one still asks for your approval.
- **Pull requests can be turned off for one project.** A project's menu has a check for each section a plugin adds under it. With Pull requests off, PR tracker doesn't look the project up at all. Needs PR tracker 0.30.0.
- **The commit graph can show in the Changes sidebar**, beside the files, with a button that opens it in its own window. A narrow sidebar drops the author and then the date. Needs Changes 0.10.0.
- **A plugin's page opens in its own window when it's built to WebAssembly.** The Changes graph window didn't open.
- **A diff that fills the window starts its title right of the window buttons**, not under them.
- **Plugin buttons and text can have a hover text.** Claude accounts gets its tooltips back.
- **A plugin page's toolbar no longer cuts off its buttons.** Too narrow for them, they move to a second line.
- **Without the Issues plugin, the Issues tab says so** and opens Settings on Plugins. The old built-in Issues screen and its `--issues-storage-root` and `--issues-scope` options are gone.

## 0.2.21 · 2026-11-13

- **Every plugin that comes with Wings is written in Rust.** Changes, Work item, Disk usage, Schedules, Issues and PR tracker work as before and run no JavaScript. Needs Changes 0.9.0, Work item 0.12.0, Disk usage 0.3.0, Schedules 0.7.0, Issues 0.27.0 and PR tracker 0.29.0.
- **A plugin page that stops comes back by itself.** A popover, tab or window page that stopped stayed dead, and a sidebar's needed its Reload pressed. Any page now starts again after two seconds, and Reload does it at once.
- **Wings keeps a record of why a plugin stopped**, in `plugins.log` beside its other files.
- **The HUD's limits stay current.** With several Claude sessions open, one that had been idle since your limits were reset kept putting its old numbers back. The HUD now follows the session that answered last.
- **An agent's row in the sidebar opens it** while the one-off terminal is shown. The click did nothing.
- **Schedules asks before an agent starts a ticket.** An agent's start tool made a worktree and opened an agent without asking. It now waits for your Allow in a dialog. An assigned entry has an option to let agents start its tickets without asking.
- **Disk usage moves to the Trash only what you were shown.** Something added to the Collector after you chose Move to Trash stays for the next look.

## 0.2.20 · 2026-11-12

- **Sessions on one Claude login show the same limits.** With the same login in two account folders, like the default one and a named account, the HUD could show an old reading for one of them. Wings now gives every folder signed in to that login the newest limits any of them reported.
- **Session detail is no longer offered.** What it showed is in the HUD, the terminal and Changes.

## 0.2.19 · 2026-11-12

- **Settings, Plugins is easier to read.** Each plugin's row says what it does, and an amber label marks only what needs you: approval, an update, or no native build. No plugin's page is open to begin with. Click a row to open its page and click it again to close it. When a plugin can't be turned on or updated, the reason shows in its row.
- **Claude Code is connected in every account you're signed in to.** Wings connected itself to the default account and to accounts a project uses. An account you only start Claude as from a pane was left out, so its sessions could report no usage limits. Wings now connects those too, on start and from Connect.
- **The HUD says when a session's account isn't connected.** Such a session showed another account's limits as its own. Its strip now shows no limits and says why, and the sidebar names the account of each limit. Needs HUD 0.9.1.
- **Worktrees is written in Rust.** It works as before. Needs Worktrees 0.7.0.

## 0.2.18 · 2026-11-12

- **Terminals look right after a restart.** After Wings restarted or updated, a terminal could show lines its program had already erased, until the program drew again, and some needed closing and reopening. It happened to a terminal whose pane had changed size while it ran, as when a sidebar opened. Wings now redraws each part of a terminal's output at the size the pane had when it was printed. Terminals already open keep the old behaviour until you reopen them, and the top of a very long session can still be off.
- **Plugin updates no longer hit GitHub's limit.** Updating a plugin could say "GitHub's rate limit was hit" although you're signed in with `gh`. Right after a restart Wings could miss your sign-in and stayed signed out until it quit. It now looks for it again.
- **The HUD follows the pane you select.** The HUD sidebar shows the session in the selected pane, and the limits of the account that session runs as come first. Needs HUD 0.8.3.
- **Dev servers is written in Rust.** It works as before. Needs Dev servers 0.5.0.

## 0.2.17 · 2026-11-12

- **Plugins can be written in Rust.** A plugin's background script and its pages can each be a WebAssembly module built from Rust. Wings runs it sandboxed, draws its pages with the same controls, and gives it the same permissions as a TypeScript plugin. It installs from GitHub the same way. This is a first version: a Rust plugin runs with the default time and memory limits, and each of its parts on a thread of its own.
- **Cyclops is the first.** Cyclops 0.9.7 runs its title bar button, its tools for Claude, its sidebar and its popover from Rust. Needs Cyclops 0.9.7.
- **Wings is about 10 MB bigger**, for the WebAssembly engine.

## 0.2.16 · 2026-11-11

- **Plugins no longer stop when the Mac is busy.** A plugin was stopped for good when one of its steps took over a second, even when it spent that second waiting for a busy Mac. Cyclops' sidebar showed "the page ran for too long and was stopped", and Changes said "plugin changes is not running". Only a step that really runs for a second is stopped now.
- **A stopped plugin comes back.** A plugin's background script that stops starts again by itself after 2 seconds, so its badges, tools and actions return without restarting Wings. A sidebar that stopped shows Reload by its error.

## 0.2.15 · 2026-11-10

- **A list row no longer shows twice.** In the native app, a row that changed place in a plugin's list stayed in its old place too, so a Cyclops entry could show twice while the day's total was right. A moved row now shows once. Cyclops needs 0.9.6.

## 0.2.14 · 2026-11-09

- **Disk usage reuses what it already scanned.** Going into a folder, or opening its smaller items, used to scan that folder again from scratch: 20 seconds on several cores for ~/Library. It now answers from the scan you already ran, in under a second, and leaves out what you moved to the Trash since. Needs Disk usage 0.2.2.
- **Scans use about half the CPU.** A scan runs on 4 threads instead of 8, which takes a home folder from about 300% CPU to 170%, for a few seconds more.
- **Wings tools don't wait on each other.** A slow Wings tool call, like a disk scan, held up every other Wings tool in the same Claude session, and could make the session lose its Wings tools. Each call now runs on its own, and each one finds its pane in 0.1 ms instead of 7 ms.

## 0.2.13 · 2026-11-09

- **Plugins use less memory.** A plugin's pages now share one engine, and the plugins that ship with Wings load React once for all their pages, so the installed plugins take about 35 MB instead of 53 MB.
- **Cyclops looks and works like before the switch.** Its project picker can be searched, its Start and End times edit hours and minutes as separate parts, and its entries show their actions in the row. Needs Cyclops 0.9.5.
- **Disk usage no longer spins on /System.** Listing the smaller items of /System, or of the whole disk, used several cores and never finished. It now skips the data volume that the disk already counts, and finishes in a few seconds.

## 0.2.12 · 2026-11-09

- **Agent summaries and session names are back.** Settings, Agents has "Session names and summaries" again: Apple's on-device model, an Ollama model, or off. Each agent in the sidebar shows a line on what its last turn did, and sessions with no title get a short name in Past sessions and the command palette. The choice you made before the switch carries over.
- **Idle agents go to sleep again.** "Put idle agents to sleep" and "Sleep after" are back in Settings, Agents, on after 15 minutes. An idle Claude Code or opencode you aren't looking at ends to free its memory, shows as sleeping in the Agents list, and resumes when you open its tab, also after a restart. One that is working, needs you, has text typed in its prompt or still runs something it started is left alone.
- **Tabs show when a terminal runs something.** A terminal tab with a program running in it, like a dev server, has a green dot after its title, and its tooltip says what runs.

## 0.2.11 · 2026-11-09

- **Older terminal servers clean up after themselves.** After an update brings a new terminal server, the old one keeps the terminals it runs. Once every terminal on it is idle, its shells move to the new server in the same tab with their output kept, idle agents exit and resume their session there, and the old server ends. Settings, General lists the running servers and their terminals, with a Stop button for an older one, and a terminal still on an older server says so in its header.
- **The update dialog says what happens to open terminals.** When an update brings a new terminal server, it says open terminals move over once idle. When the server was started without launchd, it warns that open terminals may stop when Wings restarts.
- **Copy resume command opens the right Claude account.** A session from another account copies with `CLAUDE_CONFIG_DIR` set to that account's folder.
- **Check logs fit the page.** Long lines in a check's log wrap inside the card instead of running past it, and the text lines up after the line numbers. In PR tracker 0.28.4, picking another step shows it loading at once.

## 0.2.10 · 2026-11-09

- **Let terminals read Chrome's data without Full Disk Access.** Wings' terminals now run under a small "Wings Terminals" app, so macOS can keep a grant just for Google Chrome's data, which the Chrome DevTools MCP needs. When a terminal is refused, Wings asks once and opens Privacy & Security, Files & Folders: turn on Google Chrome under Wings Terminals. Terminals started before this update keep running on the old server until they end.
- **Plugin popovers stay open while you type.** Typing in a popover's field, or using a dropdown in it, no longer closes it. A click outside closes it.

## 0.2.9 · 2026-11-09

- **Plugin sidebars follow your project.** A plugin's sidebar or popover switches to the project you switch to, instead of showing the one it opened in.

## 0.2.8 · 2026-11-09

- **Time fields take digits.** In a plugin's time field, like Cyclops' Start and End, type `930` or `0930` and it becomes `09:30`, so you don't type the colon.
- **Tab moves between a plugin page's fields.** Tab and Shift-Tab go to the next and previous field or button, and stay inside a popover.

## 0.2.7 · 2026-11-09

- **Agents come back after a restart.** The sidebar lists the agents that were running before, also in projects you haven't opened yet, and opening one resumes it. Its row says "resuming…" until the agent is back, and "couldn't resume" if it doesn't show.
- **A Claude session you never wrote in starts fresh.** Restoring a pane whose Claude Code session has no conversation yet starts a new `claude` with the same flags, instead of a resume that can't find it.
- **Panes on a drive that mounts late wait for it.** A pane whose folder is on a drive that isn't mounted yet, like an encrypted one, says so and starts in its folder once the drive is there.
- **Terminals can get Full Disk Access.** macOS never asks before it refuses programs in Wings' terminals another app's data, like Chrome's profile that the Chrome DevTools MCP reads. Wings now checks at launch and asks once, and its button opens the Full Disk Access list and shows the terminal server to add. Settings, General has the same button. The terminal server now keeps one path across updates, so the grant lasts. Add it once more after this update.

## 0.2.6 · 2026-11-09

- **Clicking an agent shows its project in the sidebar.** The project list scrolls to the agent's project when you pick an agent in the sidebar, the inbox or the command palette.

## 0.2.5 · 2026-11-09

- **Updates get through when GitHub's download links fail.** Since yesterday those links often answer HTTP 504 for minutes at a time. Wings now fetches the update through GitHub's API instead, so Check for updates and Install keep working.

## 0.2.4 · 2026-11-08

- **See which Claude account a session uses.** Past sessions and the sidebar's Agents list show the account name next to a session from a named account.
- **Resume a session from another account.** Resuming or forking a session in a terminal on a different account copies it over first, so Claude Code finds it. Past sessions still lists it once.

## 0.2.3 · 2026-11-08

- **Tabs reorder by dragging** along the title bar, and keep their order after a restart.
- **Agents come back after a restart.** A tab whose agent is gone resumes its Claude Code or OpenCode session.
- **Closing the window keeps your terminals running**, the same as quitting.
- **Updates look as they did on the desktop.** An update shows in the sidebar and as a toast, and the update dialog shows the download's progress. Checking for app and plugin updates is faster.
- **Diffs are coloured** like the desktop's.
- **Issue pages** cut long linked issue titles inside the properties column, and you edit the title by clicking it.
- **An abandoned Azure DevOps pull request** no longer shows as open or offers Vote.

## 0.2.2 · 2026-11-08

- **Updates install.** The installer took the new version's "ready" signal for a failure and put the old version back.
- **Review comments in pull request diffs.** A diff with review comments opens, with each thread under its line and a reply box.
- **Disk usage's list scrolls** when it holds more files than fit.
- **A one-column diff scrolls down**, not sideways, with the mouse wheel.

## 0.2.1 · 2026-11-08

- **Looks and works as the desktop app did.** The Issues and pull request pages, plugin settings, the project bar's plugin buttons and their menu, the translucent sidebar, and dialogs are back to the desktop's design.
- **Projects reorder by dragging** in the Manual sort, or with Move up and Move down, and keep the order you had.
- **Terminals an agent opens** can go below, beside or floating over it, and hide when you don't need them.
- **A diff docks beside its tab** instead of covering the window.
- **Worktree setup** is back in a project's menu.
- **Agents in every project show after Wings restarts**, not only in the one on screen.

## 0.2.0 · 2026-11-07

- **Wings is now a native Mac app.** It no longer runs in a web view, and its terminals use the Ghostty engine. Your projects, tabs, settings, plugins and saved terminal output come over on the first launch.
- **Terminals keep running when Wings quits or updates.** They run in a background process and are there when Wings opens again. Settings, General turns this off.
- **Images in terminals.** Programs can show SIXEL, iTerm2 and Kitty images.

## 0.1.124 · 2026-11-06

- **Usage limits per Claude Code account.** With more than one account, the HUD keeps each account's limits apart, so it no longer alerts again every time a session of the other account replies. Each terminal's strip shows its own account's limits, and the sidebar lists every account.

## 0.1.123 · 2026-11-06

- **Claude accounts show whether they're signed in.** Plugins get each account's real sign-in from Claude Code, so a logged-out account no longer looks signed in.

## 0.1.122 · 2026-11-06

- **Each Claude Code account keeps its own model.** An account that shares your default setup gets a copy of your settings with its own model kept, so a work seat no longer starts on your personal default model.

## 0.1.121 · 2026-11-06

- **Every Claude Code account gets your setup.** A second account links your default account's settings, plugins, skills and rules, and gets its MCP servers. Turn it off per account in the Claude accounts plugin and the account's own files come back.
- **Start Claude as any account.** Plugins can open a terminal as a chosen account without changing the project's account.

## 0.1.120 · 2026-11-06

- **A Claude Code account per project.** Plugins can set which Claude Code account (a `~/.claude-<name>` folder) a project's new terminals use, so two accounts work side by side. Wings connects to every account in use, and history and session tracking cover all of them. The Claude accounts plugin uses it.

## 0.1.119 · 2026-11-05

- **Terminals in the sidebar.** Each click on Terminal opens a new shell that fills the window and gets its own row above Projects. While it's on screen no tab is selected, and closing (⌘W) closes the terminal, not the tab underneath. Detach one to float it over your tabs: its row stays, and clicking the row brings it back full.

## 0.1.118 · 2026-11-05

- **The quick terminal can fill the window like a tab.** The sidebar's Terminal row opens it in place of the current tab. A button in its header switches between that and the floating panel, keeping the same shell. Going to another tab or project puts it away.

## 0.1.117 · 2026-11-04

- **Scheduled labels stay with their session.** Opening another session in a reused tab clears the previous plugin label, title and resume flags. Sleep, resume and workspace restoration keep the original session's label.
- **Codex shows its live state.** Its Agents row now shows when it is working, waiting for approval or input, or finished, instead of always saying idle. Fast turns and reconnected panes keep the correct state.
- **Correct Codex and Grok Build icons.** Both use their agent marks in panes and Settings, Agents.

## 0.1.116 · 2026-11-04

- **Tabs use the whole title bar.** Tabs share the strip's width instead of stopping at a fixed size, so titles aren't cut short while space sits empty. With many tabs the strip scrolls sideways.

## 0.1.115 · 2026-11-03

- **Agent icons stay visible.** The Agents list keeps each agent's icon while it's working, needs you, finished or idle. Its state indicator sits next to the status text.
- **OpenCode calls use the right project.** MCP and `wings` commands use the calling session's pane, even when sessions in several projects share one OpenCode service.

## 0.1.114 · 2026-11-02

- **Codex, Cursor CLI and Grok Build panes are recognised.** A pane running one of them shows its name and icon, like Claude Code and opencode, and Settings, Agents uses the same icons. Wings doesn't track whether they're working or waiting yet.
- **Worktrees elsewhere on your Mac work again.** Repos found by "Scan this Mac" show which worktrees are merged or have lost their upstream, missing ones can be pruned, and you can remove a worktree there again after the warning. Since 0.1.108 Wings only allowed listing them. Wings still runs only those exact git commands in repos outside your projects.

## 0.1.113 · 2026-11-02

- **Agents can add timed schedules.** Ask an agent to run something every day at 09:00 and it adds the schedule itself, with `schedules__add`, and can change one with `schedules__update`. Wings asks you to allow it first in an "Allow this schedule?" dialog, showing the project, timing, agent and prompt. Nothing is saved if you deny it or don't answer within 100 seconds. Renaming one doesn't ask.
- **Open diffs keep up with your changes.** The diff viewer from Changes, Session, an issue's changed files and the PR tracker updates on its own while it's open, every 15 s while Wings is in front, and right away after a commit or checkout for Changes. A Refresh button in its header reloads it now. The selected file stays selected when the list changes.

## 0.1.112 · 2026-11-01

- **The background terminal test is off.** Wings removes the background item that `WINGS_PTYD=1` added under Login Items, Allow in the Background. After an update macOS stopped that host from starting, so terminals stay inside Wings for now.

## 0.1.111 · 2026-11-01

- **No blank window when the terminal host stops.** With `WINGS_PTYD=1`, a terminal host that crashed or was stopped left the Wings window blank. Now its terminals close and Wings keeps working.

## 0.1.110 · 2026-11-01

- **Terminals that keep running when Wings quits, for testing.** Opened with `WINGS_PTYD=1`, Wings runs its terminals in a background process that macOS keeps running, listed under Allow in the Background in Login Items. Quit Wings and they keep going, and they come back when you open it again. Without the variable nothing changes.

## 0.1.109 · 2026-11-01

- **Code in plugin pages keeps its colors.** The first code block after a language loads, like a `.tsx` snippet in a PR comment thread, came out mostly plain, because tokenizing it took longer than shiki's half-second limit while the grammar warmed up.

## 0.1.108 · 2026-10-30

- **A local log.** Wings keeps what it prints, how long each plugin command took, and any crash in `~/Library/Logs/Wings/wings.log`, up to about 4 MB. Nothing leaves your Mac.
- **Fewer background processes.** The PR tracker lists the pull requests of every GitHub project in one call a minute instead of two per project, and reads a pane's PR from that list. Work items are read in one call for all of them.
- **Work items in the sidebar load again.** The Work items section stayed empty with Azure CLI 2.91, whose `az devops invoke` fails on that call.
- **Highlighted code in plugin pages.** Code in a PR comment thread and in plugin Markdown is coloured by language, loaded only when a page shows code. Code that scrolls sideways gets a thin scrollbar.
- **Plugins can load images.** A plugin can fetch an image or other file that isn't text, so the Sprint board shows the pictures in a work item.
- **Plugins keep to what they asked for.** A plugin's commands run only in your projects or a repo open in a pane, and Worktrees still lists the worktrees of repos elsewhere on your Mac. git can't read a file outside that folder, a saved token is sent only to the address the plugin names for it, `gh`, `glab` and `az` only reach their own service, GraphQL calls can only read, and no plugin can change a CLI's own settings or sign it in as someone else. Plugins whose access changed ask you to approve it again.

## 0.1.107 · 2026-10-30

- **Name an assigned entry.** A Schedules "When something is assigned to me" entry takes a name, shown in the list and the sidebar instead of what it does.
- **Terminal in the sidebar.** A Terminal row under Search opens and hides the quick terminal, and shows its shortcut.

## 0.1.106 · 2026-10-30

- **Quick terminal.** ⌃` opens a terminal in your home folder over whatever you're looking at, without picking a project. Press it again to hide it, and the shell keeps running. Move, resize or minimise it, and close it to end the shell. Change the shortcut in Settings, Keyboard, or find Quick Terminal in the command palette.

## 0.1.105 · 2026-10-30

- **Worktrees under their project.** In the sidebar a project's worktrees come right after it, and its Issues, pull requests and schedules after them.

## 0.1.104 · 2026-10-30

- **Highlighted code.** Code in Markdown, the setup command to approve and the install and PATH commands is highlighted, with a copy button.
- **The code a PR comment is about.** In the PR tab, review threads on GitHub, GitLab and Bitbucket show the lines they were written on, like Azure DevOps threads already did. GitHub threads keep their code after it changes.
- **Copy code from plugin pages.** Code in a plugin page's Markdown, like an issue's description or a PR comment, has a copy button.

## 0.1.103 · 2026-10-30

- **Deleting a worktree is quick.** Delete worktree in the sidebar finishes at once instead of hanging for 15 seconds or more on a big `node_modules`. Its files are deleted afterwards.
- **Every open pull request in the sidebar.** Settings, PR tracker, "Sidebar lists" can show everyone's open pull requests under a project, not just yours and the ones waiting for your review.
- **Issue details scroll.** On an issue, a properties column taller than the tab scrolls on its own, so its last sessions are reachable without scrolling to the end of the activity.
- **Pick which pull requests notify you.** "Notify me about" is Off, Only when I'm asked to review (also when you're added to one that's already open), or Every new pull request. Background checks run every 5 minutes by default.

## 0.1.102 · 2026-10-30

- **Close a floating terminal.** A terminal floating over its agent has a Close button, on the panel and on its minimised bar.
- **Summaries while an agent works.** A session on a long turn, like a scheduled one, gets a new one-line summary in the Agents list every two minutes, not only when the turn ends.
- **Usage limits keep up.** The HUD reads your 5-hour and weekly limits every 5 seconds while Wings is in front, not once a minute.

## 0.1.101 · 2026-10-28

- **Notifications you can't miss.** While Wings is in front, a plugin's notification pops up as a toast with its buttons, like Start for a newly assigned ticket, and the Inbox count pulses and takes an accent colour until you read it.
- **Agents can propose a setup command.** An agent asks with `worktree_setup`, and Wings shows you the exact line, the project and who asked. It's saved only when you click Allow. A setup command is plain ASCII, up to 500 characters.
- **Every state in the work item tab.** The state menu lists all of the type's states, as Azure DevOps does, not just the next two.
- **No more agent todo list.** Issues drops `tasks__todo`, its card over the pane and the Todo tab. Agents wrote the list once and rarely updated it, and the issue's status and log already show progress.

## 0.1.100 · 2026-10-28

- **Delete a worktree from the sidebar.** The X on a worktree now asks: remove it from the sidebar only, or delete the worktree folder too. Its branch goes with it when it's merged, and stays, with a note, when it isn't. A worktree with uncommitted changes needs "Delete anyway".
- **Agents can read another project's issues.** Issues' list and get take a project name or folder path; creating and changing issues stays in the agent's own project.

## 0.1.99 · 2026-10-28

- **Agents can set up worktrees.** The `worktree_setup` tool and `wings worktree-setup` read a project's worktree setup and change the files copied into new worktrees, the same settings as "Worktree setup…". The setup command only you change, since it runs in every new worktree.
- **Worktree setup in Schedules.** An "assigned to me" entry shows and edits its project's worktree files and setup command.
- **Pick where agent terminals open.** Settings, Agents, "Agent terminals open": below the agent, right of it, or floating over it.
- **For plugin authors:** `wings.worktreeSetup` and `wings.setWorktreeSetup`, with `permissions.worktrees`.

## 0.1.98 · 2026-10-28

- **Merged PRs close their issues.** When a PR you track is merged, the Issues issue for it goes to done right away, matched by its PR link or its branch. An issue with only a branch now finds its PR too. Nothing outside Wings is changed.
- **Issues from a worktree go to its project.** An agent working in a worktree files its issues under the main project, where you see them.
- **Schedules opens the issue when it starts a ticket.** Start creates the ticket's Wings issue, or picks up the one that names it, and tells the agent its key.
- **Safer worktree setup.** Local files are never copied through a symlinked folder.
- **Plugins can hear each other.** For Wings' own plugins: `wings.emit` and `wings.onEvent`, with `permissions.events`.

## 0.1.97 · 2026-10-28

- **Worktrees bring your local setup.** A worktree Wings makes gets a copy of the main checkout's gitignored setup: `.claude` rules, agents, skills, hooks and commands, `.mcp.json` and `.env` files. Pick other files, or leave some out with `!`, under "Worktree setup…" in a project's right-click menu. A `.worktreeinclude` in the repo takes precedence.
- **A setup command for new worktrees.** Set one there, like `pnpm install` or a script of your own, and it runs in a new worktree before the agent starts.

## 0.1.96 · 2026-10-28

- **Pick the starting branch from a list.** In a Schedules entry, "Start branches from" lists the project's branches, and still takes one you type.

## 0.1.95 · 2026-10-28

- **Schedules fits each project.** The Schedules page shows the entries of the project you open it in, with All projects for the rest. An entry can ask only about tickets whose title starts with FE, BE or any prefixes you give it.
- **Pick the branch work starts from.** An entry's "Start branches from", like origin/develop, for repos whose default branch isn't where work starts. Agents can change an entry with `schedules__update`, or `wings schedules update` on the command line.
- **Start where you want, and again.** Start asks which project when the ticket's board feeds more than one, and a started ticket can be started again. Tickets in a state the entry doesn't ask about get Start anyway.
- **Agents a plugin started say so.** The Agents list shows a badge like "Schedules" next to an agent a plugin opened.
- **Tidier worktrees in the sidebar.** A worktree shows its branch once, and no longer repeats its project's pull requests and issues.

## 0.1.94 · 2026-10-28

- **See what's assigned to you, and start it.** A Schedules entry "When something is assigned to me" lists your tickets with their state, and you pick which states it asks about. Check now looks right away, and Start works from the list, the Inbox and the notification. A ticket that already has a branch, or a Wings issue in progress, in review or done that names it, counts as started and isn't asked about.
- **Agent terminals are easier to handle.** A terminal an agent opens below it says which agent opened it, and has buttons to hide it, move it beside or below the agent, or float it over the agent as a panel you can drag, resize and shrink to a bar.
- **Plugin tools on the command line.** `wings tools` lists them, and `wings <plugin> <tool> key=value` runs one, like `wings schedules check`.
- **Agents reuse an idle pane in another folder.** An agent's command goes to an idle agent pane of the same project, even one in a different folder, instead of opening a new one.
- **Wings' own plugins can use each other's tools.** For plugin authors: `wings.callTool` with `permissions.callTools`, only between the plugins that ship with Wings.

## 0.1.93 · 2026-10-28

- **Start on what's assigned to you.** In Schedules, add an entry "When something is assigned to me" for a project. Every 5 minutes it checks Azure DevOps, GitHub or GitLab for tickets newly assigned to you, and asks before doing anything. Start makes a worktree on a new branch for the ticket, if there's enough free disk, and opens your agent there in the background.
- **Plugins can make worktrees and open tabs in the background.** For plugin authors: `wings.createWorktree` and `openPane({ focus: false })`.

## 0.1.92 · 2026-10-28

- **Messages between agents queue up.** With "Let agents message each other" off, a message left in an agent's prompt blocked every later one until you pressed Enter or Ctrl+C there. Now they wait in the prompt together and go when you press Enter. Only text you typed yourself still stops a message.

## 0.1.91 · 2026-10-28

- **New versions stay in sight.** When an update is out, the sidebar shows "Update to Wings …" above Settings until you install it, even after you close its notice. Click it to see what's new and install.

## 0.1.90 · 2026-10-28

- **Agents don't pull you away.** When an agent opens a terminal for a command, you stay on the tab and project you're in. Its terminal starts in the background, below the agent or in its own tab, and is there when you go look.

## 0.1.89 · 2026-10-28

- **Agents take messages and go to sleep again.** Wings took the terminal's own answers to Claude Code starting up for text you had typed and not sent. So every agent looked busy with a draft: it never went to sleep, and other agents couldn't message it.
- **Git status shows for every project.** The sidebar could leave a project without its branch status until you opened it. It shows for all of them from the start now.

## 0.1.88 · 2026-10-28

- **An agent's commands run below it.** When an agent runs a build or tests in a terminal, it opens as a split below the agent's pane instead of a new tab, and your typing stays with the agent. A chip on the agent's pane, like "1 terminal", hides and shows them. They keep running while hidden, and a new command shows them again. A dev server the agent opens for you still gets its own tab.
- **PR news reaches the agent.** The PR tracker can tell the agent working on a PR's branch when its checks fail, someone leaves a review comment, or it gets merge conflicts. It checks those PRs every 2 minutes, also while Wings is in the background. Turn it on in the PR tracker's settings.

## 0.1.87 · 2026-10-28

- **Agents can message each other.** An agent can send a message to the agent in another pane, for example to hand it a task, and then wait for it to finish its turn. Plugins can do the same. Wings presses Enter for them only if you turn on "Let agents message each other" in Settings > Agents. Otherwise the message waits in that agent's prompt for you.
- **Fewer leftover tabs.** When an agent runs a command in a tab, its next command goes to the same tab once nothing runs there, instead of opening another one. Agents can also close the tabs they opened. Those tabs show a small agent mark, and agents can't close yours.
- **Schedules.** A new plugin starts an agent with a prompt by itself, every few hours or at a set time on the days you pick. Install it from Settings > Plugins. Wings has to be running, and the run opens in front of you.

## 0.1.86 · 2026-10-28

- **The coding agents list loads.** Settings > Agents showed "Command harnesses_status not allowed by ACL" instead of your agents. It lists them now.
- **Update notes read properly.** The update dialog showed `**` and backticks around words. It shows bold text and code now.

## 0.1.85 · 2026-10-28

- **See which coding agents you have.** Settings > Agents lists Claude Code, Codex, Cursor CLI, Grok Build and OpenCode, with each one's version and whether you're signed in. Install puts the vendor's install command in a new tab for you to run, and Sign in starts the login there. Cursor CLI shows as installed only: Wings doesn't check its sign-in yet.

## 0.1.84 · 2026-10-28

- **Diffs open beside your work.** A diff from the PR tab, a pane badge or the session panel opens in a split to the right of that tab, so the PR page or the terminal stays in view. Drag the edge to resize it. The expand button fills the window with it, as before, and the button there docks it back. The diff only shows on the tab you opened it from.

## 0.1.83 · 2026-10-27

- **The running dot shows for scripts too.** A tab running a shell script or a wrapped command, like `( … ) | tee`, looked idle. It shows the green dot now.

## 0.1.82 · 2026-10-27

- **Claude hears when a tab finishes.** When Claude starts a command in a new tab, it gets a `wings wait` command that returns once the command ends, with the end of its output. It no longer has to keep checking the tab.

## 0.1.81 · 2026-10-27

- **Long commands open in a tab.** Claude now starts dev servers, watchers and long builds or test runs in a new Wings tab instead of in the background, so you can watch and stop them. Quick commands still run in place.

## 0.1.80 · 2026-10-27

- **Plugins wait for you in Settings.** Settings, Plugins lists every plugin from the Wings repo that you haven't installed under Available, each with an Install button. When a new one comes out, Wings tells you once.

## 0.1.79 · 2026-10-27

- **Settings opens from the menu again.** Wings > Settings… and Cmd+, did nothing. They open Settings now.
- **Disk usage with no project.** With no project open, the + menu and the command palette offer Disk usage as a tab. The tab closes once you add a project.

## 0.1.78 · 2026-10-23

- **Tabs show what's running.** A terminal tab gets a pulsing green dot after its title while one of its panes runs a program, like a dev server or a build, instead of sitting at the prompt. Hover the tab to see which programs.

## 0.1.77 · 2026-10-23

- **Issues close when their pull request merges.** An issue in progress or in review with a linked GitHub or Azure DevOps pull request moves to Done once the PR is merged, with a note saying so. One with open child issues stays open, and a PR closed without merging only leaves a note. Issues asks to be approved again, since it now reads PR states with `gh` and `az`.
- **Issues in review get settled.** While a session's issue is in review, each message you send reminds the agent to set it Done if you say it works, or back to In progress if you report a problem. Plugins can answer each message with the `UserPromptSubmit` hook.
- **Fewer summaries.** A turn under 15 seconds no longer runs the on-device model for a summary.

## 0.1.76 · 2026-10-23

- **Plugins find gh and az after a slow start.** When your shell took too long to start as Wings opened, as it can right after the Mac starts, Wings missed programs installed with Homebrew until it was restarted. It now tries again, so Try again works.

## 0.1.75 · 2026-10-22

- **No stray text after a restart.** A restored terminal no longer types the answers to the old program's terminal queries into the new shell's prompt.
- **Project sorting opens again.** The sort button in the Projects header crashed the app.
- **Sort issues from the sidebar.** The Issues section under a project has a sort button on its header, with the same orders as its setting. Plugins can offer orders for their own sections with `sorts` and `wings.onSectionSort`.

## 0.1.74 · 2026-10-22

- **Terminals keep their output across restarts.** When Wings quits, each pane saves what it showed, and shows it again above a fresh prompt when Wings starts. Closed panes' output is deleted at the next start.

## 0.1.73 · 2026-10-22

- **Sort, pin and fold projects.** A menu in the Projects header sorts projects by hand, by when they were added, by when you last worked on them, or by name. Pin a project from its right-click menu to keep it on top. Projects you haven't worked on for 3 days, with no agent running, fold into a collapsed Older group at the bottom.
- **Shorter project rows.** Each project in the sidebar takes less height.

## 0.1.72 · 2026-10-22

- **No stray Wings in Claude Code's settings.** A copy of Wings from a build folder that had added itself to Claude Code's status line and hooks is now taken out when Wings connects, instead of being kept beside the app. Once the build folder was cleaned, it left the status line without input and made every session start report a hook error.

## 0.1.71 · 2026-10-22

- **Disk usage counts clones once.** Files that share their blocks as APFS clones count once, the way DaisyDisk counts them, so 78 copies Chrome keeps of itself show as 2.4 GB instead of 118 GB and a scan no longer adds up to more than the disk holds.
- **Scans don't download cloud files.** A scan never makes macOS download what an iCloud Drive or other cloud folder holds.
- **Releases clean up after themselves.** Building a release clears the debug build, and publishing clears the release build, which together had grown to 40 GB.

## 0.1.70 · 2026-10-22

- **Disk usage.** A new plugin shows what takes the space on your disks as a map you click into, like DaisyDisk: your disks, a fast scan of a disk or folder, what is in each folder, the hidden space, and a Collector that moves what you pick to the Trash. Claude can scan with its `disk__*` tools and fill the Collector for you to review.
- **Plugins can scan disks.** `wings.diskUsage`, `wings.diskFind` and `wings.disks`, behind the new `diskUsage` permission, walk folders in Wings on several threads.
- **Worktrees sees every project.** It lists the worktrees of every project in the sidebar, not only those with a terminal open, and Scan this Mac finds repos with worktrees anywhere on your disks.
- **Child issues sit under their epic.** A project's Issues in the sidebar show each epic's or feature's children indented under it.

## 0.1.69 · 2026-10-22

- **Agents can open a tab in any folder.** `open_pane` takes a folder outside your Wings projects and opens it as a tab in the calling pane's project. Plugin panes still stay inside their own project.

## 0.1.68 · 2026-10-21

- **Agents read only the part of a past session they need.** `read_session` takes a query and returns the messages that match, each with the one before and after, instead of paging through the whole session.

## 0.1.67 · 2026-10-21

- **Journal notes land on the right issue.** A turn's changed files and commits go to the issue the agent worked on in that turn, even one it closed or hadn't started, and a task wins over its epic. Needs the journal plugin 0.3.2.
- **The journal stays pointed at the installed app.** A build run from the repo no longer takes over where the journal sends its notes, and the app puts back an entry a build already changed.

## 0.1.66 · 2026-10-20

- **Issues shows who wrote what.** An agent's entries all carry its session's current name, even after Claude Code restarts it under another one. Click the name to go to that session's pane, or to resume it when it isn't running. Resume never starts a running session twice. Entries the journal writes say so.
- **Summaries leave out image markers.** A summary no longer repeats `[Image #4]` from a prompt with a pasted image.

## 0.1.65 · 2026-10-20

- **Running agents show their session title again.** The sidebar showed the name Claude Code makes from the folder, like `wings-ff`, instead of the session's title. The title comes first now, and a generated name is only used when there is neither.

## 0.1.64 · 2026-10-20

- **Better generated names.** An agent Claude Code named after its folder, like `wings-b3`, now gets a name from its work. A short first prompt is read together with the next ones, and a session with almost nothing in it keeps showing its first prompt instead of a guessed name.

## 0.1.63 · 2026-10-20

- **Sessions get names and summaries from a local model.** Sessions with no title get a short name in the sidebar, History and Issues, and each agent gets a one-line summary of its last turn under its name. Settings › Agents picks the model: Apple's on-device model (the default), an Ollama model, or off. Nothing leaves your Mac.
- **The Session sidebar works for OpenCode.** An OpenCode pane shows its model, tokens and cost, what it is doing, the files it edited and its recent tool calls. Plugins read it with `wings.agentActivity`.
- **Only the installed app connects the agents.** A Wings binary started from a build folder no longer writes itself into Claude Code's or OpenCode's config.

## 0.1.62 · 2026-10-20

- **Past OpenCode sessions are in History.** They list next to Claude Code's with the agent's icon, search by what was said in them, and Resume runs `opencode --session`. The first load runs in the background and fills in as it goes. `search_history` and `read_session` cover them too.

## 0.1.61 · 2026-10-20

- **Agents' change journals reach Issues.** `wings journal` is the sink a change journal runs at the end of each turn, and Wings sets itself up as that sink while Claude Code or OpenCode is connected. A sink you set up yourself is left alone.
- **Issues keeps a Files changed list.** Each turn's files land on the session's open issue as one row per file with its newest description, on the issue page and in `tasks__get`, and the turn's commits are linked. The log stays for people and decisions.
- **Session start points at stale work.** Issues mentions open issues unchanged for 3 days or more, and a finished todo whose issue is still open. It never changes a status itself.

## 0.1.60 · 2026-10-20

- **Plugin tools work the same in OpenCode as in Claude Code.** A tool call from an OpenCode pane now carries its session, so `tasks__todo` and the Issues tools record OpenCode sessions instead of failing with "no Claude session yet". Plugins see each pane's session with its `kind` (`claude` or `opencode`).
- **Issues keep sessions from both agents.** Each session on an issue shows its agent and has its own Resume, which runs `claude --resume` or `opencode --session`. Start agent asks which agent to start.
- **Settings › Plugins is less crowded.** Claude Code, OpenCode and the terminal command are one row of chips. Click one for its status, Connect or Disconnect, and its settings.

## 0.1.59 · 2026-10-20

- **OpenCode gets plugin tools too.** Wings adds its MCP server to OpenCode's global config when it starts, the way it does for Claude Code, and reloads OpenCode so running sessions pick it up. Settings › Plugins has an OpenCode row with Connect and Disconnect. Fields you set on the `wings` entry, like `enabled`, are kept, and a config with comments is left alone.

## 0.1.58 · 2026-10-17

- **Errors show up where you'll see them.** A failed Add, section or block action on the Project page is a toast, not a line at the bottom of the page. Resume, fork, agent restart, plugin panels, Copy and comment links say when they fail instead of doing nothing.
- **Removing asks first.** Removing a plugin or a fact asks for a second click. Removing a project that has tabs open asks in a dialog, since its tabs and agents close.
- A plugin page that fails to load says so instead of staying blank.
- Long names in notifications, the sidebar, History and diff threads show in full on hover.
- PR tracker 0.22.1 to 0.22.3: Vote opens a menu under its button, a commit in a push opens its changes, a running GitHub job says its log comes when it finishes, and removing a saved token asks first.
- Issues 0.14.3, Changes 0.6.3, Session detail 0.6.4 and Work item 0.9.3: confirms and errors scroll into view or sit next to what caused them, commit shas copy, and every linked pull request is listed.

## 0.1.57 · 2026-10-17

- PR tracker 0.22.0: open a build check in the Checks tab to see its run. Jobs and steps with their status and time sit beside the step's log, with the CI's colours, error and warning lines, folded groups and line numbers. Works for Azure DevOps, GitHub Actions and GitLab.
- plugin-ui's list and detail layout no longer shows its back button when the page is wide enough for both panes.

## 0.1.56 · 2026-10-16

- **Comments in the diff viewer render as Markdown.** Bold, lists and links work, a `<details>` block is a fold you can open, and `<!-- -->` comments are hidden. A link in a plugin's comment still opens through that plugin's permission.
- PR tracker 0.21.0: a comment left on an older push says "As of push N" on its code, with "Show latest" to see where those lines are now, the way Azure DevOps shows them. Bot comments no longer show their hidden `<!-- -->` state as text.
- Issues 0.14.2: the session start line tells Claude to find or open the issue before anything else, investigating included.
- plugin-ui hides `<!-- -->` comments in Markdown, so changes, hud, notes, session-detail, work-item and worktrees get a patch release.

## 0.1.55 · 2026-10-16

- **Claude can start a command in a new tab.** `open_pane` takes `run`, and Wings presses Enter after the command when "Let Claude run commands in new tabs" is on in Settings, Agents. It's off by default, and then the command waits for you as before. The reply tells Claude whether it ran, so it doesn't wait on a server that never started.

## 0.1.54 · 2026-10-16

- **Plugins can answer Claude Code's hooks.** A plugin lists `SessionStart` or `PreToolUse` in `contributes.hooks` and answers with `wings.onHook`: it can add context when a session starts, and refuse a Bash command with a reason Claude sees. Connect adds `wings hook` to your Claude Code settings after the hooks you already have, and Disconnect takes it out; with Wings closed or slow, Claude is never held up. Needs Wings 0.1.54.
- **Plugins can float a card over a terminal.** `wings.setPaneRail` shows a list, like the agent's todo list, in a corner of a pane. Drag it to another corner, minimise it to a pill, or close it until it changes. It never takes the terminal's focus and moving it doesn't resize the terminal. Needs `rail` in `contributes.ui` and Wings 0.1.54.
- **A page that opens no longer misses the panes.** `wings.onPanes` registered after Wings sent the panes now hears them right away. Before, the Worktrees sidebar could open saying there was no git repo until you switched panes.

## 0.1.53 · 2026-10-16

- The notification sound also plays when the agent in the pane you're looking at needs you or finishes. Settings › Notifications has "Also for the pane on screen" to turn that off.

## 0.1.52 · 2026-10-16

- Notifications play a sound, also while Wings is focused: when an agent finishes or needs you in a pane you're not looking at, for plugin notifications, and for update toasts. Settings › Notifications turns it off and picks one of four tones, with a preview. Several notifications at once play one sound. The macOS notification no longer plays its own sound, so you hear the chosen tone once.
- PR tracker 0.20.1: a code comment's snippet keeps its space while it loads, the lines a pull request added are tinted green, and the push that opened the pull request says so.

## 0.1.51 · 2026-10-16

- Opening and closing plugin pages no longer grows Wings' memory. Each open used to load the page from a new address, so WebKit cached another copy every time, about 0.4 MB per open. A plugin's pages now share one address until the plugin restarts.
- The approval dialog's step count sits beside its title instead of under the close button.
- PR tracker 0.20.0: a notification when someone mentions you or replies in a thread you wrote in, on any pull request in your projects. Turn it on from its Settings page. It only checks while Wings is in the background.
- Plugin SDK 0.18.0: `wings-plugin init` starts a plugin from the template, and `wings-plugin shot` takes screenshots of a plugin's preview fixtures. plugin-ui 0.11.0: bolder section headings, a Loading spinner, Chips that wrap, Tabs aligned to the content and with disabled items, a small Badge, and Board columns that share the width.

## 0.1.50 · 2026-10-16

- **Plugins store more.** Each value is saved in its own file, with 1 MB per value and 50 MB per plugin instead of 1 MB in all. Existing data moves over on first start, and the old file is kept as `.migrated`. Issues 0.13.0 keeps each issue apart, so writing a note no longer rewrites the whole project, and notes can be up to 20,000 characters.
- **Plugins hear git changes.** A commit, checkout or pull updates PR tracker, Work item, Changes and Worktrees within about a second, without polling git every 15 s. Plugins that may run git get it through `wings.onGitChange`.
- **Pages out of view stop polling.** A tab in the background, a closed sidebar or a closed popover is told it's hidden, and a page that comes back reloads only once its interval is up.
- **Blocks come back after their plugin restarts.** Before, a block on a Project page stayed blank after a plugin was reinstalled at the same version.
- **Tool calls carry the caller's project and Claude session.** Plugins get them with each call.
- **Develop plugins without restarting.** `wings-plugin dev` rebuilds on save and reloads the plugin in Wings, and `wings plugin link <folder>` runs a plugin from its folder.
- **Smaller fixes.** Buttons, badges and tabs inside panes no longer animate `visibility`, which could leave them half drawn after a tab switch. The approval dialog's step count no longer sits under its close button.
- **PR tracker 0.19.0.** Main loads each PR's data once and shares it with the pane badge and every tab showing it. A tab can sign in, add a token or install a CLI itself. Only a new PR someone else opens takes up to 60 s to show.
- **Issues 0.13.0.** A failed save keeps the edit open with the reason. The board's delete confirm stays open when the delete fails.
- **Changes 0.6.0, Worktrees 0.4.0, Work item 0.9.0.** They reload on git changes. Their errors show in notice boxes, and times use one format ("2 h ago").
- **Plugin SDK 0.17.0 and plugin-ui 0.10.0.** Plugins share data between their parts with keyed queries (`serve` in main, `useQuery` in pages). New SDK modules cover messages, settings, sessions, git, CLI calls and async helpers. New plugin-ui parts are Icon, Textarea, InlineInput, Confirm and Notice. Plugins build into `dist/`, and the build checks the manifest against the code.

## 0.1.49 · 2026-10-15

- Settings › Plugins › Claude Code has a "Load Wings tools at session start" switch. It sets `alwaysLoad` on the Wings server, so Claude sees plugin tools from the first message instead of only when something tells it to look. It takes effect in new sessions.

## 0.1.48 · 2026-10-15

- Plugins can give Claude a line on when to use their tools (`contributes.mcpInstructions`), which Claude sees at session start before it has loaded any of them. Issues uses it, so Claude files and looks up issues in Wings without being told to.
- Reconnecting Claude Code keeps what you set on the `wings` server yourself, like `alwaysLoad`.
- Issues 0.10.0: search issues by key, title, description and log notes, with `tasks__list` (`query`) and a search box on the board. Pick the view the board opens in (Board, Rows or List) on its Settings page.

## 0.1.47 · 2026-10-15

- The right sidebar shows a tab for each open plugin page again when more than one is open, with a close button on each. With one open it shows just its title.

## 0.1.46 · 2026-10-15

- The Inbox keeps its last 100 notifications across restarts and updates. After a restart, an agent's entry no longer offers Go to pane, since its pane is gone.

## 0.1.45 · 2026-10-15

- Plugin notifications in the Inbox can have up to three buttons, which open one of the plugin's tabs in the notification's project or a link (`wings.notify({ actions, projectId })`).
- PR tracker 0.15.0 and 0.16.0: set an interval on its Settings page to get a notification when someone opens a new pull request in one of your projects, with Open, Open in browser and All pull requests buttons in the Inbox.

## 0.1.44 · 2026-10-15

- The diff viewer has a scrollbar pinned under each code column, so long lines scroll sideways with a mouse, and Shift with the wheel scrolls them too. A Wrap toggle wraps long lines instead, and Wings remembers the choice.
- Issues 0.9.0: delete an issue from its card or row with the trash button or the Delete key. When it has child issues, choose to delete only it or it with all of them.

## 0.1.43 · 2026-10-15

- Settings shows the running Wings version at the foot of its sidebar.

## 0.1.42 · 2026-10-15

- Issues 0.7.0: the board groups issues in rows by their parent epic or feature, like Linear's sub-grouping. Each row has the parent's status, title (click to open it) and how many of its children are done, and folds shut; the issues with no parent come last. Group by parent turns it off, and the tab keeps both choices. Epic and feature cards show their children's progress too.
- Plugin pages can show a board in rows with `BoardLanes`, `BoardLane` and `BoardCell`; `wings-plugin-ui` 0.9.0, every plugin rebuilt.

## 0.1.41 · 2026-10-15

- Issues 0.6.0 keeps issues local to Wings: it no longer links commits or branches by an issue key in git, and its tools tell agents never to put keys in commit messages, branch names or pull requests. Agents link a commit, branch or pull request to an issue themselves with `update`. Issues no longer needs to run git.

## 0.1.40 · 2026-10-14

- The sidebar's Issues section has an All button that opens the board, like Pull requests. Its rows show the issue's status as an icon, the way Linear does: an empty circle to do, a dashed one in progress, a dotted one in review. Plugins can use these icons on section rows (`todo`, `in-progress`, `in-review`, `done`, `canceled`); `wings-plugin-sdk` 0.16.0. Issues 0.5.1.

## 0.1.39 · 2026-10-14

- A plugin page opens in its open tab; a middle-click or Cmd+click on a plugin's title bar button, + menu entry or section row opens a new tab. Plugins can do the same with `openView(id, { as: "tab", newTab: true })`. `wings-plugin-sdk` 0.15.0.
- Issues 0.5.0:
  - Types (task, bug, feature, epic), a parent epic or feature, related issues (shown on both) and blocked by / blocks. An epic or feature lists its child issues with progress.
  - Commits whose message names an issue key, and branches whose name has one, link to the issue on their own.
  - A new description starts from a template: Goal, Scope, Done when, Validation. Empty sections don't show.
  - Clicking issues reuses one issue tab; a middle-click or Cmd+click opens another.

## 0.1.38 · 2026-10-14

- Updating several plugins that ask for new access reviews them one by one: the dialog says "1 of 3" and moves to the next after Turn on or Not now. Before, only the first one was asked about.

## 0.1.37 · 2026-10-14

- Issues 0.4.1: the issue page reads like an issue: a large title you edit in place, the description under it, the properties (status, branch, pull request, commits, sessions) in a column on the right, and the activity below. Start agent opens Claude with a plain sentence as its prompt. The right sidebar is gone: the board and the project's Issues section list the same.
- The plugin menu in the title bar leaves out pages that show one item, like a single issue or work item. Plugins mark them with `button: false`.
- Plugins can pass values with spaces to a new pane with `openPane({ command, args })`, each quoted as one word, like a prompt for Claude. `wings-plugin-sdk` 0.14.0.

## 0.1.36 · 2026-10-14

- Tasks is now Issues (0.4.0). Each issue has a key like `WEB-12`, a status (to do, in progress, in review, done, canceled), a Markdown description, links to its branch, PR and commits, the Claude sessions that worked on it, and an activity log of who did what and when. An issue opens as a tab with Resume (continues its last session) and Start agent. Claude gets `tasks__list`, `get`, `create`, `update` and `log`, and its entries are stamped with its session. Your tasks are moved over on first start.
- PR tracker 0.14.0: the Overview reads like Azure DevOps': every comment in one timeline (bots too, tagged), pushes as cards listing their commits, and comments on code with the file and the lines around them.
- A plugin can't start `claude` with flags its manifest doesn't name, so no plugin can open Claude with `--dangerously-skip-permissions` or its own settings.

## 0.1.35 · 2026-10-14

- Pull requests in the sidebar show a pull request icon (draft, open, merged, closed) in their status colour instead of a dot. Plugins can set `icon` on a section row; `wings-plugin-sdk` 0.13.0.
- PR tracker 0.13.5: an Azure DevOps pull request's conversation leaves out Azure's own notes, like "The reference … was updated", as Azure DevOps does. Comments from bots and build services fold into an "Automated" group under the conversation, and the Overview count is people's comments.

## 0.1.34 · 2026-10-14

- Back and forward: arrow buttons next to the sidebar toggle, your mouse's back and forward buttons (also over plugin pages), and ⌥⌘[ / ⌥⌘]. They go between the projects and tabs you visited.
- HUD 0.5.1 colours the line under Claude panes: green while there's room, amber from 75% (70% for context), red from 90% (85%).
- Comments read like they do on the web: a `<details>` section folds under its summary, and `[KEY]: value` lines that bots leave for tracking are hidden. `wings-plugin-ui` 0.8.1; every plugin is rebuilt with it.

## 0.1.33 · 2026-10-14

- Comments read newest first: the PR tab's conversation (every host), the work item's discussion and the diff viewer's discussion. A thread moves to the top when someone replies; replies inside a thread still read top to bottom. PR tracker 0.13.3, Work item 0.7.1.

## 0.1.32 · 2026-10-14

- A calmer top: Search, Inbox and Past sessions sit at the top of the left sidebar and Settings at its bottom. The project bar shows project › branch with its git counts, and plugin buttons as plain icons with a small status dot and text.
- The right sidebar drops its tab strip: the plugin buttons switch between open pages.
- Plugins can show a status line under a pane's terminal with `wings.setPaneStatus` (`contributes.ui: ["status"]`). `wings-plugin-sdk` 0.12.0.
- HUD 0.5.0 shows your 5-hour and weekly usage, context and failed MCP servers in that line under every Claude pane, always visible. Its pane badge and title bar text are gone; click the line for the HUD sidebar.

## 0.1.31 · 2026-10-13

- A plugin may show up to 20 desktop notifications a minute, up from 3. `wings-plugin-sdk` 0.11.1 says so in its types.
- Work item 0.7.0 drops the Updates feed and its notifications: it only saw pull requests you created or review, so mentions elsewhere were missed.
- Visual polish across plugin pages, each checked in screenshots at two widths:
  - PR tracker 0.13.2: reviewer avatars clear their label, code blocks wrap at narrow widths, check times line up, a titled error state.
  - Work item: sprint cards wrap their titles instead of cutting them.
  - Tasks 0.3.1: the board's columns share the width, errors sit under the toolbar, rows line up.
  - Changes 0.3.2: the list stays on screen when git reports an error, shown above it. History puts branch and tag labels on their own row, and the commit graph lines up at narrow widths.
  - HUD 0.4.1 and Session 0.5.1: tidier sidebar rows.
- `wings-plugin-ui` 0.7.0: a disabled text box matches the app's.

## 0.1.30 · 2026-10-13

- Plugin pages take their colours, radius and font from the app's theme, and their buttons, tabs, chips, selects and menus now match the app's. `wings-plugin-ui` 0.6.0.
- The toasts' Clear all button is a small pill lined up under the stack's right edge.
- Fewer pane badges: Session 0.5.0 drops its model and context badge, and HUD 0.4.0 shows its badge only when the context runs past 70% or an MCP server fails or needs sign-in. The HUD sidebar keeps the full numbers.
- The diff viewer no longer redraws the open file every time the app updates.
- Changes 0.3.1: History keeps the commits "Load more" added when a new commit lands, so the list stays where you were reading.
- Pane badges no longer stay blank until hovered after switching back to a tab.
- PR tracker 0.13.1: a pull request opened from the All list has its back link in the page toolbar, as a breadcrumb.

## 0.1.29 · 2026-10-13

- Big diffs open fast: the diff viewer draws only the lines near the screen and highlights code in the background. A 30,000-line file went from about 4.4 s to 0.1 s in testing. "View in diff" lands on the right line in split and unified view.
- Tabs start at the main pane's left edge and follow the sidebar as you resize it.
- A section in the sidebar can have an All button that opens the plugin's full list. Pull requests use it to open every open PR of the project.
- The plugin approval dialog scrolls when a plugin asks for a lot.
- The Project page and the Tasks pages are redesigned.
- PR tracker 0.13.0: a Checks tab lists every check and policy with its status, failing ones open to the end of their log, and Azure policies say what's missing. The pull request list shows every open PR with All, Mine, Review requested and Drafts filters.
- PR tracker 0.12.0 votes on Azure DevOps pull requests: Approve, Approve with suggestions, Wait for author, Reject or Reset vote, each confirmed first.

## 0.1.28 · 2026-10-13

- A plugin call that a permission pins to one value, like approve only, always goes out as JSON. A plugin could otherwise send it as form data that a server reads as a different value.

## 0.1.27 · 2026-10-13

- Tabs get the whole title bar. The project name, branch, plugin buttons, history and settings move to a slim bar under the tabs.
- "New tab button opens" in Settings offers Terminal, Choose each time, Project page, or any plugin page that declares `newTab`.
- Projects in the sidebar list pull requests, work items and tasks as one-line rows with a status dot. Leading tags like `[Waiting on decision]` are hidden, and long lists show 5 rows, then "Show N more".
- Project page: add an item at the top, search the page with ⌘F, and an option to open new projects on their Project page.
- PR tracker 0.11.0: "View in diff" jumps to the comment's line, replies work on GitHub Enterprise, Bitbucket and Codeberg, and Approve works on GitHub, GitLab, Bitbucket and Codeberg. A pull request tab opened on its own lists the project's pull requests.
- Work item 0.6.0: the work item tab reads like the PR page, with Overview, Links and History, and Updates has filters. The sidebar's work items leave out finished ones and show each under the repo it's linked to.
- Changes 0.3.0 shows big diffs: a file over 1 MB shows as too large instead of the whole diff failing. Every plugin command also returns about 20 ms sooner.
- Plugins can only send to hosts their CLI is signed in to, and a write permission can pin a field so it can't be bypassed with a different-case key.

## 0.1.26 · 2026-10-13

- The changed-files count uses a plain pencil icon. The old file-and-pencil icon looked like two icons on top of each other at that size.

## 0.1.25 · 2026-10-13

- A project row in the sidebar makes room for both of its hover buttons, so they no longer cover the name and the change count.
- PR tracker 0.10.0 shows a pull request like a review page: the description and comments as Markdown with tables, code and emoji, reviewers with their votes, checks with failing ones first, and the conversation as threads with their status. Resolved and bot threads start collapsed.
- wings-plugin-ui 0.4.0: emoji shortcodes like `:white_check_mark:` in `Markdown`, and an `Avatar` component.

## 0.1.24 · 2026-10-13

- Each project has a Project page: a table of facts, Markdown sections with tables, lists and pasted images, and live blocks from plugins. Open it from the project in the sidebar, the + menu or the command palette. What you kept in Project info moves into it the first time it opens.
- Agents read and write the Project page with Wings' own `project_info_*` tools, which need no plugin. They never replace a section you edited.
- Plugin blocks: Tasks adds its board, Work item the current sprint (yours or the whole sprint), and PR tracker the project's open pull requests. A block loads when it scrolls into view and stops checking for updates while it's out of sight.
- PR tracker 0.9.0 also works with GitHub Enterprise Server, self-managed GitLab, Bitbucket Cloud and Codeberg. Bitbucket and Codeberg need an API token, added on its Settings page. When a host isn't signed in, its block and badge offer a Sign in or Add token button.
- The Notes plugin (Project info) is retired. Its 0.3.0 has no tools and only points to the Project page, so agents see one place for project info.
- Plugin SDK 0.10.0 adds `contributes.blocks`, `wings.blockState()`, `wings.setBlockState()` and `wings.setHeight()`.

## 0.1.23 · 2026-10-13

- Projects in the sidebar list what plugins add under them, like open pull requests, tasks and work items. A row opens as a tab in that project, and each list collapses and remembers it.
- PR tracker 0.7.0 lists each project's open pull requests, yours first and then the ones waiting for your review, and opens one as a tab with its description, checks and review threads.
- Work item 0.4.0 opens a work item as a tab with its description, comments and linked pull requests, opens Updates as a tab with read and unread, and lists your work items in the current sprint under each Azure DevOps project.
- New Tasks plugin: tasks per project in a sidebar and on a board, which Claude can list, add and update.
- Notes is now Project info: a table of facts about the project and Markdown sections with tables, lists and images. Claude can set facts and write or add to sections, but never replaces a section you edited.
- Opening the same item again goes back to its tab instead of opening another one.
- Plugin SDK 0.9.0 adds `contributes.projectSections`, `wings.projects()`, `wings.onProjects()` and `wings.setProjectSection()`. wings-plugin-ui 0.3.0 adds a `Markdown` component.

## 0.1.22 · 2026-10-13

- Terminal tabs reopen in the folder you left them in after Wings restarts, instead of the project root. A folder that no longer exists falls back to the root.
- The + button gets a menu next to it: Terminal, then each plugin page that can open as a tab. The command palette lists the same pages as "New tab: <name>", and Settings, General picks what plain + opens. ⌘T still opens a terminal.
- New Notes plugin: notes per project, in a sidebar or a tab. Claude reads them with `notes__read` and adds to them with `notes__write`, which only appends. Notes are kept in Wings, up to 30,000 characters per project.
- Plugin SDK 0.8.0: `wings.project()` and `wings.onProject()` give a page its project, `wings.placement()` says where it's open, `openView(id, { as: "tab", args })` with `wings.viewArgs()` opens a page for one item, and `wings.tabState()`/`setTabState()` keep state per tab. Views can set `newTab` to show in the + menu and `multiple` to open more than one tab. Panes from `onPanes` carry their `projectId`.
- wings-plugin-ui 0.2.0 adds layouts for full tab pages: `Page`, `Toolbar`, `ListDetail`, `Board` with `BoardColumn`, and a resizable `Split`.

## 0.1.21 · 2026-10-13

- The docked right sidebar fills the window's height again. In 0.1.20 its page shrank to its header.
- Check for Updates is in the command palette too.

## 0.1.20 · 2026-10-13

- Fixes a graphics memory leak: closing the focused pane or tab kept its terminal's graphics memory for good, about 33 to 66 MB each time. The WebGL renderer's cursor blink timer outlived it (a bug in @xterm/addon-webgl 0.19.0, fixed upstream but not yet released), so Wings now blurs a terminal before dropping its renderer.
- Work item 0.3.0 tells you about Azure DevOps updates: a state change on your work items, comments that mention you on work items and pull requests, and activity on pull requests you created or review (new comments, votes, completed or abandoned, you added as a reviewer). It checks every 2 minutes, also while Wings is in the background (Settings, Work item: off, or 5 to 30 minutes), only reads, and lists each update with a link in a new Updates sidebar. Work item 0.3.1 uses its own icon.
- The right sidebar peeks like the left one: with it closed, pointing at the window's right edge floats the plugin page you opened last over the panes (switch between opened pages from its tabs) without resizing them or reloading the page. Nothing happens until you have opened a plugin sidebar once.
- Idle Claude Code and opencode agents go to sleep after 15 minutes out of sight (Settings, Agents: off, or 5 to 60 minutes), which frees about 400 MB each. Wings ends them with their own `/exit`, never by killing them, and leaves alone any that is working, needs you, has text typed in its prompt, or isn't started straight from the pane's shell. A sleeping agent stays in the Agents list like one restored at startup, and opening its pane or row resumes the session in place (`claude --resume`, `opencode --session`). Sleeping agents survive a restart.
- An agent's row no longer disappears for a moment while it is being resumed, at startup or when you click it: it shows "resuming…" until the agent is detected, then becomes the live row in the same place, and says "couldn't resume, retry" after 20 seconds without one.
- Plugins can pick from more title bar icons. Sprint board 0.4.1 uses a kanban board.
- A plugin can ship its own icon: `"icon": "icon.svg"` in `wings-plugin.json`, a file up to 32 KB. It replaces the puzzle piece in the Plugins list, and a sidebar, view or panel that leaves out `icon` uses it on its title bar button and tab. Wings draws it as a one-colour mask, never as part of the page, so nothing in the file can run. The built-in plugins ship one each (Changes, Dev servers, HUD, PR tracker, Session detail, Work item, Worktrees).
- Worktrees 0.1.3 looks again when a first check of a folder failed, for example while the plugin was waiting for approval, instead of showing "No git repo" until restart.
- The notification list scrolls inside its popover instead of running past it.
- A welcome when no project is open: four steps (add a project, run an agent, the command palette, jump to the agent that needs you) with your actual shortcuts and an Add a project button. The palette already lists every shortcut.
- Title bar: plugin buttons are set apart from the bell, Past sessions and Settings by a hairline, and the plugin overflow button has a tooltip. Sidebar project rows show a focus ring when reached with the keyboard.

## 0.1.19 · 2026-10-12

- Diff review comments only go to a pane running an agent. A plain terminal is no longer offered: the quoted code would have run there on Enter.

## 0.1.18 · 2026-10-12

- Command palette on ⌘K (Ctrl+Shift+K elsewhere): search commands, projects, tabs, agents (needing you first), recent sessions and plugin buttons. Tab, Pane and View menus in the menu bar with their shortcuts, ⌘]/⌘[ for next/previous tab, and a global shortcut (default ⌃⌥J, changeable or off in Settings, Keyboard) that brings Wings forward and goes to the agent that needs you. All of them share one list of commands.
- Rename and reorder: double-click a tab or pane title (or right-click, Rename) to name it; Enter saves, Esc cancels, empty goes back to automatic. Tabs that would read the same get the shortest folder tail that tells them apart, else a number. Drag tabs to reorder them, drag projects in the sidebar to reorder them, and drag a pane by its header onto a tab (or +) to move it there, or use the right-click menus (Move left/right, Move up/down, Move to tab). Move Tab Left/Right are in the Tab menu and palette. Names and order are saved with your tabs.
- Review a diff and send it back to the agent: hover a line number in the diff viewer and click the + (drag for several lines) to comment. Your comments list in a side panel; Send to agent pastes them as one message (file:line, the quoted code, your comment) into the agent in that repo, or the pane you pick, without pressing Enter. Send and submit presses Enter too. Plugins can pass `cwd` to `openDiff` so the right agent is preselected: Changes 0.2.4 and Session detail 0.4.3 do.
- Notification bell in the title bar: the last 100 times an agent needed you or finished, and plugin notifications, newest first with a Go to pane button and an unread count. A dismissed toast is no longer gone for good.
- New Worktrees plugin: a sidebar listing each open project's git worktrees with merged, upstream gone, uncommitted, locked and missing-folder flags. Removing one, or all merged and clean ones, asks first and never forces; Prune clears the records of folders that are gone.
- New agent in a worktree: right-click a project, New agent in worktree, pick a branch name, the branch to start from and Claude Code, opencode or a shell. Wings runs `git worktree add --no-track -b` into `<project>-worktrees/<branch>` beside the repo (never inside it), lists it under its project and starts the agent in a new tab there. It refuses an existing folder or branch and shows git's error.
- Open in editor: a project's context menu opens its folder in VS Code, Cursor or Zed (their command-line tools) or another editor app in /Applications (Xcode, Android Studio, Sublime Text, JetBrains and more). Choose the default in Settings, Editor.

## 0.1.17 · 2026-10-12

- Less graphics memory for terminals: about 100 MB less from the scrollbars, and the tab you just left keeps its fast renderer for 30 seconds instead of for good. Measured in a WebKit test with 5 panes at Retina size: from about 300 MB of graphics to about 120 MB.
- Plugins skip sending a badge or sidebar label that hasn't changed.
- Plugins can tell when Wings is in the background with `wings.onFocus`. Changes 0.2.3, Work item 0.2.2, PR tracker 0.6.3, Dev servers 0.2.3 and HUD 0.3.4 stop their checks while you're in another app and check once when you're back. `wings-plugin-sdk` 0.7.0 adds `pollWhileFocused` for this.
- Dev servers checks ports every 15 seconds instead of 5, looks again a few seconds after a pane changes, and its badge has Refresh.

## 0.1.16 · 2026-10-12

- Fixes high CPU use: once a program in a pane was refused a protected folder, Wings kept checking that folder itself, and each check was refused and logged again, thousands of times a second.
- Plugins resending a badge or sidebar label they already showed no longer re-render the app.
- Point at the window's very left edge to show the closed sidebar.
- A mouse wheel scrolls the tab strip sideways.
- opencode panes show opencode's logo and the same working, needs-you and done states as Claude.
- Plugins has Update all next to Check for updates.

## 0.1.15 · 2026-10-12

- Less memory: a terminal hidden for 10 minutes keeps its history in a compact copy and frees the rest, and restores it when you come back. Plugin pages you closed or haven't looked at for a while unload too, and reload when you open them.
- opencode panes show whether the agent is working, waiting for you or idle, from opencode's own event stream.
- ⌥← and ⌥→ move a word, ⌘← and ⌘→ go to the start and end of the line, and ⌘⌫ deletes to the start, as in Terminal.
- Toasts have a close button, and Clear all when there are several.
- Plugins can add their own page to Wings Settings, and open a view as a tab next to the terminals.
- Plugin pages use the new `wings-plugin-ui` package, with the app's own components and styling. `wings-plugin-sdk` 0.6.0 keeps the types, the page frame and the build. Changes 0.2.2, HUD 0.3.3 and Session detail 0.4.2 move to it and need this Wings.

## 0.1.14 · 2026-10-12

- Pin plugin buttons to the title bar from the … menu, under Keep in title bar. Pinned buttons always show.
- Plugin pages can stop listening: every `wings.on*` call returns a function that removes the listener.
- The built-in plugins are TypeScript, with React sidebars, built with the new `wings-plugin-sdk` package. They behave as before, with these fixes:
  - PR tracker 0.6.2: a missing gh, az or glab shows the Install badge wherever it's used, an expired gh token shows Sign in, and a closed pane's PR stops being checked.
  - Session detail 0.4.1: busy sessions no longer empty the sidebar, an open row updates when its tool finishes, and rows of different sessions no longer share their open state.
  - Changes 0.2.1: a search you left before it ran no longer loads in the background.
  - Work item 0.2.1: an error shows on its own work item instead of on every pane in the org, and Open only shows once there's a link.
  - Dev servers 0.2.1: only ports with a button can be opened.
- Wings and `wings-plugin-sdk` are MIT-licensed.

## 0.1.13 · 2026-10-12

- With the sidebar closed, point at the window's left edge to show it over the panes and switch projects or agents without opening it.

## 0.1.12 · 2026-10-12

- Plugins installed from a folder of a GitHub repo, like Wings' own, install and update from the default branch, so a plugin update no longer waits for a Wings release. A plugin can set `minWingsVersion`, and an older Wings won't install it.
- PR tracker 0.6.1 shows an Azure PR's merge strategy policy in its own Merge row instead of counting it as a failed check.

## 0.1.11 · 2026-10-12

- Changes 0.2.0 adds commit history: a History tab in its sidebar with search and Load more, a commit graph window with every branch's lanes, and each commit's diff in the diff viewer.
- Dev servers credits a server to the pane that started it, also when one pane's shell runs inside another's.

## 0.1.10 · 2026-10-12

- Plugins can show a small popover when you point at their title-bar button. Cyclops uses it for today's timers and entries.
- New Changes plugin: a badge with each pane's changed lines, and a sidebar with the changed files as a tree. Both open the diff viewer, for uncommitted changes or the whole branch.
- When a plugin needs Azure CLI, GitHub CLI or GitLab CLI and it isn't installed, Wings offers to install it with Homebrew.
- Plugin update checks use your `gh` sign-in when you have one, and ask GitHub less, so they no longer hit its rate limit.

## 0.1.9 · 2026-10-12

- Dev servers 0.2.0 opens servers in your browser only.
- The Plugins section has more room, and the Claude Code and terminal command cards no longer squeeze their text.
- Settings is a little bigger.

## 0.1.8 · 2026-10-12

- Plugins live in Settings, with a list, each plugin's details and its README.
- Wings checks for plugin updates in the background, and Check for updates runs it now. Each plugin with an update gets an Update button.
- See what's new before you update: the update toast and Check for Updates show the release notes.
- Resume a past session in the current tab, from its menu in Past sessions.
- Wings' own plugins install and update from a GitHub link, like `github.com/josippapez/Wings/plugins/hud`.
- The usage badge always shows the 5-hour and weekly limits, also at 0% and before the first reply.
- Plugin badges in a split pane show without hovering.

## 0.1.7 · 2026-10-12

- Settings open in their own window (⌘,), with sections for text, cursor, history and keyboard.
- Menus are sized to their items.
- The terminal shows one more row.

## 0.1.6 · 2026-10-11

- Plugins can open a page in a modal or a window of its own.
- Terminal settings: font family, line height, cursor, scrollback, copy on select and minimum contrast.
- Find in the terminal with ⌘F.
- Terminals show inline images (SIXEL and iTerm2).
- Programs running in a terminal can write to the clipboard.
- ⌘J jumps to the next agent that needs you, and working agents show how long they have been running.
- Clicking a notification takes you to its pane.
- Claude can list your sessions, read a pane, type a command into a pane (never run it) and send you a notification.
- New Dev servers plugin that shows the ports your terminals listen on.

## 0.1.5 · 2026-10-09

- Plugin entries in the title bar's overflow menu stay on one line and show their label in its color.

## 0.1.4 · 2026-10-09

- Plugin commands can list the only flags they allow.
- Long permission entries wrap in the approval dialog.
- New work item plugin that shows the work item of the current branch.
- The pull request tracker shows why checks failed, and Claude can read the failing checks.

## 0.1.3 · 2026-10-09

- Check for Updates… in the Wings menu.
- Reply to review comments from the diff viewer.
- Azure pull requests no longer show the reviewer policy as a running check.

## 0.1.2 · 2026-10-09

- Reply to review comments from the diff viewer.
- Azure pull requests no longer show the reviewer policy as a running check.

## 0.1.1 · 2026-10-09

- Test release for the in-app updater.
