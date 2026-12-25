//! Promote one private note into a Relatum store (default) or into
//! Git-tracked durable docs (`--target docs`: `docs/decisions/<slug>.md` for
//! ratified `decision` notes and `docs/invariants.md` for `dead-end`
//! invariants).
//!
//! Relatum is not run and its crate is not copied. This writes the same
//! markdown Relatum would: flat frontmatter (`kind`, `summary`, `author`,
//! `updated`, `tags`, then `source` and `source_stamp`) and a create-only file
//! under `.swarmnotes/`. The store
//! is `$SWARMNOTES_DIR`, else the nearest `.swarmnotes/` walking up. Nothing
//! here creates that folder.

use crate::fsx;
use crate::json::Value;
use crate::note::{self, Note};
use crate::root_ctx::RootOpts;
use crate::store::{Locked, Store};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Supported promotion targets.
pub const TARGETS: &[&str] = &["relatum", "docs"];

/// Promote a note to Relatum (default) or durable Git-tracked `docs`.
pub fn promote_to(
    agent: &str,
    id: &str,
    scope: Option<&str>,
    target: Option<&str>,
) -> Result<Value, String> {
    promote_to_with(agent, id, scope, target, &RootOpts::default())
}

/// Promote a note using explicit per-call `RootOpts`.
pub fn promote_to_with(
    agent: &str,
    id: &str,
    scope: Option<&str>,
    target: Option<&str>,
    opts: &RootOpts,
) -> Result<Value, String> {
    match target.unwrap_or("relatum") {
        "relatum" => {
            let scope = scope
                .filter(|s| !s.is_empty())
                .ok_or("missing required argument: scope (required when target is relatum)")?;
            promote_with(agent, id, scope, opts)
        }
        "docs" => {
            if scope.is_some_and(|s| !s.is_empty()) {
                return Err(
                    "scope is only for target relatum; drop scope when promoting to docs".into(),
                );
            }
            promote_docs_with(agent, id, opts)
        }
        other => Err(format!(
            "target \"{}\" must be one of: {}",
            fsx::clip(other, 40),
            TARGETS.join(", ")
        )),
    }
}

pub fn promote(agent: &str, id: &str, scope: &str) -> Result<Value, String> {
    promote_with(agent, id, scope, &RootOpts::default())
}

pub fn promote_with(agent: &str, id: &str, scope: &str, opts: &RootOpts) -> Result<Value, String> {
    let store = Store::open_with(opts)?;
    let note_path = note::note_path(&store, agent, id)?;
    // The same lock as resolve, held across the read, the Relatum write and
    // the rewrite, so a concurrent resolve or second promote cannot be lost.
    let _lock = if note_path.parent().is_some_and(|parent| parent.is_dir()) {
        Some(store.lock(Locked::Notes(agent))?)
    } else {
        None
    };
    let mut note = note::load_one(&store, agent, id)?;
    if let Some(existing) = &note.promoted {
        return Err(format!("note \"{id}\" is already promoted as {existing}"));
    }
    let kind = relatum_kind(&note)?;
    let root = find_relatum_from(Some(&store.project), opts.allow_home_root)?;
    let base = id_segments(scope, id)?;
    let source = note::note_ref(agent, id);
    let written = write_relatum(&root, &base, &note, agent, kind, &source)?;
    let (rel_id, rel_path) = (written.id, written.path);
    note.promoted = Some(rel_id.clone());
    if let Err(e) = fsx::write_atomic(&note_path, written.note_text.as_bytes(), true) {
        return Err(format!(
            "Relatum note written at {} but the Libellus note at {} was not updated ({e}). promoted is still unset. Remove the Relatum file before retrying, or the retry will choose a new id.",
            rel_path.display(),
            note_path.display()
        ));
    }
    Ok(Value::obj(vec![
        ("id", Value::str(id)),
        ("promoted", Value::str(&rel_id)),
        ("relatum_kind", Value::str(kind)),
        ("path", Value::String(rel_path.display().to_string())),
        ("ref", Value::String(format!("relatum:{rel_id}"))),
        ("stamp", Value::String(written.stamp)),
        ("source", Value::String(source)),
        ("source_stamp", Value::String(written.source_stamp)),
    ]))
}

