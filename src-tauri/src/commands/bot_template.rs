use super::live;
use super::live_party::LivePartyHistoryCache;
use crate::riot::chat_template::{self, format_decimal, format_percent, TemplatePlan};
use crate::riot::client::RiotState;
use crate::store::ConfigStore;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tokio::sync::Mutex as AsyncMutex;

/// Budget for resolving one templated message. Agent select runs far longer
/// than this, so a cold pregame roster is worth waiting on — the old 6s cut off
/// a fetch that was still in flight and rendered the message as `N/A`.
const TEMPLATE_RESOLUTION_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
struct TemplatePlayer {
    puuid: String,
    game_name: String,
    tag_line: String,
    team_id: String,
    character_id: String,
    level: Option<u64>,
    current_tier: u64,
    current_rr: u64,
    peak_tier: u64,
    is_self: bool,
    in_my_party: bool,
    incognito: bool,
    /// Live Game's detected party label ("Team 1"), or empty when solo/unknown.
    party: String,
    /// Skin UUID by weapon UUID (Live Game's `loadout.weapons`), when known.
    weapons: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone)]
struct TemplateSnapshot {
    state: String,
    map_id: String,
    queue_id: String,
    server: String,
    players: Vec<TemplatePlayer>,
}

fn normalize_server(value: &str) -> String {
    let value = value.trim();
    value.rsplit('.').next().unwrap_or_default().to_string()
}

/// Datacenter cities whose pod segment runs the words together. Anything absent
/// falls back to title-casing the segment, so a pod Riot adds tomorrow reads as
/// "Osaka" rather than going blank.
const POD_CITIES: &[(&str, &str)] = &[
    // APAC
    ("hongkong", "Hong Kong"),
    ("kualalumpur", "Kuala Lumpur"),
    ("hochiminh", "Ho Chi Minh City"),
    ("hochiminhcity", "Ho Chi Minh City"),
    ("newdelhi", "New Delhi"),
    ("hyderabad", "Hyderabad"),
    // EU / MENA
    ("telaviv", "Tel Aviv"),
    ("saintpetersburg", "Saint Petersburg"),
    ("stpetersburg", "Saint Petersburg"),
    // North America
    ("nvirginia", "N. Virginia"),
    ("northvirginia", "N. Virginia"),
    ("ncalifornia", "N. California"),
    ("northcalifornia", "N. California"),
    ("newyork", "New York"),
    ("losangeles", "Los Angeles"),
    ("sanjose", "San Jose"),
    ("saltlakecity", "Salt Lake City"),
    // LATAM / BR
    ("saopaulo", "Sao Paulo"),
    ("mexicocity", "Mexico City"),
    ("buenosaires", "Buenos Aires"),
    ("riodejaneiro", "Rio de Janeiro"),
];

fn title_case(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase(),
        None => String::new(),
    }
}

/// Human name for a game pod: `aresriot.aws-ape1-prod.ap-gp-hongkong-1` →
/// `Hong Kong`.
///
/// The pod tail is `<shard>-gp-<city>-<n>`, so the city is everything between
/// the `gp` marker and the trailing pod index. Returns an empty string for a
/// pod that doesn't carry a city, and the caller then leaves `server_name`
/// unset so the template renders `N/A` instead of a half-parsed id.
fn server_display_name(pod: &str) -> String {
    let tail = normalize_server(pod);
    if tail.is_empty() {
        return String::new();
    }
    let parts: Vec<&str> = tail.split('-').filter(|part| !part.is_empty()).collect();
    let start = match parts.iter().position(|part| *part == "gp") {
        Some(index) => index + 1,
        // No `gp` marker: nothing here is reliably a city name.
        None => return String::new(),
    };
    let mut city = &parts[start..];
    // Drop the trailing pod index (`...-hongkong-1`), but only when it is one.
    if city
        .last()
        .is_some_and(|last| last.chars().all(|c| c.is_ascii_digit()))
    {
        city = &city[..city.len() - 1];
    }
    if city.is_empty() {
        return String::new();
    }
    let key = city.concat().to_ascii_lowercase();
    if let Some((_, name)) = POD_CITIES.iter().find(|(id, _)| *id == key) {
        return (*name).to_string();
    }
    city.iter()
        .map(|part| title_case(part))
        .collect::<Vec<_>>()
        .join(" ")
}

impl TemplateSnapshot {
    fn from_value(value: &Value) -> Option<Self> {
        if !value
            .get("success")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return None;
        }
        let players = value
            .get("players")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|player| {
                let puuid = player.get("puuid").and_then(Value::as_str)?.trim();
                if puuid.is_empty() {
                    return None;
                }
                Some(TemplatePlayer {
                    puuid: puuid.to_ascii_lowercase(),
                    game_name: player
                        .get("gameName")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    tag_line: player
                        .get("tagLine")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    team_id: player
                        .get("teamId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    character_id: player
                        .get("characterId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_ascii_lowercase(),
                    level: player.get("level").and_then(Value::as_u64),
                    current_tier: player
                        .get("currentTier")
                        .and_then(Value::as_u64)
                        .unwrap_or_default(),
                    current_rr: player
                        .get("currentRR")
                        .and_then(Value::as_u64)
                        .unwrap_or_default(),
                    peak_tier: player
                        .get("peakTier")
                        .and_then(Value::as_u64)
                        .unwrap_or_default(),
                    is_self: player
                        .get("isSelf")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    in_my_party: player
                        .get("inMyParty")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    incognito: player
                        .get("incognito")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    party: player
                        .get("party")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    weapons: player
                        .pointer("/loadout/weapons")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default(),
                })
            })
            .collect();
        Some(Self {
            state: value
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            map_id: value
                .pointer("/match/mapId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            queue_id: value
                .pointer("/match/queueId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            server: normalize_server(
                value
                    .pointer("/match/server")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            ),
            players,
        })
    }
}

#[derive(Debug, Default, Clone)]
struct ContentLabels {
    agents: HashMap<String, String>,
    maps: HashMap<String, String>,
}

impl ContentLabels {
    fn from_api(agents: &Value, maps: &Value) -> Self {
        let mut labels = Self::default();
        for agent in agents
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(id) = agent.get("uuid").and_then(Value::as_str) else {
                continue;
            };
            let Some(name) = agent.get("displayName").and_then(Value::as_str) else {
                continue;
            };
            if !id.is_empty() && !name.is_empty() {
                labels
                    .agents
                    .insert(id.to_ascii_lowercase(), name.to_string());
            }
        }
        for map in maps
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(name) = map.get("displayName").and_then(Value::as_str) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            for key in [
                map.get("uuid").and_then(Value::as_str),
                map.get("mapUrl").and_then(Value::as_str),
                map.get("mapUrl")
                    .and_then(Value::as_str)
                    .and_then(|value| value.split('/').rfind(|part| !part.is_empty())),
            ]
            .into_iter()
            .flatten()
            .filter(|key| !key.is_empty())
            {
                labels
                    .maps
                    .insert(key.to_ascii_lowercase(), name.to_string());
            }
        }
        labels
    }
}

fn riot_id(player: &TemplatePlayer) -> Option<String> {
    if (player.incognito && !player.is_self) || player.game_name.trim().is_empty() {
        return None;
    }
    if player.tag_line.trim().is_empty() {
        Some(player.game_name.clone())
    } else {
        Some(format!("{}#{}", player.game_name, player.tag_line))
    }
}

pub(crate) fn rank_label(tier: u64) -> &'static str {
    match tier {
        3 => "Iron 1",
        4 => "Iron 2",
        5 => "Iron 3",
        6 => "Bronze 1",
        7 => "Bronze 2",
        8 => "Bronze 3",
        9 => "Silver 1",
        10 => "Silver 2",
        11 => "Silver 3",
        12 => "Gold 1",
        13 => "Gold 2",
        14 => "Gold 3",
        15 => "Platinum 1",
        16 => "Platinum 2",
        17 => "Platinum 3",
        18 => "Diamond 1",
        19 => "Diamond 2",
        20 => "Diamond 3",
        21 => "Ascendant 1",
        22 => "Ascendant 2",
        23 => "Ascendant 3",
        24 => "Immortal 1",
        25 => "Immortal 2",
        26 => "Immortal 3",
        27 => "Radiant",
        _ => "Unrated",
    }
}

fn average_rank(players: &[&TemplatePlayer]) -> Option<String> {
    let tiers: Vec<_> = players
        .iter()
        .map(|player| player.current_tier)
        .filter(|tier| *tier >= 3)
        .collect();
    if tiers.is_empty() {
        return None;
    }
    let average = tiers.iter().sum::<u64>() as f64 / tiers.len() as f64;
    Some(rank_label(average.round() as u64).to_string())
}

/// Readable mode for a queue ID ("Competitive", "Unrated"...).
pub(crate) fn mode_label_public(queue_id: &str) -> String {
    mode_label(queue_id)
}

fn mode_label(queue_id: &str) -> String {
    match queue_id.to_ascii_lowercase().as_str() {
        "competitive" => "Competitive".into(),
        "unrated" => "Unrated".into(),
        "swiftplay" => "Swiftplay".into(),
        "spikerush" => "Spike Rush".into(),
        "deathmatch" => "Deathmatch".into(),
        // ggteam is Escalation and hurm is Team Deathmatch. These two were the
        // wrong way round, so {{mode}} named the opposite game mode; the
        // frontend table in src/util/valorant-queues.ts has always had them
        // right and is the reference for the rest of this list.
        "ggteam" => "Escalation".into(),
        "hurm" => "Team Deathmatch".into(),
        "onefa" => "Replication".into(),
        "newmap" => "New Map".into(),
        "snowball" => "Snowball Fight".into(),
        "premier" => "Premier".into(),
        // A custom game reports an empty queue id rather than "custom".
        "custom" | "" => "Custom".into(),
        // Skirmish queues carry their format: skirmish2v2 is "Skirmish 2v2".
        id if id.starts_with("skirmish") => format!("Skirmish {}", &id["skirmish".len()..]).trim_end().to_string(),
        _ => queue_id.to_string(),
    }
}

fn phase_label(state: &str) -> Option<&'static str> {
    match state {
        "party" => Some("Party"),
        "pregame" => Some("Agent Select"),
        "coregame" => Some("Live Game"),
        _ => None,
    }
}

fn recent_number(stats: &Value, key: &str) -> f64 {
    stats.get(key).and_then(Value::as_f64).unwrap_or_default()
}

