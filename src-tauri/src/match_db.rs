//! `%APPDATA%\ValoUtils\matches.db`: finished matches kept between runs.
//!
//! A played match never changes, so its reduced scoreboard (per account: the
//! reduction bakes in `isSelf`) and its round timeline are saved here after the
//! first download. Matches, History → Match details and MCP then open them
//! without another 800 KB match-details request after a restart.
//!
//! It is only a cache: every row can be downloaded again. So any failure (a
//! locked, unreadable or corrupt file) is logged and the app carries on with
//! its in-memory caches, and [`repair`] may move a broken file aside and start
//! an empty one. Settings → Advanced → Match database runs [`status`],
//! [`check`], [`repair`] and [`clear`].

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

const FILE_NAME: &str = "matches.db";
/// The table layout; [`open`] creates or upgrades to it.
const SCHEMA_VERSION: i64 = 1;
/// The shape of the stored JSON (`reduce_match` / `reduce_timeline` output).
/// Bump it when that output changes: older rows are then ignored and refetched.
pub const FORMAT_VERSION: i64 = 1;
/// Newest matches kept per account; older ones are pruned on save.
const KEEP_MATCHES_PER_OWNER: i64 = 300;
/// Timelines are far larger than scoreboards, so fewer are kept.
const KEEP_TIMELINES: i64 = 150;
/// Saved matches older than this are deleted: by when the match was played,
/// or for timelines (and matches without a start time) by when it was saved.
pub const KEEP_DAYS: i64 = 60;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Deletes rows past [`KEEP_DAYS`]; the number removed.
fn prune_expired(conn: &Connection, now: i64) -> rusqlite::Result<usize> {
    let cutoff = now - KEEP_DAYS * DAY_MS;
    let matches = conn.execute(
        "DELETE FROM matches WHERE (start_millis > 0 AND start_millis < ?1) OR (start_millis <= 0 AND saved_at < ?1)",
        params![cutoff],
    )?;
    let timelines = conn.execute("DELETE FROM timelines WHERE saved_at < ?1", params![cutoff])?;
    Ok(matches + timelines)
}

pub fn db_path() -> PathBuf {
    crate::store::user_data_dir().join(FILE_NAME)
}

#[derive(Default)]
struct DbState {
    conn: Option<Connection>,
    /// Why the last open failed, shown by [`status`].
    open_error: Option<String>,
    tried: bool,
}

fn state() -> &'static Mutex<DbState> {
    static STATE: OnceLock<Mutex<DbState>> = OnceLock::new();
    STATE.get_or_init(Mutex::default)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

/// Opens (creating if needed) the database at `path` with the current schema.
fn open(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(2))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS matches (
            owner TEXT NOT NULL,
            match_id TEXT NOT NULL,
            start_millis INTEGER NOT NULL DEFAULT 0,
            format INTEGER NOT NULL,
            saved_at INTEGER NOT NULL,
            data TEXT NOT NULL,
            PRIMARY KEY (owner, match_id)
        );
        CREATE INDEX IF NOT EXISTS matches_by_owner_start ON matches (owner, start_millis DESC);
        CREATE TABLE IF NOT EXISTS timelines (
            match_id TEXT PRIMARY KEY,
            format INTEGER NOT NULL,
            saved_at INTEGER NOT NULL,
            data TEXT NOT NULL
        );",
    )?;
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(conn)
}

/// Runs `work` on the shared connection, opening it on first use. `None` when
/// the database can't be used; the caller then behaves as if nothing was saved.
fn with_db<T>(work: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Option<T> {
    let mut guard = state().lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.tried {
        guard.tried = true;
        match open(&db_path()) {
            Ok(conn) => {
                // Once per run: drop anything past the 60-day window.
                match prune_expired(&conn, now_ms()) {
                    Ok(0) => {}
                    Ok(removed) => log::info!("Match database: removed {removed} saved rows older than {KEEP_DAYS} days"),
                    Err(error) => log::warn!("Match database cleanup failed: {error}"),
                }
                guard.conn = Some(conn);
            }
            Err(error) => {
                log::warn!("Match database unavailable, using memory only: {error}");
                guard.open_error = Some(error.to_string());
            }
        }
    }
    let conn = guard.conn.as_ref()?;
    match work(conn) {
        Ok(value) => Some(value),
        Err(error) => {
            log::warn!("Match database error: {error}");
            None
        }
    }
}

fn key(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

fn read_row(conn: &Connection, sql: &str, args: impl rusqlite::Params) -> rusqlite::Result<Option<Value>> {
    let text: Option<String> = conn.query_row(sql, args, |row| row.get(0)).optional()?;
    Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
}

/// `owner`'s saved scoreboard for `match_id`, if one in the current format exists.
pub fn get_match(owner: &str, match_id: &str) -> Option<Value> {
    if owner.trim().is_empty() {
        return None;
    }
    with_db(|conn| {
        read_row(
            conn,
            "SELECT data FROM matches WHERE owner = ?1 AND match_id = ?2 AND format = ?3",
            params![key(owner), key(match_id), FORMAT_VERSION],
        )
    })
    .flatten()
}

/// Saves `owner`'s scoreboard for `match_id` and prunes that account's oldest.
pub fn put_match(owner: &str, match_id: &str, scoreboard: &Value) {
    if owner.trim().is_empty() || match_id.trim().is_empty() {
        return;
    }
    let start = scoreboard.get("startMillis").and_then(Value::as_i64).unwrap_or(0);
    // Already past the window (an old match opened from History): don't keep it.
    if start > 0 && start < now_ms() - KEEP_DAYS * DAY_MS {
        return;
    }
    let Ok(data) = serde_json::to_string(scoreboard) else {
        return;
    };
    let owner = key(owner);
    with_db(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO matches (owner, match_id, start_millis, format, saved_at, data)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![owner, key(match_id), start, FORMAT_VERSION, now_ms(), data],
        )?;
        conn.execute(
            "DELETE FROM matches WHERE owner = ?1 AND match_id NOT IN (
                SELECT match_id FROM matches WHERE owner = ?1
                ORDER BY start_millis DESC, saved_at DESC LIMIT ?2)",
            params![owner, KEEP_MATCHES_PER_OWNER],
        )
    });
}

