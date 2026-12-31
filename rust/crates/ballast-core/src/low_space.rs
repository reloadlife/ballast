//! The alert for low free space. The app checks it too, and both share when
//! they last said so: one drop means one notification.

use serde::{Deserialize, Serialize};

use crate::preferences::Preferences;
use crate::reclaim::Reclaim;
use crate::status::Status;
use crate::sync::unix_now;
use crate::system::System;
use crate::{Error, Result, dates, format, notify, paths, status, storage};

/// The last notification; lowspace-notified.json.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notified {
    #[serde(with = "dates::since_2001")]
    pub date: i64,
    pub free: i64,
}

fn file() -> String {
    paths::join(paths::support_dir(), "lowspace-notified.json")
}

/// At most once a day, unless free space has since fallen another half
/// threshold below what was last said.
pub fn should_notify(free: i64, threshold: i64, last: Option<Notified>, now: i64) -> bool {
    // A date still to come is from a clock that was wrong.
    let last = last.filter(|last| last.date <= now);
    free < threshold && last.is_none_or(|last| now - last.date >= 86_400 || free <= last.free - threshold / 2)
}

/// Title and body.
pub fn message(free: i64, volume: &str, safe_to_clean: Option<Reclaim>) -> (&'static str, String) {
    let mut body = format!("Only {} left on {volume}.", format::bytes(free));
    match safe_to_clean {
        Some(safe) if safe.certain() > 0 => {
            body += &format!(" {} is safe to clean.", format::bytes(safe.certain()));
        }
        Some(safe) if safe.most() > 0 => body += &format!(" Up to {} is safe to clean.", format::bytes(safe.most())),
        _ => {}
    }
    ("Running out of space", body)
}

/// Reads free space, and nothing else, and says so when it's low. Returns
/// the free bytes when it did.
pub fn check(preferences: &Preferences) -> Result<Option<i64>> {
    let capacity = status::capacity().ok_or_else(|| Error::other("Couldn't read the disk's free space."))?;
    let saved = Status::load();
    // An hour rarely changes much, and the file isn't worth a write then.
    let moved = saved.as_ref().is_none_or(|s| (s.free_bytes - capacity.free).abs() >= 100_000_000);
    if moved {
        status::refresh_capacity()?;
    }
    let safe = saved.as_ref().and_then(Status::safe);
    let volume = match System::CURRENT {
        System::Linux => "this computer".into(),
        _ => crate::platform::volume_name(),
    };
    check_in(&file(), preferences, capacity.free, &volume, safe, notify::post)
}

fn check_in(
    path: &str,
    preferences: &Preferences,
    free: i64,
    volume: &str,
    safe: Option<Reclaim>,
    post: impl Fn(&str, &str) -> Result<()>,
) -> Result<Option<i64>> {
    let last = std::fs::read(paths::native(path)).ok().and_then(|b| serde_json::from_slice(&b).ok());
    if !preferences.low_space_alert || !should_notify(free, preferences.low_space_threshold(), last, unix_now()) {
        return Ok(None);
    }
    let (title, body) = message(free, volume, safe);
    // One that couldn't be shown doesn't count, or it would hush the next.
    post(title, &body)?;
    let notified = Notified { date: unix_now(), free };
    let text = serde_json::to_vec(&notified).map_err(|e| Error::other(e.to_string()))?;
    storage::write_atomic(path, &text)?;
    Ok(Some(free))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const GB: i64 = 1_000_000_000;
    const NOW: i64 = 1_790_000_000;

    #[test]
    fn once_a_day_unless_it_keeps_dropping() {
        let at = |hours: i64, free: i64| Some(Notified { date: NOW - hours * 3600, free: free * GB });
        for (free, last, expected) in [
            (25, None, false),
            (20, None, false),
            (12, None, true),
            (12, at(1, 12), false),
            (5, at(1, 14), false),
            (12, at(24, 12), true),
            (6, at(1, 15), false),
            (5, at(1, 15), true),
            (12, at(-1, 12), true),
        ] {
            assert_eq!(should_notify(free * GB, 20 * GB, last, NOW), expected, "{free} {last:?}");
        }
    }

    #[test]
    fn the_message_names_the_disk_and_what_can_go() {
        let text = |safe| message(12 * GB, "Macintosh HD", safe).1;
        let safe = |sure, most| Some(Reclaim::new(Some(sure), Some(most)));
        assert_eq!(text(safe(8 * GB, 9 * GB)), "Only 12 GB left on Macintosh HD. 8 GB is safe to clean.");
        assert_eq!(text(safe(0, 9 * GB)), "Only 12 GB left on Macintosh HD. Up to 9 GB is safe to clean.");
        assert_eq!((text(None), text(safe(0, 0))), (text(None), "Only 12 GB left on Macintosh HD.".into()));
    }

    #[test]
    fn a_notification_nobody_saw_is_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = paths::from_native(&dir.path().join("lowspace-notified.json")).unwrap();
        let preferences = Preferences::default();
        let shown = RefCell::new(0);
        let post = |_: &str, _: &str| {
            *shown.borrow_mut() += 1;
            Ok(())
        };
        let check = |p: &Preferences, free| check_in(&path, p, free * GB, "Disk", None, post).unwrap();
        assert!(check_in(&path, &preferences, GB, "Disk", None, |_, _| Err(Error::other("no"))).is_err());
        let off = Preferences { low_space_alert: false, ..Preferences::default() };
        assert_eq!((check(&off, 15), check(&preferences, 30)), (None, None));
        assert_eq!((check(&preferences, 15), check(&preferences, 14)), (Some(15 * GB), None));
        assert_eq!(check(&preferences, 5), Some(5 * GB));
        assert_eq!(*shown.borrow(), 2);
        // The app reads this file too.
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.starts_with(r#"{"date":"#) && saved.ends_with(r#","free":5000000000}"#), "{saved}");
    }
}
