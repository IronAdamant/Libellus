//! Reading the board: `libellus_board`, and the brief's Board section.

use crate::board::{self, is_open, Board, Filter};
use crate::json::Value;
use crate::store::Store;
use crate::tool::Args;

/// Most bytes of tree text `libellus_board` returns.
const MAX_TEXT: usize = 16_384;

pub fn run(a: &Args) -> Result<Value, String> {
    let agent = a.str("agent").unwrap_or_default();
    board::check_agent(agent, "agent")?;
    let Some(store) = Store::find_with(&a.root_opts())? else {
        return Ok(Value::obj(vec![
            ("text", Value::String(format!("The board is empty. Plan with {} (an outline makes a whole tree in one call).\n", crate::tool::seen("libellus_plan")))),
            ("counts", board::Board::default().counts().to_value()),
            ("shown", Value::uint(0)),
        ]));
    };
    if let Some(o) = a.str("owner") {
        board::check_agent(o, "owner")?;
    }
    let live = board::load(&store)?;
    let filter = Filter {
        owner: a.str("owner"),
        project: a.str("project"),
        open_only: a.bool("open_only").unwrap_or(true),
    };
    if let Some(p) = filter.project {
        let archived_match = a.bool("include_archived").unwrap_or(false);
        if live.get(p).is_none_or(|t| !t.parent.is_empty()) && !archived_match {
            return Err(format!(
                "no open project \"{}\" on the board. Projects: {}. Pass include_archived to search the archive.",
                crate::fsx::clip(p, 60),
                live.roots().join(", ")
            ));
        }
    }
    let keep = board::shown(&live, &filter);
    let mut text = board::render_tree(&live, Some(&keep), agent);
    let mut archived_count = 0u64;
    if a.bool("include_archived").unwrap_or(false) {
        for arch in board::load_archive(&store)? {
            let root = arch.board.roots().first().cloned().unwrap_or_default();
            if filter.project.is_some_and(|p| p != root && p != arch.name) {
                continue;
            }
            let keep = board::shown(
                &arch.board,
                &Filter {
                    owner: filter.owner,
                    project: None,
                    open_only: false,
                },
            );
            if keep.is_empty() {
                continue;
            }
            archived_count += 1;
            text.push_str(&format!("archived {}:\n", arch.name));
            text.push_str(&board::render_tree(&arch.board, Some(&keep), agent));
        }
    }
    let compact = a.compact_opts();
    let mut truncated = false;
    let text_cap = if compact.verbose {
        MAX_TEXT
    } else {
        compact
            .max_bytes
            .unwrap_or(crate::compact_out::BOARD_MAX_BYTES)
            .saturating_sub(256)
            .max(128)
    };
    if text.len() > text_cap {
        if compact.verbose {
            let mut end = MAX_TEXT;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            let cut = text[..end].rfind('\n').map(|i| i + 1).unwrap_or(end);
            text.truncate(cut);
            text.push_str("Cut at 16 KiB. Narrow with project or owner.\n");
        } else {
            text = crate::compact_out::shape_text(&text, compact, text_cap).text;
        }
        truncated = true;
    }
    if text.is_empty() {
        text = if live.tasks.is_empty() {
            "The board is empty. Plan with libellus_plan (an outline makes a whole tree in one call).\n".to_string()
        } else {
            "No task matches.\n".to_string()
        };
    }
    let settings = crate::age::Settings::from_env();
    let now = crate::fsx::now_secs();
    let stale: Vec<board::Project> = live
        .projects()
        .into_iter()
        .filter(|p| keep.contains(&p.task.id) && p.stale(now, settings.project_days))
        .collect();
    if let Some(first) = stale.first() {
        let names: Vec<String> = stale
            .iter()
            .map(|p| format!("{} ({})", p.task.id, crate::age::of(p.changed, now)))
            .collect();
        text.push_str(&format!(
            "Possibly stale, no change for {}d or more: {}. {}\n",
            settings.project_days,
            names.join(", "),
            board::stale_project_calls(&first.task.id)
        ));
    }
    let mut pairs = vec![
        ("text", Value::String(crate::tool::localize(&text))),
        ("counts", live.counts().to_value()),
        ("shown", Value::uint(keep.len() as u64)),
    ];
    if !stale.is_empty() {
        pairs.push((
            "stale_projects",
            Value::Array(stale.iter().map(|p| Value::str(&p.task.id)).collect()),
        ));
    }
    if archived_count > 0 {
        pairs.push(("archived_shown", Value::uint(archived_count)));
    }
    if truncated {
        pairs.push(("truncated", Value::Bool(true)));
    }
    if !live.warnings.is_empty() {
        pairs.push((
            "warnings",
            Value::Array(live.warnings.iter().map(Value::str).collect()),
        ));
    }
    Ok(crate::compact_out::shape_value(
        Value::obj(pairs),
        compact,
        crate::compact_out::BOARD_MAX_BYTES,
    ))
}

