//! Match history + per-match scoreboards.
//!
//! Two endpoints back this:
//!   * `/match-history/v1/history/<puuid>` — a thin list of
//!     `{MatchID, GameStartTime, QueueID}`, cheap enough to load on open.
//!   * `/match-details/v1/matches/<id>` — the full match. These are **large**
//!     (830 KB+ for a competitive game, most of it `roundResults`), so details
//!     are fetched lazily when a match is expanded, reduced to a scoreboard
//!     here, and cached — the frontend never sees the raw document.

use crate::riot::error::RiotError;
use crate::riot::api::{self, RiotApiClient};
use crate::riot::client::RiotState;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use tauri::State;

/// Normalized details, keyed by `<puuid>:<matchId>`. Matches are immutable once
/// played, so entries never need invalidating — but the reduction bakes in an
/// `isSelf` flag, so a cached match from one account must not be served to
/// another after an account switch.
#[derive(Default)]
pub struct MatchCache(Mutex<HashMap<String, Value>>);

fn cache_key(puuid: &str, match_id: &str) -> String {
    format!("{puuid}:{match_id}")
}

/// Round-by-round timelines (kills, spike events, player positions), keyed by
/// lowercased match id. They are filled whenever a match document is fetched
/// for its scoreboard, so opening a match's rounds usually costs no request.
/// A timeline is far larger than a scoreboard, so only the most recent
/// [`TIMELINE_CACHE_LIMIT`] are kept.
#[derive(Default)]
pub struct MatchTimelineCache(Mutex<(HashMap<String, Value>, VecDeque<String>)>);

const TIMELINE_CACHE_LIMIT: usize = 40;

impl MatchTimelineCache {
    fn get(&self, match_id: &str) -> Option<Value> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0.get(&match_id.to_ascii_lowercase()).cloned()
    }

    fn insert(&self, match_id: &str, timeline: Value) {
        let key = match_id.to_ascii_lowercase();
        let mut guard = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (entries, order) = &mut *guard;
        if entries.insert(key.clone(), timeline).is_none() {
            order.push_back(key);
        }
        while order.len() > TIMELINE_CACHE_LIMIT {
            if let Some(oldest) = order.pop_front() {
                entries.remove(&oldest);
            }
        }
    }
}

/// A scoreboard from memory, else from `matches.db` (read off the async
/// runtime); a database hit is kept in memory for the rest of the run.
async fn cached_match(cache: &MatchCache, puuid: &str, match_id: &str) -> Option<Value> {
    let key = cache_key(puuid, match_id);
    if let Some(hit) = cache.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key).cloned() {
        return Some(hit);
    }
    let (owner, id) = (puuid.to_string(), match_id.to_string());
    let stored = tauri::async_runtime::spawn_blocking(move || crate::match_db::get_match(&owner, &id))
        .await
        .ok()
        .flatten()?;
    cache.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, stored.clone());
    Some(stored)
}

/// Keeps a scoreboard in memory and saves it to `matches.db` in the background.
fn store_match(cache: &MatchCache, puuid: &str, match_id: &str, scoreboard: &Value) {
    cache
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(cache_key(puuid, match_id), scoreboard.clone());
    let (owner, id, value) = (puuid.to_string(), match_id.to_string(), scoreboard.clone());
    tauri::async_runtime::spawn_blocking(move || crate::match_db::put_match(&owner, &id, &value));
}

/// A timeline from memory, else from `matches.db`.
async fn cached_timeline(timelines: &MatchTimelineCache, match_id: &str) -> Option<Value> {
    if let Some(hit) = timelines.get(match_id) {
        return Some(hit);
    }
    let id = match_id.to_string();
    let stored = tauri::async_runtime::spawn_blocking(move || crate::match_db::get_timeline(&id))
        .await
        .ok()
        .flatten()?;
    timelines.insert(match_id, stored.clone());
    Some(stored)
}

/// Keeps a timeline in memory and saves it to `matches.db` in the background.
fn store_timeline(timelines: &MatchTimelineCache, match_id: &str, timeline: Value) {
    timelines.insert(match_id, timeline.clone());
    let id = match_id.to_string();
    tauri::async_runtime::spawn_blocking(move || crate::match_db::put_timeline(&id, &timeline));
}

fn arg(args: &[Value], index: usize) -> Option<String> {
    args.get(index)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

fn arg_u32(args: &[Value], index: usize) -> Option<u32> {
    args.get(index)
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
        .map(|v| v as u32)
}

/// Per-player damage totals, summed across every round.
#[derive(Default, Clone, Copy)]
struct Damage {
    total: u64,
    headshots: u64,
    bodyshots: u64,
    legshots: u64,
}

fn kill_time_millis(kill: &Value) -> Option<u64> {
    kill.get("killTimeSinceRoundStartMillis")
        .or_else(|| kill.get("timeSinceRoundStartMillis"))
        .or_else(|| kill.get("roundTime"))
        .and_then(Value::as_u64)
}

/// Earliest kill each round, counted on the killer.
fn aggregate_first_bloods(round_results: &[Value]) -> HashMap<String, u64> {
    let mut totals: HashMap<String, u64> = HashMap::new();
    for round in round_results {
        let Some(player_stats) = round.get("playerStats").and_then(Value::as_array) else {
            continue;
        };
        let mut first: Option<(u64, String)> = None;
        for stat in player_stats {
            let subject = stat
                .get("subject")
                .and_then(Value::as_str)
                .unwrap_or_default();
            for kill in stat
                .get("kills")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(time) = kill_time_millis(kill) else {
                    continue;
                };
                let killer = kill
                    .get("killer")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .unwrap_or(subject);
                if killer.is_empty() {
                    continue;
                }
                if first.as_ref().is_none_or(|(earliest, _)| time < *earliest) {
                    first = Some((time, killer.to_ascii_lowercase()));
                }
            }
        }
        if let Some((_, killer)) = first {
            *totals.entry(killer).or_insert(0) += 1;
        }
    }
    totals
}

