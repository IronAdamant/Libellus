# Changelog

## Unreleased (2026-12-28)

### Fixed & Updated
- **Store Corruption Warning Pinning & `Velum v0.3.7` (`ab9aa9a`):** Pinned store corruption warnings above the truncation budget in `src/brief.rs` (covered by `tests/c2_regressions.rs`) and synced embedded 22-file `src/velum/` (`root.rs`) to **`Velum v0.3.7`** (`stamp=26b6bf0e...`, **292/292** tests).
- **Cross-OS Path Normalization & `Velum` Sync (`2bcbe5b`, `21c023f`, `02e0de3`):** Canonicalized `same_dir` and Windows 8.3 / macOS store paths in HTML footer tests and synced hardened `Velum v0.3.6` core modules.

## Unreleased (2026-12-26)

### Added & Hardened (vNext Evolution, Velum v0.3.6 & Adversarial QA)
- **Failure Inoculation Bridge, Privacy Guard & Shared Conventions:** Added structured failure-inoculation note promotion, privacy redaction across notes and board outputs, per-call `project_root` (refusing `$HOME`/system/drive-relative paths), compact-by-default MCP shaping (`verbose: true` opt-in), and 5-state `health` in `libellus ready --json`.
- **MCP Framing & Embedded `Velum v0.3.6` (`src/velum/`, 22 files, `stamp=b273fbdd...`):** Extracts top-level primitive `"id"` from oversized (`>4 MiB`) MCP lines before returning `-32600`, rejects non-primitive `id` with `-32600` + `"id": null`, and passes `velum embed-check src/velum` at `Velum v0.3.6` (`291` tests).

## 1.11.0 (2026-12-18)

- **Embedded Velum core subset.** Replaced `src/sigillum_core.rs` with the
  verbatim Velum `crypto.rs` + `stamp.rs` subset under `src/velum/` (verified
  by `velum embed-check src/velum` and `tests/velum_copy.rs` against the
  pinned hashes and Sigillum conformance vectors).

- **Expiry by default.** Addressed a field report where unanswered questions
  and idle board items grew without bound because pruning went unused under
  load. `libellus_brief` now sweeps on run (and is no longer marked read-only):
  - Open questions not answered or kept for `LIBELLUS_EXPIRE_DAYS` (default 7,
    `0` = never) close as `resolved` with `expired` set and outcome
    `"Expired, unanswered"`. They are announced once per sweep (at most 5
    newest plus total count and reopen/list calls, never flooding the brief).
    `libellus_resolve keep` reopens expired questions; `libellus_ls` accepts
    `expired: true`.
  - `doing` tasks unchanged for `LIBELLUS_STALL_DAYS` (default 7, `0` = never)
    are shown as `stale: still doing?` after `LIBELLUS_DOING_DAYS` and then
    move to `blocked` with `stalled` set (never deleted; cleared by any status
    change).
  - Open projects unchanged for `LIBELLUS_ARCHIVE_DAYS` (default 7, `0` = never)
    move to `board/archive/` with `archived` set and a one-line announcement.
    `libellus_plan restore="<folder>"` (CLI `--restore`) brings an archived
    project back in one call.
- **Board never locks itself on load.** Cycles, dangling edges, and malformed
  edges already on disk are reported in `warnings` while the board still loads
  and accepts ops (including the op that clears them); only new cycles are
  refused. `discovered-from` is no longer treated as a dependency. Existing
  edges into archived projects no longer fail later `set` ops. Free-text
  `waits_on` lines from 1.9 and earlier containing a colon (such as
  `blocks: release until CI is green`) read unchanged.
- **No empty headings in the brief.** `## Open questions`, `## Recent decisions`,
  and `## Dead ends` are omitted when there are no items under them.
- **Restored MCP tool descriptions within budget.** Restored cut guidance
  (`"One bad op writes nothing"`, `"A task with an open child cannot be done"`,
  `"" clears`, `"Required without notes"` / `"Required without items"`),
  described every top-level parameter plus `edges`, `if_assignee`, and all 10
  `capsule` fields, and removed private labels from errors, help, and docs
  while keeping `tools/list` under its 9,900-byte budget (9,567 bytes).
- **Docs promote marker matching.** `libellus promote --target docs` now
  matches `<!-- libellus:source=... -->` only as a standalone line outside
  fenced code blocks rather than with substring `contains`, preventing a
  quoted marker in one note from blocking promotion of another. Documented
  that promotion targets (`relatum` vs `docs`) are exclusive per note.
- **Quality outcomes & KPI report fixes.** Outcomes in `outcomes.jsonl` are
  now keyed by `task_id` (duplicates are skipped on write and counted once on
  read). Outcomes can be recorded over MCP via `libellus_ledger` with
  `outcome: {...}`. Unreadable agent ledgers are surfaced in `warnings` instead
  of silently skipped. `libellus ablation` now prints a compact text summary by
  default and JSON only with `--json`; an empty JSON report includes
  `why_empty`.
- **Docs and create-only fallback honesty.** Brought `SPEC.md`, `README.md`,
  and `AGENTS.snippet.md` up to the code: removed private labels, removed
  unused `FailureCapsule::default_next_role` and unreachable line-cap error
  branch, described `if_assignee` accurately as a compare-and-swap (no expiry),
  and added unit tests and documentation for `fsx::link_fallback` (atomic
  `MoveFileExW` on Windows; exclusive `create_new` off Windows, which is not
  atomic with respect to concurrent readers).

## 1.10.0 (2026-12-14)

Section 2 evolution: opt-in ablation quality telemetry (`IDEA-16`), durable
Git-tracked docs promotion (`IDEA-15`), validated `FailureCapsule` frontmatter
on `dead-end` notes, cycle-checked typed board edges, owner-matched claim
leases, Ring-1 read-only sandbox fallback, and Antigravity (AGY) hook support.
Tests are in `tests/section2.rs`.

- **Opt-in ablation and quality telemetry (`2.10.1`, `IDEA-16`).**
  `libellus outcome` (CLI flags or `--stdin`) appends task outcomes to
  `.libellus/outcomes.jsonl` under `Locked::Outcomes` (`16 MiB` file cap,
  `64 KiB` line cap). `libellus ablation [--risk_tier R0|R1|R2] [--json]`
  and MCP `libellus_ledger` with `ablation: true` compute all five KPIs
  (`gen1_pass_rate`, `gen2_pass_rate`, `mechanical_capture_ratio`,
  `critic_precision` with `< 0.80` alert, and `prefill_to_decode_ratio` by
  risk tier cross-referencing spend ledgers when omitted) plus a 30-task
  zero-catch pruning report. Strictly opt-in: read calls never create
  `.libellus/` or `outcomes.jsonl` (`#153`).
