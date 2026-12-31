//! The Swift app's `GrowthTests`, against the same expectations.

use super::*;

const MB: i64 = 1 << 20;
const GB: i64 = 1 << 30;
const FLOOR: i64 = 20 * MB;
const CACHE: &str = "/Users/me/Library/Caches/com.app";

fn sizes(rows: &[(&str, i64)]) -> Sizes {
    rows.iter().map(|(path, bytes)| ((*path).to_owned(), *bytes)).collect()
}

/// Every folder's size includes its subfolders'.
fn before() -> Sizes {
    sizes(&[
        ("/", 100 * GB),
        ("/Users", 60 * GB),
        ("/Users/me", 60 * GB),
        ("/Users/me/Library", 30 * GB),
        ("/Users/me/Library/Caches", 10 * GB),
        (CACHE, 8 * GB),
        ("/Users/me/projects", 20 * GB),
        ("/Users/me/projects/web", 5 * GB),
        ("/Users/me/projects/web/node_modules", 2 * GB),
        ("/Users/me/Movies", 10 * GB),
    ])
}

fn add(sizes: &mut Sizes, paths: &[&str], bytes: i64) {
    for path in paths {
        *sizes.get_mut(*path).unwrap() += bytes;
    }
}

fn grew(after: &Sizes) -> Vec<Row> {
    rank(&changes(&before(), FLOOR, after, FLOOR), after, MINIMUM)
}

fn paths_of(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r.path.as_str()).collect()
}

#[test]
fn the_deepest_folder_that_explains_it_is_listed() {
    let mut after = before();
    add(&mut after, &["/", "/Users", "/Users/me", "/Users/me/Library", "/Users/me/Library/Caches", CACHE], 3 * GB);
    let rows = grew(&after);
    assert_eq!(paths_of(&rows), [CACHE]);
    assert_eq!((rows[0].bytes, rows[0].size), (3 * GB, Some(11 * GB)));
}

#[test]
fn a_parent_gives_way_when_one_child_explains_most() {
    let mut after = before();
    // 850 MB in com.app, 150 MB loose beside it: under a fifth.
    add(&mut after, &["/", "/Users", "/Users/me", "/Users/me/Library", "/Users/me/Library/Caches"], GB);
    add(&mut after, &[CACHE], 850 * MB);
    assert_eq!(paths_of(&grew(&after)), [CACHE]);
}

#[test]
fn spread_growth_lists_the_parent_for_the_rest() {
    let mut after = before();
    add(&mut after, &["/", "/Users", "/Users/me", "/Users/me/Library"], 4 * GB);
    add(&mut after, &["/Users/me/Library/Caches", CACHE], GB);
    let rows = grew(&after);
    assert_eq!(paths_of(&rows), ["/Users/me/Library", CACHE]);
    assert_eq!((rows[0].bytes, rows[0].change, rows[0].inside_count), (3 * GB, 4 * GB, 1));
    assert_eq!(rows[0].inside, [CACHE]);
    assert_eq!(rows.iter().map(|r| r.bytes).sum::<i64>(), 4 * GB, "no byte is listed twice");
}

#[test]
fn a_new_folder_counts_from_the_floor() {
    let mut after = before();
    after.insert("/Users/me/projects/api".into(), 500 * MB);
    add(&mut after, &["/", "/Users", "/Users/me", "/Users/me/projects"], 500 * MB);
    let rows = grew(&after);
    assert_eq!((paths_of(&rows), rows[0].bytes), (vec!["/Users/me/projects/api"], 480 * MB));
}

#[test]
fn shrinking_is_freed_space() {
    let mut after = before();
    after.remove("/Users/me/projects/web/node_modules");
    add(&mut after, &["/Users/me/projects/web", "/Users/me/projects"], -2 * GB);
    add(&mut after, &["/Users/me/Movies"], 2 * GB);
    let report = report(&before(), FLOOR, &after, FLOOR, 0.0, 8);
    assert_eq!(paths_of(&report.grew), ["/Users/me/Movies"]);
    // Missing afterwards means under the floor.
    assert_eq!(report.freed, 2 * GB - 20 * MB);
}

#[test]
fn small_changes_are_left_out_and_the_list_is_limited() {
    let mut after = before();
    add(&mut after, &["/", "/Users", "/Users/me", "/Users/me/Movies"], 60 * MB);
    let quiet = report(&before(), FLOOR, &after, FLOOR, 0.0, 8);
    assert_eq!((quiet.grew.len(), quiet.freed), (0, 0));

    let (mut old, mut new) = (sizes(&[("/", 0)]), sizes(&[("/", 0)]));
    for i in 1..=12 {
        old.insert(format!("/f{i}"), GB);
        new.insert(format!("/f{i}"), GB + i * 200 * MB);
        add(&mut old, &["/"], GB);
        add(&mut new, &["/"], GB + i * 200 * MB);
    }
    let report = report(&old, FLOOR, &new, FLOOR, 0.0, 8);
    assert_eq!((report.grew.len(), report.grew[0].path.as_str()), (8, "/f12"));
    assert!(!paths_of(&report.grew).contains(&"/"));
}

// MARK: Periods

const NOW: f64 = 2_000_000_000.0;

fn snapshot(key: i64, hours_ago: f64) -> Snapshot {
    Snapshot { key, taken: NOW - hours_ago * 3600.0, floor: FLOOR }
}