fn one_player_recent_values(prefix: &str, stats: &Value, values: &mut HashMap<String, String>) {
    let matches = recent_number(stats, "matches");
    if matches <= 0.0 {
        return;
    }
    let kills = recent_number(stats, "kills");
    let deaths = recent_number(stats, "deaths");
    let assists = recent_number(stats, "assists");
    values.insert(
        format!("{prefix}_kd"),
        format_decimal(kills / deaths.max(1.0), 2),
    );
    values.insert(
        format!("{prefix}_kda"),
        format!(
            "{}/{}/{}",
            format_decimal(kills / matches, 1),
            format_decimal(deaths / matches, 1),
            format_decimal(assists / matches, 1)
        ),
    );
    values.insert(
        format!("{prefix}_acs"),
        format_decimal(recent_number(stats, "acs"), 0),
    );
    values.insert(
        format!("{prefix}_dpr"),
        format_decimal(recent_number(stats, "dpr"), 0),
    );
    values.insert(
        format!("{prefix}_win_rate"),
        format_percent(recent_number(stats, "winRate")),
    );
}

fn team_recent_values(
    prefix: &str,
    players: &[&TemplatePlayer],
    recent: &HashMap<String, Value>,
    values: &mut HashMap<String, String>,
) {
    let samples: Vec<_> = players
        .iter()
        .filter_map(|player| recent.get(&player.puuid))
        .filter(|stats| recent_number(stats, "matches") > 0.0)
        .collect();
    if samples.is_empty() {
        return;
    }
    let sample_count = samples.len() as f64;
    let total_kills: f64 = samples
        .iter()
        .map(|stats| recent_number(stats, "kills"))
        .sum();
    let total_deaths: f64 = samples
        .iter()
        .map(|stats| recent_number(stats, "deaths"))
        .sum();
    let per_match_average = |key: &str| {
        samples
            .iter()
            .map(|stats| recent_number(stats, key) / recent_number(stats, "matches"))
            .sum::<f64>()
            / sample_count
    };
    let average = |key: &str| {
        samples
            .iter()
            .map(|stats| recent_number(stats, key))
            .sum::<f64>()
            / sample_count
    };
    values.insert(
        format!("{prefix}_kd"),
        format_decimal(total_kills / total_deaths.max(1.0), 2),
    );
    values.insert(
        format!("{prefix}_kda"),
        format!(
            "{}/{}/{}",
            format_decimal(per_match_average("kills"), 1),
            format_decimal(per_match_average("deaths"), 1),
            format_decimal(per_match_average("assists"), 1)
        ),
    );
    values.insert(format!("{prefix}_acs"), format_decimal(average("acs"), 0));
    values.insert(format!("{prefix}_dpr"), format_decimal(average("dpr"), 0));
    values.insert(
        format!("{prefix}_win_rate"),
        format_percent(average("winRate")),
    );
}

fn short_rank_label(tier: u64) -> &'static str {
    match tier {
        3 => "Iron 1",
        4 => "Iron 2",
        5 => "Iron 3",
        6 => "Brz 1",
        7 => "Brz 2",
        8 => "Brz 3",
        9 => "Sil 1",
        10 => "Sil 2",
        11 => "Sil 3",
        12 => "Gold 1",
        13 => "Gold 2",
        14 => "Gold 3",
        15 => "Plat 1",
        16 => "Plat 2",
        17 => "Plat 3",
        18 => "Dia 1",
        19 => "Dia 2",
        20 => "Dia 3",
        21 => "Asc 1",
        22 => "Asc 2",
        23 => "Asc 3",
        24 => "Immo 1",
        25 => "Immo 2",
        26 => "Immo 3",
        27 => "Rad",
        _ => "Unrated",
    }
}

fn highest_peak_rank(players: &[&TemplatePlayer]) -> Option<String> {
    players
        .iter()
        .map(|player| player.peak_tier.max(player.current_tier))
        .filter(|tier| *tier >= 3)
        .max()
        .map(|tier| rank_label(tier).to_string())
}

fn compact_player_name(
    player: &TemplatePlayer,
    index: usize,
    labels: &ContentLabels,
    fallback_prefix: &str,
) -> String {
    let base = labels
        .agents
        .get(&player.character_id)
        .cloned()
        .or_else(|| {
            if !player.incognito || player.is_self || player.in_my_party {
                let name = player.game_name.trim();
                (!name.is_empty()).then(|| name.to_string())
            } else {
                None
            }
        })
        .unwrap_or_else(|| format!("{fallback_prefix} {}", index + 1));
    if player.is_self {
        format!("{base} (You)")
    } else {
        base
    }
}

fn format_team_parties(
    players: &[&TemplatePlayer],
    labels: &ContentLabels,
    fallback_prefix: &str,
) -> Option<String> {
    if players.is_empty() {
        return None;
    }
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<String>> = HashMap::new();
    for (index, player) in players.iter().enumerate() {
        let party = player.party.trim();
        if party.is_empty() {
            continue;
        }
        let key = party.to_string();
        if !groups.contains_key(&key) {
            order.push(key.clone());
        }
        groups
            .entry(key)
            .or_default()
            .push(compact_player_name(player, index, labels, fallback_prefix));
    }
    let formatted: Vec<String> = order
        .into_iter()
        .filter_map(|key| {
            let members = groups.remove(&key)?;
            if members.len() < 2 {
                return None;
            }
            let size = match members.len() {
                2 => "Duo".to_string(),
                3 => "Trio".to_string(),
                n => format!("{n}-stack"),
            };
            Some(format!("{size}: {}", members.join(", ")))
        })
        .collect();
    Some(if formatted.is_empty() {
        "All solo".to_string()
    } else {
        formatted.join(" | ")
    })
}

struct SweatyAssessment {
    score: f64,
    badge: Option<String>,
    stats_summary: Option<String>,
}

fn lobby_average_tier(snapshot: &TemplateSnapshot) -> Option<f64> {
    let tiers: Vec<u64> = snapshot
        .players
        .iter()
        .map(|player| player.current_tier)
        .filter(|tier| *tier >= 3)
        .collect();
    if tiers.is_empty() {
        return None;
    }
    Some(tiers.iter().sum::<u64>() as f64 / tiers.len() as f64)
}

fn sweaty_assessment(
    player: &TemplatePlayer,
    recent: &HashMap<String, Value>,
    lobby_avg_tier: Option<f64>,
) -> Option<SweatyAssessment> {
    let stats = recent
        .get(&player.puuid)
        .filter(|stats| recent_number(stats, "matches") > 0.0);
    let (kd, acs, wr) = match stats {
        Some(stats) => {
            let kills = recent_number(stats, "kills");
            let deaths = recent_number(stats, "deaths");
            (
                Some(kills / deaths.max(1.0)),
                Some(recent_number(stats, "acs")),
                Some(recent_number(stats, "winRate")),
            )
        }
        None => (None, None, None),
    };

    let kd_val = kd.unwrap_or(0.0);
    let acs_val = acs.unwrap_or(0.0);
    let wr_val = wr.unwrap_or(0.0);

    let low_level_smurf =
        player.level.is_some_and(|lv| lv <= 40) && (kd_val >= 1.25 || acs_val >= 240.0);
    let peak_gap =
        player.peak_tier >= 3 && player.current_tier >= 3 && player.peak_tier >= player.current_tier + 4;
    let hot_form = kd_val >= 1.30 || acs_val >= 250.0 || (wr_val >= 65.0 && kd_val >= 1.15);
    let rank_outlier =
        lobby_avg_tier.is_some_and(|avg| player.current_tier >= 3 && (player.current_tier as f64) >= avg + 3.0);

    if !(low_level_smurf || peak_gap || hot_form || rank_outlier) {
        return None;
    }

    let mut score = 0.0;
    if low_level_smurf {
        score += 40.0;
    }
    if peak_gap {
        score += 25.0 + player.peak_tier.saturating_sub(player.current_tier) as f64 * 2.0;
    }
    if rank_outlier {
        score += 20.0;
    }
    score += (kd_val - 1.0).max(0.0) * 35.0 + (acs_val - 200.0).max(0.0) * 0.25;
    if wr_val >= 65.0 {
        score += (wr_val - 55.0) * 0.4;
    }

    let badge = if low_level_smurf {
        player.level.map(|lv| format!("[Lv{lv}]"))
    } else if peak_gap {
        Some(format!("[pk {}]", short_rank_label(player.peak_tier)))
    } else if rank_outlier {
        Some(format!("[{}]", short_rank_label(player.current_tier)))
    } else {
        None
    };

    let stats_summary = if stats.is_some() {
        Some(format!(
            "(K/D {}, ACS {})",
            format_decimal(kd_val, 2),
            format_decimal(acs_val, 0)
        ))
    } else if player.current_tier >= 3 {
        Some(format!("({})", short_rank_label(player.current_tier)))
    } else {
        None
    };

    Some(SweatyAssessment {
        score,
        badge,
        stats_summary,
    })
}

fn format_sweaty_entries(
    entries: &[(&str, usize, &TemplatePlayer)],
    recent: &HashMap<String, Value>,
    labels: &ContentLabels,
    lobby_avg_tier: Option<f64>,
    include_side_tag: bool,
) -> Option<String> {
    if entries.is_empty() {
        return None;
    }
    let mut flagged: Vec<(f64, String)> = entries
        .iter()
        .filter_map(|(side, index, player)| {
            let assessment = sweaty_assessment(player, recent, lobby_avg_tier)?;
            let name = compact_player_name(player, *index, labels, side);
            let mut label = if include_side_tag {
                format!("[{side}] {name}")
            } else {
                name
            };
            if let Some(badge) = assessment.badge {
                label.push(' ');
                label.push_str(&badge);
            }
            if let Some(summary) = assessment.stats_summary {
                label.push(' ');
                label.push_str(&summary);
            }
            Some((assessment.score, label))
        })
        .collect();
    if flagged.is_empty() {
        return Some("None spotted".to_string());
    }
    flagged.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    Some(
        flagged
            .into_iter()
            .take(3)
            .map(|(_, label)| label)
            .collect::<Vec<_>>()
            .join(", "),
    )
}