/// Export a ratified `decision` note to `<project>/docs/decisions/<slug>.md` or
/// a ratified `dead-end` invariant to `<project>/docs/invariants.md`. Repeat
/// calls for the same note are idempotent and write no duplicate entry.
pub fn promote_docs(agent: &str, id: &str) -> Result<Value, String> {
    promote_docs_with(agent, id, &RootOpts::default())
}

pub fn promote_docs_with(agent: &str, id: &str, opts: &RootOpts) -> Result<Value, String> {
    let store = Store::open_with(opts)?;
    let note_path = note::note_path(&store, agent, id)?;
    let _docs_lock = store.lock(Locked::Docs)?;
    let _note_lock = if note_path.parent().is_some_and(|parent| parent.is_dir()) {
        Some(store.lock(Locked::Notes(agent))?)
    } else {
        None
    };
    let mut note = note::load_one(&store, agent, id)?;
    if !matches!(note.kind.as_str(), "decision" | "dead-end") {
        return Err(format!(
            "target \"docs\" exports ratified decision and dead-end notes; note \"{id}\" has kind \"{}\"",
            note.kind
        ));
    }
    if note.status != "resolved" {
        return Err(format!(
            "note \"{id}\" is {}; resolve it before promoting to docs",
            note.status
        ));
    }
    if note.superseded {
        return Err(format!(
            "note \"{id}\" is superseded; promote its replacement instead"
        ));
    }
    let source = note::note_ref(agent, id);
    let marker = format!("<!-- libellus:source={source} -->");
    if let Some(existing) = note.promoted.clone() {
        if !existing.starts_with("docs:") {
            return Err(format!(
                "note \"{id}\" is already promoted as {existing}; a note can be promoted to only one target (relatum or docs)"
            ));
        }
        if let Some(reply) =
            check_existing_docs(&store, opts, id, &note, &existing, &source, &marker)?
        {
            return Ok(reply);
        }
    }
    let slug = doc_slug(id);
    let root = docs_root(&store, opts)?;
    let docs_dir = fsx::join_child(&root, &["docs"])?;
    ensure_dir(&docs_dir)?;
    if note.kind == "decision" {
        export_decision_doc(
            &docs_dir, &note_path, &mut note, agent, &slug, &source, &marker,
        )
    } else {
        export_invariant_doc(
            &docs_dir, &note_path, &mut note, agent, &slug, &source, &marker,
        )
    }
}

/// Repo root where Git-tracked `docs/` lives. When `LIBELLUS_DIR` points to an
/// externalized scratch store and no per-call `project_root` was passed, anchor
/// `docs/` at the active Git repository root (via `velum::root::discover_git_root`).
fn docs_root(store: &Store, opts: &RootOpts) -> Result<PathBuf, String> {
    if opts.project_root.is_some() {
        return Ok(store.project.clone());
    }
    let external = crate::root_ctx::env_store_dir().is_some();
    if !external {
        return Ok(store.project.clone());
    }
    let cwd =
        std::env::current_dir().map_err(|e| format!("cannot read the working folder: {e}"))?;
    match crate::velum::root::discover_git_root(&cwd, opts.allow_home_root) {
        Ok(root) => Ok(root),
        Err(crate::velum::root::RootError::NotGitRepo(_)) => Ok(cwd),
        Err(e) => Err(e.to_string()),
    }
}

fn doc_slug(id: &str) -> String {
    let raw = id.replace('/', "-");
    if fsx::reserved_name(&raw) {
        format!("{raw}-doc")
    } else {
        raw
    }
}