#[test]
fn only_periods_with_history_are_offered() {
    let today = day_key(NOW);
    let current = snapshot(today, 0.0);
    let offered = |others: &[Snapshot]| periods(&[others, &[current]].concat(), &current, NOW);
    assert!(offered(&[]).is_empty());
    let (session, yesterday) = (snapshot(SESSION_KEY, 5.0), snapshot(today - 1, 20.0));
    assert_eq!(offered(&[session, yesterday]), [Period::LastOpen, Period::Day]);
    // 60 days old doesn't stand in for "7 days" or "30 days".
    assert!(offered(&[snapshot(today - 60, 24.0 * 60.0)]).is_empty());
    let (week, month) = (snapshot(today - 8, 24.0 * 8.0), snapshot(today - 29, 24.0 * 29.0));
    assert_eq!(offered(&[month, week]), [Period::Week, Period::Month]);
    assert_eq!(baseline(Period::Week, &[month, week, current], &current, NOW), Some(week));
    // A session copy as new as today's reading says nothing.
    assert!(offered(&[snapshot(SESSION_KEY, 0.0)]).is_empty());
}

// MARK: Store

fn store() -> (tempfile::TempDir, GrowthStore) {
    let dir = tempfile::tempdir().unwrap();
    let path = paths::from_native(&dir.path().join("growth.sqlite")).unwrap();
    assert!(GrowthStore::existing(&path).unwrap().is_none());
    let store = GrowthStore::open(&path).unwrap();
    (dir, store)
}

#[test]
fn keeps_one_snapshot_a_day_and_the_last_open_copy() {
    let (dir, store) = store();
    let record = |rows: &[(&str, i64)], at, session| store.record(&sizes(rows), at, super::FLOOR, session).unwrap();
    record(&[("/", 10 * GB), ("/a", 5 * GB), ("/gone", GB)], NOW - DAY, true);
    record(&[("/", 11 * GB), ("/a", 6 * GB), ("/gone", GB), ("/tiny", MB)], NOW, true);
    record(&[("/", 12 * GB), ("/a", 7 * GB)], NOW + 60.0, false);

    let keys: Vec<i64> = store.snapshots().unwrap().iter().map(|s| s.key).collect();
    let today = day_key(NOW);
    assert_eq!(keys, [SESSION_KEY, today - 1, today]);
    assert_eq!(store.sizes(today).unwrap(), sizes(&[("/", 12 * GB), ("/a", 7 * GB)]));
    assert_eq!(store.sizes(SESSION_KEY).unwrap(), sizes(&[("/", 10 * GB), ("/a", 5 * GB), ("/gone", GB)]));

    let path = paths::from_native(&dir.path().join("growth.sqlite")).unwrap();
    let reading = GrowthStore::existing(&path).unwrap().unwrap();
    let summary = summary(&reading, "/", None, 8, NOW + 60.0).unwrap();
    assert_eq!((summary.today, summary.days, summary.period), (Some(2 * GB), 2, Some(Period::Day)));
}

#[test]
fn the_same_sizes_again_write_nothing() {
    let (_dir, store) = store();
    let rows = sizes(&[("/", 10 * GB), ("/a", 5 * GB)]);
    store.record(&rows, NOW, super::FLOOR, false).unwrap();
    let written = store.db.connection().total_changes();
    store.record(&rows, NOW + 60.0, super::FLOOR, false).unwrap();
    assert_eq!(store.db.connection().total_changes(), written);
    // One folder changed: its row and the snapshot's, not all of them.
    store.record(&sizes(&[("/", 10 * GB), ("/a", 6 * GB)]), NOW + 90.0, super::FLOOR, false).unwrap();
    assert!(store.db.connection().total_changes() - written <= 4);
    assert_eq!(store.snapshots().unwrap()[0].taken, NOW + 90.0);
}

#[test]
fn thins_old_days_and_drops_expired_ones() {
    let (_dir, store) = store();
    for days_ago in (0..=100).rev() {
        let rows = sizes(&[("/", GB), (&format!("/gone-{days_ago}"), GB)]);
        store.record(&rows, NOW - days_ago as f64 * DAY, super::FLOOR, false).unwrap();
    }
    let today = day_key(NOW);
    let keys: Vec<i64> = store.snapshots().unwrap().iter().map(|s| s.key).collect();
    assert!(keys.iter().all(|k| *k >= today - RETENTION_DAYS));
    assert_eq!(keys.iter().filter(|k| **k >= today - DAILY_DAYS).count(), DAILY_DAYS as usize + 1);
    let weekly = keys.iter().filter(|k| **k < today - DAILY_DAYS).count();
    assert!((8..=10).contains(&weekly), "{weekly}");
    let paths: i64 = store.db.connection().query_row("SELECT COUNT(*) FROM paths", [], |r| r.get(0)).unwrap();
    assert_eq!(paths as usize, keys.len() + 1, "paths only dropped days had are gone too");
}

#[test]
fn local_time_is_within_a_day_of_utc() {
    for time in [0, NOW as i64, NOW as i64 + 15_552_000] {
        let offset = dates::local_offset(time);
        assert!(offset.abs() <= 14 * 3600 && offset % 60 == 0, "{offset}");
    }
}