fn format_team_roster(
    players: &[&TemplatePlayer],
    recent: &HashMap<String, Value>,
    labels: &ContentLabels,
    lobby_avg_tier: Option<f64>,
    fallback_prefix: &str,
) -> Option<String> {
    if players.is_empty() {
        return None;
    }
    let mut indexed: Vec<(usize, &TemplatePlayer)> = players.iter().copied().enumerate().collect();
    indexed.sort_by(|(_, a), (_, b)| {
        b.current_tier
            .cmp(&a.current_tier)
            .then_with(|| {
                let acs_a = recent
                    .get(&a.puuid)
                    .map(|stats| recent_number(stats, "acs"))
                    .unwrap_or(0.0);
                let acs_b = recent
                    .get(&b.puuid)
                    .map(|stats| recent_number(stats, "acs"))
                    .unwrap_or(0.0);
                acs_b.total_cmp(&acs_a)
            })
    });
    let lines: Vec<String> = indexed
        .into_iter()
        .map(|(index, player)| {
            let sweaty_prefix = if sweaty_assessment(player, recent, lobby_avg_tier).is_some() {
                "[!] "
            } else {
                ""
            };
            let mut line = format!(
                "{sweaty_prefix}{}: {}",
                compact_player_name(player, index, labels, fallback_prefix),
                short_rank_label(player.current_tier)
            );
            if player.current_tier >= 3 {
                line.push_str(&format!(" {}RR", player.current_rr));
            }
            if player.peak_tier >= 3 && player.peak_tier > player.current_tier {
                line.push_str(&format!(" (pk {})", short_rank_label(player.peak_tier)));
            }
            if let Some(stats) = recent
                .get(&player.puuid)
                .filter(|stats| recent_number(stats, "matches") > 0.0)
            {
                let kills = recent_number(stats, "kills");
                let deaths = recent_number(stats, "deaths");
                let kd = format_decimal(kills / deaths.max(1.0), 2);
                let acs = format_decimal(recent_number(stats, "acs"), 0);
                let wr = format_percent(recent_number(stats, "winRate"));
                line.push_str(&format!(", K/D {kd} ACS {acs} WR {wr}"));
            }
            clip_line(&line, WHISPER_LINE_LIMIT)
        })
        .collect();
    Some(lines.join("\n"))
}

fn format_top_player(
    players: &[&TemplatePlayer],
    recent: &HashMap<String, Value>,
    labels: &ContentLabels,
    fallback_prefix: &str,
) -> Option<String> {
    let (index, top) = players.iter().copied().enumerate().max_by(|(_, a), (_, b)| {
        let stats_a = recent
            .get(&a.puuid)
            .filter(|stats| recent_number(stats, "matches") > 0.0);
        let stats_b = recent
            .get(&b.puuid)
            .filter(|stats| recent_number(stats, "matches") > 0.0);
        match (stats_a, stats_b) {
            (Some(sa), Some(sb)) => recent_number(sa, "acs")
                .total_cmp(&recent_number(sb, "acs"))
                .then_with(|| a.current_tier.cmp(&b.current_tier)),
            (Some(_), None) => std::cmp::Ordering::Greater,
            (None, Some(_)) => std::cmp::Ordering::Less,
            (None, None) => a
                .current_tier
                .cmp(&b.current_tier)
                .then_with(|| a.current_rr.cmp(&b.current_rr)),
        }
    })?;
    let name = compact_player_name(top, index, labels, fallback_prefix);
    let rank = rank_label(top.current_tier);
    if let Some(stats) = recent
        .get(&top.puuid)
        .filter(|stats| recent_number(stats, "matches") > 0.0)
    {
        let kills = recent_number(stats, "kills");
        let deaths = recent_number(stats, "deaths");
        let kd = format_decimal(kills / deaths.max(1.0), 2);
        let acs = format_decimal(recent_number(stats, "acs"), 0);
        let wr = format_percent(recent_number(stats, "winRate"));
        Some(format!("{name} ({rank}, K/D {kd}, ACS {acs}, WR {wr})"))
    } else {
        Some(format!("{name} ({rank})"))
    }
}

fn add_team_values(
    prefix: &str,
    players: &[&TemplatePlayer],
    recent: &HashMap<String, Value>,
    labels: &ContentLabels,
    lobby_avg_tier: Option<f64>,
    values: &mut HashMap<String, String>,
) {
    let fallback_prefix = if prefix == "enemy_team" {
        "Enemy"
    } else {
        "Ally"
    };
    let side_prefix = if prefix == "enemy_team" {
        "enemy"
    } else {
        "ally"
    };
    values.insert(format!("{prefix}_count"), players.len().to_string());
    let names: Vec<_> = players
        .iter()
        .filter_map(|player| riot_id(player))
        .collect();
    if !names.is_empty() {
        values.insert(format!("{prefix}_names"), names.join(", "));
    }
    let agents: Vec<_> = players
        .iter()
        .filter_map(|player| labels.agents.get(&player.character_id).cloned())
        .collect();
    if !agents.is_empty() {
        values.insert(format!("{prefix}_agents"), agents.join(", "));
    }
    if let Some(rank) = average_rank(players) {
        values.insert(format!("{prefix}_rank"), rank);
    }
    if let Some(peak) = highest_peak_rank(players) {
        values.insert(format!("{prefix}_peak_rank"), peak);
    }
    if let Some(parties) = format_team_parties(players, labels, fallback_prefix) {
        values.insert(format!("{side_prefix}_parties"), parties);
    }
    if let Some(roster) =
        format_team_roster(players, recent, labels, lobby_avg_tier, fallback_prefix)
    {
        values.insert(format!("{prefix}_roster"), roster);
    }
    if prefix == "enemy_team" {
        if let Some(top) = format_top_player(players, recent, labels, fallback_prefix) {
            values.insert("enemy_top_player".into(), top);
        }
        let entries: Vec<_> = players
            .iter()
            .copied()
            .enumerate()
            .map(|(index, player)| ("Enemy", index, player))
            .collect();
        if let Some(sweaty) =
            format_sweaty_entries(&entries, recent, labels, lobby_avg_tier, false)
        {
            values.insert("enemy_sweaty".into(), sweaty);
        }
    }
    team_recent_values(prefix, players, recent, values);
}

fn team_sides(snapshot: &TemplateSnapshot) -> (Vec<&TemplatePlayer>, Vec<&TemplatePlayer>) {
    let Some(me) = snapshot.players.iter().find(|player| player.is_self) else {
        return (Vec::new(), Vec::new());
    };
    if me.team_id.is_empty() {
        return (snapshot.players.iter().collect(), Vec::new());
    }
    snapshot
        .players
        .iter()
        .partition(|player| player.team_id == me.team_id)
}

/// The agent of the newest match in a player's recent stats (`history`).
fn latest_agent_id(stats: &Value) -> Option<String> {
    stats
        .get("history")
        .and_then(Value::as_array)?
        .iter()
        .max_by_key(|game| game.get("startMillis").and_then(Value::as_u64).unwrap_or(0))
        .and_then(|game| game.get("agentId").and_then(Value::as_str))
        .map(str::to_ascii_lowercase)
        .filter(|id| !id.is_empty())
}

/// A one-player roster of the signed-in account from its career: Riot ID, this
/// act's rank and RR, account level. Used when the Live Game roster has no
/// "you" (VALORANT closed, or no roster yet), so `{{my_…}}` still answer instead
/// of all reading N/A. Recent stats then come from competitive history.
fn self_snapshot_from_career(career: &Value) -> Option<TemplateSnapshot> {
    let puuid = career.get("puuid").and_then(Value::as_str)?.trim();
    if puuid.is_empty() {
        return None;
    }
    let (game_name, tag_line) = career
        .get("riotId")
        .and_then(Value::as_str)
        .and_then(|id| id.split_once('#'))
        .unwrap_or_default();
    let current = career.get("currentSeasonId").and_then(Value::as_str).unwrap_or_default();
    let season = career
        .get("competitiveSeasons")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|season| !current.is_empty() && season.get("seasonId").and_then(Value::as_str) == Some(current));
    let number = |key: &str| season.and_then(|season| season.get(key)).and_then(Value::as_u64).unwrap_or(0);
    TemplateSnapshot::from_value(&serde_json::json!({
        "success": true,
        "state": "idle",
        "match": { "queueId": "competitive" },
        "players": [{
            "puuid": puuid,
            "gameName": game_name,
            "tagLine": tag_line,
            "currentTier": number("tier"),
            "currentRR": number("rankedRating"),
            "level": career.pointer("/accountLevel/level"),
            "isSelf": true,
        }],
    }))
}

fn values_from_context(
    snapshot: &TemplateSnapshot,
    recent: &HashMap<String, Value>,
    labels: &ContentLabels,
) -> HashMap<String, String> {
    let mut values = HashMap::new();
    values.insert("roster_count".into(), snapshot.players.len().to_string());
    if !snapshot.queue_id.is_empty() {
        values.insert("queue".into(), snapshot.queue_id.clone());
        values.insert("mode".into(), mode_label(&snapshot.queue_id));
    }
    if !snapshot.server.is_empty() {
        values.insert("server".into(), snapshot.server.clone());
        let name = server_display_name(&snapshot.server);
        if !name.is_empty() {
            values.insert("server_name".into(), name);
        }
    }
    if let Some(phase) = phase_label(&snapshot.state) {
        values.insert("phase".into(), phase.into());
    }
    if !snapshot.map_id.is_empty() {
        let map_key = snapshot.map_id.to_ascii_lowercase();
        let fallback = snapshot
            .map_id
            .split('/').rfind(|part| !part.is_empty())
            .unwrap_or(snapshot.map_id.as_str());
        values.insert(
            "map".into(),
            labels
                .maps
                .get(&map_key)
                .cloned()
                .unwrap_or_else(|| fallback.to_string()),
        );
    }

    let lobby_avg_tier = lobby_average_tier(snapshot);
    let (allies, enemies) = team_sides(snapshot);
    add_team_values("ally_team", &allies, recent, labels, lobby_avg_tier, &mut values);
    add_team_values("enemy_team", &enemies, recent, labels, lobby_avg_tier, &mut values);
    let lobby_entries: Vec<_> = enemies
        .iter()
        .copied()
        .enumerate()
        .map(|(index, player)| ("Enemy", index, player))
        .chain(
            allies
                .iter()
                .copied()
                .enumerate()
                .map(|(index, player)| ("Ally", index, player)),
        )
        .collect();
    if let Some(lobby_sweaty) =
        format_sweaty_entries(&lobby_entries, recent, labels, lobby_avg_tier, true)
    {
        values.insert("lobby_sweaty".into(), lobby_sweaty);
    }

    if let Some(me) = snapshot.players.iter().find(|player| player.is_self) {
        if let Some(name) = riot_id(me) {
            values.insert("my_name".into(), name);
        }
        // Out of a match there is no agent pick: use your latest match's agent.
        let agent = labels.agents.get(&me.character_id).or_else(|| {
            recent
                .get(&me.puuid)
                .and_then(latest_agent_id)
                .and_then(|id| labels.agents.get(&id))
        });
        if let Some(agent) = agent {
            values.insert("my_agent".into(), agent.clone());
        }
        values.insert("my_rank".into(), rank_label(me.current_tier).into());
        values.insert("my_rr".into(), me.current_rr.to_string());
        if let Some(level) = me.level {
            values.insert("my_level".into(), level.to_string());
        }
        if let Some(stats) = recent.get(&me.puuid) {
            one_player_recent_values("my", stats, &mut values);
        }
    }
    values
}