- **Durable Git-tracked docs promotion (`2.10.2`, `IDEA-15`).**
  `libellus promote --target docs` / `libellus_promote` (`target: "docs"`,
  omitting `scope`) exports ratified `decision` notes to
  `docs/decisions/<slug>.md` and `dead-end` invariants to
  `docs/invariants.md`, idempotently under `Locked::Docs` and `Locked::Notes`.
- **Validated `FailureCapsule` on `kind: dead-end` (`Contract 4`, `PA-04`).**
  Optional structured capsule (`--capsule` / `--capsule-file` / MCP
  `capsule`) enforces required routing/attribution fields (`attempt`,
  `failure_class`, `next_role`, `brief_attribution_checked: true`),
  optional diagnostic field caps, and a hard 12-line serialised cap. Legacy
  `dead-end` notes remain valid unchanged.
- **Typed board edges (`#158`) and claim leases (`#159`).** Board tasks
  accept `edges` (`blocks`, `validates`, `discovered-from`, `root-cause`,
  `supersedes` as `<kind>:<task-id>`, also recognised in `waits_on`) with
  self-edge refusal and cycle detection. `plan` `set` ops accept
  `if_assignee` for owner-matched compare-and-swap claim leases.
- **Ring-1 read-only sandbox fallback.** `FileLock::acquire_or_readonly`
  falls back cleanly to lockless `ledger::load_report` when opening or
  locking fails with `PermissionDenied` or `ReadOnlyFilesystem`, while still
  rejecting symlinks and active lock contention.
- **Antigravity (AGY) hooks.** `libellus hook --agent NAME --host agy` and
  `libellus hook-run session-start --agent NAME --host agy` emit
  `.agents/hooks.json` setup and `{"injectSteps": [...]}` output.

## 1.9.0 (2026-12-11)

From the field report of 2026-12-11 (a two-day wave of 189 agent runs): the
brief's "Current state" said "NOT approved ... Delete nothing" in two session
starts after the deletion was approved and done, the board still held two
superseded orders with eleven tasks "doing", 83 open questions were shown
five at a time, and the 200-character summary refused a finished note about
fifteen times. A strong model works round stale state; a weaker one obeys
it. Nothing the brief shows as current may be overtaken without saying so.

- **One state slot per agent.** A `context` note is the agent's current
  state: writing one retires every older state note of that agent in the
  same call (resolved, `superseded: true`, body ends `Outcome: SUPERSEDED:
  by <id>`). A state is one thing: in a batch, a `context` item takes the
  slot only when it is the only `context` item; two or more take no slot,
  retire nothing, are written as plain context notes as in 1.8, and the
  reply warns. The reply lists `retired`. Tests:
  `a_new_state_retires_the_old_one_in_the_same_call`,
  `several_context_items_in_one_batch_take_no_slot_as_in_1_8` in
  `tests/field_1211.rs`.
- **A compaction line is never a state.** Mem-Harness 0.2.0 to 0.11.0 send
  the lines they save after a compaction as `context` items tagged
  `from-compact`; one such item in a batch took the slot and retired the
  real state, and several made the brief show the batch's last line as the
  state. A `context` item tagged `from-compact` is now written as a
  `finding` (tag kept), alone or in any batch, takes no slot, retires
  nothing, and the reply has one `warnings` line. The brief never shows a
  `context` note tagged `from-compact` as "Current state" (so 1.8-written
  ones are harmless), and a new state does not retire them. The rule for two
  or more untagged `context` items stays: it protects a caller that is not
  a compaction and does no harm. Tests:
  `compaction_lines_from_an_older_harness_never_take_the_state_slot`,
  `a_from_compact_context_note_written_by_1_8_is_never_the_state`
  (`tests/field_1211.rs`). The recorded test
  `several_context_items_in_one_batch_take_no_slot_as_in_1_8` now sends
  untagged items, on purpose: tagged ones are findings.
- **`libellus ready` counts every note.** Ids with a slash (`a/b`) live in
  folders and were not counted ("10 notes" with 21 in the store). Test:
  `ready_counts_notes_in_folders`.
- **`supersedes` on any note.** `libellus_note` (single, or per batch item)
  takes `supersedes: [ids]` and retires those notes after writing the new
  one. A retired note leaves the brief (state, findings, dead ends;
  decisions move to "Replaced") and stays readable by id. An unknown id
  refuses that item alone. Test:
  `supersedes_retires_named_notes_and_a_bad_id_refuses_only_its_item`.
- **The state line says what may overtake it.** When the agent wrote notes
  after its state, the same line says so: `- <id>: <summary> (2d; 3 later
  notes may overtake it. Write a fresh state: libellus_note --kind
  context)`; `context.later_notes` in the JSON. This replaces 1.8's second
  line "This state is older than the newest decision". A retired state is
  not shown: `- none current: the last state note, <id>, was retired by a
  later note`, `state_retired` in the JSON. A state older than
  `LIBELLUS_STATE_DAYS` is still not shown, and the default falls from 7
  days to 3: in a swarm that changes the order twice a day, a state no one
  touched for three days is more likely stale than current. Only the newest
  state note is ever considered, so an older one never comes back.
  Recorded tests changed on purpose: `old_state_is_left_out_and_newer_decisions_flag_it`
  (`tests/field_1209.rs`) and `every_line_has_an_age_and_old_state_is_flagged`
  (`src/brief.rs`) now expect the one-line form and the 3-day default.
