# Libellus

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**A private lab notebook, cost ledger, and shared project checklist for AI coding assistants -- so long sessions never lose their memory when conversations get compacted.**

When you work with an AI coding assistant on a multi-hour task, its conversation window eventually fills up and gets compressed into a short summary ("compaction"). Almost every time that happens, the assistant forgets something critical: the open question it was still waiting on, the broken approach it already ruled out two hours ago, the exact state of its task list, or how much token budget the run has spent so far.

Libellus gives each assistant its own tidy notebook and expense tracker on disk, plus one shared checklist board that humans can view in a browser at any time.

## Why It Matters (Plain English)

Think of Libellus like giving every AI assistant **a pocket notebook, an expense receipt book, and a shared whiteboard**:

- **Survives conversation resets automatically:** Right after a chat starts or compacts, one short command hands the assistant a crisp, up-to-date briefing -- current state, open tasks, unanswered questions, ruled-out dead ends, and spend totals -- never stale and never bloated.
- **No more repeating dead ends:** When an approach fails, the assistant records why (and with structured failure capsules, exactly what failed and which specialist role should handle it next) so neither it nor a helper wastes another hour trying the same broken fix.
- **A shared task board humans can read offline:** A lead assistant and its sub-agents track progress on one shared task tree with dependencies. Every update refreshes a clean, read-only `board.html` dashboard that you can open directly in any browser with zero setup.
- **Promote proven answers into team memory:** Notes stay private to each assistant until they are ready; one command promotes a verified decision either to [Relatum](https://github.com/IronAdamant/Relatum) (shared swarm notes) or straight into your repository's permanent `docs/decisions/` and `docs/invariants.md` files.
- **Track spend and measure real quality:** Add up token usage and micro-dollar costs across agents, project when usage limits will be hit, and (opt-in) measure first-pass quality KPIs to see which review rules actually catch bugs and which ones are dead weight.
- **Zero bloat, zero cloud lock-in:** One standalone Rust binary with zero third-party dependencies. Plain local files, no account, and no background daemon.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/board-dark.png">
  <img alt="The Libellus board page: two projects with progress bars and a kanban of todo, doing, blocked and done tasks, owned by a main agent and two sub-agents" src="docs/images/board-light.png">
</picture>

*The read-only board page (`board.html`) for a demo project: a main agent and two sub-agents (`sub-1`, `sub-2`) sharing one plan.*

### What Libellus Deliberately Does Not Do

- **Never calls an AI model:** Assistants report their own notes, tokens, and costs; Libellus validates, stores, and summarises them deterministically.
- **Not a secrets vault:** "Private" means separated per agent folder. Anyone with access to the same OS user account can read the files.
- **Respects suite boundaries:** Shared swarm notes belong to [Relatum](https://github.com/IronAdamant/Relatum), code maps to Stele-Context, per-file change notes to Wikifier, verified dependency-ordered code plans to [Trammel](https://github.com/IronAdamant/Trammel) (Libellus's board is the agents' working task list, not that), live locks to CoordinationHub, integrity seals to [Sigillum](https://github.com/IronAdamant/Sigillum), and claim verification to [Adsertio](https://github.com/IronAdamant/Adsertio).

---

## Technical Reference

> **AI coding agents:** Read [AGENTS.md](AGENTS.md) first for the single-file repository guide, module map, hard invariants, schemas, MCP byte budgets, and exact build/test commands. To teach agents in your own project how to use Libellus, see [AGENTS.snippet.md](AGENTS.snippet.md).

### Architecture & Zero-Dependency Guarantee

Libellus (`v1.10.0`) is a single std-only Rust crate (`[dependencies]`, `[dev-dependencies]`, and `[build-dependencies]` are all empty; `Cargo.lock` contains strictly 1 package; enforced by `tests/zero_deps.rs`). MIT licence.

It ships two binaries over the same `.libellus/` file store:
- `libellus` -- CLI tool
- `libellus-mcp` -- stdio JSON-RPC 2.0 MCP server (`libellus mcp` runs the same server)

Complete file formats and wire contracts are specified in [SPEC.md](SPEC.md).

### Recent Additions

1. **Expiry by default:**
   - Unanswered open questions close as "expired, unanswered" after `LIBELLUS_EXPIRE_DAYS` (default `7`; `0` = never), are announced once in the next brief (at most 5 newest plus count and reopen/list calls), and reopen with `libellus_resolve keep=["<id>"]`.
   - `doing` tasks unchanged for `LIBELLUS_STALL_DAYS` (default `7`; `0` = never) move to `blocked` marked stalled (never deleted); open projects unchanged for `LIBELLUS_ARCHIVE_DAYS` (default `7`; `0` = never) archive to `board/archive/` and restore with `libellus_plan restore="<folder>"`.
2. **Opt-in quality outcomes & KPI report:**
   - Stores task outcomes in `.libellus/outcomes.jsonl` (opt-in; reads never create `.libellus/` or `outcomes.jsonl`; caps: `16 MiB` file, `64 KiB` line), keyed by `task_id` so repeats are never double-counted.
   - CLI: `libellus outcome` (flags or `--stdin`) appends under `Locked::Outcomes`; `libellus ablation [--risk_tier R0|R1|R2] [--json]` prints a compact text summary by default or JSON with `--json`. MCP: `libellus_ledger` with `outcome: {...}` records an outcome, and `ablation: true` returns the KPI report.
   - Computes 5 aggregate quality KPIs (there are no A/B arms):
     1. First-Pass Yield (`gen1_pass_rate`)
     2. Clean-Slate Reset Lift (`gen2_pass_rate` on Gen-1 failures)
     3. Mechanical Capture Ratio (`mechanical_capture_ratio`)
     4. Critic Precision (`critic_precision`, with `< 0.80` alert threshold)
     5. `prefill_to_decode_ratio` grouped by `risk_tier` (`R0`/`R1`/`R2`), cross-referencing `.libellus/agents/*/ledger.jsonl` when per-outcome token counts are omitted (unreadable ledgers are reported in `warnings`)
   - Includes a 30-task zero-catch pruning report flagging playbooks and lenses that caught zero defects across the window.
3. **Durable Git-tracked docs promotion:**
   - `libellus promote --target docs` / `libellus_promote` with `target: "docs"` exports ratified (`resolved`, non-superseded) `decision` notes to `<project>/docs/decisions/<slug>.md` and `dead-end` invariants to `<project>/docs/invariants.md`. Repeat calls are idempotent and write no duplicate entries. Default target remains `"relatum"` (with `scope`). Targets are exclusive: a note promotes to Relatum or docs, not both.
4. **Validated `FailureCapsule` frontmatter & Gen-2 Failure Inoculation Block (`capsule-inoculation`):**
   - Legacy `dead-end` notes remain valid unchanged.
   - Structured capsules (`--capsule JSON`, `--capsule-file PATH`, or `capsule` in MCP `libellus_note`) validate 4 required fields (`attempt`, `failure_class`, `next_role`, `brief_attribution_checked: true`), 6 diagnostic fields (`failing_command`, `error_signature`, `causal_fact`, `forbidden_dead_end`, `guardrail`, `target_scope`), and 5 optional inoculation fields (`exit_code`, `source_location`, `root_error`, `defect_trigger_symptom`, `one_guardrail`).
   - 5-way failure taxonomy (`deterministic_regression`, `intermittent_flake`, `mutation_survivor`, `slo_regression`, `harness_or_fixture_defect`) mapped to 5 roles (`builder`, `runner`, `debugger`, `coordinator`, `human`).
   - `libellus capsule-inoculation --id <note> [--json] [--verbose] [--max-bytes N]` and MCP `libellus_capsule_inoculation` distil any `FailureCapsule` note into a compact (`<= 2 KiB` default) zero-history Gen-2 Failure Inoculation Block (`failing_command`, `exit_code`, `source_location`, `root_error`, `defect_trigger_symptom`, `one_guardrail`, plus concise Markdown).
5. **Shared Standalone Conventions (Velum 0.3.0):**
   - **Dynamic git-root discovery & `$HOME` refusal:** Every CLI command and MCP tool accepts `--project-root` / `project_root` and `--allow-home-root` / `allow_home_root`, resolving the nearest git root via embedded `velum::root` and refusing `$HOME` and filesystem roots unless overridden (preserving explicit `LIBELLUS_DIR` / `LIBELLUS_STORE`).
   - **Compact-by-default outputs (`<= 2-4 KiB`):** `brief`, `ls`, `board`, `ledger`, `ablation`, `doctor`, and `capsule-inoculation` shape large responses via embedded `velum::compact` with `truncated_count`, `verbose_hint`, and opt-in `--verbose` / `verbose: true` or `--max-bytes` / `max_bytes`.
   - **5-state `health` in `libellus ready --json`:** Emits canonical `velum::health::ReadyEnvelope` (`UNINDEXED | INDEXING | READY_EMPTY | READY | ERROR`); empty or missing stores report `READY_EMPTY`, never false-green `PASS`.
6. **Typed board edges & `if_assignee` compare-and-swap:**
   - Five typed directed board edges (`blocks`, `validates`, `discovered-from`, `root-cause`, `supersedes`) written as `<kind>:<task-id>` in `edges` (or exact typed `waits_on`). `discovered-from` is provenance, not a dependency. Cycles, dangling edges, or malformed edges already on disk are reported as warnings without locking the board; only new cycles are refused.
   - `if_assignee` compare-and-swap check (no expiry) on `plan` `set` operations prevents concurrent sub-agents from overwriting another agent's owned task.
6. **Read-only sandbox fallback:**
   - `FileLock::acquire_or_readonly` falls back cleanly to lockless reads when the OS denies opening or locking a lockfile with `PermissionDenied` or `ReadOnlyFilesystem`, enabling read-only `ledger::load_report` inside read-only sandboxes while still rejecting symlinks and active lock contention.
7. **Antigravity (AGY) hook support:**
   - `libellus hook --agent NAME --host agy` prints `.agents/hooks.json` / `~/.gemini/config/hooks.json` setup, and `libellus hook-run session-start --agent NAME --host agy` emits `{"injectSteps": [...]}`.

### Install

With npm (Node 18+; zero-dependency launcher installing only the prebuilt binary for your OS/CPU):

```sh
npm install -g @iron_adamant/libellus     # puts libellus and libellus-mcp on PATH
npx -y @iron_adamant/libellus --help      # or run without installing
```

Or download release archives from the [latest release](https://github.com/IronAdamant/Libellus/releases/latest) and verify `SHA256SUMS`:

| Platform | Archive |
|---|---|
| Linux x64 | `libellus-<version>-x86_64-unknown-linux-gnu.tar.gz` |
| Linux arm64 | `libellus-<version>-aarch64-unknown-linux-gnu.tar.gz` |
| macOS Intel | `libellus-<version>-x86_64-apple-darwin.tar.gz` |
| macOS Apple Silicon | `libellus-<version>-aarch64-apple-darwin.tar.gz` |
| Windows x64 | `libellus-<version>-x86_64-pc-windows-msvc.zip` |

Or build from source (Rust 1.83+; Libellus is not on crates.io):

```sh
git clone https://github.com/IronAdamant/Libellus
cd Libellus
cargo build --release --locked            # target/release/libellus and libellus-mcp
```

### CLI Quick Tour

```sh
cd your-project
libellus init                                  # creates .libellus/ here (first write also creates it)

# Notes: question, resolve, get, batch, and FailureCapsule on dead-end
libellus note --agent main --kind question --summary "Does retry apply to POST?"
libellus resolve --agent main --id does-retry-apply-to-post --outcome "No, GET only."
libellus get --agent main --id does-retry-apply-to-post
libellus note --agent main --notes-file notes.json
libellus note --agent main --kind dead-end --summary "Global middleware breaks streaming" \
  --capsule '{"attempt":"1","failure_class":"deterministic_regression","next_role":"builder","brief_attribution_checked":true}'

# Shared board: outline, typed edges, if_assignee compare-and-swap, replace
libellus plan --agent main --outline-file plan.md
libellus plan --agent main --ops '[{"add":{"title":"Retry tests","edges":["validates:retry-post"]}},{"set":{"id":"home-page","if_assignee":"main","status":"done"}}]'
libellus board --agent main

# Promote to Relatum (default) or durable Git-tracked docs
libellus promote --agent main --id retry-only-get --scope net
libellus promote --agent main --id retry-only-get --target docs

# Spend, usage meter readings, ablation outcomes, and KPIs
libellus spend --agent main --task retry --tokens_in 100 --tokens_out 20 --cost_micro_usd 1000
libellus spend --stdin < usage.jsonl
libellus reading --limit weekly --percent 87
libellus ledger --json
libellus outcome --task_id retry-1 --risk_tier R1 --gen1_pass true
libellus ablation --json

# Readiness and compaction brief
libellus ready --json
libellus brief --agent main
```

Set `LIBELLUS_AGENT=main` to omit `--agent` (except `libellus ledger`, which totals all agents when `--agent` is omitted). Flags accept `--name value`, `--name=value`, and `--name -- --value`.

#### Compaction Brief & Anti-Drift Rules

The brief is bounded to `8 KiB` (default 5 items per section, `--max_items` up to 50, newest first, every item suffixed with age `45m`/`5h`/`3d`, never cutting mid-word or mid-line):

- **One state slot:** Writing a `context` note retires older state notes automatically (except batches with 2+ `context` items or items tagged `from-compact`). State notes older than `LIBELLUS_STATE_DAYS` (default `3`) are not shown as current.
- **Supersedes, lanes & renewals:** Any note can pass `--supersedes ID` to retire earlier notes; questions can carry `--lane SLUG` and close together via `resolve --lane SLUG`, or renew with `resolve --keep ID`.
- **Staleness & likeness:** `doing` tasks unchanged for `LIBELLUS_DOING_DAYS` (`3`) show `stale`; projects idle for `LIBELLUS_PROJECT_DAYS` (`3`) show "possibly stale"; questions older than `LIBELLUS_QUESTION_DAYS` (`3`) list under "Old questions". Deterministic word-overlap flags near-duplicate open questions (`similar`) and "Looks answered" suggestions.
- **Canonical stamps & unknown keys:** Every note embeds a `sha256-c1` `stamp` via a verbatim subset copy of Velum's `crypto.rs` and `stamp.rs` under `src/velum/` (`tests/velum_copy.rs`, verified by `velum embed-check`). External edits flag `"drifted": true`. Unknown frontmatter keys on notes and board tasks are preserved verbatim on rewrites (`check` warning only).

#### Note Kinds & Board Rules

| Kind | Use |
|---|---|
| `context` | Current state slot (newest shown in brief; writing a new one retires older states) |
| `decision` | A ratified choice and rationale |
| `question` | Open uncertainty (starts `open`; resolved with `--outcome`) |
| `dead-end` | Ruled-out approach (optionally carrying validated `FailureCapsule` frontmatter) |
| `finding` | Observed fact or discovery |

Board checkboxes: `[ ]` todo, `[~]` doing, `[!]` blocked, `[x]` done, `[-]` dropped (up to 6 levels deep, 200 tasks per outline, 100 ops per `plan` call). Completing all children auto-closes parents and archives completed projects under `.libellus/board/archive/`. Every board write updates `.libellus/board.html` (escaped, zero scripts, offline light/dark).

#### File Layout

Store lookup walks up for `.libellus/` or uses `$LIBELLUS_DIR` (reads never create `.libellus/`):

```
.libellus/
  agents/<agent>/notes/<id>.md    private notes
  agents/<agent>/seq              note counter
  agents/<agent>/ledger.jsonl     append-only spend ledger (32 MiB cap; archive rotates)
  agents/<agent>/ledger.meta      totals cache, rebuilt automatically if absent
  agents/<agent>/archive/         archived ledgers
  board/<id>.md                   shared board task files (with optional typed edges)
  board/seq                       board counter
  board/archive/<project>/        archived completed projects
  board.html                      read-only offline dashboard
  locks/                          OS file locks (flock / LockFileEx; never delete)
  outcomes.jsonl                  opt-in ablation telemetry (created only on `outcome` write)
```

### MCP Server (`libellus-mcp`)

Claude Code (`.mcp.json`) or Cursor (`.cursor/mcp.json`):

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

Or via `npx`: `"command": "npx", "args": ["-y", "@iron_adamant/libellus", "mcp"]`.
- Claude Code CLI: `claude mcp add libellus -- npx -y @iron_adamant/libellus mcp`
- Antigravity (AGY): `agy mcp add libellus -- libellus-mcp`
- MCP Registry ID: `io.github.IronAdamant/libellus`. Set `LIBELLUS_DIR` only if the host starts outside the project.

#### MCP Tools (12 Tools Across 3 Groups) & Byte Budgets

| Tool | Group | Purpose |
|---|---|---|
| `libellus_note` | `core` | Write 1 or up to 50 notes (`notes`, partial-refusal batch); supports `supersedes`, `lane`, `capsule` |
| `libellus_get` | `core` | Read one note with body, `stamp`, and `drifted` flag |
| `libellus_resolve` | `core` | Resolve 1 or up to 50 notes (`items`, partial-refusal), `--supersede`, `lane`, or `keep` |
| `libellus_ls` | `core` | List agent notes with cursor paging (`before_id` / `next_before_id`) and compact default |
| `libellus_brief` | `core` | Render bounded compaction brief (with open board tasks and spend summary) |
| `libellus_promote` | `core` | Promote note to Relatum (`target: "relatum"`, default) or repo docs (`target: "docs"`) |
| `libellus_capsule_inoculation` | `core` | Distil a `FailureCapsule` dead-end note into a compact Gen-2 Failure Inoculation Block |
| `libellus_doctor` | `core` | Diagnose setup and verify notes, ledgers, and board (`fix` clears stale temps / 1.3 locks) |
| `libellus_spend` | `ledger` | Record step tokens/cost or usage meter reading (`limit`/`percent`); 32 MiB cap |
| `libellus_ledger` | `ledger` | Spend totals, context warnings, limit projections, `archive: true`, `ablation: true` KPIs, or record `outcome` |
| `libellus_plan` | `board` | Atomic board mutations: up to 100 `ops` (`edges`, `if_assignee`), `outline`, or `replace` |
| `libellus_board` | `board` | Render board tree with counts, filterable by `owner` or `project` |

- **Wire budgets (`tests/surface.rs`):** Compact `tools/list` JSON is held strictly `<= 13,500` bytes (every group on) and server `instructions` `< 600` bytes.
- **Tool groups:** `core` is always on. Disable `ledger` or `board` via `AGENTS.md` `agent-tools` block or override with `LIBELLUS_TOOLS` / `LIBELLUS_DISABLE`:

````markdown
```agent-tools
libellus: disable ledger
```
````

#### Host Hooks (`libellus hook`)

`libellus hook --agent NAME --host claude|cursor|agy|generic` prints ready-to-paste hook snippets:

| Host | Integration |
|---|---|
| `claude` | `.claude/settings.json` `SessionStart` (`startup|resume|compact`) and `SubagentStart` (exec form, Windows-safe) |
| `cursor` | `.cursor/hooks.json` `sessionStart` (`additional_context`) |
| `agy` | `.agents/hooks.json` or `~/.gemini/config/hooks.json` `SessionStart` (`injectSteps`) |
| `generic` | Plain `libellus brief --agent NAME` command |

### Safety Guarantees & Fail-Loud Design

- **Damage is an error:** Damaged notes or ledgers fail naming the file; never reset or silently treated as empty.
- **Strict path confinement:** Validated lowercase slugs (rejecting Windows device names like `con`/`nul`), no path escapes, symlink refusal on `.libellus`, `.swarmnotes`, `notes/`, `archive/`, and docs promotion paths.
- **OS file locks & atomic writes:** Atomic temp-file rename (`fsx::write_atomic`) paired with OS locks (`flock` on Unix, `LockFileEx` on Windows) in `.libellus/locks/` released immediately by the kernel on exit/crash; read-only sandbox fallback for ledger inspection; `doctor` warns on NFS/SMB.
- **Strict JSON-RPC server:** Invalid JSON, oversized frames, unknown methods/args return errors and keep running; panics are caught and reported.

### Performance

Release build timings on 4-CPU Linux (`docs/perf/1.2.0.md`, `examples/perf.rs`):

| Case | 1.1.2 | 1.2.0+ |
|---|---:|---:|
| `spend`, 100,000 ledger entries, one task | 274 ms | 3.9 ms |
| `brief`, 100,000 different tasks | 13.1 s | 227 ms |
| `ledger`, 100,000 different tasks | 13.5 s | 336 ms |
| Brief text, 100 open questions, `--max_items 3` | 19,001 bytes | 927 bytes |

Board operations on 12-CPU Apple Silicon with 5,000 board tasks and 10,000 notes (`docs/perf/1.3.0.md`): `board` (one project) 67 ms, `plan` tick 246 ms, `plan` 200-task outline 1.5 s, `brief` 253 ms.

### Spend Readings & Limit Projections

Settings: `LIBELLUS_CONTEXT_WARN` (`350000`), `LIBELLUS_PAUSE_AT` (`80`), `LIBELLUS_SPEND_HOURS` (`2`). Limit tokens count `tokens_in + tokens_out + cache_write` (excluding `cache_read`). With >= 2 readings (`libellus reading --limit weekly --percent 87`), `libellus ledger` projects percent/hour burn rate and ETA to 80% and 100%.

### Upgrading

- **1.10.0:** Reads 1.9 and earlier stores unchanged. Additive features (`outcomes.jsonl`, `FailureCapsule` keys on `dead-end`, typed `edges` on board tasks, `docs` promote target, AGY hooks, read-only lock fallback) do not alter existing files until used; `1.7`+ readers preserve any new frontmatter keys verbatim.
- **1.9.0:** Single `context` state slot (retires older states; `LIBELLUS_STATE_DAYS` = `3`), `supersedes`, `lane`, `renewed`, `plan replace`, project ages, long summaries truncated into body with warning.
- **1.8.0:** Partial-refusal batches for `note`/`resolve` (good items land, `refused` lists bad items).
- **1.7.0:** Unknown frontmatter keys preserved verbatim on notes and board tasks (lint warning only).
- **1.6.0:** Added `stamp` to notes and `source`/`source_stamp` on Relatum promotion.
- **1.5.0:** Added `cache_read`, `cache_write`, `context`, `key` ledger fields and `waits_on` on board tasks.
- **1.4.0:** Switched to kernel-released OS locks in `.libellus/locks/`; stop 1.3 writers before first 1.4 write.

Full history: [CHANGELOG.md](CHANGELOG.md).

### Build & Test

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

`tests/zero_deps.rs` enforces zero crates (`Cargo.lock` == 1 package) and `tests/npm_versions.rs` enforces version lockstep across `Cargo.toml`, `server.json`, and all six `npm/` packages (CI also runs `bash npm/pack-check.sh`). See [docs/NPM-FIRST-PUBLISH.md](docs/NPM-FIRST-PUBLISH.md).

### Licence

MIT. See [LICENSE](LICENSE).
