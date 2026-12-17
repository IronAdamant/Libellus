//! The board: one shared tree of tasks for every agent in the store.
//!
//! ```text
//! .libellus/board/<id>.md                   one task per file
//! .libellus/board/seq                       the board counter
//! .libellus/board/archive/<project>/<id>.md closed projects, kept for history
//! .libellus/board.html                      the read-only page for people
//! ```
//!
//! Notes stay private per agent. The board is the deliberate shared
//! exception: a main agent plans a project and hands subtrees to sub-agents,
//! and every agent ticks off its own tasks. Reading is O(tasks): every file
//! is read once, and the tree is built with one index.

use crate::fsx;
use crate::json::Value;
use crate::note;
use crate::store::Store;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const STATUSES: &[&str] = &["todo", "doing", "blocked", "done", "dropped"];
/// Typed board dependency/provenance edge kinds (`#158`).
pub const EDGE_KINDS: &[&str] = &[
    "blocks",
    "validates",
    "discovered-from",
    "root-cause",
    "supersedes",
];
/// The kanban columns, in order. Dropped tasks are shown apart, collapsed.
pub const COLUMNS: &[&str] = &["todo", "doing", "blocked", "done"];
/// A project is depth 1. Its deepest task is at most depth 6.
pub const MAX_DEPTH: usize = 6;
/// Largest task file read. A task is a few hundred bytes.
pub const MAX_TASK_BYTES: u64 = 65_536;
/// `closed_by` for a parent closed because all its children closed.
pub const BY_CHILDREN: &str = "children";

pub fn is_open(status: &str) -> bool {
    matches!(status, "todo" | "doing" | "blocked")
}

/// The checkbox for a status, as in an outline: `[ ]`, `[~]`, `[!]`, `[x]`, `[-]`.
pub fn mark(status: &str) -> &'static str {
    match status {
        "doing" => "[~]",
        "blocked" => "[!]",
        "done" => "[x]",
        "dropped" => "[-]",
        _ => "[ ]",
    }
}

/// A typed directed edge from one task to another (`<kind>:<target>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub kind: String,
    pub target: String,
}

impl Edge {
    pub fn parse(raw: &str) -> Result<Edge, String> {
        let Some((kind, target)) = raw.split_once(':') else {
            return Err(format!(
                "bad edge \"{}\": use <kind>:<task-id> where kind is one of: {}",
                fsx::clip(raw, 60),
                EDGE_KINDS.join(", ")
            ));
        };
        if !EDGE_KINDS.contains(&kind) {
            return Err(format!(
                "bad edge kind \"{}\" in \"{}\": must be one of: {}",
                fsx::clip(kind, 40),
                fsx::clip(raw, 60),
                EDGE_KINDS.join(", ")
            ));
        }
        if !valid_task_id(target) {
            return Err(format!(
                "bad edge target \"{}\" in \"{}\": must be a task id",
                fsx::clip(target, 60),
                fsx::clip(raw, 60)
            ));
        }
        Ok(Edge {
            kind: kind.to_string(),
            target: target.to_string(),
        })
    }

    pub fn format(&self) -> String {
        format!("{}:{}", self.kind, self.target)
    }
}

/// Parse and deduplicate a list of typed edge strings, refusing self-edges.
pub fn parse_edges(raw: &[String], self_id: Option<&str>) -> Result<Vec<Edge>, String> {
    let mut out = Vec::with_capacity(raw.len());
    for item in raw {
        let edge = Edge::parse(item)?;
        if self_id.is_some_and(|id| id == edge.target) {
            return Err(format!(
                "task \"{}\" cannot have a {} edge to itself",
                edge.target, edge.kind
            ));
        }
        if !out.contains(&edge) {
            out.push(edge);
        }
    }
    Ok(out)
}

/// `waits_on` that is exactly `<edge-kind>:<task-id>` (`blocks:release`)
/// is a typed edge. Anything else is free text, as in 1.9 and earlier, so
/// `blocks: release until CI is green` stays a line of text.
pub fn parse_typed_waits_on(w: &str) -> Option<Edge> {
    let (prefix, _) = w.split_once(':')?;
    if EDGE_KINDS.contains(&prefix) {
        Edge::parse(w).ok()
    } else {
        None
    }
}

/// True for an edge kind that orders work. `discovered-from` records where
/// a task came from; it orders nothing, so it never makes a cycle.
pub fn orders_work(kind: &str) -> bool {
    kind != "discovered-from"
}

#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub status: String,
    /// Empty for a top-level project.
    pub parent: String,
    pub owner: String,
    pub created: String,
    pub updated: String,
    pub updated_by: String,
    /// Creation order across the board. Siblings are listed by it.
    pub seq: u64,
    pub closed: Option<String>,
    /// An agent, or `children`.
    pub closed_by: Option<String>,
    pub outcome: Option<String>,
    /// What this task waits on: a task id, typed edge, or a line of text. Added in 1.5.0.
    pub waits_on: Option<String>,
    /// Cycle-checked typed edges (`blocks`, `validates`, `discovered-from`, `root-cause`, `supersedes`). Added in 1.10.0.
    pub edges: Vec<Edge>,
    /// Entries of `edges` that do not parse (a hand edit, or a newer writer),
    /// or that point at the task itself. Kept verbatim and written back,
    /// named in the board's warnings, and gone when `edges` is set.
    pub bad_edges: Vec<String>,
    /// Unbracketed `edges:` line read from disk (kept verbatim on rewrite so an
    /// unrelated `set` never promotes it into a live bracketed edge).
    pub raw_edges_line: Option<String>,
    pub evidence: Vec<String>,
    /// When a `doing` task with no change for `LIBELLUS_STALL_DAYS` was moved
    /// to `blocked`. Cleared by any later status change. Added in 1.11.0.
    pub stalled: Option<String>,
    /// On a project archived because nothing in it changed for
    /// `LIBELLUS_ARCHIVE_DAYS`: when. Cleared by `restore`. Added in 1.11.0.
    pub archived: Option<String>,
    /// Frontmatter lines whose key this version does not know. Kept verbatim.
    pub extra: Vec<note::Extra>,
}

