use super::live_party::{self, LivePartyHistoryCache, RATE_LIMITED_ERROR};
use super::pregame_roster::{build_pregame_roster, is_enemy, redact_secrets};
use super::rank_shields::remaining_rank_shields;
use crate::riot::api::{self, RiotApiClient};
use crate::riot::client::{self, RiotState};
use crate::riot::rate_gate;
use crate::store::ConfigStore;
use base64::Engine;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{Mutex as AsyncMutex, Semaphore};

// Weapon IDs we surface skins for (verified against valorant-api /v1/weapons).
const WEAPON_VANDAL: &str = "9c82e19d-4575-0200-1a81-3eacf00cf872";
const WEAPON_PHANTOM: &str = "ee8e8d15-496b-07ac-e5f6-8fae5d4c7b1a";
const WEAPON_KNIFE: &str = "2f59173c-4bed-b6c3-2191-dea9b58be9c7";

// Loadout weapon socket IDs (verified against a real coregame loadout dump).
const SOCKET_SKIN: &str = "bcef87d6-209b-46c6-8b19-fbe40bd95abc";
const SOCKET_SKIN_LEVEL: &str = "e7c63390-eda7-46e0-bb7a-a6abdacd2433";
const SOCKET_SKIN_CHROMA: &str = "3ad1b2b2-acdb-4524-852f-954a76ddae0a";
const ENRICHMENT_TTL: Duration = Duration::from_secs(10 * 60);
/// Coregame roster and loadouts cannot change under the same match id.
/// Keep them for a whole match so later polls do not refetch the ally team.
const MATCH_DOCUMENT_TTL: Duration = Duration::from_secs(45 * 60);
/// The party you queued with cannot change while that match runs.
const PARTY_DOCUMENT_TTL: Duration = Duration::from_secs(3 * 60);
/// "Am I still in this pregame?" The match id does not change during agent
/// select, so the player document is reused until this heartbeat. A dodge or a
/// match start is noticed on the next one, or sooner if coregame answers first.
const PREGAME_PLAYER_HEARTBEAT: Duration = Duration::from_secs(3 * 60);
/// Agent locks change during select, so the match document stays live. Riot
/// sends no lock time, so how precisely a lock (and an instalock) is timed is
/// this refresh interval; the page polls every 2 s during agent select.
const PREGAME_MATCH_TTL: Duration = Duration::from_secs(2);
/// How recent a party-screen snapshot must be for the following agent select to
/// count as watched from its start (lobby polls run every 5 s).
const PARTY_TO_PREGAME_WINDOW: Duration = Duration::from_secs(15);
const LIVE_PD_TIMEOUT: Duration = Duration::from_secs(2);
const PUBLIC_UNAVAILABLE_ERROR: &str = "unavailable";

async fn run_live_pd<T, F>(cache: &LivePartyHistoryCache, request: F) -> Result<T, String>
where
    F: Future<Output = Result<T, String>>,
{
    run_live_pd_with_timeout(cache, LIVE_PD_TIMEOUT, request).await
}

async fn run_live_pd_with_timeout<T, F>(
    cache: &LivePartyHistoryCache,
    timeout: Duration,
    request: F,
) -> Result<T, String>
where
    F: Future<Output = Result<T, String>>,
{
    tokio::time::timeout(timeout, cache.run_pd(request))
        .await
        .map_err(|_| PUBLIC_UNAVAILABLE_ERROR.to_string())?
        .map_err(|error| {
            if error == RATE_LIMITED_ERROR {
                error
            } else {
                PUBLIC_UNAVAILABLE_ERROR.to_string()
            }
        })
}

/// A time-bounded store of Riot documents keyed by the id they describe.
///
/// The renderer polls every ~5s, and most of what a poll asked for cannot have
/// changed since the previous one: a coregame roster, either side's loadouts,
/// and the party behind a running match are all fixed under the same id.
struct DocumentCache {
    ttl: Duration,
    entries: Mutex<HashMap<String, (Instant, Value)>>,
}

impl DocumentCache {
    fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn get_at(&self, key: &str, now: Instant) -> Option<Value> {
        let entries = self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (stored_at, document) = entries.get(key)?;
        (now.duration_since(*stored_at) < self.ttl).then(|| document.clone())
    }

    fn put_at(&self, key: &str, document: Value, now: Instant) {
        let mut entries = self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        entries.retain(|_, (stored_at, _)| now.duration_since(*stored_at) < self.ttl);
        entries.insert(key.to_string(), (now, document));
    }

    fn get(&self, key: &str) -> Option<Value> {
        self.get_at(key, Instant::now())
    }

    fn put(&self, key: &str, document: Value) {
        self.put_at(key, document, Instant::now());
    }
}

/// Read `key` from `cache`, or fetch and store it. `use_cache` is false where a
/// stale answer would be wrong — the lobby roster, which is the thing being
/// watched — and the fresh answer still refreshes the entry for later.
async fn cached_document<F, Fut>(
    cache: &DocumentCache,
    key: &str,
    use_cache: bool,
    fetch: F,
) -> Result<Value, String>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    if use_cache {
        if let Some(document) = cache.get(key) {
            return Ok(document);
        }
    }
    log::debug!("live: fetching {key}");
    let document = fetch().await?;
    cache.put(key, document.clone());
    Ok(document)
}

