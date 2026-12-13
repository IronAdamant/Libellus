# Libellus - Agent Guide

Single-file reference for AI coding agents working in or integrating with `Libellus` (`v1.10.0`).

## Purpose & Suite Role

Libellus is the **private per-agent notepad, token/cost/ablation ledger, and shared working task board** of the IronAdamant suite (Mem-Harness).

- **Single-owner boundary:** Libellus owns `.libellus/` private per-agent notes (`context`, `decision`, `question`, `dead-end` with optional `FailureCapsule`, `finding`), compaction briefs, spend/meter ledgers, opt-in `outcomes.jsonl` ablation telemetry (`IDEA-16`), the shared working board (`.libellus/board/` + `board.html`), and explicit promotion into Relatum or repo `docs/`.
- **What Libellus does NOT own:** Shared swarm notes (Relatum; do not invoke the `relatum` binary or create `.swarmnotes/` here), code memory (Stele-Context), per-file change notes (Wikifier), dependency-ordered verified code plans (Trammel), live file locks/seal registries (CoordinationHub), standalone hashing/signatures (Sigillum), or claim verification (Adsertio).
- **Authority documents:** `SPEC.md` is the format specification; `README.md` is the user guide; `AGENTS.snippet.md` is downstream project agent guidance.

## Architecture & Module Map

- `src/main.rs` & `src/bin/libellus_mcp.rs` - Entrypoints for `libellus` CLI and `libellus-mcp` stdio server (`libellus mcp` runs the same server).
- `src/lib.rs` - Crate root (`SERVER`, `VERSION`, module declarations).
- `src/cli.rs` - CLI dispatch (one command per MCP tool without `libellus_` prefix, plus `init`, `check`, `ready`, `reading`, `outcome`, `ablation`, `hook`, `hook-run`, `mcp`). `LIBELLUS_AGENT` fills `--agent` except on `ledger`.
- `src/mcp.rs` & `src/tool.rs` & `src/tools.rs` - Stdio JSON-RPC 2.0 server, declarative parameter/schema validation (`TOOLS` table keeps MCP schema, validation, and CLI flags in lockstep).
- `src/groups.rs` - Tool groups (`core`, `ledger`, `board`), `AGENTS.md` `agent-tools` parser, `LIBELLUS_TOOLS` / `LIBELLUS_DISABLE`.
- `src/note.rs` & `src/note_cmd.rs` - Notes, `Note::seal` (`sha256-c1` stamp), `note::Extra` unknown frontmatter preservation, single/batched `note` and `resolve`, single `context` state slot, `supersedes`, `lane`, `keep`, long-summary body spill.
- `src/capsule.rs` - Section 2 `FailureCapsule` frontmatter validation and rendering for `kind: dead-end` notes (`FAILURE_CLASSES`, `NEXT_ROLES`, `MAX_CAPSULE_LINES = 12`).
- `src/brief.rs`, `src/age.rs`, `src/similar.rs`, `src/text.rs` - Bounded `8 KiB` compaction brief, staleness thresholds (`LIBELLUS_STATE_DAYS`, `LIBELLUS_DOING_DAYS`, `LIBELLUS_PROJECT_DAYS`, `LIBELLUS_QUESTION_DAYS`, `LIBELLUS_SPEND_HOURS`), word-overlap question likeness, word-boundary clipping.
- `src/board.rs`, `src/plan.rs`, `src/board_view.rs`, `src/html.rs` - Shared task board (depth <= 6, `MAX_OPS = 100`, `MAX_OUTLINE = 200`), Section 2 typed edges (`EDGE_KINDS`, cycle checking) and `if_assignee` claim lease CAS, `replace`, auto-close/archive cascades, offline escaped `board.html`.
- `src/ledger.rs`, `src/ledger_cmd.rs`, `src/ledger_meta.rs`, `src/ledger_feed.rs`, `src/meter.rs` - Spend ledger (32 MiB cap, `ledger.meta` cache), `spend --stdin`, usage meter readings and projections (`LIBELLUS_CONTEXT_WARN`, `LIBELLUS_PAUSE_AT`), Ring-1 read-only lockless `load_report`.
- `src/ablation.rs` - Section 2 opt-in `.libellus/outcomes.jsonl` telemetry (`libellus outcome`, `libellus ablation`, `libellus_ledger(ablation=true)`), 5 `IDEA-16` KPIs, `< 0.80` critic precision alert, spend-ledger token cross-ref, 30-task zero-catch pruning report.
- `src/promote.rs` - Promotion to Relatum (`target: "relatum"`, default, create-only under existing `.swarmnotes/` with `source`/`source_stamp`) and Section 2 durable Git-tracked docs (`target: "docs"` -> `docs/decisions/<slug>.md` for `decision`, `docs/invariants.md` for `dead-end`, idempotent).
- `src/hook.rs` - Host hook snippets (`claude`, `cursor`, `agy`, `generic`) and `hook-run` (`additionalContext` for Claude Code, `injectSteps` for AGY).
- `src/store.rs`, `src/oslock.rs`, `src/fsx.rs`, `src/seq.rs`, `src/reap.rs`, `src/check.rs`, `src/doctor.rs`, `src/ready.rs`, `src/json.rs` - Store lookup (`Store::find` read-only vs `Store::open_or_create` write), OS locks (`flock` / `LockFileEx` + `acquire_or_readonly`), atomic writes and path/slug guards, store checks, diagnostics, bounded JSON.
- `src/sigillum_core.rs` - Verbatim unedited copy of Sigillum's core (`tests/sigillum_copy.rs` verifies stamp against `tests/sigillum/core-stamps.txt` and runs `tests/sigillum/vectors.json`).
- `npm/`, `server.json` - npm wrapper + 5 platform packages and MCP Registry metadata (`tests/npm_versions.rs` enforces version lockstep).

