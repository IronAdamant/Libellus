# Libellus: LLM development log

## Project overview

**Libellus** 1.2.0 is a std-only Rust binary (`libellus`, `libellus-mcp`): a private
notepad and number ledger for each AI agent. It does not call an LLM. 1.0.0,
1.1.0 and 1.1.1 are tagged releases.

**Guidelines:** No third-party crates. `[dependencies]`, `[dev-dependencies]` and
`[build-dependencies]` stay empty. No new TODO or FIXME markers in `src/`.

## Active context

- **Version:** 1.2.0 in the tree. 1.0.0, 1.1.0, 1.1.1 and 1.1.2 are GitHub releases.
  The release workflow publishes archives on `v*`. Not on crates.io or npm.
- **Built:** note, get, resolve, ls, brief, promote, spend, ledger; `libellus hook`;
  `LIBELLUS_TOOLS`, `LIBELLUS_DISABLE`, `LIBELLUS_AGENT`.
- **Not in this tree:** npm packages, an MCP Registry entry.

## Session log

---

## 1.2.0: fourth stress test

**Date:** 2026-11-25

- Fixed the Libellus findings from the fourth stress test. Adsertio findings
  were left alone. Ordering uses `seq`. The brief is capped, newest first,
  and names the latest context note and replaced decisions. `spend` stops at
  the 32 MiB cap. `brief` degrades when the ledger cannot be read.
  `libellus archive` keeps a full ledger. Grouping is one pass. Stale locks
  and dead temp files are removed. A failed spend truncates its own partial
  line. `ledger.meta` skips a repeat parse when the file still matches.
- Before and after timings are in `docs/perf/1.2.0.md`. On this 4 CPU
  machine a warm spend at 100,000 entries fell from 274 ms to 3.9 ms.
  A brief over 100,000 tasks fell from 13.1 s to 227 ms. The per-task cache
  stops at 64 tasks: caching all 100,000 made one spend take 26.9 s, which
  was worse than 1.1.2, so that path was rejected. A same-length edit that
  keeps the last line is corrected by `brief`, `ledger` or `check`.

---

## 1.1.2: third verification pass

**Date:** 2026-11-25

- Refused fifos and symlink ledgers. Spend reads the ledger once under the lock.
- Measured spend at 10000 entries: median 14969 us, p95 15455 us, against the
  1.0.0 baseline of 20240 / 21385 us. Numbers are in `docs/perf/1.1.2.md`.
- Note ids, dates, ledger lines, torn lines, size caps, flag syntax, directory
  mode, stale locks, and the MCP version field match the checks in `tests/verify3.rs`.

---

## 1.1.1: Windows release zip

**Date:** 2026-11-25

- Crate version is 1.1.1. No behaviour changes.
- The Windows release archive is a real zip, and the release job checks the
  PK signature and lists the entries before upload.

---

## 1.1.0: faster reads and agent pages

**Date:** 2026-11-25

- Recorded a release baseline, then read note files in parallel and stopped
  spending from parsing the ledger twice. Before and after are in `docs/perf/`.
- `libellus_ls` gained `offset`. Errors for a missing note, a duplicate id, and
  a second resolve name the next call. The brief text ends with a `Next:` line.
- Not tagged.

---

## 1.0.0: release workflow

**Date:** 2026-11-25

- Added `.github/workflows/release.yml`. A `v*` tag builds Linux x64, macOS x64,
  macOS arm64, and Windows x64, writes SHA256SUMS, and opens a GitHub release
  whose notes are the matching CHANGELOG section. No npm and no crates.io.

---

## 1.0.0: the rest of the surface

**Date:** 2026-11-25

- `libellus_get` and `libellus_resolve`, with tests for a missing note, a corrupt
  file, a bad outcome, and a second resolve.
- `libellus_ledger` totals and breakdowns. `LIBELLUS_TOOLS` and `LIBELLUS_DISABLE`
  replace the AGENTS.md line; a typo falls back to core.
- `libellus_promote` writes a Relatum note without running Relatum. An open
  question, a missing store, a second promote, and a path that leaves the store
  are errors.
- `libellus hook` prints a brief snippet for a generic host, Claude Code, and
  Cursor. `LIBELLUS_AGENT` fills a required agent flag.
- Docs and the crate version updated to match the tools that exist.

---

## 0.1.0: scaffold

**Date:** 2026-11-25

- Started as the 8th tool. Built by Grok Bot from the design agreed with Aron, to be
  reviewed and finished in Claude Code.
- The foundations (JSON parser, MCP loop, tool table, atomic writes, path guards)
  were written to avoid the failure modes found across the seven earlier tools.


---

## 2026-12-25: Velum 0.3.0 subset, Failure Inoculation Block Bridge, and Shared Standalone Conventions

**Date:** 2026-12-25

