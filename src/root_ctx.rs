//! Dynamic project-root resolution and `$HOME` / filesystem-root refusal.
//!
//! Wraps the verbatim embedded `crate::velum::root` module so every Libellus
//! CLI command and MCP tool obeys the same standalone root conventions:
//! - Optional per-call `project_root` (and `allow_home_root: bool`) overrides
//!   startup CWD and dynamically anchors to the nearest enclosing git root.
//! - `$HOME` (`USERPROFILE` / `HOME` / `C:\Users\*` / `/Users/*` / `/home/*` /
//!   `/root`) and filesystem roots (`/`, `C:\`, UNC roots) are hard-refused
//!   unless `allow_home_root: true` is explicitly supplied.
//! - Explicit `LIBELLUS_DIR` (or `LIBELLUS_STORE`) continues to work when no
//!   per-call `project_root` is passed, and non-git temp directories still work
//!   without ever walking upward into `$HOME` or a filesystem root.

use crate::velum::root::{self, RootError};
use std::fs;
use std::path::{Path, PathBuf};

/// Per-call root resolution options shared across CLI flags and MCP arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RootOpts {
    pub project_root: Option<String>,
    pub allow_home_root: bool,
}

/// Resolved search strategy for locating or creating a `.libellus` store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedRoot {
    /// Explicit store directory from `LIBELLUS_DIR` / `LIBELLUS_STORE`.
    ExplicitStore(PathBuf),
    /// Walk up from `start` until `ceiling` (inclusive, when inside a git repo)
    /// or before `$HOME` / filesystem root. New stores initialise at `init_root`.
    Search {
        start: PathBuf,
        ceiling: Option<PathBuf>,
        init_root: PathBuf,
        allow_home_root: bool,
    },
}

/// Reads `$LIBELLUS_DIR` (or `$LIBELLUS_STORE` as a fallback alias), treating
/// blank values as unset.
pub fn env_store_dir() -> Option<PathBuf> {
    for var in ["LIBELLUS_DIR", "LIBELLUS_STORE"] {
        if let Some(v) = std::env::var_os(var) {
            if !v.to_str().is_some_and(|s| s.trim().is_empty()) {
                return Some(PathBuf::from(v));
            }
        }
    }
    None
}

/// Resolves the store lookup target from per-call `RootOpts`, environment, or CWD.
pub fn resolve(opts: &RootOpts) -> Result<ResolvedRoot, String> {
    if let Some(raw) = opts.project_root.as_deref() {
        return resolve_explicit_root(raw, opts.allow_home_root);
    }
    if let Some(dir) = env_store_dir() {
        let clean = validate_explicit_store(&dir, opts.allow_home_root)?;
        return Ok(ResolvedRoot::ExplicitStore(clean));
    }
    let cwd =
        std::env::current_dir().map_err(|e| format!("cannot read the working folder: {e}"))?;
    resolve_start(&cwd, opts.allow_home_root)
}

/// Validate an explicit `LIBELLUS_DIR` / `LIBELLUS_STORE` path against `$HOME`,
/// filesystem roots, NUL bytes, and NTFS ADS (both the directory itself and,
/// when named `.libellus`, its parent directory).
fn validate_explicit_store(raw: &Path, allow_home_root: bool) -> Result<PathBuf, String> {
    let sanitized = root::validate_root_path(raw, allow_home_root).map_err(|e| e.to_string())?;
    let resolved = match fs::canonicalize(&sanitized) {
        Ok(c) => root::strip_verbatim_prefix(&c),
        Err(_) if sanitized.is_absolute() => sanitized.clone(),
        Err(_) => std::env::current_dir()
            .map(|cwd| root::strip_verbatim_prefix(&cwd.join(&sanitized)))
            .unwrap_or_else(|_| sanitized.clone()),
    };
    root::validate_root_path(&resolved, allow_home_root).map_err(|e| e.to_string())?;
    if resolved.file_name().and_then(|n| n.to_str()) == Some(".libellus") {
        if let Some(parent) = resolved.parent() {
            root::validate_root_path(parent, allow_home_root).map_err(|e| e.to_string())?;
        }
    }
    Ok(sanitized)
}

