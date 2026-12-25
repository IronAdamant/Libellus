# Libellus - Agent Guide

Single-file reference for AI coding agents working in or integrating with `Libellus` (`v1.10.0`).

## Purpose & Suite Role

Libellus is the **private per-agent notepad, token/cost/ablation ledger, and shared working task board** of the IronAdamant suite (Mem-Harness).

- **Single-owner boundary:** Libellus owns `.libellus/` private per-agent notes (`context`, `decision`, `question`, `dead-end` with optional `FailureCapsule`, `finding`), compaction briefs, spend/meter ledgers, opt-in `outcomes.jsonl` quality outcomes, the shared working board (`.libellus/board/` + `board.html`), and explicit promotion into Relatum or repo `docs/`.
- **What Libellus does NOT own:** Shared swarm notes (Relatum; do not invoke the `relatum` binary or create `.swarmnotes/` here), code memory (Stele-Context), per-file change notes (Wikifier), dependency-ordered verified code plans (Trammel), live file locks/seal registries (CoordinationHub), standalone hashing/signatures (Sigillum), or claim verification (Adsertio).
- **Authority documents:** `SPEC.md` is the format specification; `README.md` is the user guide; `AGENTS.snippet.md` is downstream project agent guidance.

## Architecture & Module Map

- `src/main.rs` & `src/bin/libellus_mcp.rs` - Entrypoints for `libellus` CLI and `libellus-mcp` stdio server (`libellus mcp` runs the same server).
- `src/lib.rs` - Crate root (`SERVER`, `VERSION`, module declarations).
- `src/cli.rs` - CLI dispatch (one command per MCP tool without `libellus_` prefix, plus `init`, `check`, `ready`, `reading`, `outcome`, `ablation`, `hook`, `hook-run`, `mcp`). `LIBELLUS_AGENT` fills `--agent` except on `ledger`.
- `src/mcp.rs` & `src/tool.rs` & `src/tools.rs` - Stdio JSON-RPC 2.0 server, declarative parameter/schema validation (`TOOLS` table keeps MCP schema, validation, and CLI flags in lockstep).
- `src/groups.rs` - Tool groups (`core`, `ledger`, `board`), `AGENTS.md` `agent-tools` parser, `LIBELLUS_TOOLS` / `LIBELLUS_DISABLE`.
- `src/note.rs` & `src/note_cmd.rs` - Notes, `Note::seal` (`sha256-c1` stamp), `note::Extra` unknown frontmatter preservation, single/batched `note` and `resolve`, single `context` state slot, `supersedes`, `lane`, `keep`, long-summary body spill.
- `src/capsule.rs` & `src/inoculation.rs` - `FailureCapsule` frontmatter validation/rendering (up to 15 single-line fields including optional `exit_code`, `source_location`, `root_error`, `defect_trigger_symptom`, `one_guardrail`) and Gen-2 Failure Inoculation Block Bridge (`libellus capsule-inoculation` / `libellus_capsule_inoculation`).
- `src/root_ctx.rs` & `src/compact_out.rs` - Per-call `project_root` / `allow_home_root` resolution over `velum::root` (refusing `$HOME` and filesystem roots) and compact-by-default output shaping (`<= 2-4 KiB`, `verbose`, `max_bytes`) over `velum::compact`.
- `src/brief.rs`, `src/expire.rs`, `src/age.rs`, `src/similar.rs`, `src/text.rs` - Bounded `8 KiB` compaction brief (omits empty `Recent decisions` / `Dead ends`), default expiry sweep (`LIBELLUS_EXPIRE_DAYS`, `LIBELLUS_STALL_DAYS`, `LIBELLUS_ARCHIVE_DAYS`, default 7, `0` = never), staleness thresholds (`LIBELLUS_STATE_DAYS`, `LIBELLUS_DOING_DAYS`, `LIBELLUS_PROJECT_DAYS`, `LIBELLUS_QUESTION_DAYS`, `LIBELLUS_SPEND_HOURS`), word-overlap question likeness, word-boundary clipping.
- `src/board.rs`, `src/plan.rs`, `src/board_view.rs`, `src/html.rs` - Shared task board (depth <= 6, `MAX_OPS = 100`, `MAX_OUTLINE = 200`), typed edges (`EDGE_KINDS`, non-locking load warnings, new-cycle refusal), `if_assignee` compare-and-swap (no expiry), `replace`, `restore`, auto-close/archive cascades, offline escaped `board.html`.
- `src/ledger.rs`, `src/ledger_cmd.rs`, `src/ledger_meta.rs`, `src/ledger_feed.rs`, `src/meter.rs` - Spend ledger (32 MiB cap, `ledger.meta` cache), `spend --stdin`, usage meter readings and projections (`LIBELLUS_CONTEXT_WARN`, `LIBELLUS_PAUSE_AT`), read-only sandbox lockless `load_report`.
- `src/ablation.rs` - Opt-in `.libellus/outcomes.jsonl` quality outcomes (`libellus outcome`, `libellus ablation [--json]`, MCP `libellus_ledger(outcome=...)` / `libellus_ledger(ablation=true)`), `task_id` deduplication, 5 aggregate KPIs (no A/B arms), `< 0.80` critic precision alert, spend-ledger token cross-ref (unreadable ledgers in `warnings`), 30-task zero-catch pruning report.
- `src/promote.rs` - Promotion to Relatum (`target: "relatum"`, default, create-only under existing `.swarmnotes/` with `source`/`source_stamp`) and durable Git-tracked docs (`target: "docs"` -> `docs/decisions/<slug>.md` for `decision`, `docs/invariants.md` for `dead-end`, idempotent, exclusive with Relatum).
- `src/hook.rs` - Host hook snippets (`claude`, `cursor`, `agy`, `generic`) and `hook-run` (`additionalContext` for Claude Code, `injectSteps` for AGY).
- `src/store.rs`, `src/oslock.rs`, `src/fsx.rs`, `src/seq.rs`, `src/reap.rs`, `src/check.rs`, `src/doctor.rs`, `src/ready.rs`, `src/json.rs` - Store lookup (`Store::find` read-only vs `Store::open_or_create` write), OS locks (`flock` / `LockFileEx` + `acquire_or_readonly`), atomic writes and path/slug guards, store checks, diagnostics, bounded JSON.
- `src/velum/` - Verbatim unedited `0.3.4` subset copy of Velum's core (21 leaf modules + `mod.rs`; verified by `velum embed-check src/velum` and `tests/velum_copy.rs`, which also runs `tests/sigillum/vectors.json`).
- `npm/`, `server.json` - npm wrapper + 5 platform packages and MCP Registry metadata (`tests/npm_versions.rs` enforces version lockstep).

