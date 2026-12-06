//! Friends list for the Friends tab.
//!
//! Three local Riot Client endpoints feed this:
//!   * `/chat/v4/friends`        — the roster (name, tag, region, last seen)
//!   * `/chat/v4/friendrequests` — pending invites, `subscription` marks direction
//!   * `/chat/v4/presences`      — who is online, plus a base64 `private` blob
//!     carrying the VALORANT-specific detail (queue, session state, live score,
//!     party, player card, competitive tier).
//!
//! A friend with no matching presence entry is offline. An entry is not proof
//! of being online, though: its `state` can be `offline` (appearing offline)
//! or `mobile` (phone app only), and those count as offline too.

use crate::riot::error::RiotError;
use crate::riot::client::{self as riot_client, RiotState};
use base64::Engine;
use serde_json::{json, Value};
use std::collections::HashMap;
use tauri::State;

fn first_str<'a>(values: impl IntoIterator<Item = Option<&'a Value>>) -> String {
    for value in values {
        if let Some(s) = value.and_then(|v| v.as_str()) {
            if !s.trim().is_empty() {
                return s.to_string();
            }
        }
    }
    String::new()
}

/// Presence ids arrive as `<puuid>@<region>.pvp.net`; the roster uses the bare
/// puuid. Strip the domain and case-fold so the two can be joined.
fn id_root(value: &str) -> String {
    value.split('@').next().unwrap_or(value).to_lowercase()
}

fn decode_blob(value: &str) -> Value {
    base64::engine::general_purpose::STANDARD
        .decode(value)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(json!({}))
}

fn display_name(game_name: &str, tag_line: &str, puuid: &str) -> String {
    if game_name.is_empty() {
        return puuid.to_string();
    }
    if tag_line.is_empty() {
        return game_name.to_string();
    }
    format!("{game_name}#{tag_line}")
}

/// The VALORANT slice of a presence, or `null` for friends who are online in
/// another Riot product (League, the client itself) or not online at all.
fn valorant_presence(presence: &Value) -> Option<Value> {
    // Gate on the product, not just on the blob existing: League presences also
    // carry a `private` field (it decodes to `{}`, but don't rely on that).
    if first_str([presence.get("product")]) != "valorant" {
        return None;
    }
    let private = presence.get("private").and_then(|v| v.as_str())?;
    let blob = decode_blob(private);
    if !blob.is_object() || blob.as_object().map(|o| o.is_empty()).unwrap_or(true) {
        return None;
    }

    let match_data = blob.get("matchPresenceData").cloned().unwrap_or(json!({}));
    let player = blob.get("playerPresenceData").cloned().unwrap_or(json!({}));
    // Current clients nest the party fields, the live score included, under
    // partyPresenceData; older ones put them at the blob root.
    let party = blob.get("partyPresenceData").cloned().unwrap_or(json!({}));
    let party_field = |key: &str| party.get(key).or_else(|| blob.get(key)).cloned();

    // `queueId` / `sessionLoopState` live under matchPresenceData on current
    // clients but sat at the blob root on older ones — check both.
    let queue_id = first_str([match_data.get("queueId"), blob.get("queueId")]);
    let session_loop_state = first_str([
        match_data.get("sessionLoopState"),
        blob.get("sessionLoopState"),
    ]);
    let provisioning_flow = first_str([
        match_data.get("provisioningFlow"),
        blob.get("provisioningFlow"),
    ]);

    Some(json!({
        "queueId": queue_id,
        "sessionLoopState": session_loop_state,
        "provisioningFlow": provisioning_flow,
        "matchMap": first_str([match_data.get("matchMap")]),
        "allyScore": party_field("partyOwnerMatchScoreAllyTeam").and_then(|v| v.as_i64()),
        "enemyScore": party_field("partyOwnerMatchScoreEnemyTeam").and_then(|v| v.as_i64()),
        "partyId": first_str([party.get("partyId"), blob.get("partyId")]),
        "partySize": party_field("partySize").and_then(|v| v.as_i64()),
        "maxPartySize": party_field("maxPartySize").and_then(|v| v.as_i64()),
        "isIdle": blob.get("isIdle").and_then(|v| v.as_bool()).unwrap_or(false),
        // Current clients nest these under playerPresenceData; older ones put
        // them at the blob root (as the Chat friend list also reads them).
        "playerCardId": first_str([player.get("playerCardId"), blob.get("playerCardId")]),
        "competitiveTier": player
            .get("competitiveTier")
            .or_else(|| blob.get("competitiveTier"))
            .and_then(|v| v.as_i64()),
        "accountLevel": player
            .get("accountLevel")
            .or_else(|| blob.get("accountLevel"))
            .and_then(|v| v.as_i64()),
    }))
}