fn is_recent_variable(id: &str) -> bool {
    matches!(
        id,
        "my_kd"
            | "my_kda"
            | "my_acs"
            | "my_dpr"
            | "my_win_rate"
            | "ally_team_kd"
            | "ally_team_kda"
            | "ally_team_acs"
            | "ally_team_dpr"
            | "ally_team_win_rate"
            | "ally_team_roster"
            | "enemy_team_kd"
            | "enemy_team_kda"
            | "enemy_team_acs"
            | "enemy_team_dpr"
            | "enemy_team_win_rate"
            | "enemy_team_roster"
            | "enemy_top_player"
            | "enemy_sweaty"
            | "lobby_sweaty"
    )
}

fn requested_recent_puuids(plan: &TemplatePlan, snapshot: &TemplateSnapshot) -> Vec<String> {
    let wants_my = plan
        .variables
        .iter()
        .any(|id| id.starts_with("my_") && is_recent_variable(id));
    let wants_allies = plan
        .variables
        .iter()
        .any(|id| (id.starts_with("ally_team_") || id == "lobby_sweaty") && is_recent_variable(id));
    let wants_enemies = plan.variables.iter().any(|id| {
        (id.starts_with("enemy_team_")
            || id == "enemy_top_player"
            || id == "enemy_sweaty"
            || id == "lobby_sweaty")
            && is_recent_variable(id)
    });
    let (allies, enemies) = team_sides(snapshot);
    snapshot
        .players
        .iter()
        .filter(|player| {
            (wants_my && player.is_self)
                || (wants_allies && allies.iter().any(|ally| ally.puuid == player.puuid))
                || (wants_enemies && enemies.iter().any(|enemy| enemy.puuid == player.puuid))
        })
        .map(|player| player.puuid.clone())
        .collect()
}

fn content_cache() -> &'static AsyncMutex<Option<ContentLabels>> {
    static CACHE: OnceLock<AsyncMutex<Option<ContentLabels>>> = OnceLock::new();
    CACHE.get_or_init(|| AsyncMutex::new(None))
}

fn public_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(reqwest::Client::new)
}