fn loadout_entry_count(loadouts: &Value) -> usize {
    loadouts
        .get("Loadouts")
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

/// A loadout request started as soon as the match id is known. The match
/// document is not required to ask, and waiting for it delays skins (and the
/// pregame enemy five).
struct LoadoutInFlight {
    key: String,
    cached: Option<Value>,
    task: Option<tokio::task::JoinHandle<Option<Value>>>,
}

fn begin_loadouts(
    cache: &DocumentCache,
    key: String,
    fetch: impl Future<Output = Result<Value, String>> + Send + 'static,
) -> LoadoutInFlight {
    if let Some(loadouts) = cache.get(&key) {
        return LoadoutInFlight {
            key,
            cached: Some(loadouts),
            task: None,
        };
    }
    log::debug!("live: fetching {key}");
    LoadoutInFlight {
        key,
        cached: None,
        task: Some(tokio::spawn(async move { fetch.await.ok() })),
    }
}

impl LoadoutInFlight {
    async fn finish(self, cache: &DocumentCache, expected: usize) -> Option<Value> {
        let loadouts = if let Some(loadouts) = self.cached {
            Some(loadouts)
        } else if let Some(task) = self.task {
            task.await.ok().flatten()
        } else {
            None
        };
        let loadouts = loadouts?;
        let entries = loadout_entry_count(&loadouts);
        if entries >= expected.max(1) {
            cache.put(&self.key, loadouts.clone());
        } else {
            log::debug!(
                "live: {} still filling in ({entries}/{expected}), not cached",
                self.key
            );
        }
        Some(loadouts)
    }
}

/// Pregame publishes the enemy side's loadouts after the ally side's, and those
/// entries are the only place the enemy five come from. Caching a half-filled
/// answer would hide those players for the rest of agent select, so a loadout
/// document is only stored once it covers everyone it is expected to.
async fn cached_loadouts<F, Fut>(
    cache: &DocumentCache,
    key: &str,
    expected: usize,
    fetch: F,
) -> Option<Value>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Value, String>> + Send + 'static,
{
    begin_loadouts(cache, key.to_string(), fetch())
        .finish(cache, expected)
        .await
}

/// How many loadout entries a complete pregame answer holds. Competitive hides
/// `EnemyTeam` entirely, so the enemy side is assumed to match the ally side.
fn pregame_expected_loadouts(match_data: &Value) -> usize {
    let team = |pointer: &str| {
        match_data
            .pointer(pointer)
            .and_then(Value::as_array)
            .map_or(0, Vec::len)
    };
    let ally = team("/AllyTeam/Players");
    let enemy = team("/EnemyTeam/Players");
    if enemy > 0 {
        ally + enemy
    } else {
        ally * 2
    }
}

#[derive(Clone)]
struct CachedEnrichment {
    game_name: String,
    tag_line: String,
    mmr: Option<Value>,
    inserted_at: Instant,
    complete: bool,
    /// When `mmr` was last fetched. Ranks keep their own clock: a player whose
    /// name Riot will not give (hidden names are common in Deathmatch) never
    /// becomes `complete`, and tying the rank to that re-read their MMR on
    /// every poll for the whole match.
    mmr_at: Option<Instant>,
}

fn enrichment_is_fresh(inserted_at: Instant, complete: bool, now: Instant) -> bool {
    complete && now.duration_since(inserted_at) < ENRICHMENT_TTL
}

/// Whether a cached rank can be served without asking Riot again.
fn mmr_is_fresh(entry: Option<&CachedEnrichment>, now: Instant) -> bool {
    entry.is_some_and(|entry| {
        entry.mmr.is_some()
            && entry
                .mmr_at
                .is_some_and(|fetched| now.duration_since(fetched) < ENRICHMENT_TTL)
    })
}

fn enrichment_is_complete(game_name: &str, mmr: Option<&Value>) -> bool {
    !game_name.is_empty() && mmr.is_some()
}

fn enrichment_refresh_timestamp(
    previous: Option<Instant>,
    refreshed_name: bool,
    refreshed_mmr: bool,
    now: Instant,
) -> Instant {
    match previous {
        Some(inserted_at) if !refreshed_name || !refreshed_mmr => inserted_at,
        _ => now,
    }
}

/// Keep allied locks across partial polls, but release the previous match's players
/// when a new agent-select session starts.
#[derive(Default)]
struct AgentLockTracker {
    match_id: String,
    locks: HashSet<(String, String)>,
    events: Vec<Value>,
    /// When this agent select was first seen (Unix ms).
    first_seen_at: i64,
    /// ValoUtils was already watching when the match was found (the previous
    /// snapshot was the party screen), so `first_seen_at` is close to the real
    /// start of agent select and lock times can be measured from it.
    watched_from_start: bool,
}

/// A lock seen this soon after agent select began counts as an instalock.
pub(crate) const FAST_LOCK_MS: i64 = 5_000;

impl AgentLockTracker {
    fn observe(&mut self, match_id: &str, players: &[Value], watched_from_start: bool) -> Vec<(String, String)> {
        self.observe_at(match_id, players, chrono_millis(), watched_from_start)
    }

    fn observe_at(
        &mut self,
        match_id: &str,
        players: &[Value],
        observed_at: i64,
        watched_from_start: bool,
    ) -> Vec<(String, String)> {
        let match_id = match_id.trim().to_ascii_lowercase();
        if match_id.is_empty() {
            return Vec::new();
        }
        if self.match_id != match_id {
            self.match_id = match_id;
            self.locks.clear();
            self.events.clear();
            self.first_seen_at = observed_at;
            self.watched_from_start = watched_from_start;
        }
        // Riot sends the lock state, never the lock time. A lock is timed from
        // the first sight of this agent select, and only when ValoUtils was
        // watching as it began; otherwise it may have happened any time before.
        let after_ms = self
            .watched_from_start
            .then(|| (observed_at - self.first_seen_at).max(0));

        let mut observed = Vec::new();
        for player in players {
            // Pregame roster assembly normalizes our team to "Ally".
            // Filter before recording so log entries and the UI count agree.
            if player.get("TeamID").and_then(Value::as_str) != Some("Ally") {
                continue;
            }
            if !player
                .get("CharacterSelectionState")
                .and_then(Value::as_str)
                .is_some_and(|state| state.eq_ignore_ascii_case("locked"))
            {
                continue;
            }
            let puuid = raw_puuid(player).trim().to_ascii_lowercase();
            let agent = player
                .get("CharacterID")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            if puuid.is_empty()
                || agent.is_empty()
                || agent == "00000000-0000-0000-0000-000000000000"
            {
                continue;
            }
            let lock = (puuid, agent);
            if self.locks.insert(lock.clone()) {
                self.events.push(json!({
                    "id": format!("{}:{}:{}", self.match_id, lock.0, lock.1),
                    "kind": "agent-lock",
                    "observedAt": observed_at,
                    "playerId": lock.0,
                    "agentId": lock.1,
                    // Ms after agent select began, or null when ValoUtils
                    // wasn't watching from the start ("before you looked").
                    "afterMs": after_ms,
                    "fast": after_ms.is_some_and(|ms| ms <= FAST_LOCK_MS),
                }));
                observed.push(lock);
            }
        }
        observed
    }

    fn events_for(&self, match_id: Option<&str>) -> Vec<Value> {
        if match_id.is_some_and(|id| id.trim().eq_ignore_ascii_case(&self.match_id)) {
            self.events.clone()
        } else {
            Vec::new()
        }
    }
}

/// The renderer polls every ~5s. Current match fields are rebuilt each time,
/// while PD-backed enrichment and same-roster party continuity are retained here.
pub struct LiveCache {
    refresh: AsyncMutex<()>,
    /// Bumped at the start of every fetch so a slower rank-fill task cannot
    /// publish over a newer match.
    refresh_generation: Mutex<u64>,
    agent_locks: Mutex<AgentLockTracker>,
    enrichment: Mutex<HashMap<String, CachedEnrichment>>,
    continuity_roster: Mutex<Option<String>>,
    continuity_labels: Mutex<HashMap<String, String>>,
    /// Last roster that resolved, for callers that cannot wait for a cold one.
    /// A first pregame fetch does a name and MMR lookup for all ten players and
    /// routinely outruns the bot's template budget; without this the message
    /// rendered every variable as N/A.
    last_snapshot: Mutex<Option<(Instant, Value)>>,
    /// Coregame rosters and loadouts, keyed by match id.
    match_documents: DocumentCache,
    /// Party lookups, reused only while a match is running.
    party_documents: DocumentCache,
    /// Last pregame player document, reused until the heartbeat asks again.
    pregame_player: Mutex<Option<(Instant, Value)>>,
    /// Last pregame match document. Shorter than the player heartbeat because
    /// agents lock while the match id stays the same.
    pregame_match: Mutex<Option<(Instant, String, Value)>>,
}

impl Default for LiveCache {
    fn default() -> Self {
        Self {
            refresh: AsyncMutex::default(),
            refresh_generation: Mutex::new(0),
            agent_locks: Mutex::default(),
            enrichment: Mutex::default(),
            continuity_roster: Mutex::default(),
            continuity_labels: Mutex::default(),
            last_snapshot: Mutex::default(),
            match_documents: DocumentCache::new(MATCH_DOCUMENT_TTL),
            party_documents: DocumentCache::new(PARTY_DOCUMENT_TTL),
            pregame_player: Mutex::default(),
            pregame_match: Mutex::default(),
        }
    }
}

/// Whether a stored pregame player document is still the one to trust.
fn pregame_player_is_fresh(stored_at: Instant, now: Instant) -> bool {
    now.duration_since(stored_at) < PREGAME_PLAYER_HEARTBEAT
}

/// Whether a stored pregame match document still covers this match id.
fn pregame_match_is_fresh(stored_at: Instant, stored_match_id: &str, match_id: &str, now: Instant) -> bool {
    stored_match_id.eq_ignore_ascii_case(match_id)
        && now.duration_since(stored_at) < PREGAME_MATCH_TTL
}

/// How long a stored roster still describes the match you are in.
pub(crate) const SNAPSHOT_FALLBACK_TTL: Duration = Duration::from_secs(90);

impl LiveCache {
    fn bump_refresh_generation(&self) -> u64 {
        let mut generation = self.refresh_generation.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *generation += 1;
        *generation
    }

    fn current_refresh_generation(&self) -> u64 {
        *self.refresh_generation.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn store_snapshot(&self, payload: &Value, now: Instant) {
        *self.last_snapshot.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((now, payload.clone()));
    }

    pub(crate) fn recent_snapshot_at(&self, now: Instant) -> Option<Value> {
        let guard = self.last_snapshot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (stored_at, payload) = guard.as_ref()?;
        (now.duration_since(*stored_at) < SNAPSHOT_FALLBACK_TTL).then(|| payload.clone())
    }

    pub(crate) fn recent_snapshot(&self) -> Option<Value> {
        self.recent_snapshot_at(Instant::now())
    }

    /// The last snapshot, taken moments ago, was the party screen: ValoUtils
    /// was watching when a match was found, so agent select is seen as it starts.
    fn was_on_party_screen(&self, now: Instant) -> bool {
        let guard = self.last_snapshot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.as_ref().is_some_and(|(stored_at, payload)| {
            now.duration_since(*stored_at) <= PARTY_TO_PREGAME_WINDOW
                && payload.get("state").and_then(Value::as_str) == Some(LiveState::Party.as_str())
        })
    }
}

#[derive(Clone)]
pub struct LiveStatsCache {
    values: Arc<Mutex<HashMap<String, Value>>>,
    permits: Arc<Semaphore>,
}

impl Default for LiveStatsCache {
    fn default() -> Self {
        Self {
            values: Arc::new(Mutex::new(HashMap::new())),
            permits: Arc::new(Semaphore::new(3)),
        }
    }
}

impl LiveStatsCache {
    /// Recent form already computed for a player in this queue, without asking
    /// Riot. Of several stored match windows, the one covering most matches wins.
    pub(crate) fn cached(&self, puuid: &str, queue_id: &str) -> Option<Value> {
        let prefix = format!("{}:{}:", puuid.to_lowercase(), queue_id.to_lowercase());
        self.values
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|(key, _)| key.starts_with(&prefix))
            .max_by_key(|(_, stats)| stats["matches"].as_u64().unwrap_or_default())
            .map(|(_, stats)| stats.clone())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum LiveState {
    CoreGame,
    PreGame,
    Party,
    Idle,
}

impl LiveState {
    fn as_str(&self) -> &'static str {
        match self {
            LiveState::CoreGame => "coregame",
            LiveState::PreGame => "pregame",
            LiveState::Party => "party",
            LiveState::Idle => "idle",
        }
    }
}

fn assemble_live_payload(
    state: LiveState,
    public_roster_key: &str,
    match_context: Value,
    players: &[Value],
    events: Vec<Value>,
    warning: Option<&str>,
    retry_in_seconds: Option<u64>,
) -> Value {
    json!({
        "success": true,
        "state": state.as_str(),
        "rosterKey": public_roster_key,
        "match": match_context,
        "teams": summarize_teams(players),
        "players": players,
        "events": events,
        "warning": warning,
        "retryInSeconds": retry_in_seconds
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds one roster row from many independent lookups; a struct would only rename them"
)]
fn finish_live_snapshot(
    cache: &LiveCache,
    state: LiveState,
    match_id: Option<&str>,
    party_id: Option<&str>,
    roster_key: &str,
    party_membership: &str,
    match_context: &Value,
    mut players: Vec<Value>,
    party_labels: &HashMap<String, String>,
    premade: &HashSet<String>,
    warning: Option<&str>,
    retry_in_seconds: Option<u64>,
) -> Value {
    apply_party_labels(&mut players, party_labels);
    apply_party_membership(&mut players, premade);
    let (_, public_roster_key) =
        live_roster_keys(state, match_id, party_id, roster_key, party_membership);
    let events = cache.agent_locks.lock().unwrap_or_else(std::sync::PoisonError::into_inner).events_for(match_id);
    let payload = assemble_live_payload(
        state,
        &public_roster_key,
        match_context.clone(),
        &players,
        events,
        warning,
        retry_in_seconds,
    );
    cache.store_snapshot(&payload, Instant::now());
    payload
}

fn live_roster_keys(
    state: LiveState,
    match_id: Option<&str>,
    party_id: Option<&str>,
    roster: &str,
    party_membership: &str,
) -> (String, String) {
    let cache_key = format!(
        "{}:{}:{}:{}",
        state.as_str(),
        match_id.or(party_id).unwrap_or(""),
        roster,
        party_membership
    );
    let public_key = format!(
        "{}:{}:{}:{}",
        state.as_str(),
        match_id.unwrap_or(""),
        roster,
        party_membership
    );
    (cache_key, public_key)
}

/// Settings can hide the enemy team during agent select. Hidden enemies are
/// dropped before enrichment, so their names, ranks and stats are never fetched.
fn pregame_enemies_hidden(state: LiveState, config: &ConfigStore) -> bool {
    state == LiveState::PreGame && config.get("showPregameEnemies") == Some(json!(false))
}

fn drop_hidden_enemies(players: Vec<Value>, hidden: bool) -> Vec<Value> {
    if !hidden {
        return players;
    }
    players.into_iter().filter(|player| !is_enemy(player)).collect()
}

fn extract_match_context(state: LiveState, source: &Value, match_id: Option<&str>) -> Value {
    let string = |pointers: &[&str]| {
        pointers
            .iter()
            .find_map(|pointer| source.pointer(pointer).and_then(Value::as_str))
    };
    let mut context = json!({
        "id": match_id,
        "mapId": string(&["/MapID", "/MapId", "/CustomGameData/Settings/Map"]),
        "modeId": string(&["/ModeID", "/ModeId", "/GameMode", "/Mode", "/CustomGameData/Settings/Mode"]),
        "queueId": string(&["/QueueID", "/QueueId", "/MatchmakingData/QueueID"]).unwrap_or_default(),
        "server": string(&["/GamePodID", "/GamePodId", "/gamePodId"]).unwrap_or_default(),
        "phase": state.as_str(),
        // The party is searching (or a match was just found). Changes here are
        // what tell the renderer to stop backing off its lobby polls.
        "inQueue": state == LiveState::Party
            && string(&["/State"]).is_some_and(|party_state| {
                party_state.eq_ignore_ascii_case("MATCHMAKING")
                    || party_state.eq_ignore_ascii_case("MATCHMADE_GAME_STARTING")
            }),
    });
    // Agent select only: when its countdown ends (Unix ms, stamped at fetch)
    // and how many of the enemy team have locked (Riot hides which agents).
    if state == LiveState::PreGame {
        for (key, field) in [
            ("phaseEndsAt", "_phaseEndsAtMs"),
            ("enemyLockCount", "EnemyTeamLockCount"),
            ("enemyTeamSize", "EnemyTeamSize"),
        ] {
            if let Some(value) = source.get(field).filter(|value| value.is_number()) {
                context[key] = value.clone();
            }
        }
    }
    context
}

fn summarize_teams(players: &[Value]) -> Vec<Value> {
    let mut teams: HashMap<String, (u64, u64)> = HashMap::new();
    for player in players {
        let Some(team) = player.get("teamId").and_then(Value::as_str) else {
            continue;
        };
        let tier = player
            .get("currentTier")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let entry = teams.entry(team.to_string()).or_default();
        if tier > 0 {
            entry.0 += tier;
            entry.1 += 1;
        }
    }

    let mut output: Vec<Value> = teams
        .into_iter()
        .map(|(id, (sum, count))| {
            json!({
                "id": id,
                "averageTier": if count > 0 { Some(sum as f64 / count as f64) } else { None },
                "ratedPlayers": count,
            })
        })
        .collect();
    output.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    output
}

fn select_match_ids_for_queue(history: &Value, queue_id: &str, limit: usize) -> Vec<String> {
    if queue_id.is_empty() || queue_id.eq_ignore_ascii_case("custom") {
        return Vec::new();
    }
    history
        .get("History")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|entry| {
            entry
                .get("QueueID")
                .and_then(Value::as_str)
                .is_some_and(|queue| queue.eq_ignore_ascii_case(queue_id))
        })
        .filter_map(|entry| {
            entry
                .get("MatchID")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
        .take(limit)
        .collect()
}

fn player_damage_total(puuid: &str, details: &Value) -> u64 {
    let Some(rounds) = details.get("roundResults").and_then(Value::as_array) else {
        return 0;
    };
    let mut total = 0u64;
    for round in rounds {
        let Some(player_stats) = round.get("playerStats").and_then(Value::as_array) else {
            continue;
        };
        for stat in player_stats {
            let subject = stat
                .get("subject")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !subject.eq_ignore_ascii_case(puuid) {
                continue;
            }
            for hit in stat
                .get("damage")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                total += hit.get("damage").and_then(Value::as_u64).unwrap_or(0);
            }
        }
    }
    total
}

fn find_match_player<'a>(puuid: &str, details: &'a Value) -> Option<&'a Value> {
    details.get("players")?.as_array()?.iter().find(|player| {
        player
            .get("subject")
            .and_then(Value::as_str)
            .is_some_and(|subject| subject.eq_ignore_ascii_case(puuid))
    })
}

fn normalize_recent_match(puuid: &str, details: &Value) -> Option<Value> {
    let player = find_match_player(puuid, details)?;
    let stats = player.get("stats").unwrap_or(&Value::Null);
    let number = |key: &str| stats.get(key).and_then(Value::as_u64).unwrap_or(0);
    let team_id = player.get("teamId").and_then(Value::as_str);
    let teams = details.get("teams").and_then(Value::as_array);
    let ally = teams
        .into_iter()
        .flatten()
        .find(|team| team.get("teamId").and_then(Value::as_str) == team_id);
    let enemy = teams.into_iter().flatten().find(|team| {
        team.get("teamId").and_then(Value::as_str).is_some()
            && team.get("teamId").and_then(Value::as_str) != team_id
    });
    let rounds_played = number("roundsPlayed");
    let damage = player_damage_total(puuid, details);

    Some(json!({
        "matchId": details.pointer("/matchInfo/matchId").and_then(Value::as_str).unwrap_or_default(),
        "startMillis": details.pointer("/matchInfo/gameStartMillis").and_then(Value::as_u64).unwrap_or(0),
        "mapId": details.pointer("/matchInfo/mapId").and_then(Value::as_str).unwrap_or_default(),
        "agentId": player.get("characterId").and_then(Value::as_str).unwrap_or_default(),
        "won": ally.and_then(|team| team.get("won")).and_then(Value::as_bool).unwrap_or(false),
        "allyRounds": ally.and_then(|team| team.get("roundsWon")).and_then(Value::as_u64).unwrap_or(0),
        "enemyRounds": enemy.and_then(|team| team.get("roundsWon")).and_then(Value::as_u64).unwrap_or(0),
        "kills": number("kills"),
        "deaths": number("deaths"),
        "assists": number("assists"),
        "acs": number("score") as f64 / rounds_played.max(1) as f64,
        "dpr": damage as f64 / rounds_played.max(1) as f64,
    }))
}

fn json_i64(value: Option<&Value>) -> i64 {
    value
        .and_then(|value| value.as_i64().or_else(|| value.as_u64().map(|n| n as i64)))
        .unwrap_or(0)
}

fn rr_by_match_id(updates: Option<&Value>) -> HashMap<String, i64> {
    updates
        .and_then(|value| value.get("Matches"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let match_id = entry.get("MatchID").and_then(Value::as_str)?;
            if match_id.is_empty() {
                return None;
            }
            Some((
                match_id.to_string(),
                json_i64(entry.get("RankedRatingEarned")),
            ))
        })
        .collect()
}

fn compute_streak(history: &[Value], rr_by_match: &HashMap<String, i64>) -> Value {
    if history.is_empty() {
        return json!({ "kind": Value::Null, "matches": 0, "rr": 0 });
    }
    let mut ordered = history.to_vec();
    ordered.sort_by(|a, b| {
        b.get("startMillis")
            .and_then(Value::as_u64)
            .cmp(&a.get("startMillis").and_then(Value::as_u64))
    });
    let winning = ordered[0]
        .get("won")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut matches = 0u64;
    let mut rr = 0i64;
    for summary in &ordered {
        if summary.get("won").and_then(Value::as_bool).unwrap_or(false) != winning {
            break;
        }
        matches += 1;
        if let Some(match_id) = summary.get("matchId").and_then(Value::as_str) {
            rr += rr_by_match.get(match_id).copied().unwrap_or(0);
        }
    }
    json!({
        "kind": if winning { "win" } else { "lose" },
        "matches": matches,
        "rr": rr,
    })
}

fn aggregate_recent_stats(puuid: &str, matches: &[Value]) -> Result<Value, String> {
    aggregate_recent_stats_with_rr(puuid, matches, &HashMap::new())
}

fn attach_rank_shields(stats: &mut Value, updates: Option<&Value>) {
    let latest = updates
        .and_then(|value| value.get("Matches"))
        .and_then(Value::as_array)
        .and_then(|rows| rows.first());
    let tier = latest
        .and_then(|row| row.get("TierAfterUpdate"))
        .and_then(|value| {
            value
                .as_i64()
                .or_else(|| value.as_u64().map(|number| number as i64))
        })
        .unwrap_or(0);
    let season_id = latest
        .and_then(|row| row.get("SeasonID"))
        .and_then(Value::as_str);
    let shields = updates.and_then(|value| remaining_rank_shields(tier, season_id, value));

    if let Some(object) = stats.as_object_mut() {
        object.insert(
            "rankShields".into(),
            shields.map_or(Value::Null, Value::from),
        );
    }
}

fn aggregate_recent_stats_with_rr(
    puuid: &str,
    matches: &[Value],
    rr_by_match: &HashMap<String, i64>,
) -> Result<Value, String> {
    let mut analyzed = 0u64;
    let mut wins = 0u64;
    let mut kills = 0u64;
    let mut deaths = 0u64;
    let mut assists = 0u64;
    let mut score = 0u64;
    let mut rounds = 0u64;
    let mut damage = 0u64;
    let mut history = Vec::new();

    for details in matches {
        let Some(player) = find_match_player(puuid, details) else {
            continue;
        };
        let Some(summary) = normalize_recent_match(puuid, details) else {
            continue;
        };
        let stats = player.get("stats").unwrap_or(&Value::Null);
        let number = |key: &str| stats.get(key).and_then(Value::as_u64).unwrap_or(0);
        let team_id = player.get("teamId").and_then(Value::as_str);

        analyzed += 1;
        kills += number("kills");
        deaths += number("deaths");
        assists += number("assists");
        score += number("score");
        rounds += number("roundsPlayed");
        damage += player_damage_total(puuid, details);
        history.push(summary);
        if team_id.is_some_and(|team_id| {
            details
                .get("teams")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|team| {
                    team.get("teamId").and_then(Value::as_str) == Some(team_id)
                        && team.get("won").and_then(Value::as_bool).unwrap_or(false)
                })
        }) {
            wins += 1;
        }
    }

    if analyzed == 0 {
        return Err("No recent competitive match data was available for this player.".into());
    }

    Ok(json!({
        "matches": analyzed,
        "kills": kills,
        "deaths": deaths,
        "assists": assists,
        "wins": wins,
        "kd": kills as f64 / deaths.max(1) as f64,
        "winRate": wins as f64 * 100.0 / analyzed as f64,
        "acs": score as f64 / rounds.max(1) as f64,
        "dpr": damage as f64 / rounds.max(1) as f64,
        "history": history,
        "streak": compute_streak(&history, rr_by_match),
    }))
}

fn is_not_found(error: &str) -> bool {
    error.contains("404")
}