/// An agent name the board accepts as an owner or a writer.
pub fn valid_agent(name: &str) -> bool {
    fsx::valid_slug(name) && !fsx::reserved_name(name) && name != BY_CHILDREN
}

pub fn check_agent(name: &str, what: &str) -> Result<(), String> {
    if name == BY_CHILDREN {
        return Err(format!(
            "{what} \"children\" is reserved: it marks a parent closed by its children"
        ));
    }
    if !valid_agent(name) {
        return Err(format!(
            "invalid {what} \"{}\": use lowercase letters, digits and '-' (main, sub-2), not a Windows device name",
            fsx::clip(name, 40)
        ));
    }
    Ok(())
}

/// A task id: one slug, not a Windows device name.
pub fn valid_task_id(id: &str) -> bool {
    fsx::valid_slug(id) && !fsx::reserved_name(id)
}

const KEYS: &[&str] = &[
    "title",
    "status",
    "parent",
    "owner",
    "created",
    "updated",
    "updated_by",
    "seq",
    "closed",
    "closed_by",
    "outcome",
    "waits_on",
    "edges",
    "evidence",
    "stalled",
    "archived",
];

impl Task {
    pub fn render(&self) -> String {
        let mut fm: Vec<(&str, String)> = vec![
            ("title", format!("title: {}\n", self.title)),
            ("status", format!("status: {}\n", self.status)),
            (
                "parent",
                if self.parent.is_empty() {
                    "parent:\n".to_string()
                } else {
                    format!("parent: {}\n", self.parent)
                },
            ),
            ("owner", format!("owner: {}\n", self.owner)),
            ("created", format!("created: {}\n", self.created)),
            ("updated", format!("updated: {}\n", self.updated)),
            ("updated_by", format!("updated_by: {}\n", self.updated_by)),
            ("seq", format!("seq: {}\n", self.seq)),
        ];
        if let Some(c) = &self.closed {
            fm.push(("closed", format!("closed: {c}\n")));
        }
        if let Some(c) = &self.closed_by {
            fm.push(("closed_by", format!("closed_by: {c}\n")));
        }
        if let Some(o) = &self.outcome {
            fm.push(("outcome", format!("outcome: {o}\n")));
        }
        if let Some(w) = &self.waits_on {
            fm.push(("waits_on", format!("waits_on: {w}\n")));
        }
        if let Some(raw) = &self.raw_edges_line {
            fm.push(("edges", format!("edges: {raw}\n")));
        } else if !self.edges.is_empty() || !self.bad_edges.is_empty() {
            let mut formatted: Vec<String> = self.edges.iter().map(Edge::format).collect();
            formatted.extend(self.bad_edges.iter().cloned());
            fm.push(("edges", format!("edges: [{}]\n", formatted.join(", "))));
        }
        if !self.evidence.is_empty() {
            fm.push((
                "evidence",
                format!("evidence: [{}]\n", self.evidence.join(", ")),
            ));
        }
        if let Some(x) = &self.stalled {
            fm.push(("stalled", format!("stalled: {x}\n")));
        }
        if let Some(x) = &self.archived {
            fm.push(("archived", format!("archived: {x}\n")));
        }
        let mut s = String::from("---\n");
        s.push_str(&note::weave(&fm, &self.extra));
        s.push_str("---\n");
        s
    }