/// The saved round timeline for `match_id`, if one in the current format exists.
pub fn get_timeline(match_id: &str) -> Option<Value> {
    with_db(|conn| {
        read_row(
            conn,
            "SELECT data FROM timelines WHERE match_id = ?1 AND format = ?2",
            params![key(match_id), FORMAT_VERSION],
        )
    })
    .flatten()
}

/// Saves the round timeline for `match_id` and prunes the oldest saved.
pub fn put_timeline(match_id: &str, timeline: &Value) {
    if match_id.trim().is_empty() {
        return;
    }
    let Ok(data) = serde_json::to_string(timeline) else {
        return;
    };
    with_db(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO timelines (match_id, format, saved_at, data) VALUES (?1, ?2, ?3, ?4)",
            params![key(match_id), FORMAT_VERSION, now_ms(), data],
        )?;
        conn.execute(
            "DELETE FROM timelines WHERE match_id NOT IN (
                SELECT match_id FROM timelines ORDER BY saved_at DESC LIMIT ?1)",
            params![KEEP_TIMELINES],
        )
    });
}

/// Bytes on disk, the WAL and shared-memory files included.
fn size_on_disk(path: &Path) -> u64 {
    ["", "-wal", "-shm"]
        .iter()
        .filter_map(|suffix| std::fs::metadata(format!("{}{suffix}", path.display())).ok())
        .map(|meta| meta.len())
        .sum()
}

/// Path, size, row counts and whether the database opened.
pub fn status() -> Value {
    let path = db_path();
    let counts = with_db(|conn| {
        let count = |sql: &str| conn.query_row(sql, [], |row| row.get::<_, i64>(0));
        Ok((
            count("SELECT COUNT(*) FROM matches")?,
            count("SELECT COUNT(*) FROM timelines")?,
            count("SELECT COUNT(DISTINCT owner) FROM matches")?,
            conn.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?,
        ))
    });
    let open_error = state().lock().unwrap_or_else(PoisonError::into_inner).open_error.clone();
    match counts {
        Some((matches, timelines, accounts, schema)) => json!({
            "success": true,
            "available": true,
            "path": path.display().to_string(),
            "sizeBytes": size_on_disk(&path),
            "matches": matches,
            "timelines": timelines,
            "accounts": accounts,
            "schemaVersion": schema,
            "keepPerAccount": KEEP_MATCHES_PER_OWNER,
            "keepDays": KEEP_DAYS,
        }),
        None => json!({
            "success": true,
            "available": false,
            "path": path.display().to_string(),
            "sizeBytes": size_on_disk(&path),
            "error": open_error.unwrap_or_else(|| "The match database could not be read.".into()),
        }),
    }
}

/// `PRAGMA integrity_check`: `ok` is true when SQLite reports no problems.
pub fn check() -> Value {
    let rows = with_db(|conn| {
        let mut statement = conn.prepare("PRAGMA integrity_check")?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    });
    match rows {
        Some(rows) => {
            let ok = rows.len() == 1 && rows[0].eq_ignore_ascii_case("ok");
            let problems: Vec<String> = if ok { Vec::new() } else { rows.into_iter().take(20).collect() };
            log::info!("Match database check: {}", if ok { "ok" } else { "problems found" });
            json!({ "success": true, "ok": ok, "problems": problems })
        }
        None => json!({ "success": true, "ok": false, "problems": ["The database could not be opened."] }),
    }
}