fn aggregate_damage(round_results: &[Value]) -> HashMap<String, Damage> {
    let mut totals: HashMap<String, Damage> = HashMap::new();
    for round in round_results {
        let Some(player_stats) = round.get("playerStats").and_then(|v| v.as_array()) else {
            continue;
        };
        for stat in player_stats {
            let Some(subject) = stat.get("subject").and_then(|v| v.as_str()) else {
                continue;
            };
            let entry = totals.entry(subject.to_string()).or_default();
            for hit in stat
                .get("damage")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
            {
                let num = |key: &str| hit.get(key).and_then(|v| v.as_u64()).unwrap_or(0);
                entry.total += num("damage");
                entry.headshots += num("headshots");
                entry.bodyshots += num("bodyshots");
                entry.legshots += num("legshots");
            }
        }
    }
    totals
}

/// Head-to-head between players, for a player's duel view: per directed pair
/// (`from` → `to`, lowercase PUUIDs) the kills and damage one dealt the other,
/// and each round's opening kill. A few hundred numbers in place of the raw
/// round results, which stay in the backend.
fn aggregate_duels(round_results: &[Value]) -> Value {
    let lower = |value: Option<&Value>| value.and_then(Value::as_str).unwrap_or_default().trim().to_ascii_lowercase();
    // (from, to) -> (kills, damage)
    let mut pairs: BTreeMap<(String, String), (u64, u64)> = BTreeMap::new();
    let mut openings = Vec::new();
    for round in round_results {
        let Some(player_stats) = round.get("playerStats").and_then(Value::as_array) else {
            continue;
        };
        let mut first: Option<(u64, String, String)> = None;
        for stat in player_stats {
            let subject = lower(stat.get("subject"));
            for hit in stat.get("damage").and_then(Value::as_array).into_iter().flatten() {
                let receiver = lower(hit.get("receiver"));
                let amount = hit.get("damage").and_then(Value::as_u64).unwrap_or(0);
                if !subject.is_empty() && !receiver.is_empty() && receiver != subject && amount > 0 {
                    pairs.entry((subject.clone(), receiver)).or_default().1 += amount;
                }
            }
            for kill in stat.get("kills").and_then(Value::as_array).into_iter().flatten() {
                let killer = Some(lower(kill.get("killer"))).filter(|id| !id.is_empty()).unwrap_or_else(|| subject.clone());
                let victim = lower(kill.get("victim"));
                if killer.is_empty() || victim.is_empty() || killer == victim {
                    continue;
                }
                pairs.entry((killer.clone(), victim.clone())).or_default().0 += 1;
                if let Some(time) = kill_time_millis(kill) {
                    if first.as_ref().is_none_or(|(earliest, _, _)| time < *earliest) {
                        first = Some((time, killer, victim));
                    }
                }
            }
        }
        if let Some((_, killer, victim)) = first {
            openings.push(json!({ "killer": killer, "victim": victim }));
        }
    }
    let pairs: Vec<Value> = pairs
        .into_iter()
        .map(|((from, to), (kills, damage))| json!({ "from": from, "to": to, "kills": kills, "damage": damage }))
        .collect();
    json!({ "pairs": pairs, "openings": openings })
}