## Hard Invariants

1. **Zero third-party crates:** `[dependencies]`, `[dev-dependencies]`, and `[build-dependencies]` stay empty; `Cargo.lock` holds strictly `1` package (`libellus`). Enforced by `tests/zero_deps.rs`.
2. **Rust-only runtime & never call a model:** No external runtime scripts; no model calls (agents report numbers, Libellus sums/validates).
3. **No TODO or FIXME markers in `src/`.**
4. **Australian spelling & plain ASCII in docs:** Use Australian spelling (`licence`, `canonicalise`, `normalise`, `serialise`) and strict plain ASCII (no em-dashes) in `README.md`, `AGENTS.md`, and `SPEC.md`.
5. **Frozen `src/velum/` core files:** Never edit any copied `src/velum/*.rs` core file (not even with `cargo fmt`). Verified by `velum embed-check src/velum` (`release=0.3.4 kind=subset`) and `tests/velum_copy.rs`. Every note write renders with `Note::seal` (or `render`) to emit a fresh `sha256-c1` `stamp`.
6. **Read-side non-creation:** Read commands (`ls`, `get`, `board`, `ledger`, `ablation`, `ready`, `check`, `doctor`, and `brief` on an untouched repo) use `Store::find` and NEVER create `.libellus/`, `outcomes.jsonl`, or any lock/store file on an untouched repo. Only `init` and explicit write commands create `.libellus/`; only `outcome` creates `outcomes.jsonl`. On an existing store, `brief` writes only when default expiry closes stale items (and is not marked read-only).
7. **Damage is an error & strict path guards:** Never treat a damaged store/ledger as empty or reset it. Never construct paths from user input without `fsx::join_id`, `fsx::join_child`, or `fsx::project_file`. Reject symlinks and Windows reserved device names (`con`, `nul`, etc.).
8. **Atomic writes & OS file locks:** Every write uses `fsx::write_atomic` (`overwrite = false` for new notes and Relatum promotions; `overwrite = true` only on a note's own file during resolve/promote). Locks live in `.libellus/locks/` via `Store::lock(Locked::...)` (`flock` / `LockFileEx`, kernel-released on exit/crash). Never delete lock files and never add pid/age/token stale-lock heuristics. Use `FileLock::acquire_or_readonly` only for read-only sandbox fallback (`ledger::load_report`).
9. **Unknown frontmatter preservation:** Unknown keys on notes and board tasks are preserved verbatim (`note::Extra`) and reported as `check` warnings, never errors. Malformed lines or bad values of known keys remain errors.
10. **MCP surface budgets (`tests/surface.rs`):**
    - 12 tools across 3 groups: `core` (8, always on: `note`, `get`, `resolve`, `ls`, `brief`, `promote`, `capsule_inoculation`, `doctor`), `ledger` (2: `spend`, `ledger`), `board` (2: `plan`, `board`).
    - Compact `tools/list` JSON MUST stay `<= 13,500` bytes; server `instructions` MUST stay `< 600` bytes. Keep tool/param descriptions short and omit descriptions on batch item fields.
11. **Batch contracts:** `note` and `resolve` batches (`Kind::Batch`, max 50 items) refuse bad items individually and write good items (`partial` first in reply); `plan` ops (`Kind::Objects`, max 100 ops) remain all-or-nothing under `locks/board.lock`.
12. **CRITICAL `groups.rs` parser warning:** `src/groups.rs` scans `AGENTS.md` line-by-line for any triple-backtick fence tagged `agent-tools` without tracking outer fence depth. **NEVER put a backtick-fenced `agent-tools` block inside this `AGENTS.md`!** Show group directives inside a `text` fence instead:

```text
# Put these inside an agent-tools fenced block in a downstream project's AGENTS.md:
libellus: disable ledger
libellus: tools core, ledger
```

## Recent Features & Schemas

- **Expiry by default (`src/expire.rs`, `src/brief.rs`):**
  - `LIBELLUS_EXPIRE_DAYS` (7, `0` = never): open questions close as `resolved` with `expired: <iso>` and are announced once (at most 5 newest + count + reopen/list call); `libellus_resolve keep` reopens them; `libellus_ls expired=true` lists them.
  - `LIBELLUS_STALL_DAYS` (7, `0` = never): stale `doing` tasks move to `blocked` with `stalled: <iso>` (cleared on any status change).
  - `LIBELLUS_ARCHIVE_DAYS` (7, `0` = never): idle open projects move to `board/archive/` with `archived: <iso>`; `libellus_plan restore="<folder>"` restores them and refreshes open child timestamps.
- **Quality outcomes & KPIs (`src/ablation.rs`):**
  - Storage: `.libellus/outcomes.jsonl` (`MAX_OUTCOMES_BYTES = 16 MiB`, `MAX_OUTCOME_LINE = 64 KiB`, `Locked::Outcomes`), deduplicated by `task_id`.
  - Record keys: `ts`, `task_id`, `risk_tier` (`R0`|`R1`|`R2`), `gen1_pass`, `gen2_pass`, `rollback_count`, `seam_reopens`, `defects_mechanical`, `defects_critic_confirmed`, `defects_critic_false_pos`, `wall_clock_sec`, `committed_sha`, `prefill_tokens?`, `decode_tokens?`, `playbooks_used`, `lenses_used`, `caught_by`.
  - KPIs (aggregates only, no A/B arms): `gen1_pass_rate`, `gen2_pass_rate`, `mechanical_capture_ratio`, `critic_precision` (alerts `< 0.80`), `prefill_to_decode_ratio` by `risk_tier` (falls back to spend ledger tokens by `task_id`; unreadable ledgers in `warnings`), plus 30-task zero-catch pruning report (`PRUNE_WINDOW_TASKS = 30`). `libellus ablation` prints compact text by default and JSON with `--json` (empty JSON includes `why_empty`); MCP records outcomes via `libellus_ledger(outcome=...)`.
- **Docs promotion (`src/promote.rs`):** `promote --target docs` / `libellus_promote(target="docs")` (must omit `scope`) writes ratified `decision` -> `docs/decisions/<slug>.md`, `dead-end` -> `docs/invariants.md`, under `Locked::Docs` + `Locked::Notes(agent)`, idempotent via standalone-line source markers outside CommonMark code fences; exclusive with Relatum.
- **`FailureCapsule` (`src/capsule.rs`):** Validated on `kind: dead-end` notes when any capsule key is present. Required: `attempt`, `failure_class` (`deterministic_regression`|`intermittent_flake`|`mutation_survivor`|`slo_regression`|`harness_or_fixture_defect`), `next_role` (`builder`|`runner`|`debugger`|`coordinator`|`human`), `brief_attribution_checked: true`. Optional: `failing_command` (<= 240), `error_signature` (<= 200), `causal_fact` / `forbidden_dead_end` / `guardrail` (<= 240), `target_scope`. At most 10 single-line fields (12 lines including `---` fences).
- **Typed board edges & `if_assignee` compare-and-swap (`src/board.rs`, `src/plan.rs`):**
  - `edges`: list of `<kind>:<task-id>` where `kind` is `blocks`, `validates`, `discovered-from`, `root-cause`, or `supersedes` (exact `<kind>:<task-id>` also recognised in `waits_on`; free text stays plain text). `discovered-from` is not a dependency. Cycles, dangling edges, or malformed edges already on disk warn without locking the board; only new cycles are refused.
  - `if_assignee` on `plan` `set` ops is a compare-and-swap owner check (no expiry).
- **Read-only sandbox fallback (`src/oslock.rs`, `src/ledger.rs`):** `acquire_or_readonly` returns `Ok(None)` on `PermissionDenied`/`ReadOnlyFilesystem` so `ledger::load_report` works read-only without mutating lockfiles.
- **AGY hooks (`src/hook.rs`):** `libellus hook --agent NAME --host agy` and `libellus hook-run session-start --agent NAME --host agy` emit `{"injectSteps": [...]}`.

## Build, Lint & Test Commands

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

Key test suites to keep green: `tests/surface.rs` (byte budgets), `tests/zero_deps.rs`, `tests/npm_versions.rs`, `tests/velum_copy.rs`, `tests/section2.rs`, `tests/oslock.rs`, `tests/compat.rs`, `tests/field_1209.rs`, `tests/field_1211.rs`, `tests/round6.rs`, `tests/review5.rs` (checks `SPEC.md` and `README.md` exist).

## Gotchas & Safety Notes

- **Do not add an `agent-tools` fence to this `AGENTS.md`:** `src/groups.rs` would parse it live when `libellus-mcp` runs in this repo!
- **Keep `src/lib.rs` crate docs referencing `SPEC.md` and `README.md`:** Enforced by `tests/review5.rs`.
- **Keep version in lockstep across `Cargo.toml`, `server.json`, and `npm/*/package.json`:** Enforced by `tests/npm_versions.rs`.
- **No `README.md` / `AGENTS.md` `include_str!` in `src/`:** Only tests read conformance vectors via `include_str!`.