/// Track CommonMark fenced code block state across one line.
fn step_fence(fence: &mut Option<(u8, usize)>, line: &str) -> bool {
    let indent = line.bytes().take_while(|&b| b == b' ').count();
    let rest = &line[indent..];
    if let Some((ch, len)) = *fence {
        if indent <= 3 {
            let count = rest.bytes().take_while(|&b| b == ch).count();
            if count >= len && rest[count..].bytes().all(|b| b == b' ' || b == b'\t') {
                *fence = None;
            }
        }
        return true;
    }
    if indent <= 3 {
        let first = rest.as_bytes().first().copied();
        if matches!(first, Some(b'`' | b'~')) {
            let ch = first.unwrap();
            let count = rest.bytes().take_while(|&b| b == ch).count();
            let info = &rest[count..];
            if count >= 3 && (ch == b'~' || !info.contains('`')) {
                *fence = Some((ch, count));
                return true;
            }
        }
    }
    false
}

/// If `text` ends inside an unclosed fenced code block, append a matching
/// closing fence so subsequent sections stay outside the fence.
fn close_open_fence(text: &mut String) {
    let mut fence = None;
    for raw in text.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        step_fence(&mut fence, line);
    }
    if let Some((ch, len)) = fence {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        for _ in 0..len {
            text.push(ch as char);
        }
        text.push('\n');
    }
}

/// True when `marker` appears as a standalone line outside CommonMark fenced
/// code blocks (<=3 leading spaces, 3+ `` ` `` or `~`; backtick info strings
/// cannot contain `` ` ``, so inline spans like `` ```code``` `` never open a
/// fence). Matching with plain `str::contains` is fooled when another promoted
/// note quotes the marker inside a code block or paragraph.
fn has_source_marker(text: &str, marker: &str) -> bool {
    let mut fence = None;
    for raw in text.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if step_fence(&mut fence, line) {
            continue;
        }
        if line == marker {
            return true;
        }
    }
    false
}

fn check_existing_docs(
    store: &Store,
    opts: &RootOpts,
    id: &str,
    note: &Note,
    existing: &str,
    source: &str,
    marker: &str,
) -> Result<Option<Value>, String> {
    let root = docs_root(store, opts)?;
    let docs_dir = fsx::join_child(&root, &["docs"])?;
    if let Some(rel) = existing.strip_prefix("docs:decisions/") {
        let decisions_dir = fsx::join_child(&docs_dir, &["decisions"])?;
        let path = fsx::join_child(&decisions_dir, &[rel])?;
        if matches!(fsx::file_kind(&path)?, fsx::FileKind::Regular { .. }) {
            let text = fsx::read_strict(&path)?;
            if has_source_marker(&text, marker) {
                return Ok(Some(docs_reply(
                    id,
                    existing,
                    &path,
                    &note::c1_stamp(&text),
                    source,
                    note.stamp.as_deref().unwrap_or(""),
                    true,
                )));
            }
        }
    } else if existing.starts_with("docs:invariants.md") {
        let path = fsx::join_child(&docs_dir, &["invariants.md"])?;
        if matches!(fsx::file_kind(&path)?, fsx::FileKind::Regular { .. }) {
            let text = fsx::read_strict(&path)?;
            if has_source_marker(&text, marker) {
                return Ok(Some(docs_reply(
                    id,
                    existing,
                    &path,
                    &note::c1_stamp(&text),
                    source,
                    note.stamp.as_deref().unwrap_or(""),
                    true,
                )));
            }
        }
    }
    Ok(None)
}