pub(crate) async fn fetch_public_json(url: &str) -> Option<Value> {
    public_client()
        .get(url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()
}

/// Agent names by lowercase UUID, and map names by lowercase UUID, map path or
/// its last segment. Cached after the first load; empty when the public catalog
/// can't be reached in time.
pub(crate) async fn content_names() -> (HashMap<String, String>, HashMap<String, String>) {
    let plan = TemplatePlan {
        needs_content: true,
        ..TemplatePlan::default()
    };
    let deadline = tokio::time::Instant::now() + ASK_CONTEXT_TIMEOUT;
    let labels = load_content_labels(&plan, deadline).await.unwrap_or_default();
    (labels.agents, labels.maps)
}

async fn load_content_labels(
    plan: &TemplatePlan,
    deadline: tokio::time::Instant,
) -> Option<ContentLabels> {
    if !plan.needs_content {
        return Some(ContentLabels::default());
    }
    let mut cache = tokio::time::timeout_at(deadline, content_cache().lock())
        .await
        .ok()?;
    if let Some(labels) = cache.as_ref() {
        return Some(labels.clone());
    }

    let mut workers = tokio::task::JoinSet::new();
    workers.spawn(async {
        (
            "agents",
            fetch_public_json(
                "https://valorant-api.com/v1/agents?isPlayableCharacter=true&language=en-US",
            )
            .await,
        )
    });
    workers.spawn(async {
        (
            "maps",
            fetch_public_json("https://valorant-api.com/v1/maps?language=en-US").await,
        )
    });
    let mut agents = None;
    let mut maps = None;
    loop {
        match tokio::time::timeout_at(deadline, workers.join_next()).await {
            Ok(Some(Ok(("agents", value)))) => agents = value,
            Ok(Some(Ok(("maps", value)))) => maps = value,
            Ok(Some(_)) => continue,
            Ok(None) | Err(_) => break,
        }
    }
    workers.abort_all();
    let complete = agents.is_some() && maps.is_some();
    let labels = ContentLabels::from_api(
        agents.as_ref().unwrap_or(&Value::Null),
        maps.as_ref().unwrap_or(&Value::Null),
    );
    if complete {
        *cache = Some(labels.clone());
    }
    Some(labels)
}

/// Whether the template asks for anything about the other team.
fn wants_enemy_data(plan: &TemplatePlan) -> bool {
    plan.variables
        .iter()
        .any(|variable| variable.starts_with("enemy_team"))
}

/// Whether this roster can actually answer the template.
///
/// Riot publishes a pregame match before it publishes the loadouts that leak
/// the other team, so the first fetch after the transition routinely returns
/// your five and nobody else.
fn snapshot_is_usable(snapshot: &TemplateSnapshot, needs_enemies: bool) -> bool {
    if snapshot.players.is_empty() {
        return false;
    }
    if !needs_enemies {
        return true;
    }
    !team_sides(snapshot).1.is_empty()
}

/// Gap between roster attempts while agent select fills in.
const SNAPSHOT_RETRY_DELAY: Duration = Duration::from_millis(1200);

/// The roster the template renders against.
///
/// The lifecycle trigger fires the moment pregame starts, which is *before*
/// Riot has published the loadouts the enemy side is read from. Rendering that
/// first answer produced the `N/A - N/A | N/A` whisper while the app's own
/// Live Game view filled in seconds later. So this waits: it re-asks until the
/// roster can answer the message, and only falls back to the last stored roster
/// when the budget runs out.
async fn load_snapshot(
    app: &AppHandle,
    deadline: tokio::time::Instant,
    needs_enemies: bool,
) -> Option<TemplateSnapshot> {
    let mut best: Option<TemplateSnapshot> = None;
    loop {
        let fetched = tokio::time::timeout_at(
            deadline,
            live::live_game_fetch(
                app.clone(),
                app.state::<RiotState>(),
                app.state::<live::LiveCache>(),
                app.state::<LivePartyHistoryCache>(),
            ),
        )
        .await
        .ok()
        .and_then(Result::ok);

        if let Some(snapshot) = fetched.as_ref().and_then(TemplateSnapshot::from_value) {
            if snapshot_is_usable(&snapshot, needs_enemies) {
                return Some(snapshot);
            }
            // Half a roster still beats N/A if nothing better arrives.
            if !snapshot.players.is_empty() {
                best = Some(snapshot);
            }
        }

        if tokio::time::Instant::now() + SNAPSHOT_RETRY_DELAY >= deadline {
            break;
        }
        tokio::time::sleep(SNAPSHOT_RETRY_DELAY).await;
    }

    best.or_else(|| {
        let stored = app.state::<live::LiveCache>().recent_snapshot()?;
        TemplateSnapshot::from_value(&stored)
    })
}

fn render_custom_messages(
    messages: &[String],
    snapshot: &TemplateSnapshot,
    recent: &HashMap<String, Value>,
    labels: &ContentLabels,
) -> Vec<String> {
    let values = values_from_context(snapshot, recent, labels);
    messages
        .iter()
        .map(|message| chat_template::render_template(message, &values))
        .collect()
}

pub(crate) async fn resolve_custom_messages(
    app: &AppHandle,
    messages: &[String],
) -> Result<Vec<String>, String> {
    let plans: Vec<_> = messages
        .iter()
        .map(|message| chat_template::plan_template(message))
        .collect();
    let mut plan = TemplatePlan::default();
    for message_plan in &plans {
        plan.merge(message_plan);
    }
    if plan.variables.is_empty() {
        return Ok(expand_ai_messages(messages.to_vec()).await);
    }
    let deadline = tokio::time::Instant::now() + TEMPLATE_RESOLUTION_TIMEOUT;
    // With VALORANT closed no roster is coming, so don't spend the retry budget
    // waiting for one; the last stored roster is all there is.
    let snapshot = if super::riot_launch::valorant_running_async().await {
        load_snapshot(app, deadline, wants_enemy_data(&plan)).await
    } else {
        app.state::<live::LiveCache>()
            .recent_snapshot()
            .as_ref()
            .and_then(TemplateSnapshot::from_value)
    };
    // `{{my_…}}` with no "you" on that roster (e.g. `.me` from the menus or with
    // the game closed): answer from your career rather than with N/A.
    let wants_self = plan.variables.iter().any(|id| id.starts_with("my_"));
    let has_self = snapshot
        .as_ref()
        .is_some_and(|snapshot| snapshot.players.iter().any(|player| player.is_self));
    let snapshot = if wants_self && !has_self {
        tokio::time::timeout_at(deadline, super::quick_stats::career(app))
            .await
            .ok()
            .and_then(Result::ok)
            .as_ref()
            .and_then(self_snapshot_from_career)
            .or(snapshot)
    } else {
        snapshot
    };
    let Some(snapshot) = snapshot else {
        return Ok(expand_ai_messages(
            messages
                .iter()
                .map(|message| chat_template::render_template(message, &HashMap::new()))
                .collect(),
        )
        .await);
    };
    let puuids = requested_recent_puuids(&plan, &snapshot);
    let recent = if puuids.is_empty() {
        HashMap::new()
    } else {
        live::template_recent_stats(
            app.state::<RiotState>().inner(),
            app.state::<live::LiveStatsCache>().inner(),
            app.state::<LivePartyHistoryCache>().inner(),
            puuids,
            snapshot.queue_id.clone(),
            live::recent_match_count(app.state::<ConfigStore>().inner()),
            deadline,
        )
        .await
    };
    let labels = load_content_labels(&plan, deadline)
        .await
        .unwrap_or_default();
    Ok(expand_ai_messages(render_custom_messages(
        messages, &snapshot, &recent, &labels,
    ))
    .await)
}

/// Resolves the current match's `queueId` for lifecycle queue-scope filtering.
/// Prefers live XMPP presence (zero API cost), then cached Live Game snapshot,
/// falling back to one snapshot load (which warms the cache for template rendering).
pub(crate) async fn current_queue_id(app: &AppHandle) -> Option<String> {
    if let Some(queue_id) = crate::presence_proxy::presence_match_state().queue_id {
        return Some(queue_id);
    }
    if let Some(stored) = app.state::<live::LiveCache>().recent_snapshot() {
        if let Some(snapshot) = TemplateSnapshot::from_value(&stored) {
            return Some(snapshot.queue_id);
        }
    }
    let deadline = tokio::time::Instant::now() + TEMPLATE_RESOLUTION_TIMEOUT;
    load_snapshot(app, deadline, false)
        .await
        .map(|snapshot| snapshot.queue_id)
}

pub(crate) async fn resolve_custom_message(app: &AppHandle, message: &str) -> String {
    resolve_custom_messages(app, &[message.to_string()])
        .await
        .ok()
        .and_then(|mut messages| messages.pop())
        .unwrap_or_else(|| chat_template::render_template(message, &HashMap::new()))
}

/// Budget for `.ask` to find the match it is asked about. A stored roster
/// answers at once; this only bounds the one fetch made when it has lapsed.
const ASK_CONTEXT_TIMEOUT: Duration = Duration::from_secs(8);

fn rounded(value: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (value * scale).round() / scale
}

/// The match `.ask` may describe, as JSON for the `<live_game>` block.
///
/// Players are only `You`, `Ally N` and `Enemy N`, as in match analysis: Riot
/// IDs, PUUIDs and party ids never reach the AI provider. `recent` returns a
/// player's already-computed recent form, if any.
fn ask_context(
    snapshot: &TemplateSnapshot,
    labels: &ContentLabels,
    recent: impl Fn(&str) -> Option<Value>,
) -> Option<Value> {
    let me = snapshot.players.iter().find(|player| player.is_self)?;
    let (mut allies, mut enemies) = (0, 0);
    let players: Vec<Value> = snapshot
        .players
        .iter()
        .map(|player| {
            let ally = me.team_id.is_empty() || player.team_id == me.team_id;
            let label = if player.is_self {
                "You".to_string()
            } else if ally {
                allies += 1;
                format!("Ally {allies}")
            } else {
                enemies += 1;
                format!("Enemy {enemies}")
            };
            let mut entry = serde_json::json!({
                "player": label,
                "agent": labels.agents.get(&player.character_id),
                "rank": rank_label(player.current_tier),
                "peakRank": rank_label(player.peak_tier),
            });
            if player.current_tier >= 3 {
                entry["rr"] = player.current_rr.into();
            }
            if let Some(level) = player.level {
                entry["level"] = level.into();
            }
            if ally && !player.is_self {
                entry["premadeWithYou"] = player.in_my_party.into();
            }
            // Parties Live Game detected (presence or shared match history).
            if let Some(party) = super::mcp::party_mark_for_label(&player.party) {
                entry["party"] = party.into();
            }
            if let Some(stats) = recent(&player.puuid) {
                entry["recent"] = serde_json::json!({
                    "matches": stats.get("matches").and_then(Value::as_u64).unwrap_or_default(),
                    "kd": rounded(recent_number(&stats, "kd"), 2),
                    "winRate": rounded(recent_number(&stats, "winRate"), 0),
                    "acs": rounded(recent_number(&stats, "acs"), 0),
                    "dpr": rounded(recent_number(&stats, "dpr"), 0),
                });
            }
            entry
        })
        .collect();
    let map = labels.maps.get(&snapshot.map_id.to_ascii_lowercase()).cloned();
    Some(serde_json::json!({
        "phase": phase_label(&snapshot.state),
        "mode": mode_label(&snapshot.queue_id),
        "map": map,
        "players": players,
    }))
}

/// What `.ask` knows about the match you are in, or `None` outside one.
///
/// Reads the roster Live Game already keeps; only when that has lapsed (the
/// window skips polls while you play) does it fetch once. Recent form comes
/// from the stats cache alone, so this never adds match-history requests.
/// `with_skins` adds each player's equipped skins (MCP `get_live_match`);
/// `.ask` leaves them out to keep its prompt short.
pub(crate) async fn ask_game_context(app: &AppHandle, with_skins: bool) -> Option<String> {
    let deadline = tokio::time::Instant::now() + ASK_CONTEXT_TIMEOUT;
    let snapshot = live_template_snapshot(app, deadline).await?;
    let plan = TemplatePlan {
        needs_content: true,
        ..TemplatePlan::default()
    };
    let labels = load_content_labels(&plan, deadline).await.unwrap_or_default();
    let stats = app.state::<live::LiveStatsCache>();
    let mut context = ask_context(&snapshot, &labels, |puuid| stats.cached(puuid, &snapshot.queue_id))?;
    ask_context_extras(app, &snapshot, &mut context, with_skins).await;
    Some(context.to_string())
}

/// The roster Live Game keeps (fetched once if it has lapsed), while in agent
/// select or a match; `None` anywhere else.
async fn live_template_snapshot(app: &AppHandle, deadline: tokio::time::Instant) -> Option<TemplateSnapshot> {
    let stored = match app.state::<live::LiveCache>().recent_snapshot() {
        Some(stored) => stored,
        None => tokio::time::timeout_at(
            deadline,
            live::live_game_fetch(
                app.clone(),
                app.state::<RiotState>(),
                app.state::<live::LiveCache>(),
                app.state::<LivePartyHistoryCache>(),
            ),
        )
        .await
        .ok()?
        .ok()?,
    };
    let snapshot = TemplateSnapshot::from_value(&stored)?;
    matches!(snapshot.state.as_str(), "pregame" | "coregame").then_some(snapshot)
}

/// MCP's additions to the `.ask` context (skins, names, encounters) and the
/// live score, which `.ask` gets too.
async fn ask_context_extras(app: &AppHandle, snapshot: &TemplateSnapshot, context: &mut Value, with_skins: bool) {
    // ask_context lists players in snapshot order, so the two zip together.
    if with_skins {
        if let Some((weapons, skins)) = super::mcp_cosmetics::skin_names().await {
            if let Some(rows) = context["players"].as_array_mut() {
                for (row, player) in rows.iter_mut().zip(&snapshot.players) {
                    if !player.weapons.is_empty() {
                        row["skins"] = serde_json::json!(super::mcp_cosmetics::equipped_skins(&player.weapons, &weapons, &skins));
                    }
                }
            }
        }
    }
    // MCP only, after the user's Include player names setting: Riot IDs, except
    // players who hid theirs (shown to their own party, as on Live Game).
    if with_skins && super::mcp::show_names(app) {
        if let Some(rows) = context["players"].as_array_mut() {
            for (row, player) in rows.iter_mut().zip(&snapshot.players) {
                let hidden = player.incognito && !player.in_my_party && !player.is_self;
                if !hidden && !player.game_name.trim().is_empty() {
                    row["riotId"] = if player.tag_line.trim().is_empty() {
                        player.game_name.clone()
                    } else {
                        format!("{}#{}", player.game_name, player.tag_line)
                    }
                    .into();
                }
            }
        }
    }
    // Who you've met in your recent matches (MCP only: may read scoreboards).
    if with_skins {
        let met = super::mcp::recent_encounters(app, None).await;
        if let Some(rows) = context["players"].as_array_mut() {
            for (row, player) in rows.iter_mut().zip(&snapshot.players) {
                if !player.is_self {
                    if let Some(seen) = super::encounters::describe(met.get(&player.puuid)) {
                        row["playedBefore"] = seen.into();
                    }
                }
            }
        }
    }
    // Riot's match APIs carry no live score; the game's own chat presence does.
    if snapshot.state == "coregame" {
        let riot = app.state::<RiotState>();
        let score = tokio::time::timeout(
            Duration::from_secs(2),
            super::friends::fetch_own_match_score(riot.inner()),
        )
        .await
        .ok()
        .flatten();
        if let Some((yours, theirs)) = score {
            context["score"] = serde_json::json!({
                "yourTeam": yours,
                "enemyTeam": theirs,
                "roundsPlayed": yours + theirs,
            });
        }
    }
}

/// Whisper lines stay short: Valorant wraps long ones over each other.
pub(crate) const WHISPER_LINE_LIMIT: usize = 80;

/// `.who`: a header and one line per player in agent select or the match,
/// from the roster Live Game already keeps (no extra requests). Riot IDs are
/// shown except for players who hid theirs outside your party.
pub(crate) async fn who_lines(app: &AppHandle) -> Vec<String> {
    let deadline = tokio::time::Instant::now() + ASK_CONTEXT_TIMEOUT;
    let Some(snapshot) = live_template_snapshot(app, deadline).await else {
        return vec!["Not in agent select or a match right now.".into()];
    };
    let plan = TemplatePlan {
        needs_content: true,
        ..TemplatePlan::default()
    };
    let labels = load_content_labels(&plan, deadline).await.unwrap_or_default();
    let stats = app.state::<live::LiveStatsCache>();
    match ask_context(&snapshot, &labels, |puuid| stats.cached(puuid, &snapshot.queue_id)) {
        Some(context) => format_who(&context, &snapshot),
        None => vec!["The roster isn't loaded yet. Try again in a few seconds.".into()],
    }
}

fn format_who(context: &Value, snapshot: &TemplateSnapshot) -> Vec<String> {
    let text = |value: &Value, key: &str| -> Option<String> {
        value.get(key).and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_owned)
    };
    let header: Vec<String> = ["phase", "map", "mode"].iter().filter_map(|key| text(context, key)).collect();
    let mut lines = vec![header.join(" - ")];
    let rows = context.get("players").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    // ask_context lists players in snapshot order, so the two zip together.
    for (row, player) in rows.iter().zip(&snapshot.players) {
        let mut line = player_label(row, player);
        line.push(':');
        if let Some(agent) = text(row, "agent") {
            line.push_str(&format!(" {agent},"));
        }
        let rank = text(row, "rank").unwrap_or_else(|| "Unrated".into());
        line.push_str(&format!(" {rank}"));
        if let Some(rr) = row.get("rr").and_then(Value::as_u64) {
            line.push_str(&format!(" {rr}RR"));
        }
        // A peak only says something when it is a real rank above the current one.
        if player.peak_tier >= 3 && player.peak_tier > player.current_tier {
            if let Some(peak) = text(row, "peakRank") {
                line.push_str(&format!(", peak {peak}"));
            }
        }
        let party: String = player.party.chars().filter(char::is_ascii_digit).collect();
        if !party.is_empty() {
            line.push_str(&format!(", party {party}"));
        }
        if let Some(recent) = row.get("recent") {
            if let (Some(kd), Some(win_rate)) = (
                recent.get("kd").and_then(Value::as_f64),
                recent.get("winRate").and_then(Value::as_f64),
            ) {
                line.push_str(&format!(", K/D {kd:.2} WR {win_rate:.0}%"));
            }
        }
        lines.push(clip_line(&line, WHISPER_LINE_LIMIT));
    }
    lines
}

/// "You", or "Ally 1 Duo#TW" / "Enemy 2": the `.ask` label plus the Riot ID,
/// left out for players who hid theirs outside your party.
fn player_label(row: &Value, player: &TemplatePlayer) -> String {
    let mut label = row.get("player").and_then(Value::as_str).unwrap_or("?").to_string();
    let hidden = player.incognito && !player.in_my_party && !player.is_self;
    if !player.is_self && !hidden && !player.game_name.trim().is_empty() {
        label.push(' ');
        label.push_str(player.game_name.trim());
        if !player.tag_line.trim().is_empty() {
            label.push('#');
            label.push_str(player.tag_line.trim());
        }
    }
    label
}