/// The live round score from the player's own chat presence: the game puts
/// `partyOwnerMatchScoreAllyTeam` / `...EnemyTeam` in the presence it sends
/// (the same field friends' scores come from), and the Riot Client's local
/// presence list includes the signed-in player. `(yours, theirs)`, only while
/// the presence says the player is in a match.
pub(crate) fn own_match_score(presences: &[Value], puuid: &str) -> Option<(i64, i64)> {
    presences
        .iter()
        .filter(|presence| {
            id_root(&first_str([presence.get("puuid"), presence.get("pid")])).eq_ignore_ascii_case(puuid)
        })
        .filter_map(valorant_presence)
        .find_map(|game| {
            let in_game = game
                .get("sessionLoopState")
                .and_then(Value::as_str)
                .is_some_and(|state| state.eq_ignore_ascii_case("INGAME"));
            let ally = game.get("allyScore").and_then(Value::as_i64)?;
            let enemy = game.get("enemyScore").and_then(Value::as_i64)?;
            in_game.then_some((ally, enemy))
        })
}

/// [`own_match_score`] from the Riot Client's current presences.
pub(crate) async fn fetch_own_match_score(riot: &RiotState) -> Option<(i64, i64)> {
    let puuid = riot_client::get_tokens(riot, false)
        .await
        .ok()?
        .get("subject")
        .and_then(Value::as_str)?
        .to_string();
    let presences = riot_client::get_presences(riot).await.ok()?;
    own_match_score(&presences, &puuid)
}

/// The lowercase PUUID a presence entry belongs to.
pub(crate) fn presence_puuid(presence: &Value) -> Option<String> {
    let id = id_root(&first_str([presence.get("puuid"), presence.get("pid")]));
    (!id.is_empty()).then(|| id.to_ascii_lowercase())
}

/// [`valorant_presence`] for other modules (friend watching).
pub(crate) fn valorant_presence_public(presence: &Value) -> Option<Value> {
    valorant_presence(presence)
}

/// Whether a presence entry means the friend is really online. The presences
/// list also carries `offline` (someone appearing offline, or the entry Riot
/// keeps after they quit) and `mobile` (only the Riot phone app), and counting
/// those showed such friends as online. Same states the chat presence tracker
/// accepts; an entry with no state at all keeps the old "present = online".
fn presence_is_online(presence: &Value) -> bool {
    let state = first_str([presence.get("state")]).to_ascii_lowercase();
    matches!(state.as_str(), "" | "chat" | "away" | "dnd" | "online")
}

/// How much a presence entry is worth when one player has several. Higher wins.
/// An online entry always beats an offline/mobile one. Among those, a game
/// presence carries the `private` blob; the `riot_client` launcher entry
/// carries nothing and must never displace it.
fn presence_rank(presence: &Value) -> u8 {
    let product = first_str([presence.get("product")]);
    let has_private = presence
        .get("private")
        .and_then(|v| v.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);

    let kind = match (product.as_str(), has_private) {
        ("valorant", true) => 4,
        (_, true) => 3, // in another Riot game
        ("riot_client", _) => 1,
        _ => 2,
    };
    if presence_is_online(presence) {
        kind + 10
    } else {
        kind
    }
}

fn normalize_request(request: &Value) -> Option<Value> {
    let puuid = first_str([request.get("puuid"), request.get("pid")]);
    let game_name = first_str([request.get("game_name"), request.get("gameName")]);
    let tag_line = first_str([request.get("game_tag"), request.get("gameTag")]);
    if puuid.is_empty() && game_name.is_empty() {
        return None;
    }
    // "pending_in" = they invited us, "pending_out" = we invited them.
    let subscription = first_str([request.get("subscription")]);
    let direction = if subscription == "pending_out" {
        "outgoing"
    } else {
        "incoming"
    };

    Some(json!({
        "puuid": id_root(&puuid),
        "gameName": game_name,
        "tagLine": tag_line,
        "displayName": display_name(&game_name, &tag_line, &puuid),
        "region": first_str([request.get("region")]),
        "direction": direction,
        "note": first_str([request.get("note")]),
    }))
}