/// The pregame player document, from cache when the heartbeat has not elapsed.
///
/// A 404 clears the cache: you left agent select. A throttle keeps the last
/// document so the roster can stay up, and reports the refusal so the caller
/// can say when the next read is worth trying.
async fn fresh_pregame_player(
    api: &RiotApiClient,
    puuid: &str,
    cache: &LiveCache,
) -> Result<Option<Value>, String> {
    let now = Instant::now();
    if let Some((stored_at, document)) = cache.pregame_player.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
        if pregame_player_is_fresh(stored_at, now) {
            return Ok(Some(document));
        }
    }

    match safe_get_player(|| api.pregame_get_player(puuid)).await {
        Ok(Some(document)) => {
            if document.get("MatchID").and_then(Value::as_str).is_some() {
                *cache.pregame_player.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((now, document.clone()));
            }
            Ok(Some(document))
        }
        Ok(None) => {
            *cache.pregame_player.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            *cache.pregame_match.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            Ok(None)
        }
        Err(error) if rate_gate::is_rate_limited_error(&error) => {
            if let Some((_, document)) = cache.pregame_player.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
                return Ok(Some(document));
            }
            Err(RATE_LIMITED_ERROR.to_string())
        }
        Err(error) => Err(error),
    }
}

/// Riot gives agent select's time left as of the request; a cached copy would
/// drift, so the end time (Unix ms) is worked out once, at fetch.
fn stamp_phase_end(document: &mut Value, fetched_at_ms: i64) {
    let remaining_ns = document
        .get("PhaseTimeRemainingNS")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if remaining_ns > 0 && document.is_object() {
        document["_phaseEndsAtMs"] = json!(fetched_at_ms + remaining_ns / 1_000_000);
    }
}

/// The pregame match document, reused inside its TTL for this match id.
///
/// A throttle serves the last copy of this match. A failed fetch is not stored.
async fn fresh_pregame_match(
    api: &RiotApiClient,
    cache: &LiveCache,
    match_id: &str,
) -> Result<Value, String> {
    let now = Instant::now();
    if let Some((stored_at, stored_id, document)) = cache.pregame_match.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
        if pregame_match_is_fresh(stored_at, &stored_id, match_id, now) {
            return Ok(document);
        }
    }

    match api.pregame_get_match(match_id).await {
        Ok(mut document) => {
            stamp_phase_end(&mut document, chrono_millis());
            *cache.pregame_match.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                Some((now, match_id.to_string(), document.clone()));
            Ok(document)
        }
        Err(error) if rate_gate::is_rate_limited_error(&error) => {
            if let Some((_, stored_id, document)) = cache.pregame_match.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
                if stored_id.eq_ignore_ascii_case(match_id) {
                    return Ok(document);
                }
            }
            Err(RATE_LIMITED_ERROR.to_string())
        }
        Err(error) => Err(error),
    }
}