/// Match details omit `gameName`/`tagLine` for most players, so resolve the
/// blanks in one batched nameservice call rather than showing bare puuids.
async fn resolve_missing_names(
    api: &RiotApiClient,
    players: &[Value],
) -> HashMap<String, (String, String)> {
    let missing: Vec<String> = players
        .iter()
        .filter(|p| {
            p.get("gameName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .is_empty()
        })
        .filter_map(|p| {
            p.get("subject")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .collect();

    let mut names = HashMap::new();
    if missing.is_empty() {
        return names;
    }
    let Ok(resolved) = api.get_names(&missing).await else {
        return names;
    };
    for entry in resolved.as_array().into_iter().flatten() {
        let subject = entry
            .get("Subject")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let game_name = entry
            .get("GameName")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let tag_line = entry
            .get("TagLine")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if !subject.is_empty() {
            names.insert(
                subject.to_string(),
                (game_name.to_string(), tag_line.to_string()),
            );
        }
    }
    names
}

fn reduce_match(
    details: &Value,
    names: &HashMap<String, (String, String)>,
    own_puuid: &str,
) -> Value {
    let info = details.get("matchInfo").cloned().unwrap_or(json!({}));
    let round_results = details
        .get("roundResults")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let damage = aggregate_damage(&round_results);
    let first_bloods = aggregate_first_bloods(&round_results);
    let coach_teams: HashMap<String, String> = details
        .get("coaches")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|coach| {
            let subject = coach.get("subject").and_then(Value::as_str)?.trim();
            let team_id = coach.get("teamId").and_then(Value::as_str)?.trim();
            if subject.is_empty() || team_id.is_empty() {
                return None;
            }
            Some((subject.to_ascii_lowercase(), team_id.to_string()))
        })
        .collect();

    let teams: Vec<Value> = details
        .get("teams")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .map(|team| {
            json!({
                "teamId": team.get("teamId").and_then(|v| v.as_str()).unwrap_or_default(),
                "won": team.get("won").and_then(|v| v.as_bool()).unwrap_or(false),
                "roundsWon": team.get("roundsWon").and_then(|v| v.as_u64()).unwrap_or(0),
                "roundsPlayed": team.get("roundsPlayed").and_then(|v| v.as_u64()).unwrap_or(0),
            })
        })
        .collect();

    let mut players: Vec<Value> = details
        .get("players")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .map(|player| {
            let subject = player.get("subject").and_then(|v| v.as_str()).unwrap_or_default().to_string();
            let coach_team = coach_teams.get(&subject.to_ascii_lowercase());
            let stats = player.get("stats").cloned().unwrap_or(json!({}));
            let stat = |key: &str| stats.get(key).and_then(|v| v.as_u64()).unwrap_or(0);
            // Deathmatch reports roundsPlayed 1; guard anyway so we never divide by zero.
            let rounds = stat("roundsPlayed").max(1);
            let score = stat("score");
            let dmg = damage.get(&subject).copied().unwrap_or_default();
            let shots = dmg.headshots + dmg.bodyshots + dmg.legshots;

            let (game_name, tag_line) = match names.get(&subject) {
                Some((n, t)) => (n.clone(), t.clone()),
                None => (
                    player.get("gameName").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                    player.get("tagLine").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                ),
            };

            json!({
                "subject": subject,
                "gameName": game_name,
                "tagLine": tag_line,
                "teamId": coach_team
                    .map(String::as_str)
                    .unwrap_or_else(|| player.get("teamId").and_then(Value::as_str).unwrap_or_default()),
                "role": if coach_team.is_some() { "coach" } else { "player" },
                "partyId": player.get("partyId").and_then(|v| v.as_str()).unwrap_or_default(),
                "characterId": player.get("characterId").and_then(|v| v.as_str()).unwrap_or_default(),
                "competitiveTier": player.get("competitiveTier").and_then(|v| v.as_u64()).unwrap_or(0),
                "playerCard": player.get("playerCard").and_then(|v| v.as_str()).unwrap_or_default(),
                "accountLevel": player.get("accountLevel").and_then(|v| v.as_u64()).unwrap_or(0),
                "isSelf": !own_puuid.is_empty() && subject.eq_ignore_ascii_case(own_puuid),
                "kills": stat("kills"),
                "deaths": stat("deaths"),
                "assists": stat("assists"),
                "score": score,
                "roundsPlayed": stat("roundsPlayed"),
                // Average Combat Score / Damage Per Round — tracker numbers
                // Riot does not return directly. `adr` is the same integer as
                // `dpr` (older clients still read that field).
                "acs": score / rounds,
                "damage": dmg.total,
                "adr": dmg.total / rounds,
                "dpr": dmg.total / rounds,
                "firstBloods": first_bloods.get(&subject.to_ascii_lowercase()).copied().unwrap_or(0),
                "headshots": dmg.headshots,
                "bodyshots": dmg.bodyshots,
                "legshots": dmg.legshots,
                "headshotPercent": if shots > 0 { (dmg.headshots as f64 / shots as f64) * 100.0 } else { 0.0 },
            })
        })
        .collect();

    // Best players first, which is how every scoreboard in the game is ordered.
    players.sort_by(|a, b| {
        let acs = |v: &Value| v.get("acs").and_then(|v| v.as_u64()).unwrap_or(0);
        acs(b).cmp(&acs(a))
    });

    json!({
        "matchId": info.get("matchId").and_then(|v| v.as_str()).unwrap_or_default(),
        "mapId": info.get("mapId").and_then(|v| v.as_str()).unwrap_or_default(),
        "queueId": info.get("queueID").and_then(|v| v.as_str()).unwrap_or_default(),
        "gameMode": info.get("gameMode").and_then(|v| v.as_str()).unwrap_or_default(),
        "server": info.get("gamePodId").and_then(|v| v.as_str()).unwrap_or_default(),
        "gameVersion": info.get("gameVersion").and_then(|v| v.as_str()).unwrap_or_default(),
        "seasonId": info.get("seasonId").and_then(|v| v.as_str()).unwrap_or_default(),
        "startMillis": info.get("gameStartMillis").and_then(|v| v.as_u64()).unwrap_or(0),
        "lengthMillis": info.get("gameLengthMillis").and_then(|v| v.as_u64()).unwrap_or(0),
        "isRanked": info.get("isRanked").and_then(|v| v.as_bool()).unwrap_or(false),
        "completionState": info.get("completionState").and_then(|v| v.as_str()).unwrap_or_default(),
        "provisioningFlow": info.get("provisioningFlowID").and_then(|v| v.as_str()).unwrap_or_default(),
        "rounds": round_results.len(),
        "teams": teams,
        "players": players,
        "duels": aggregate_duels(&round_results),
    })
}

/// `{x, y}` in game units, or `None` when Riot left the location out.
fn location(value: Option<&Value>) -> Option<Value> {
    let value = value?;
    let x = value.get("x").and_then(Value::as_f64)?;
    let y = value.get("y").and_then(Value::as_f64)?;
    Some(json!({ "x": x, "y": y }))
}

fn lower_id(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// Where every player stood at one moment (a kill, the plant or the defuse).
fn positions(value: Option<&Value>) -> Vec<Value> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let subject = lower_id(entry.get("subject"));
            let point = location(entry.get("location"))?;
            (!subject.is_empty()).then(|| {
                json!({
                    "subject": subject,
                    "x": point["x"],
                    "y": point["y"],
                    "view": entry.get("viewRadians").and_then(Value::as_f64).unwrap_or(0.0),
                })
            })
        })
        .collect()
}