fn export_decision_doc(
    docs_dir: &Path,
    note_path: &Path,
    note: &mut Note,
    agent: &str,
    slug: &str,
    source: &str,
    marker: &str,
) -> Result<Value, String> {
    let decisions_dir = fsx::join_child(docs_dir, &["decisions"])?;
    ensure_dir(&decisions_dir)?;
    for n in 1..1000u32 {
        let file_name = if n == 1 {
            format!("{slug}.md")
        } else {
            format!("{slug}-{n}.md")
        };
        let path = fsx::join_child(&decisions_dir, &[&file_name])?;
        fsx::refuse_special(&path)?;
        let promoted_ref = format!("docs:decisions/{file_name}");
        if matches!(fsx::file_kind(&path)?, fsx::FileKind::Regular { .. }) {
            let existing_text = fsx::read_strict(&path)?;
            if has_source_marker(&existing_text, marker) {
                if note.promoted.as_deref() != Some(promoted_ref.as_str()) {
                    note.promoted = Some(promoted_ref.clone());
                    let note_text = note.seal();
                    fsx::write_atomic(note_path, note_text.as_bytes(), true)?;
                }
                return Ok(docs_reply(
                    &note.id,
                    &promoted_ref,
                    &path,
                    &note::c1_stamp(&existing_text),
                    source,
                    note.stamp.as_deref().unwrap_or(""),
                    true,
                ));
            }
            continue;
        }
        let mut after = note.clone();
        after.promoted = Some(promoted_ref.clone());
        let note_text = after.seal();
        let source_stamp = after.stamp.clone().unwrap_or_default();
        let doc_text = render_decision_doc(note, agent, source, &source_stamp, marker);
        match fsx::write_atomic(&path, doc_text.as_bytes(), false) {
            Ok(()) => {
                if let Err(e) = fsx::write_atomic(note_path, note_text.as_bytes(), true) {
                    return Err(format!(
                        "Doc written at {} but the Libellus note at {} was not updated ({e}).",
                        path.display(),
                        note_path.display()
                    ));
                }
                return Ok(docs_reply(
                    &note.id,
                    &promoted_ref,
                    &path,
                    &note::c1_stamp(&doc_text),
                    source,
                    &source_stamp,
                    false,
                ));
            }
            Err(e) if e.contains("already exists") => continue,
            Err(e) => return Err(format!("decision doc \"{file_name}\" not written: {e}")),
        }
    }
    Err("could not find a free decision doc filename".into())
}

fn export_invariant_doc(
    docs_dir: &Path,
    note_path: &Path,
    note: &mut Note,
    agent: &str,
    slug: &str,
    source: &str,
    marker: &str,
) -> Result<Value, String> {
    let inv_path = fsx::join_child(docs_dir, &["invariants.md"])?;
    fsx::refuse_special(&inv_path)?;
    let promoted_ref = format!("docs:invariants.md#{slug}");
    let existing = match fsx::file_kind(&inv_path)? {
        fsx::FileKind::Missing => None,
        fsx::FileKind::Regular { .. } => Some(fsx::read_strict(&inv_path)?),
        _ => return Err(format!("{} is not a regular file", inv_path.display())),
    };
    if let Some(text) = &existing {
        if has_source_marker(text, marker) {
            if note.promoted.as_deref() != Some(promoted_ref.as_str()) {
                note.promoted = Some(promoted_ref.clone());
                let note_text = note.seal();
                fsx::write_atomic(note_path, note_text.as_bytes(), true)?;
            }
            return Ok(docs_reply(
                &note.id,
                &promoted_ref,
                &inv_path,
                &note::c1_stamp(text),
                source,
                note.stamp.as_deref().unwrap_or(""),
                true,
            ));
        }
    }
    let mut after = note.clone();
    after.promoted = Some(promoted_ref.clone());
    let note_text = after.seal();
    let source_stamp = after.stamp.clone().unwrap_or_default();
    let section = render_invariant_section(note, agent, slug, source, &source_stamp, marker);
    let mut full = existing.unwrap_or_else(|| {
        "# Project Invariants\n\nRatified dead-end invariants and guardrails promoted from Libellus.\n"
            .to_string()
    });
    close_open_fence(&mut full);
    if !full.ends_with('\n') {
        full.push('\n');
    }
    full.push('\n');
    full.push_str(&section);
    fsx::write_atomic(&inv_path, full.as_bytes(), true)
        .map_err(|e| format!("cannot update {}: {e}", inv_path.display()))?;
    if let Err(e) = fsx::write_atomic(note_path, note_text.as_bytes(), true) {
        return Err(format!(
            "Invariant written to {} but the Libellus note at {} was not updated ({e}).",
            inv_path.display(),
            note_path.display()
        ));
    }
    Ok(docs_reply(
        &note.id,
        &promoted_ref,
        &inv_path,
        &note::c1_stamp(&full),
        source,
        &source_stamp,
        false,
    ))
}