    /// Strict, like a note: a malformed line, a repeated key, a bad value of
    /// a known key, a missing field, or text after the frontmatter is an
    /// error. A well-formed unknown key is kept (see `note::Extra`).
    pub fn parse(id: &str, text: &str) -> Result<Task, String> {
        let unix;
        let text = if text.contains("\r\n") {
            unix = text.replace("\r\n", "\n");
            unix.as_str()
        } else {
            text
        };
        let mut lines = text.split('\n');
        if lines.next() != Some("---") {
            return Err("does not start with a --- frontmatter line".into());
        }
        let mut fields: Vec<(String, String)> = Vec::new();
        let mut extra: Vec<note::Extra> = Vec::new();
        let mut last_known = "";
        let mut closed = false;
        for line in lines.by_ref() {
            if line == "---" {
                closed = true;
                break;
            }
            if line.trim().is_empty() {
                continue;
            }
            let (k, v) = line
                .split_once(':')
                .ok_or_else(|| format!("bad frontmatter line \"{}\"", fsx::clip(line, 60)))?;
            let (k, v) = (k.trim(), v.trim());
            if fields.iter().any(|(fk, _)| fk == k) || extra.iter().any(|x| x.key == k) {
                return Err(format!("duplicate frontmatter key \"{k}\""));
            }
            let Some(known) = KEYS.iter().find(|&&kk| kk == k) else {
                extra.push(note::extra_line(k, line, last_known)?);
                continue;
            };
            last_known = known;
            fields.push((k.to_string(), v.to_string()));
        }
        if !closed {
            return Err("frontmatter is never closed with ---".into());
        }
        if lines.any(|l| !l.trim().is_empty()) {
            return Err("text after the frontmatter; a task has no body".into());
        }
        let get = |k: &str| {
            fields
                .iter()
                .find(|(fk, _)| fk == k)
                .map(|(_, v)| v.clone())
        };
        let need = |k: &str| {
            get(k)
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("missing frontmatter field \"{k}\""))
        };
        let title = need("title")?;
        validate_title(&title)?;
        let status = need("status")?;
        if !STATUSES.contains(&status.as_str()) {
            return Err(format!(
                "status \"{status}\" is not one of: {}",
                STATUSES.join(", ")
            ));
        }
        let parent = get("parent").ok_or("missing frontmatter field \"parent\"")?;
        if !parent.is_empty() && !valid_task_id(&parent) {
            return Err(format!(
                "parent \"{}\" is not a task id",
                fsx::clip(&parent, 60)
            ));
        }
        if parent == id {
            return Err("a task cannot be its own parent".into());
        }
        let owner = need("owner")?;
        check_agent(&owner, "owner")?;
        let updated_by = need("updated_by")?;
        check_agent(&updated_by, "updated_by")?;
        let stamp = |k: &str, v: &str| -> Result<(), String> {
            if fsx::valid_timestamp(v) {
                Ok(())
            } else {
                Err(format!("{k} \"{v}\" is not YYYY-MM-DDTHH:MM:SSZ"))
            }
        };
        let created = need("created")?;
        stamp("created", &created)?;
        let updated = need("updated")?;
        stamp("updated", &updated)?;
        let seq = note::parse_seq(&need("seq")?).map_err(|e| format!("seq {e}"))?;
        let closed_at = get("closed").filter(|v| !v.is_empty());
        if let Some(c) = &closed_at {
            stamp("closed", c)?;
        }
        let closed_by = get("closed_by").filter(|v| !v.is_empty());
        if let Some(by) = &closed_by {
            if by != BY_CHILDREN {
                check_agent(by, "closed_by")?;
            }
        }
        if is_open(&status) && (closed_at.is_some() || closed_by.is_some()) {
            return Err(format!("status {status} is open but closed is set"));
        }
        if !is_open(&status) && (closed_at.is_none() || closed_by.is_none()) {
            return Err(format!("status {status} needs closed and closed_by"));
        }
        let waits_on = get("waits_on").filter(|v| !v.is_empty());
        if let Some(w) = &waits_on {
            note::validate_outcome(w).map_err(|e| e.replacen("outcome", "waits_on", 1))?;
        }
        // An edge line that is missing brackets or has entries that do not
        // parse is kept and reported, never a reason the whole board cannot load.
        let mut edges = Vec::new();
        let mut bad_edges = Vec::new();
        let mut raw_edges_line = None;
        if let Some(v) = get("edges") {
            match v.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
                Some(inner) => {
                    for raw in inner
                        .split(',')
                        .map(str::trim)
                        .filter(|x| !x.is_empty())
                        .map(String::from)
                    {
                        match Edge::parse(&raw) {
                            Ok(e) if e.target != id => {
                                if !edges.contains(&e) {
                                    edges.push(e);
                                }
                            }
                            _ => bad_edges.push(raw),
                        }
                    }
                }
                None => {
                    let trimmed = v.trim();
                    if !trimmed.is_empty() {
                        bad_edges.push(trimmed.to_string());
                        raw_edges_line = Some(trimmed.to_string());
                    }
                }
            }
        }
        let outcome = get("outcome").filter(|v| !v.is_empty());
        if let Some(o) = &outcome {
            note::validate_outcome(o)?;
        }
        let evidence = match get("evidence") {
            None => Vec::new(),
            Some(v) => v
                .strip_prefix('[')
                .and_then(|r| r.strip_suffix(']'))
                .ok_or("evidence must be written as [a, b]")?
                .split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(String::from)
                .collect(),
        };
        if let Some(bad) = evidence.iter().find(|p| !note::valid_pointer(p)) {
            return Err(format!(
                "bad evidence pointer \"{bad}\" (use tool:reference)"
            ));
        }
        let stalled = get("stalled").filter(|v| !v.is_empty());
        if let Some(x) = &stalled {
            stamp("stalled", x)?;
        }
        let archived = get("archived").filter(|v| !v.is_empty());
        if let Some(x) = &archived {
            stamp("archived", x)?;
        }
        Ok(Task {
            id: id.to_string(),
            title,
            status,
            parent,
            owner,
            created,
            updated,
            updated_by,
            seq,
            closed: closed_at,
            closed_by,
            outcome,
            waits_on,
            edges,
            bad_edges,
            raw_edges_line,
            evidence,
            stalled,
            archived,
            extra,
        })
    }
}

pub fn validate_title(s: &str) -> Result<(), String> {
    note::validate_summary(s).map_err(|e| e.replacen("summary", "title", 1))
}

/// The live board in memory, with a child index. Orphans (a parent that is
/// not on the board) are indexed as roots and named in `warnings`.
#[derive(Clone, Default)]
pub struct Board {
    pub tasks: HashMap<String, Task>,
    kids: HashMap<String, Vec<String>>,
    pub warnings: Vec<String>,
}