/// A spike plant or defuse, or `None` when it did not happen this round.
fn spike_event(round: &Value, time_key: &str, player_key: &str, at: &str, players_key: &str) -> Option<Value> {
    let player = lower_id(round.get(player_key));
    if player.is_empty() {
        return None;
    }
    Some(json!({
        "time": round.get(time_key).and_then(Value::as_u64).unwrap_or(0),
        "player": player,
        "location": location(round.get(at)),
        "positions": positions(round.get(players_key)),
    }))
}

/// Reduces a match document to what the Rounds view draws: per round, the
/// winner, how it ended, the spike plant/defuse, and every kill in order with
/// the weapon and where each player stood at that moment. Subjects are
/// lowercased; coordinates stay in game units for the frontend to project.
fn reduce_timeline(details: &Value) -> Value {
    let rounds: Vec<Value> = details
        .get("roundResults")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, round)| {
            let mut kills: Vec<Value> = Vec::new();
            for stat in round
                .get("playerStats")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let subject = lower_id(stat.get("subject"));
                for kill in stat.get("kills").and_then(Value::as_array).into_iter().flatten() {
                    let killer = Some(lower_id(kill.get("killer")))
                        .filter(|id| !id.is_empty())
                        .unwrap_or_else(|| subject.clone());
                    let damage = kill.get("finishingDamage");
                    let text = |key: &str| {
                        damage
                            .and_then(|damage| damage.get(key))
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                    };
                    kills.push(json!({
                        "time": kill_time_millis(kill).unwrap_or(0),
                        "killer": killer,
                        "victim": lower_id(kill.get("victim")),
                        "assistants": kill
                            .get("assistants")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .map(|id| lower_id(Some(id)))
                            .filter(|id| !id.is_empty())
                            .collect::<Vec<_>>(),
                        "damageType": text("damageType"),
                        "damageItem": text("damageItem").to_ascii_lowercase(),
                        "secondary": damage
                            .and_then(|damage| damage.get("isSecondaryFireMode"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        "victimLocation": location(kill.get("victimLocation")),
                        "positions": positions(kill.get("playerLocations")),
                    }));
                }
            }
            kills.sort_by_key(|kill| kill["time"].as_u64().unwrap_or(0));
            let text = |key: &str| round.get(key).and_then(Value::as_str).unwrap_or_default();
            json!({
                "round": round.get("roundNum").and_then(Value::as_u64).unwrap_or(index as u64),
                "winningTeam": text("winningTeam"),
                "result": text("roundResult"),
                "resultCode": text("roundResultCode"),
                "plantSite": text("plantSite"),
                "plant": spike_event(round, "plantRoundTime", "bombPlanter", "plantLocation", "plantPlayerLocations"),
                "defuse": spike_event(round, "defuseRoundTime", "bombDefuser", "defuseLocation", "defusePlayerLocations"),
                "kills": kills,
            })
        })
        .collect();

    json!({
        "matchId": details
            .get("matchInfo")
            .and_then(|info| info.get("matchId"))
            .and_then(Value::as_str)
            .unwrap_or_default(),
        "rounds": rounds,
    })
}

#[tauri::command]
pub async fn match_list(args: Vec<Value>, riot: State<'_, RiotState>) -> Result<Value, ()> {
    let start = arg_u32(&args, 0).unwrap_or(0);
    let count = arg_u32(&args, 1).unwrap_or(20).clamp(1, 25);
    // Optional game-mode filter (`competitive`, `deathmatch`, ...); empty = all.
    let queue = arg(&args, 2).map(|queue| queue.trim().to_ascii_lowercase()).filter(|queue| !queue.is_empty());

    let result: Result<Value, RiotError> = async {
        // `with_api` may call this twice (an auth retry), so each call gets its own copy.
        let history = api::with_api(&riot, |api| {
            let queue = queue.clone();
            async move {
                let history = api
                    .get_match_history_in_queue(&api.puuid, start, start + count, queue.as_deref())
                    .await?;
                Ok((history, api.puuid.clone()))
            }
        })
        .await?;
        let (history, puuid) = history;
        let entries: Vec<Value> = history
            .get("History")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .map(|entry| {
                json!({
                    "matchId": entry.get("MatchID").and_then(|v| v.as_str()).unwrap_or_default(),
                    "startMillis": entry.get("GameStartTime").and_then(|v| v.as_u64()).unwrap_or(0),
                    "queueId": entry.get("QueueID").and_then(|v| v.as_str()).unwrap_or_default(),
                })
            })
            .collect();

        Ok(json!({
            "success": true,
            "matches": entries,
            "total": history.get("Total").and_then(|v| v.as_u64()).unwrap_or(0),
            "puuid": puuid,
        }))
    }
    .await;

    Ok(match result {
        Ok(value) => value,
        Err(e) => match super::rate_limited_reply(&e.to_string()).await {
            Some(reply) => reply,
            None => {
                let code = if crate::riot::client::is_login_required_error(&e) {
                    json!("loginRequired")
                } else {
                    json!(e.code())
                };
                json!({ "success": false, "code": code, "error": e })
            }
        },
    })
}