/// Resolves an explicit per-call `project_root` path.
///
/// Validates `$HOME`/filesystem-root refusal and NTFS ADS BEFORE touching disk
/// so synthetic POSIX/Windows home paths are always refused deterministically.
fn resolve_explicit_root(raw: &str, allow_home_root: bool) -> Result<ResolvedRoot, String> {
    let sanitized =
        root::validate_root_path(Path::new(raw), allow_home_root).map_err(|e| e.to_string())?;
    if fs::symlink_metadata(&sanitized).is_err() {
        return Err(format!(
            "project_root '{}' does not exist",
            sanitized.display()
        ));
    }
    resolve_start(&sanitized, allow_home_root)
}

/// Resolves a starting directory (from `project_root` or CWD) to a git root
/// when inside a git repository, or a validated non-git directory otherwise.
fn resolve_start(start: &Path, allow_home_root: bool) -> Result<ResolvedRoot, String> {
    let sanitized = root::validate_root_path(start, allow_home_root).map_err(|e| e.to_string())?;
    let canonical = match fs::canonicalize(&sanitized) {
        Ok(c) => root::strip_verbatim_prefix(&c),
        Err(_) => sanitized.clone(),
    };
    root::validate_root_path(&canonical, allow_home_root).map_err(|e| e.to_string())?;
    let walk_start = if canonical.is_file() {
        canonical.parent().unwrap_or(&canonical).to_path_buf()
    } else {
        canonical
    };

    match root::discover_git_root(&walk_start, allow_home_root) {
        Ok(git_root) => Ok(ResolvedRoot::Search {
            start: walk_start,
            ceiling: Some(git_root.clone()),
            init_root: git_root,
            allow_home_root,
        }),
        Err(RootError::NotGitRepo(_)) => Ok(ResolvedRoot::Search {
            start: walk_start.clone(),
            ceiling: None,
            init_root: walk_start,
            allow_home_root,
        }),
        Err(err) => Err(err.to_string()),
    }
}

/// Returns `true` when `dir` must not be walked into during upward store discovery.
pub fn stop_before_ancestor(dir: &Path, allow_home_root: bool) -> bool {
    !allow_home_root && (root::is_home_dir(dir) || root::is_filesystem_root(dir))
}

/// Compares two paths after stripping Windows verbatim prefixes and normalising
/// separators (case-insensitive on Windows).
pub fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let resolved = fs::canonicalize(p)
            .map(|c| root::strip_verbatim_prefix(&c))
            .unwrap_or_else(|_| p.to_path_buf());
        root::normalize_separators(&resolved)
            .trim_end_matches('/')
            .to_string()
    };
    let na = norm(a);
    let nb = norm(b);
    if cfg!(windows) {
        na.eq_ignore_ascii_case(&nb)
    } else {
        na == nb
    }
}

/// Parses optional `--project-root` / `--allow-home-root` flags for commands
/// (`init`, `check`) that otherwise accept no flags, preserving exit code 2
/// and the "takes no arguments" error wording for unexpected flags.
pub fn parse_root_only_flags(cmd: &str, argv: &[String]) -> Result<RootOpts, (i32, String)> {
    let mut opts = RootOpts::default();
    let mut seen_root = false;
    let mut seen_allow = false;
    let mut i = 0;
    while i < argv.len() {
        let tok = argv[i].as_str();
        if let Some(val) = tok
            .strip_prefix("--project-root=")
            .or_else(|| tok.strip_prefix("--project_root="))
        {
            if seen_root {
                return Err((2, "--project-root given twice".into()));
            }
            seen_root = true;
            opts.project_root = Some(val.to_string());
            i += 1;
        } else if tok == "--project-root" || tok == "--project_root" {
            if seen_root {
                return Err((2, "--project-root given twice".into()));
            }
            seen_root = true;
            let (val, step) = next_value(argv, i, tok)?;
            opts.project_root = Some(val);
            i += step;
        } else if let Some(val) = tok
            .strip_prefix("--allow-home-root=")
            .or_else(|| tok.strip_prefix("--allow_home_root="))
        {
            if seen_allow {
                return Err((2, "--allow-home-root given twice".into()));
            }
            seen_allow = true;
            opts.allow_home_root = parse_bool_flag(tok, val)?;
            i += 1;
        } else if tok == "--allow-home-root" || tok == "--allow_home_root" {
            if seen_allow {
                return Err((2, "--allow-home-root given twice".into()));
            }
            seen_allow = true;
            match argv.get(i + 1).map(String::as_str) {
                Some(v @ ("true" | "false")) => {
                    opts.allow_home_root = v == "true";
                    i += 2;
                }
                _ => {
                    opts.allow_home_root = true;
                    i += 1;
                }
            }
        } else {
            return Err((
                2,
                format!(
                    "{cmd} takes no arguments other than --project-root and --allow-home-root, got \"{}\"",
                    crate::fsx::clip(tok, 60)
                ),
            ));
        }
    }
    Ok(opts)
}