impl Board {
    pub fn from_tasks(list: Vec<Task>) -> Result<Board, String> {
        let mut b = Board::default();
        for t in list {
            b.tasks.insert(t.id.clone(), t);
        }
        b.reindex();
        // A loop or a chain deeper than the limit can only come from a hand
        // edit. It is damage, not something to guess around.
        for id in b.tasks.keys() {
            let mut cur = id.as_str();
            let mut depth = 1;
            while let Some(t) = b.tasks.get(cur) {
                if t.parent.is_empty() || !b.tasks.contains_key(&t.parent) {
                    break;
                }
                depth += 1;
                if depth > MAX_DEPTH {
                    return Err(format!(
                        "board task \"{id}\" is more than {MAX_DEPTH} levels deep, or its parents form a loop. Fix the parent fields by hand."
                    ));
                }
                cur = &t.parent;
            }
        }
        let mut orphans: Vec<&Task> = b
            .tasks
            .values()
            .filter(|t| !t.parent.is_empty() && !b.tasks.contains_key(&t.parent))
            .collect();
        orphans.sort_by(|x, y| x.id.cmp(&y.id));
        let notes: Vec<String> = orphans
            .iter()
            .map(|t| {
                format!(
                    "board task \"{}\" names parent \"{}\", which is not on the board. Set its parent with libellus_plan, or move the file into board/archive/ if its project was archived.",
                    t.id, t.parent
                )
            })
            .collect();
        b.warnings.extend(notes);
        let edges = b.edge_warnings();
        b.warnings.extend(edges);
        Ok(b)
    }

    /// The work-ordering graph: each pair `(before, after)` from typed edges
    /// and from `waits_on` that names a task, in prerequisite -> dependent
    /// order:
    /// - `a` has `blocks:b` or `root-cause:b` => `a -> b` (a root cause is
    ///   fixed before what it causes)
    /// - `a` has `validates:b` or `supersedes:b`, or `waits_on` naming `b`
    ///   (plain or typed) => `b -> a`
    ///
    /// `discovered-from` orders nothing and is left out. Edges whose target
    /// is not on the live board (archived or removed) and self-edges are left
    /// out too: they are reported by `edge_warnings`, never a cycle.
    pub fn edge_pairs(&self) -> std::collections::BTreeSet<(String, String)> {
        let mut out = std::collections::BTreeSet::new();
        for (id, t) in &self.tasks {
            let typed = t.edges.iter().cloned().chain(
                t.waits_on
                    .as_deref()
                    .and_then(parse_typed_waits_on)
                    .into_iter(),
            );
            for e in typed {
                if e.target == *id || !orders_work(&e.kind) || !self.tasks.contains_key(&e.target) {
                    continue;
                }
                match e.kind.as_str() {
                    "blocks" | "root-cause" => out.insert((id.clone(), e.target.clone())),
                    _ => out.insert((e.target.clone(), id.clone())),
                };
            }
            if let Some(w) = &t.waits_on {
                if w != id && self.tasks.contains_key(w) {
                    out.insert((w.clone(), id.clone()));
                }
            }
        }
        out
    }

    /// A path `from -> ... -> to` along `pairs`, when there is one.
    fn path_along(
        pairs: &std::collections::BTreeSet<(String, String)>,
        from: &str,
        to: &str,
    ) -> Option<Vec<String>> {
        let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
        for (a, b) in pairs {
            adj.entry(a.as_str()).or_default().push(b.as_str());
        }
        let mut prev: HashMap<&str, &str> = HashMap::new();
        let mut queue = std::collections::VecDeque::from([from]);
        let mut seen = std::collections::HashSet::from([from]);
        while let Some(u) = queue.pop_front() {
            if u == to {
                let mut path = vec![to.to_string()];
                let mut cur = to;
                while cur != from {
                    cur = prev[cur];
                    path.push(cur.to_string());
                }
                path.reverse();
                return Some(path);
            }
            for &v in adj.get(u).map(Vec::as_slice).unwrap_or(&[]) {
                if seen.insert(v) {
                    prev.insert(v, u);
                    queue.push_back(v);
                }
            }
        }
        None
    }

    /// The first cycle among `pairs`, as `a -> b -> a`.
    pub fn cycle_in(pairs: &std::collections::BTreeSet<(String, String)>) -> Option<String> {
        pairs.iter().find_map(|(a, b)| {
            Board::path_along(pairs, b, a).map(|mut p| {
                p.insert(0, a.clone());
                p.join(" -> ")
            })
        })
    }

    /// Refuse a cycle that an edge added since `before` closes. A cycle that
    /// was already on the board when it was read (a hand edit, or a store
    /// written before cycles were checked) does not stop other work: it is
    /// reported, and the op that clears it goes through.
    pub fn check_new_cycles(
        &self,
        before: &std::collections::BTreeSet<(String, String)>,
    ) -> Result<(), String> {
        let after = self.edge_pairs();
        for (a, b) in after.difference(before) {
            if let Some(mut p) = Board::path_along(&after, b, a) {
                p.insert(0, a.clone());
                return Err(format!(
                    "cycle in board edges: {}. Drop one of these edges or waits_on links.",
                    p.join(" -> ")
                ));
            }
        }
        Ok(())
    }