fn docs_reply(
    id: &str,
    promoted: &str,
    path: &Path,
    stamp: &str,
    source: &str,
    source_stamp: &str,
    unchanged: bool,
) -> Value {
    Value::obj(vec![
        ("id", Value::str(id)),
        ("target", Value::str("docs")),
        ("promoted", Value::str(promoted)),
        ("path", Value::String(path.display().to_string())),
        ("ref", Value::str(promoted)),
        ("stamp", Value::str(stamp)),
        ("source", Value::str(source)),
        ("source_stamp", Value::str(source_stamp)),
        ("unchanged", Value::Bool(unchanged)),
    ])
}

fn render_decision_doc(
    note: &Note,
    author: &str,
    source: &str,
    source_stamp: &str,
    marker: &str,
) -> String {
    let date = note.created.get(..10).unwrap_or(&note.created);
    let mut s = format!("# Decision: {}\n\n{marker}\n\n", note.summary);
    s.push_str(&format!("- **Source:** `{source}`\n"));
    s.push_str(&format!("- **Author:** `{author}`\n"));
    s.push_str(&format!("- **Date:** {date}\n"));
    if !note.tags.is_empty() {
        s.push_str(&format!("- **Tags:** {}\n", note.tags.join(", ")));
    }
    if !note.evidence.is_empty() {
        let ev: Vec<String> = note.evidence.iter().map(|e| format!("`{e}`")).collect();
        s.push_str(&format!("- **Evidence:** {}\n", ev.join(", ")));
    }
    s.push_str(&format!("- **Source Stamp:** `{source_stamp}`\n\n"));
    let body = if note.body.trim().is_empty() {
        note.summary.as_str()
    } else {
        note.body.trim_end_matches('\n')
    };
    s.push_str(body);
    s.push('\n');
    s
}

fn render_invariant_section(
    note: &Note,
    author: &str,
    slug: &str,
    source: &str,
    source_stamp: &str,
    marker: &str,
) -> String {
    let date = note.created.get(..10).unwrap_or(&note.created);
    let mut s = format!("## {}\n\n{marker}\n\n", note.summary);
    s.push_str(&format!("- **ID:** `{slug}`\n"));
    s.push_str(&format!(
        "- **Source:** `{source}` | **Author:** `{author}` | **Date:** {date}\n"
    ));
    if let Some(c) = &note.capsule {
        s.push_str(&format!(
            "- **Failure Class:** `{}` | **Attempt:** `{}` | **Next Role:** `{}`\n",
            c.failure_class, c.attempt, c.next_role
        ));
        if let Some(v) = &c.causal_fact {
            s.push_str(&format!("- **Causal Fact:** {v}\n"));
        }
        if let Some(v) = &c.forbidden_dead_end {
            s.push_str(&format!("- **Forbidden Dead-End:** {v}\n"));
        }
        if let Some(v) = &c.guardrail {
            s.push_str(&format!("- **Guardrail:** {v}\n"));
        }
        if let Some(v) = &c.failing_command {
            s.push_str(&format!("- **Failing Command:** `{v}`\n"));
        }
        if let Some(v) = &c.error_signature {
            s.push_str(&format!("- **Error Signature:** `{v}`\n"));
        }
        if !c.target_scope.is_empty() {
            s.push_str(&format!(
                "- **Target Scope:** {}\n",
                c.target_scope.join(", ")
            ));
        }
    }
    if !note.evidence.is_empty() {
        let ev: Vec<String> = note.evidence.iter().map(|e| format!("`{e}`")).collect();
        s.push_str(&format!("- **Evidence:** {}\n", ev.join(", ")));
    }
    s.push_str(&format!("- **Source Stamp:** `{source_stamp}`\n"));
    if !note.body.trim().is_empty() {
        s.push('\n');
        s.push_str(note.body.trim_end_matches('\n'));
        s.push('\n');
        close_open_fence(&mut s);
    }
    s
}