/// `/met`: players in agent select or the match who were in your last 10
/// matches, with how often they were with or against you. Uses the cached
/// "Played before" tally (Matches cache scoreboards).
pub(crate) async fn met_lines(app: &AppHandle) -> Vec<String> {
    let deadline = tokio::time::Instant::now() + ASK_CONTEXT_TIMEOUT;
    let Some(snapshot) = live_template_snapshot(app, deadline).await else {
        return vec!["Not in agent select or a match right now.".into()];
    };
    let Some(context) = ask_context(&snapshot, &ContentLabels::default(), |_| None) else {
        return vec!["The roster isn't loaded yet. Try again in a few seconds.".into()];
    };
    let met = super::mcp::recent_encounters(app, None).await;
    format_met(&context, &snapshot, |puuid| met.get(puuid).cloned(), super::store::now_ms())
}

fn format_met(
    context: &Value,
    snapshot: &TemplateSnapshot,
    met: impl Fn(&str) -> Option<super::encounters::Encounter>,
    now_ms: u64,
) -> Vec<String> {
    let rows = context.get("players").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let mut lines = Vec::new();
    // ask_context lists players in snapshot order, so the two zip together.
    for (row, player) in rows.iter().zip(&snapshot.players) {
        if player.is_self {
            continue;
        }
        let Some(seen) = met(&player.puuid).filter(|seen| seen.with + seen.against > 0) else {
            continue;
        };
        let mut parts = Vec::new();
        if seen.with > 0 {
            parts.push(format!("with you {}x", seen.with));
        }
        if seen.against > 0 {
            parts.push(format!("against you {}x", seen.against));
        }
        if let Some(when) = super::quick_stats::ago(seen.last_start_millis, now_ms) {
            parts.push(format!("last {when}"));
        }
        lines.push(clip_line(&format!("{}: {}", player_label(row, player), parts.join(", ")), WHISPER_LINE_LIMIT));
    }
    if lines.is_empty() {
        return vec!["Nobody here was in your last 10 matches.".into()];
    }
    lines.insert(0, "Played before (your last 10 matches):".into());
    lines
}