    /// What is wrong with the edges as read, one line each: a cycle, entries
    /// that do not parse, and work-ordering edges whose target is not on the
    /// live board. None of these stops the board from loading.
    pub fn edge_warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(c) = Board::cycle_in(&self.edge_pairs()) {
            out.push(format!(
                "cycle in board edges: {c}. The board still works; clear it with libellus_plan set edges (or waits_on \"\") on one of these tasks."
            ));
        }
        let mut ids: Vec<&String> = self.tasks.keys().collect();
        ids.sort();
        for id in ids {
            let t = &self.tasks[id];
            for bad in &t.bad_edges {
                out.push(format!(
                    "board task \"{id}\" has edge \"{}\", which is not <kind>:<other-task-id>; it is kept but ignored. Clear it with libellus_plan set edges on \"{id}\".",
                    fsx::clip(bad, 60)
                ));
            }
            let mut dangling: Vec<String> = t
                .edges
                .iter()
                .filter(|e| orders_work(&e.kind) && !self.tasks.contains_key(&e.target))
                .map(Edge::format)
                .collect();
            if let Some(w) = &t.waits_on {
                if w == id {
                    out.push(format!(
                        "board task \"{id}\" has waits_on naming itself; it is ignored. Clear it with libellus_plan set waits_on \"\" on \"{id}\"."
                    ));
                } else if let Some(e) = parse_typed_waits_on(w) {
                    if e.target == *id {
                        out.push(format!(
                            "board task \"{id}\" has waits_on \"{w}\" naming itself; it is ignored. Clear it with libellus_plan set waits_on \"\" on \"{id}\"."
                        ));
                    } else if orders_work(&e.kind) && !self.tasks.contains_key(&e.target) {
                        let f = e.format();
                        if !dangling.contains(&f) {
                            dangling.push(f);
                        }
                    }
                }
            }
            if !dangling.is_empty() {
                out.push(format!(
                    "board task \"{id}\" has edges naming tasks not on the live board (archived or removed): {}. They are ignored; drop them with libellus_plan set edges (or waits_on \"\") on \"{id}\".",
                    dangling.join(", ")
                ));
            }
        }
        out
    }

    /// Rebuild the child index, siblings in creation order.
    pub fn reindex(&mut self) {
        let mut kids: HashMap<String, Vec<String>> = HashMap::new();
        for t in self.tasks.values() {
            let key = if t.parent.is_empty() || !self.tasks.contains_key(&t.parent) {
                String::new()
            } else {
                t.parent.clone()
            };
            kids.entry(key).or_default().push(t.id.clone());
        }
        for list in kids.values_mut() {
            list.sort_by(|a, b| {
                let (x, y) = (&self.tasks[a], &self.tasks[b]);
                x.seq.cmp(&y.seq).then_with(|| x.id.cmp(&y.id))
            });
        }
        self.kids = kids;
    }

    /// Index a task just inserted. Its `seq` is the newest, so it goes last
    /// among its siblings.
    pub fn index_added(&mut self, id: &str) {
        let parent = self.tasks[id].parent.clone();
        let key = if self.tasks.contains_key(&parent) {
            parent
        } else {
            String::new()
        };
        self.kids.entry(key).or_default().push(id.to_string());
    }

    pub fn children(&self, id: &str) -> &[String] {
        self.kids.get(id).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn roots(&self) -> &[String] {
        self.children("")
    }

    pub fn get(&self, id: &str) -> Option<&Task> {
        self.tasks.get(id)
    }

    /// 1 for a project.
    pub fn depth(&self, id: &str) -> usize {
        self.path(id).len()
    }

    /// Ids from the project down to `id`.
    pub fn path(&self, id: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = id;
        while let Some(t) = self.tasks.get(cur) {
            out.push(t.id.clone());
            if out.len() > MAX_DEPTH + 1 || t.parent.is_empty() {
                break;
            }
            cur = &t.parent;
        }
        out.reverse();
        out
    }

    /// The project (root) above `id`.
    pub fn project_of(&self, id: &str) -> String {
        self.path(id).into_iter().next().unwrap_or_default()
    }

    /// Levels in the subtree under and including `id`. A leaf is 1.
    pub fn height(&self, id: &str) -> usize {
        1 + self
            .children(id)
            .iter()
            .map(|c| self.height(c))
            .max()
            .unwrap_or(0)
    }

    /// Every task under `id`, not `id` itself, parents before children.
    pub fn descendants(&self, id: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack: Vec<&String> = self.children(id).iter().rev().collect();
        while let Some(c) = stack.pop() {
            out.push(c.clone());
            stack.extend(self.children(c).iter().rev());
        }
        out
    }

    /// Every task depth first, siblings in creation order, with its depth.
    pub fn tree_order(&self) -> Vec<(&Task, usize)> {
        let mut out = Vec::with_capacity(self.tasks.len());
        let mut stack: Vec<(&String, usize)> = self.roots().iter().rev().map(|r| (r, 1)).collect();
        while let Some((id, depth)) = stack.pop() {
            let Some(t) = self.tasks.get(id) else {
                continue;
            };
            out.push((t, depth));
            stack.extend(self.children(id).iter().rev().map(|c| (c, depth + 1)));
        }
        out
    }

    pub fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for t in self.tasks.values() {
            c.add(&t.status);
        }
        c
    }

    pub fn max_seq(&self) -> u64 {
        self.tasks.values().map(|t| t.seq).max().unwrap_or(0)
    }

    /// Each project in tree order with its last change anywhere in it and
    /// its open tasks (the project itself not counted).
    pub fn projects(&self) -> Vec<Project<'_>> {
        self.roots()
            .iter()
            .filter_map(|r| self.get(r))
            .map(|t| {
                let mut changed = t.updated.as_str();
                let mut open = 0;
                for d in self.descendants(&t.id) {
                    if let Some(dt) = self.get(&d) {
                        if dt.updated.as_str() > changed {
                            changed = dt.updated.as_str();
                        }
                        if is_open(&dt.status) {
                            open += 1;
                        }
                    }
                }
                Project {
                    task: t,
                    changed,
                    open,
                }
            })
            .collect()
    }
}

/// A project and how recently anything in it changed.
pub struct Project<'a> {
    pub task: &'a Task,
    /// The newest `updated` time in the project.
    pub changed: &'a str,
    pub open: usize,
}