#[tauri::command]
pub async fn friends_get(riot: State<'_, RiotState>) -> Result<Value, ()> {
    let result: Result<Value, RiotError> = async {
        // The roster is the only hard requirement; presences and requests are
        // best-effort so a hiccup in either still renders a usable list.
        let friends_payload = riot_client::get_friends(&riot).await?;
        let presences_payload = riot_client::get_presences(&riot).await.unwrap_or_default();
        let requests_payload = riot_client::get_friend_requests(&riot)
            .await
            .unwrap_or_default();

        // A player has ONE presence entry per running Riot product, so someone in
        // a VALORANT match shows up twice: once as `valorant` (with the `private`
        // blob) and once as `riot_client` (empty, from the launcher sitting in the
        // background). Keeping whichever arrives last would randomly discard the
        // game presence and drop in-game friends off the list entirely — pick the
        // most informative entry instead.
        let mut presences: HashMap<String, &Value> = HashMap::new();
        for presence in &presences_payload {
            let puuid = first_str([presence.get("puuid"), presence.get("pid")]);
            if puuid.is_empty() {
                continue;
            }
            presences
                .entry(id_root(&puuid))
                .and_modify(|existing| {
                    if presence_rank(presence) > presence_rank(existing) {
                        *existing = presence;
                    }
                })
                .or_insert(presence);
        }

        let empty = json!({});
        let mut friends: Vec<Value> = friends_payload
            .iter()
            .filter_map(|friend| {
                let puuid = first_str([friend.get("puuid"), friend.get("pid")]);
                let game_name = first_str([friend.get("game_name"), friend.get("gameName")]);
                let tag_line = first_str([friend.get("game_tag"), friend.get("gameTag")]);
                if puuid.is_empty() && game_name.is_empty() {
                    return None;
                }

                let presence = presences.get(&id_root(&puuid)).copied().unwrap_or(&empty);
                let has_presence = (presence.get("puuid").is_some()
                    || presence.get("pid").is_some())
                    && presence_is_online(presence);
                let state = first_str([presence.get("state")]);
                let product = first_str([presence.get("product")]);
                let valorant = valorant_presence(presence);

                // `product` alone only says which client is open — 39 friends can
                // report "league_of_legends" while merely sitting in the launcher.
                // A *present* `private` field is what marks someone as actually in
                // the game, and it's how the Riot Client itself decides which
                // friends to list under a game heading. (For non-VALORANT products
                // the field decodes to `{}`, so test the field, not the contents.)
                let playing = presence
                    .get("private")
                    .and_then(|v| v.as_str())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);

                Some(json!({
                    "puuid": id_root(&puuid),
                    "gameName": game_name,
                    "tagLine": tag_line,
                    "displayName": display_name(&game_name, &tag_line, &puuid),
                    "region": first_str([friend.get("region")]),
                    "note": first_str([friend.get("note")]),
                    "lastOnline": friend.get("last_online_ts").and_then(|v| v.as_i64()),
                    // "chat" = online, "away" = idle, "dnd" = busy (VALORANT sets
                    // this in-match), "mobile" = phone app.
                    "state": state,
                    "product": product,
                    "isOnline": has_presence,
                    "playing": playing,
                    "valorant": valorant,
                }))
            })
            .collect();

        // Injected before the sort so the bot lands in alphabetical order like
        // any other friend, rather than pinned to the end.
        friends.sort_by(|a, b| {
            let name = |v: &Value| {
                v.get("displayName")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_lowercase()
            };
            name(a).cmp(&name(b))
        });

        let requests: Vec<Value> = requests_payload
            .iter()
            .filter_map(normalize_request)
            .collect();

        Ok(json!({
            "success": true,
            "friends": friends,
            "requests": requests,
            "fetchedAt": now_iso(),
        }))
    }
    .await;

    Ok(match result {
        Ok(value) => value,
        Err(e) => {
            let code = if riot_client::is_login_required_error(&e) {
                json!("loginRequired")
            } else {
                json!(e.code())
            };
            json!({ "success": false, "code": code, "error": e })
        }
    })
}

