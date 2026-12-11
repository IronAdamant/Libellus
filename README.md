# Libellus

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Libellus is a private notepad and cost ledger for an AI agent, so it does not
lose track of its work when its conversation is compacted.

When a long session gets compacted (the earlier conversation squashed into a
summary), an agent tends to forget the question it was still unsure about,
the approach it already ruled out, the decision it made, and how much the run
has cost so far. Libellus keeps those in plain files that the agent owns.
After compaction, one command gives back a short brief to paste into the
session.

Each agent gets its own folder of short notes, plus a ledger of the tokens and
cost it reports. Notes can point at proof elsewhere (`tool:reference`) rather
than copying it. Sharing a note with other agents is a deliberate step into
[Relatum](https://github.com/IronAdamant/Relatum), not the default.

The one shared part is the **board**: a tree of tasks that a main agent and
its sub-agents keep together, so the plan survives compaction and finished
work tidies itself away. People read it as a page; agents change it.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/board-dark.png">
  <img alt="The Libellus board page: two projects with progress bars and a kanban of todo, doing, blocked and done tasks, owned by a main agent and two sub-agents" src="docs/images/board-light.png">
</picture>

*The board page for a demo project: a main agent and two sub-agents (`sub-1`, `sub-2`) sharing one plan.*

What it deliberately does not do:

- **Call a model.** The agent reports its tokens and cost; Libellus only adds
  them up. Cost is a whole number of millionths of a US dollar (micro-USD).
- **Keep secrets.** "Private" means separate per agent. Anyone with access to
  the same computer account can read the files.
- **Do other tools' jobs.** Shared swarm notes are
  [Relatum](https://github.com/IronAdamant/Relatum), code memory is
  Stele-Context, per-file change notes are Wikifier, plans of code changes
  in dependency order, with verification, are
  [Trammel](https://github.com/IronAdamant/Trammel) (the board is the
  agents' own working task list, not that), live locks are
  CoordinationHub, and checking claims is
  [Adsertio](https://github.com/IronAdamant/Adsertio).

Libellus is one small Rust program with no dependencies beyond the standard
library. It works as a command line tool (`libellus`) and as an MCP server for
AI agents (`libellus-mcp`, or `libellus mcp`). There is no service and no
account.

## Install

With npm (Node 18 or newer). The package is a small launcher; npm installs
only the prebuilt binary for your platform (Linux x64 and arm64, macOS Intel
and Apple Silicon, Windows x64). Nothing is compiled, and the launcher has
no other npm dependencies.

```sh
npm install -g @iron_adamant/libellus     # puts libellus and libellus-mcp on PATH
npx -y @iron_adamant/libellus --help      # or run it without installing
```

Or download the archive for your platform from the
[latest release](https://github.com/IronAdamant/Libellus/releases/latest):

| Platform | Archive |
|---|---|
| Linux x64 | `libellus-<version>-x86_64-unknown-linux-gnu.tar.gz` |
| Linux arm64 | `libellus-<version>-aarch64-unknown-linux-gnu.tar.gz` |
| macOS Intel | `libellus-<version>-x86_64-apple-darwin.tar.gz` |
| macOS Apple Silicon | `libellus-<version>-aarch64-apple-darwin.tar.gz` |
| Windows x64 | `libellus-<version>-x86_64-pc-windows-msvc.zip` |

Each archive holds `libellus` and `libellus-mcp`. Check the download against
`SHA256SUMS` before you run it. Libellus is not on crates.io.

Or build it yourself (Rust 1.83 or newer):

```sh
git clone https://github.com/IronAdamant/Libellus
cd Libellus
cargo build --release --locked
```

The binaries land in `target/release/`.

## A quick tour

```sh
cd your-project
libellus init                                  # creates .libellus/ here

# Note a question, then answer it later.
libellus note --agent main --kind question --summary "Does retry apply to POST?"
libellus resolve --agent main --id does-retry-apply-to-post --outcome "No, GET only."
libellus get --agent main --id does-retry-apply-to-post

# Several notes in one call (an agent pays one turn, not one per note).
libellus note --agent main --notes-file notes.json

# Plan work on the shared board, then tick it off.
libellus plan --agent main --outline-file plan.md
libellus plan --agent main --ops '[{"set":{"id":"home-page","status":"done"}}]'
libellus board --agent main

# Record what a step cost, and see the totals.
libellus spend --agent main --task retry --tokens_in 100 --tokens_out 20 --cost_micro_usd 1000
libellus ledger --agent main

# Feed the ledger from the host usage records (one JSON object per line,
# repeats of a key change nothing), and record what the usage meter shows.
libellus spend --stdin < usage.jsonl
libellus reading --limit weekly --percent 87
libellus ledger --json   # by agent, task and day; context sizes; when the limit is reached

# Is the store set up? (One line. The first write creates it by itself.)
libellus ready --json

# The text to put back into the session after compaction.
libellus brief --agent main
```

Set `LIBELLUS_AGENT=main` and you can leave out `--agent`. (`libellus ledger`
is the exception: with no `--agent` it totals every agent.) Flags can be
written `--name value` or `--name=value`. A value that itself starts with `--`
is written `--name -- --value`.

The brief is plain text, short enough to paste straight back in:

```text
# Libellus brief for main

## Current state
- retry-wrapper-...: Retry wrapper is in src/http.rs; GET is done, POST next (2d; 3 later notes may overtake it. Write a fresh state: libellus_note --kind context)

## Board
- [~] relaunch > copy > about-page: About page (3d, stale)
- [ ] relaunch > build > retry-post: Retry POST requests (1d)
Stale: 1 doing task unchanged for 3d or more. Close each or set its status with libellus_plan.
- project old-order: Order of 4 Dec, 11 open (7d, possibly stale: no change for 3d or more, not shown as work)
- project relaunch: Relaunch, 6 open (1d)
A possibly stale project may mirror an order that changed. Replace its list: libellus_plan replace=old-order outline="- [ ] first task\n- [ ] next"; or close it: libellus_plan ops=[{"set":{"id":"old-order","status":"dropped"}}].
- board: 15 todo, 3 doing, 0 blocked, 3 done, 0 dropped, 1 archived projects

## Open questions (3 fresh, 1 over 3d)
- retry-put-too: Should the retry wrapper cover PUT requests? (5h) [+1 similar: does-retry-apply-to-put]
- which-backoff: Which backoff for uploads? (1d)

## Old questions (1, not asked for 3d): answer, drop or keep each
- lane-2-port: Which port does lane two use? [lane lane-2] (6d)
Answer or drop: libellus_resolve items=[{"id":"lane-2-port","outcome":"<the answer, or Dropped: why>"}]. Keep (asked again in 3d): libellus_resolve keep=["lane-2-port"].
A finished lane closes all its questions: libellus_resolve lane=lane-2.

## Looks answered (1)
- which-backoff (1d): decision backoff-for-uploads (3h) Exponential backoff for uploads, capped at 30 s
If right, resolve: libellus_resolve items=[{"id":"which-backoff","outcome":"Answered by decision backoff-for-uploads"}]

## Recent decisions
- retry-only-idempotent-methods: Retry only idempotent methods (3h)
- backoff-for-uploads: Exponential backoff for uploads, capped at 30 s (3h)

## Dead ends
- global-retry-middleware-...: Global retry middleware: breaks streaming uploads (2d)

## Costs
- total: 12000 in, 3000 out tokens, 45000 micro-USD (1 ledger entry)
- retry: 12000 in, 3000 out, 45000 micro-USD

Next: tick off a task with libellus_plan; resolve an open question with libellus_resolve; share a note with libellus_promote.
```

Each section is capped (5 items by default, `--max_items` up to 50), newest
first. Every line ends in its age: notes by when they were written, board
tasks by their last change (`45m`, `5h`, `3d`). The brief never cuts a line:
when it would pass 8 KiB it shows fewer items per section, and the state
note's body is kept as whole lines and sentences, with the call that returns
the rest.

The brief never shows an old thing as current:

- The state line is your newest `context` note. When you wrote notes after
  it (in a later call; a batch's own items are not later), the same line
  says how many "may overtake it", with the call that writes a fresh state. A state retired by a later note (below) is not shown:
  one line names it. A state older than `LIBELLUS_STATE_DAYS` (3) is not
  shown either: one line names it and how to read it.
- A `doing` task unchanged for `LIBELLUS_DOING_DAYS` (3) is marked `stale`.
- Each project shows its age (the newest change anywhere in it). A project
  with no change for `LIBELLUS_PROJECT_DAYS` (3) is "possibly stale": its
  tasks are not listed as work, and the brief gives the calls to replace its
  list or close it.
- Open questions not asked for `LIBELLUS_QUESTION_DAYS` (3) are counted
  apart (`3 fresh, 1 over 3d`) and listed under "Old questions" for you to
  answer, drop or keep. Keep (`libellus_resolve keep=[ids]`) asks again
  later.
- Open questions that look alike fold into one line (`[+1 similar: id]`).
  Writing a new open question that looks like one already open names it in
  the reply (`similar`), so you can resolve one. Nothing is merged or
  dropped.
- An open question that a newer decision looks like it answers (the same
  words, or the decision names the question's id) is listed under "Looks
  answered" (at most three lines) with the ready `libellus_resolve` call. It
  is a suggestion: nothing is resolved until you call it.

Likeness is word overlap after dropping common words, with no model: the
same words with one or two swapped (`dropped` against `done`), or a
different number (`step 3` against `step 4`), do not match.

### Notes

Every note has a **kind**:

| Kind | Use it for |
|---|---|
| `context` | where things stand right now: your one state slot (the newest is the brief's "Current state"; a new one retires the older) |
| `decision` | a choice you made, and why |
| `question` | something still unsure; starts open until you resolve it |
| `dead-end` | an approach you tried and ruled out |
| `finding` | something you learned |

A note is `open` or `resolved`. Questions start open; other kinds start
resolved. To mark a decision as replaced, resolve it with `--supersede`, or
with an outcome that starts `SUPERSEDED:` or `REVERSED:`. Evidence is a
pointer such as `trammel:plan-3/step-2`, not a copy of the proof.

When something overturns what you wrote, say so in the same call:

```sh
# A new state retires your older state notes by itself.
libellus note --kind context --summary "Old folders deleted with the owner's approval"
# Any note can retire the notes it overturns: they leave the brief and stay readable by id.
libellus note --kind decision --summary "Deletion approved" --supersedes ask-delete --supersedes slow-build
# Questions carry their lane; one call closes the lane's questions.
libellus note --kind question --lane lane-2 --summary "Which port does lane two use?"
libellus resolve --lane lane-2
# Keep an old question open and ask it again later.
libellus resolve --keep which-backoff
```

The reply names what it retired (`retired`). Write one state per call: a
batch with two or more `context` items takes no state slot and retires
nothing. A `context` item tagged `from-compact` (what Mem-Harness 0.11 and
older saves after a compaction) is a compaction line, not a state: it is
written as a `finding` with its tag, takes no slot and retires nothing, one
or many, and the reply warns. The brief never shows such a note as the
state, including ones 1.8 wrote. A summary over 200 characters
is not refused: it is cut at the end of a word (`...`), the whole text opens
the body, and the reply warns; a batch never lands partly for that.

Every note Libellus writes carries a `stamp`: the
[Sigillum](https://github.com/IronAdamant/Sigillum) `sha256-c1` stamp of the
file without that line. If someone edits the file by hand, `get` and `ls` say
`"drifted": true`, the brief names it in one line, and `check` and `doctor`
list it as a warning. Line endings and trailing spaces are not a change, so a
CRLF save on Windows does not drift. The note is still read as written; the
next resolve or promote stamps it again. Replies to `note` and `resolve` give
each note's `ref` (`libellus:main/retry-q`) and `stamp`, so a registry can
record what was written. The hashing is one file copied from Sigillum
(`src/sigillum_core.rs`), checked by `tests/sigillum_copy.rs`.

A frontmatter key Libellus does not know (written by a newer Libellus or
another tool) is kept: the note reads as usual, every rewrite (resolve,
promote) writes the line back unchanged and in place, the stamp covers it
like any other line, and `check` and `doctor` list it as a warning
(`unknown key <k>, kept`). Board tasks keep unknown keys the same way. A line
that is not `key: value`, or a bad value of a key Libellus knows, is still
an error.

### The board

The board shows what is waiting (todo), what is running (doing) and what is blocked on what (a task can say `waits_on`: a task id or one line). The compaction brief shows it, so a lead can keep its queue here instead of in a file.

Notes are private. The board is shared by every agent in the store: one
file per task under `.libellus/board/`. The pattern is:

1. The main agent plans a project as a tree and hands subtrees to
   sub-agents by setting `owner` (`sub-2`).
2. Each sub-agent calls `libellus_brief` with its own agent name. Its open
   tasks are in the brief, with their place in the tree.
3. Each agent ticks off its tasks, several in one `libellus_plan` call.
4. When every child of a task is done or dropped (at least one done), the
   parent closes by itself, and so on up. When a project closes, it moves
   to `.libellus/board/archive/` and leaves the brief, so finished work does
   not pile up.

A plan can be an outline, a markdown checkbox list:

```markdown
- [ ] Relaunch
  - [ ] Copy
    - [x] Home page
    - [~] About page
  - [ ] Build
    - [ ] Retry POST requests
    - [!] Payment form
```

`[ ]` todo, `[~]` doing, `[!]` blocked, `[x]` done, `[-]` dropped; two
spaces or a tab per level, at most six levels. Ids come from the titles
(`about-page`) and are returned. A mistake in a line is an error naming the
line, and nothing is written.

When the order of work changes, replace a project's whole list in one call,
from a plain list (boxes optional):

```sh
libellus plan --agent main --replace relaunch --outline "- Retry POST requests
- About page
- Payment form"
```

A line whose title matches a task in the project keeps that task (moved to
its place in the order); a new line is added; an open task the list leaves
out is dropped. The reply says which were `kept`, `added` and `closed`.

The rules: a task cannot be done while a child is open; dropping a task
drops its open children; reopening a child reopens the parents that closed
by themselves; `remove` is only for a todo task added by mistake.
Any agent may change any task, and `updated_by` says who did.

After every board change, Libellus writes `.libellus/board.html`, a
read-only page for people: a kanban (todo, doing, blocked, done), the tree,
each project's progress, every agent's open questions, and archived
projects. It is one file with no scripts, works offline, and follows the
light or dark setting. People do not edit it; they ask an agent ("review
task about-page"). `libellus board --html --out board.html` writes a copy.

### Where the files live

The store is the nearest `.libellus/` folder, walking up from the current
directory, or the folder named by `$LIBELLUS_DIR`.

```
.libellus/
  agents/main/notes/does-retry-apply-to-post.md
  agents/main/seq                 the note counter
  agents/main/ledger.jsonl        one line per spend
  agents/main/ledger.meta         totals cache, rebuilt from the ledger
  agents/main/archive/            old ledgers moved aside by archive
  agents/sub-2/...
  board/about-page.md             one board task
  board/seq                       the board counter
  board/archive/relaunch/         a closed project, kept for history
  board.html                      the read-only page
```

The ledger only grows. When it gets large, `libellus ledger --agent main --archive`
(MCP: `libellus_ledger` with `archive: true`) moves it into `archive/` and starts a fresh one; the old file is kept but no
longer counted. The file format is in [SPEC.md](SPEC.md).

## Using it from an agent (MCP)

For Claude Code (`.mcp.json`) or Cursor (`.cursor/mcp.json`):

```json
{
  "mcpServers": {
    "libellus": {
      "command": "libellus-mcp",
      "args": []
    }
  }
}
```

Without installing anything first, through npm:

```json
{
  "mcpServers": {
    "libellus": {
      "command": "npx",
      "args": ["-y", "@iron_adamant/libellus", "mcp"]
    }
  }
}
```

Or in Claude Code: `claude mcp add libellus -- npx -y @iron_adamant/libellus mcp`.
The server is listed in the MCP Registry as `io.github.IronAdamant/libellus`.

Set `LIBELLUS_DIR` only when the host does not start the server inside the
project.

| Tool | Group | Does |
|---|---|---|
| `libellus_note` | core | Write a note, or up to 50 in one call (`notes`); a bad item is refused alone. Never overwrites an existing one. Names open questions that look like a new one (`similar`). |
| `libellus_get` | core | Read one note, including its body, its `stamp`, and `drifted` when it was edited outside Libellus. |
| `libellus_resolve` | core | Mark a note resolved with a one-line outcome, or up to 50 (`items`); a bad item is refused alone. `supersede` marks it replaced. |
| `libellus_ls` | core | List your notes. Page with `before_id`: pass back `next_before_id`. |
| `libellus_brief` | core | The compaction brief, with your open board tasks. Still returns the notes if the ledger or board cannot be read. |
| `libellus_doctor` | core | Diagnose the setup and read every note, ledger and board file for damage; each failing check says how to fix it. `fix` clears old temp files and 1.3 lock files. |
| `libellus_promote` | core | Copy a note into Relatum (with `source` and `source_stamp`) and record its Relatum id. Returns the Relatum `ref` and `stamp`. |
| `libellus_spend` | ledger | Record tokens and cost for a step. Refuses once the ledger would pass 32 MiB. |
| `libellus_ledger` | ledger | Totals, by task, by step, or across every agent. `archive: true` (with `agent`) moves that ledger into `archive/` and starts a fresh one. |
| `libellus_plan` | board | Change the board: up to 100 add, set and remove ops, or an outline, in one call. All or nothing. |
| `libellus_board` | board | The board as a checkbox tree, with counts. Filter by owner or project. |

A note or resolve batch checks each item before anything is written. A bad
item (a summary over 200 characters, a taken id) is refused alone; the rest
are written. The reply then opens with `partial` and lists each refused item
under `refused` with its `index`, the `start` of its text, the `reason` and
the `limit` it broke, so only those are sent again. When every item is bad,
nothing is written and the call fails naming each. A `libellus_plan` batch
stays all or nothing, because its ops build on each other (a child under a
parent added in the same call). On the command line a batch is
`--notes '<json>'` or `--notes-file PATH` (likewise `--items`, `--ops`,
`--outline`).

Each tool is also a CLI command without the `libellus_` prefix. `libellus check`
is a CLI command too: it reads every file and exits 1 on damage.

The tool definitions are kept short, because a host sends them to the model
on every turn: `tests/surface.rs` holds the whole `tools/list` result to
9,300 bytes and the server instructions to under 600. The detail lives here
and in [SPEC.md](SPEC.md); error messages say what to fix.

### Run the brief automatically

`libellus hook --agent NAME --host claude|cursor|generic` prints a snippet to
paste into the host's hook settings, so the brief runs at the start of a
session and after compaction:

| Host | What the snippet does |
|---|---|
| `claude` | Claude Code hooks for `.claude/settings.json`. `SessionStart` (startup, resume, compact) puts the brief into the session. `SubagentStart` gives each sub-agent a Libellus name, `<agent_type>-<8 characters of agent_id>` (for example `explore-abc123`), and that agent's brief before its first prompt. Both use the exec form (`command` plus `args`), so there is no shell syntax and the same text works on Windows. |
| `cursor` | A Cursor `sessionStart` hook for `.cursor/hooks.json`. Cursor has no hook that can put text back after compaction, so after compacting, run the brief again (or call `libellus_brief`) and paste it in. |
| `generic` | Just the command, `libellus brief --agent NAME`, for any other host. |

Without the SubagentStart hook, tell each sub-agent its Libellus name in its
prompt ("you are Libellus agent sub-2; call libellus_brief with agent sub-2
first") and assign its board tasks to that name. A sub-agent whose prompt
names an agent uses that name, even when the hook gave it another.

`libellus doctor` checks the setup (store, environment variables, write
access, damaged files, leftover files, a network file system, the AGENTS.md
groups line, `libellus-mcp` beside the binary, Relatum) and exits 1 with a
fix for each failing check. `libellus doctor --fix` only clears temp files
over an hour old and lock files left by 1.3.

### Tool groups

The `core` tools are always on. The `ledger` tools (`libellus_spend`,
`libellus_ledger`) and the `board` tools
(`libellus_plan`, `libellus_board`) can be switched off with one line in
the `agent-tools` block of the project's AGENTS.md:

````markdown
```agent-tools
libellus: disable ledger
```
````

Or list what you want: `libellus: tools core, ledger`, or
`libellus: disable board`. The environment
variables `LIBELLUS_TOOLS` and `LIBELLUS_DISABLE` override that line. Case
is ignored. The line is read even before `libellus init`, from the nearest
AGENTS.md above the working folder. The server rereads the choice on every
request. A typo, or trying to disable
`core`, falls back to the core tools and says why. See
[AGENTS.snippet.md](AGENTS.snippet.md) for text to paste into a project.

## Built to fail loudly

When something is wrong, Libellus says so instead of guessing. Each of these
is covered by tests in `tests/`:

- **Damage is an error.** A damaged note or ledger is reported with the file
  name. It is never read as empty, never reset, and a damaged ledger is never
  appended to.
- **No writing outside the store.** Ids and agent names must be simple
  lowercase names, and not a Windows device name such as `con` or `nul`, so a
  store copies to any system. Paths that leave the store, and symlinks (including a
  symlinked `.libellus`, `.swarmnotes`, `notes/` or `archive/`), are refused.
  Promote applies the same checks to the Relatum path.
- **Safe writes.** Every write lands whole through a temp file. A new note
  never overwrites another, and resolve and promote replace only that note's
  own file.
- **Safe with several writers.** Resolve, promote, spend, archive and the note
  counter each take an operating-system file lock (`flock` on Unix,
  `LockFileEx` on Windows), and every board change takes the one board lock
  from reading to writing, so two agents ticking the last two children at
  once close the parent exactly once. If a writer is killed, the kernel
  releases its lock at once: there is no stale lock to wait out or clear,
  two notes never share a number and a resolve is never lost. Locks on a
  network file system (NFS, SMB) may not be shared between machines;
  `doctor` warns when the store is on one.
- **No half-read batches.** A batch of notes or resolves writes the good
  items and names every refused one; a reply with refusals opens with
  `partial`. A batch of board ops is checked whole first; one bad op writes
  nothing.
- **The page cannot be abused.** Every title, outcome and summary on the
  board page is escaped, and the page loads nothing from anywhere.
- **No repeats.** A second resolve is an error unless it marks the note
  replaced. A second promote is an error and writes no second Relatum note.
- **A strict server.** Bad JSON, oversized messages and batches get a JSON-RPC
  error and the server keeps running. Unknown methods and misspelt arguments
  are errors, on the command line too. A tool that panics is caught and
  reported.

## Performance

1.2.0 caches the ledger totals and groups tasks in one pass. On one 4-CPU
Linux machine, release build:

| Case | 1.1.2 | 1.2.0 |
|---|---:|---:|
| `spend`, 100,000 ledger entries, one task | 274 ms | 3.9 ms |
| `brief`, 100,000 different tasks | 13.1 s | 227 ms |
| `ledger`, 100,000 different tasks | 13.5 s | 336 ms |
| Brief text, 100 open questions, `--max_items 3` | 19,001 bytes | 927 bytes |

The first `spend` after the cache is lost still reads the whole ledger (183 ms
at 100,000 entries). The full tables and limits are in
[docs/perf/1.2.0.md](docs/perf/1.2.0.md). `examples/perf.rs` reruns them.

Board reads are O(tasks): every task file is read once and the tree is one
index. On a 12-CPU Apple Silicon laptop with 5,000 board tasks and 10,000
notes ([docs/perf/1.3.0.md](docs/perf/1.3.0.md)):

| Case | Median |
|---|---:|
| `board`, one project | 67 ms |
| `plan`, tick one task (the page is rewritten too) | 246 ms |
| `plan`, an outline of 200 tasks | 1.5 s |
| `brief` | 253 ms |

Most of a tick is rewriting the page, which reads every agent's notes for
the open questions. An outline pays one synced file write per task, which is
slow on macOS; it is still one call instead of 200.

## Spend, readings and the limit

No tool can read the host usage meter, so the owner reads it aloud and you
record it: `libellus reading --limit weekly --percent 87` (over MCP,
`libellus_spend` with `limit` and `percent`). Mem-Harness, or any script, feeds
token usage with `libellus spend --stdin`: one JSON object per line with
`agent`, `task`, and any of `step`, `model`, `tokens_in`, `tokens_out`,
`cache_read`, `cache_write`, `context`, `key`, `at`, `note`,
`cost_micro_usd`. A `key` already in that agent's ledger changes nothing;
an unknown field or a bad line refuses the whole call.

`libellus ledger` then shows totals by agent, task and day, each agent's
latest context size (flagged for a refresh past 350,000), and a projection:
percent per hour, measured from the readings and the tokens recorded between
them, and when the 80% and 100% lines are reached. With fewer than two
readings it says what is missing. The brief carries a `Spend:` line when
there is something to say; it names an agent to refresh (with the age of its
newest entry) only when that entry is within `LIBELLUS_SPEND_HOURS` (2), as
an agent that has ended cannot be refreshed. The ledger still shows every
agent. Settings: `LIBELLUS_CONTEXT_WARN` (350000), `LIBELLUS_PAUSE_AT` (80)
and `LIBELLUS_SPEND_HOURS` (2). The tokens that count toward a limit are taken as
`tokens_in + tokens_out + cache_write`; reading the cache again is left out.

## Upgrading

1.9.0 reads a 1.8 store unchanged: no note or task is rewritten by a read,
and the first new state note retires the old one. It writes two new note
keys, `lane` and `renewed`, only when a call asks for them; 1.7 and 1.8 keep
those as unknown keys (a `check` warning, never an error). Writes that
change shape: a note of kind `context` now retires every older state note
of that agent; a summary over 200 characters is cut and kept, where 1.8
refused it; `replace` and stale projects renumber and drop board tasks only
when called. The brief changes: the state line carries its later-note count,
a retired or old state is not shown as current, `LIBELLUS_STATE_DAYS` falls
from 7 to 3, projects carry ages, and old open questions are listed apart.
A state is one thing: a batch with two or more `context` items takes no state
slot and retires nothing (as in 1.8, with a warning). A `context` item tagged
`from-compact` is never a state, alone or in any batch: Mem-Harness 0.11.0
and earlier tag their compaction lines so, so 1.9.0 is safe behind them (0.12.0
sends the lines as findings). `libellus ready` counts notes in folders.

1.8.0 reads a 1.7 store unchanged and writes no new frontmatter
key, so 1.7 keeps reading what it writes. Two replies change: a note or
resolve batch with a bad item now writes the good items (the reply opens
with `partial` and lists `refused`; the CLI exits 0), where 1.7 wrote
nothing and failed. A script that took exit 0 to mean "all written" should
read `refused`.

1.7.0 reads a 1.6 store unchanged. From 1.7.0 on, a note or board task with
a frontmatter key this version does not know is kept, not refused, so a
later release that adds a key no longer needs every writer upgraded at once.
1.6 and earlier still refuse such a file, so upgrade every writer to 1.7
before anything writes a new key.

1.6.0 reads a 1.5 store unchanged: a note with no `stamp` reads as before and
gains one on its next write. A note written by 1.6 has a `stamp` line, and
1.5 refuses a note with an unknown key, so upgrade every writer (CLI, MCP
server and hooks) first. Relatum must accept `source` and `source_stamp`
before a promoted note passes its lint.

1.5.0 reads a 1.4 store unchanged. Once a ledger holds a line with one of the
new fields (`cache_read`, `cache_write`, `context`, `key`), or a task has
`waits_on`, 1.4 refuses that file, so upgrade every writer first.

Stores from 1.0.0 to 1.3.1 are read unchanged. 1.4.0 replaces the lock
files: locks now live in `.libellus/locks/` and are operating-system locks
that the kernel releases when a writer exits or is killed (SPEC section
1.1). A `.<name>.lock` or `.<name>.lock.break` file left by 1.3 blocks
nothing; `libellus check`, `libellus doctor --fix` and the session brief
delete them. Stop every 1.3 writer (CLI, MCP server and hooks) before the
first 1.4 write: 1.3 and 1.4 take different locks, so running both on one
store at once is not supported.

## Build and test

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

`Cargo.toml` has no dependencies; `tests/zero_deps.rs` checks that, and
`Cargo.lock` holds one package. CI also runs `bash npm/pack-check.sh` (after
the release build, with Node 22): it packs the six npm packages, checks that
`Cargo.toml`, `server.json` and every `package.json` carry one version, and
runs the launcher against the local binary. `tests/npm_versions.rs` checks
the versions with `cargo test` alone.

Pushing a tag named `v*` builds the release archives and `SHA256SUMS`,
publishes the GitHub Release, publishes the npm packages
(`@iron_adamant/libellus` and `@iron_adamant/libellus-<platform>`) with
provenance, and lists `server.json` in the MCP Registry. The first npm
publish is done by hand: see
[docs/NPM-FIRST-PUBLISH.md](docs/NPM-FIRST-PUBLISH.md).

## Licence

MIT. See [LICENSE](LICENSE).
