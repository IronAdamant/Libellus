//! Where the private store lives: the nearest `.libellus/` walking up from the
//! working directory, or `$LIBELLUS_DIR`.
//!
//! ```text
//! .libellus/
//!   agents/<agent>/notes/<id>.md     one private note per file
//!   agents/<agent>/ledger.jsonl      append-only number ledger
//!   locks/<agent>.notes.lock         operating-system lock files, kept
//! ```

use crate::fsx;
use crate::json::Value;
use crate::root_ctx::{self, ResolvedRoot, RootOpts};
use std::fs;
use std::path::{Path, PathBuf};

/// What a lock guards. Each is one file under `.libellus/locks/`.
#[derive(Clone, Copy, Debug)]
pub enum Locked<'a> {
    /// Resolve and promote of this agent's notes.
    Notes(&'a str),
    /// This agent's ledger: spend, archive and the locked read.
    Ledger(&'a str),
    /// This agent's note counter.
    Seq(&'a str),
    /// Every board write, from the read to the last write.
    Board,
    /// The meter readings file.
    Readings,
    /// The opt-in ablation outcomes ledger.
    Outcomes,
    /// Durable Git-tracked docs promotions (`docs/decisions/`, `docs/invariants.md`).
    Docs,
}

/// How long a writer waits for a lock before it gives up.
pub const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

pub struct Store {
    /// The `.libellus` folder.
    pub dir: PathBuf,
    /// The folder that holds it; where AGENTS.md is looked for.
    pub project: PathBuf,
}

/// `$LIBELLUS_DIR` (or `$LIBELLUS_STORE`), when set to something non-blank.
fn env_dir() -> Option<PathBuf> {
    root_ctx::env_store_dir()
}

impl Store {
    /// The store, or an error that says there is none. Writers use
    /// `open_or_create`; readers use `find` and answer plainly when it is `None`.
    pub fn open() -> Result<Store, String> {
        Store::open_with(&RootOpts::default())
    }

    /// Opens the store for the given per-call `RootOpts`.
    pub fn open_with(opts: &RootOpts) -> Result<Store, String> {
        Store::find_with(opts)?.ok_or_else(|| {
            "no notes yet: there is no .libellus folder here or above. The first note, board item or spend creates it (or run `libellus init`)".to_string()
        })
    }

    /// The store for a write: found, or created where `libellus init` would
    /// create it. The flag is true when this call created it, so the reply
    /// can say so once.
    pub fn open_or_create() -> Result<(Store, bool), String> {
        Store::open_or_create_with(&RootOpts::default())
    }

    /// Opens or creates the store for the given per-call `RootOpts`.
    pub fn open_or_create_with(opts: &RootOpts) -> Result<(Store, bool), String> {
        match Store::find_with(opts)? {
            Some(store) => Ok((store, false)),
            None => Store::init_with(opts).map(|s| (s, true)),
        }
    }

    /// The store, or `None` when there is none yet. A damaged one is an error.
    pub fn find() -> Result<Option<Store>, String> {
        Store::find_with(&RootOpts::default())
    }

    /// Finds the store using per-call `RootOpts` (resolving nearest git root
    /// and refusing `$HOME` / filesystem roots unless `allow_home_root` is set).
    pub fn find_with(opts: &RootOpts) -> Result<Option<Store>, String> {
        match root_ctx::resolve(opts)? {
            ResolvedRoot::ExplicitStore(dir) => {
                if fs::symlink_metadata(&dir).is_err() {
                    return Ok(None);
                }
                Store::at_found(dir)
            }
            ResolvedRoot::Search {
                start,
                ceiling,
                allow_home_root,
                ..
            } => {
                let mut cur: &Path = &start;
                loop {
                    if root_ctx::stop_before_ancestor(cur, allow_home_root) {
                        break;
                    }
                    let cand = cur.join(".libellus");
                    if let Ok(m) = fs::symlink_metadata(&cand) {
                        if m.is_dir() {
                            return Store::at_found(cand);
                        }
                        // A symlink or file here is this folder's store gone wrong.
                        // Walking past it would write into a parent's store instead.
                        return Err(format!(
                            "{} is not a folder (a symlink or file); refusing to use it or a store above it",
                            cand.display()
                        ));
                    }
                    if ceiling
                        .as_deref()
                        .is_some_and(|c| root_ctx::same_dir(cur, c))
                    {
                        break;
                    }
                    match cur.parent() {
                        Some(p) => cur = p,
                        None => break,
                    }
                }
                Ok(None)
            }
        }
    }

    /// A folder that exists. One without an `agents` folder is a store that
    /// was never set up: `None`, and the first write completes it.
    fn at_found(dir: PathBuf) -> Result<Option<Store>, String> {
        if fs::symlink_metadata(dir.join("agents")).is_err() {
            return match fs::symlink_metadata(&dir) {
                Ok(m) if m.is_dir() => Ok(None),
                _ => Store::at(dir).map(Some),
            };
        }
        Store::at(dir).map(Some)
    }

    fn at(dir: PathBuf) -> Result<Store, String> {
        match fs::symlink_metadata(&dir) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => {
                return Err(format!(
                    "{} is not a folder (or is a symlink)",
                    dir.display()
                ))
            }
            Err(_) => {
                return Err(format!(
                    "{} does not exist. Run `libellus init`",
                    dir.display()
                ))
            }
        }
        match fs::symlink_metadata(dir.join("agents")) {
            Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {}
            _ => {
                return Err(format!(
                    "{} has no agents folder. Run `libellus init`",
                    dir.display()
                ))
            }
        }
        let project = dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        Ok(Store { dir, project })
    }

    /// Create `.libellus/` in the resolved project root. Safe to repeat.
    pub fn init() -> Result<Store, String> {
        Store::init_with(&RootOpts::default())
    }

    /// Create `.libellus/` using per-call `RootOpts`. Safe to repeat.
    pub fn init_with(opts: &RootOpts) -> Result<Store, String> {
        let dir = match root_ctx::resolve(opts)? {
            ResolvedRoot::ExplicitStore(dir) => dir,
            ResolvedRoot::Search { init_root, .. } => init_root.join(".libellus"),
        };
        fsx::make_private_dir(&dir.join("agents"))?;
        Store::at(dir)
    }

    pub fn agent_dir(&self, agent: &str) -> Result<PathBuf, String> {
        if !fsx::valid_slug(agent) {
            return Err(format!(
                "invalid agent \"{}\": use lowercase letters, digits and '-' (for example main or sub-2)",
                fsx::clip(agent, 40)
            ));
        }
        if fsx::reserved_name(agent) {
            return Err(format!(
                "invalid agent \"{agent}\": a device name on Windows (con, prn, aux, nul, com1-9, lpt1-9); pick another name"
            ));
        }
        fsx::join_id(&self.dir.join("agents"), agent, 1)
    }

    pub fn notes_dir(&self, agent: &str) -> Result<PathBuf, String> {
        fsx::join_child(&self.agent_dir(agent)?, &["notes"])
    }

    /// `agents/<agent>/archive`, refused when it is a symlink.
    pub fn archive_dir(&self, agent: &str) -> Result<PathBuf, String> {
        fsx::join_child(&self.agent_dir(agent)?, &["archive"])
    }

    /// Take the operating-system lock for `what`, waiting up to `LOCK_WAIT`.
    /// The kernel releases it when the holder exits or is killed, so there
    /// is no stale lock to clear. Lock files are created on first use and
    /// never deleted.
    pub fn lock(&self, what: Locked) -> Result<crate::oslock::FileLock, String> {
        let name = self.lock_file_name(what)?;
        // Refuse a symlinked locks folder before creating anything in it.
        let dir = fsx::join_child(&self.dir, &["locks"])?;
        fsx::make_private_dir(&dir)?;
        let path = fsx::join_child(&self.dir, &["locks", &name])?;
        crate::oslock::FileLock::acquire(&path, LOCK_WAIT, "libellus")
    }

    /// Take the lock for `what`, or return `Ok(None)` when the store or lock
    /// file is read-only (`PermissionDenied` / `ReadOnlyFilesystem`), enabling
    /// lockless read-only inspection in read-only sandboxes.
    pub fn lock_or_readonly(
        &self,
        what: Locked,
    ) -> Result<Option<crate::oslock::FileLock>, String> {
        let name = self.lock_file_name(what)?;
        let dir = fsx::join_child(&self.dir, &["locks"])?;
        if !fsx::path_exists_nofollow(&dir) {
            match fs::create_dir_all(&dir) {
                Ok(()) => fsx::make_private_dir(&dir)?,
                Err(e) if crate::oslock::is_readonly_error(&e) => return Ok(None),
                Err(e) => return Err(format!("cannot create {}: {e}", dir.display())),
            }
        }
        let path = fsx::join_child(&self.dir, &["locks", &name])?;
        crate::oslock::FileLock::acquire_or_readonly(&path, LOCK_WAIT, "libellus")
    }

    fn lock_file_name(&self, what: Locked) -> Result<String, String> {
        match what {
            Locked::Notes(agent) => self.lock_name(agent, "notes"),
            Locked::Ledger(agent) => self.lock_name(agent, "ledger"),
            Locked::Seq(agent) => self.lock_name(agent, "seq"),
            Locked::Board => Ok("board.lock".to_string()),
            Locked::Readings => Ok("readings.lock".to_string()),
            Locked::Outcomes => Ok("outcomes.lock".to_string()),
            Locked::Docs => Ok("docs.lock".to_string()),
        }
    }

    /// `.libellus/locks/`, where every lock file lives.
    pub fn locks_dir(&self) -> PathBuf {
        self.dir.join("locks")
    }

    fn lock_name(&self, agent: &str, what: &str) -> Result<String, String> {
        self.agent_dir(agent)?;
        Ok(format!("{agent}.{what}.lock"))
    }

    pub fn ledger_path(&self, agent: &str) -> Result<PathBuf, String> {
        Ok(self.agent_dir(agent)?.join("ledger.jsonl"))
    }

    /// Agent names that have a folder, sorted.
    pub fn agents(&self) -> Result<Vec<String>, String> {
        let base = self.dir.join("agents");
        let mut out = Vec::new();
        let rd = match fs::read_dir(&base) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(format!("cannot read {}: {e}", base.display())),
        };
        for e in rd {
            let e = e.map_err(|e| format!("cannot read {}: {e}", base.display()))?;
            let name = e.file_name();
            let Some(n) = name.to_str() else {
                continue;
            };
            let kind = e
                .file_type()
                .map_err(|err| format!("cannot stat {}: {err}", e.path().display()))?;
            if kind.is_symlink() {
                return Err(format!(
                    "{} is a symlink; refusing to follow it",
                    e.path().display()
                ));
            }
            if kind.is_dir() && fsx::valid_slug(n) {
                out.push(n.to_string());
            }
        }
        out.sort();
        Ok(out)
    }
}

