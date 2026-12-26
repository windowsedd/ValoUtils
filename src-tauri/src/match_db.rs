//! `%APPDATA%\ValoUtils\matches.db`: finished matches kept between runs.
//!
//! A played match never changes, so its reduced scoreboard (per account: the
//! reduction bakes in `isSelf`) and its round timeline are saved here after the
//! first download. Matches, History → Match details and MCP then open them
//! without another 800 KB match-details request after a restart.
//!
//! Matches with saved chat are listed in `kept` ([`keep_only`]) and stay as long
//! as the chat does; everything else is pruned by age and count.
//!
//! It is only a cache: every row can be downloaded again. So any failure (a
//! locked, unreadable or corrupt file) is logged and the app carries on with
//! its in-memory caches, and [`repair`] may move a broken file aside and start
//! an empty one. Settings → Advanced → Match database runs [`status`],
//! [`check`], [`repair`] and [`clear`].

use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

const FILE_NAME: &str = "matches.db";
/// The table layout; [`open`] creates or upgrades to it.
const SCHEMA_VERSION: i64 = 2;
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

/// Leaves matches with saved chat out of any pruning.
const NOT_KEPT: &str = "match_id NOT IN (SELECT match_id FROM kept)";

/// Deletes rows past [`KEEP_DAYS`] that no saved chat needs; the number removed.
fn prune_expired(conn: &Connection, now: i64) -> rusqlite::Result<usize> {
    let cutoff = now - KEEP_DAYS * DAY_MS;
    let matches = conn.execute(
        &format!("DELETE FROM matches WHERE ((start_millis > 0 AND start_millis < ?1) OR (start_millis <= 0 AND saved_at < ?1)) AND {NOT_KEPT}"),
        params![cutoff],
    )?;
    let timelines = conn.execute(&format!("DELETE FROM timelines WHERE saved_at < ?1 AND {NOT_KEPT}"), params![cutoff])?;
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
        );
        CREATE TABLE IF NOT EXISTS kept (match_id TEXT PRIMARY KEY);",
    )?;
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(conn)
}

/// Runs `work` on the shared connection, opening it on first use. `None` when
/// the database can't be used; the caller then behaves as if nothing was saved.
fn with_db<T>(work: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> Option<T> {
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
    let conn = guard.conn.as_mut()?;
    match work(conn) {
        Ok(value) => Some(value),
        Err(error) => {
            log::warn!("Match database error: {error}");
            None
        }
    }
}

#[derive(Deserialize)]
struct MatchPlayersOnly<'a> {
    #[serde(borrow)]
    players: Option<Vec<PlayerRef<'a>>>,
}

#[derive(Deserialize)]
struct PlayerRef<'a> {
    #[serde(default, borrow)]
    subject: Cow<'a, str>,
    #[serde(default, rename = "isSelf")]
    is_self: bool,
}

/// Whether `owner` played in the match encoded in `data`. Rows saved while
/// viewing another player's profile have `owner` set to the viewer, but no
/// player matching `owner` (or `isSelf: true`). Unparseable or player-less
/// rows are treated as own so cleanup never hides corruption.
fn is_own_match_json(owner: &str, data: &str) -> bool {
    let Ok(parsed) = serde_json::from_str::<MatchPlayersOnly<'_>>(data) else {
        return true;
    };
    let Some(players) = parsed.players else {
        return true;
    };
    players
        .iter()
        .any(|player| player.is_self || player.subject.eq_ignore_ascii_case(owner))
}

/// Same check as [`is_own_match_json`], for in-memory [`Value`] scoreboards.
pub fn is_own_match_value(owner: &str, scoreboard: &Value) -> bool {
    let Some(players) = scoreboard.get("players").and_then(Value::as_array) else {
        return true;
    };
    players.iter().any(|player| {
        player.get("isSelf").and_then(Value::as_bool) == Some(true)
            || player
                .get("subject")
                .and_then(Value::as_str)
                .is_some_and(|subject| subject.eq_ignore_ascii_case(owner))
    })
}

/// Cached matches whose `owner` did not play in the match (e.g. opened from
/// another player's profile).
fn count_other_matches(conn: &Connection) -> rusqlite::Result<i64> {
    let mut statement = conn.prepare("SELECT owner, data FROM matches")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut count = 0_i64;
    for row in rows {
        let (owner, data) = row?;
        if !is_own_match_json(&owner, &data) {
            count += 1;
        }
    }
    Ok(count)
}