fn next_value(argv: &[String], i: usize, flag: &str) -> Result<(String, usize), (i32, String)> {
    match argv.get(i + 1).map(String::as_str) {
        Some("--") => {
            let v = argv
                .get(i + 2)
                .ok_or_else(|| (2, format!("{flag} needs a value after --")))?;
            Ok((v.clone(), 3))
        }
        Some(v) if !v.starts_with("--") => Ok((v.to_string(), 2)),
        _ => Err((2, format!("{flag} needs a value"))),
    }
}

fn parse_bool_flag(flag: &str, val: &str) -> Result<bool, (i32, String)> {
    match val {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err((2, format!("{flag} must be true or false, got \"{other}\""))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_home_and_filesystem_roots_without_override() {
        for bad in ["/", r"C:\", "/home/alice", "/Users/bob", r"C:\Users\miko5"] {
            let opts = RootOpts {
                project_root: Some(bad.into()),
                allow_home_root: false,
            };
            let err = resolve(&opts).unwrap_err();
            assert!(
                err.contains("refusing"),
                "expected refusal for {bad}, got: {err}"
            );
        }
    }

    #[test]
    fn discovers_git_root_from_nested_subdir_and_worktree_gitfile() {
        let base = std::env::temp_dir().join(format!("libellus-rootctx-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let repo = base.join("repo");
        let sub = repo.join("crates/app");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(&sub).unwrap();

        let resolved = resolve(&RootOpts {
            project_root: Some(sub.display().to_string()),
            allow_home_root: false,
        })
        .unwrap();
        match resolved {
            ResolvedRoot::Search {
                ceiling, init_root, ..
            } => {
                assert!(same_dir(&init_root, &repo));
                assert!(same_dir(ceiling.as_deref().unwrap(), &repo));
            }
            other => panic!("expected Search, got {other:?}"),
        }

        // Worktree `.git` file with `gitdir:` header.
        let wt = base.join("wt");
        let wt_sub = wt.join("src");
        fs::create_dir_all(&wt_sub).unwrap();
        fs::write(wt.join(".git"), "gitdir: ../repo/.git/worktrees/wt\n").unwrap();
        let resolved = resolve(&RootOpts {
            project_root: Some(wt_sub.display().to_string()),
            allow_home_root: false,
        })
        .unwrap();
        match resolved {
            ResolvedRoot::Search { init_root, .. } => assert!(same_dir(&init_root, &wt)),
            other => panic!("expected Search, got {other:?}"),
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn parse_root_only_flags_accepts_root_flags_and_rejects_bogus() {
        let ok = parse_root_only_flags(
            "init",
            &[
                "--project-root".into(),
                "/tmp/a".into(),
                "--allow-home-root".into(),
            ],
        )
        .unwrap();
        assert_eq!(ok.project_root.as_deref(), Some("/tmp/a"));
        assert!(ok.allow_home_root);

        let err = parse_root_only_flags("init", &["--bogus".into()]).unwrap_err();
        assert_eq!(err.0, 2);
        assert!(err.1.contains("takes no arguments"), "{}", err.1);
    }
}