/// Fixes what can be fixed. A healthy database is rebuilt in place (REINDEX,
/// VACUUM, ANALYZE). A corrupt or unopenable one is moved aside as
/// `matches.db.broken-<time>` and replaced by an empty one, since every row can
/// be downloaded again. Returns `action`: `optimized` or `rebuilt`.
pub fn repair() -> Value {
    let healthy = check().get("ok").and_then(Value::as_bool) == Some(true);
    if healthy {
        let tidied = with_db(|conn| conn.execute_batch("REINDEX; VACUUM; ANALYZE;"));
        if tidied.is_some() {
            log::info!("Match database repaired: optimized in place");
            return json!({ "success": true, "action": "optimized" });
        }
    }

    let path = db_path();
    let mut guard = state().lock().unwrap_or_else(PoisonError::into_inner);
    guard.conn = None; // closes the file so it can be moved
    let backup = format!("{}.broken-{}", path.display(), now_ms());
    let moved = path.exists();
    if moved {
        if let Err(error) = std::fs::rename(&path, &backup) {
            guard.tried = false;
            return json!({ "success": false, "error": format!("Could not move the damaged database aside: {error}") });
        }
    }
    for suffix in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    match open(&path) {
        Ok(conn) => {
            guard.conn = Some(conn);
            guard.open_error = None;
            guard.tried = true;
            log::warn!("Match database rebuilt; the damaged file was kept as {backup}");
            json!({ "success": true, "action": "rebuilt", "backup": moved.then_some(backup) })
        }
        Err(error) => {
            guard.open_error = Some(error.to_string());
            guard.tried = true;
            json!({ "success": false, "error": format!("Could not create a new database: {error}") })
        }
    }
}

/// Deletes every saved match and timeline (matches download again when opened).
pub fn clear() -> Value {
    match with_db(|conn| conn.execute_batch("DELETE FROM matches; DELETE FROM timelines; VACUUM;")) {
        Some(()) => {
            log::info!("Match database cleared");
            json!({ "success": true })
        }
        None => json!({ "success": false, "error": "The match database could not be opened. Try Repair." }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db(name: &str) -> (PathBuf, Connection) {
        let path = std::env::temp_dir().join(format!("valoutils-{name}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let conn = open(&path).expect("open temp db");
        (path, conn)
    }

    #[test]
    fn the_schema_is_created_and_versioned() {
        let (path, conn) = temp_db("schema");
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0)).expect("version");
        assert_eq!(version, SCHEMA_VERSION);
        let tables: i64 = conn
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('matches', 'timelines')", [], |row| row.get(0))
            .expect("tables");
        assert_eq!(tables, 2);
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn rows_round_trip_and_old_formats_are_ignored() {
        let (path, conn) = temp_db("rows");
        conn.execute(
            "INSERT INTO matches (owner, match_id, start_millis, format, saved_at, data) VALUES ('me', 'm1', 5, ?1, 1, '{\"a\":1}')",
            params![FORMAT_VERSION],
        )
        .expect("insert");
        conn.execute(
            "INSERT INTO matches (owner, match_id, start_millis, format, saved_at, data) VALUES ('me', 'm2', 6, ?1, 1, '{\"a\":2}')",
            params![FORMAT_VERSION - 1],
        )
        .expect("insert old");
        let current = read_row(&conn, "SELECT data FROM matches WHERE owner = 'me' AND match_id = 'm1' AND format = ?1", params![FORMAT_VERSION]).expect("read");
        assert_eq!(current, Some(json!({ "a": 1 })));
        let old = read_row(&conn, "SELECT data FROM matches WHERE owner = 'me' AND match_id = 'm2' AND format = ?1", params![FORMAT_VERSION]).expect("read");
        assert_eq!(old, None);
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn rows_older_than_sixty_days_are_pruned() {
        let (path, conn) = temp_db("retention");
        let now = 100 * DAY_MS;
        let insert = |id: &str, start: i64, saved: i64| {
            conn.execute(
                "INSERT INTO matches (owner, match_id, start_millis, format, saved_at, data) VALUES ('me', ?1, ?2, 1, ?3, '{}')",
                params![id, start, saved],
            )
            .expect("insert");
        };
        insert("recent", now - 10 * DAY_MS, now);
        insert("old", now - 61 * DAY_MS, now);
        insert("unknown-start-old", 0, now - 70 * DAY_MS);
        conn.execute("INSERT INTO timelines (match_id, format, saved_at, data) VALUES ('t-old', 1, ?1, '{}')", params![now - 90 * DAY_MS])
            .expect("timeline");
        conn.execute("INSERT INTO timelines (match_id, format, saved_at, data) VALUES ('t-new', 1, ?1, '{}')", params![now - DAY_MS])
            .expect("timeline");

        assert_eq!(prune_expired(&conn, now).expect("prune"), 3);
        let left: Vec<String> = conn
            .prepare("SELECT match_id FROM matches UNION ALL SELECT match_id FROM timelines ORDER BY 1")
            .expect("prepare")
            .query_map([], |row| row.get(0))
            .expect("query")
            .collect::<rusqlite::Result<_>>()
            .expect("rows");
        assert_eq!(left, ["recent", "t-new"]);
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn integrity_check_passes_on_a_fresh_database() {
        let (path, conn) = temp_db("check");
        let result: String = conn.query_row("PRAGMA integrity_check", [], |row| row.get(0)).expect("check");
        assert_eq!(result, "ok");
        drop(conn);
        let _ = std::fs::remove_file(path);
    }
}