/// Cuts `line` to `limit` characters, ending in "..." when it was longer.
pub(crate) fn clip_line(line: &str, limit: usize) -> String {
    if line.chars().count() <= limit {
        return line.to_string();
    }
    let kept: String = line.chars().take(limit.saturating_sub(3)).collect();
    format!("{}...", kept.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn snapshot() -> TemplateSnapshot {
        TemplateSnapshot::from_value(&json!({
            "success": true,
            "state": "pregame",
            "match": { "mapId": "/Game/Maps/Ascent/Ascent", "queueId": "competitive" },
            "players": [
                { "puuid": "me", "gameName": "Me", "tagLine": "TW", "teamId": "Ally", "characterId": "sage", "level": 184, "currentTier": 18, "currentRR": 62, "isSelf": true, "incognito": false, "party": "Team 1" },
                { "puuid": "ally", "gameName": "Duo", "tagLine": "TW", "teamId": "Ally", "characterId": "sova", "level": 90, "currentTier": 17, "currentRR": 20, "isSelf": false, "incognito": false, "party": "Team 1" },
                { "puuid": "enemy", "gameName": "Enemy", "tagLine": "NA", "teamId": "Enemy", "characterId": "jett", "level": 120, "currentTier": 15, "currentRR": 40, "isSelf": false, "incognito": false },
                { "puuid": "hidden", "gameName": "Hidden", "tagLine": "EU", "teamId": "Enemy", "characterId": "omen", "level": null, "currentTier": 0, "currentRR": 0, "isSelf": false, "incognito": true }
            ]
        }))
        .unwrap()
    }

    #[test]
    fn who_lists_each_player_with_name_agent_rank_and_party() {
        let labels = ContentLabels {
            agents: HashMap::from([("sage".into(), "Sage".into()), ("sova".into(), "Sova".into())]),
            maps: HashMap::from([("/game/maps/ascent/ascent".into(), "Ascent".into())]),
        };
        let snapshot = snapshot();
        let context = ask_context(&snapshot, &labels, |_| None).unwrap();
        let lines = format_who(&context, &snapshot);
        assert_eq!(lines[0], "Agent Select - Ascent - Competitive");
        assert_eq!(lines[1], "You: Sage, Diamond 1 62RR, party 1");
        assert_eq!(lines[2], "Ally 1 Duo#TW: Sova, Platinum 3 20RR, party 1");
    }

    #[test]
    fn who_hides_names_players_hid_outside_your_party() {
        let snapshot = snapshot();
        let context = ask_context(&snapshot, &ContentLabels::default(), |_| None).unwrap();
        let lines = format_who(&context, &snapshot);
        assert!(lines[4].starts_with("Enemy 2:"), "{}", lines[4]);
        assert!(!lines.iter().any(|line| line.contains("Hidden#EU")));
    }

    #[test]
    fn met_lists_only_players_you_played_with_or_against() {
        let snapshot = snapshot();
        let context = ask_context(&snapshot, &ContentLabels::default(), |_| None).unwrap();
        let hour = 3_600_000;
        let lines = format_met(
            &context,
            &snapshot,
            |puuid| match puuid {
                "ally" => Some(super::super::encounters::Encounter { with: 2, against: 0, last_match_id: "m1".into(), last_start_millis: 0 }),
                "hidden" => Some(super::super::encounters::Encounter { with: 0, against: 1, last_match_id: "m2".into(), last_start_millis: 0 }),
                // Your own row never counts.
                "me" => Some(super::super::encounters::Encounter { with: 9, against: 0, last_match_id: "m3".into(), last_start_millis: 0 }),
                _ => None,
            },
            5 * hour,
        );
        assert_eq!(
            lines,
            [
                "Played before (your last 10 matches):",
                "Ally 1 Duo#TW: with you 2x, last 5 h ago",
                "Enemy 2: against you 1x, last 5 h ago",
            ]
        );
    }

    #[test]
    fn met_says_when_nobody_was_met() {
        let snapshot = snapshot();
        let context = ask_context(&snapshot, &ContentLabels::default(), |_| None).unwrap();
        assert_eq!(
            format_met(&context, &snapshot, |_| None, 0),
            ["Nobody here was in your last 10 matches."]
        );
    }

    #[test]
    fn clip_line_marks_cut_lines() {
        assert_eq!(clip_line("short", 10), "short");
        assert_eq!(clip_line("abcdefghijkl", 8), "abcde...");
    }

    #[test]
    fn ask_context_labels_players_without_names_or_ids() {
        let labels = ContentLabels {
            agents: HashMap::from([("sage".into(), "Sage".into()), ("jett".into(), "Jett".into())]),
            maps: HashMap::from([("/game/maps/ascent/ascent".into(), "Ascent".into())]),
        };
        let context = ask_context(&snapshot(), &labels, |puuid| {
            (puuid == "enemy").then(|| json!({ "matches": 5, "kd": 1.2421, "winRate": 54.4, "acs": 238.4, "dpr": 151.0 }))
        })
        .unwrap();

        assert_eq!(context["phase"], "Agent Select");
        assert_eq!(context["map"], "Ascent");
        assert_eq!(context["mode"], "Competitive");
        let players = context["players"].as_array().unwrap();
        let names: Vec<_> = players.iter().map(|player| player["player"].as_str().unwrap()).collect();
        assert_eq!(names, ["You", "Ally 1", "Enemy 1", "Enemy 2"]);
        assert_eq!(players[0]["agent"], "Sage");
        assert_eq!(players[0]["rank"], "Diamond 1");
        assert_eq!(players[0]["rr"], 62);
        assert!(players[0].get("premadeWithYou").is_none());
        assert_eq!(players[1]["premadeWithYou"], false);
        assert_eq!(players[0]["party"], "🔵 Party 1");
        assert_eq!(players[1]["party"], "🔵 Party 1");
        assert!(players[2].get("party").is_none());
        assert!(players[2].get("premadeWithYou").is_none());
        assert_eq!(players[2]["recent"], json!({ "matches": 5, "kd": 1.24, "winRate": 54.0, "acs": 238.0, "dpr": 151.0 }));
        assert!(players[3].get("rr").is_none() && players[3].get("recent").is_none());

        let text = context.to_string();
        for leaked in ["Me", "Duo", "TW", "Hidden", "\"me\"", "\"ally\"", "\"enemy\""] {
            assert!(!text.contains(leaked), "{leaked} reached the AI context: {text}");
        }
    }

    #[test]
    fn ask_context_needs_you_in_the_roster() {
        let mut snapshot = snapshot();
        snapshot.players.retain(|player| !player.is_self);
        assert!(ask_context(&snapshot, &ContentLabels::default(), |_| None).is_none());
    }

    #[test]
    fn resolves_personal_team_and_match_values_from_fixed_context() {
        let snapshot = snapshot();
        let recent = HashMap::from([
            (
                "me".into(),
                json!({ "matches": 5, "kills": 86, "deaths": 73, "assists": 26, "kd": 1.178, "winRate": 60.0, "acs": 226.2, "dpr": 147.4 }),
            ),
            (
                "enemy".into(),
                json!({ "matches": 5, "kills": 82, "deaths": 66, "assists": 24, "kd": 1.242, "winRate": 54.0, "acs": 238.0, "dpr": 151.0 }),
            ),
        ]);
        let labels = ContentLabels {
            agents: HashMap::from([
                ("sage".into(), "Sage".into()),
                ("sova".into(), "Sova".into()),
                ("jett".into(), "Jett".into()),
                ("omen".into(), "Omen".into()),
            ]),
            maps: HashMap::from([("/game/maps/ascent/ascent".into(), "Ascent".into())]),
        };
        let values = values_from_context(&snapshot, &recent, &labels);

        assert_eq!(values["my_name"], "Me#TW");
        assert_eq!(values["my_agent"], "Sage");
        assert_eq!(values["my_rank"], "Diamond 1");
        assert_eq!(values["my_rr"], "62");
        assert_eq!(values["my_level"], "184");
        assert_eq!(values["my_kda"], "17.2/14.6/5.2");
        assert_eq!(values["enemy_team_kd"], "1.24");
        assert_eq!(values["enemy_team_kda"], "16.4/13.2/4.8");
        assert_eq!(values["enemy_team_agents"], "Jett, Omen");
        assert_eq!(values["enemy_team_count"], "2");
        assert_eq!(values["enemy_team_names"], "Enemy#NA");
        assert_eq!(values["map"], "Ascent");
        assert_eq!(values["mode"], "Competitive");
        assert_eq!(mode_label("ggteam"), "Escalation");
        assert_eq!(mode_label("hurm"), "Team Deathmatch");
        assert_eq!(mode_label("deathmatch"), "Deathmatch");
        assert_eq!(mode_label("skirmish2v2"), "Skirmish 2v2");
        assert_eq!(mode_label("Skirmish"), "Skirmish");
        assert_eq!(mode_label(""), "Custom");
        // An id we have never seen prints as-is rather than as a wrong guess.
        assert_eq!(mode_label("brandnewmode"), "brandnewmode");
        assert_eq!(values["phase"], "Agent Select");
        assert_eq!(values["roster_count"], "4");
        assert_eq!(
            values["enemy_top_player"],
            "Jett (Platinum 1, K/D 1.24, ACS 238, WR 54%)"
        );
        assert_eq!(values["enemy_parties"], "All solo");
        let enemy_lines: Vec<_> = values["enemy_team_roster"].lines().collect();
        assert_eq!(enemy_lines.len(), 2);
        assert!(enemy_lines.iter().any(|line| line.contains("Jett: Plat 1") && line.contains("K/D 1.24 ACS 238 WR 54%")));
        assert!(values["ally_team_roster"].contains("Sage (You): Dia 1 62RR"));
        assert_eq!(values["enemy_sweaty"], "None spotted");
    }

    #[test]
    fn sweaty_detection_flags_smurfs_peak_gaps_and_high_carry_form() {
        let mut snap = snapshot();
        // Make enemy Jett a low-level smurf with high KD/ACS, and enemy Omen a big peak-rank gap.
        for player in &mut snap.players {
            if player.puuid == "enemy" {
                player.level = Some(24);
                player.peak_tier = 24; // Immortal 1 peak in Plat 1
            }
            if player.character_id == "omen" {
                player.current_tier = 15;
                player.peak_tier = 22; // Ascendant 2 peak in Plat 1 (+7 gap)
            }
        }
        let recent = HashMap::from([(
            "enemy".into(),
            json!({ "matches": 5, "kills": 110, "deaths": 70, "assists": 20, "kd": 1.57, "winRate": 80.0, "acs": 284.0, "dpr": 182.0 }),
        )]);
        let labels = ContentLabels {
            agents: HashMap::from([
                ("jett".into(), "Jett".into()),
                ("omen".into(), "Omen".into()),
            ]),
            maps: HashMap::new(),
        };
        let values = values_from_context(&snap, &recent, &labels);
        assert!(values["enemy_sweaty"].contains("Jett [Lv24] (K/D 1.57, ACS 284)"));
        assert!(values["enemy_sweaty"].contains("Omen [pk Asc 2]"));
        assert!(values["lobby_sweaty"].contains("[Enemy] Jett [Lv24]"));
        assert!(values["enemy_team_roster"].contains("[!] Jett:"));
        assert!(values["enemy_team_roster"].contains("[!] Omen:"));
    }

    #[test]
    fn partial_stats_use_successful_players_and_empty_samples_stay_missing() {
        let snapshot = snapshot();
        let recent = HashMap::from([(
            "enemy".into(),
            json!({ "matches": 5, "kills": 75, "deaths": 60, "assists": 20, "kd": 1.25, "winRate": 60.0, "acs": 220.0, "dpr": 145.0 }),
        )]);
        let values = values_from_context(&snapshot, &recent, &ContentLabels::default());

        assert_eq!(values["enemy_team_kd"], "1.25");
        assert!(!values.contains_key("ally_team_kd"));
        assert!(!values.contains_key("my_kd"));
    }

    #[test]
    fn own_incognito_flag_does_not_hide_the_local_riot_id() {
        let mut snapshot = snapshot();
        snapshot
            .players
            .iter_mut()
            .find(|player| player.is_self)
            .unwrap()
            .incognito = true;

        let values = values_from_context(&snapshot, &HashMap::new(), &ContentLabels::default());

        assert_eq!(values["my_name"], "Me#TW");
        assert!(values["ally_team_names"].contains("Me#TW"));
        assert!(!values["enemy_team_names"].contains("Hidden#EU"));
    }

    #[test]
    fn recent_request_planning_fetches_only_the_requested_side() {
        let snapshot = snapshot();
        let plan = crate::riot::chat_template::plan_template("{{enemy_team_kd}} {{map}}");
        assert_eq!(
            requested_recent_puuids(&plan, &snapshot),
            vec!["enemy".to_string(), "hidden".to_string()]
        );
    }

    #[test]
    fn a_pregame_without_the_enemy_side_yet_is_not_usable() {
        // Riot publishes the pregame match before the loadouts the enemy team
        // is read from. Sending on that first answer is what produced
        // "N/A - N/A | N/A" the instant agent select opened.
        let ally_only = TemplateSnapshot::from_value(&json!({
            "success": true,
            "state": "pregame",
            "match": { "queueId": "competitive" },
            "players": [
                { "puuid": "me", "teamId": "Ally", "isSelf": true },
                { "puuid": "mate", "teamId": "Ally", "isSelf": false }
            ]
        }))
        .unwrap();
        assert!(!snapshot_is_usable(&ally_only, true));
        // A message that never mentions the enemy can go out immediately.
        assert!(snapshot_is_usable(&ally_only, false));

        let full = TemplateSnapshot::from_value(&json!({
            "success": true,
            "state": "pregame",
            "match": { "queueId": "competitive" },
            "players": [
                { "puuid": "me", "teamId": "Ally", "isSelf": true },
                { "puuid": "foe", "teamId": "Enemy", "isSelf": false }
            ]
        }))
        .unwrap();
        assert!(snapshot_is_usable(&full, true));

        let empty = TemplateSnapshot::from_value(&json!({
            "success": true, "state": "idle", "match": Value::Null, "players": []
        }))
        .unwrap();
        assert!(!snapshot_is_usable(&empty, false));
    }

    #[test]
    fn only_enemy_variables_make_the_send_wait_for_the_other_team() {
        assert!(wants_enemy_data(&chat_template::plan_template(
            "{{enemy_team_rank}}"
        )));
        assert!(wants_enemy_data(&chat_template::plan_template(
            "{{queue}} {{enemy_team_kd}}"
        )));
        assert!(!wants_enemy_data(&chat_template::plan_template(
            "{{queue}} - {{server_name}} {{my_rank}}"
        )));
    }

    #[test]
    fn template_resolution_budget_outlasts_a_cold_pregame_fetch() {
        // A cold pregame resolves a name and an MMR for ten players. At six
        // seconds that fetch was still in flight when the budget expired, and
        // the message rendered every variable as N/A. Agent select lasts far
        // longer than this, so waiting costs nothing that matters.
        assert_eq!(TEMPLATE_RESOLUTION_TIMEOUT, Duration::from_secs(15));
        assert!(TEMPLATE_RESOLUTION_TIMEOUT < Duration::from_secs(60));
        // A 33s compatible-endpoint reply must not render as N/A.
        assert!(crate::ai::REQUEST_TIMEOUT >= Duration::from_secs(45));
    }

    #[test]
    fn start_and_end_templates_render_from_one_shared_snapshot() {
        let messages = vec![
            "Map: {{map}}".to_string(),
            "Players: {{roster_count}}".to_string(),
        ];
        assert_eq!(
            render_custom_messages(
                &messages,
                &snapshot(),
                &HashMap::new(),
                &ContentLabels::default(),
            ),
            vec!["Map: Ascent", "Players: 4"]
        );
    }

    #[test]
    fn content_labels_index_agent_and_map_api_fields() {
        let labels = ContentLabels::from_api(
            &json!({ "data": [{ "uuid": "SAGE-ID", "displayName": "Sage" }] }),
            &json!({ "data": [{
                "uuid": "ASCENT-ID",
                "mapUrl": "/Game/Maps/Ascent/Ascent",
                "displayName": "Ascent"
            }] }),
        );

        assert_eq!(labels.agents["sage-id"], "Sage");
        assert_eq!(labels.maps["ascent-id"], "Ascent");
        assert_eq!(labels.maps["/game/maps/ascent/ascent"], "Ascent");
        assert_eq!(labels.maps["ascent"], "Ascent");
    }

    #[test]
    fn converts_game_pods_to_region_names() {
        for (pod, expected) in [
            ("aresriot.aws-ape1-prod.ap-gp-hongkong-1", "Hong Kong"),
            ("aresriot.aws-apne1-prod.ap-gp-tokyo-1", "Tokyo"),
            ("aresriot.aws-euc1-prod.eu-gp-frankfurt-1", "Frankfurt"),
            ("aresriot.aws-usw2-prod.na-gp-oregon-1", "Oregon"),
            ("aresriot.aws-saeast1-prod.br-gp-saopaulo-1", "Sao Paulo"),
            // Bare tail, no product/cloud prefix.
            ("ap-gp-singapore-2", "Singapore"),
            // Unknown city still reads as a place rather than going blank.
            ("aresriot.aws-apne1-prod.ap-gp-osaka-1", "Osaka"),
        ] {
            assert_eq!(server_display_name(pod), expected, "pod={pod}");
        }
    }

    #[test]
    fn single_word_pod_cities_need_no_table_entry() {
        // The title-case fallback already covers every one-word datacenter, in
        // every shard, so the table only carries names it would get wrong.
        for (pod, expected) in [
            // APAC
            ("ap-gp-tokyo-1", "Tokyo"),
            ("ap-gp-singapore-2", "Singapore"),
            ("ap-gp-mumbai-1", "Mumbai"),
            ("ap-gp-sydney-1", "Sydney"),
            ("ap-gp-jakarta-1", "Jakarta"),
            ("ap-gp-seoul-1", "Seoul"),
            ("ap-gp-taipei-1", "Taipei"),
            ("ap-gp-osaka-1", "Osaka"),
            // EU
            ("eu-gp-frankfurt-1", "Frankfurt"),
            ("eu-gp-london-1", "London"),
            ("eu-gp-paris-1", "Paris"),
            ("eu-gp-madrid-1", "Madrid"),
            ("eu-gp-stockholm-1", "Stockholm"),
            ("eu-gp-warsaw-1", "Warsaw"),
            ("eu-gp-istanbul-1", "Istanbul"),
            ("eu-gp-milan-1", "Milan"),
            ("eu-gp-bahrain-1", "Bahrain"),
            // North America
            ("na-gp-ashburn-1", "Ashburn"),
            ("na-gp-atlanta-1", "Atlanta"),
            ("na-gp-chicago-1", "Chicago"),
            ("na-gp-dallas-1", "Dallas"),
            ("na-gp-oregon-1", "Oregon"),
            ("na-gp-ohio-1", "Ohio"),
        ] {
            assert_eq!(server_display_name(pod), expected, "pod={pod}");
        }
    }

    #[test]
    fn multi_word_pod_cities_come_from_the_table() {
        // Both spellings Riot could use — run together, or split across pod
        // segments — normalize to the same key.
        for (pod, expected) in [
            ("ap-gp-kualalumpur-1", "Kuala Lumpur"),
            ("ap-gp-kuala-lumpur-1", "Kuala Lumpur"),
            ("ap-gp-hochiminh-1", "Ho Chi Minh City"),
            ("eu-gp-telaviv-1", "Tel Aviv"),
            ("na-gp-nvirginia-1", "N. Virginia"),
            ("na-gp-n-virginia-1", "N. Virginia"),
            ("na-gp-losangeles-1", "Los Angeles"),
            ("na-gp-saltlakecity-1", "Salt Lake City"),
            ("br-gp-saopaulo-1", "Sao Paulo"),
            ("latam-gp-mexicocity-1", "Mexico City"),
            ("latam-gp-buenosaires-1", "Buenos Aires"),
        ] {
            assert_eq!(server_display_name(pod), expected, "pod={pod}");
        }
    }

    #[test]
    fn leaves_unparseable_pods_without_a_name() {
        // No `gp` marker, nothing else in the id is reliably a city, so the
        // template renders N/A rather than a half-parsed pod.
        assert_eq!(server_display_name(""), "");
        assert_eq!(server_display_name("local-pod"), "");
        assert_eq!(server_display_name("aresriot.aws-ape1-prod"), "");
        // A `gp` marker with only an index behind it names nothing.
        assert_eq!(server_display_name("ap-gp-1"), "");
    }

    #[test]
    fn server_name_accompanies_the_raw_pod_id() {
        let values = values_from_context(
            &TemplateSnapshot::from_value(&json!({
                "success": true,
                "state": "ingame",
                "match": { "server": "aresriot.aws-ape1-prod.ap-gp-hongkong-1" },
                "players": []
            }))
            .unwrap(),
            &HashMap::new(),
            &ContentLabels::default(),
        );
        // The raw id stays put: existing templates must not change output.
        assert_eq!(values["server"], "ap-gp-hongkong-1");
        assert_eq!(values["server_name"], "Hong Kong");
    }

    #[test]
    fn normalizes_server_from_match_game_pod() {
        let value = json!({
            "success": true,
            "state": "coregame",
            "match": {
                "server": "aresriot.aws-ape1-prod.ap-gp-hongkong-1"
            },
            "players": []
        });
        let snapshot = TemplateSnapshot::from_value(&value).unwrap();
        let values = values_from_context(&snapshot, &HashMap::new(), &ContentLabels::default());
        assert_eq!(values["server"], "ap-gp-hongkong-1");
    }

    #[test]
    fn preserves_undotted_server_and_omits_missing_server() {
        assert_eq!(normalize_server("local-pod"), "local-pod");
        assert_eq!(normalize_server(""), "");
    }

    #[test]
    fn my_values_come_from_the_career_when_no_roster_has_you() {
        let career = serde_json::json!({
            "success": true,
            "puuid": "ME",
            "riotId": "Me#TW",
            "currentSeasonId": "act-2",
            "competitiveSeasons": [
                { "seasonId": "act-1", "tier": 12, "rankedRating": 10 },
                { "seasonId": "act-2", "tier": 18, "rankedRating": 62 }
            ],
            "accountLevel": { "level": 184, "xp": 10 }
        });
        let snapshot = self_snapshot_from_career(&career).expect("career roster");
        assert_eq!(snapshot.queue_id, "competitive");
        let recent = HashMap::from([(
            "me".to_string(),
            serde_json::json!({
                "matches": 2, "kills": 40, "deaths": 20, "assists": 10, "wins": 1,
                "acs": 250.0, "dpr": 150.0,
                "history": [
                    { "startMillis": 1, "agentId": "OLD" },
                    { "startMillis": 2, "agentId": "NEW" }
                ]
            }),
        )]);
        let labels = ContentLabels {
            agents: HashMap::from([("new".to_string(), "Jett".to_string()), ("old".to_string(), "Sage".to_string())]),
            ..ContentLabels::default()
        };
        let values = values_from_context(&snapshot, &recent, &labels);
        assert_eq!(values["my_name"], "Me#TW");
        assert_eq!(values["my_rank"], rank_label(18));
        assert_eq!(values["my_rr"], "62");
        assert_eq!(values["my_level"], "184");
        assert_eq!(values["my_agent"], "Jett");
        assert_eq!(values["my_kd"], "2");
        assert!(self_snapshot_from_career(&serde_json::json!({ "success": true })).is_none());
    }
}

#[cfg(test)]
mod ai_sanitizer_tests {
    use super::*;
    #[test]
    fn sanitizes_chat_line() {
        assert_eq!(sanitize_ai_line("  `\"hi\n there\"`  "), "hi there");
        assert_eq!(
            sanitize_ai_line(&"\u{4f60}".repeat(250)).chars().count(),
            200
        );
    }

    #[test]
    fn strips_links_and_citations() {
        assert_eq!(
            sanitize_ai_line(
                "Act 5 ends on October 14, 2026 [source](https://wiki.playvalorant.com/en-us/Season_2026:_Act_5). \
                 For the session ended error, restart the Riot Client or check for a suspension \
                 [source](https://support.riotgames.com/en-us/valorant/performance/error-codes-and-solutions-in-valorant)."
            ),
            "Act 5 ends on October 14, 2026. For the session ended error, restart the Riot Client or check for a suspension."
        );
        assert_eq!(
            sanitize_ai_line("Play Viper ([wiki.playvalorant.com](https://wiki.playvalorant.com/Viper)) on Breeze[1]."),
            "Play Viper on Breeze."
        );
        assert_eq!(
            sanitize_ai_line("Read the [patch notes](https://playvalorant.com/news) (https://x.com/a)."),
            "Read the patch notes."
        );
        assert_eq!(sanitize_ai_line("[1] [Ally 2] is [ahead]"), "[Ally 2] is [ahead]");
    }
}

fn sanitize_ai_line(text: &str) -> String {
    clean_ai_line(text, 200)
}

/// One chat-safe line: links and citations removed, whitespace collapsed,
/// wrapping quotes dropped, capped.
pub(crate) fn clean_ai_line(text: &str, max_chars: usize) -> String {
    let text = strip_markdown_links(text);
    let mut words: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let start = word.len() - word.trim_start_matches(['(', '<']).len();
        let core = word[start..].trim_end_matches([')', '>', '.', ',', ';', ':', '!', '?']);
        if !is_url(core) {
            words.push(word.to_string());
            continue;
        }
        // Chat cannot open a bare URL; keep only the sentence punctuation after it.
        let trailing: String = word[start + core.len()..]
            .chars()
            .filter(|c| !matches!(c, ')' | '>'))
            .collect();
        match words.last_mut() {
            Some(last) => last.push_str(&trailing),
            None if !trailing.is_empty() => words.push(trailing),
            None => {}
        }
    }
    words
        .join(" ")
        .trim_matches(['\"', '\'', '`'])
        .trim()
        .chars()
        .take(max_chars)
        .collect()
}