/// Deletes every row in `matches` where `owner` did not play, plus any
/// timeline only referenced by those removed matches, then compacts the file.
fn clear_other_players_in(conn: &mut Connection) -> rusqlite::Result<(usize, Vec<String>)> {
    let to_remove: Vec<(String, String)> = {
        let mut statement = conn.prepare("SELECT owner, match_id, data FROM matches")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        let mut pending = Vec::new();
        for row in rows {
            let (owner, match_id, data) = row?;
            if !is_own_match_json(&owner, &data) {
                pending.push((owner, match_id));
            }
        }
        pending
    };
    if to_remove.is_empty() {
        return Ok((0, Vec::new()));
    }

    let mut removed_matches = 0_usize;
    let mut removed_timelines = Vec::new();
    {
        let tx = conn.transaction()?;
        let mut candidate_match_ids = BTreeSet::new();
        {
            let mut delete_match =
                tx.prepare("DELETE FROM matches WHERE owner = ?1 AND match_id = ?2")?;
            for (owner, match_id) in &to_remove {
                removed_matches += delete_match.execute(params![owner, match_id])?;
                candidate_match_ids.insert(match_id.as_str());
            }
        }
        {
            let mut delete_timeline = tx.prepare(
                "DELETE FROM timelines
                 WHERE match_id = ?1
                   AND NOT EXISTS (SELECT 1 FROM matches WHERE match_id = ?1)",
            )?;
            for match_id in candidate_match_ids {
                if delete_timeline.execute(params![match_id])? > 0 {
                    removed_timelines.push(match_id.to_owned());
                }
            }
        }
        tx.commit()?;
    }
    conn.execute_batch("VACUUM;")?;
    Ok((removed_matches, removed_timelines))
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

/// Makes `match_ids` the matches with saved chat, which pruning leaves alone.
pub fn keep_only(match_ids: &[String]) {
    with_db(|conn| set_kept(conn, match_ids));
}

fn set_kept(conn: &mut Connection, match_ids: &[String]) -> rusqlite::Result<()> {
    let transaction = conn.transaction()?;
    transaction.execute("DELETE FROM kept", [])?;
    {
        let mut insert = transaction.prepare("INSERT OR IGNORE INTO kept (match_id) VALUES (?1)")?;
        for match_id in match_ids {
            insert.execute(params![key(match_id)])?;
        }
    }
    transaction.commit()
}

/// Whether both `owner`'s scoreboard and the rounds of `match_id` are saved.
/// True when the database can't be used, so nothing is downloaded for nothing.
pub fn has_match(owner: &str, match_id: &str) -> bool {
    with_db(|conn| is_complete(conn, &key(owner), &key(match_id))).unwrap_or(true)
}

fn is_complete(conn: &Connection, owner: &str, match_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM matches WHERE owner = ?1 AND match_id = ?2 AND format = ?3)
            AND EXISTS(SELECT 1 FROM timelines WHERE match_id = ?2 AND format = ?3)",
        params![owner, match_id, FORMAT_VERSION],
        |row| row.get(0),
    )
}

/// Saves `owner`'s scoreboard for `match_id` and prunes that account's oldest.
pub fn put_match(owner: &str, match_id: &str, scoreboard: &Value) {
    if owner.trim().is_empty() || match_id.trim().is_empty() {
        return;
    }
    let start = scoreboard.get("startMillis").and_then(Value::as_i64).unwrap_or(0);
    let Ok(data) = serde_json::to_string(scoreboard) else {
        return;
    };
    with_db(|conn| write_match(conn, &key(owner), &key(match_id), start, &data, now_ms()));
}