- Updated embedded `src/velum/` verbatim from Velum `0.3.0` (`compact.rs`, `crypto.rs`, `health.rs`, `json.rs`, `json_parse.rs`, `root.rs`, `stamp.rs`) with pinned SHA-256 hashes in `tests/velum_copy.rs`; verified `velum embed-check src/velum` (`release=0.3.0 kind=subset files=8`).
- Added Idea 1.10 Failure Inoculation Block Bridge (`src/inoculation.rs`, CLI `libellus capsule-inoculation`, MCP `libellus_capsule_inoculation`) distilling `FailureCapsule` notes (both explicit structured fields and existing 10-field capsules) into concise Gen-2 inoculation blocks (`failing_command`, `exit_code`, `source_location`, `root_error`, `defect_trigger_symptom`, `one_guardrail`, `markdown`) capped compactly (`<= 2048` bytes default via `velum::compact` unless `verbose: true`).
- Implemented the shared standalone conventions:
  - Per-call `project_root` & `allow_home_root` (`src/root_ctx.rs`, `src/store.rs`, `src/mcp.rs`, `src/hook.rs`, `src/cli.rs`) resolving nearest git root and hard-refusing `$HOME` / filesystem roots via `velum::root` while preserving `LIBELLUS_DIR`/`LIBELLUS_STORE` and non-git temp dirs.
  - Compact-by-default output shaping (`src/compact_out.rs`) across `ls`, `brief`, `board`, `ledger`, `ablation`, `doctor`, and `capsule-inoculation` (`<= 2-3.5 KiB` default with `truncated_count` & `verbose_hint`, opt-in `verbose: true` / `--verbose` / `--max-bytes`).
  - Canonical 5-state `health` (`UNINDEXED | INDEXING | READY_EMPTY | READY | ERROR`) via `velum::health::ReadyEnvelope` in `libellus ready --json` (empty/missing stores report `READY_EMPTY`, never false-green `PASS`).
- Added `tests/idea_110_and_conventions.rs` covering all new surfaces and edge cases; fixed clock-drift expiry in `tests/field_1211.rs` 1.8.0 fixture test.


---

## 2026-12-25: Embedded Velum 0.3.1 Sync

**Date:** 2026-12-25

- Synced all 21 verbatim leaf modules in `src/velum/` from Velum `0.3.1` (`Velum/src/velum_core/`, release stamp `57a963339905385cf60c309ac8cb78658b7616b7dd707e7688bb6998c0c60884`), picking up `VL1-VL7` fixes in `privacy_pem.rs`, `privacy_placeholders.rs`, `privacy_tokens.rs`, `privacy_tokens_prefixes.rs`, `privacy_tokens_urls.rs`, and `root.rs`.
- Updated pinned per-file SHA-256 digests in `tests/velum_copy.rs` to Velum `0.3.1` and verified `velum embed-check src/velum` (`OK (release=0.3.1 kind=subset files=22 stamp=eb962cf21dc64af25b390c0894ba04f32fd36718d436fcfc593feb64d69dcf47)`).

---

## 2026-12-25: Embedded Velum 0.3.2 Sync

**Date:** 2026-12-25

- Synced all 21 verbatim leaf modules in `src/velum/` from Velum `0.3.2` (`Velum/src/velum_core/`, release stamp `f4ba6d6991d5fd3c5dfd03c58eadefc1dbe36ba3501f7331febb59a34f9cc82a`), picking up `MR1-1..MR1-3` fixes in `privacy_placeholders.rs`, `privacy_tokens_urls.rs`, and `root.rs`.
- Updated pinned per-file SHA-256 digests in `tests/velum_copy.rs` to Velum `0.3.2` and verified `velum embed-check src/velum` (`OK (release=0.3.2 kind=subset files=22 stamp=589a49d080c9d77e57cb1f38cec7dc3e50457c790279027c713df3249b046dfe)`).


---

## 2026-12-25: Embedded Velum 0.3.3 Sync

**Date:** 2026-12-25

- Synced all 21 verbatim leaf modules in `src/velum/` from Velum `0.3.3` (`Velum/src/velum_core/`, release stamp `3e027c8e87e9caad14e156edaa6f2f470a9f35d603499c5d41481748ba1df4a7`), picking up JSON-safe `stored_data` fence defanging and Pass #2 fixes in `fence.rs`, `privacy_context.rs`, `privacy_context_eval.rs`, `privacy_pem.rs`, `privacy_tokens_urls.rs`, and `root.rs`.
- Updated pinned per-file SHA-256 digests in `tests/velum_copy.rs` to Velum `0.3.3` and verified `velum embed-check src/velum` (`OK (release=0.3.3 kind=subset files=22 stamp=0b8ba750dfeee437b1acf043c84905a2de4462ef9835263dc4cdaf8d35d6f60a)`).


---

## 2026-12-25: Embedded Velum 0.3.4 Sync

**Date:** 2026-12-25

- Synced all 21 verbatim leaf modules in `src/velum/` from Velum `0.3.4` (`Velum/src/velum_core/`, release stamp `9d050961c80b5cee0ff9c37189ae74aa6f7b52d2edee09a1914b59099a01a73c`), picking up recursive proportional compaction, automatic prompt-sentinel defanging in `fence_stored_data`, expanded AWS IAM redaction prefixes, and UTF-8-safe Windows sysroot validation in `compact.rs`, `fence.rs`, `privacy_tokens*.rs`, and `root.rs`.
- Updated pinned per-file SHA-256 digests in `tests/velum_copy.rs` to Velum `0.3.4` and verified `velum embed-check src/velum` (`OK (release=0.3.4 kind=subset files=22 stamp=b273fbdd8a31d04a9b27514e743d8be93467616a5c23180a0be04991548be7d7)`).