- **A project's list replaced in one call.** `libellus_plan` with `replace:
  <project>` and `outline` makes that list the project's tasks, in order.
  Plain lines work (`- Title`, `1. Title`, `Title`); a box sets status.
  Tasks are matched by title (case, spacing and a full stop aside): matches
  are kept and moved into place, new lines added, open tasks left out
  dropped with an outcome saying why, closed ones kept as history. The reply
  lists `kept`, `added` and `closed`. Test:
  `a_project_list_is_replaced_in_one_call_and_old_projects_say_so`.
- **Projects carry an age, and an old one is not shown as work.** The
  brief's Board section lists each project with its open count and the age
  of the newest change in it. A project with no change for
  `LIBELLUS_PROJECT_DAYS` (default 3) is "possibly stale": its tasks leave
  the caller's list and the blocked list, and one line gives the calls to
  replace its list or drop it. `libellus_board` adds the same line and
  `stale_projects`. Recorded test changed on purpose:
  `the_brief_lists_my_open_tasks_with_paths` (`tests/v130.rs`) now expects
  the project line.
- **Questions close.** A note takes `lane` (a slug); `libellus_resolve`
  with `lane` resolves every open question of that lane in one call (a lane
  with none names the lanes that have some). An open question not asked for
  `LIBELLUS_QUESTION_DAYS` (default 3) is old: the brief counts fresh and
  old apart (`## Open questions (12 fresh, 71 over 3d)`) and lists the old
  ones under `## Old questions`, longest waiting first, with the calls to
  answer, drop or keep each. `libellus_resolve` with `keep: [ids]` keeps a
  question open and asks again after the same span (`renewed`). JSON:
  `open_questions` now lists the fresh ones, `old_questions` and
  `old_questions_total` the old; `open_questions_total` still counts all.
  Test: `questions_close_by_lane_and_old_ones_come_back_to_their_author`,
  `old_questions_are_counted_apart_and_put_back_to_their_author` in
  `src/brief.rs`.
- **A long summary is kept, not refused.** Over 200 characters, the summary
  is cut at the end of a word with `...`, the whole text becomes the body's
  first paragraph, and the reply warns (`warnings`). A batch never lands
  partly for this; other faults keep the `refused` shape Mem-Harness 0.11.0
  reads. The schema says "up to 200 characters (longer: cut at a word, kept
  whole in body)". Test:
  `a_long_summary_is_kept_cut_at_a_word_and_a_batch_lands_whole`. Recorded
  tests changed on purpose:
  `a_batch_of_notes_writes_the_good_items_and_names_each_refused_one`
  (`tests/v130.rs`) and `a_partial_batch_over_mcp_is_not_an_error_and_says_so_first`
  (`tests/field_1209.rs`) no longer use a long summary as the refused item.
- **A later note is a note of a later call.** Notes written in the same
  call as the state (a batch with a state and a finding) no longer count as
  "later notes may overtake it": a batch is stamped with one time, and a
  note stamped in the state's own second is not counted (a later call in
  that same second cannot be told apart, so it is left out). Test:
  `notes_of_the_states_own_call_are_not_later_notes`
  (`tests/field_1211.rs`); `a_new_state_retires_the_old_one_in_the_same_call`
  now ages its state an hour before the later note, on purpose.
- **The Spend line names only agents that can still be refreshed.** "Refresh
  these agents (context past 350000)" listed agents from a wave that ended
  five hours earlier. It now names only agents whose newest context entry
  is within `LIBELLUS_SPEND_HOURS` (default 2), each with its age (`name
  400000 (10m ago)`), and is absent when none is recent. `libellus ledger`
  and `refresh` in its JSON still show every agent (12 hours). Tests:
  `the_spend_line_names_only_agents_with_a_recent_entry`
  (`tests/field_1211.rs`),
  `only_recent_agents_are_named_for_a_refresh_with_their_age`
  (`src/meter.rs`).
- **`libellus --help` names every argument.** It was missing `note
  --supersedes` and `--lane` (and the batch item keys `supersedes`, `lane`),
  `resolve --lane` and `--keep`, and `plan --replace`. Test:
  `the_help_names_every_flag_a_tool_takes` (`src/cli.rs`) fails when any
  tool parameter is left out of the usage text.
- `tools/list` grows by about 600 bytes for `lane`, `supersedes`, `keep` and
  `replace`; `tests/surface.rs` now holds it to 9,900.

Compatibility: a store written by 1.8.0 opens unchanged: reads change no
note or task file, and `check` finds nothing. `tests/field_1211.rs`
(`a_store_written_by_1_8_0_opens_unchanged`) runs every read on a store
written by the 1.8.0 release (`tests/fixtures/store-1.8.0`) and compares
the files byte for byte. New keys `lane` and `renewed` are written only when
asked for; 1.7 and 1.8 keep them as unknown keys.

Upgrading: stores written by 1.8 read unchanged; the first `context` note
written by 1.9 retires the older state notes of that agent. A `context` note
now means "my state" when it is written alone or as the only `context` item
of a batch. Mem-Harness 0.12.0 sends compaction lines as findings. Older
Mem-Harness (0.11.0 and before, installed on other machines) tags those lines
`from-compact` and sends them as `context` items: 1.9.0 is safe behind it,
because a `context` item with that tag is recognised as a compaction line
and written as a finding, never a state, whether one line or many; the brief
also ignores such notes 1.8 wrote. A batch with two or more untagged
`context` items takes no state slot and retires nothing, as in 1.8. A summary over 200
characters is now kept with a warning; a caller that cut summaries itself
can stop. `LIBELLUS_STATE_DAYS` defaults to 3; set it to 7 for the 1.8
behaviour. The brief text has new lines (projects, old questions) and the
state warning moved into the state line.

## 1.8.0 (2026-12-10)

From a field report of a live multi-agent project (2026-12-09): stale state
at the top of every session is worse than none, two open questions were the
same question, a batch with one over-long summary had to be sent again
whole, and lines were cut in the middle of a word.

- **Every line of the brief has an age.** Notes end in `(45m)`, `(5h)` or
  `(3d)` from `created`; board tasks from their last change (`updated`).
  Tests: `every_line_has_an_age_and_old_state_is_flagged` in `src/brief.rs`,
  `tests/field_1209.rs`.
- **Stale state is said, or left out.** A state (`context`) note a day or
  more older than the newest current decision gets one line saying so, with
  `libellus_note --kind context`. One older than `LIBELLUS_STATE_DAYS`
  (default 7) is not shown: one line names it and how to read it, `context`
  is null and `state_left_out` names it. A `doing` task unchanged for
  `LIBELLUS_DOING_DAYS` (default 3) ends `(5d, stale)`, with one `Stale:`
  line; the JSON rows carry `updated` and `stale`. Tests:
  `old_state_is_left_out_and_newer_decisions_flag_it`,
  `a_doing_task_unchanged_for_days_is_marked_stale`.
- **Near-duplicate open questions.** Writing an open question that looks
  like one already open (or like an earlier one in the same batch) names it
  in the reply: `similar: ["<new>: similar open question <id>: <summary>"]`
  and a `next` line. Nothing is merged or dropped. In the brief, alike open
  questions fold into one line, `[+1 similar: <id>]`. Likeness is std-only
  word overlap (`src/similar.rs`, SPEC section 7), with tests on pairs that
  must match and pairs that must not (one word swapped, a different number).