async fn safe_get_player<F, Fut>(f: F) -> Result<Option<Value>, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    match f().await {
        Ok(v) => Ok(Some(v)),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

fn non_negative(value: Option<&Value>) -> i64 {
    value.and_then(Value::as_i64).unwrap_or(0).max(0)
}

pub(crate) fn extract_competitive_seasons(mmr: Option<&Value>) -> (Option<String>, Vec<Value>) {
    let Some(mmr) = mmr else {
        return (None, vec![]);
    };
    let current_season_id = mmr
        .pointer("/LatestCompetitiveUpdate/SeasonID")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let Some(seasonal) = mmr
        .pointer("/QueueSkills/competitive/SeasonalInfoBySeasonID")
        .and_then(Value::as_object)
    else {
        return (current_season_id, vec![]);
    };

    let seasons = seasonal
        .iter()
        .filter(|(season_id, _)| !season_id.is_empty())
        .map(|(season_id, info)| {
            let mut wins_by_tier = serde_json::Map::new();
            if let Some(wins) = info.get("WinsByTier").and_then(Value::as_object) {
                for (tier, count) in wins {
                    let valid_tier = tier
                        .parse::<i64>()
                        .ok()
                        .filter(|tier| (3..=27).contains(tier));
                    let count = non_negative(Some(count));
                    if valid_tier.is_some() && count > 0 {
                        wins_by_tier.insert(tier.clone(), json!(count));
                    }
                }
            }
            json!({
                "seasonId": season_id,
                "tier": non_negative(info.get("CompetitiveTier")),
                "rankedRating": non_negative(info.get("RankedRating")),
                "wins": non_negative(info.get("NumberOfWins")),
                "games": non_negative(info.get("NumberOfGames")),
                "winsByTier": wins_by_tier,
            })
        })
        .collect();
    (current_season_id, seasons)
}

pub(crate) fn extract_rank(mmr: Option<&Value>) -> (i64, i64, i64, Option<String>) {
    let Some(mmr) = mmr else {
        return (0, 0, 0, None);
    };
    let seasonal = mmr
        .pointer("/QueueSkills/competitive/SeasonalInfoBySeasonID")
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();
    let latest = mmr.get("LatestCompetitiveUpdate");

    let mut current_tier = latest
        .and_then(|l| l.get("TierAfterUpdate"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let mut current_rr = latest
        .and_then(|l| l.get("RankedRatingAfterUpdate"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);

    let mut peak_tier = 0i64;
    let mut peak_season_id: Option<String> = None;
    let has_latest = latest.is_some();

    for (season_id, info) in seasonal.iter() {
        let win_tiers: Vec<i64> = info
            .get("WinsByTier")
            .and_then(|v| v.as_object())
            .map(|obj| obj.keys().filter_map(|k| k.parse::<i64>().ok()).collect())
            .unwrap_or_default();
        let competitive_tier = info
            .get("CompetitiveTier")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let season_peak = competitive_tier.max(win_tiers.into_iter().max().unwrap_or(0));
        if season_peak > peak_tier {
            peak_tier = season_peak;
            peak_season_id = Some(season_id.clone());
        }
        if !has_latest && competitive_tier > 0 && current_tier == 0 {
            current_tier = competitive_tier;
            current_rr = info
                .get("RankedRating")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
        }
    }

    (current_tier, current_rr, peak_tier, peak_season_id)
}

fn extract_weapon(items: &Value, weapon_id: &str) -> Option<Value> {
    let sockets = items.get(weapon_id)?.get("Sockets")?;
    Some(json!({
        "skinId": sockets.pointer(&format!("/{SOCKET_SKIN}/Item/ID")),
        "levelId": sockets.pointer(&format!("/{SOCKET_SKIN_LEVEL}/Item/ID")),
        "chromaId": sockets.pointer(&format!("/{SOCKET_SKIN_CHROMA}/Item/ID")),
    }))
}

fn build_loadout(items: Option<&Value>) -> Value {
    let empty = Value::Null;
    let items = items.unwrap_or(&empty);
    // Skin per weapon UUID for every gun (MCP "who has which skin"); the page
    // itself shows the three above.
    let weapons: serde_json::Map<String, Value> = items
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(weapon, item)| {
            let skin = item.pointer(&format!("/Sockets/{SOCKET_SKIN}/Item/ID"))?.as_str()?;
            Some((weapon.to_ascii_lowercase(), json!(skin.to_ascii_lowercase())))
        })
        .collect();
    json!({
        "vandal": extract_weapon(items, WEAPON_VANDAL),
        "phantom": extract_weapon(items, WEAPON_PHANTOM),
        "knife": extract_weapon(items, WEAPON_KNIFE),
        "weapons": weapons,
    })
}

/// subject -> loadout, plus positional fallback for entries with no `Subject`.
struct LoadoutMap {
    by_subject: HashMap<String, Value>,
    by_index: Vec<Value>,
}

fn build_loadout_map(loadouts: &Value) -> LoadoutMap {
    let mut by_subject = HashMap::new();
    let mut by_index = Vec::new();
    for entry in loadouts
        .get("Loadouts")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        // coregame nests the real loadout under `.Loadout`; pregame is flatter.
        let inner = entry.get("Loadout").unwrap_or(entry);
        let loadout = build_loadout(inner.get("Items"));
        by_index.push(loadout.clone());
        if let Some(subject) = inner
            .get("Subject")
            .or_else(|| entry.get("Subject"))
            .and_then(|v| v.as_str())
        {
            by_subject.insert(subject.to_string(), loadout);
        }
    }
    LoadoutMap {
        by_subject,
        by_index,
    }
}

fn normalize_raw_players(state: LiveState, source: &Value) -> Vec<Value> {
    match state {
        LiveState::CoreGame => source
            .get("Players")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default(),
        LiveState::PreGame => {
            let tag = |players: Option<&Vec<Value>>, team: &str| -> Vec<Value> {
                players
                    .into_iter()
                    .flatten()
                    .map(|p| {
                        let mut p = p.clone();
                        p["TeamID"] = json!(team);
                        p
                    })
                    .collect()
            };
            let mut all = tag(
                source
                    .pointer("/AllyTeam/Players")
                    .and_then(|v| v.as_array()),
                "Ally",
            );
            all.extend(tag(
                source
                    .pointer("/EnemyTeam/Players")
                    .and_then(|v| v.as_array()),
                "Enemy",
            ));
            all
        }
        LiveState::Party => source
            .get("Members")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default(),
        LiveState::Idle => Vec::new(),
    }
}

fn raw_puuid(p: &Value) -> String {
    p.get("Subject")
        .or_else(|| p.get("PUUID"))
        .or_else(|| p.get("puuid"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string()
}

/// Decode a VALORANT presence `private` blob (base64 JSON) and pull out the
/// player's party id, tolerating the newer `partyPresenceData` nesting.
fn decode_presence_party(private: &str) -> Option<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(private)
        .ok()?;
    let json: Value = serde_json::from_slice(&bytes).ok()?;
    json.pointer("/partyPresenceData/partyId")
        .or_else(|| json.get("partyId"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

async fn build_presence_party_map(riot: &RiotState) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(presences) = client::get_presences(riot).await {
        for p in presences {
            let puuid = p
                .get("puuid")
                .or_else(|| p.get("PUUID"))
                .and_then(|v| v.as_str());
            let party_id = p
                .get("private")
                .and_then(|v| v.as_str())
                .and_then(decode_presence_party);
            if let (Some(puuid), Some(party_id)) = (puuid, party_id) {
                map.insert(puuid.to_string(), party_id);
            }
        }
    }
    map
}

/// Party members first, then everyone else, keeping the original order inside
/// each group. Self is already in the party roster. A cold name or rank fetch
/// then spends the PD budget on the people you queued with before the rest of
/// the match.
fn party_members_first(puuids: &[String], premade: &HashSet<String>) -> Vec<String> {
    let premade: HashSet<String> = premade
        .iter()
        .map(|puuid| puuid.to_ascii_lowercase())
        .collect();
    let mut members = Vec::new();
    let mut others = Vec::new();
    for puuid in puuids {
        if premade.contains(&puuid.to_ascii_lowercase()) {
            members.push(puuid.clone());
        } else {
            others.push(puuid.clone());
        }
    }
    members.extend(others);
    members
}

fn names_to_refresh(
    refresh_puuids: &[String],
    enrichments: &HashMap<String, CachedEnrichment>,
) -> Vec<String> {
    refresh_puuids
        .iter()
        .filter(|puuid| {
            enrichments
                .get(&puuid.to_ascii_lowercase())
                .map(|entry| entry.game_name.is_empty())
                .unwrap_or(true)
        })
        .cloned()
        .collect()
}

fn players_from_raw(
    raw_players: &[Value],
    enrichments: &HashMap<String, CachedEnrichment>,
    loadout_map: Option<&LoadoutMap>,
    self_puuid: &str,
) -> Vec<Value> {
    raw_players
        .iter()
        .enumerate()
        .map(|(index, raw)| {
            let puuid = raw_puuid(raw);
            let enrichment = enrichments.get(&puuid.to_ascii_lowercase());
            let mmr = enrichment.and_then(|entry| entry.mmr.as_ref());
            let (current_tier, current_rr, peak_tier, peak_season_id) = extract_rank(mmr);
            let (current_season_id, competitive_seasons) = extract_competitive_seasons(mmr);
            let (game_name, tag_line) = enrichment
                .map(|entry| (entry.game_name.clone(), entry.tag_line.clone()))
                .unwrap_or_default();
            let identity = raw.get("PlayerIdentity").cloned().unwrap_or(json!({}));

            let loadout = loadout_map.and_then(|lm| {
                lm.by_subject.get(&puuid).cloned().or_else(|| {
                    // Positional fallback is only safe when this subject is absent
                    // from the map; never assign another player's loadout to a
                    // Pregame stub that already has a PUUID.
                    if lm.by_subject.is_empty() {
                        lm.by_index.get(index).cloned()
                    } else {
                        None
                    }
                })
            });

            let hide_level = identity
                .get("HideAccountLevel")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let character_id = raw
                .get("CharacterID")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(Value::from)
                .unwrap_or(Value::Null);

            json!({
                "puuid": puuid,
                "gameName": game_name,
                "tagLine": tag_line,
                "teamId": raw.get("TeamID"),
                // Agent select: "locked", "selected" (hovering) or "" (nothing picked).
                "selection": raw.get("CharacterSelectionState").and_then(Value::as_str).map(str::to_ascii_lowercase),
                "characterId": character_id,
                "cardId": identity.get("PlayerCardID"),
                "level": if hide_level { Value::Null } else { identity.get("AccountLevel").cloned().unwrap_or(Value::Null) },
                "currentTier": current_tier,
                "currentRR": current_rr,
                "peakTier": peak_tier,
                "peakSeasonId": peak_season_id,
                "currentSeasonId": current_season_id,
                "competitiveSeasons": competitive_seasons,
                "party": Value::Null,
                "isSelf": puuid.eq_ignore_ascii_case(self_puuid),
                "incognito": identity.get("Incognito").and_then(|v| v.as_bool()).unwrap_or(false),
                "inMyParty": puuid.eq_ignore_ascii_case(self_puuid),
                "loadout": loadout,
            })
        })
        .collect()
}

/// Whether any player on this roster still lacks a name or rank. A PD cooldown
/// only matters to Live Game while that is true: once everything has loaded,
/// the hold belongs to other screens and must not flag this one.
fn roster_missing_enrichment(cache: &LiveCache, raw_players: &[Value]) -> bool {
    let stored = cache.enrichment.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    raw_players
        .iter()
        .map(raw_puuid)
        .filter(|puuid| !puuid.is_empty())
        .any(|puuid| {
            !stored
                .get(&puuid.to_ascii_lowercase())
                .is_some_and(|entry| entry.complete)
        })
}

/// The `rateLimited` warning for a snapshot: a refusal during this refresh, or
/// a cooldown that is still keeping names or ranks off the screen.
fn live_rate_warning(
    enrichment_rate_limited: bool,
    cooldown_active: bool,
    missing_enrichment: bool,
) -> Option<&'static str> {
    (enrichment_rate_limited || (cooldown_active && missing_enrichment)).then_some(RATE_LIMITED_ERROR)
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper over independent lookups; a parameter struct would only rename them"
)]
async fn enrich_players(
    api: &RiotApiClient,
    raw_players: &[Value],
    loadout_map: Option<&LoadoutMap>,
    cache: &LiveCache,
    pd_cache: &LivePartyHistoryCache,
    fetch_names: bool,
    fetch_mmr: bool,
    premade: &HashSet<String>,
) -> (Vec<Value>, bool) {
    let puuids: Vec<String> = party_members_first(
        &raw_players
            .iter()
            .map(raw_puuid)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>(),
        premade,
    );

    let now = Instant::now();
    let mut enrichments = HashMap::new();
    let mut refresh_puuids = Vec::new();
    {
        let stored = cache.enrichment.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for puuid in &puuids {
            let normalized = puuid.to_ascii_lowercase();
            if let Some(entry) = stored.get(&normalized).cloned() {
                if enrichment_is_fresh(entry.inserted_at, entry.complete, now) {
                    enrichments.insert(normalized, entry);
                    continue;
                }
                enrichments.insert(normalized, entry);
            }
            refresh_puuids.push(puuid.clone());
        }
    }

    if !fetch_names && !fetch_mmr {
        return (
            players_from_raw(raw_players, &enrichments, loadout_map, &api.puuid),
            false,
        );
    }

    if !refresh_puuids.is_empty() {
        log::debug!(
            "live: enriching {} of {} players ({} served from cache)",
            refresh_puuids.len(),
            puuids.len(),
            puuids.len().saturating_sub(refresh_puuids.len())
        );
    }
    let mut rate_limited = false;
    let name_puuids = if fetch_names {
        party_members_first(&names_to_refresh(&refresh_puuids, &enrichments), premade)
    } else {
        Vec::new()
    };
    let names_result = if name_puuids.is_empty() {
        Ok(Value::Array(vec![]))
    } else {
        run_live_pd(pd_cache, api.get_names(&name_puuids)).await
    };
    if names_result
        .as_ref()
        .err()
        .is_some_and(|error| error == RATE_LIMITED_ERROR)
    {
        rate_limited = true;
    }
    let names_res = names_result.unwrap_or(Value::Array(vec![]));
    let mut refreshed_names: HashMap<String, (String, String)> = HashMap::new();
    for n in names_res.as_array().into_iter().flatten() {
        if let Some(subject) = n.get("Subject").and_then(|v| v.as_str()) {
            let game_name = n
                .get("GameName")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            // An empty GameName is Riot declining to answer, not an answer.
            // Recording it marked the entry `complete`, which made it cache as
            // fresh and stopped the retry — a pregame enemy that resolved on
            // the next poll stayed "Hidden Player" for the whole TTL instead.
            if game_name.is_empty() {
                continue;
            }
            refreshed_names.insert(
                subject.to_ascii_lowercase(),
                (
                    game_name,
                    n.get("TagLine")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string(),
                ),
            );
        }
    }

    for puuid in refresh_puuids {
        if fetch_mmr && rate_limited {
            break;
        }
        let normalized = puuid.to_ascii_lowercase();
        let previous = enrichments.get(&normalized).cloned();
        let refreshed_name = refreshed_names.get(&normalized).cloned();
        let name = refreshed_name
            .clone()
            .or_else(|| {
                previous
                    .as_ref()
                    .map(|entry| (entry.game_name.clone(), entry.tag_line.clone()))
            })
            .unwrap_or_default();
        let refreshed_mmr = if fetch_mmr && !mmr_is_fresh(previous.as_ref(), now) {
            let mmr_result = run_live_pd(pd_cache, api.get_mmr(&puuid)).await;
            if mmr_result
                .as_ref()
                .err()
                .is_some_and(|error| error == RATE_LIMITED_ERROR)
            {
                rate_limited = true;
            }
            mmr_result.ok()
        } else {
            None
        };
        let mmr = refreshed_mmr
            .clone()
            .or_else(|| previous.as_ref().and_then(|entry| entry.mmr.clone()));
        if previous.is_some() || !name.0.is_empty() || mmr.is_some() {
            let inserted_at = enrichment_refresh_timestamp(
                previous.as_ref().map(|entry| entry.inserted_at),
                refreshed_name.is_some(),
                refreshed_mmr.is_some(),
                now,
            );
            let complete = enrichment_is_complete(&name.0, mmr.as_ref());
            let mmr_at = if refreshed_mmr.is_some() {
                Some(now)
            } else {
                previous.as_ref().and_then(|entry| entry.mmr_at)
            };
            let entry = CachedEnrichment {
                game_name: name.0,
                tag_line: name.1,
                mmr,
                inserted_at,
                complete,
                mmr_at,
            };
            cache
                .enrichment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(normalized.clone(), entry.clone());
            enrichments.insert(normalized, entry);
        }
    }

    (
        players_from_raw(raw_players, &enrichments, loadout_map, &api.puuid),
        rate_limited,
    )
}

/// Flag the players you are actually queued with.
///
/// `premade` is Riot's own party roster (`/parties/v1/parties/<id>` Members),
/// not the anonymous party *inference* — the inference can group strangers, and
/// this flag unmasks names, so it must come from the authoritative source only.
fn apply_party_membership(players: &mut [Value], premade: &HashSet<String>) {
    let premade: HashSet<String> = premade
        .iter()
        .map(|puuid| puuid.to_ascii_lowercase())
        .collect();
    for player in players {
        let puuid = raw_puuid(player).to_ascii_lowercase();
        let is_self = player
            .get("isSelf")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        player["inMyParty"] = Value::Bool(is_self || premade.contains(&puuid));
    }
}

fn apply_party_labels(players: &mut [Value], labels: &HashMap<String, String>) {
    for player in players {
        let puuid = raw_puuid(player).to_ascii_lowercase();
        player["party"] = labels
            .get(&puuid)
            .cloned()
            .map(Value::String)
            .unwrap_or(Value::Null);
    }
}

struct DetectedState {
    state: LiveState,
    match_id: Option<String>,
    party_id: Option<String>,
    match_data: Option<Value>,
    loadouts: Option<Value>,
    premade: Vec<String>,
}

struct PartySnapshot {
    party_id: Option<String>,
    party: Option<Value>,
    premade: Vec<String>,
}

/// The caller's party, and the roster that decides who counts as a premade.
///
/// `in_match` reuses a recent answer: once a match is running the party behind
/// it is settled, so these two lookups do not belong on the 5s poll path. In
/// the lobby they are the live thing being watched, and are always re-asked.
async fn fetch_party(
    api: &RiotApiClient,
    puuid: &str,
    cache: &LiveCache,
    in_match: bool,
) -> Result<PartySnapshot, String> {
    let player = cached_document(
        &cache.party_documents,
        &format!("player:{puuid}"),
        in_match,
        || async {
            safe_get_player(|| api.party_get_by_player(puuid))
                .await
                .map(|player| player.unwrap_or(Value::Null))
        },
    )
    .await?;

    let Some(party_id) = player
        .get("CurrentPartyID")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Ok(PartySnapshot {
            party_id: None,
            party: None,
            premade: Vec::new(),
        });
    };

    let party_key = format!("party:{party_id}");
    let mut party = in_match
        .then(|| cache.party_documents.get(&party_key))
        .flatten();
    if party.is_none() {
        // A lookup that failed is deliberately not stored: caching it would
        // leave the roster without its premades for the whole of the TTL.
        party = api.party_get(&party_id).await.ok();
        if let Some(document) = party.as_ref() {
            cache.party_documents.put(&party_key, document.clone());
        }
    }
    let premade = party
        .as_ref()
        .and_then(|party| party.get("Members"))
        .and_then(|members| members.as_array())
        .into_iter()
        .flatten()
        .filter_map(|member| {
            member
                .get("Subject")
                .and_then(|subject| subject.as_str())
                .map(|subject| subject.to_string())
        })
        .collect();

    Ok(PartySnapshot {
        party_id: Some(party_id),
        party,
        premade,
    })
}

/// There is no match to ask for loadouts in the lobby, so each member's
/// equipped guns come from personalization instead. A failed lookup (Riot may
/// refuse another player's loadout) is stored as null so it is not retried on
/// every poll.
async fn lobby_loadouts(api: &RiotApiClient, cache: &LiveCache, members: &[String]) -> Value {
    let mut entries = Vec::new();
    let mut lookups = tokio::task::JoinSet::new();
    for member in members {
        let key = format!("lobby-loadout:{}", member.to_ascii_lowercase());
        if let Some(document) = cache.party_documents.get(&key) {
            entries.push(document);
            continue;
        }
        let api = api.clone();
        let member = member.clone();
        lookups.spawn(async move {
            let document = match api.get_player_loadout(&member).await {
                Ok(document) => personalization_to_loadout(&member, &document),
                Err(error) => {
                    log::debug!("live: lobby loadout for {member} failed: {error}");
                    Value::Null
                }
            };
            (key, document)
        });
    }
    while let Some(Ok((key, document))) = lookups.join_next().await {
        cache.party_documents.put(&key, document.clone());
        entries.push(document);
    }
    entries.retain(|entry| !entry.is_null());
    json!({ "Loadouts": entries })
}

/// Reshape a personalization `Guns` list into the socketed `Items` form that
/// match loadouts use, so `build_loadout_map` reads both.
fn personalization_to_loadout(subject: &str, document: &Value) -> Value {
    let mut items = Map::new();
    for gun in document
        .get("Guns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(weapon_id) = gun.get("ID").and_then(Value::as_str) else {
            continue;
        };
        let socket = |field: &str| json!({ "Item": { "ID": gun.get(field).cloned().unwrap_or(Value::Null) } });
        items.insert(
            weapon_id.to_ascii_lowercase(),
            json!({
                "Sockets": {
                    SOCKET_SKIN: socket("SkinID"),
                    SOCKET_SKIN_LEVEL: socket("SkinLevelID"),
                    SOCKET_SKIN_CHROMA: socket("ChromaID"),
                }
            }),
        );
    }
    json!({ "Subject": subject, "Items": items })
}

async fn detect_state(
    api: &RiotApiClient,
    puuid: &str,
    cache: &LiveCache,
) -> Result<DetectedState, String> {
    // 1. Live core game. Neither the roster nor the loadouts can change under
    //    the same match id, so only "am I still in it" is asked every poll.
    if let Some(core_p) = safe_get_player(|| api.coregame_get_player(puuid)).await? {
        if let Some(match_id) = core_p.get("MatchID").and_then(|v| v.as_str()) {
            let loadouts = begin_loadouts(
                &cache.match_documents,
                format!("coregame-loadouts:{match_id}"),
                {
                    let api = api.clone();
                    let match_id = match_id.to_string();
                    async move { api.coregame_get_loadouts(&match_id).await }
                },
            );
            let match_key = format!("coregame:{match_id}");
            let match_data = cached_document(
                &cache.match_documents,
                &match_key,
                true,
                || api.coregame_get_match(match_id),
            );
            let party = fetch_party(api, puuid, cache, true);
            let (match_data, party, loadouts) = tokio::join!(
                match_data,
                party,
                loadouts.finish(&cache.match_documents, 1),
            );
            let match_data = match_data?;
            let party = party?;
            return Ok(DetectedState {
                state: LiveState::CoreGame,
                match_id: Some(match_id.to_string()),
                party_id: party.party_id,
                match_data: Some(match_data),
                loadouts,
                premade: party.premade,
            });
        }
    }

    // 2. Agent select. The player document only says which match you are in, so
    //    it is reused until a heartbeat. The match document changes as agents
    //    lock, so it is refreshed on a short TTL. Loadouts settle once.
    let pre_p = fresh_pregame_player(api, puuid, cache).await?;
    if let Some(pre_p) = pre_p {
        if let Some(match_id) = pre_p.get("MatchID").and_then(|v| v.as_str()) {
            let loadouts = begin_loadouts(
                &cache.match_documents,
                format!("pregame-loadouts:{match_id}"),
                {
                    let api = api.clone();
                    let match_id = match_id.to_string();
                    async move { api.pregame_get_loadouts(&match_id).await }
                },
            );
            let match_data = fresh_pregame_match(api, cache, match_id).await?;
            // Log immediately on receipt, before loadouts or enrichment can
            // delay the timestamp. Riot exposes the selection state, not the
            // actual lock time; the logger timestamps this first observation.
            let roster = build_pregame_roster(&match_data, None, None, puuid);
            let watched_from_start = cache.was_on_party_screen(Instant::now());
            let locks = cache
                .agent_locks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .observe(match_id, &roster.players, watched_from_start);
            for (player, agent) in locks {
                log::info!("Agent lock observed: match={match_id} player={player} agent={agent}");
            }
            let party = fetch_party(api, puuid, cache, true);
            let (loadouts, party) = tokio::join!(
                loadouts.finish(
                    &cache.match_documents,
                    pregame_expected_loadouts(&match_data),
                ),
                party,
            );
            let party = party?;
            return Ok(DetectedState {
                state: LiveState::PreGame,
                match_id: Some(match_id.to_string()),
                party_id: party.party_id,
                match_data: Some(match_data),
                loadouts,
                premade: party.premade,
            });
        }
    }

    // 3. Party lobby, or nothing at all.
    let party = fetch_party(api, puuid, cache, false).await?;
    if let (Some(party_id), Some(document)) = (party.party_id, party.party) {
        let loadouts = lobby_loadouts(api, cache, &party.premade).await;
        return Ok(DetectedState {
            state: LiveState::Party,
            match_id: None,
            party_id: Some(party_id),
            match_data: Some(document),
            loadouts: Some(loadouts),
            premade: party.premade,
        });
    }

    Ok(DetectedState {
        state: LiveState::Idle,
        match_id: None,
        party_id: None,
        match_data: None,
        loadouts: None,
        premade: Vec::new(),
    })
}

#[tauri::command]
pub async fn live_game_fetch(
    app: AppHandle,
    riot: State<'_, RiotState>,
    cache: State<'_, LiveCache>,
    party_history_cache: State<'_, LivePartyHistoryCache>,
) -> Result<Value, ()> {
    // Polls and manual refreshes can overlap. Serializing detect prevents an
    // older, slower request from replacing a newer snapshot/cache. Names and
    // ranks continue after this lock is released so loadouts can paint.
    let _refresh_guard = cache.refresh.lock().await;
    let refresh_generation = cache.bump_refresh_generation();
    let api = match api::create_api(&riot).await {
        Ok(api) => api,
        Err(error) => return Ok(json!({ "success": false, "code": error.code(), "error": error })),
    };

    let result = async {
        let detected = detect_state(&api, &api.puuid, &cache).await?;
        if let Some(match_id) = detected.match_id.as_deref() {
            party_history_cache.begin_match(match_id);
        }

        if detected.state == LiveState::Idle {
            let payload = json!({
                "success": true,
                "state": "idle",
                "rosterKey": "idle",
                "match": Value::Null,
                "teams": [],
                "events": [],
                "players": []
            });
            return Ok(payload);
        }

        let match_data = detected.match_data.clone().unwrap_or(Value::Null);
        let enemies_hidden =
            pregame_enemies_hidden(detected.state, app.state::<ConfigStore>().inner());
        let raw_players = if detected.state == LiveState::PreGame {
            drop_hidden_enemies(
                build_pregame_roster(
                    &match_data,
                    detected.loadouts.as_ref(),
                    None,
                    &api.puuid,
                )
                .players,
                enemies_hidden,
            )
        } else {
            normalize_raw_players(detected.state, &match_data)
        };

        let loadout_map = detected.loadouts.as_ref().map(build_loadout_map);
        let premade_set: HashSet<String> = detected.premade.into_iter().collect();
        let roster: Vec<String> = raw_players
            .iter()
            .map(raw_puuid)
            .filter(|s| !s.is_empty())
            .collect();
        let mut sorted_roster = roster.clone();
        sorted_roster.sort_by_key(|puuid| puuid.to_ascii_lowercase());
        let roster_key = sorted_roster.join(",").to_ascii_lowercase();
        let continuity_labels =
            if cache.continuity_roster.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_deref() == Some(roster_key.as_str()) {
                cache.continuity_labels.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
            } else {
                HashMap::new()
            };
        let live_party_resolution = live_party::resolve_live_parties(
            &api,
            &roster,
            &HashMap::new(),
            &premade_set,
            detected.party_id.as_deref(),
            &continuity_labels,
            &party_history_cache,
            false,
        )
        .await;
        // fetch_names: false, fetch_mmr: false — loadouts and cached names so
        // the table can paint without waiting on pd.
        let (players, _) = enrich_players(
            &api,
            &raw_players,
            loadout_map.as_ref(),
            &cache,
            &party_history_cache,
            false,
            false,
            &premade_set,
        )
        .await;
        let retry_in_seconds = party_history_cache.cooldown_seconds().await;
        let warning = live_rate_warning(
            false,
            retry_in_seconds.is_some(),
            roster_missing_enrichment(&cache, &raw_players),
        );
        let mut match_context =
            extract_match_context(detected.state, &match_data, detected.match_id.as_deref());
        if enemies_hidden {
            match_context["enemiesHidden"] = json!(true);
        }
        // Riot's match APIs carry no live score; your own chat presence does
        // (a local Riot Client request, as `/ask` reads it). Capped so it can
        // never hold up the roster.
        if detected.state == LiveState::CoreGame {
            let score = tokio::time::timeout(
                Duration::from_secs(2),
                super::friends::fetch_own_match_score(&riot),
            )
            .await
            .ok()
            .flatten();
            if let Some((ally, enemy)) = score {
                match_context["score"] = json!({ "ally": ally, "enemy": enemy });
            }
        }
        let player_count = players.len();
        let early = finish_live_snapshot(
            &cache,
            detected.state,
            detected.match_id.as_deref(),
            detected.party_id.as_deref(),
            &roster_key,
            &live_party_resolution.partition_key(&roster),
            &match_context,
            players,
            &live_party_resolution.anonymous_labels(&roster),
            &premade_set,
            warning,
            retry_in_seconds,
        );
        log::debug!(
            "live: {} loadout snapshot, {player_count} players",
            detected.state.as_str()
        );

        let app = app.clone();
        let api = api.clone();
        let raw_players = raw_players.clone();
        let match_data = match_data.clone();
        let loadouts = detected.loadouts.clone();
        let premade_set = premade_set.clone();
        let match_context = match_context.clone();
        let state = detected.state;
        let match_id = detected.match_id.clone();
        let party_id = detected.party_id.clone();
        tokio::spawn(async move {
            let cache = app.state::<LiveCache>();
            if cache.current_refresh_generation() != refresh_generation {
                return;
            }
            let riot = app.state::<RiotState>();
            let party_history_cache = app.state::<LivePartyHistoryCache>();
            let chat = if state == LiveState::PreGame {
                match tokio::time::timeout(
                    std::time::Duration::from_millis(800),
                    client::get_pre_game_chat_info(riot.inner()),
                )
                .await
                {
                    Ok(Ok(value)) => Some(value),
                    _ => None,
                }
            } else {
                None
            };
            let raw_players = if state == LiveState::PreGame {
                drop_hidden_enemies(
                    build_pregame_roster(
                        &match_data,
                        loadouts.as_ref(),
                        chat.as_ref(),
                        &api.puuid,
                    )
                    .players,
                    enemies_hidden,
                )
            } else {
                raw_players
            };
            let loadout_map = loadouts.as_ref().map(build_loadout_map);
            let presence_map = build_presence_party_map(riot.inner()).await;
            let roster: Vec<String> = raw_players
                .iter()
                .map(raw_puuid)
                .filter(|s| !s.is_empty())
                .collect();
            let mut sorted_roster = roster.clone();
            sorted_roster.sort_by_key(|puuid| puuid.to_ascii_lowercase());
            let roster_key = sorted_roster.join(",").to_ascii_lowercase();
            let continuity_labels =
                if cache.continuity_roster.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_deref() == Some(roster_key.as_str()) {
                    cache.continuity_labels.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
                } else {
                    continuity_labels
                };
            if cache.current_refresh_generation() != refresh_generation {
                return;
            }
            // fetch_names: true — names after loadouts are on screen.
            let (players, enrichment_rate_limited) = enrich_players(
                &api,
                &raw_players,
                loadout_map.as_ref(),
                cache.inner(),
                party_history_cache.inner(),
                true,
                false,
                &premade_set,
            )
            .await;
            if cache.current_refresh_generation() != refresh_generation {
                return;
            }
            let party_resolution = live_party::resolve_live_parties(
                &api,
                &roster,
                &presence_map,
                &premade_set,
                party_id.as_deref(),
                &continuity_labels,
                party_history_cache.inner(),
                false,
            )
            .await;
            let retry_in_seconds = party_history_cache.cooldown_seconds().await;
            let warning = live_rate_warning(
                enrichment_rate_limited,
                retry_in_seconds.is_some(),
                roster_missing_enrichment(cache.inner(), &raw_players),
            );
            log::debug!(
                "live: {} name snapshot, {} players",
                state.as_str(),
                players.len()
            );
            let payload = finish_live_snapshot(
                cache.inner(),
                state,
                match_id.as_deref(),
                party_id.as_deref(),
                &roster_key,
                &party_resolution.partition_key(&roster),
                &match_context,
                players,
                &party_resolution.anonymous_labels(&roster),
                &premade_set,
                warning,
                retry_in_seconds,
            );
            let _ = app.emit("live-game:fetch", payload);

            if cache.current_refresh_generation() != refresh_generation {
                return;
            }
            // fetch_mmr: true — ranks after names.
            let (players, enrichment_rate_limited) = enrich_players(
                &api,
                &raw_players,
                loadout_map.as_ref(),
                cache.inner(),
                party_history_cache.inner(),
                true,
                true,
                &premade_set,
            )
            .await;
            if cache.current_refresh_generation() != refresh_generation {
                return;
            }
            let party_resolution = live_party::resolve_live_parties(
                &api,
                &roster,
                &presence_map,
                &premade_set,
                party_id.as_deref(),
                &continuity_labels,
                party_history_cache.inner(),
                true,
            )
            .await;
            if cache.current_refresh_generation() != refresh_generation {
                return;
            }
            let party_membership = party_resolution.partition_key(&roster);
            let party_labels = party_resolution.anonymous_labels(&roster);
            *cache.continuity_roster.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(roster_key.clone());
            *cache.continuity_labels.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = party_labels.clone();
            let retry_in_seconds = party_history_cache.cooldown_seconds().await;
            let warning = live_rate_warning(
                enrichment_rate_limited,
                retry_in_seconds.is_some(),
                roster_missing_enrichment(cache.inner(), &raw_players),
            );
            log::debug!(
                "live: {} snapshot, {} players{}",
                state.as_str(),
                players.len(),
                warning.map_or(String::new(), |warning| format!(" ({warning})"))
            );
            let payload = finish_live_snapshot(
                cache.inner(),
                state,
                match_id.as_deref(),
                party_id.as_deref(),
                &roster_key,
                &party_membership,
                &match_context,
                players,
                &party_labels,
                &premade_set,
                warning,
                retry_in_seconds,
            );
            let _ = app.emit("live-game:fetch", payload);
        });

        Ok::<Value, String>(early)
    }
    .await;

    Ok(result.unwrap_or_else(|error| {
        if error == RATE_LIMITED_ERROR {
            if let Some(payload) = rate_limited_snapshot(&cache) {
                return payload;
            }
            return json!({ "success": false, "error": RATE_LIMITED_ERROR });
        }
        json!({ "success": false, "error": PUBLIC_UNAVAILABLE_ERROR })
    }))
}

/// Last good roster, marked throttled, when a fresh pregame read was refused.
///
/// The renderer already keeps a snapshot on a hard error, but this reply is
/// what a cold open and the bot template both read. A missing snapshot still
/// falls through to the hard `rateLimited` error.
fn rate_limited_snapshot(cache: &LiveCache) -> Option<Value> {
    let payload = cache.recent_snapshot()?;
    let mut value = payload;
    if value.get("success").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    if value.get("state").and_then(Value::as_str) == Some("idle") {
        return None;
    }
    value["warning"] = json!(RATE_LIMITED_ERROR);
    value["retryInSeconds"] = json!(PREGAME_MATCH_TTL.as_secs());
    Some(value)
}

async fn fetch_recent_stats(
    api: RiotApiClient,
    puuid: String,
    queue_id: String,
    match_count: usize,
    cache: Arc<Mutex<HashMap<String, Value>>>,
    permits: Arc<Semaphore>,
    pd_cache: LivePartyHistoryCache,
) -> (String, Result<Value, String>) {
    let result = async {
        let _permit = permits
            .acquire_owned()
            .await
            .map_err(|_| "Recent-stat worker pool is unavailable.".to_string())?;
        if queue_id.is_empty() || queue_id.eq_ignore_ascii_case("custom") {
            return Err("Recent stats are unavailable for this game mode.".into());
        }
        let history = if let Some(history) = pd_cache.get_history_document(&puuid) {
            history
        } else {
            let history = run_live_pd(&pd_cache, api.get_match_history(&puuid, 0, 5)).await?;
            pd_cache.put_history_document(&puuid, history.clone());
            history
        };
        let match_ids = select_match_ids_for_queue(&history, &queue_id, match_count);
        if match_ids.is_empty() {
            return Err(format!(
                "No recent {queue_id} matches were found for this player."
            ));
        }

        let cache_key = format!(
            "{}:{}:{}",
            puuid.to_lowercase(),
            queue_id.to_lowercase(),
            match_ids.join(",")
        );
        if let Some(cached) = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&cache_key).cloned() {
            return Ok(cached);
        }

        let competitive_updates =
            match run_live_pd(&pd_cache, api.get_competitive_history(&puuid, 0, 5)).await {
                Ok(value) => Some(value),
                Err(error) if error == RATE_LIMITED_ERROR => return Err(error),
                Err(_) => None,
            };
        let expected_matches = match_ids.len();
        let mut matches = Vec::with_capacity(expected_matches);
        for match_id in match_ids {
            if let Some(details) = pd_cache.get_match(&match_id) {
                matches.push(details);
                continue;
            }
            match run_live_pd(&pd_cache, api.get_match_details(&match_id)).await {
                Ok(details) => {
                    pd_cache.put_match(&match_id, details.clone());
                    matches.push(details);
                }
                Err(error) if error == RATE_LIMITED_ERROR => return Err(error),
                Err(_) => {}
            }
        }
        let mut stats = aggregate_recent_stats_with_rr(
            &puuid,
            &matches,
            &rr_by_match_id(competitive_updates.as_ref()),
        )?;
        attach_rank_shields(&mut stats, competitive_updates.as_ref());
        let normalized_matches = stats["matches"].as_u64().unwrap_or_default() as usize;
        if should_cache_recent_stats(expected_matches, matches.len(), normalized_matches) {
            cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(cache_key, stats.clone());
        }
        Ok(stats)
    }
    .await;
    (puuid, result)
}

