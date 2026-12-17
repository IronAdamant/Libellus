# Libellus format

Libellus is a private notepad and number ledger per agent. The files are the
product. The CLI and the MCP server are conveniences over them, and any agent
that can read and write files can use the store without either. Libellus 1.4.0
reads notes and ledgers written by 1.0.0 to 1.3.1 (1.3.0 added the board,
section 5). Notes written since 1.2.0 have `seq`; a 1.1.2 binary rejects that
key. An older binary ignores `board/` and `board.html`. Notes written since
1.6.0 have `stamp`; a 1.5 binary rejects that key. 1.6.0 reads notes without
it as before.

## 1. Layout

```
.libellus/
  agents/<agent>/notes/<id>.md       notes; <id> is one or two slug segments
  agents/<agent>/seq                 the note counter
  agents/<agent>/ledger.jsonl        the number ledger
  board/<id>.md                      board tasks, shared by every agent
  board/seq                          the board counter
  board/archive/<project>/<id>.md    closed projects
  board.html                         the read-only page for people
  locks/<agent>.notes.lock           lock files (section 1.1), never deleted
  locks/<agent>.ledger.lock
  locks/<agent>.seq.lock
  locks/board.lock
```

- The store is the nearest `.libellus/` walking up from the working directory,
  or the folder named by `$LIBELLUS_DIR`. An empty `LIBELLUS_DIR` is treated
  as unset. `libellus init` creates it. A folder
  set as `LIBELLUS_DIR` with no `agents` directory is not a store: calls fail
  and say to run `libellus init`. No tool creates a store by accident.
- `<agent>` and every id segment are slugs: `[a-z0-9][a-z0-9-]*`, at most 64
  bytes. An id has at most two segments (`retry/post-question`). A Windows
  device name (`con`, `prn`, `aux`, `nul`, `com1` to `com9`, `lpt1` to `lpt9`)
  is refused as an agent name or id segment on every platform, so a store
  stays portable. A note file with such a name is skipped by `ls` and `brief`
  with a warning. An id made from a summary that would be one gets `-note`
  added (`con-note`).
- On Unix the folders are created mode 0700 and files 0600.
- A path component that is a symlink is refused, including `ledger.jsonl`,
  `notes/` and `archive/`. A `.libellus` found while walking up that is a
  symlink or a file is an error; the walk does not carry on to a parent store.
  A regular file that is not a note in the notes folder is an error. A fifo
  or other non-regular file is not opened: `ls` and `brief` skip it and warn,
  and `check` reports it.

### 1.1 Locking

Writers that read, check and then write hold an operating-system lock on
one file under `locks/`:

| Lock | Held by |
| --- | --- |
| `<agent>.notes.lock` | resolve (each item of a batch) and promote, from reading the note to rewriting it |
| `<agent>.ledger.lock` | spend, archive, and the locked ledger read of `libellus_ledger` and the brief |
| `<agent>.seq.lock` | taking note numbers for a note or a batch |
| `board.lock` | every board write, from the read to the last write and the page |

The lock is `flock(fd, LOCK_EX | LOCK_NB)` on Unix and `LockFileEx` with
`LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY` on the whole file on
Windows, on the lock file opened read-write (created when missing, 0600)
and kept open while held. A busy lock is retried with a sleep of 1 to 10 ms
for up to 8 seconds, then the call fails with `<path> is locked by another
libellus process. Retry shortly.` Any other error names the path. The
kernel releases the lock when the holder closes the file, exits or is
killed, so there is no stale lock, no pid or age in the file, and nothing to
clear by hand. Lock files are empty and are never deleted: removing a locked
file lets one writer lock the old file while another locks a new one. A
symlink or non-regular file at a lock path is refused. `check`, `doctor` and
the reaper treat `locks/` as part of the store and leave it alone.

Locks are advisory: an agent that edits the files by hand takes none.