fn relatum_kind(note: &Note) -> Result<&'static str, String> {
    match note.kind.as_str() {
        "question" if note.status != "resolved" => Err(format!(
            "note \"{}\" is an open question; resolve it before promoting",
            note.id
        )),
        "question" => Ok("finding"),
        "decision" => Ok("decision"),
        "context" => Ok("context"),
        "finding" => Ok("finding"),
        "dead-end" => Ok("attempt"),
        other => Err(format!("note kind \"{other}\" cannot be promoted")),
    }
}

/// `$SWARMNOTES_DIR`, else the nearest `.swarmnotes/` above the working
/// directory. A missing store is an error and is not created.
///
/// `SWARMNOTES_DIR` is an explicit choice by the host and may lead through a
/// symlink (a shared store, or `/tmp` on macOS). A `.swarmnotes` found by
/// walking up that is a symlink or a file is refused, and the walk does not
/// carry on to a parent store, the same rule as `.libellus`.
pub(crate) fn find_relatum_from(
    start: Option<&Path>,
    allow_home_root: bool,
) -> Result<PathBuf, String> {
    if let Some(env) = std::env::var_os("SWARMNOTES_DIR") {
        if !env.is_empty() {
            let raw = env.to_string_lossy().to_string();
            let dir = PathBuf::from(&env);
            let sanitized = crate::velum::root::validate_root_path(&dir, allow_home_root)
                .map_err(|e| format!("SWARMNOTES_DIR={raw}: {e}"))?;
            let resolved = match fs::canonicalize(&sanitized) {
                Ok(c) => crate::velum::root::strip_verbatim_prefix(&c),
                Err(_) if sanitized.is_absolute() => sanitized.clone(),
                Err(_) => std::env::current_dir()
                    .map(|cwd| crate::velum::root::strip_verbatim_prefix(&cwd.join(&sanitized)))
                    .unwrap_or_else(|_| sanitized.clone()),
            };
            crate::velum::root::validate_root_path(&resolved, allow_home_root)
                .map_err(|e| format!("SWARMNOTES_DIR={raw}: {e}"))?;
            if resolved.file_name().and_then(|n| n.to_str()) == Some(".swarmnotes") {
                if let Some(parent) = resolved.parent() {
                    crate::velum::root::validate_root_path(parent, allow_home_root)
                        .map_err(|e| format!("SWARMNOTES_DIR={raw}: {e}"))?;
                }
            }
            if !sanitized.is_dir() {
                return Err(format!("SWARMNOTES_DIR={raw} is not a directory"));
            }
            return Ok(sanitized);
        }
    }
    let owned_start;
    let mut cur = match start {
        Some(p) => p,
        None => {
            owned_start = std::env::current_dir()
                .map_err(|e| format!("cannot read the working folder: {e}"))?;
            owned_start.as_path()
        }
    };
    loop {
        if crate::root_ctx::stop_before_ancestor(cur, allow_home_root) {
            break;
        }
        let cand = cur.join(".swarmnotes");
        if let Ok(meta) = fs::symlink_metadata(&cand) {
            if meta.is_dir() {
                return Ok(cand);
            }
            return Err(format!(
                "{} is not a folder (a symlink or file); refusing to use it or a Relatum store above it. Set SWARMNOTES_DIR to choose a store on purpose.",
                cand.display()
            ));
        }
        match cur.parent() {
            Some(parent) => cur = parent,
            None => break,
        }
    }
    Err("no .swarmnotes/ found. Run `relatum init`, or set SWARMNOTES_DIR".into())
}