- **Looks answered.** An open question that a newer current decision looks
  like it answers, or whose id the decision names, is listed in the brief
  under `## Looks answered` (at most three lines) with the ready
  `libellus_resolve` call, and in the reply's `looks_answered`. A
  suggestion: the brief never resolves. Test:
  `a_question_a_newer_decision_answers_is_offered_with_the_ready_call`.
- **A batch with a bad item writes the rest.** `libellus_note` and
  `libellus_resolve` check each item first; a bad item is refused alone and
  the good ones are written. The reply then opens with `partial` ("wrote 3
  of 4 notes; 1 refused and NOT written (see refused). Send only those
  again, fixed.") and ends with `refused: [{index, start, reason, limit}]`
  (`id` too for resolve). Shape errors in an item (a wrong type, an unknown
  key) are refused per item too (the new `Kind::Batch`). Every item bad:
  nothing written and the call fails, naming each. `libellus_plan` stays
  all or nothing, because its ops build on each other. Tests:
  `a_batch_of_notes_writes_the_good_items_and_names_each_refused_one`,
  `a_batch_of_resolves_closes_the_good_items_and_names_each_refused_one`,
  `a_partial_batch_over_mcp_is_not_an_error_and_says_so_first`.
- **No line cut in the middle.** The brief no longer cuts its text at 8 KiB
  mid-line: it is composed again with fewer items per section and says so.
  The state note's body is kept as whole lines and sentences up to 500
  characters, followed by `<n> more characters of this note: libellus_get
  --id <id>`, instead of a cut ending in `...` and "Body cut at 500
  characters". `libellus_ls` bodies end at a sentence the same way, with
  `rest` naming the call. Doctor lists each problem whole. A value echoed in
  an error is clipped at a word. Tests:
  `brief_text_stays_inside_its_byte_budget`,
  `long_bodies_end_at_a_sentence_with_the_call_for_the_rest`, `src/text.rs`.
- A summary or outcome over 200 characters now says its length:
  `summary is longer than 200 characters (236)`.

Compatibility: no new frontmatter key is written, so a 1.7 store reads
unchanged both ways. `tools/list` stays under its 9,300-byte budget.

Upgrading: stores written by 1.7 read unchanged. A note or resolve batch with
a bad item now writes the good items, exits 0 and lists the rest under
`refused` (the reply opens with `partial`); 1.7 refused the whole batch. A
script that took exit 0 to mean "all written" should read `refused`.
Mem-Harness 0.11.0 reads `refused`.

## 1.7.0 (2026-12-06)

Forward compatibility, the rule in Sigillum's `docs/WIRING.md` that every
tool keeps frontmatter fields it does not recognise, and an npm and MCP
Registry release.

- **Unknown frontmatter keys are kept.** Libellus 1.5 refused notes carrying
  the then-new `stamp` key, so every writer had to upgrade at once. Now a
  note or board task line whose key this version does not know (a lowercase
  letter, then lowercase letters, digits, `_` or `-`) is read, kept verbatim
  and in place on every rewrite (resolve, supersede, promote's `promoted`
  update, every `libellus_plan` op), and covered by the note's stamp like
  any other line, so editing it is drift. `stamp` is still the last
  frontmatter line. `libellus check` lists each in a new `warnings` array
  (`libellus:<agent>/<id>: unknown key <k>, kept`, or `board task <id>:
  ...`) and still succeeds; doctor's `store_files` check warns and passes.
  A malformed line (not `key: value`, or a key of another shape), a
  duplicate key and a bad value of a known key are still errors. Tests:
  `tests/compat.rs`, `strictness` in `src/note.rs`,
  `a_task_round_trips_and_parsing_is_strict` in `src/board.rs`.
- **npm.** `@iron_adamant/libellus` is a launcher exposing the `libellus`
  and `libellus-mcp` bins; it picks one of five platform packages,
  `@iron_adamant/libellus-linux-x64`, `-linux-arm64`, `-darwin-x64`,
  `-darwin-arm64` and `-windows-x64`, through `optionalDependencies`. The
  layout follows Sigillum's `npm/`. `npm/pack-check.sh` packs all six,
  checks one version across `Cargo.toml`, `server.json` and every
  `package.json`, and runs the launcher against the local release binary;
  CI runs it on every platform. `tests/npm_versions.rs` checks the versions
  under `cargo test`.
- **MCP Registry.** `server.json` lists the server as
  `io.github.IronAdamant/libellus` (the launcher's `mcpName`), started with
  `npx -y @iron_adamant/libellus mcp`.
- **Release workflow.** A Linux arm64 build joins the matrix
  (`libellus-<version>-aarch64-unknown-linux-gnu.tar.gz`). After the GitHub
  Release, the `npm` job publishes the platform packages then the launcher
  with `--provenance` (auth: the `NPM_TOKEN` secret if set, else trusted
  publishing over OIDC), and the `mcp-registry` job waits until npm serves
  the version, then publishes `server.json` with a pinned, signature-checked
  `mcp-publisher`. `workflow_dispatch` with a tag reruns only those two jobs
  against an existing release. `docs/NPM-FIRST-PUBLISH.md` gives the one-time
  placeholder publish and trusted-publisher setup for the six packages.

Upgrading: 1.6 and earlier refuse a file with an unknown key, so upgrade
every writer to 1.7 before anything writes a new key.

## 1.6.0 (2026-12-06)

Sigillum stamps, the Libellus part of Sigillum's `docs/WIRING.md`: a note
can say whether it changed since it was written, and a promoted note says
where it came from.

- **Every note is stamped.** Each write Libellus makes to a note (create,
  resolve, supersede and the `promoted` update) writes `stamp:` as the last
  frontmatter line: the Sigillum `sha256-c1` stamp of the file with that line
  removed. A note with no stamp (written before 1.6.0) reads as before and
  gains one on its next write. A `stamp` that is not a `sha256-c1` stamp is an
  error naming the file. Tests: `a_new_note_is_stamped_and_the_reply_says_where_and_what`,
  `resolve_stamps_again_and_returns_the_new_stamp`,
  `a_note_with_no_stamp_reads_as_before_and_a_bad_stamp_is_an_error`, and
  `stamp_is_the_last_frontmatter_line_and_covers_the_rest` in `src/note.rs`.
- **Drift.** `libellus_get` and `libellus_ls` (and their CLI) return each
  note's `stamp`, and `"drifted": true` when the file was changed outside
  Libellus. The brief adds one `Drifted:` line naming those notes (and
  `drifted` in its JSON). `libellus check` lists them in `drifted` and still
  succeeds; doctor's `store_files` check warns and passes. A CRLF save or
  trailing spaces do not drift: c1 ignores them. Test:
  `a_hand_edit_shows_as_drifted_everywhere_but_a_crlf_save_does_not`.
- **Refs in replies.** `libellus_note` and `libellus_resolve` (single and
  batch) return each note's `ref` (`libellus:<agent>/<id>`) and `stamp`;
  `libellus_get` returns `ref` too.
- **Promote records its source.** The Relatum note gets `source:
  libellus:<agent>/<id>` and `source_stamp:`, the Libellus note's stamp after
  promotion. The reply adds `ref` (`relatum:<new id>`), `stamp` (the
  `sha256-c1` stamp of the whole Relatum file), `source` and `source_stamp`.
  Relatum needs the release that accepts `source` and `source_stamp`. Test:
  `promote_records_source_and_returns_the_relatum_ref_and_stamp`.
- `src/sigillum_core.rs` is a verbatim copy of Sigillum 0.2.0's core, std
  only. `tests/sigillum_copy.rs` checks its stamp against
  `tests/sigillum/core-stamps.txt` and runs Sigillum's conformance vectors
  with this crate's JSON reader.
- `tests/surface.rs` budget for `tools/list` raised from 9,200 to 9,300 bytes
  for the new words in four tool descriptions.

Upgrading: a 1.5 binary refuses a note with a `stamp` line, so upgrade every
writer first.

## 1.5.0 (2026-11-29)

From a field report: the weekly limit ran out with twelve agents mid-work and
no tool could see the spend; the lead kept its queue in a Markdown file next
to the board because the store did not exist yet.

- **The store sets itself up.** The first write (a note, a board item, a
  spend or a meter reading) in a project with no `.libellus/` creates it where
  `libellus init` would, and the reply says so once (`store_created`). Reads
  against a missing store answer plainly (`ls`: `no notes yet`; `board`: the
  board is empty; `ledger`: no ledger yet; `brief`: says the first write
  creates it) and create nothing. `libellus init` still works. The Claude Code
  hooks stay silent in a project with no store. Tests:
  `the_first_write_creates_the_store_and_says_so_once`,
  `reads_against_a_missing_store_answer_plainly_and_create_nothing`.
- **A ledger that is fed.** `libellus spend --stdin` reads one JSON object
  per line (`agent`, `task`, `step`, `model`, `tokens_in`, `tokens_out`,
  `cache_read`, `cache_write`, `context`, `key`, `at`, `note`,
  `cost_micro_usd`; `agent` and `task` are required, and so is at least one
  number). A line whose `key` is already in that agent's ledger changes
  nothing, so the same records may be sent twice. The whole call is all or
  nothing: a bad line, or an unknown field (refused by name, with its line
  number), writes nothing. Each agent's ledger is locked once, read once and
  written once, so a few hundred lines cost one write. The one-entry form
  (`spend --agent A --task T ...`, and `libellus_spend`) takes the same new
  fields. Tests: `stdin_records_many_lines_and_a_repeated_key_changes_nothing`,
  `a_bad_line_writes_nothing_and_unknown_fields_are_named`,
  `eight_writers_feed_overlapping_keys_and_each_key_counts_once`.
- **Readings and a projection.** `libellus reading --limit weekly --percent
  87 [--at TIME]` (over MCP: `libellus_spend` with `limit` and `percent`)
  records what the owner read from the host meter, in
  `.libellus/readings.jsonl`. `libellus ledger` (`--json` is accepted and
  is the default) now also returns `by_agent`, `by_day`, `context` (each
  agent's latest context size, `refresh: true` past 350,000 and within 12
  hours), `readings` and `projection`: the burn rate in percent per hour,
  calibrated from the readings and the tokens recorded between them, and the
  time the 80% and 100% lines are reached. With fewer than two readings it
  says what is missing. Settings: `LIBELLUS_CONTEXT_WARN` (default 350000),
  `LIBELLUS_PAUSE_AT` (default 80). Test:
  `two_readings_give_a_projection_and_one_says_what_is_missing`, and unit
  tests in `src/meter.rs`.
- **A warning in the brief.** `libellus brief` adds `Spend:` lines when
  there is something to say: the latest reading with its projection, and the
  agents past the context figure (`spend_watch` in the JSON). Test:
  `the_brief_warns_about_the_limit_and_a_big_context`.
- **The board says what waits on what.** A task has an optional `waits_on`
  (a task id or one line), set with `libellus_plan` add or set. The brief
  shows it on your tasks, and lists blocked tasks owned by others with what
  they wait on. Test: `the_brief_shows_what_is_blocked_and_on_what`.
- `libellus ready [--json]`: one line saying whether the store exists and
  what it holds. `ready` means a call will work now with no set-up step, so
  a missing store (the first write creates it) answers `ready: true` with
  `state: "missing"`. Test: `ready_answers_in_one_line`.
- `tools/list` marks `libellus_get`, `libellus_ls`, `libellus_brief` and
  `libellus_board` with `readOnlyHint`. Hints in the brief and the board never
  name a switched-off group, and follow `MEM_HARNESS_TOOL_PREFIX`. Tests:
  `read_only_tools_are_marked_and_the_others_are_not`,
  `hints_never_name_a_switched_off_group_and_follow_the_prefix`.
- `tools/list` budget raised from 8,500 to 9,200 bytes for all of the above.

### Upgrading from 1.4

Nothing to run. A 1.4 ledger reads unchanged: the new fields (`cache_read`,
`cache_write`, `context`, `key`) are optional and are written only when set,
so a line typed the 1.4 way is byte for byte what 1.4.1 wrote. The other
direction does not hold: a ledger that holds a line with a new field is
refused by 1.4 ("unknown field"), so upgrade every writer before feeding it.
`ledger.meta` gains `cache_read` and `cache_write`; a cache without them is
read as zero. Board task files may carry `waits_on`; 1.4 refuses a task file
with that key, so the same rule applies. Meter readings are the new file
`.libellus/readings.jsonl` with a lock `locks/readings.lock`.

## 1.4.2

Same store format as 1.4.1. A board page fix, and a screenshot in the README.

- The board page's header counts what its kanban shows. It counted the
  projects as tasks too, so a page could say "6 todo, 3 doing" above
  columns headed "todo (5)" and "doing (2)". Projects are now counted on
  their own: "2 open projects. 8 open tasks: 5 todo, 2 doing, 1 blocked.
  ..." The brief's `board:` line and the JSON `counts` are unchanged.

## 1.4.1

Windows: a write no longer fails with `cannot replace <path>: Access is
denied. (os error 5)` when a virus scanner or the search indexer has just
opened the file. They open a freshly written file without sharing delete
access, and a replace over it fails until they let go. Every rename Libellus
does (note, ledger and board writes, ledger archive, plan archive) now
retries for up to 2 seconds while Windows reports the file busy (error 5 or
32), then reports the error as before. Seen with Windows Defender on the
8-writer stress test (`many_writers_lose_nothing_and_seq_stays_unique`),
which failed about one run in two; GitHub's Windows runners do not scan, so
CI passed. Linux and macOS are unchanged. Test:
`a_replace_waits_while_another_process_briefly_holds_the_file`.

## 1.4.0

Operating-system file locks. A lock was a file made with `create_new` that
held a pid, a time and a token, so a writer that crashed left it behind and
Libellus had to guess when it was stale: a dead pid (which pid reuse and
separate pid namespaces get wrong), an age over 30 seconds (which a laptop
asleep for longer, or clock skew on a network drive, gets wrong), a bare
file after one second, and a `.break` guard. Now every lock is `flock` on
Unix and `LockFileEx` on Windows, on a lock file kept open while held. The
kernel releases it when the holder exits or is killed, so a crashed writer
blocks nobody and there is nothing to guess. Taking and releasing a lock went
from about 5 ms (a synced file create and delete) to about 40 us.

Breaking changes (there are no users yet):

- Lock files live in `.libellus/locks/` (`<agent>.notes.lock`,
  `<agent>.ledger.lock`, `<agent>.seq.lock`, `board.lock`) and are never
  deleted. Resolve and promote take one lock per agent instead of one per
  note.
- Running 1.3 and 1.4 writers on one store at the same time is not
  supported: they take different locks. Stop every 1.3 CLI, MCP server and
  hook before the first 1.4 write. A `.<name>.lock` or `.<name>.lock.break`
  file left by 1.3 blocks nothing; `check`, `doctor --fix` and the brief
  delete it, and `doctor` lists it under `stray_files` until then.
- There are no stale locks, so `check` no longer reports one and `doctor
  --fix` no longer removes one. The busy error is `<path> is locked by
  another libellus process. Retry shortly.`
- Temp files are reaped by age only: one over an hour old is removed. The pid
  in a temp name is no longer checked, so no pid is ever checked.
- Promote with a read-only notes folder now fails at the note rewrite (the
  error names the Relatum file it wrote) instead of at the lock.

Added:

- `doctor` has a `file_system` check. It warns, and passes, when the store is
  on a network file system, where `flock` may be emulated or not shared
  between machines: macOS `statfs` without `MNT_LOCAL`, a Linux NFS, SMB,
  CIFS, 9P, AFS, Coda or Ceph `f_type` (x86_64 and aarch64), a Windows UNC
  path or remote drive.
- `src/oslock.rs`, std only, written to be copied into another crate.
- `examples/perf.rs` times a lock acquire and release.

Removed: `fsx::Lock`, `fsx::break_stale_lock`, `fsx::lock_is_stale`,
`fsx::stale_lock_notes`, `fsx::pid_alive` (and its `kill(pid, 0)` call), the
lock token, `LOCK_STALE`, `LOCK_BARE` and the `.break` guard.

## 1.3.1

Smaller tool definitions. A host sends `tools/list` to the model on every
turn, so its size is paid on every turn. With every group on, the compact
`tools` array went from about 14,600 bytes to 8,386, and the server
`instructions` from 1,006 bytes to 536. Stores from 1.3.0 are read unchanged.

Breaking changes (there are no users yet):

- `libellus_archive` is merged into `libellus_ledger`: pass `archive: true`
  with `agent` (or `LIBELLUS_AGENT`). On the CLI, `libellus archive --agent A`
  is now `libellus ledger --agent A --archive`. The full-ledger error and the
  brief say so.
- `libellus_check` is no longer an MCP tool: `libellus_doctor` already runs
  the same scan as its `store_files` check, and `fix: true` clears stale
  locks and temp files as `check` did. The `libellus check` CLI command is
  unchanged.
- Descriptions are short: what the tool does, when to call it, and the one
  thing that trips an agent up. The long explanations are in README.md and
  SPEC.md. Batch item schemas (`notes`, `items`, `ops`) keep their types,
  enums, required keys and `maxItems`, but no longer repeat a description
  for each field.

Fixed:

- The schemas of the `add` and `set` ops in `libellus_plan` had `"type"`
  twice, which a strict JSON parser rejects.

Added:

- `tests/surface.rs` starts `libellus-mcp`, lists the tools with every group
  on, and fails when the array passes 8,500 bytes or the instructions reach
  600 bytes.

## 1.3.0

Notes and ledgers from 1.2.2 are read unchanged. New: batches, the shared
board, its read-only page, `doctor`, and Claude Code sub-agent hooks.

Breaking changes (there are no users yet):

- `libellus_note` no longer requires `kind` and `summary` in its schema:
  they are required only when `notes` is not given. Mixing `notes` with the
  single-note fields is an error.
- `libellus_resolve` likewise no longer requires `id` and `outcome` in its
  schema: they are required only when `items` is not given.
- A list argument with several bad items now names every bad item, prefixed
  `nothing written:`, instead of the first one only.
- `libellus hook --host claude` prints a different snippet: exec form
  (`command` plus `args`), matcher `startup|resume|compact` (no longer
  `clear`), the command `libellus hook-run session-start --agent NAME`
  (which prints `hookSpecificOutput` JSON, not plain text), and a new
  `SubagentStart` hook. Paste it again.
- `check` reports every damaged note or ledger in one error instead of
  stopping at the first, and now also fails on a damaged board.
- The brief has a `## Board` section after `## Current state`, and its
  `Next:` line can say "tick off a task with libellus_plan".
- New tool group `board`, on by default. A project whose AGENTS.md line is
  `libellus: tools core, ledger` does not get it.

Added:

- Batches. `libellus_note` takes `notes` (up to 50) and `libellus_resolve`
  takes `items` (up to 50 of `{id, outcome, supersede?}`). The whole batch
  is checked first; one bad item writes nothing, and the error names every
  bad item. Notes take their `seq` numbers in one locked step. A write that
  fails part way names what was written. On the CLI: `--notes '<json>'`,
  `--notes-file PATH`, `--items`, `--items-file`. Batch items are checked
  against a schema like top-level arguments (unknown keys are errors), and
  the MCP schema lists each item's properties and `maxItems`.
- The board, `.libellus/board/<id>.md`: one task tree shared by every agent
  in the store. Statuses todo, doing, blocked, done, dropped. Depth at most
  6. A parent closes by itself (`closed_by: children`) when its children are
  all done or dropped with one done, up to the project; a closed project
  moves to `board/archive/<project>/`. Dropping drops open descendants.
  Reopening a child reopens parents closed by children. A task cannot be
  done while a child is open.
- `libellus_plan`: up to 100 `add`, `set` and `remove` ops, or a markdown
  checkbox `outline` (optionally under `parent`), in one all-or-nothing call
  under one board lock. The reply lists what changed and every cascade.
- `libellus_board`: the board as checkbox markdown with counts, filtered by
  `owner`, `project`, `open_only` (default true) and `include_archived`.
- `.libellus/board.html`, rewritten after every board write, and
  `libellus board --html [--out PATH]`: a self-contained, read-only page
  (kanban, tree, progress per project, each agent's open questions,
  archived projects; light and dark; no scripts; every value escaped).
- `libellus doctor [--fix]` and `libellus_doctor` (core): diagnostics with a
  fix for each failing check. Exit 1 when a check fails. `--fix` only clears
  abandoned locks and temp files.
- `libellus hook-run session-start --agent NAME` and
  `libellus hook-run subagent-start` for Claude Code. A sub-agent is named
  `<agent_type>-<last 8 of agent_id>` and gets its brief. Bad input exits 0
  with a note on stderr, so a session never breaks.
- `examples/perf.rs` times the board at 5,000 tasks; numbers in
  `docs/perf/1.3.0.md`.

## 1.2.2

Same store format as 1.2.1. Fixes from the fifth review.

- The line named for a ledger total overflow counted only the lines that
  were added up, so a ledger with left-out lines named the wrong line.
  `ledger`, `brief`, `check` and `spend` now name the line in the file, from
  one shared helper. `ledger` keeps a left-out line warning beside the
  overflow instead of replacing it.
- The `agent-tools` line was case-sensitive. `libellus: disable Ledger` now
  disables the ledger, as the SPEC said.
- `ls --before_id` failed once the cursor note no longer matched the filter
  (resolved, with `--status open`) or was deleted. The cursor is placed by
  the list order. `next_before_id` is now `<id>@<created>@<seq>`, which still
  works after the note is deleted; a plain id is still accepted while the
  note exists.
- `next_offset` was wrong on a page reached with `before_id`. It is now
  absolute: the offset to pass without `before_id`.
- `init`, `check`, `mcp`, `serve-mcp`, `help` and `--version` ignored extra
  arguments. They are usage errors now.
- `libellus hook --agent=main` failed, and a repeated `--host` was silently
  last-wins. `hook` uses the same flag parser as the other commands.
- An empty `LIBELLUS_DIR` was used as a path. It is treated as unset.
- Before `libellus init`, the server ignored the AGENTS.md groups line and
  listed every tool. It now reads the nearest AGENTS.md walking up.
- A note saved with CRLF line endings was reported as corrupt and broke `ls`
  and `brief`. It is read as LF. The file is not rewritten on read.
- Lock liveness ran `ps -p`. A `ps` without `-p` (BusyBox), or one that
  failed, made every holder look dead, so live locks were broken. On Unix the
  check is now `kill(pid, 0)`, and no process is started while waiting.
- A `ledger.meta` without `tasks_complete` was trusted for task totals. It
  now counts as incomplete, so the task is totalled from the ledger.
- A symlinked `.swarmnotes` found by walking up was followed. It is refused,
  as the SPEC said. `SWARMNOTES_DIR` may still lead through a symlink.
- Windows device names (`con`, `nul`, `aux`, `prn`, `com1`-`com9`,
  `lpt1`-`lpt9`) are refused as agent names, note ids and Relatum scopes on
  every platform. An id made from a summary such as "Con" becomes `con-note`.
- A JSON-RPC response from the client got an error reply. It gets none.
- The brief said "1 ledger entries"; it now says "1 ledger entry".
- The crate doc named a `basis.md` that does not exist.

## 1.2.1

Same store format as 1.2.0. Fixes from the fourth review.

- Breaking a stale lock let several writers hold it at once: two contenders
  could each judge the old lock stale, and the later one deleted the lock the
  first had just taken. After a killed writer, notes could share a `seq` and
  resolve, spend and archive lost their exclusion. Only the holder of a
  `.break` guard removes a stale lock now, after judging it again. Each lock
  line carries a token, and a holder removes its lock only while the file
  still holds that line. `check` and `brief` reap through the same path.
- Promote now holds the note lock. A resolve running beside it was lost, and
  two promotes could both write a Relatum note.
- `ls`, `brief` and `check` panicked when notes with and without `seq` had
  `created` times out of order. Notes are merged instead of sorted with a
  comparator that was not a total order.
- A symlinked `notes/` or `archive/` folder was followed out of the store.
  A symlinked `.libellus` was skipped and a parent store used instead. Both
  are refused.
- A FIFO or other non-regular `ledger.meta` blocked `spend` while it held the
  ledger lock. Only a regular file is read as the cache.
- A ledger line whose `step`, `model` or `note` was not a string was accepted.
  It is now a corrupt line.
- A repeated number or boolean flag was silently ignored. Any repeated flag
  other than a list is a usage error.
- A summary shaped `[...]` broke the promoted Relatum note. It gets a
  trailing `.`.
- Lock files are created 0600, like other files. On Unix, permission denied
  on a lock is reported at once instead of waiting eight seconds and naming
  another process.

## 1.2.0

Same store for notes and ledger lines written by 1.0.0 and 1.1.2. New notes
add `seq`. A 1.1.2 binary rejects that key. New brief fields and the
`supersede` argument are additive.

- Recent decisions, questions, findings and dead ends are ordered by a
  per-agent `seq`, not by id inside one second. The brief keeps the newest
  `max_items` (default 5, at most 50). Open questions are capped too, newest
  first. `text` is at most 8192 bytes and says when it was cut.
- The brief includes the newest context note and recent findings. A decision
  can be marked replaced with `supersede`, or with an outcome that starts
  with `SUPERSEDED:` or `REVERSED:`. Replaced decisions are listed on their
  own, with `(replaced)` in the text.
- `spend` refuses before the ledger would pass 32 MiB. `brief` still returns
  the notes when the ledger cannot be read, with `ledger_error` set. `ledger`,
  `spend` and `check` still fail on a damaged or over-cap ledger.
  `libellus archive` moves the file into `archive/` and starts a fresh ledger.
  The old bytes are kept and are not part of later totals.
- Task totals are grouped in one pass. The brief's `by_task` keeps the newest
  tasks, not an alphabetical prefix, and says how many were left out.
  `libellus_ledger` still returns every task.
- A lock with no finished pid line is stale after one second. `check` removes
  stale locks and temp files whose writer is gone. A failed `spend` write
  truncates its own partial line.
- `spend` keeps a totals cache in `ledger.meta` and skips parsing when the
  file length and the last line still match. Per-task totals are cached for
  up to 64 tasks. With more tasks, spend still reads the ledger to total
  that one task. The ledger file remains the record. A same-length edit that
  leaves the last line unchanged is picked up by `brief`, `ledger` and
  `check`, which rewrite the cache. Numbers are in `docs/perf/1.2.0.md`.

## 1.1.2

Same on-disk format for a valid store. A note or ledger line that was already
invalid is no longer treated as good data.

- A fifo or other non-regular file in the notes folder is skipped, with a
  warning. `check` reports it. It is not opened. A symlink `ledger.jsonl`, and
  any other symlink store file, is refused on read and on write.
- `spend` reads the ledger once under its lock. On this machine, with the
  `examples/perf.rs` harness, a spend against 10000 stored entries was median
  14969 us and p95 15455 us. The 1.0.0 baseline on the same harness was 20240
  us and 21385 us. See `docs/perf/1.1.2.md`.
- A note file whose name is not one or two slugs is skipped by `ls` and
  `brief` and failed by `check`. `created` must be `YYYY-MM-DDTHH:MM:SSZ`.
- A ledger line with the wrong agent, a non-slug task or step, or a bad
  timestamp is left out of the totals and named by `check`. A torn last line
  is not counted. `spend` will not append until that line is finished or
  deleted. A ledger over 32 MiB, or a line over 64 KiB, is an error.
- An id made from the summary is retried when the file already exists.
  `--flag=value` works, and `--flag -- --value` passes a value that starts
  with `--`. `limit` errors say the range starts at 1. On Unix, new
  `.libellus` and `agents` directories are mode 0700.
- The body argument is at most 20000 bytes. The brief text does not always
  end with a Next line. `libellus_check` is in the core group. `check` reports
  a stale lock and says to remove that file if nothing is using it. A summary
  cannot contain a control character. Duplicate tags are stored once. An MCP
  message must say `"jsonrpc":"2.0"`. `LIBELLUS_DIR` must already be an
  initialised store.

## 1.1.1

No behaviour changes. Same on-disk format as 1.0.0.

- The Windows release archive is now a real zip. The release job checks that
  the archive starts with the PK signature and lists its entries before upload.

## 1.1.0

Same on-disk format as 1.0.0.

- `libellus_ls` takes `offset` (default 0) and `before_id`. The reply adds
  `offset`, `returned`, `truncated`, `next_offset`, and `next_before_id`.
  `before_id` is the stable cursor. `limit` must be at least 1. `total` is
  still the full count. `offset` 0 is the 1.0.0 page.
- The brief text adds a `Next:` line only when a question is open or a
  decision or dead end is not promoted. The headings and cost lines are
  unchanged. `text` stays the short form; the arrays stay for callers that
  parse them.
- A missing note, a duplicate id, and a second resolve name the call that
  fixes it. A missing `agent` mentions `LIBELLUS_AGENT`.
- A spend checks the 64-bit total before appending and does not write when it
  would overflow. `ledger` and `brief` report an already unsummable ledger as
  `ledger_error` instead of failing the whole call. `libellus_check` fails on
  it. Resolve and spend take an exclusive lock file.
- A note file over 1 MiB is an error. A note whose `agent` field does not
  match its folder is skipped by `ls` and `brief` with a warning, refused by
  `get`, and failed by `check`.
- Unknown CLI flags are reported as `unknown flag`. `libellus_check` is an
  MCP tool. `--host` on `brief` is CLI only.
- Listing and the brief read many notes at once on more than one CPU. Numbers
  are in `docs/perf/`. A spend still read the ledger twice; 1.1.2 reads it once.

## 1.0.0

First release. A `v*` tag builds `libellus` and `libellus-mcp` for Linux x64,
macOS x64, macOS arm64, and Windows x64, and publishes those archives with
SHA256SUMS on the GitHub release. Not published to crates.io or npm.

- `libellus_get` reads one note, including its body. Missing, corrupt, a
  symlink, or another agent's file is an error.
- `libellus_resolve` sets a note to `resolved` and appends a one-line outcome.
  A second resolve is an error. `created` is kept. The file is replaced whole.
- `libellus_ledger` returns totals for one agent or every agent, with optional
  task and step filters and breakdowns. A damaged ledger is still an error and
  is not repaired.
- `libellus_promote` writes a Relatum note (create-only) and records its id.
  An open question is refused. A missing `.swarmnotes/` is an error and is
  not created. A second promote does not write another file.
- `LIBELLUS_TOOLS` and `LIBELLUS_DISABLE` replace the AGENTS.md `agent-tools`
  line when set. `core` cannot be disabled. A typo falls back to the core
  tools and says why.
- `LIBELLUS_AGENT` fills a required `--agent` when the flag is omitted. The
  ledger does not use it.
- `libellus hook` prints a snippet that runs `libellus brief` at session start
  and after compaction, for a generic host, Claude Code, or Cursor.

## 0.1.0

The scaffold. Not tagged.

- Strict, bounded JSON parser: nesting capped at 64, duplicate keys, control
  characters and lone surrogates rejected.
- Stdio MCP server: invalid UTF-8, malformed or deeply nested JSON, oversized
  lines and batches each get a JSON-RPC error; unknown methods are errors; a
  failed tool call sets `isError`; a panicking tool is contained.
- Tools: `libellus_note`, `libellus_ls`, `libellus_brief`, `libellus_spend`.
  Unknown arguments are errors.
- Private per-agent notes in plain files with strict frontmatter; an
  append-only ledger of whole-number tokens and cost.
- Damaged notes and ledgers fail loudly; a damaged ledger is not appended to.
- Atomic writes with temp-file cleanup; new notes are created with a hard link
  and never overwrite.
- Tool groups chosen in the AGENTS.md `agent-tools` block; a mistake falls back
  to the core tools and says why.
- CLI: `init`, `note`, `ls`, `brief`, `spend`, `check`, `mcp`.
