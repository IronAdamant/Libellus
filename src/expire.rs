//! Expiry: what nobody touched for a while closes by itself, is announced
//! once, and is never deleted.
//!
//! - An open question nobody answered or kept for `LIBELLUS_EXPIRE_DAYS`
//!   (default 7) is resolved with the outcome "Expired, unanswered" and an
//!   `expired` time. `libellus_resolve keep` reopens it.
//! - A `doing` task with no open children and no change for
//!   `LIBELLUS_STALL_DAYS` (default 7) moves to `blocked` with a `stalled`
//!   time. Any status set on it clears the mark.
//! - An open project with no change anywhere in it for
//!   `LIBELLUS_ARCHIVE_DAYS` (default 7) moves to `board/archive/` with an
//!   `archived` time on the project. `libellus_plan restore` brings it back.
//!
//! 0 turns each off. The brief runs the sweep, so the brief that closes
//! something is the one that announces it; a later brief finds nothing new.
//! An old store gets the same treatment at its first brief, in one batch.
//! Questions are the brief's agent's own; the board is shared, so the
//! board sweep is announced in the brief of whichever agent runs it first.
//! A store that cannot be written (a read-only sandbox) is not swept: the
//! brief says why and shows what it would have closed as before.

use crate::age::{self, Settings};
use crate::board::{self, is_open};
use crate::fsx;
use crate::note::{self, Note};
use crate::store::{Locked, Store};

/// What one sweep closed.
#[derive(Default)]
pub struct Swept {
    /// Question ids expired now, oldest first.
    pub questions: Vec<String>,
    /// (task id, title, owner, last change) moved to blocked, stalled.
    pub stalled: Vec<(String, String, String, String)>,
    /// (project id, archive folder, title, last change) archived.
    pub archived: Vec<(String, String, String, String)>,
    /// Why some of it could not be written.
    pub errors: Vec<String>,
}

impl Swept {
    pub fn is_empty(&self) -> bool {
        self.questions.is_empty() && self.stalled.is_empty() && self.archived.is_empty()
    }
}

/// The outcome line an expired question gets.
pub fn outcome(id: &str, days: u64) -> String {
    format!(
        "Expired, unanswered: not answered or kept for {days}d. Reopen: libellus_resolve keep=[\"{id}\"]"
    )
}

/// True for an open question not asked or kept for `days`.
pub fn question_due(n: &Note, now: i64, days: u64) -> bool {
    n.kind == "question" && n.status == "open" && age::past(n.asked(), now, days)
}

/// Expire `agent`'s open questions not asked or kept for
/// `settings.expire_days`. `notes` is the agent's list as loaded; each
/// expired note is replaced in it by what was written, so the caller shows
/// the store as it now is. Each note is read again under the lock first, so
/// a question kept or answered a moment ago is left alone.
pub fn questions(
    store: &Store,
    agent: &str,
    notes: &mut [Note],
    settings: Settings,
    now: i64,
    swept: &mut Swept,
) {
    let days = settings.expire_days;
    let due: Vec<usize> = (0..notes.len())
        .filter(|&i| question_due(&notes[i], now, days))
        .collect();
    if due.is_empty() {
        return;
    }
    let lock = match store.lock(Locked::Notes(agent)) {
        Ok(l) => l,
        Err(e) => {
            swept.errors.push(format!(
                "{} questions are due to expire but were not closed: {e}",
                due.len()
            ));
            return;
        }
    };
    let stamp = fsx::now_iso();
    for i in due {
        let id = notes[i].id.clone();
        let result = (|| -> Result<Option<Note>, String> {
            let path = note::note_path(store, agent, &id)?;
            let mut n = note::load_one(store, agent, &id)?;
            if !question_due(&n, now, days) {
                return Ok(None);
            }
            n.status = "resolved".to_string();
            n.expired = Some(stamp.clone());
            n.body = note::append_outcome(&n.body, &outcome(&id, days));
            let text = n.seal();
            fsx::write_atomic(&path, text.as_bytes(), true)?;
            Ok(Some(n))
        })();
        match result {
            Ok(Some(n)) => {
                notes[i] = n;
                swept.questions.push(id);
            }
            Ok(None) => {}
            Err(e) => {
                swept
                    .errors
                    .push(format!("question \"{id}\" not expired: {e}"));
                break;
            }
        }
    }
    drop(lock);
}