pub(crate) async fn template_recent_stats(
    riot: &RiotState,
    cache: &LiveStatsCache,
    pd_cache: &LivePartyHistoryCache,
    puuids: Vec<String>,
    queue_id: String,
    match_count: usize,
    deadline: tokio::time::Instant,
) -> HashMap<String, Value> {
    let Ok(Ok(api)) = tokio::time::timeout_at(deadline, api::create_api(riot)).await else {
        return HashMap::new();
    };
    let mut workers = tokio::task::JoinSet::new();
    for puuid in puuids {
        workers.spawn(fetch_recent_stats(
            api.clone(),
            puuid,
            queue_id.clone(),
            match_count,
            cache.values.clone(),
            cache.permits.clone(),
            pd_cache.clone(),
        ));
    }

    let mut values = HashMap::new();
    loop {
        match tokio::time::timeout_at(deadline, workers.join_next()).await {
            Ok(Some(Ok((puuid, Ok(stats))))) => {
                values.insert(puuid.to_ascii_lowercase(), stats);
            }
            Ok(Some(_)) => continue,
            Ok(None) | Err(_) => break,
        }
    }
    workers.abort_all();
    values
}

fn should_cache_recent_stats(expected: usize, fetched: usize, normalized: usize) -> bool {
    expected > 0 && expected == fetched && expected == normalized
}

/// How many recent matches a player's scout stats average over, by default.
pub(crate) const RECENT_MATCH_COUNT_DEFAULT: u64 = 5;
/// Match history is pulled 5 deep and then filtered to the queue being played.
/// A deeper window costs another match-details request per extra row, per player.
pub(crate) const RECENT_MATCH_COUNT_MAX: u64 = 10;

/// The configured recent-match window, clamped to what the data can support.
pub(crate) fn recent_match_count(config: &ConfigStore) -> usize {
    clamp_recent_match_count(config.get("recentMatchCount"))
}

fn clamp_recent_match_count(value: Option<Value>) -> usize {
    value
        .and_then(|value| value.as_u64())
        .unwrap_or(RECENT_MATCH_COUNT_DEFAULT)
        .clamp(1, RECENT_MATCH_COUNT_MAX) as usize
}