/// Warm several matches at once so a history list can show per-match stats
/// (KDA, headshot rate) without the user expanding every row.
///
/// Each match is emitted on `match:details` the moment it resolves rather than
/// batched into one reply — the documents are large and fetched one at a time,
/// so progressive filling beats a multi-second wait for the whole set.
#[tauri::command]
pub async fn match_summaries(
    args: Vec<Value>,
    app: tauri::AppHandle,
    riot: State<'_, RiotState>,
    cache: State<'_, MatchCache>,
    timelines: State<'_, MatchTimelineCache>,
) -> Result<Value, ()> {
    use tauri::Emitter;

    let ids: Vec<String> = args
        .first()
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    if ids.is_empty() {
        return Ok(json!({ "success": true, "count": 0 }));
    }

    let mut api = match api::create_api(&riot).await {
        Ok(api) => api,
        Err(e) => return Ok(json!({ "success": false, "error": e })),
    };

    let mut delivered = Vec::new();
    for match_id in ids {
        let cached = cached_match(&cache, &api.puuid, &match_id).await;
        let reduced = match cached {
            Some(hit) => hit,
            None => {
                let details = match api.get_match_details(&match_id).await {
                    Ok(details) => details,
                    // The loop can outlive a token, so rebuild the client once
                    // and retry rather than abandoning the rest of the list.
                    Err(e) if api::is_auth_error(&e) => {
                        crate::riot::client::invalidate_tokens(&riot);
                        let Ok(fresh) = api::create_api(&riot).await else {
                            break;
                        };
                        api = fresh;
                        let Ok(details) = api.get_match_details(&match_id).await else {
                            continue;
                        };
                        details
                    }
                    Err(_) => continue,
                };
                let players = details
                    .get("players")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let names = resolve_missing_names(&api, &players).await;
                let reduced = reduce_match(&details, &names, &api.puuid);
                store_timeline(&timelines, &match_id, reduce_timeline(&details));
                store_match(&cache, &api.puuid, &match_id, &reduced);
                reduced
            }
        };
        if app.emit(
            "match:details",
            json!({ "success": true, "match": reduced, "cached": true }),
        ).is_ok() {
            delivered.push(match_id);
        }
    }

    Ok(json!({ "success": true, "count": delivered.len(), "delivered": delivered }))
}

/// One at a time, so History and the background saver never download a match twice.
static SAVING_CHAT_MATCH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Downloads a match with saved chat once and stores all of it: what the History
/// card shows, the scoreboard and the rounds. `None` when its chat isn't saved.
pub async fn save_chat_match(
    riot: &RiotState,
    cache: &MatchCache,
    timelines: &MatchTimelineCache,
    match_id: &str,
) -> Result<Option<crate::match_chat_history::MatchDetails>, RiotError> {
    let _saving = SAVING_CHAT_MATCH.lock().await;
    let result = api::with_api(riot, |api| {
        let match_id = match_id.to_string();
        async move {
            use crate::match_chat_history::{saved_details, DetailsLookup};
            let known = match saved_details(&api.puuid, &match_id)? {
                DetailsLookup::NotSaved => return Ok(None),
                DetailsLookup::Saved(details) => Some(details),
                DetailsLookup::Needed => None,
            };
            if known.is_some() && has_match(&api.puuid, &match_id).await {
                return Ok(known.map(|details| (details, None)));
            }
            let document = api.get_match_details(&match_id).await?;
            let Some(details) = crate::match_chat_history::save_details(&api.puuid, &match_id, &document)? else {
                return Ok(None);
            };
            let players = document.get("players").and_then(Value::as_array).cloned().unwrap_or_default();
            let names = resolve_missing_names(&api, &players).await;
            let scoreboard = reduce_match(&document, &names, &api.puuid);
            Ok(Some((details, Some((api.puuid.clone(), scoreboard, reduce_timeline(&document))))))
        }
    })
    .await?;
    Ok(result.map(|(details, downloaded)| {
        if let Some((owner, scoreboard, timeline)) = downloaded {
            store_timeline(timelines, match_id, timeline);
            store_match(cache, &owner, match_id, &scoreboard);
        }
        details
    }))
}

async fn has_match(owner: &str, match_id: &str) -> bool {
    let (owner, id) = (owner.to_string(), match_id.to_string());
    tauri::async_runtime::spawn_blocking(move || crate::match_db::has_match(&owner, &id)).await.unwrap_or(true)
}