Files from 1.3: 1.3 locked with a file `.<name>.lock` beside what it
guarded (with a `.<name>.lock.break` guard), created exclusive and deleted
on release. 1.4 never uses those names, so one left in a store blocks
nothing. `doctor` lists them under `stray_files`, and `check` (or `doctor
--fix`, or the brief's own clean-up) deletes them. Running 1.3 and 1.4
writers on one store at the same time is not supported: they take
different locks.

Network file systems: `flock` on NFS is emulated with byte-range locks or
local to one client on some setups, and SMB clients differ in how they map
it. Two writers on different machines may then both get a lock. `doctor`
has a `file_system` check that warns (and still passes) when the store is on
a network file system: on macOS a mount without `MNT_LOCAL` (autofs trigger
points aside), on Linux x86_64 and aarch64 an `f_type` of NFS, SMB, CIFS,
SMB2, 9P, AFS, Coda or Ceph, on Windows a UNC path or a drive that
`GetDriveTypeW` calls remote. Other platforms are not checked.

Temp files (`.<name>.tmp-<pid>-<n>`) are judged by age only: one older than
an hour is abandoned and `check` removes it. A write holds its temp for
milliseconds. A writer paused for longer (a laptop asleep mid-write) only
loses that write: its rename or link fails with an error and nothing else
changes, since temp names are never reused.

## 2. Notes

```markdown
---
kind: question
status: open
summary: Does retry apply to POST?
agent: main
created: 2026-11-25T02:05:00Z
evidence: [trammel:plan-3/step-2, chisel:tests/net.rs]
tags: [net, retry]
stamp: sha256-c1:<64 hex digits>
---

The decision note says GET only, but the client retries every method.
```

Frontmatter is a flat subset of YAML (`key: value`, lists written `[a, b]`).
A note saved with CRLF line endings is read as if it had LF. Reading does not
rewrite the file; the next resolve or promote writes it with LF.

| Field | Required | Meaning |
|---|---|---|
| `kind` | yes | `decision`, `dead-end`, `question`, `finding`, `context` |
| `status` | yes | `open` or `resolved`. Default: open for a question, resolved otherwise |
| `summary` | yes | One line, up to 200 characters, no leading or trailing space. A longer one sent to `libellus_note` is cut (below) |
| `agent` | yes | The owning agent. A file whose agent is not the caller is an error |
| `created` | yes | UTC, `YYYY-MM-DDTHH:MM:SSZ`. Resolve and promote leave it unchanged |
| `seq` | no | Whole number. New notes get the next value for that agent. Older notes omit it |
| `superseded` | no | `true` when the note was marked replaced. Absent means it was not |
| `evidence` | no | Pointers, each `tool:reference` (see below) |
| `tags` | no | Slugs |
| `promoted` | no | Relatum note id, or `docs:decisions/<slug>.md` / `docs:invariants.md#<slug>` written by `libellus_promote` (targets are exclusive: one promotion target per note) |
| `lane` | no | A slug: the lane (or scope) the note belongs to. Since 1.9.0 |
| `renewed` | no | UTC time an open question was last kept (asked again). Since 1.9.0 |
| `expired` | no | UTC time an unanswered open question was closed by expiry (`LIBELLUS_EXPIRE_DAYS`). `status` is `resolved`; `libellus_resolve keep` reopens it and clears `expired` |
| `attempt`, `failure_class`, `next_role`, `brief_attribution_checked`, `failing_command`, `error_signature`, `causal_fact`, `forbidden_dead_end`, `guardrail`, `target_scope` | no | Optional `FailureCapsule` fields on `kind: dead-end` notes (10 single-line fields, at most 12 lines with `---` delimiters; when any is present, the first 4 are required and `brief_attribution_checked` must be `true`) |
| `stamp` | no on read, always written | The note's Sigillum stamp (section 2.1) |

Libellus writes the keys in the order of this table: `kind`, `status`,
`summary`, `agent`, `created`, then `seq`, `superseded`, `evidence`, `tags`,
`promoted`, `lane`, `renewed`, `expired` and capsule fields when set, and
`stamp` last, just before the closing `---`. Reading accepts any order. A note
written by 1.8.0 or earlier has no `lane`, `renewed`, `expired` or capsule
fields and reads, renders and stamps exactly as before; 1.7+ readers keep new
frontmatter lines as unknown keys.

Unknown keys (since 1.7.0). A frontmatter line whose key this version does not
know, written by a newer Libellus or another tool, is kept: read as is, kept
verbatim and in order on every rewrite (resolve, supersede, promote's
`promoted` update), and covered by the note's stamp like any other line. Each
is written back just after the known key it followed when read (first, if it
came first); one whose known key is no longer written goes after the known
keys. `stamp` stays the last line. `check` lists each in `warnings`
(`libellus:<agent>/<id>: unknown key <k>, kept`) and still succeeds; doctor's
`store_files` check warns and passes. An unknown key is a lowercase letter,
then lowercase letters, digits, `_` or `-`, at most 64 bytes. Libellus 1.6
and earlier refuse a note with an unknown key, so this rule holds from 1.7.0.

A malformed line (not `key: value`, or an unknown key that is not that
shape), a duplicate key (known or unknown), a bad value of a known key, a
bad pointer, a bad tag, a missing field, a `created` value that is not
`YYYY-MM-DDTHH:MM:SSZ`, or an unclosed frontmatter is an error naming the
file. A repeated tag is stored once. A note file over
1 MiB is an error naming the file. The `body` argument is at most 20000 bytes,
the same cap as every other string argument. Creating an id that exists fails.
`libellus_get`
returns the whole body of a note under that cap. `libellus_ls` keeps at
most 4000 characters of a body as whole lines, then whole sentences of the
next line (a sentence ends at `.`, `!`, `?` or `;` and a space), never part
of a word, and sets `truncated` and `rest` (`<n> more characters:
libellus_get --id <id>`) on that note. A note whose `agent` field
does not match the folder is skipped by `ls` and `brief` with a warning, and
`check` reports it. `get` still refuses it. A note file whose name is not one
or two slugs, and anything in the notes folder that is not a regular file
(a fifo, for example), is skipped the same way. A symlink is still an error.

Notes with `seq` keep the order of that number. Notes without `seq` are
ordered by `created`, then by id. The two runs are merged by `created`:
inside one second, a note with `seq` is newer than a note without it. A
`seq` order that disagrees with `created` (a clock step, a hand-written note)
keeps the `seq` order and does not fail. `seq` comes from `agents/<agent>/seq`. A missing
counter starts at the highest `seq` already stored, or 0. A damaged counter
is an error and is not reset. Resolve and promote leave `seq` unchanged.

`libellus_resolve` sets `status` to `resolved` and appends one line to the
body, keeping the old body:

```
Outcome: No, GET only.
```

The outcome is one line, at most 200 characters, with no leading or trailing
space. A note that is already resolved is an error, and the file is not
changed, unless the call passes `supersede` or the outcome starts with
`SUPERSEDED:` or `REVERSED:`. That call sets `superseded: true`, appends the
outcome, and is allowed on a note that is already resolved. The replacement
is atomic.

Retiring (since 1.9.0). A retired note is resolved, `superseded: true`, and
its body ends `Outcome: SUPERSEDED: by <id>` (the note that retired it). It
leaves the brief and stays readable by id. Two writes retire:

- `supersedes: [ids]` on `libellus_note` (single or per batch item) retires
  those notes after the new note is written. Each id must be one of the
  agent's notes; an unknown id refuses that item alone (`refused`), before
  anything is written. A note already retired is left as it is.
- The state slot: `context` is the agent's one current state. Writing a
  `context` note retires every older `context` note of that agent that is
  not yet retired, in the same call. A state is one thing: in a batch, a
  `context` item takes the slot only when it is the batch's only `context`
  item. Two or more `context` items in one batch take no slot and retire
  nothing: they are written as plain context notes, as 1.8 did, and
  `warnings` says so and how to write a state. A `context` item tagged
  `from-compact` is a compaction line (Mem-Harness 0.2.0 to 0.11.0 tag the
  lines they save after a compaction so): in the single form and in any
  batch, whatever the count, it is written as a `finding` (tag kept), takes
  no slot, retires nothing, and the reply has one `warnings` line saying so.
  The brief treats a stored `context` note tagged `from-compact` (written by
  1.8) as no state: it is never "Current state" and never retired as one.
  `supersedes` on an item works in any
  batch. The reply lists what was retired under `retired`; a retire that
  fails is a `warnings` line, and the new note stays written.

A long summary (since 1.9.0). A summary sent to `libellus_note` over 200
characters is not refused: it is cut to at most 197 characters at the end of
a word (at a character when no space lies in the second half), a trailing
`,`, `;` or `:` is dropped, and `...` is added. The whole text as sent becomes
the body's first paragraph, before the body sent. The reply's `warnings`
says so (`summary was <n> characters, over 200: cut at a word end; the whole
text opens the body`, prefixed `notes[<i>]: ` in a batch). A batch never lands
partly for this. Other faults of a summary (empty, more than one line, a
control character, leading or trailing space) still refuse the item.

Lanes and keep (since 1.9.0). `libellus_resolve` with `lane` resolves every
open question whose `lane` is that slug, with `outcome` (default `Closed with
lane <lane>`); a lane with no open question is an error naming the lanes that
have some. `libellus_resolve` with `keep: [ids]` sets `renewed` to now on each
open question named: its age for "Old questions" (section 6, brief) starts
again. Anything that is not an open question is refused alone. `lane` and
`keep` each stand alone: neither takes `items`, `id` or `supersede`.

Evidence pointers: `<tool>:<reference>`, the tool a slug, the reference up to 200
characters with no whitespace, commas or brackets. Libellus does not check that
the reference resolves. It is a pointer. `adsertio:<claim-id>` points at a claim
in Adsertio, which reads the actual evidence.

A note is a fact, not a document: keep the body under about 300 words.

### 2.1 Stamps

`stamp` is the [Sigillum](https://github.com/IronAdamant/Sigillum)
`sha256-c1` stamp (`sha256-c1:` and 64 lowercase hex digits) of the note
file's text with the `stamp:` line removed: the whole line, its newline
included, wherever it sits in the frontmatter. CRLF is read as LF first.
c1 also ignores line endings, trailing spaces and tabs, trailing blank lines
and a leading byte order mark, so an editor that only changes those does not
change the stamp. Every write Libellus makes to a note writes a fresh stamp:
create, resolve (also with supersede) and the `promoted` update.

On read, a note whose file no longer matches its stamp is `drifted`: it was
changed outside Libellus. It is still read as written, never refused or
repaired, and its next write stamps it again. A note with no `stamp`
(written before 1.6.0) is read as before, with no `drifted`, and gains a
stamp on its next write. A `stamp` value that is not a Sigillum stamp, or
one of another scheme (`sha256:` or an unknown one), is an error naming the
file, like any bad value. Stamps are always stored whole, never as bare hex.

A note's pointer is its `ref`: `libellus:<agent>/<id>`, the pointer syntax
of evidence. The hashing and stamp code is `src/velum/` (`crypto.rs` and
`stamp.rs`), a verbatim subset copy of Velum's core; `tests/velum_copy.rs`
checks its pinned SHA-256 hashes and runs Sigillum's conformance vectors
against it.

## 3. Ledger

1.5.0 adds four optional fields to a ledger line: `cache_read`,
`cache_write` (whole numbers), `context` (the agent's context size at that
request) and `key` (1 to 128 visible characters, no quote or backslash; a line
whose key is already in that agent's ledger is not written). They are written
only when set, so a line typed the 1.4 way is unchanged. `ledger.meta` also
holds `cache_read` and `cache_write`, read as 0 when absent.
`libellus spend --stdin` writes many lines under one lock per agent, all or
nothing. Meter readings are `.libellus/readings.jsonl`, one object per line:
`{"ts":"2026-11-29T06:28:00Z","limit":"weekly","percent":87}`, under
`locks/readings.lock`.

### 3.1 Outcomes and quality KPIs

Task outcomes live in `.libellus/outcomes.jsonl` under `locks/outcomes.lock`
(16 MiB file cap, 64 KiB line cap). The file is opt-in: read calls (`libellus
ablation`, `libellus_ledger` with `ablation: true`) never create `.libellus/`
or `outcomes.jsonl`.

Record outcomes via `libellus outcome` (CLI flags or `--stdin`) or MCP
`libellus_ledger` with `outcome: {task_id, risk_tier, gen1_pass, ...}` (alone).
Outcomes are keyed by `task_id`: a repeat `task_id` is skipped on write and
counted once on read.

`libellus ablation [--risk_tier R0|R1|R2] [--json]` and `libellus_ledger`
`ablation: true` compute aggregate quality KPIs across recorded outcomes (there
are no A/B arms): `gen1_pass_rate`, `gen2_pass_rate`,
`mechanical_capture_ratio`, `critic_precision` (with `< 0.80` alert),
`prefill_to_decode_ratio` by risk tier (cross-referencing spend ledgers when
omitted; unreadable ledgers are listed in `warnings`), and a 30-task zero-catch
pruning report for playbooks and lenses. Without `--json`, `libellus ablation`
prints a compact text summary; when empty, the JSON report includes `why_empty`.

One JSON object per line, appended, never rewritten:

```json
{"ts":"2026-11-25T02:07:00Z","agent":"main","task":"retry","step":"plan","model":"x","tokens_in":1200,"tokens_out":300,"cost_micro_usd":15000,"note":"first pass"}
```

`step`, `model` and `note` are optional, and are strings when present; any
other type is a corrupt line. The three numbers are whole numbers
(unsigned, up to 64 bits); `cost_micro_usd` is millionths of a US dollar. Sums use
checked arithmetic. A spend checks the new total before it appends, and does
not append when the total would overflow. Under the lock it uses
`ledger.meta` when that cache still matches the file, and otherwise reads
the ledger once. The returned count includes the line just written. A line that is
not JSON, or that has an unknown field, fails every read and every append.
A line whose `agent` is not the folder, whose `task` or `step` is not a slug,
or whose `ts` is not `YYYY-MM-DDTHH:MM:SSZ` is left out of the totals.
`check` names that line. A file that ends in a partial line is still read:
the torn line is not counted, `check` names it and says to finish or delete
it, and `spend` will not append until that is done. A symlink ledger, or a
ledger that is not a regular file, is refused for both read and append.
A ledger over 32 MiB, or a line over 64 KiB, is an error and is not read.
`spend` refuses before an append would pass 32 MiB, and the file is unchanged.
`libellus_ledger` with `archive: true` (CLI `libellus ledger --agent A
--archive`) renames `ledger.jsonl` to
`archive/ledger-YYYYMMDDTHHMMSSZ.jsonl` (digits, `T`, and `Z` only, so the
name is safe on Windows) and starts a fresh ledger. The old file is kept and
is not included in later totals. `check` reads archives and does not apply
the 32 MiB cap to them. A damaged archive fails `check`.

`brief` still returns the notes when a ledger cannot be read (over the cap,
a line over 64 KiB, a fifo, a symlink, or a corrupt line). Costs are then
empty and `ledger_error` names the file. `ledger`, `spend`, and `check` still
fail on that file. A damaged ledger is not repaired.

A failed `spend` write truncates its own partial line back off the file. A
kill during the write can still leave a torn line. The next `spend` will not
append until that line is finished or deleted. `brief` keeps working and
names the torn line.

`spend` keeps totals in `ledger.meta` beside the ledger. It uses that cache
only when the file length and the last line still match, so a later spend
does not parse the whole file. Per-task totals are kept for up to 64 tasks.
With more tasks, `spend` still reads the ledger to total that one task, and
it does not rewrite a row for every task. The cache is not the ledger. A hand
edit that keeps the same length and the same last line is not seen by `spend`
until `brief`, `ledger`, or `check` reads the file and rewrites the cache. A
damaged cache is ignored. A ledger that is intact but whose running
total overflows is reported by `ledger` and `brief` as `ledger_error` with the
line number in the file (left-out and torn lines count); totals stop before
that line. `ledger` keeps a left-out line warning beside the overflow,
joined with `; `. `check` and `spend` name the same line. `check` fails on
that ledger.

`libellus_ledger` returns `agents`, `entries`, `tokens_in`, `tokens_out` and
`cost_micro_usd`. With no `task`, it also returns `by_task`, every task,
sorted by name. With no `step`, it also returns `by_step`. A spend with no
step is keyed `""` in `by_step`. The brief's `by_task` is not this full map:
it keeps the newest tasks, up to `max_items`, and reports how many were left
out. Grouping walks each entry once.
With no `agent`, it sums every agent folder and names those agents. `task` and
`step` filters must be slugs. `LIBELLUS_AGENT` does not fill `agent` here:
omitting it means every agent.

## 4. Promote

`libellus_promote` copies one private note into Relatum. It does not run the
`relatum` program, and it does not create `.swarmnotes/`.

The Relatum store is `$SWARMNOTES_DIR` when that is set and non-empty, otherwise
the nearest `.swarmnotes/` walking up from the working directory. If neither
exists, the call errors and tells the caller to run `relatum init`.
`SWARMNOTES_DIR` is the host's explicit choice and may lead through a
symlink. A `.swarmnotes` found by walking that is a symlink or a file is
refused, and the walk does not carry on to a parent store.

Kind mapping:

| Libellus kind | Relatum kind |
|---|---|
| `decision` | `decision` |
| `context` | `context` |
| `finding` | `finding` |
| `dead-end` | `attempt` |
| `question`, once `resolved` | `finding` |

An open question is refused. Other kinds may be promoted while open.

The new id is `<scope>/<libellus-id>`. Each segment matches Relatum's rule
`_?[a-z0-9][a-z0-9-]*`. `..`, an absolute path, a symlink inside the store,
and a Windows device name as a scope segment are refused.
The file is markdown with Relatum frontmatter (`kind`, `summary`, `author`,
`updated` as `YYYY-MM-DD`, `tags`, `source`, `source_stamp`, in that order),
created with a hard link so an existing
file is never replaced. `author` is the agent name. The body is the Libellus
body, or the summary when the body is empty. Evidence pointers are appended
as `Evidence: ...` because Relatum has no evidence field. If that id is taken,
the last segment gains a suffix `-2`, `-3`, and so on. Relatum reads a value
shaped `[...]` as a list, so a summary that starts with `[` and ends with `]`
is written with a trailing `.` to stay a string.

Promote holds the agent's notes lock (section 1.1), as resolve does, from
reading the note to rewriting it, so a concurrent resolve or second promote
is never lost.

`source` is the Libellus note's ref, `libellus:<agent>/<id>`.
`source_stamp` is the Libellus note's stamp after promotion: the stamp of the
note with `promoted` set to the Relatum id it actually got (a suffixed id
included). So the Libellus note keeps exactly that stamp until its next
change, and a later mismatch means the private note changed after it was
shared. A drifted or unstamped note is promoted as it now reads, and the
update stamps it.

Then `promoted` on the Libellus note is set to that Relatum id, and the note
is stamped again, atomically.
If the Relatum write succeeded and this update fails, the error names both
paths. A second promote of a note that already has `promoted` is an error
naming that id, and it does not write another Relatum file.

## 5. Board

Notes are private per agent. The board is the one deliberate shared part of
the store: a tree of tasks that every agent in the store reads and changes.
A main agent plans a project and assigns subtrees to sub-agents (`owner`);
each agent ticks off its own tasks; parents close by themselves. Trammel
plans code changes in dependency order and verifies them. The board is the
agents' own working task list.

### Task files

One file per task, `board/<id>.md`. `<id>` is one slug (not a Windows device
name), unique on the live board. A task has no body.

```markdown
---
title: Write the docs
status: doing
parent: release-1-3
owner: sub-2
created: 2026-11-26T01:00:00Z
updated: 2026-11-26T02:10:00Z
updated_by: sub-2
seq: 14
outcome: README and SPEC done
evidence: [adsertio:claim-7, trammel:plan-3/step-2]
---
```

| Field | Required | Meaning |
|---|---|---|
| `title` | yes | One line, up to 200 characters, no leading or trailing space |
| `status` | yes | `todo`, `doing`, `blocked`, `done` or `dropped`. The first three are open |
| `parent` | yes | A task id, or empty for a top-level project |
| `owner` | yes | The agent that does it |
| `created`, `updated` | yes | UTC, `YYYY-MM-DDTHH:MM:SSZ` |
| `updated_by` | yes | The agent that made the last change |
| `seq` | yes | Creation order from `board/seq`. Siblings are listed by it |
| `closed`, `closed_by` | when closed | Set exactly when the status is `done` or `dropped`. `closed_by` is an agent, or `children` |
| `outcome` | no | One line, like a resolve outcome |
| `waits_on` | no | Free text, a task id, or a typed edge `<kind>:<task-id>`. Free text containing a colon (e.g. `blocks: release until CI is green`) is kept as plain text |
| `edges` | no | Typed directed edges: `<kind>:<task-id>` where `<kind>` is `blocks`, `validates`, `discovered-from`, `root-cause`, or `supersedes` |
| `evidence` | no | Pointers, `tool:reference`, as in notes |
| `stalled` | no | UTC time a stale `doing` task was moved to `blocked` by expiry (`LIBELLUS_STALL_DAYS`); cleared by any status change |
| `archived` | no | UTC time a stale open project was archived by expiry (`LIBELLUS_ARCHIVE_DAYS`); cleared by `restore` |

Parsing is as strict as a note: a malformed line, a repeated key, a bad
value of a known key, a missing field, an open status with `closed` set, or
text after the frontmatter is an error naming the file. An unknown key is
kept on every rewrite, as in a note, and `check` warns
(`board task <id>: unknown key <k>, kept`). A task file over 64 KiB is an
error. `children` cannot be an owner or a writer. The tree is at most 6
levels deep (a project is level 1). A parent loop or a deeper chain, which
only a hand edit makes, is an error. A task whose parent is missing (a write
cut short) is shown as a top-level task, and `check` names it. The counter
follows the note counter: under the board lock, a missing `board/seq`
starts at the highest `seq` on the board, and a damaged one is an error.

### Rules

- A task cannot be `done` while it has an open child. The error names the
  open children.
- Dropping a task drops its open descendants (`closed_by` is the agent).
  Its done descendants stay done.
- Closing: when a task becomes done or dropped, or is removed or moved away,
  and every child of its parent is done or dropped with at least one done,
  the parent becomes `done` with `closed_by: children`. This repeats up to
  the project. All children dropped closes nothing.
- Reopening: an open task (set back to todo, doing or blocked, added, or
  moved) under a parent with `closed_by: children` reopens that parent as
  `doing`, and so on up. A parent closed by an agent is not reopened: that
  call is an error and says to reopen the parent first.
- Archive: when a project (a top-level task) closes, its whole subtree moves
  to `board/archive/<project>/`, or `<project>-2` and so on when that
  folder is taken. Archived tasks keep their files for history and the
  page. They are never in the brief, cannot be changed, and their ids can
  be used again on the live board.
- Any agent may change any task. `updated_by` records who. Passing
  `if_assignee` on a `set` op performs a compare-and-swap check (no expiry):
  the op succeeds only if the task's current `owner` matches `if_assignee`.
- Typed edges order work in prerequisite -> dependent order: `blocks:b` and
  `root-cause:b` on `a` mean `a -> b` (a root cause is fixed before what it
  causes); `validates:b`, `supersedes:b`, and plain `waits_on: b` on `a` mean
  `b -> a`. `discovered-from:b` records provenance and is not a dependency.
- The board cannot lock itself on load: a cycle, dangling edge, or malformed
  edge already on disk is reported in `warnings` while the board still loads
  and accepts ops (including the op that clears it). Only a cycle closed by a
  new edge is refused. An existing edge into an archived project does not fail
  later `set` ops; only newly given edges must name a task on the live board.
- Expiry by default (run on `libellus_brief`): an open question not answered or
  kept for `LIBELLUS_EXPIRE_DAYS` (default 7) closes as `resolved` with
  `expired` set (`libellus_resolve keep` reopens it); a `doing` task unchanged
  for `LIBELLUS_STALL_DAYS` (default 7) moves to `blocked` with `stalled` set;
  an open project with no change for `LIBELLUS_ARCHIVE_DAYS` (default 7) moves
  to `board/archive/` with `archived` set (`libellus_plan restore` brings it
  back). Each switch accepts 0 for never. Swept items are announced once in
  that brief (at most 5 newest per kind, with count and reopen/list calls).
  Because `libellus_brief` runs the expiry sweep, it is not marked read-only.
  Empty `Open questions`, `Recent decisions`, and `Dead ends` headings are omitted from the brief.

### libellus_plan

`{agent, ops?, outline?, parent?, replace?, restore?}`. `ops` is up to 100
operations, applied in order. `restore` stands alone and brings one archived
project folder back onto the live board (clearing `archived`, reopening a
closed project as `todo`, and refusing if any task id clashes with the live
board):

```json
{"add": {"title": "Write docs", "id": "docs", "parent": "rel", "owner": "sub-2", "status": "todo"}}
{"set": {"id": "docs", "status": "done", "title": "...", "parent": "", "owner": "main", "outcome": "...", "evidence": ["adsertio:claim-7"]}}
{"remove": "typo-task"}
```

`add` needs `title`. Without `id`, the id is made from the title, with
`-2`, `-3` and so on when taken. `owner` defaults to the caller, `status` to
`todo`. `set` needs `id` and at least one other field. `parent: ""` makes a
task a project; a move may not put a task under itself or past depth 6. An
empty `outcome` clears it; `evidence` replaces the list. `remove` is only
for a `todo` task with no children (a mistake); otherwise set `dropped`.
Each op has exactly one of `add`, `set`, `remove`.

`outline` adds a tree in one call, after the ops. With `parent`, its top
lines go under that task; otherwise they are new projects. Grammar:

```text
outline = line *( "\n" line )
line    = blank / indent "- [" box "] " title
indent  = *( "  " ) / *( "\t" )      ; one level per two spaces or per tab
box     = " " / "x" / "~" / "!" / "-"  ; todo, done, doing, blocked, dropped
```

Blank lines are skipped and CRLF is read as LF. The first line is not
indented, and a line is at most one level below the line above. Anything
else is an error naming the line: an odd number of spaces, tabs and spaces
mixed, any other box (`[X]` too), another bullet, no space after the box,
an empty or over-long title, or a seventh level. An outline creates at most
200 tasks. An `[x]` parent with an open child is an error.

`replace` (since 1.9.0) names a project; `outline` is then its whole new task
list, in order, and `parent` is not allowed. The list may be an outline or
plain lines: each line may start with `- `, `* `, `+ ` or `1. ` (or `1) `),
then a box or none, then the title; indentation is as in an outline. Each
line, top to bottom, is matched by title (case, runs of spaces and a closing
full stop aside) against the project's tasks not matched yet, open ones
first: a match is **kept**, moved under its new parent when that changed, and
set to the line's box when it has one (no box: its status stays). A line with
no match is **added** (no box: `todo`). Every open task of the project the
list leaves out is **closed**: dropped, with the outcome `Left out when the
project's list was replaced` (its open descendants with it). Closed tasks the
list leaves out stay as history. Kept, added and left-out tasks take new
`seq` values in list order, the left-out after the list, so the tree lists
in the order given. The usual cascades and the archive follow: a list that
is all done closes and archives the project. A task that is not top-level is
an error. The reply adds `kept` and `closed` (left out) to the fields below;
`added` lists the new tasks.

The call takes the board lock, reads the board, applies every op to a copy
in memory, settles reopening, checks that no closed task has an open child,
settles closing, and only then writes. Any error means no file changes, and
the error names the op (`ops[3] (set "x")`) or outline line. Writes are new
and changed task files (`overwrite = false` for a new task), then removed
files, then archive moves (renames). A kill during the writes can leave some
written: each file is whole, `check` names what is out of step (an open
child under a closed parent, a closed project still on the live board, an
orphan), and the next `plan` call archives a closed project left behind.

The reply lists only what changed: `added` (ids, in order, so an outline's
ids are known), `kept` and `closed` (`replace` only), `updated`, `removed`, `closed_by_children`, `reopened`,
`dropped`, `archived` (`{project, folder}`), `files_written`, and `html` (the
page path) or `html_error`. A failed page write does not undo the board
write.

Locking: one board lock, `locks/board.lock`, the same operating-system
lock as notes (section 1.1), held from the read to the last write and the
page. Not
a lock per task: an op reaches ancestors (closing and reopening), descendants
(dropping) and whole projects (archive), and which tasks those are is only
known after the read. One lock makes read, check and write one step, so two
agents ticking the last two children at once close the parent exactly once
and lose no update. Board writes queue for milliseconds. Reads take no lock;
every file is replaced whole, so a reader sees each task before or after a
change.

### libellus_board

`{agent, owner?, project?, open_only?, include_archived?}` returns `text`,
the tree as checkbox markdown (`- [~] id: title`, two spaces per level,
` @owner` when the owner is not the caller, ` -> outcome` when set),
`counts` per status for the live board, and `shown`. `open_only` defaults
to true. `owner` keeps that agent's tasks and their parents. `project` keeps
one project; a project that is not live is an error unless
`include_archived` is set, which appends each archived project as
`archived <folder>:` and its tree. `text` is cut at 16 KiB on a line
boundary and says so. When a shown project has had no change anywhere in it
for `LIBELLUS_PROJECT_DAYS` (default 3), one line follows: `Possibly stale,
no change for <d>d or more: <id> (<age>), ...` with the calls that replace or
close it, and the JSON has `stale_projects` (ids).

### In the brief

`## Board` comes after `## Current state`. It lists the caller's open tasks
that have no open children (a parent with open children closes by itself),
`doing` first, then `blocked`, then `todo`, each as
`- [~] project > task > sub: Title (5d)`, capped by `max_items`; the age is
the time since the task's `updated`. A `doing` task unchanged for
`LIBELLUS_DOING_DAYS` (default 3) or more ends `(5d, stale)`, and one
`Stale: <n> doing task(s) unchanged for <d>d or more` line follows the list.
Then each project (since 1.9.0), possibly stale ones first, capped by
`max_items`: `- project <id>: <title>, <n> open (<age>)`, the age being the
newest `updated` anywhere in the project. A project with no change for
`LIBELLUS_PROJECT_DAYS` (default 3) or more ends `(<age>, possibly stale: no
change for <d>d or more, not shown as work)`: its tasks are left out of the
caller's list and of the blocked list, and one line gives the calls to
replace its list (`libellus_plan replace=<id> outline=...`) or close it
(`set` status `dropped`). Then one line of counts for the whole board and the number of archived
projects. Blocked tasks owned by others end in their age too. The JSON has
`board` (`tasks` with `updated` and `stale`, `open_mine`, `stale_mine`,
`blocked_others`, `projects` (`{id, title, open, changed, stale?}`), `counts`, `archived_projects`). A board
that cannot be read sets `board_error` and keeps the notes. With the `board`
group off, the section is left out.

### board.html

After every board write, under the board lock, `.libellus/board.html` is
written again (atomically). `libellus board --html [--out PATH]` writes it on
demand. One file, inline CSS, no scripts, no links to anything outside it:
it works offline, needs no JavaScript (collapsing is `<details>`), follows
`prefers-color-scheme` and fits a phone. It has a banner saying the page is
read-only and how to ask for a change ("ask your agent, for example: review
task <id>"), each project's progress (done/total over the tasks under it,
not counting the project itself or dropped tasks), a kanban of `todo`,
`doing`, `blocked` and `done` tasks (projects are in the progress list, not
the columns) with dropped tasks collapsed below, the tree
with disabled checkboxes, each agent's open questions (id and summary only),
archived projects collapsed at the bottom, and the generation time and store
path in the footer. Each task shows id, title, owner, status, updated time
and writer, outcome and evidence. Every value is HTML-escaped (`&`, `<`,
`>`, `"`, `'`).

Cost: every board read is O(tasks): each file is read once (in parallel
above 128 files) and the tree is one index. A write also reads the archive
and every agent's notes for the page.

## 6. MCP tools

All arguments are checked against the tool's schema. Unknown arguments, wrong
types, missing required arguments and values outside an `enum` are errors with
`isError: true`.

- `libellus_note` `{agent, kind, summary, body?, id?, status?, evidence?, tags?,
  lane?, supersedes?}` returns `{ref, id, kind, status, stamp}`, with
  `retired` (ids) when it retired notes and `warnings` when a summary was cut
  (section 2). Without `id`, one is made from the summary.
  Or `{agent, notes}`: up to 50 notes, each `{kind, summary, body?, id?,
  status?, evidence?, tags?, lane?, supersedes?}`, never mixed with the single-note fields.
  Every item is checked before anything is written (its fields and types,
  the summary's shape, a taken id, an id twice in the batch, an unknown id
  in `supersedes`). A summary over 200 characters is cut, not refused. A bad item
  is refused alone and the good items are written in order with
  `overwrite = false` and `seq` numbers taken in one locked step. The reply
  is `{written, ids, notes: [{id, ref, stamp}], retired?, warnings?}`; when items were refused it
  opens with `partial` (`wrote <n> of <m> notes; <k> refused and NOT
  written (see refused). Send only those again, fixed.`) and ends with
  `refused: [{index, start, reason, limit?}]`: the item's place in the
  array, the first 60 characters of its summary (cut at a word, `...`), why,
  and the limit it broke (20000 for a string; since 1.9.0 a long summary is
  no longer a refusal). When every
  item is bad nothing is written and the call fails naming each
  (`notes[2] "<start>": <reason>`). The CLI exits 0 on a partial write. A
  write that fails part way stops the batch and the error names the notes
  already written, the items not tried and the items refused.
  A new open question is compared with the agent's open questions and the
  questions before it in the batch (section 7); each that looks the same is
  named in `similar` (`<new id>: similar open question <id>: <summary>`)
  with a `next` line. Nothing is merged or dropped. When the open questions
  cannot be read, `warnings` says the check was skipped and the note is
  still written.
- `libellus_get` `{agent, id}` returns the note, including `ref`, `body`,
  `evidence` and `tags`, and `stamp` when the note has one, with
  `"drifted": true` when the file no longer matches it (section 2.1).
  Missing, corrupt, a symlink, or a mismatched `agent` is an error.
- `libellus_resolve` `{agent, id, outcome, supersede?}` returns the updated
  note as `get` does, with its new `stamp`.
  Or `{agent, items}`: up to 50 `{id, outcome, supersede?}`. Every item is
  checked first (its fields, the outcome's limits, a missing note, an
  already resolved note without supersede, an id twice); a bad item is
  refused alone and the rest are resolved in order, each under the agent's
  notes lock. The reply is `{resolved, notes: [{id, ref, status, stamp,
  superseded?}]}`, with `partial` first and `refused: [{index, id, start,
  reason, limit?}]` last when items were refused, as for notes. Every item
  bad: nothing is written and the call fails.
  `supersede`, or an outcome that starts with `SUPERSEDED:` or `REVERSED:`,
  sets `superseded` and is allowed when the note is already resolved.
  Or `{agent, lane, outcome?}`: resolves every open question of the lane and
  returns `{lane, resolved, ids, outcome}`. Or `{agent, keep}`: up to 50 ids
  of open questions to ask again later; returns `{kept, ids, renewed}`, with
  `partial` and `refused` as above when some were not open questions.
- `libellus_ls` `{agent, kind?, status?, limit?, offset?, before_id?, bodies?}`
  returns `{notes, total, offset, returned, truncated, next_offset, next_before_id}`.
  Each note has `stamp` and `drifted` as in `get`.
  Notes are oldest first within the page. `limit` (default 50, minimum 1)
  keeps the newest page. `offset` 0 is the 1.0.0 page. `offset` counts back
  from the newest note that matches `kind` and `status`, or from the cursor
  when `before_id` is given. `before_id` is the stable cursor: only notes
  older in list order (`seq`, or `created` then id), so a note written
  between pages is not listed twice. The cursor is placed by that order, not
  by finding the note in the filtered list, so it still works after the note
  is resolved, filtered out, or deleted. `next_before_id` is
  `<id>@<created>@<seq>` (or `<id>@<created>` for a note without `seq`); a
  plain note id is also accepted while that note exists. `truncated` is true
  when another page remains. `next_offset` and `next_before_id` are null
  when it does not. `next_offset` is absolute: the `offset` to pass without
  `before_id` for the next older page, also on a page reached with
  `before_id`. Prefer `next_before_id` for the next call. `total` is the
  count that matches `kind` and `status`.
- `libellus_brief` `{agent, max_items?}` returns `board` (section 5), `open_questions`
  (the fresh ones, since 1.9.0), `open_questions_total` (every open question),
  `old_questions` and `old_questions_total`, `recent_decisions`, `replaced_decisions`,
  `dead_ends`, `recent_findings`, `context`, `costs`, `truncated`, `text` and
  `drifted` (the ids of drifted notes, only when there are any; the text has
  one `Drifted:` line naming up to 10 of them).
  `max_items` (default 5, at most 50) caps every section, including open
  questions and task costs. Items are newest first. Every note line ends in
  the note's age (`(45m)`, `(5h)`, `(3d)`, from `created`). `text` is at most
  8192 bytes and no line in it is ever cut: when it would not fit, it is
  composed again with fewer items per section and says `Brief shortened to
  <n> items per section`; only if one item per section still does not fit
  is it cut after a whole line, and it says so. `context` is the newest
  context note, with its body as whole lines and sentences up to 500
  characters (`truncated` when more is left); the text then has one line
  `<n> more characters of this note: libellus_get --id <id>`. When the agent
  wrote notes after it (any kind, not retired, written by a later call: a
  note stamped in the state's own second is not counted, and a batch is
  stamped with one time), the state line itself says
  so: `- <id>: <summary> (<age>; <n> later notes may overtake it. Write a
  fresh state: libellus_note --kind context)`, and `context` has
  `later_notes`. (1.8 put `This state is older than the newest decision` on
  a second line; `older_than_decision` is still in `context`.) A state is
  never shown as current when it is retired or old. Retired (section 2):
  `context` is null, `state_retired` is `{id, created}`, and the text says
  `- none current: the last state note, <id>, was retired by a later note
  (<age> old)` with the calls to read it and to write a fresh one. Older than
  `LIBELLUS_STATE_DAYS` (default 3 since 1.9.0, 7 before): `context` is
  null, `state_left_out` is `{id, created}` and the text says `- none shown:
  the newest state note, <id>, is <age> old, over <d>d (LIBELLUS_STATE_DAYS)`
  with the same calls. Only the newest context note is ever considered: an
  older one never comes back when the newest is retired or old.
  Open questions not asked for `LIBELLUS_QUESTION_DAYS` (default 3; asked is
  `renewed` when kept, else `created`) are old. The header counts the two
  apart, `## Open questions (<fresh> fresh, <old> over <d>d)` (just `(<n>)`
  when none is old), and lists the fresh ones. `## Old questions (<n>, not
  asked for <d>d): answer, drop or keep each` follows: up to `max_items`,
  longest waiting first, `- <id>: <summary> [lane <lane>] (<age>, kept <age>
  ago)`, then the calls `Answer or drop: libellus_resolve items=[...]` and
  `Keep (asked again in <d>d): libellus_resolve keep=["<id>"]`, and, when one
  has a lane, the call that closes it. A question with a lane shows
  `[lane <lane>]`. Retired findings and dead ends leave the brief. Open questions that look alike (section 7) fold into one line, the
  newest first, ending `[+<n> similar: <ids>]`; `open_questions` lists the
  newest of each group with the others under `similar`, and the header's
  `showing` counts every question on a shown line. `## Looks answered (<n>)`
  follows the open questions when an open question has a newer current
  decision that looks like its answer (section 7) or that names its id or
  `libellus:` ref in its body or evidence: at most three lines
  `- <question> (<age>): decision <id> (<age>) <summary>` and one line with
  the ready call, `If right, resolve: libellus_resolve items=[{"id":...,
  "outcome":"Answered by decision <id>"}]`. The reply's `looks_answered`
  lists up to `max_items` `{question, decision, outcome}`. Nothing is
  resolved by the brief. Replaced decisions are listed apart from current
  ones, with `(replaced, <age>)` in the text. Task costs are the newest
  spends, not the alphabetical prefix. A ledger read error sets `ledger_error`
  and does not drop the notes. Callers from 1.0.0 still find the old fields.
  The CLI prints `text`.
  `--host cursor` is a CLI flag only (it is not an MCP argument) and prints
  `{"additional_context": "<text>"}`. The text keeps the 1.0.0 headings and
  cost lines. A `Next:` line is added only when a question is still open or a
  decision or dead end has not been promoted. `text` is the short form (one
  line per item). The arrays are the same facts for a caller that parses
  fields. Both stay so a 1.0.0 caller keeps working.
- `libellus check` (a CLI command; over MCP the same scan is
  `libellus_doctor`'s `store_files` check) reads every note and ledger. It fails when a file is
  damaged, a note is over 1 MiB, a ledger total overflows, a note's `agent`
  field does not match its folder, a note id cannot be opened, a ledger line
  was left out of the totals, or a ledger ends in a partial line. `check`
  first deletes temp files over an hour old and lock files left by 1.3
  (section 1.1); the lock files in `locks/` are never touched. The success
  JSON lists `removed`.
  `check` also reads the board and its archive (section 5). A drifted note
  (section 2.1) is not a failure: the success JSON lists the refs of drifted
  notes in `drifted`. An unknown frontmatter key in a note or a board task
  (section 2) is not a failure either: `warnings` lists one
  `<what>: unknown key <k>, kept` line for each.
- `libellus_doctor` `{fix?}` returns `{ok, checks: [{name, ok, detail,
  fix}]}`: `version` (and platform), `agent` (`LIBELLUS_AGENT`), `store`
  (where, and whether `LIBELLUS_DIR` chose it), `writable` (a probe file
  made and removed with `write_atomic`), `stray_files` (temp files over an
  hour old and 1.3 lock files), `file_system` (warns, and passes, when the
  store is on a network file system, section 1.1), `store_files` (the
  `check` scan, read-only; drifted notes and unknown keys make it warn, and
  pass, naming them),
  `tool_groups` (the AGENTS.md line or the environment variables),
  `mcp_binary` (`libellus-mcp` next to the binary), `relatum` (the promote
  store; none found is ok and says so) and, on Windows, `path_length` (the
  store path plus about 100 characters, against the 260 limit). Each
  failing check has a `fix`. `fix: true` removes only those temp files and
  1.3 lock files, as `check` does. The CLI exits 1 when `ok` is false.
- `libellus_promote` `{agent, id, scope}` returns `{id, promoted, relatum_kind,
  path, ref, stamp, source, source_stamp}`: `ref` is `relatum:<new id>`,
  `stamp` the `sha256-c1` stamp of the whole Relatum file as written, and
  `source` and `source_stamp` what was written into it (section 4).
- `libellus_spend` `{agent, task, step?, model?, tokens_in?, tokens_out?,
  cost_micro_usd?, note?}` (at least one number) returns the task and agent
  totals.
- `libellus_ledger` `{agent?, task?, step?, archive?}` returns the totals
  described above. With `archive: true` it instead moves that agent's ledger
  into `archive/` and starts a fresh file, returning `{agent, archived,
  bytes}`. Archive needs `agent` (or `LIBELLUS_AGENT`) and takes no `task`
  or `step`.
- `libellus_plan` and `libellus_board`: section 5. They are the board group.

A batch argument (`notes`, `items`, `ops`) is a JSON array of objects whose
keys are checked like top-level arguments: an unknown key, a wrong type, a
missing required key or a value outside an `enum` is an error naming the
item. For `notes` and `items` that error refuses the item alone (see
above); for `ops` it refuses the call, because a plan's ops build on each
other (an add under a parent added earlier in the same call, a parent
closed by the children set before it) and half a plan is a wrong board. An
array over its `maxItems` refuses the call. The schema gives each item's properties (types, enums, required keys)
and `maxItems`, but not a description per field: a field means what the
same field means in the single form.

The definitions are kept small because a host sends them to the model on
every turn. `tests/surface.rs` fails when the compact JSON of the
`tools/list` array, every group on, passes 9,300 bytes, or the server
`instructions` reach 600 bytes. On the CLI it
is `--notes '<json>'` or `--notes-file PATH` (also `--items-file`,
`--ops-file` and `--outline-file`); the file is at most 4 MiB.

`LIBELLUS_AGENT`, when set and non-empty, fills a required `agent` that the
caller omitted. An explicit `agent` wins.

Groups: `core` (note, get, resolve, ls, brief, promote, doctor) is
always on; `ledger` (spend, ledger) and `board` (plan, board) can be
switched off. A hidden tool's call returns `isError`.

The choice is one line in the project's AGENTS.md `agent-tools` block:

```text
libellus: disable ledger
libellus: tools core, ledger
libellus: disable board
```

If `LIBELLUS_TOOLS` or `LIBELLUS_DISABLE` is set to a non-empty value, that
pair replaces the file line. `LIBELLUS_TOOLS` is the allowlist and
`LIBELLUS_DISABLE` is applied after it. Group names are comma-separated and
case is ignored, in the file line too (prefix, verb and group names). With no
store yet, the AGENTS.md read is in the parent of `LIBELLUS_DIR` when that is
set, else the nearest folder walking up from the working directory that has
an AGENTS.md. An unknown group, an empty list, or disabling `core` falls
back to the core tools only and says why in `initialize` and in `tools/list`.

`libellus hook` is a CLI command, not an MCP tool. It prints a snippet whose
job is to put the brief into the session at start and after compaction.
`--host` is `generic` (the default), `claude`, or `cursor`. `generic` prints
`libellus brief --agent NAME`. The cursor snippet is a sessionStart hook that
prints `additional_context`; Cursor's preCompact hook cannot put text back
into the model. `hook` reads its flags with the same rules as every other
command: `--name=value` works, and a flag given twice is an error.

The claude snippet has two Claude Code hooks, both in exec form (`command`
plus an `args` array), so no shell parses them and they run the same under
cmd, PowerShell and Git Bash:

- `SessionStart`, matcher `startup|resume|compact`, runs
  `libellus hook-run session-start --agent NAME`, which prints
  `{"hookSpecificOutput": {"hookEventName": "SessionStart",
  "additionalContext": <brief text>}}`.
- `SubagentStart` runs `libellus hook-run subagent-start`. It reads the hook
  JSON on stdin (at most 1 MiB), takes `agent_type` and `agent_id`, and
  names the sub-agent `<agent_type>-<id>`: the type made a slug (at most 40
  characters, `sub` when empty) and the last 8 letters and digits of
  `agent_id` after any `agent-` prefix, lowercased (`Explore` and
  `agent-abc123` give `explore-abc123`). It prints the same JSON with
  `"hookEventName": "SubagentStart"` and a context that starts with one line
  telling the sub-agent its Libellus name, to pass it as `agent`, and that
  its tasks are on the board, followed by that agent's brief. If the prompt
  that started the sub-agent names another Libellus agent (`sub-2`), the
  sub-agent uses that name and calls `libellus_brief` with it.

`hook-run` always exits 0 so a bad store or input never stops a session:
on malformed stdin, a missing agent or a store error it prints nothing on
stdout and one line on stderr. There is no SubagentStop hook: its output
does not reach the parent agent.

`libellus doctor [--fix]` prints the doctor JSON and exits 1 when a check
fails. `libellus board --html [--out PATH]` writes the page and takes no
other flag.

`init`, `check`, `mcp`, `serve-mcp`, `help` and `--version` take no arguments.
An extra argument is a usage error (exit 2).

## 7. Likeness

Two lines are compared as sets of content words: lowercase letters and
digits split on everything else, words of one letter and about a hundred
common English words (`the`, `should`, `does`, `which` and so on) dropped,
and a crude stem (`entries` to `entry`, `batches` to `batch`, `needed` and
`needs` to `need`). No model and no index: `src/similar.rs`, std only.

Two open questions look the same when they share at least three words, the
shared words are at least 70% of the shorter line and at least half of both
lines together, each side has no number the other lacks (`step 3` is not
`step 4`), and they are not the same words with one or two swapped on each
side (`show dropped tasks` is not `show done tasks`). A decision looks like
the answer to an open question when it is newer, shares at least three of
the question's words and at least two thirds of them, and names no number
the question does not.

The brief folds at most the newest 1000 open questions and checks them
against the newest 200 current decisions; older ones are listed as they
are. Every match is a suggestion: nothing is merged, dropped or resolved
because of one. `tests/field_1209.rs` and the tests in `src/similar.rs` hold
pairs that must match and pairs that must not.

Settings, read from the environment by the brief and `libellus_board` (whole days above 0; any
other value means the default):

| Variable | Default | Effect |
|---|---|---|
| `LIBELLUS_STATE_DAYS` | 3 (7 before 1.9.0) | A newest context note older than this is not shown as current: one line names it |
| `LIBELLUS_DOING_DAYS` | 3 | A `doing` task unchanged for this long is marked `stale` |
| `LIBELLUS_PROJECT_DAYS` | 3 | A project with no change in it for this long is shown as possibly stale, not as work |
| `LIBELLUS_QUESTION_DAYS` | 3 | An open question not asked or kept for this long is listed under "Old questions": answer, drop or keep |
| `LIBELLUS_EXPIRE_DAYS` | 7 | An open question not answered or kept for this long closes as expired, unanswered (0 = never) |
| `LIBELLUS_STALL_DAYS` | 7 | A `doing` task with no change for this long moves to `blocked`, marked stalled (0 = never) |
| `LIBELLUS_ARCHIVE_DAYS` | 7 | An open project with no change for this long moves to `board/archive/` (0 = never) |
| `LIBELLUS_SPEND_HOURS` | 2 (hours) | The brief's `Spend:` line names an agent to refresh only when its newest context entry is this recent, with its age; no line when none is |

## 8. Protocol behaviour

Newline-delimited JSON-RPC 2.0 on stdio.

| Input | Reply |
|---|---|
| Invalid UTF-8, malformed JSON, nesting deeper than 64 | `-32700`, server continues |
| A line over 4 MiB | `-32600`, the line is skipped without being buffered |
| A batch (array) or a non-object | `-32600` |
| `id` that is not a string, number or null | `-32600` |
| Unknown method with an id | `-32601` |
| Unknown method without an id, or `notifications/*` | no reply |
| A response from the client (`result` or `error`, no `method`) | no reply |
| An id with no `method`, `result` or `error` | `-32600` |
| `tools/call` for an unknown tool | `-32602` |
| A tool failure | a result with `isError: true` |
| A tool that panics | a result with `isError: true`; the server continues |

## 9. Not in this tree

A `v*` tag runs `.github/workflows/release.yml`, which publishes GitHub
release archives and SHA256SUMS. npm packages and an MCP Registry entry are
not part of this repository. Libellus does not price models, gives an agent
no tool to read another agent's notes (that is Relatum, after promote; only
the people's page lists each agent's open questions), and does not resolve
an `adsertio:` pointer. The page is read-only: there is no server and no
form.