/// The project ids due to be archived and the task ids due to stall.
fn board_due(live: &board::Board, settings: Settings, now: i64) -> (Vec<String>, Vec<String>) {
    let projects: Vec<String> = live
        .projects()
        .into_iter()
        .filter(|p| is_open(&p.task.status) && age::past(p.changed, now, settings.archive_days))
        .map(|p| p.task.id.clone())
        .collect();
    let mut tasks: Vec<String> = live
        .tasks
        .values()
        .filter(|t| t.status == "doing" && age::past(&t.updated, now, settings.stall_days))
        .filter(|t| {
            !live
                .children(&t.id)
                .iter()
                .any(|c| live.get(c).is_some_and(|c| is_open(&c.status)))
        })
        .filter(|t| !projects.contains(&live.project_of(&t.id)))
        .map(|t| t.id.clone())
        .collect();
    tasks.sort_by_key(|id| live.get(id).map(|t| t.seq).unwrap_or(0));
    (projects, tasks)
}

/// Archive open projects with no change for `archive_days` and move
/// `doing` tasks with no change for `stall_days` to blocked, stalled. Reads
/// first without the lock and takes it only when something is due.
pub fn board(store: &Store, settings: Settings, now: i64, swept: &mut Swept) {
    if settings.archive_days == 0 && settings.stall_days == 0 {
        return;
    }
    let Ok(dir) = board::board_dir(store) else {
        return;
    };
    if !dir.is_dir() {
        return;
    }
    let Ok(first) = board::load(store) else {
        return; // the brief reports a board that cannot be read
    };
    let (p, t) = board_due(&first, settings, now);
    if p.is_empty() && t.is_empty() {
        return;
    }
    let lock = match store.lock(Locked::Board) {
        Ok(l) => l,
        Err(e) => {
            swept.errors.push(format!(
                "{} projects and {} tasks are due to expire but were not changed: {e}",
                p.len(),
                t.len()
            ));
            return;
        }
    };
    let result = (|| -> Result<(), String> {
        let mut live = board::load(store)?;
        let (projects, tasks) = board_due(&live, settings, now);
        let stamp = fsx::now_iso();
        for id in &projects {
            let Some(mut root) = live.get(id).cloned() else {
                continue;
            };
            let changed = live
                .projects()
                .into_iter()
                .find(|p| p.task.id == *id)
                .map(|p| p.changed.to_string())
                .unwrap_or_default();
            root.archived = Some(stamp.clone());
            let path = board::task_path(&dir, id)?;
            fsx::write_atomic(&path, root.render().as_bytes(), true)?;
            let title = root.title.clone();
            live.tasks.insert(id.clone(), root);
            let folder = board::archive_project(store, &mut live, id)?;
            swept.archived.push((id.clone(), folder, title, changed));
        }
        for id in &tasks {
            let Some(mut t) = live.get(id).cloned() else {
                continue;
            };
            let before = t.updated.clone();
            t.status = "blocked".to_string();
            t.stalled = Some(stamp.clone());
            let path = board::task_path(&dir, id)?;
            fsx::write_atomic(&path, t.render().as_bytes(), true)?;
            swept
                .stalled
                .push((id.clone(), t.title.clone(), t.owner.clone(), before));
            live.tasks.insert(id.clone(), t);
        }
        if !swept.archived.is_empty() || !swept.stalled.is_empty() {
            if let Err(e) = crate::html::write_page(store, &live) {
                swept.errors.push(format!("board.html not rewritten: {e}"));
            }
        }
        Ok(())
    })();
    drop(lock);
    if let Err(e) = result {
        swept.errors.push(format!("board expiry stopped: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outcome_names_the_call_that_reopens() {
        let o = outcome("q-1", 7);
        assert!(o.contains("libellus_resolve keep=[\"q-1\"]"), "{o}");
        assert!(note::validate_outcome(&o).is_ok(), "{o}");
    }
}