#[tauri::command]
pub async fn match_details(
    args: Vec<Value>,
    riot: State<'_, RiotState>,
    cache: State<'_, MatchCache>,
    timelines: State<'_, MatchTimelineCache>,
) -> Result<Value, ()> {
    let Some(match_id) = arg(&args, 0).filter(|s| !s.trim().is_empty()) else {
        return Ok(json!({ "success": false, "error": "No match id" }));
    };

    // Cheap: tokens are cached, so this doesn't hit the network in the common case.
    let own_puuid = crate::riot::client::get_tokens(&riot, false)
        .await
        .ok()
        .and_then(|t| {
            t.get("subject")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_default();

    // History names the account whose chat it shows, which may be signed out.
    let saved_owner = arg(&args, 1).unwrap_or_default();
    for owner in [&own_puuid, &saved_owner] {
        if let Some(hit) = cached_match(&cache, owner, &match_id).await {
            return Ok(json!({ "success": true, "match": hit, "cached": true }));
        }
    }

    let result: Result<(Value, Value), RiotError> = async {
        let match_id = match_id.clone();
        api::with_api(&riot, move |api| {
            let match_id = match_id.clone();
            async move {
                let details = api.get_match_details(&match_id).await?;
                let players = details
                    .get("players")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let names = resolve_missing_names(&api, &players).await;
                Ok((reduce_match(&details, &names, &api.puuid), reduce_timeline(&details)))
            }
        })
        .await
    }
    .await;

    Ok(match result {
        Ok((reduced, timeline)) => {
            store_timeline(&timelines, &match_id, timeline);
            store_match(&cache, &own_puuid, &match_id, &reduced);
            json!({ "success": true, "match": reduced, "cached": false })
        }
        Err(e) => match super::rate_limited_reply(&e.to_string()).await {
            Some(mut reply) => {
                reply["matchId"] = json!(match_id);
                reply
            }
            None => json!({ "success": false, "matchId": match_id, "code": e.code(), "error": e }),
        },
    })
}

/// The Rounds view for one match. Served from [`MatchTimelineCache`] when the
/// scoreboard fetch already filled it; otherwise the match document is fetched
/// again, since only the reduced scoreboard is kept.
#[tauri::command]
pub async fn match_timeline(
    args: Vec<Value>,
    riot: State<'_, RiotState>,
    timelines: State<'_, MatchTimelineCache>,
) -> Result<Value, ()> {
    let Some(match_id) = arg(&args, 0).filter(|s| !s.trim().is_empty()) else {
        return Ok(json!({ "success": false, "error": "No match id" }));
    };
    if let Some(timeline) = cached_timeline(&timelines, &match_id).await {
        return Ok(json!({ "success": true, "matchId": match_id, "timeline": timeline }));
    }

    let result: Result<Value, RiotError> = {
        let match_id = match_id.clone();
        api::with_api(&riot, move |api| {
            let match_id = match_id.clone();
            async move { Ok(reduce_timeline(&api.get_match_details(&match_id).await?)) }
        })
        .await
    };

    Ok(match result {
        Ok(timeline) => {
            store_timeline(&timelines, &match_id, timeline.clone());
            json!({ "success": true, "matchId": match_id, "timeline": timeline })
        }
        Err(e) => match super::rate_limited_reply(&e.to_string()).await {
            Some(mut reply) => {
                reply["matchId"] = json!(match_id);
                reply
            }
            None => json!({ "success": false, "matchId": match_id, "error": e }),
        },
    })
}

/// Settings -> Advanced -> Match database: path, size and row counts.
#[tauri::command]
pub async fn match_db_status() -> Result<Value, ()> {
    Ok(tauri::async_runtime::spawn_blocking(crate::match_db::status)
        .await
        .unwrap_or_else(|error| json!({ "success": false, "error": error.to_string() })))
}

/// Runs the SQLite integrity check on `matches.db`.
#[tauri::command]
pub async fn match_db_check() -> Result<Value, ()> {
    Ok(tauri::async_runtime::spawn_blocking(crate::match_db::check)
        .await
        .unwrap_or_else(|error| json!({ "success": false, "error": error.to_string() })))
}

/// Optimizes a healthy `matches.db`, or replaces a damaged one with an empty one.
#[tauri::command]
pub async fn match_db_repair(cache: State<'_, MatchCache>) -> Result<Value, ()> {
    let reply = tauri::async_runtime::spawn_blocking(crate::match_db::repair)
        .await
        .unwrap_or_else(|error| json!({ "success": false, "error": error.to_string() }));
    // A rebuilt database starts empty, so memory starts over too.
    if reply.get("action").and_then(Value::as_str) == Some("rebuilt") {
        cache.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    }
    Ok(reply)
}

/// Evicts cached scoreboards where the owning account didn't play from
/// `cache`, and removes their timelines (plus `extra_timeline_ids` removed on
/// disk) from `timelines` unless still referenced by a kept scoreboard.
fn evict_other_players_from_memory(
    cache: &MatchCache,
    timelines: &MatchTimelineCache,
    extra_timeline_ids: &[String],
) {
    let mut evicted_match_ids = HashSet::new();
    let mut kept_match_ids = HashSet::new();
    {
        let mut guard = cache
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.retain(|key, value| {
            let Some((owner, match_id)) = key.split_once(':') else {
                return true;
            };
            if crate::match_db::is_own_match_value(owner, value) {
                kept_match_ids.insert(match_id.to_ascii_lowercase());
                true
            } else {
                evicted_match_ids.insert(match_id.to_ascii_lowercase());
                false
            }
        });
    }
    for id in extra_timeline_ids {
        evicted_match_ids.insert(id.to_ascii_lowercase());
    }
    evicted_match_ids.retain(|id| !kept_match_ids.contains(id));
    if !evicted_match_ids.is_empty() {
        let mut guard = timelines
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (entries, order) = &mut *guard;
        entries.retain(|id, _| !evicted_match_ids.contains(id));
        order.retain(|id| !evicted_match_ids.contains(id));
    }
}

/// Deletes saved matches where the account didn't play (e.g. from viewing
/// other players' profiles), plus their unreferenced timelines, on disk and in
/// memory.
#[tauri::command]
pub async fn match_db_clear_others(
    cache: State<'_, MatchCache>,
    timelines: State<'_, MatchTimelineCache>,
) -> Result<Value, ()> {
    let outcome = tauri::async_runtime::spawn_blocking(crate::match_db::clear_other_players)
        .await
        .unwrap_or_else(|error| crate::match_db::ClearOthersOutcome::error(error.to_string()));
    if outcome.reply.get("success").and_then(Value::as_bool) == Some(true) {
        evict_other_players_from_memory(&cache, &timelines, &outcome.removed_timeline_ids);
    }
    Ok(outcome.reply)
}

/// Deletes every saved match and timeline, on disk and in memory.
#[tauri::command]
pub async fn match_db_clear(
    cache: State<'_, MatchCache>,
    timelines: State<'_, MatchTimelineCache>,
) -> Result<Value, ()> {
    cache.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    {
        let mut guard = timelines.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.0.clear();
        guard.1.clear();
    }
    Ok(tauri::async_runtime::spawn_blocking(crate::match_db::clear)
        .await
        .unwrap_or_else(|error| json!({ "success": false, "error": error.to_string() })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(subject: &str, team_id: &str) -> Value {
        json!({
            "subject": subject,
            "gameName": subject,
            "tagLine": "TEST",
            "teamId": team_id,
            "partyId": "",
            "characterId": "",
            "competitiveTier": 0,
            "playerCard": "",
            "accountLevel": 1,
            "stats": null
        })
    }

    #[test]
    fn assigns_explicit_role_and_coached_team() {
        let details = json!({
            "matchInfo": { "matchId": "custom-1", "provisioningFlowID": "CustomGame" },
            "players": [player("coach-1", "Neutral"), player("player-1", "Red")],
            "coaches": [{ "subject": "COACH-1", "teamId": "Blue" }],
            "teams": [],
            "roundResults": []
        });

        let reduced = reduce_match(&details, &HashMap::new(), "player-1");
        let players = reduced["players"].as_array().unwrap();
        let coach = players
            .iter()
            .find(|value| value["subject"] == "coach-1")
            .unwrap();
        let player = players
            .iter()
            .find(|value| value["subject"] == "player-1")
            .unwrap();

        assert_eq!(coach["role"], "coach");
        assert_eq!(coach["teamId"], "Blue");
        assert_eq!(player["role"], "player");
        assert_eq!(player["teamId"], "Red");
    }

    #[test]
    fn leaves_unmatched_observer_unchanged() {
        let details = json!({
            "matchInfo": { "matchId": "custom-2" },
            "players": [player("observer-1", "Neutral")],
            "teams": [],
            "roundResults": []
        });

        let reduced = reduce_match(&details, &HashMap::new(), "");
        let observer = &reduced["players"][0];
        assert_eq!(observer["role"], "player");
        assert_eq!(observer["teamId"], "Neutral");
    }

    #[test]
    fn duels_count_kills_damage_and_openings_per_pair() {
        let round = |stats: Value| json!({ "playerStats": stats });
        let rounds = vec![
            round(json!([
                { "subject": "Me", "damage": [{ "receiver": "Foe", "damage": 150 }],
                  "kills": [{ "killer": "Me", "victim": "Foe", "killTimeSinceRoundStartMillis": 9000 }] },
                { "subject": "Foe", "damage": [{ "receiver": "Me", "damage": 40 }],
                  "kills": [{ "killer": "Foe", "victim": "Ally", "killTimeSinceRoundStartMillis": 4000 }] },
            ])),
            round(json!([
                { "subject": "Foe", "damage": [{ "receiver": "Me", "damage": 140 }],
                  "kills": [{ "killer": "Foe", "victim": "Me", "killTimeSinceRoundStartMillis": 2000 }] },
            ])),
        ];
        let duels = aggregate_duels(&rounds);
        let pair = |from: &str, to: &str| {
            duels["pairs"].as_array().unwrap().iter().find(|p| p["from"] == from && p["to"] == to).cloned()
        };
        assert_eq!(pair("me", "foe").unwrap(), json!({ "from": "me", "to": "foe", "kills": 1, "damage": 150 }));
        assert_eq!(pair("foe", "me").unwrap(), json!({ "from": "foe", "to": "me", "kills": 1, "damage": 180 }));
        assert_eq!(
            duels["openings"],
            json!([{ "killer": "foe", "victim": "ally" }, { "killer": "foe", "victim": "me" }])
        );
    }

    #[test]
    fn duels_skip_self_damage_and_rounds_without_kills() {
        let rounds = vec![json!({ "playerStats": [
            { "subject": "Me", "damage": [{ "receiver": "Me", "damage": 30 }], "kills": [] }
        ] })];
        assert_eq!(aggregate_duels(&rounds), json!({ "pairs": [], "openings": [] }));
    }

    #[test]
    fn computes_dpr_as_damage_per_round() {
        let details = json!({
            "matchInfo": { "matchId": "comp-1" },
            "players": [{
                "subject": "player-1",
                "gameName": "player-1",
                "tagLine": "TEST",
                "teamId": "Blue",
                "stats": {
                    "kills": 20,
                    "deaths": 13,
                    "assists": 4,
                    "score": 5000,
                    "roundsPlayed": 20
                }
            }],
            "teams": [],
            "roundResults": [{
                "playerStats": [{
                    "subject": "player-1",
                    "damage": [{ "damage": 3010, "headshots": 0, "bodyshots": 0, "legshots": 0 }]
                }]
            }]
        });

        let reduced = reduce_match(&details, &HashMap::new(), "player-1");
        let player = &reduced["players"][0];
        assert_eq!(player["acs"], 250);
        assert_eq!(player["damage"], 3010);
        assert_eq!(player["dpr"], 150);
        assert_eq!(player["adr"], 150);
    }

    #[test]
    fn timeline_orders_kills_and_keeps_positions_and_spike_events() {
        let details = json!({
            "matchInfo": { "matchId": "comp-tl" },
            "roundResults": [{
                "roundNum": 0,
                "winningTeam": "Blue",
                "roundResult": "Bomb defused",
                "roundResultCode": "Defuse",
                "plantSite": "A",
                "plantRoundTime": 50000,
                "bombPlanter": "Player-2",
                "plantLocation": { "x": 10, "y": 20 },
                "plantPlayerLocations": [{ "subject": "Player-2", "viewRadians": 1.5, "location": { "x": 10, "y": 20 } }],
                "defuseRoundTime": 0,
                "bombDefuser": "",
                "playerStats": [
                    {
                        "subject": "Player-1",
                        "kills": [{
                            "roundTime": 70000,
                            "victim": "Player-2",
                            "victimLocation": { "x": 1, "y": 2 },
                            "assistants": ["Player-3"],
                            "playerLocations": [
                                { "subject": "Player-1", "viewRadians": 0.5, "location": { "x": 5, "y": 6 } },
                                { "subject": "Player-3", "location": {} }
                            ],
                            "finishingDamage": { "damageType": "Weapon", "damageItem": "EE8E8D15-496B-07AC-E5F6-8FAE5D4C7B1A", "isSecondaryFireMode": true }
                        }]
                    },
                    {
                        "subject": "Player-2",
                        "kills": [{ "killer": "Player-2", "roundTime": 30000, "victim": "Player-3" }]
                    }
                ]
            }]
        });

        let timeline = reduce_timeline(&details);
        assert_eq!(timeline["matchId"], "comp-tl");
        let round = &timeline["rounds"][0];
        assert_eq!(round["winningTeam"], "Blue");
        assert_eq!(round["plant"]["player"], "player-2");
        assert_eq!(round["plant"]["location"], json!({ "x": 10.0, "y": 20.0 }));
        assert!(round["defuse"].is_null());

        let kills = round["kills"].as_array().unwrap();
        assert_eq!(kills[0]["victim"], "player-3");
        assert_eq!(kills[0]["victimLocation"], Value::Null);
        let kill = &kills[1];
        assert_eq!(kill["killer"], "player-1");
        assert_eq!(kill["assistants"], json!(["player-3"]));
        assert_eq!(kill["damageItem"], "ee8e8d15-496b-07ac-e5f6-8fae5d4c7b1a");
        assert_eq!(kill["secondary"], true);
        assert_eq!(
            kill["positions"],
            json!([{ "subject": "player-1", "x": 5.0, "y": 6.0, "view": 0.5 }])
        );
    }

    #[test]
    fn timeline_cache_keeps_only_the_newest_matches() {
        let cache = MatchTimelineCache::default();
        for index in 0..=TIMELINE_CACHE_LIMIT {
            cache.insert(&format!("Match-{index}"), json!(index));
        }
        assert!(cache.get("match-0").is_none());
        assert_eq!(cache.get("MATCH-1"), Some(json!(1)));
    }

    #[test]
    fn counts_first_bloods_from_the_earliest_kill_each_round() {
        let details = json!({
            "matchInfo": { "matchId": "comp-fb" },
            "players": [
                player("player-1", "Blue"),
                player("player-2", "Red")
            ],
            "teams": [],
            "roundResults": [
                {
                    "playerStats": [
                        {
                            "subject": "player-1",
                            "kills": [{ "killer": "player-1", "roundTime": 1200, "victim": "player-2" }]
                        },
                        {
                            "subject": "player-2",
                            "kills": [{ "killer": "player-2", "killTimeSinceRoundStartMillis": 2400, "victim": "player-1" }]
                        }
                    ]
                },
                {
                    "playerStats": [
                        {
                            "subject": "player-1",
                            "kills": [{ "victim": "player-2", "timeSinceRoundStartMillis": 900 }]
                        }
                    ]
                },
                {
                    "playerStats": [
                        {
                            "subject": "player-2",
                            "kills": [{ "killer": "player-2", "roundTime": 400 }]
                        }
                    ]
                }
            ]
        });

        let reduced = reduce_match(&details, &HashMap::new(), "player-1");
        let players = reduced["players"].as_array().unwrap();
        let player_1 = players
            .iter()
            .find(|value| value["subject"] == "player-1")
            .unwrap();
        let player_2 = players
            .iter()
            .find(|value| value["subject"] == "player-2")
            .unwrap();
        assert_eq!(player_1["firstBloods"], 2);
        assert_eq!(player_2["firstBloods"], 1);
    }

    #[test]
    fn evicts_other_players_from_memory_caches_without_dropping_own_matches() {
        let cache = MatchCache::default();
        let timelines = MatchTimelineCache::default();

        {
            let mut guard = cache.0.lock().unwrap();
            guard.insert(
                cache_key("ME", "m-own"),
                json!({ "players": [{ "subject": "me", "isSelf": true }] }),
            );
            guard.insert(
                cache_key("ME", "m-other"),
                json!({ "players": [{ "subject": "friend", "isSelf": false }] }),
            );
            guard.insert(
                cache_key("ALT", "m-shared"),
                json!({ "players": [{ "subject": "alt", "isSelf": true }] }),
            );
            guard.insert(
                cache_key("ME", "m-shared"),
                json!({ "players": [{ "subject": "alt", "isSelf": false }] }),
            );
        }
        timelines.insert("m-own", json!({ "rounds": [] }));
        timelines.insert("m-other", json!({ "rounds": [] }));
        timelines.insert("m-shared", json!({ "rounds": [] }));
        timelines.insert("m-disk-only", json!({ "rounds": [] }));

        evict_other_players_from_memory(&cache, &timelines, &["m-disk-only".into()]);

        let guard = cache.0.lock().unwrap();
        assert!(guard.contains_key(&cache_key("ME", "m-own")));
        assert!(guard.contains_key(&cache_key("ALT", "m-shared")));
        assert!(!guard.contains_key(&cache_key("ME", "m-other")));
        assert!(!guard.contains_key(&cache_key("ME", "m-shared")));

        assert!(timelines.get("m-own").is_some());
        assert!(timelines.get("m-shared").is_some());
        assert!(timelines.get("m-other").is_none());
        assert!(timelines.get("m-disk-only").is_none());
    }
}