/// The brief's view of the board for one agent.
pub struct Section {
    pub text: String,
    pub value: Value,
    pub open_mine: usize,
    pub truncated: bool,
}

/// Open tasks owned by `agent` that have no open children, doing first, then
/// blocked, then todo, each with its path from the project and the age of
/// its last change, capped at `max`. A `doing` task unchanged for
/// `doing_days` or more is marked stale. Then each project with its age; a
/// project with no change for `project_days` is possibly stale: its tasks
/// are not listed as work, and the line gives the calls to replace or close
/// it. One counts line for the whole board follows.
pub fn section(
    live: &Board,
    archived: usize,
    agent: &str,
    max: usize,
    now: i64,
    days: crate::age::Settings,
) -> Section {
    let doing_days = days.doing_days;
    let projects = live.projects();
    let stale_projects: Vec<&str> = projects
        .iter()
        .filter(|p| p.stale(now, days.project_days))
        .map(|p| p.task.id.as_str())
        .collect();
    let in_stale = |t: &board::Task| stale_projects.contains(&live.project_of(&t.id).as_str());
    let stale = |t: &board::Task| {
        t.status == "doing"
            && crate::age::secs_since(&t.updated, now)
                .is_some_and(|s| s >= doing_days as i64 * crate::age::DAY)
    };
    let when = |t: &board::Task| {
        let age = crate::age::of(&t.updated, now);
        if stale(t) {
            format!(" ({age}, stale: still doing?)")
        } else if t.status == "blocked" && t.stalled.is_some() {
            format!(" ({age}, stalled: still doing?)")
        } else {
            format!(" ({age})")
        }
    };
    let rank = |s: &str| match s {
        "doing" => 0,
        "blocked" => 1,
        _ => 2,
    };
    let mut mine: Vec<(usize, usize, &board::Task)> = live
        .tree_order()
        .into_iter()
        .enumerate()
        .filter(|(_, (t, _))| t.owner == agent && is_open(&t.status) && !in_stale(t))
        // A parent with open children closes by itself; its children are the
        // work, and each line's path names the parents.
        .filter(|(_, (t, _))| {
            !live
                .children(&t.id)
                .iter()
                .any(|c| live.get(c).is_some_and(|c| is_open(&c.status)))
        })
        .map(|(i, (t, _))| (rank(&t.status), i, t))
        .collect();
    mine.sort_by_key(|(r, i, _)| (*r, *i));
    let total = mine.len();
    let mut text = String::from("## Board\n");
    let mut rows = Vec::new();
    for (_, _, t) in mine.iter().take(max) {
        let path = live.path(&t.id).join(" > ");
        let waits = t
            .waits_on
            .as_ref()
            .map(|w| format!(" (waits on {w})"))
            .unwrap_or_default();
        let edges_str = if t.edges.is_empty() {
            String::new()
        } else {
            let list: Vec<String> = t.edges.iter().map(board::Edge::format).collect();
            format!(" [{}]", list.join(", "))
        };
        text.push_str(&format!(
            "- {} {}: {}{waits}{edges_str}{}\n",
            board::mark(&t.status),
            path,
            t.title,
            when(t)
        ));
        let mut row = vec![
            ("id", Value::str(&t.id)),
            ("title", Value::str(&t.title)),
            ("status", Value::str(&t.status)),
            ("path", Value::String(path)),
            ("updated", Value::str(&t.updated)),
        ];
        if !t.edges.is_empty() {
            row.push((
                "edges",
                Value::Array(t.edges.iter().map(|e| Value::String(e.format())).collect()),
            ));
        }
        if stale(t) {
            row.push(("stale", Value::Bool(true)));
        }
        if t.status == "blocked" && t.stalled.is_some() {
            row.push(("stalled", Value::Bool(true)));
        }
        rows.push(Value::obj(row));
    }
    let stale_mine = mine.iter().filter(|(_, _, t)| stale(t)).count();
    if total == 0 {
        if live.tasks.is_empty() {
            text.push_str("- none. Plan shared work with libellus_plan.\n");
        } else {
            text.push_str(&format!("- none open for {agent}. See libellus_board.\n"));
        }
    } else if total > max {
        text.push_str(&format!(
            "Showing {} of your {total} open tasks. The rest are in libellus_board.\n",
            max.min(total)
        ));
    }
    if stale_mine > 0 {
        let tasks = if stale_mine == 1 { "task" } else { "tasks" };
        text.push_str(&format!(
            "Stale: {stale_mine} doing {tasks} unchanged for {doing_days}d or more: still doing? Close each or set its status with libellus_plan.{}\n",
            if days.stall_days > 0 {
                format!(" At {}d with no change it moves to blocked, stalled.", days.stall_days)
            } else {
                String::new()
            }
        ));
    }
    let mut ordered: Vec<&board::Project> = projects.iter().collect();
    ordered.sort_by_key(|p| !p.stale(now, days.project_days));
    let mut project_rows = Vec::new();
    for p in ordered.iter().take(max) {
        let stale = p.stale(now, days.project_days);
        let mark = if stale {
            format!(
                ", possibly stale: no change for {}d or more, not shown as work",
                days.project_days
            )
        } else {
            String::new()
        };
        text.push_str(&format!(
            "- project {}: {}, {} open ({}{mark})\n",
            p.task.id,
            p.task.title,
            p.open,
            crate::age::of(p.changed, now)
        ));
        let mut row = vec![
            ("id", Value::str(&p.task.id)),
            ("title", Value::str(&p.task.title)),
            ("open", Value::uint(p.open as u64)),
            ("changed", Value::str(p.changed)),
        ];
        if stale {
            row.push(("stale", Value::Bool(true)));
        }
        project_rows.push(Value::obj(row));
    }
    if projects.len() > max {
        text.push_str(&format!(
            "Showing {max} of {} projects. The rest are in libellus_board.\n",
            projects.len()
        ));
    }
    if let Some(first) = stale_projects.first() {
        text.push_str(&format!(
            "A possibly stale project may mirror an order that changed. {}\n",
            board::stale_project_calls(first)
        ));
    }
    let c = live.counts();
    text.push_str(&format!(
        "- board: {}, {} archived projects\n",
        c.line(),
        archived
    ));
    // The lead's view: what is blocked, whoever owns it, and on what.
    let blocked: Vec<&board::Task> = live
        .tree_order()
        .into_iter()
        .map(|(t, _)| t)
        .filter(|t| t.status == "blocked" && t.owner != agent && !in_stale(t))
        .filter(|t| {
            !live
                .children(&t.id)
                .iter()
                .any(|c| live.get(c).is_some_and(|c| is_open(&c.status)))
        })
        .collect();
    let mut blocked_rows = Vec::new();
    for t in blocked.iter().take(max) {
        let waits = match (t.waits_on.as_deref(), t.stalled.is_some()) {
            (Some(w), _) => w,
            (None, true) => "nothing said; stalled: no change for days, still doing?",
            (None, false) => "not said",
        };
        text.push_str(&format!(
            "- blocked {} @{}: {} (waits on {waits}) ({})\n",
            t.id,
            t.owner,
            t.title,
            crate::age::of(&t.updated, now)
        ));
        blocked_rows.push(Value::obj(vec![
            ("id", Value::str(&t.id)),
            ("owner", Value::str(&t.owner)),
            ("title", Value::str(&t.title)),
            (
                "waits_on",
                t.waits_on.as_deref().map_or(Value::Null, Value::str),
            ),
        ]));
    }
    if blocked.len() > max {
        text.push_str(&format!(
            "Showing {max} of {} blocked tasks owned by others.\n",
            blocked.len()
        ));
    }
    let value = Value::obj(vec![
        ("tasks", Value::Array(rows)),
        ("open_mine", Value::uint(total as u64)),
        ("stale_mine", Value::uint(stale_mine as u64)),
        ("blocked_others", Value::Array(blocked_rows)),
        ("projects", Value::Array(project_rows)),
        ("counts", c.to_value()),
        ("archived_projects", Value::uint(archived as u64)),
    ]);
    Section {
        text,
        value,
        open_mine: total,
        truncated: total > max,
    }
}

/// How many archived projects there are, without parsing them.
pub fn archived_count(store: &Store) -> usize {
    board::archive_dir(store)
        .ok()
        .and_then(|d| std::fs::read_dir(d).ok())
        .map(|rd| {
            rd.flatten()
                .filter(|e| {
                    e.file_type().is_ok_and(|t| t.is_dir())
                        && !e.file_name().to_string_lossy().starts_with('.')
                })
                .count()
        })
        .unwrap_or(0)
}
