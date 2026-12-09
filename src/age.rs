//! How old a line is, and the brief's age settings.
//!
//! Every line of the brief ends in its age, such as `(5d)`: notes by their
//! `created` time, board tasks by their `updated` time (the last change).

use crate::fsx;

/// Seconds in a day.
pub const DAY: i64 = 86_400;
/// Setting: a state note older than this many days is left out of the brief.
pub const DEFAULT_STATE_DAYS: u64 = 7;
/// Setting: a `doing` task unchanged for this many days is marked stale.
pub const DEFAULT_DOING_DAYS: u64 = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub state_days: u64,
    pub doing_days: u64,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            state_days: DEFAULT_STATE_DAYS,
            doing_days: DEFAULT_DOING_DAYS,
        }
    }
}

impl Settings {
    /// `LIBELLUS_STATE_DAYS` and `LIBELLUS_DOING_DAYS` (whole days, above
    /// 0), else the defaults.
    pub fn from_env() -> Settings {
        let num = |var: &str, default: u64| {
            std::env::var(var)
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|n| *n > 0)
                .unwrap_or(default)
                .min(36_500)
        };
        Settings {
            state_days: num("LIBELLUS_STATE_DAYS", DEFAULT_STATE_DAYS),
            doing_days: num("LIBELLUS_DOING_DAYS", DEFAULT_DOING_DAYS),
        }
    }
}

/// Seconds from `ts` to `now`; 0 for a time ahead of the clock, `None` for
/// a value that is not a time.
pub fn secs_since(ts: &str, now: i64) -> Option<i64> {
    fsx::epoch_of(ts).map(|t| (now - t).max(0))
}

/// `45m`, `5h` or `3d`: whole minutes under an hour, hours under a day.
pub fn short(secs: i64) -> String {
    if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < DAY {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / DAY)
    }
}

/// The age of `ts` as `5d`, or `?` for a value that is not a time.
pub fn of(ts: &str, now: i64) -> String {
    secs_since(ts, now).map_or_else(|| "?".to_string(), short)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_are_short() {
        let now = fsx::epoch_of("2026-12-09T12:00:00Z").unwrap();
        assert_eq!(of("2026-12-09T11:15:00Z", now), "45m");
        assert_eq!(of("2026-12-09T06:59:00Z", now), "5h");
        assert_eq!(of("2026-12-04T12:00:00Z", now), "5d");
        assert_eq!(of("2026-12-10T12:00:00Z", now), "0m");
        assert_eq!(of("yesterday", now), "?");
    }
}