fn id_segments(scope: &str, id: &str) -> Result<Vec<String>, String> {
    reject_escape(scope)?;
    let scope = scope.trim_matches('/');
    if scope.is_empty() {
        return Err("scope is empty".into());
    }
    let mut segs = Vec::new();
    for part in scope.split('/') {
        if !valid_relatum_segment(part) {
            return Err(format!(
                "invalid scope \"{}\": each segment must match _?[a-z0-9][a-z0-9-]*",
                fsx::clip(scope, 60)
            ));
        }
        if fsx::reserved_name(part) {
            return Err(format!(
                "invalid scope \"{}\": \"{part}\" is a device name on Windows (con, prn, aux, nul, com1-9, lpt1-9)",
                fsx::clip(scope, 60)
            ));
        }
        segs.push(part.to_string());
    }
    for part in id.split('/') {
        if !valid_relatum_segment(part) {
            return Err(format!(
                "invalid id \"{}\": each segment must match _?[a-z0-9][a-z0-9-]*",
                fsx::clip(id, 60)
            ));
        }
        segs.push(part.to_string());
    }
    Ok(segs)
}

fn reject_escape(scope: &str) -> Result<(), String> {
    if scope.is_empty() || scope.contains('\0') || scope.contains('\\') {
        return Err(format!(
            "invalid scope \"{}\": use slug segments inside the Relatum store",
            fsx::clip(scope, 60)
        ));
    }
    let path = Path::new(scope);
    if path.is_absolute()
        || path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir
                    | Component::Prefix(_)
                    | Component::RootDir
                    | Component::CurDir
            )
        })
    {
        return Err(format!(
            "scope \"{}\" must stay inside the Relatum store",
            fsx::clip(scope, 80)
        ));
    }
    Ok(())
}

/// Relatum id segment: `_?[a-z0-9][a-z0-9-]*`.
fn valid_relatum_segment(seg: &str) -> bool {
    let b = seg.as_bytes();
    if b.is_empty() {
        return false;
    }
    let mut i = 0;
    if b[0] == b'_' {
        i = 1;
    }
    if i >= b.len() || !(b[i].is_ascii_lowercase() || b[i].is_ascii_digit()) {
        return false;
    }
    i += 1;
    while i < b.len() {
        if !(b[i].is_ascii_lowercase() || b[i].is_ascii_digit() || b[i] == b'-') {
            return false;
        }
        i += 1;
    }
    true
}

/// What `write_relatum` wrote, and the Libellus note text to write next.
struct Written {
    id: String,
    path: PathBuf,
    /// The `sha256-c1` stamp of the whole Relatum file.
    stamp: String,
    /// The Libellus note after promotion, with `promoted` and a fresh stamp.
    note_text: String,
    /// That note's stamp, recorded in the Relatum note as `source_stamp`.
    source_stamp: String,
}

/// Write the Relatum note under the first free id. For each candidate id the
/// Libellus note is rendered as it will be after promotion (`promoted` set to
/// that id), so `source_stamp` is the stamp the Libellus note keeps.
fn write_relatum(
    root: &Path,
    base: &[String],
    note: &Note,
    author: &str,
    kind: &str,
    source: &str,
) -> Result<Written, String> {
    if !root.is_dir() {
        return Err("no .swarmnotes/ found. Run `relatum init`, or set SWARMNOTES_DIR".into());
    }
    for n in 1..1000u32 {
        let segs = suffixed(base, n);
        let rel_id = segs.join("/");
        let mut after = note.clone();
        after.promoted = Some(rel_id.clone());
        let note_text = after.seal();
        let source_stamp = after.stamp.unwrap_or_default();
        let text = render_relatum(note, author, kind, source, &source_stamp);
        let bytes = text.as_bytes();
        let rel = fsx::join_child(root, &segs.iter().map(String::as_str).collect::<Vec<_>>())?;
        let path = rel.with_extension("md");
        let parent = path
            .parent()
            .ok_or_else(|| format!("{} has no parent folder", path.display()))?;
        ensure_dir(parent)?;
        match fsx::write_atomic(&path, bytes, false) {
            Ok(()) => {
                return Ok(Written {
                    id: rel_id,
                    path,
                    stamp: note::c1_stamp(&text),
                    note_text,
                    source_stamp,
                })
            }
            Err(e) if e.contains("already exists") => continue,
            Err(e) => return Err(format!("Relatum note \"{rel_id}\" not written: {e}")),
        }
    }
    Err("could not find a free Relatum id".into())
}