impl Project<'_> {
    /// True when nothing in it changed for `days` days or more.
    pub fn stale(&self, now: i64, days: u64) -> bool {
        crate::age::secs_since(self.changed, now)
            .is_some_and(|s| s >= days as i64 * crate::age::DAY)
    }
}

/// The calls that replace or close a possibly stale project.
pub fn stale_project_calls(id: &str) -> String {
    format!(
        "Replace its list: libellus_plan replace={id} outline=\"- [ ] first task\\n- [ ] next\"; or close it: libellus_plan ops=[{{\"set\":{{\"id\":\"{id}\",\"status\":\"dropped\"}}}}]."
    )
}

#[derive(Default, Clone, Copy)]
pub struct Counts {
    pub todo: u64,
    pub doing: u64,
    pub blocked: u64,
    pub done: u64,
    pub dropped: u64,
}

impl Counts {
    pub fn add(&mut self, status: &str) {
        match status {
            "todo" => self.todo += 1,
            "doing" => self.doing += 1,
            "blocked" => self.blocked += 1,
            "done" => self.done += 1,
            _ => self.dropped += 1,
        }
    }

    pub fn total(&self) -> u64 {
        self.todo + self.doing + self.blocked + self.done + self.dropped
    }

    pub fn line(&self) -> String {
        format!(
            "{} todo, {} doing, {} blocked, {} done, {} dropped",
            self.todo, self.doing, self.blocked, self.done, self.dropped
        )
    }

    pub fn to_value(self) -> Value {
        Value::obj(vec![
            ("todo", Value::uint(self.todo)),
            ("doing", Value::uint(self.doing)),
            ("blocked", Value::uint(self.blocked)),
            ("done", Value::uint(self.done)),
            ("dropped", Value::uint(self.dropped)),
        ])
    }
}

/// `board/`, refused when it is a symlink. It may not exist yet.
pub fn board_dir(store: &Store) -> Result<PathBuf, String> {
    fsx::join_child(&store.dir, &["board"])
}

pub fn archive_dir(store: &Store) -> Result<PathBuf, String> {
    fsx::join_child(&board_dir(store)?, &["archive"])
}

pub fn task_path(dir: &Path, id: &str) -> Result<PathBuf, String> {
    Ok(fsx::join_id(dir, id, 1)?.with_extension("md"))
}

/// The live board. A missing board folder is an empty board. A damaged task
/// file is an error naming the file.
pub fn load(store: &Store) -> Result<Board, String> {
    let dir = board_dir(store)?;
    let (tasks, warnings) = read_folder(&dir, true)?;
    let mut b = Board::from_tasks(tasks)?;
    let mut all = warnings;
    all.append(&mut b.warnings);
    b.warnings = all;
    Ok(b)
}

/// Move `project` and every task under it from the live board into a new
/// folder under `archive/` (`<project>`, or `<project>-2` and so on when
/// that name is taken), and drop them from `board`. Returns the folder name.
/// Called under the board lock.
pub fn archive_project(store: &Store, board: &mut Board, project: &str) -> Result<String, String> {
    let dir = board_dir(store)?;
    let base = archive_dir(store)?;
    fsx::make_private_dir(&base)?;
    let mut n = 1;
    let (name, target) = loop {
        let name = if n == 1 {
            project.to_string()
        } else {
            format!("{project}-{n}")
        };
        let target = fsx::join_id(&base, &name, 1)?;
        if !fsx::path_exists_nofollow(&target) {
            break (name, target);
        }
        n += 1;
    };
    fsx::make_private_dir(&target)?;
    let mut subtree = vec![project.to_string()];
    subtree.extend(board.descendants(project));
    for id in &subtree {
        let from = task_path(&dir, id)?;
        let to = task_path(&target, id)?;
        fsx::rename(&from, &to)
            .map_err(|err| format!("cannot move {} to {}: {err}", from.display(), to.display()))?;
    }
    for id in &subtree {
        board.tasks.remove(id);
    }
    board.reindex();
    Ok(name)
}

/// Bring the archived project in folder `name` back onto the live board:
/// every task file moves back, the project's `archived` mark is cleared, and
/// a closed project is reopened as todo, so it is not archived again at the
/// next write. Refused, with nothing moved, when a task id is already on
/// the live board. Returns the project id and the ids moved. Called under
/// the board lock.
pub fn restore_project(
    store: &Store,
    name: &str,
    agent: &str,
    now: &str,
) -> Result<(String, Vec<String>), String> {
    let dir = board_dir(store)?;
    let base = archive_dir(store)?;
    if !valid_task_id(name) {
        return Err(format!(
            "restore \"{}\" is not an archive folder name",
            fsx::clip(name, 60)
        ));
    }
    let from_dir = fsx::join_id(&base, name, 1)?;
    let folders = || {
        load_archive(store)
            .map(|a| a.into_iter().map(|a| a.name).collect::<Vec<_>>().join(", "))
            .unwrap_or_default()
    };
    if !from_dir.is_dir() {
        let list = folders();
        return Err(format!(
            "no archived project \"{name}\". Archive folders: {}. List them with libellus_board include_archived.",
            if list.is_empty() { "none".to_string() } else { list }
        ));
    }
    let (tasks, _) = read_folder(&from_dir, false)?;
    let arch = Board::from_tasks(tasks)?;
    let live = load(store)?;
    let clash: Vec<&String> = arch
        .tasks
        .keys()
        .filter(|id| live.tasks.contains_key(*id))
        .collect();
    if let Some(id) = clash.first() {
        return Err(format!(
            "cannot restore \"{name}\": task \"{id}\" is already on the live board. Rename or drop the live one first."
        ));
    }
    let Some(root) = arch.roots().first().cloned() else {
        return Err(format!("archive folder \"{name}\" holds no tasks"));
    };
    fsx::make_private_dir(&dir)?;
    let mut moved = Vec::new();
    for id in arch.tasks.keys() {
        let from = task_path(&from_dir, id)?;
        let to = task_path(&dir, id)?;
        fsx::rename(&from, &to).map_err(|err| {
            format!(
                "restore stopped: cannot move {} to {}: {err}. Moved so far: {}. Run libellus check.",
                from.display(),
                to.display(),
                if moved.is_empty() { "none".to_string() } else { moved.join(", ") }
            )
        })?;
        moved.push(id.clone());
    }
    let _ = fs::remove_dir(&from_dir);
    // Refresh the project root and every open child so restoring a stale
    // project does not immediately re-stall its `doing` children on the next brief.
    for (id, orig) in &arch.tasks {
        let is_root = id == &root;
        if !is_root && !is_open(&orig.status) {
            continue;
        }
        let mut t = orig.clone();
        if is_root {
            t.archived = None;
            if !is_open(&t.status) {
                t.status = "todo".to_string();
                t.closed = None;
                t.closed_by = None;
            }
        }
        t.stalled = None;
        t.updated = now.to_string();
        t.updated_by = agent.to_string();
        let path = task_path(&dir, id)?;
        fsx::write_atomic(&path, t.render().as_bytes(), true)
            .map_err(|e| format!("restored \"{name}\" but could not update \"{id}\": {e}"))?;
    }
    moved.sort();
    Ok((root, moved))
}