## Hard Invariants

1. **Zero third-party crates:** `[dependencies]`, `[dev-dependencies]`, and `[build-dependencies]` stay empty; `Cargo.lock` holds strictly `1` package (`libellus`). Enforced by `tests/zero_deps.rs`.
2. **Rust-only runtime & never call a model:** No external runtime scripts; no model calls (agents report numbers, Libellus sums/validates).
3. **No TODO or FIXME markers in `src/`.**
4. **Australian spelling & plain ASCII in docs:** Use Australian spelling (`licence`, `canonicalise`, `normalise`, `serialise`) and strict plain ASCII (no em-dashes) in `README.md`, `AGENTS.md`, and `SPEC.md`.
5. **Frozen `src/sigillum_core.rs`:** Never edit `src/sigillum_core.rs` (not even with `cargo fmt`). Verified by `tests/sigillum_copy.rs`. Every note write renders with `Note::seal` (or `render`) to emit a fresh `sha256-c1` `stamp`.
6. **Read-side non-creation (`#153`):** Read commands (`brief`, `ls`, `get`, `board`, `ledger`, `ablation`, `ready`, `check`, `doctor`) use `Store::find` and NEVER create `.libellus/`, `outcomes.jsonl`, or any lock/store file on an untouched repo. Only `init` and explicit write commands create `.libellus/`; only `outcome` creates `outcomes.jsonl`.
7. **Damage is an error & strict path guards:** Never treat a damaged store/ledger as empty or reset it. Never construct paths from user input without `fsx::join_id`, `fsx::join_child`, or `fsx::project_file`. Reject symlinks and Windows reserved device names (`con`, `nul`, etc.).
8. **Atomic writes & OS file locks:** Every write uses `fsx::write_atomic` (`overwrite = false` for new notes and Relatum promotions; `overwrite = true` only on a note's own file during resolve/promote). Locks live in `.libellus/locks/` via `Store::lock(Locked::...)` (`flock` / `LockFileEx`, kernel-released on exit/crash). Never delete lock files and never add pid/age/token stale-lock heuristics. Use `FileLock::acquire_or_readonly` only for read-only sandbox fallback (Ring-1 `ledger::load_report`).
9. **Unknown frontmatter preservation:** Unknown keys on notes and board tasks are preserved verbatim (`note::Extra`) and reported as `check` warnings, never errors. Malformed lines or bad values of known keys remain errors.
10. **MCP surface budgets (`tests/surface.rs`):**
    - 11 tools across 3 groups: `core` (7, always on: `note`, `get`, `resolve`, `ls`, `brief`, `promote`, `doctor`), `ledger` (2: `spend`, `ledger`), `board` (2: `plan`, `board`).
    - Compact `tools/list` JSON MUST stay `<= 9,900` bytes; server `instructions` MUST stay `< 600` bytes. Keep tool/param descriptions short and omit descriptions on batch item fields.
11. **Batch contracts:** `note` and `resolve` batches (`Kind::Batch`, max 50 items) refuse bad items individually and write good items (`partial` first in reply); `plan` ops (`Kind::Objects`, max 100 ops) remain all-or-nothing under `locks/board.lock`.
12. **CRITICAL `groups.rs` parser warning:** `src/groups.rs` scans `AGENTS.md` line-by-line for any triple-backtick fence tagged `agent-tools` without tracking outer fence depth. **NEVER put a backtick-fenced `agent-tools` block inside this `AGENTS.md`!** Show group directives inside a `text` fence instead:

```text
# Put these inside an agent-tools fenced block in a downstream project's AGENTS.md:
libellus: disable ledger
libellus: tools core, ledger
```

## Section 2 (`v1.10.0`) Features & Schemas

- **Ablation telemetry (`src/ablation.rs`):**
  - Storage: `.libellus/outcomes.jsonl` (`MAX_OUTCOMES_BYTES = 16 MiB`, `MAX_OUTCOME_LINE = 64 KiB`, `Locked::Outcomes`).
  - Record keys: `ts`, `task_id`, `risk_tier` (`R0`|`R1`|`R2`), `gen1_pass`, `gen2_pass`, `rollback_count`, `seam_reopens`, `defects_mechanical`, `defects_critic_confirmed`, `defects_critic_false_pos`, `wall_clock_sec`, `committed_sha`, `prefill_tokens?`, `decode_tokens?`, `playbooks_used`, `lenses_used`, `caught_by`.
  - KPIs: `gen1_pass_rate`, `gen2_pass_rate`, `mechanical_capture_ratio`, `critic_precision` (alerts `< 0.80`), `prefill_to_decode_ratio` by `risk_tier` (falls back to spend ledger tokens by `task_id`), plus 30-task zero-catch pruning report (`PRUNE_WINDOW_TASKS = 30`).
- **Docs promotion (`src/promote.rs`):** `promote --target docs` / `libellus_promote(target="docs")` (must omit `scope`) writes ratified `decision` -> `docs/decisions/<slug>.md`, `dead-end` -> `docs/invariants.md`, under `Locked::Docs` + `Locked::Notes(agent)`, idempotent.
- **`FailureCapsule` (`src/capsule.rs`):** Validated on `kind: dead-end` notes when any capsule key is present. Required: `attempt`, `failure_class` (`deterministic_regression`|`intermittent_flake`|`mutation_survivor`|`slo_regression`|`harness_or_fixture_defect`), `next_role` (`builder`|`runner`|`debugger`|`coordinator`|`human`), `brief_attribution_checked: true`. Optional: `failing_command` (<= 240), `error_signature` (<= 200), `causal_fact` / `forbidden_dead_end` / `guardrail` (<= 240), `target_scope`. Hard cap: `12` lines including `---` fences.
- **Typed board edges & claim lease (`src/board.rs`, `src/plan.rs`):**
  - `edges`: list of `<kind>:<task-id>` where `kind` is `blocks`, `validates`, `discovered-from`, `root-cause`, or `supersedes` (also recognised when prefixed in `waits_on`). Self-edges and cycles are rejected.
  - `if_assignee` on `plan` `set` ops enforces owner-matched claim CAS (`#159`).
- **Ring-1 fallback (`src/oslock.rs`, `src/ledger.rs`):** `acquire_or_readonly` returns `Ok(None)` on `PermissionDenied`/`ReadOnlyFilesystem` so `ledger::load_report` works read-only without mutating lockfiles.
- **AGY hooks (`src/hook.rs`):** `libellus hook --agent NAME --host agy` and `libellus hook-run session-start --agent NAME --host agy` emit `{"injectSteps": [...]}`.

## Build, Lint & Test Commands

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

Key test suites to keep green: `tests/surface.rs` (byte budgets), `tests/zero_deps.rs`, `tests/npm_versions.rs`, `tests/sigillum_copy.rs`, `tests/section2.rs`, `tests/oslock.rs`, `tests/compat.rs`, `tests/field_1209.rs`, `tests/field_1211.rs`, `tests/review5.rs` (checks `SPEC.md` and `README.md` exist).

## Gotchas & Safety Notes

- **Do not add an `agent-tools` fence to this `AGENTS.md`:** `src/groups.rs` would parse it live when `libellus-mcp` runs in this repo!
- **Keep `src/lib.rs` crate docs referencing `SPEC.md` and `README.md`:** Enforced by `tests/review5.rs`.
- **Keep version in lockstep across `Cargo.toml`, `server.json`, and `npm/*/package.json`:** Enforced by `tests/npm_versions.rs`.
- **No `README.md` / `AGENTS.md` `include_str!` in `src/`:** Only tests read `sigillum_core.rs` and conformance vectors via `include_str!`.