fn now_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, m, d, h, mi, s) = crate::util_time::civil_from_unix_secs(secs);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// Stars or unstars a friend for match notifications (`args: [puuid, watch]`).
/// Returns the watched PUUIDs.
#[tauri::command]
pub fn friends_watch_set(args: Vec<Value>, config: State<'_, crate::store::ConfigStore>) -> Value {
    let Some(puuid) = args.first().and_then(Value::as_str).map(|id| id_root(id).to_ascii_lowercase()).filter(|id| !id.is_empty()) else {
        return json!({ "success": false, "error": "No friend given." });
    };
    let watch = args.get(1).and_then(Value::as_bool).unwrap_or(true);
    let mut list = crate::friend_watch::watched(&config);
    list.retain(|id| *id != puuid);
    if watch {
        list.push(puuid);
    }
    match config.try_set(crate::friend_watch::CONFIG_KEY, json!(list)) {
        Ok(()) => json!({ "success": true, "watched": list }),
        Err(error) => json!({ "success": false, "error": error }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(state: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(
            json!({
                "matchPresenceData": { "sessionLoopState": state, "queueId": "unrated" },
                "partyOwnerMatchScoreAllyTeam": 7,
                "partyOwnerMatchScoreEnemyTeam": 5,
            })
            .to_string(),
        )
    }

    #[test]
    fn own_score_comes_from_the_players_in_game_presence() {
        let presences = vec![
            json!({ "puuid": "friend", "product": "valorant", "private": blob("INGAME") }),
            json!({ "puuid": "ME", "product": "riot_client" }),
            json!({ "pid": "me@ap1.pvp.net", "product": "valorant", "private": blob("INGAME") }),
        ];
        assert_eq!(own_match_score(&presences, "me"), Some((7, 5)));
        let menus = vec![json!({ "puuid": "me", "product": "valorant", "private": blob("MENUS") })];
        assert_eq!(own_match_score(&menus, "me"), None);
        assert_eq!(own_match_score(&presences, "nobody"), None);
    }

    #[test]
    fn the_score_is_read_from_party_presence_data_on_current_clients() {
        let nested = base64::engine::general_purpose::STANDARD.encode(
            json!({
                "matchPresenceData": { "sessionLoopState": "INGAME", "queueId": "competitive", "matchMap": "/Game/Maps/Bonsai/Bonsai" },
                "partyPresenceData": {
                    "partyId": "party-1", "partySize": 2, "maxPartySize": 5,
                    "partyOwnerMatchScoreAllyTeam": 9, "partyOwnerMatchScoreEnemyTeam": 4
                },
            })
            .to_string(),
        );
        let game = valorant_presence(&json!({ "puuid": "f", "product": "valorant", "private": nested }))
            .expect("valorant presence");
        assert_eq!(game["allyScore"], 9);
        assert_eq!(game["enemyScore"], 4);
        assert_eq!(game["partyId"], "party-1");
        assert_eq!(game["partySize"], 2);
        assert_eq!(game["matchMap"], "/Game/Maps/Bonsai/Bonsai");
    }

    #[test]
    fn offline_and_mobile_presences_are_not_online() {
        for state in ["offline", "mobile", "OFFLINE"] {
            assert!(
                !presence_is_online(&json!({ "puuid": "f", "state": state })),
                "{state}"
            );
        }
        for state in ["chat", "away", "dnd", ""] {
            assert!(
                presence_is_online(&json!({ "puuid": "f", "state": state })),
                "{state}"
            );
        }
    }

    #[test]
    fn an_online_entry_outranks_an_offline_game_entry() {
        let offline_game = json!({ "puuid": "f", "product": "valorant", "state": "offline", "private": blob("MENUS") });
        let online_client = json!({ "puuid": "f", "product": "riot_client", "state": "chat" });
        assert!(presence_rank(&online_client) > presence_rank(&offline_game));
        // Among online entries the game presence still wins over the launcher.
        let online_game = json!({ "puuid": "f", "product": "valorant", "state": "dnd", "private": blob("INGAME") });
        assert!(presence_rank(&online_game) > presence_rank(&online_client));
    }
}