fn write_match(conn: &Connection, owner: &str, match_id: &str, start: i64, data: &str, now: i64) -> rusqlite::Result<()> {
    // Already past the window (an old match someone opened): only a saved chat keeps it.
    if start > 0 && start < now - KEEP_DAYS * DAY_MS {
        let kept: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM kept WHERE match_id = ?1)", params![match_id], |row| row.get(0))?;
        if !kept {
            return Ok(());
        }
    }
    conn.execute(
        "INSERT OR REPLACE INTO matches (owner, match_id, start_millis, format, saved_at, data)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![owner, match_id, start, FORMAT_VERSION, now, data],
    )?;
    conn.execute(
        &format!(
            "DELETE FROM matches WHERE owner = ?1 AND {NOT_KEPT} AND match_id NOT IN (
                SELECT match_id FROM matches WHERE owner = ?1
                ORDER BY start_millis DESC, saved_at DESC LIMIT ?2)"
        ),
        params![owner, KEEP_MATCHES_PER_OWNER],
    )?;
    Ok(())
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
            &format!(
                "DELETE FROM timelines WHERE {NOT_KEPT} AND match_id NOT IN (
                    SELECT match_id FROM timelines ORDER BY saved_at DESC LIMIT ?1)"
            ),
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
            count_other_matches(conn)?,
            count("SELECT COUNT(*) FROM timelines")?,
            count("SELECT COUNT(DISTINCT owner) FROM matches")?,
            conn.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?,
        ))
    });
    let open_error = state().lock().unwrap_or_else(PoisonError::into_inner).open_error.clone();
    match counts {
        Some((matches, other_matches, timelines, accounts, schema)) => json!({
            "success": true,
            "available": true,
            "path": path.display().to_string(),
            "sizeBytes": size_on_disk(&path),
            "matches": matches,
            "otherMatches": other_matches,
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

/// Result of [`clear_other_players`]: the IPC reply plus the lowercased match
/// ids whose timelines were removed so in-memory caches can drop them too.
pub struct ClearOthersOutcome {
    pub reply: Value,
    pub removed_timeline_ids: Vec<String>,
}

impl ClearOthersOutcome {
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            reply: json!({ "success": false, "error": message.into() }),
            removed_timeline_ids: Vec::new(),
        }
    }
}

/// Deletes saved matches where the account didn't play (and their unreferenced
/// timelines), leaving every account's own matches intact.
pub fn clear_other_players() -> ClearOthersOutcome {
    match with_db(clear_other_players_in) {
        Some((removed_matches, removed_timeline_ids)) => {
            log::info!(
                "Match database: cleared {removed_matches} other players' matches and {} timelines",
                removed_timeline_ids.len()
            );
            ClearOthersOutcome {
                reply: json!({
                    "success": true,
                    "removedMatches": removed_matches,
                    "removedTimelines": removed_timeline_ids.len(),
                }),
                removed_timeline_ids,
            }
        }
        None => ClearOthersOutcome::error("The match database could not be opened. Try Repair."),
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
    fn matches_with_saved_chat_outlive_the_window_until_the_chat_is_removed() {
        let (path, mut conn) = temp_db("kept");
        let now = 100 * DAY_MS;
        conn.execute("INSERT INTO matches (owner, match_id, start_millis, format, saved_at, data) VALUES ('me', 'chat', 1, 1, 1, '{}')", [])
            .expect("insert");
        conn.execute("INSERT INTO timelines (match_id, format, saved_at, data) VALUES ('chat', 1, 1, '{}')", []).expect("timeline");
        set_kept(&mut conn, &["CHAT".to_string(), "chat".to_string()]).expect("keep");
        assert_eq!(prune_expired(&conn, now).expect("prune"), 0);
        set_kept(&mut conn, &[]).expect("release");
        assert_eq!(prune_expired(&conn, now).expect("prune"), 2);
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn an_old_match_is_saved_only_while_its_chat_is_and_past_the_count_limit() {
        let (path, mut conn) = temp_db("old-chat");
        let now = 200 * DAY_MS;
        let count = |conn: &Connection| -> i64 { conn.query_row("SELECT COUNT(*) FROM matches", [], |row| row.get(0)).expect("count") };
        write_match(&conn, "me", "chat", DAY_MS, "{}", now).expect("write");
        assert_eq!(count(&conn), 0);
        set_kept(&mut conn, &["chat".to_string()]).expect("keep");
        write_match(&conn, "me", "chat", DAY_MS, "{}", now).expect("write");
        assert!(!is_complete(&conn, "me", "chat").expect("rounds missing"));
        conn.execute("INSERT INTO timelines (match_id, format, saved_at, data) VALUES ('chat', ?1, 1, '{}')", params![FORMAT_VERSION])
            .expect("timeline");
        assert!(is_complete(&conn, "me", "chat").expect("complete"));
        for index in 0..=KEEP_MATCHES_PER_OWNER {
            write_match(&conn, "me", &format!("m{index}"), now - index, "{}", now).expect("write");
        }
        assert_eq!(count(&conn), KEEP_MATCHES_PER_OWNER + 1);
        assert!(is_complete(&conn, "me", "chat").expect("still there"));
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

    #[test]
    fn is_own_match_checks_self_flag_and_owner_subject() {
        let own_flag = r#"{"players":[{"subject":"someone","isSelf":true}]}"#;
        let own_subject = r#"{"players":[{"subject":"ME-1","isSelf":false}]}"#;
        let other = r#"{"players":[{"subject":"friend-1","isSelf":false}]}"#;
        let no_players = r#"{"matchId":"m1"}"#;
        assert!(is_own_match_json("me-1", own_flag));
        assert!(is_own_match_json("me-1", own_subject));
        assert!(!is_own_match_json("me-1", other));
        assert!(is_own_match_json("me-1", no_players));
        assert!(is_own_match_json("me-1", "not-json"));

        assert!(is_own_match_value("me-1", &json!({ "players": [{ "subject": "ME-1", "isSelf": false }] })));
        assert!(!is_own_match_value("me-1", &json!({ "players": [{ "subject": "other", "isSelf": false }] })));
    }

    #[test]
    fn clear_other_players_keeps_own_matches_and_shared_timelines() {
        let (path, mut conn) = temp_db("clear-others");
        let insert_match = |conn: &Connection, owner: &str, id: &str, data: &str| {
            conn.execute(
                "INSERT INTO matches (owner, match_id, start_millis, format, saved_at, data) VALUES (?1, ?2, 100, 1, 100, ?3)",
                params![owner, id, data],
            )
            .expect("insert match");
        };
        let insert_timeline = |conn: &Connection, id: &str| {
            conn.execute(
                "INSERT INTO timelines (match_id, format, saved_at, data) VALUES (?1, 1, 100, '{}')",
                params![id],
            )
            .expect("insert timeline");
        };

        let own = r#"{"players":[{"subject":"me","isSelf":true},{"subject":"friend","isSelf":false}]}"#;
        let other = r#"{"players":[{"subject":"friend","isSelf":false}]}"#;
        let alt_own = r#"{"players":[{"subject":"alt","isSelf":true}]}"#;
        let alt_viewed_by_me = r#"{"players":[{"subject":"alt","isSelf":false}]}"#;

        insert_match(&conn, "me", "m-own", own);
        insert_timeline(&conn, "m-own");
        insert_match(&conn, "me", "m-other", other);
        insert_timeline(&conn, "m-other");
        insert_match(&conn, "alt", "m-alt", alt_own);
        insert_match(&conn, "me", "m-alt", alt_viewed_by_me);
        insert_timeline(&conn, "m-alt");

        assert_eq!(count_other_matches(&conn).expect("count"), 2);

        let (removed_matches, removed_timelines) = clear_other_players_in(&mut conn).expect("clear others");
        assert_eq!(removed_matches, 2);
        assert_eq!(removed_timelines, vec!["m-other"]);
        assert_eq!(count_other_matches(&conn).expect("count after"), 0);

        let remaining_matches: Vec<(String, String)> = conn
            .prepare("SELECT owner, match_id FROM matches ORDER BY owner, match_id")
            .expect("prepare")
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query")
            .collect::<rusqlite::Result<_>>()
            .expect("rows");
        assert_eq!(
            remaining_matches,
            vec![("alt".into(), "m-alt".into()), ("me".into(), "m-own".into())]
        );

        let remaining_timelines: Vec<String> = conn
            .prepare("SELECT match_id FROM timelines ORDER BY match_id")
            .expect("prepare")
            .query_map([], |row| row.get(0))
            .expect("query")
            .collect::<rusqlite::Result<_>>()
            .expect("rows");
        assert_eq!(remaining_timelines, vec!["m-alt", "m-own"]);

        // Running again is a no-op.
        let (again_matches, again_timelines) = clear_other_players_in(&mut conn).expect("clear again");
        assert_eq!(again_matches, 0);
        assert!(again_timelines.is_empty());

        drop(conn);
        let _ = std::fs::remove_file(path);
    }
}