/// Add `store_created` to a write's reply when this call created the store,
/// so the agent is told once and never has to set anything up.
pub fn say_created(
    reply: Result<Value, String>,
    store: &Store,
    created: bool,
) -> Result<Value, String> {
    let mut value = reply?;
    if created {
        if let Value::Object(pairs) = &mut value {
            pairs.push((
                "store_created".to_string(),
                Value::String(format!(
                    "{} did not exist; this write created it",
                    store.dir.display()
                )),
            ));
        }
    }
    Ok(value)
}

/// The folder whose AGENTS.md chooses the tool groups.
pub fn project_dir() -> Option<PathBuf> {
    project_dir_with(&RootOpts::default())
}

/// Resolves the project folder for `AGENTS.md` tool-group lookup under `opts`.
pub fn project_dir_with(opts: &RootOpts) -> Option<PathBuf> {
    if let Ok(store) = Store::open_with(opts) {
        return Some(store.project);
    }
    if opts.project_root.is_some() {
        return match root_ctx::resolve(opts).ok()? {
            ResolvedRoot::ExplicitStore(d) => d.parent().map(Path::to_path_buf),
            ResolvedRoot::Search { init_root, .. } => Some(init_root),
        };
    }
    if let Some(dir) = env_dir() {
        return dir.parent().map(Path::to_path_buf);
    }
    let ResolvedRoot::Search {
        start,
        ceiling,
        allow_home_root,
        ..
    } = root_ctx::resolve(opts).ok()?
    else {
        return None;
    };
    let mut cur: &Path = &start;
    loop {
        if root_ctx::stop_before_ancestor(cur, allow_home_root) {
            return None;
        }
        if fs::symlink_metadata(cur.join("AGENTS.md")).is_ok() {
            return Some(cur.to_path_buf());
        }
        if ceiling
            .as_deref()
            .is_some_and(|c| root_ctx::same_dir(cur, c))
        {
            return None;
        }
        cur = cur.parent()?;
    }
}
