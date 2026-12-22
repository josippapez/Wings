#!/usr/bin/env python3
"""Writes src/terminal_commands.rs: Claude Code's slash commands that only its terminal runs, from its commands page and
the installed Claude Code.

Claude Code lists only the commands its headless mode runs (`initialize`'s `commands`). Every other command answers `-p`
with "/name isn't available in this environment." Its binary has no JavaScript left to read the registry from (from
2.1.339 the code is compiled to machine code), so the set is the commands page's (code.claude.com/docs/en/commands.md)
less what `initialize` lists. That page lists only public commands; rows that are aliases, skills, workflows or removed
commands are left out, as a skill runs headless when it is there at all. `initialize` runs with `--safe-mode`, so your
own skills and plugins don't hide a built-in of the same name.

A name with both forms (`/model` opens a picker in the terminal and takes a name in `-p`) is in `initialize`'s list, so
it isn't in this table: the chat goes by what `initialize` lists, and this table is for the rest.

    python3 terminal_commands.py            # write the table
    python3 terminal_commands.py --check    # exit 1 when the commands page and the installed Claude Code give another set

Both read the commands page and start the installed Claude Code (it answers `initialize` without asking the model).
"""

import json
import os
import re
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TABLE = os.path.join(HERE, "src", "terminal_commands.rs")
DOCS = "https://code.claude.com/docs/en/commands.md"
# Aliases the commands page doesn't name (`claude -p /plugins` answers "isn't available" as `/plugin` does).
UNLISTED_ALIASES = {"plugin": ["marketplace", "plugins"], "release-notes": ["changelog"]}


def binary():
    """The installed Claude Code: `claude` on the PATH, and its version."""
    found = shutil.which("claude")
    if not found:
        return None, None
    version = subprocess.run([found, "--version"], capture_output=True, text=True, timeout=60).stdout.split()[0]
    return found, version


def headless(path):
    """The names `initialize` lists: the commands `-p` runs."""
    request = {"type": "control_request", "request_id": "init", "request": {"subtype": "initialize"}}
    args = [path, "-p", "--safe-mode", "--no-session-persistence", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"]
    with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True) as claude:
        claude.stdin.write(json.dumps(request) + "\n")
        claude.stdin.flush()
        try:
            for line in claude.stdout:
                if line.startswith('{"type":"control_response"'):
                    commands = json.loads(line)["response"]["response"]["commands"]
                    return {command["name"] for command in commands}
        finally:
            claude.kill()
    raise SystemExit("Claude Code ended without answering initialize")


def plain(text):
    """Markdown without links, code marks or bold."""
    return re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", text).replace("`", "").replace("**", "")


def documented():
    """The commands page's table: each command's hint, aliases and first sentence, without the rows that aren't a command
    of their own or never answer "isn't available"."""
    # curl, as the docs site refuses Python's own client (403, or the connection reset).
    page = subprocess.run(["curl", "-fsSL", "--max-time", "60", DOCS], capture_output=True, text=True, check=True).stdout
    rows, aliases = {}, {}
    for line in page.splitlines():
        m = re.match(r"^\| `/([a-z0-9:-]+) ?([^`]*)` \| (.*?)\s*\|\s*$", line)
        if not m:
            continue
        name, hint, said = m.group(1), m.group(2).replace("\\|", "|"), m.group(3).replace("\\|", "|")
        alias_of = re.match(r"Alias (?:for|of) \[?`/([a-z0-9:-]+)`", said)
        if alias_of:
            aliases.setdefault(alias_of.group(1), []).append(name)
            continue
        # A skill or workflow runs headless whenever it's there, and a removed command isn't there.
        if re.match(r"\*\*\[(Skill|Workflow)\]", said) or said.startswith("Removed"):
            continue
        own = re.search(r"(?:Alias(?:es)?:|Also available as) ((?:`/[a-z0-9:-]+`(?:, )?)+)", said)
        rows[name] = {
            "hint": hint,
            "aliases": (re.findall(r"`/([a-z0-9:-]+)`", own.group(1)) if own else []) + UNLISTED_ALIASES.get(name, []),
            "description": re.split(r"(?<=[A-Za-z0-9)])\. ", plain(said))[0].rstrip("."),
            "rolling": "Rolling out gradually" in said,
        }
    for name, more in aliases.items():
        if name in rows:
            rows[name]["aliases"] += more
    return rows


def terminal(docs, listed):
    return {name: row for name, row in docs.items() if name not in listed}


def rust(text):
    return json.dumps(text, ensure_ascii=False)


def write(version, found):
    rows = []
    for name, row in sorted(found.items()):
        aliases = sorted(set(row["aliases"]) - {name})
        rows.append(f"    Terminal {{ name: {rust(name)}, aliases: &[{', '.join(rust(a) for a in aliases)}], hint: {rust(row['hint'])}, description: {rust(row['description'])} }},")
    out = f"""//! Generated by `terminal_commands.py` from Claude Code {version}'s `initialize` and its commands page: run it again
//! rather than edit this. Claude Code's slash commands that only its terminal runs: `claude -p` answers them with "/name
//! isn't available in this environment."

#[derive(Debug, PartialEq)]
pub struct Terminal {{
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub hint: &'static str,
    /// The first sentence of the commands page's row.
    pub description: &'static str,
}}

/// The Claude Code these were read from.
pub const VERSION: &str = {rust(version)};

/// In name order.
pub const COMMANDS: &[Terminal] = &[
{chr(10).join(rows)}
];
"""
    with open(TABLE, "w") as f:
        f.write(out)
    print(f"Wrote {len(rows)} commands from Claude Code {version} to {TABLE}", file=sys.stderr)


def check(found, rolling):
    """`rolling` are the commands still rolling out, which `initialize` lists on one start and not on the next, so they
    don't count as a change."""
    kept = re.findall(r'^    Terminal \{ name: "([a-z0-9:-]+)"', open(TABLE).read(), re.M)
    new, gone = sorted(set(found) - set(kept) - rolling), sorted(set(kept) - set(found) - rolling)
    if not new and not gone:
        print("The table matches the installed Claude Code.")
        return 0
    print(f"Claude Code changed its terminal commands: new {new}, gone {gone}.")
    print(f"Run `python3 {os.path.relpath(__file__, os.path.join(HERE, '..', '..', '..'))}` from the repo to write the table again.")
    return 1


def main():
    path, version = binary()
    if path is None:
        print("skip: no claude on the PATH")
        return 0
    docs = documented()
    found = terminal(docs, headless(path))
    if "--check" in sys.argv:
        return check(found, {name for name, row in docs.items() if row["rolling"]})
    write(version, found)
    return 0


if __name__ == "__main__":
    sys.exit(main())