fn suffixed(base: &[String], n: u32) -> Vec<String> {
    let mut segs = base.to_vec();
    if n > 1 {
        if let Some(last) = segs.last_mut() {
            last.push_str(&format!("-{n}"));
        }
    }
    segs
}

fn ensure_dir(dir: &Path) -> Result<(), String> {
    match fs::symlink_metadata(dir) {
        Ok(m) if m.file_type().is_symlink() => Err(format!(
            "{} is a symlink; refusing to follow it",
            dir.display()
        )),
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(format!("{} is not a directory", dir.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => fsx::make_private_dir(dir),
        Err(e) => Err(format!("cannot create {}: {e}", dir.display())),
    }
}

/// Relatum reads a value shaped `[...]` as a list, which would leave the note
/// with no summary. Such a summary gets a trailing `.` so it stays a string.
fn relatum_summary(summary: &str) -> String {
    let t = summary.trim();
    if t.starts_with('[') && t.ends_with(']') {
        format!("{t}.")
    } else {
        summary.to_string()
    }
}

fn render_relatum(
    note: &Note,
    author: &str,
    kind: &str,
    source: &str,
    source_stamp: &str,
) -> String {
    let mut s = String::from("---\n");
    s.push_str(&format!(
        "kind: {kind}\nsummary: {}\nauthor: {author}\nupdated: {}\n",
        relatum_summary(&note.summary),
        fsx::today()
    ));
    if !note.tags.is_empty() {
        s.push_str(&format!("tags: [{}]\n", note.tags.join(", ")));
    }
    s.push_str(&format!("source: {source}\nsource_stamp: {source_stamp}\n"));
    s.push_str("---\n\n");
    let mut body = if note.body.trim().is_empty() {
        note.summary.clone()
    } else {
        note.body.clone()
    };
    if !note.evidence.is_empty() {
        body.push_str("\n\nEvidence: ");
        body.push_str(&note.evidence.join(", "));
    }
    s.push_str(body.trim_end_matches('\n'));
    s.push('\n');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_match_relatum() {
        assert!(valid_relatum_segment("_shared"));
        assert!(valid_relatum_segment("net"));
        assert!(valid_relatum_segment("a-b"));
        assert!(!valid_relatum_segment(""));
        assert!(!valid_relatum_segment("_"));
        assert!(!valid_relatum_segment("__a"));
        assert!(!valid_relatum_segment("Net"));
        assert!(!valid_relatum_segment("-a"));
        assert!(!valid_relatum_segment(".."));
        assert!(reject_escape("../x").is_err());
        assert!(reject_escape("/etc/passwd").is_err());
        assert!(reject_escape("a/../../b").is_err());
        assert!(id_segments("a/./b", "pick").is_err());
        assert!(id_segments("_shared/net", "retry/post").is_ok());
        assert!(reject_escape("_shared/net").is_ok());
    }

    #[test]
    fn questions_wait_until_resolved() {
        let mut note = Note {
            id: "q".into(),
            kind: "question".into(),
            status: "open".into(),
            summary: "s".into(),
            agent: "main".into(),
            created: "t".into(),
            evidence: vec![],
            tags: vec![],
            promoted: None,
            seq: None,
            superseded: false,
            lane: None,
            renewed: None,
            expired: None,
            capsule: None,
            body: String::new(),
            stamp: None,
            drifted: false,
            extra: Vec::new(),
        };
        assert!(relatum_kind(&note).is_err());
        note.status = "resolved".into();
        assert_eq!(relatum_kind(&note).unwrap(), "finding");
        note.kind = "dead-end".into();
        assert_eq!(relatum_kind(&note).unwrap(), "attempt");
    }
}