/// One archived project: its folder name under `archive/` and its tasks.
pub struct Archived {
    pub name: String,
    pub board: Board,
}

/// Every archived project, oldest first by the project's `closed` time.
pub fn load_archive(store: &Store) -> Result<Vec<Archived>, String> {
    let dir = archive_dir(store)?;
    let rd = match fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", dir.display())),
    };
    let mut out = Vec::new();
    for e in rd {
        let e = e.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let ft = e
            .file_type()
            .map_err(|err| format!("cannot stat {}: {err}", e.path().display()))?;
        if ft.is_symlink() {
            return Err(format!(
                "{} is a symlink; refusing to follow it",
                e.path().display()
            ));
        }
        if !ft.is_dir() || !valid_task_id(&name) {
            return Err(format!(
                "unexpected entry {} in the board archive",
                e.path().display()
            ));
        }
        let (tasks, _) = read_folder(&e.path(), false)?;
        let board = Board::from_tasks(tasks)
            .map_err(|err| format!("archive {}: {err}", e.path().display()))?;
        out.push(Archived { name, board });
    }
    let closed = |a: &Archived| {
        a.board
            .roots()
            .first()
            .and_then(|r| a.board.get(r))
            .and_then(|t| t.closed.clone())
            .unwrap_or_default()
    };
    out.sort_by(|a, b| closed(a).cmp(&closed(b)).then_with(|| a.name.cmp(&b.name)));
    Ok(out)
}