/// Replaces `[label](url)` with its label, and drops citation links such as
/// `[source](url)` or `([example.com](url))` and footnotes such as `[1]`.
fn strip_markdown_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find(['[', ']']).filter(|&i| after[i..].starts_with(']')) else {
            out.push('[');
            rest = after;
            continue;
        };
        let label = &after[..close];
        let tail = &after[close + 1..];
        let link = tail
            .strip_prefix('(')
            .and_then(|target| target.find(')').map(|end| (&target[..end], &target[end + 1..])))
            .filter(|(target, _)| is_url(target.trim()));
        match link {
            Some((_, next)) if !is_citation_label(label) => {
                out.push_str(label);
                rest = next;
                continue;
            }
            Some((_, next)) => rest = next,
            None if is_footnote(label) => rest = tail,
            None => {
                out.push('[');
                rest = after;
                continue;
            }
        }
        // A dropped citation leaves no gap before punctuation or empty "()".
        out.truncate(out.trim_end().len());
        if out.ends_with('(') && rest.starts_with(')') {
            out.pop();
            rest = &rest[1..];
            out.truncate(out.trim_end().len());
        }
    }
    out.push_str(rest);
    out
}

fn is_url(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    ["http://", "https://", "www."]
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

fn is_footnote(label: &str) -> bool {
    label.chars().any(|c| c.is_ascii_digit())
        && label.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | ' ' | '-'))
}

fn is_citation_label(label: &str) -> bool {
    let label = label.trim().to_lowercase();
    label.is_empty()
        || is_footnote(&label)
        || is_url(&label)
        || matches!(
            label.as_str(),
            "source" | "sources" | "link" | "ref" | "reference" | "citation" | "here" | "wiki"
        )
        // A bare domain such as `wiki.playvalorant.com`.
        || (!label.contains(char::is_whitespace) && label.trim_end_matches('.').contains('.'))
}

async fn expand_ai_messages(messages: Vec<String>) -> Vec<String> {
    let mut expanded = Vec::with_capacity(messages.len());
    for mut message in messages {
        let blocks = chat_template::ai_blocks(&message);
        let mut jobs = tokio::task::JoinSet::new();
        for (index, (_, prompt)) in blocks.iter().take(3).enumerate() {
            let prompt = prompt.clone();
            jobs.spawn(async move {
                let text = match crate::ai::complete(crate::ai::AiRequest {
                    feature: crate::ai::AiFeature::Bot,
                    system: crate::ai::prompts::BOT_LINE,
                    prompt: &prompt,
                    // 120 characters of Korean or Chinese can need more than
                    // 120 tokens; the line is capped by characters afterwards.
                    max_tokens: 200,
                    timeout: crate::ai::REQUEST_TIMEOUT,
                })
                .await
                {
                    Ok(text) => {
                        let text = sanitize_ai_line(&text);
                        if text.is_empty() {
                            "N/A".into()
                        } else {
                            text
                        }
                    }
                    Err(error) => {
                        log::warn!("Bot AI block failed: {}", error.code());
                        "N/A".into()
                    }
                };
                (index, text)
            });
        }
        let mut results = vec!["N/A".to_string(); blocks.len()];
        while let Some(result) = jobs.join_next().await {
            if let Ok((index, text)) = result {
                results[index] = text;
            }
        }
        for ((span, _), text) in blocks.into_iter().zip(results).rev() {
            message.replace_range(span, &text);
        }
        expanded.push(message);
    }
    expanded
}