#[tauri::command]
pub async fn live_game_stats(
    args: Vec<Value>,
    app: AppHandle,
    riot: State<'_, RiotState>,
    cache: State<'_, LiveStatsCache>,
    pd_cache: State<'_, LivePartyHistoryCache>,
) -> Result<Value, ()> {
    use tauri::Emitter;

    let roster_key = args
        .first()
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let attempt_id = args.get(2).and_then(Value::as_u64).unwrap_or_default();
    let queue_id = args
        .get(3)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let players: Vec<String> = args
        .get(1)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|value| {
            value
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
        .collect();
    if roster_key.is_empty() || players.is_empty() {
        return Ok(json!({ "success": true, "rosterKey": roster_key, "attemptId": attempt_id, "count": 0 }));
    }

    let api = match api::create_api(&riot).await {
        Ok(api) => api,
        Err(_) => {
            return Ok(json!({
                "success": false,
                "rosterKey": roster_key,
                "attemptId": attempt_id,
                "error": PUBLIC_UNAVAILABLE_ERROR,
            }))
        }
    };
    let requested = players.len();
    let match_count = recent_match_count(app.state::<ConfigStore>().inner());
    let mut pending = players.into_iter();
    let mut workers = tokio::task::JoinSet::new();
    let shared_cache = cache.values.clone();
    let shared_permits = cache.permits.clone();
    let pd_cache = pd_cache.inner().clone();

    for _ in 0..3 {
        let Some(puuid) = pending.next() else { break };
        workers.spawn(fetch_recent_stats(
            api.clone(),
            puuid,
            queue_id.clone(),
            match_count,
            shared_cache.clone(),
            shared_permits.clone(),
            pd_cache.clone(),
        ));
    }

    let mut stop_for_throttle = false;
    while let Some(joined) = workers.join_next().await {
        if let Ok((puuid, result)) = joined {
            if result
                .as_ref()
                .is_err_and(|error| error == RATE_LIMITED_ERROR)
            {
                stop_for_throttle = true;
            }
            let payload = match result {
                Ok(stats) => json!({
                    "rosterKey": roster_key,
                    "attemptId": attempt_id,
                    "puuid": puuid,
                    "success": true,
                    "stats": stats,
                    "error": Value::Null,
                }),
                Err(error) => json!({
                    "rosterKey": roster_key,
                    "attemptId": attempt_id,
                    "puuid": puuid,
                    "success": false,
                    "stats": Value::Null,
                    "error": error,
                }),
            };
            let _ = app.emit("live-game:player-stats", payload);
        }

        if stop_for_throttle {
            continue;
        }
        if let Some(puuid) = pending.next() {
            workers.spawn(fetch_recent_stats(
                api.clone(),
                puuid,
                queue_id.clone(),
                match_count,
                shared_cache.clone(),
                shared_permits.clone(),
                pd_cache.clone(),
            ));
        }
    }

    Ok(json!({ "success": true, "rosterKey": roster_key, "attemptId": attempt_id, "count": requested }))
}

#[tauri::command]
pub async fn live_game_dump(app: AppHandle, riot: State<'_, RiotState>) -> Result<Value, ()> {
    use tauri_plugin_dialog::DialogExt;

    let api = match api::create_api(&riot).await {
        Ok(api) => api,
        Err(error) => return Ok(json!({ "success": false, "code": error.code(), "error": error })),
    };

    let mut out = Map::new();
    out.insert("puuid".into(), json!(api.puuid));
    out.insert("region".into(), json!(api.region));
    out.insert("clientVersion".into(), json!(api.client_version));

    macro_rules! grab {
        ($label:expr, $fut:expr) => {
            match $fut.await {
                Ok(v) => out.insert($label.into(), v),
                Err(e) => out.insert($label.into(), json!({ "__error": e })),
            }
        };
    }

    grab!("party.getByPlayer", api.party_get_by_player(&api.puuid));
    let party_id = out
        .get("party.getByPlayer")
        .and_then(|v| v.get("CurrentPartyID"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    if let Some(party_id) = &party_id {
        grab!("party.get", api.party_get(party_id));
    }

    let presences_dump = async {
        let presences = client::get_presences(&riot).await?;
        let mapped: Vec<Value> = presences
            .iter()
            .map(|p| {
                json!({
                    "puuid": p.get("puuid").or_else(|| p.get("PUUID")),
                    "gameName": p.get("game_name"),
                    "decodedPartyId": p.get("private").and_then(|v| v.as_str()).and_then(decode_presence_party),
                })
            })
            .collect();
        Ok::<Value, String>(json!(mapped))
    };
    grab!("chat.presences", presences_dump);

    grab!("pregame.getPlayer", api.pregame_get_player(&api.puuid));
    let pre_match_id = out
        .get("pregame.getPlayer")
        .and_then(|v| v.get("MatchID"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    if let Some(match_id) = &pre_match_id {
        grab!("pregame.getMatch", api.pregame_get_match(match_id));
        grab!("pregame.getLoadouts", api.pregame_get_loadouts(match_id));
    }

    grab!("coregame.getPlayer", api.coregame_get_player(&api.puuid));
    let core_match_id = out
        .get("coregame.getPlayer")
        .and_then(|v| v.get("MatchID"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    if let Some(match_id) = &core_match_id {
        grab!("coregame.getMatch", api.coregame_get_match(match_id));
        grab!("coregame.getLoadouts", api.coregame_get_loadouts(match_id));
    }

    if pre_match_id.is_some() {
        let match_data = out.get("pregame.getMatch").cloned().unwrap_or(Value::Null);
        let loadouts = out.get("pregame.getLoadouts").cloned();
        let chat = client::get_pre_game_chat_info(&riot).await.ok();
        let roster =
            build_pregame_roster(&match_data, loadouts.as_ref(), chat.as_ref(), &api.puuid);
        out.insert("pregame.rosterDebug".into(), roster.debug);
    }

    let mut dump = Value::Object(out);
    redact_secrets(&mut dump);
    let json_str = serde_json::to_string_pretty(&dump).unwrap_or_default();
    let file_path = app
        .dialog()
        .file()
        .set_title("Dump live game data")
        .set_file_name(format!("live-dump-{}.json", chrono_millis()))
        .add_filter("JSON", &["json"])
        .blocking_save_file();

    let Some(file_path) = file_path.and_then(|p| p.as_path().map(|p| p.to_path_buf())) else {
        return Ok(json!({ "success": false }));
    };

    if let Err(e) = std::fs::write(&file_path, json_str) {
        return Ok(json!({ "success": false, "error": e.to_string() }));
    }

    use tauri::Emitter;
    let _ = app.emit(
        "alert:info",
        format!("Live dump saved to {}", file_path.to_string_lossy()),
    );
    Ok(json!({ "success": true, "filePath": file_path.to_string_lossy() }))
}

fn chrono_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_locks_only_log_and_count_allies_from_a_mixed_roster() {
        let locked = |subject: &str| {
            json!({
                "Subject": subject,
                "CharacterID": "agent",
                "CharacterSelectionState": "locked",
            })
        };
        let source = json!({
            "AllyTeam": { "TeamID": "Red", "Players": [locked("self"), locked("teammate")] },
            "EnemyTeam": { "TeamID": "Blue", "Players": [locked("enemy")] },
        });
        let mut roster = build_pregame_roster(&source, None, None, "self");
        // A player without a confirmed team must not add an event either.
        roster.players.push(locked("unknown"));
        let mut tracker = AgentLockTracker::default();
        let logged = tracker.observe_at("match", &roster.players, 1_000, false);
        assert_eq!(
            logged,
            vec![
                ("self".into(), "agent".into()),
                ("teammate".into(), "agent".into())
            ]
        );
        let events = tracker.events_for(Some("match"));
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["playerId"], "self");
        assert_eq!(events[1]["playerId"], "teammate");
        assert!(!logged.iter().any(|(id, _)| id == "unknown"));
        assert!(events.iter().all(|event| event["playerId"] != "unknown"));
        assert!(tracker
            .observe_at("match", &roster.players, 5_000, false)
            .is_empty());
        assert_eq!(tracker.events_for(Some("match")), events);
    }

    #[test]
    fn agent_lock_events_keep_first_timestamp_and_stay_with_their_match() {
        let mut tracker = AgentLockTracker::default();
        let players = vec![json!({
            "Subject": "player", "CharacterID": "agent", "CharacterSelectionState": "locked", "TeamID": "Ally"
        })];
        tracker.observe_at("match-1", &players, 1_000, false);
        tracker.observe_at("match-1", &players, 5_000, false);
        let events = tracker.events_for(Some("MATCH-1"));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["observedAt"], 1_000);
        assert_eq!(events[0]["playerId"], "player");
        assert_eq!(events[0]["agentId"], "agent");
        assert_eq!(events[0]["kind"], "agent-lock");
        assert!(tracker.events_for(None).is_empty());
        assert!(tracker.events_for(Some("match-2")).is_empty());

        tracker.observe_at("match-2", &players, 9_000, false);
        let next = tracker.events_for(Some("match-2"));
        assert_eq!(next.len(), 1);
        assert_eq!(next[0]["observedAt"], 9_000);
        assert_ne!(events[0]["id"], next[0]["id"]);
        assert!(tracker.events_for(Some("match-1")).is_empty());
    }

    #[test]
    fn locks_are_timed_from_the_start_only_when_watched_from_it() {
        let ally = |subject: &str, state: &str| {
            json!({ "Subject": subject, "CharacterID": "agent", "CharacterSelectionState": state, "TeamID": "Ally" })
        };
        let mut tracker = AgentLockTracker::default();
        // First sight at 10 s: one ally has already locked (an instalock, as
        // ValoUtils was on the party screen when the match was found).
        tracker.observe_at("m", &[ally("fast", "locked"), ally("slow", "selected")], 10_000, true);
        tracker.observe_at("m", &[ally("fast", "locked"), ally("slow", "locked")], 32_000, true);
        let events = tracker.events_for(Some("m"));
        assert_eq!(events[0]["afterMs"], 0);
        assert_eq!(events[0]["fast"], true);
        assert_eq!(events[1]["afterMs"], 22_000);
        assert_eq!(events[1]["fast"], false);

        // Opened mid-select: no time is guessed, so nothing counts as fast.
        let mut late = AgentLockTracker::default();
        late.observe_at("n", &[ally("someone", "locked")], 50_000, false);
        let events = late.events_for(Some("n"));
        assert!(events[0]["afterMs"].is_null());
        assert_eq!(events[0]["fast"], false);
    }

    #[test]
    fn agent_select_end_is_stamped_at_fetch() {
        let mut document = json!({ "PhaseTimeRemainingNS": 42_500_000_000_i64 });
        stamp_phase_end(&mut document, 1_000_000);
        assert_eq!(document["_phaseEndsAtMs"], 1_042_500);
        let mut over = json!({ "PhaseTimeRemainingNS": 0 });
        stamp_phase_end(&mut over, 1_000_000);
        assert!(over.get("_phaseEndsAtMs").is_none());
    }

    #[test]
    fn agent_locks_are_recorded_once_when_selection_becomes_locked() {
        let mut tracker = AgentLockTracker::default();
        let mut player = json!({
            "Subject": "player-1",
            "CharacterID": "agent-1",
            "CharacterSelectionState": "selected",
            "TeamID": "Ally"
        });
        assert!(tracker
            .observe("match-1", std::slice::from_ref(&player), false)
            .is_empty());

        player["CharacterSelectionState"] = json!("locked");
        assert_eq!(
            tracker.observe("match-1", std::slice::from_ref(&player), false),
            vec![("player-1".to_string(), "agent-1".to_string())]
        );
        assert!(tracker
            .observe("match-1", std::slice::from_ref(&player), false)
            .is_empty());
        // Missing players in a partial response must not make a later poll
        // report the same lock again.
        assert!(tracker.observe("match-1", &[], false).is_empty());
        assert!(tracker.observe("match-1", &[player], false).is_empty());
    }

    #[test]
    fn agent_locks_include_first_observation_and_reset_for_a_new_match() {
        let mut tracker = AgentLockTracker::default();
        let players = vec![
            json!({ "Subject": "one", "CharacterID": "agent", "CharacterSelectionState": "locked", "TeamID": "Ally" }),
            json!({ "Subject": "two", "CharacterID": "agent", "CharacterSelectionState": "locked", "TeamID": "Ally" }),
        ];
        assert_eq!(tracker.observe("match-1", &players, false).len(), 2);
        assert!(tracker.observe("match-1", &players, false).is_empty());
        assert_eq!(tracker.observe("match-2", &players, false).len(), 2);
    }

    #[test]
    fn agent_locks_ignore_incomplete_or_unselected_players() {
        let mut tracker = AgentLockTracker::default();
        let players = vec![
            json!({ "Subject": "stub", "TeamID": "Ally" }),
            json!({ "Subject": "hover", "CharacterID": "agent", "CharacterSelectionState": "selected", "TeamID": "Ally" }),
            json!({ "Subject": "unknown-state", "CharacterID": "agent", "TeamID": "Ally" }),
            json!({ "CharacterID": "agent", "CharacterSelectionState": "locked", "TeamID": "Ally" }),
            json!({ "Subject": "", "CharacterID": "agent", "CharacterSelectionState": "locked", "TeamID": "Ally" }),
            json!({ "Subject": "missing-agent", "CharacterSelectionState": "locked", "TeamID": "Ally" }),
            json!({ "Subject": "empty-agent", "CharacterID": "", "CharacterSelectionState": "locked", "TeamID": "Ally" }),
            json!({ "Subject": "no-agent", "CharacterID": "00000000-0000-0000-0000-000000000000", "CharacterSelectionState": "locked", "TeamID": "Ally" }),
        ];
        assert!(tracker.observe("match-1", &players, false).is_empty());
        let valid = json!({ "Subject": "stub", "CharacterID": "agent", "CharacterSelectionState": "locked", "TeamID": "Ally" });
        assert_eq!(tracker.observe("match-1", &[valid], false).len(), 1);
    }

    #[test]
    fn agent_locks_deduplicate_case_and_detect_a_different_agent() {
        let mut tracker = AgentLockTracker::default();
        let mut player = json!({ "Subject": "PLAYER", "CharacterID": "AGENT", "CharacterSelectionState": "LOCKED", "TeamID": "Ally" });
        assert_eq!(
            tracker
                .observe("MATCH", std::slice::from_ref(&player), false)
                .len(),
            1
        );
        player["Subject"] = json!("player");
        player["CharacterID"] = json!("agent");
        assert!(tracker
            .observe("match", std::slice::from_ref(&player), false)
            .is_empty());
        player["CharacterID"] = json!("another-agent");
        assert_eq!(tracker.observe("match", &[player], false).len(), 1);
    }

    #[test]
    fn match_documents_are_served_until_the_ttl_runs_out() {
        let cache = DocumentCache::new(Duration::from_secs(60));
        let now = Instant::now();
        cache.put_at("coregame:m1", json!({ "Players": [] }), now);

        assert!(cache
            .get_at("coregame:m1", now + Duration::from_secs(59))
            .is_some());
        assert!(cache
            .get_at("coregame:m1", now + Duration::from_secs(61))
            .is_none());
        assert!(cache.get_at("coregame:m2", now).is_none());
    }

    #[test]
    fn party_documents_are_held_for_three_minutes_during_a_match() {
        assert_eq!(PARTY_DOCUMENT_TTL, Duration::from_secs(3 * 60));
        let cache = DocumentCache::new(PARTY_DOCUMENT_TTL);
        let now = Instant::now();
        cache.put_at("party:p1", json!({ "CurrentPartyID": "party" }), now);
        assert!(cache
            .get_at("party:p1", now + Duration::from_secs(179))
            .is_some());
        assert!(cache
            .get_at("party:p1", now + PARTY_DOCUMENT_TTL + Duration::from_secs(1))
            .is_none());
    }

    #[test]
    fn coregame_roster_cache_covers_a_full_match() {
        // The ally team cannot change after agent select; 60s was refetching
        // the same ten players for the rest of the game.
        assert!(MATCH_DOCUMENT_TTL >= Duration::from_secs(30 * 60));
        let cache = DocumentCache::new(MATCH_DOCUMENT_TTL);
        let now = Instant::now();
        cache.put_at("coregame:m1", json!({ "Players": ["ally"] }), now);
        assert!(cache
            .get_at("coregame:m1", now + Duration::from_secs(40 * 60))
            .is_some());
    }

    #[tokio::test]
    async fn a_cached_document_is_only_reused_when_the_caller_allows_it() {
        let cache = DocumentCache::new(Duration::from_secs(60));
        let fetch = |tag: &'static str| move || async move { Ok(json!({ "tag": tag })) };

        let first = cached_document(&cache, "party:p1", true, fetch("first"))
            .await
            .unwrap();
        let reused = cached_document(&cache, "party:p1", true, fetch("second"))
            .await
            .unwrap();
        let refreshed = cached_document(&cache, "party:p1", false, fetch("third"))
            .await
            .unwrap();
        let after_refresh = cached_document(&cache, "party:p1", true, fetch("fourth"))
            .await
            .unwrap();

        assert_eq!(first["tag"], "first");
        assert_eq!(reused["tag"], "first");
        assert_eq!(refreshed["tag"], "third");
        assert_eq!(after_refresh["tag"], "third");
    }

    #[tokio::test]
    async fn incomplete_pregame_loadouts_are_answered_but_never_stored() {
        let cache = DocumentCache::new(Duration::from_secs(60));
        let half = json!({ "Loadouts": [json!({}), json!({}), json!({}), json!({}), json!({})] });
        let full = json!({ "Loadouts": vec![json!({}); 10] });

        let served = cached_loadouts(&cache, "pregame-loadouts:m1", 10, || {
            let half = half.clone();
            async move { Ok(half) }
        })
        .await;

        assert_eq!(loadout_entry_count(&served.unwrap()), 5);
        assert!(cache.get("pregame-loadouts:m1").is_none());

        let served = cached_loadouts(&cache, "pregame-loadouts:m1", 10, || {
            let full = full.clone();
            async move { Ok(full) }
        })
        .await;

        assert_eq!(loadout_entry_count(&served.unwrap()), 10);
        assert_eq!(
            loadout_entry_count(&cache.get("pregame-loadouts:m1").unwrap()),
            10
        );
    }

    #[test]
    fn hidden_pregame_enemies_are_dropped_and_allies_kept() {
        let players = vec![
            json!({ "Subject": "self", "_Side": "ALLY" }),
            json!({ "Subject": "foe", "_Side": "ENEMY" }),
            json!({ "Subject": "other-foe", "TeamID": "Enemy" }),
        ];
        let kept = drop_hidden_enemies(players.clone(), true);
        assert_eq!(kept, vec![players[0].clone()]);
        assert_eq!(drop_hidden_enemies(players.clone(), false), players);
    }

    #[test]
    fn a_hidden_enemy_team_still_expects_a_full_pregame_loadout_set() {
        let hidden =
            json!({ "AllyTeam": { "Players": vec![json!({}); 5] }, "EnemyTeam": Value::Null });
        assert_eq!(pregame_expected_loadouts(&hidden), 10);

        let visible = json!({
            "AllyTeam": { "Players": vec![json!({}); 5] },
            "EnemyTeam": { "Players": vec![json!({}); 4] },
        });
        assert_eq!(pregame_expected_loadouts(&visible), 9);
    }

    #[test]
    fn a_stored_roster_is_served_until_it_goes_stale() {
        // The bot's template falls back to this when a cold pregame fetch
        // outruns its budget, instead of rendering every variable as N/A.
        let cache = LiveCache::default();
        let now = Instant::now();
        assert_eq!(cache.recent_snapshot_at(now), None);

        cache.store_snapshot(&json!({ "success": true }), now);
        assert_eq!(
            cache.recent_snapshot_at(now + Duration::from_secs(30)),
            Some(json!({ "success": true }))
        );
        // Past the TTL it is a different match's roster, so it is withheld.
        assert_eq!(
            cache.recent_snapshot_at(now + SNAPSHOT_FALLBACK_TTL + Duration::from_secs(1)),
            None
        );
    }

    #[test]
    fn a_cooldown_flags_live_game_only_while_something_is_missing() {
        assert_eq!(live_rate_warning(false, true, false), None);
        assert_eq!(live_rate_warning(false, true, true), Some(RATE_LIMITED_ERROR));
        assert_eq!(live_rate_warning(true, false, false), Some(RATE_LIMITED_ERROR));
        assert_eq!(live_rate_warning(false, false, true), None);
    }

    #[test]
    fn lobby_personalization_guns_map_to_weapon_skins() {
        let document = json!({
            "Guns": [
                { "ID": WEAPON_VANDAL.to_ascii_uppercase(), "SkinID": "skin-v", "SkinLevelID": "level-v", "ChromaID": "chroma-v" },
                { "ID": WEAPON_KNIFE, "SkinID": "skin-k", "SkinLevelID": "level-k", "ChromaID": "chroma-k" }
            ]
        });
        let loadouts = json!({ "Loadouts": [personalization_to_loadout("p1", &document)] });
        let loadout = &build_loadout_map(&loadouts).by_subject["p1"];

        assert_eq!(loadout["vandal"]["skinId"], "skin-v");
        assert_eq!(loadout["vandal"]["chromaId"], "chroma-v");
        assert_eq!(loadout["knife"]["levelId"], "level-k");
        assert!(loadout["phantom"].is_null());
    }

    #[test]
    fn loadouts_paint_without_names() {
        let raw = vec![json!({
            "Subject": "player-1",
            "TeamID": "Ally",
            "PlayerIdentity": {}
        })];
        let loadouts = json!({
            "Loadouts": [{
                "Subject": "player-1",
                "Items": {
                    "9c82e19d-4575-0200-1a81-3eacf00cf872": {
                        "Sockets": {
                            "bcef87d6-209b-46c6-8b19-fbe40bd95abc": {
                                "Item": { "ID": "skin-1" }
                            }
                        }
                    }
                }
            }]
        });
        let loadout_map = build_loadout_map(&loadouts);
        let players = players_from_raw(&raw, &HashMap::new(), Some(&loadout_map), "self");

        assert_eq!(players[0]["gameName"], "");
        assert_eq!(players[0]["loadout"]["vandal"]["skinId"], "skin-1");
    }

    #[tokio::test]
    async fn begin_loadouts_serves_cache_without_fetching() {
        let cache = DocumentCache::new(Duration::from_secs(60));
        cache.put(
            "pregame-loadouts:m1",
            json!({ "Loadouts": vec![json!({}); 10] }),
        );

        let served = begin_loadouts(&cache, "pregame-loadouts:m1".into(), async {
            panic!("cached loadouts must not refetch");
            #[allow(unreachable_code)]
            Ok(json!({}))
        })
        .finish(&cache, 10)
        .await;

        assert_eq!(loadout_entry_count(&served.unwrap()), 10);
    }

    #[test]
    fn a_name_only_enrichment_is_enough_to_show_the_roster() {
        let raw = vec![json!({
            "Subject": "player-1",
            "TeamID": "Ally",
            "CharacterID": "agent",
            "PlayerIdentity": {
                "Incognito": false,
                "AccountLevel": 50,
                "HideAccountLevel": false
            }
        })];
        let enrichments = HashMap::from([(
            "player-1".to_string(),
            CachedEnrichment {
                game_name: "Name".into(),
                tag_line: "TAG".into(),
                mmr: None,
                inserted_at: Instant::now(),
                complete: false,
                mmr_at: None,
            },
        )]);

        let players = players_from_raw(&raw, &enrichments, None, "self");

        assert_eq!(players[0]["gameName"], "Name");
        assert_eq!(players[0]["tagLine"], "TAG");
        assert_eq!(players[0]["currentTier"], 0);
        assert_eq!(players[0]["characterId"], "agent");
    }

    #[test]
    fn enrichment_is_complete_once_a_name_and_mmr_are_both_on_file() {
        // Names and ranks are fetched in separate passes. Completeness is
        // about having both, not about fetching both in the same call.
        assert!(!enrichment_is_complete("Name", None));
        assert!(!enrichment_is_complete("", Some(&json!({}))));
        assert!(enrichment_is_complete("Name", Some(&json!({}))));
    }

    #[test]
    fn party_members_are_enriched_before_the_rest_of_the_roster() {
        let premade = HashSet::from(["duo".to_string(), "self".to_string()]);
        let ordered = party_members_first(
            &["enemy".into(), "Duo".into(), "other".into(), "self".into()],
            &premade,
        );
        assert_eq!(
            ordered,
            vec![
                "Duo".to_string(),
                "self".to_string(),
                "enemy".to_string(),
                "other".to_string()
            ]
        );
    }

    #[test]
    fn a_solo_queue_keeps_the_roster_order() {
        let ordered = party_members_first(
            &["a".into(), "b".into()],
            &HashSet::from(["self".to_string()]),
        );
        assert_eq!(ordered, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn a_cached_rank_is_reused_while_the_name_is_still_missing() {
        let now = Instant::now();
        let entry = |mmr: Option<Value>, mmr_at: Option<Instant>| CachedEnrichment {
            game_name: String::new(),
            tag_line: String::new(),
            mmr,
            inserted_at: now,
            complete: false,
            mmr_at,
        };
        // Hidden name, rank already read: the entry is incomplete, but the
        // rank must not be fetched again on the next poll.
        let hidden = entry(Some(json!({})), Some(now));
        assert!(!hidden.complete);
        assert!(mmr_is_fresh(Some(&hidden), now + Duration::from_secs(60)));
        // It is refreshed once it ages out, or when it was never read.
        assert!(!mmr_is_fresh(Some(&hidden), now + ENRICHMENT_TTL));
        assert!(!mmr_is_fresh(Some(&entry(None, Some(now))), now));
        assert!(!mmr_is_fresh(Some(&entry(Some(json!({})), None)), now));
        assert!(!mmr_is_fresh(None, now));
    }

    #[test]
    fn names_already_on_file_are_not_asked_for_again() {
        let mut enrichments = HashMap::new();
        enrichments.insert(
            "known".to_string(),
            CachedEnrichment {
                game_name: "Known".into(),
                tag_line: "TAG".into(),
                mmr: None,
                inserted_at: Instant::now(),
                complete: false,
                mmr_at: None,
            },
        );
        let refresh = vec!["known".to_string(), "missing".to_string()];

        assert_eq!(names_to_refresh(&refresh, &enrichments), vec!["missing"]);
    }

    #[test]
    fn a_known_pregame_player_is_reused_until_the_heartbeat() {
        let now = Instant::now();
        assert!(pregame_player_is_fresh(now, now + Duration::from_secs(179)));
        assert!(!pregame_player_is_fresh(
            now,
            now + PREGAME_PLAYER_HEARTBEAT
        ));
    }

    #[test]
    fn a_pregame_match_document_is_reused_inside_its_ttl_for_the_same_match() {
        let now = Instant::now();
        assert!(pregame_match_is_fresh(now, "match-1", "match-1", now + Duration::from_secs(1)));
        assert!(!pregame_match_is_fresh(
            now,
            "match-1",
            "match-1",
            now + PREGAME_MATCH_TTL
        ));
        assert!(!pregame_match_is_fresh(now, "match-1", "match-2", now));
    }

    #[test]
    fn a_throttled_pregame_fetch_serves_the_last_snapshot_with_retry() {
        let cache = LiveCache::default();
        let payload = assemble_live_payload(
            LiveState::PreGame,
            "pregame:match:p1",
            json!({ "id": "match" }),
            &[json!({ "puuid": "p1" })],
            vec![],
            None,
            None,
        );
        cache.store_snapshot(&payload, Instant::now());

        let served = rate_limited_snapshot(&cache).expect("cached roster");
        let value = served;
        assert_eq!(value["success"], true);
        assert_eq!(value["state"], "pregame");
        assert_eq!(value["warning"], RATE_LIMITED_ERROR);
        assert_eq!(value["retryInSeconds"], PREGAME_MATCH_TTL.as_secs());
        assert_eq!(value["players"][0]["puuid"], "p1");
    }

    #[test]
    fn a_throttled_fetch_without_a_roster_has_nothing_to_serve() {
        let cache = LiveCache::default();
        assert!(rate_limited_snapshot(&cache).is_none());
    }

    #[test]
    fn a_newer_fetch_invalidates_an_in_flight_rank_fill() {
        let cache = LiveCache::default();
        let first = cache.bump_refresh_generation();
        let second = cache.bump_refresh_generation();
        assert_ne!(first, second);
        assert_eq!(cache.current_refresh_generation(), second);
    }

    #[test]
    fn a_partial_live_payload_is_a_successful_snapshot() {
        let payload = assemble_live_payload(
            LiveState::PreGame,
            "pregame:match:p1",
            json!({ "id": "match", "phase": "pregame" }),
            &[json!({ "puuid": "p1", "gameName": "Name" })],
            vec![],
            None,
            None,
        );
        let value = payload;

        assert_eq!(value["success"], true);
        assert_eq!(value["state"], "pregame");
        assert_eq!(value["players"][0]["gameName"], "Name");
        assert_eq!(value["rosterKey"], "pregame:match:p1");
    }

    #[test]
    fn empty_name_service_answers_do_not_count_as_resolved() {
        // Riot returns an empty GameName for some accounts. Treating that as a
        // resolved name marked the enrichment `complete`, which cached it fresh
        // for ENRICHMENT_TTL and stopped the retry, so a pregame enemy whose
        // name would have arrived on the next poll stayed "Hidden Player".
        let now = Instant::now();
        assert!(!enrichment_is_fresh(now, false, now));
        assert!(enrichment_is_fresh(now, true, now));
        // An incomplete entry keeps its original timestamp, so a run of empty
        // answers can never push the TTL forward.
        let earlier = now - Duration::from_secs(60);
        assert_eq!(
            enrichment_refresh_timestamp(Some(earlier), false, true, now),
            earlier
        );
        assert_eq!(
            enrichment_refresh_timestamp(Some(earlier), true, true, now),
            now
        );
    }

    #[test]
    fn party_membership_flags_premades_and_self_only() {
        let mut players = vec![
            json!({ "puuid": "SELF", "isSelf": true }),
            json!({ "puuid": "duo", "isSelf": false }),
            json!({ "puuid": "stranger", "isSelf": false }),
        ];
        // Riot's party roster, cased differently than the match roster.
        let premade = HashSet::from(["Duo".to_string(), "self".to_string()]);
        apply_party_membership(&mut players, &premade);

        assert_eq!(players[0]["inMyParty"], json!(true));
        assert_eq!(players[1]["inMyParty"], json!(true));
        // A stranger stays masked no matter what the party *inference* said.
        assert_eq!(players[2]["inMyParty"], json!(false));
    }

    #[test]
    fn party_membership_keeps_self_flagged_without_a_party() {
        // Solo queue: no party endpoint members, but you still know your own name.
        let mut players = vec![json!({ "puuid": "SELF", "isSelf": true })];
        apply_party_membership(&mut players, &HashSet::new());
        assert_eq!(players[0]["inMyParty"], json!(true));
    }

    #[test]
    fn party_labels_apply_by_puuid_without_exposing_internal_membership() {
        let mut players = vec![
            json!({ "puuid": "P1", "party": null }),
            json!({ "puuid": "p2", "party": null }),
            json!({ "puuid": "p3", "party": null }),
        ];
        let labels = HashMap::from([
            ("p1".to_string(), "Team 1".to_string()),
            ("p2".to_string(), "Team 1".to_string()),
        ]);

        apply_party_labels(&mut players, &labels);

        assert_eq!(players[0]["party"], "Team 1");
        assert_eq!(players[1]["party"], "Team 1");
        assert!(players[2]["party"].is_null());
        assert!(!serde_json::to_string(&players)
            .unwrap()
            .contains("party-id"));
    }

    #[test]
    fn pregame_loadout_party_ids_do_not_enter_the_loadout_map() {
        let loadouts = json!({
            "Loadouts": [
                { "Subject": "p1", "PartyID": "secret-loadout-party", "Items": {} }
            ]
        });
        let loadout_map = build_loadout_map(&loadouts);
        let serialized = serde_json::to_string(&loadout_map.by_subject).unwrap();

        assert!(loadout_map.by_subject.contains_key("p1"));
        assert!(!serialized.contains("secret-loadout-party"));
    }

    #[test]
    fn public_party_roster_key_hides_the_raw_party_id() {
        let (cache_key, public_key) = live_roster_keys(
            LiveState::Party,
            None,
            Some("secret-riot-party-id"),
            "p1,p2",
            "p1,p2",
        );

        assert!(cache_key.contains("secret-riot-party-id"));
        assert!(!public_key.contains("secret-riot-party-id"));
        assert!(public_key.contains("p1,p2"));
    }

    #[test]
    fn extracts_coregame_match_context() {
        let source = json!({
            "MapID": "/Game/Maps/Ascent/Ascent",
            "ModeID": "/Game/GameModes/Bomb/BombGameMode.BombGameMode_C",
            "QueueID": "competitive",
            "GamePodID": "aresriot.aws-ape1-prod.ap-gp-hongkong-1"
        });

        assert_eq!(
            extract_match_context(LiveState::CoreGame, &source, Some("match-1")),
            json!({
                "id": "match-1",
                "mapId": "/Game/Maps/Ascent/Ascent",
                "modeId": "/Game/GameModes/Bomb/BombGameMode.BombGameMode_C",
                "queueId": "competitive",
                "server": "aresriot.aws-ape1-prod.ap-gp-hongkong-1",
                "phase": "coregame",
                "inQueue": false
            })
        );
    }

    #[test]
    fn extracts_party_matchmaking_and_custom_game_context() {
        let source = json!({
            "MatchmakingData": { "QueueID": "competitive" },
            "CustomGameData": { "Settings": {
                "Map": "/Game/Maps/Bonsai/Bonsai",
                "Mode": "/Game/GameModes/Bomb/BombGameMode.BombGameMode_C"
            }}
        });

        assert_eq!(
            extract_match_context(LiveState::Party, &source, None),
            json!({
                "id": null,
                "mapId": "/Game/Maps/Bonsai/Bonsai",
                "modeId": "/Game/GameModes/Bomb/BombGameMode.BombGameMode_C",
                "queueId": "competitive",
                "server": "",
                "phase": "party",
                "inQueue": false
            })
        );
    }

    #[test]
    fn a_searching_party_is_in_queue() {
        let searching = json!({ "State": "MATCHMAKING", "MatchmakingData": { "QueueID": "unrated" } });
        let idle = json!({ "State": "DEFAULT" });

        assert_eq!(extract_match_context(LiveState::Party, &searching, None)["inQueue"], true);
        assert_eq!(extract_match_context(LiveState::Party, &idle, None)["inQueue"], false);
    }

    #[test]
    fn extracts_pregame_mode_field() {
        let source = json!({
            "MapID": "/Game/Maps/Jam/Jam",
            "Mode": "/Game/GameModes/Bomb/BombGameMode.BombGameMode_C"
        });

        let context = extract_match_context(LiveState::PreGame, &source, Some("pregame-1"));
        assert_eq!(
            context["modeId"],
            "/Game/GameModes/Bomb/BombGameMode.BombGameMode_C"
        );
        assert_eq!(context["phase"], "pregame");
    }

    #[test]
    fn summarizes_only_rated_players() {
        let players = vec![
            json!({"teamId":"Blue","currentTier":15}),
            json!({"teamId":"Blue","currentTier":0}),
            json!({"teamId":"Blue","currentTier":17}),
        ];

        assert_eq!(
            summarize_teams(&players),
            vec![json!({"id":"Blue", "averageTier":16.0, "ratedPlayers":2})]
        );
    }

    #[test]
    fn the_recent_match_window_defaults_to_five_and_stays_in_range() {
        assert_eq!(clamp_recent_match_count(None), 5);
        assert_eq!(clamp_recent_match_count(Some(json!(3))), 3);

        // A hand-edited config file must not turn one board into hundreds of
        // match-details requests, or into zero matches and no stats at all.
        assert_eq!(
            clamp_recent_match_count(Some(json!(500))),
            RECENT_MATCH_COUNT_MAX as usize
        );
        assert_eq!(clamp_recent_match_count(Some(json!(0))), 1);
        assert_eq!(clamp_recent_match_count(Some(json!("five"))), 5);
    }

    #[test]
    fn selects_recent_matches_for_active_queue() {
        let history = json!({"History": [
            {"MatchID":"c1","QueueID":"competitive"},
            {"MatchID":"u1","QueueID":"unrated"},
            {"MatchID":"u2","QueueID":"UNRATED"},
            {"MatchID":"u3","QueueID":"unrated"},
            {"MatchID":"u4","QueueID":"unrated"},
            {"MatchID":"u5","QueueID":"unrated"},
            {"MatchID":"u6","QueueID":"unrated"},
            {"MatchID":"c3","QueueID":"competitive"},
            {"MatchID":"custom1","QueueID":"custom"},
            {"MatchID":"","QueueID":"unrated"}
        ]});

        assert_eq!(
            select_match_ids_for_queue(&history, "unrated", 5),
            ["u1", "u2", "u3", "u4", "u5"]
        );
        assert_eq!(
            select_match_ids_for_queue(&history, "competitive", 5),
            ["c1", "c3"]
        );
        assert!(select_match_ids_for_queue(&history, "", 5).is_empty());
        assert!(select_match_ids_for_queue(&history, "custom", 5).is_empty());
    }

    #[test]
    fn aggregates_recent_player_stats() {
        let matches = vec![
            json!({
                "players":[{"subject":"p1","teamId":"Blue","stats":{"kills":20,"deaths":10,"assists":5,"score":4000,"roundsPlayed":20}}],
                "teams":[{"teamId":"Blue","won":true}],
                "roundResults":[{"playerStats":[{"subject":"p1","damage":[{"damage":3010}]}]}]
            }),
            json!({
                "players":[{"subject":"p1","teamId":"Red","stats":{"kills":10,"deaths":10,"assists":7,"score":3000,"roundsPlayed":20}}],
                "teams":[{"teamId":"Red","won":false}],
                "roundResults":[{"playerStats":[{"subject":"p1","damage":[{"damage":2000}]}]}]
            }),
        ];

        let result = aggregate_recent_stats("p1", &matches).unwrap();
        assert_eq!(result["matches"], 2);
        assert_eq!(result["kills"], 30);
        assert_eq!(result["deaths"], 20);
        assert_eq!(result["assists"], 12);
        assert_eq!(result["kd"], 1.5);
        assert_eq!(result["winRate"], 50.0);
        assert_eq!(result["acs"], 175.0);
        assert_eq!(result["dpr"], 125.25);
        assert_eq!(result["streak"]["kind"], "win");
        assert_eq!(result["streak"]["matches"], 1);
    }

    #[test]
    fn attach_rank_shields_enriches_recent_stats() {
        let updates = json!({"Matches": [
            { "SeasonID": "act", "TierBeforeUpdate": 12, "TierAfterUpdate": 12,
              "RankedRatingBeforeUpdate": 0, "RankedRatingAfterUpdate": 0,
              "RankedRatingEarned": -18 },
            { "SeasonID": "act", "TierBeforeUpdate": 11, "TierAfterUpdate": 12,
              "RankedRatingBeforeUpdate": 90, "RankedRatingAfterUpdate": 10,
              "RankedRatingEarned": 20 }
        ]});
        let mut stats = json!({ "matches": 1 });

        attach_rank_shields(&mut stats, Some(&updates));
        assert_eq!(stats["rankShields"], 1);

        attach_rank_shields(&mut stats, None);
        assert_eq!(stats["rankShields"], Value::Null);
    }

    #[test]
    fn counts_consecutive_wins_and_rr_from_newest_match() {
        let history = vec![
            json!({"matchId":"m1","startMillis":300,"won":true}),
            json!({"matchId":"m2","startMillis":200,"won":true}),
            json!({"matchId":"m3","startMillis":100,"won":false}),
        ];
        let mut rr = HashMap::new();
        rr.insert("m1".into(), 18);
        rr.insert("m2".into(), 12);
        rr.insert("m3".into(), -16);
        assert_eq!(
            compute_streak(&history, &rr),
            json!({"kind":"win","matches":2,"rr":30})
        );
    }

    #[test]
    fn counts_a_lose_streak_and_negative_rr() {
        let history = vec![
            json!({"matchId":"m1","startMillis":2,"won":false}),
            json!({"matchId":"m2","startMillis":1,"won":false}),
        ];
        let mut rr = HashMap::new();
        rr.insert("m1".into(), -21);
        rr.insert("m2".into(), -14);
        assert_eq!(
            compute_streak(&history, &rr),
            json!({"kind":"lose","matches":2,"rr":-35})
        );
    }

    #[test]
    fn aggregation_skips_documents_without_the_requested_player() {
        let matches = vec![
            json!({"players": [], "teams": []}),
            json!({
                "players":[{"subject":"p1","teamId":"Blue","stats":{"kills":5,"deaths":0,"assists":2,"score":1000,"roundsPlayed":5}}],
                "teams":[{"teamId":"Blue","won":true}]
            }),
        ];

        let result = aggregate_recent_stats("p1", &matches).unwrap();
        assert_eq!(result["matches"], 1);
        assert_eq!(result["kd"], 5.0);
        assert_eq!(result["winRate"], 100.0);
        assert_eq!(result["acs"], 200.0);
    }

    #[test]
    fn recent_stats_pool_has_three_global_permits() {
        let cache = LiveStatsCache::default();
        assert_eq!(cache.permits.available_permits(), 3);
    }

    #[test]
    fn cached_recent_stats_match_player_and_queue_without_fetching() {
        let cache = LiveStatsCache::default();
        {
            let mut values = cache.values.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            values.insert("p1:competitive:m1,m2".into(), json!({ "matches": 2 }));
            values.insert("p1:competitive:m1,m2,m3".into(), json!({ "matches": 3 }));
            values.insert("p1:unrated:m4".into(), json!({ "matches": 1 }));
            values.insert("p10:competitive:m5".into(), json!({ "matches": 9 }));
        }
        assert_eq!(cache.cached("P1", "Competitive"), Some(json!({ "matches": 3 })));
        assert_eq!(cache.cached("p1", "unrated"), Some(json!({ "matches": 1 })));
        assert_eq!(cache.cached("p2", "competitive"), None);
    }

    #[test]
    fn normalizes_recent_match_summary() {
        let details = json!({
            "matchInfo": {
                "matchId": "m1",
                "gameStartMillis": 1234,
                "mapId": "/Game/Maps/Ascent/Ascent"
            },
            "players": [{
                "subject": "p1",
                "teamId": "Blue",
                "characterId": "agent-1",
                "stats": {"kills":20,"deaths":10,"assists":5,"score":4000,"roundsPlayed":20}
            }],
            "teams": [
                {"teamId":"Blue","won":true,"roundsWon":13},
                {"teamId":"Red","won":false,"roundsWon":9}
            ],
            "roundResults":[{"playerStats":[{"subject":"p1","damage":[{"damage":3010}]}]}]
        });

        assert_eq!(
            normalize_recent_match("p1", &details),
            Some(json!({
                "matchId": "m1",
                "startMillis": 1234,
                "mapId": "/Game/Maps/Ascent/Ascent",
                "agentId": "agent-1",
                "won": true,
                "allyRounds": 13,
                "enemyRounds": 9,
                "kills": 20,
                "deaths": 10,
                "assists": 5,
                "acs": 200.0,
                "dpr": 150.5
            }))
        );
        assert_eq!(normalize_recent_match("missing", &details), None);
    }

    #[test]
    fn aggregate_includes_only_normalized_history() {
        let matches = vec![
            json!({
                "matchInfo":{"matchId":"m1","gameStartMillis":1234,"mapId":"map-1"},
                "players":[{"subject":"p1","teamId":"Blue","characterId":"agent-1","stats":{"kills":5,"deaths":2,"assists":1,"score":1000,"roundsPlayed":5}}],
                "teams":[{"teamId":"Blue","won":true,"roundsWon":5},{"teamId":"Red","won":false,"roundsWon":2}]
            }),
            json!({"matchInfo":{"matchId":"m2"},"players":[],"teams":[]}),
        ];

        let result = aggregate_recent_stats("p1", &matches).unwrap();
        assert_eq!(result["matches"], 1);
        assert_eq!(result["history"].as_array().unwrap().len(), 1);
        assert_eq!(result["history"][0]["matchId"], "m1");
    }

    #[test]
    fn caches_recent_stats_only_when_every_selected_match_was_fetched() {
        assert!(should_cache_recent_stats(5, 5, 5));
        assert!(!should_cache_recent_stats(5, 4, 4));
        assert!(!should_cache_recent_stats(5, 5, 4));
        assert!(!should_cache_recent_stats(1, 0, 0));
    }

    #[test]
    fn normalizes_competitive_seasons_and_current_id() {
        let mmr = json!({
            "LatestCompetitiveUpdate": {"SeasonID": "act-current"},
            "QueueSkills": {"competitive": {"SeasonalInfoBySeasonID": {
                "act-current": {
                    "CompetitiveTier": 22,
                    "RankedRating": 61,
                    "NumberOfWins": 12,
                    "NumberOfGames": 20,
                    "WinsByTier": {"22": 8, "21": 4, "bad": 99, "20": -2}
                }
            }}}
        });

        let (current, seasons) = extract_competitive_seasons(Some(&mmr));
        assert_eq!(current.as_deref(), Some("act-current"));
        assert_eq!(seasons.len(), 1);
        assert_eq!(seasons[0]["seasonId"], "act-current");
        assert_eq!(seasons[0]["tier"], 22);
        assert_eq!(seasons[0]["rankedRating"], 61);
        assert_eq!(seasons[0]["wins"], 12);
        assert_eq!(seasons[0]["games"], 20);
        assert_eq!(seasons[0]["winsByTier"], json!({"21": 4, "22": 8}));
    }

    #[test]
    fn competitive_seasons_tolerate_missing_and_negative_values() {
        assert_eq!(extract_competitive_seasons(None), (None, vec![]));

        let mmr = json!({
            "QueueSkills": {"competitive": {"SeasonalInfoBySeasonID": {
                "act-old": {"CompetitiveTier": -1, "NumberOfWins": null}
            }}}
        });
        let (current, seasons) = extract_competitive_seasons(Some(&mmr));
        assert_eq!(current, None);
        assert_eq!(seasons[0]["tier"], 0);
        assert_eq!(seasons[0]["rankedRating"], 0);
        assert_eq!(seasons[0]["wins"], 0);
        assert_eq!(seasons[0]["games"], 0);
        assert_eq!(seasons[0]["winsByTier"], json!({}));
    }

    #[test]
    fn enrichment_cache_freshness_expires_after_ten_minutes() {
        let inserted_at = std::time::Instant::now();
        assert!(enrichment_is_fresh(
            inserted_at,
            true,
            inserted_at + std::time::Duration::from_secs(599)
        ));
        assert!(!enrichment_is_fresh(
            inserted_at,
            true,
            inserted_at + std::time::Duration::from_secs(600)
        ));
    }

    #[test]
    fn partial_first_enrichment_remains_retryable() {
        let inserted_at = Instant::now();
        assert!(!enrichment_is_fresh(
            inserted_at,
            false,
            inserted_at + Duration::from_secs(1)
        ));
    }

    #[test]
    fn failed_enrichment_refresh_preserves_the_previous_timestamp() {
        let previous = Instant::now();
        let now = previous + Duration::from_secs(601);

        assert_eq!(
            enrichment_refresh_timestamp(Some(previous), true, false, now),
            previous
        );
        assert_eq!(
            enrichment_refresh_timestamp(Some(previous), true, true, now),
            now
        );
    }

    #[tokio::test]
    async fn live_pd_errors_are_bounded_public_codes() {
        let cache = LivePartyHistoryCache::default();
        let raw = r#"{"status":500,"path":"/match-history/v1/history/private-puuid"}"#;
        assert_eq!(
            run_live_pd(&cache, async { Err::<(), _>(raw.to_string()) }).await,
            Err(PUBLIC_UNAVAILABLE_ERROR.to_string())
        );
    }

    #[tokio::test]
    async fn live_pd_requests_have_a_bounded_timeout() {
        let cache = LivePartyHistoryCache::default();
        let result = run_live_pd_with_timeout(
            &cache,
            Duration::from_millis(10),
            std::future::pending::<Result<(), String>>(),
        )
        .await;

        assert_eq!(result, Err(PUBLIC_UNAVAILABLE_ERROR.to_string()));
    }
}