/// Read every `<id>.md` in a board folder. `live` allows `seq` and
/// `archive/` beside the tasks.
fn read_folder(dir: &Path, live: bool) -> Result<(Vec<Task>, Vec<String>), String> {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), Vec::new())),
        Err(e) => return Err(format!("cannot read {}: {e}", dir.display())),
    };
    let mut files = Vec::new();
    let mut warnings = Vec::new();
    for e in rd {
        let e = e.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let path = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue; // locks and temp files
        }
        let ft = e
            .file_type()
            .map_err(|err| format!("cannot stat {}: {err}", path.display()))?;
        if ft.is_symlink() {
            return Err(format!(
                "{} is a symlink; refusing to follow it",
                path.display()
            ));
        }
        if live && ft.is_dir() && name == "archive" {
            continue;
        }
        if live && name == "seq" && !ft.is_dir() {
            continue;
        }
        if !ft.is_file() {
            if ft.is_dir() {
                return Err(format!(
                    "unexpected folder {} in the board folder",
                    path.display()
                ));
            }
            warnings.push(format!("skipped {}: not a regular file", path.display()));
            continue;
        }
        let Some(stem) = name.strip_suffix(".md") else {
            return Err(format!(
                "unexpected file {} in the board folder",
                path.display()
            ));
        };
        if !valid_task_id(stem) {
            warnings.push(format!(
                "skipped {}: \"{stem}\" is not a task id",
                path.display()
            ));
            continue;
        }
        files.push((stem.to_string(), path));
    }
    let read = |(id, path): &(String, PathBuf)| -> Result<Option<Task>, String> {
        match fsx::file_kind(path)? {
            fsx::FileKind::Missing => return Ok(None), // moved by a writer just now
            fsx::FileKind::Regular { len } if len > MAX_TASK_BYTES => {
                return Err(format!(
                    "task file {} is {len} bytes, over the {MAX_TASK_BYTES} byte cap",
                    path.display()
                ))
            }
            fsx::FileKind::Regular { .. } => {}
            _ => return Err(format!("{} is not a regular file", path.display())),
        }
        let text = match fs::read(path) {
            Ok(b) => String::from_utf8(b)
                .map_err(|_| format!("{} is not valid UTF-8", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        Task::parse(id, &text)
            .map(Some)
            .map_err(|e| format!("corrupt board task {id} ({}): {e}", path.display()))
    };
    let results: Vec<Result<Option<Task>, String>> = if files.len() < 128 {
        files.iter().map(read).collect()
    } else {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .clamp(2, 8);
        let chunk = files.len().div_ceil(workers).max(1);
        std::thread::scope(|scope| {
            let handles: Vec<_> = files
                .chunks(chunk)
                .map(|part| scope.spawn(move || part.iter().map(read).collect::<Vec<_>>()))
                .collect();
            handles
                .into_iter()
                .flat_map(|h| {
                    h.join().unwrap_or_else(|_| {
                        vec![Err("internal error: a board reader panicked".to_string())]
                    })
                })
                .collect()
        })
    };
    let mut tasks = Vec::with_capacity(files.len());
    for r in results {
        if let Some(t) = r? {
            tasks.push(t);
        }
    }
    Ok((tasks, warnings))
}

/// What `libellus_board` and the brief show of one task.
pub fn task_line(t: &Task, caller: &str) -> String {
    let mut line = format!("{} {}: {}", mark(&t.status), t.id, t.title);
    if t.owner != caller {
        line.push_str(&format!(" @{}", t.owner));
    }
    if let Some(w) = &t.waits_on {
        line.push_str(&format!(" (waits on {w})"));
    }
    if t.stalled.is_some() && t.status == "blocked" {
        line.push_str(" (stalled: no change for days; still doing? set status)");
    }
    if !t.edges.is_empty() {
        let formatted: Vec<String> = t.edges.iter().map(Edge::format).collect();
        line.push_str(&format!(" [{}]", formatted.join(", ")));
    }
    if let Some(o) = &t.outcome {
        line.push_str(&format!(" -> {o}"));
    }
    line
}

/// The board as checkbox markdown.
pub struct Filter<'a> {
    pub owner: Option<&'a str>,
    pub project: Option<&'a str>,
    pub open_only: bool,
}

/// The ids to show under `filter`: matching tasks plus their parents, so
/// every line keeps its place in the tree.
pub fn shown(b: &Board, f: &Filter) -> std::collections::HashSet<String> {
    let mut keep = std::collections::HashSet::new();
    for t in b.tasks.values() {
        if f.open_only && !is_open(&t.status) {
            continue;
        }
        if f.owner.is_some_and(|o| t.owner != o) {
            continue;
        }
        let path = b.path(&t.id);
        if f.project
            .is_some_and(|p| path.first().map(String::as_str) != Some(p))
        {
            continue;
        }
        keep.extend(path);
    }
    keep
}

pub fn render_tree(
    b: &Board,
    keep: Option<&std::collections::HashSet<String>>,
    caller: &str,
) -> String {
    let mut out = String::new();
    for (t, depth) in b.tree_order() {
        if keep.is_some_and(|k| !k.contains(&t.id)) {
            continue;
        }
        out.push_str(&"  ".repeat(depth - 1));
        out.push_str("- ");
        out.push_str(&task_line(t, caller));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, parent: &str, status: &str) -> Task {
        let closed = !is_open(status);
        Task {
            id: id.into(),
            title: format!("Title {id}"),
            status: status.into(),
            parent: parent.into(),
            owner: "main".into(),
            created: "2026-11-26T00:00:00Z".into(),
            updated: "2026-11-26T00:00:00Z".into(),
            updated_by: "main".into(),
            seq: 1,
            closed: closed.then(|| "2026-11-26T00:00:00Z".to_string()),
            closed_by: closed.then(|| "main".to_string()),
            outcome: None,
            waits_on: None,
            edges: Vec::new(),
            bad_edges: Vec::new(),
            raw_edges_line: None,
            evidence: vec!["adsertio:c-1".into()],
            stalled: None,
            archived: None,
            extra: Vec::new(),
        }
    }

    #[test]
    fn a_task_round_trips_and_parsing_is_strict() {
        let t = task("a", "", "todo");
        assert_eq!(Task::parse("a", &t.render()).unwrap(), t);
        let d = task("b", "a", "done");
        assert_eq!(Task::parse("b", &d.render()).unwrap(), d);
        let ok = t.render();
        assert!(Task::parse("a", &ok.replace("status: todo", "status: maybe")).is_err());
        // An unknown key from a newer writer is kept in place; a malformed
        // line or a repeated unknown key is still an error.
        let newer = ok.replace("owner: main", "owner: main\ncolour: red");
        let kept = Task::parse("a", &newer).unwrap();
        assert_eq!(kept.extra.len(), 1);
        assert_eq!(kept.render(), newer);
        assert!(Task::parse(
            "a",
            &ok.replace("owner: main", "owner: main\nColour Red: x")
        )
        .is_err());
        assert!(Task::parse("a", &ok.replace("owner: main", "owner: main\nno colon")).is_err());
        assert!(Task::parse(
            "a",
            &newer.replace("colour: red", "colour: red\ncolour: blue")
        )
        .is_err());
        assert!(Task::parse("a", &format!("{ok}body\n")).is_err());
        assert!(Task::parse("a", &ok.replace("parent:\n", "")).is_err());
        assert!(Task::parse("a", &ok.replace("parent:\n", "parent: a\n")).is_err());
        assert!(Task::parse("a", &ok.replace("status: todo", "status: done")).is_err());
        assert!(Task::parse("a", &ok.replace("owner: main", "owner: children")).is_err());
    }

    #[test]
    fn a_loop_is_damage() {
        let a = task("a", "b", "todo");
        let b = task("b", "a", "todo");
        assert!(Board::from_tasks(vec![a, b]).is_err());
        let orphan = task("c", "gone", "todo");
        let board = Board::from_tasks(vec![orphan]).unwrap();
        assert_eq!(board.roots(), &["c".to_string()]);
        assert_eq!(board.warnings.len(), 1);
    }
}
