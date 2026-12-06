//! Watched friends: a toast and Windows notification when a starred friend
//! starts a match and when it ends, with the score.
//!
//! The score comes from the friend's chat presence (`partyOwnerMatchScore*`),
//! read from the local Riot Client every few seconds while anyone is watched.
//! That is a local request, so it costs nothing from Riot's online budget.
//! The final score is the last one presence reported, which can trail the
//! real end by a round if the friend leaves the match screen quickly.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

use crate::store::ConfigStore;

const POLL: Duration = Duration::from_secs(10);
pub const CONFIG_KEY: &str = "watchedFriends";
/// What to do when a watched friend's match starts or ends (Friends → Watch).
pub const ACTIONS_KEY: &str = "watchActions";
/// Riot's chat limit; a longer whisper is cut rather than refused.
const MESSAGE_LIMIT: usize = 300;

/// What a watched friend was last seen doing.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Seen {
    pub name: String,
    pub in_match: bool,
    pub map: String,
    pub queue: String,
    pub ally: Option<i64>,
    pub enemy: Option<i64>,
    /// Chat id (`puuid@region`), for whispering them.
    pub pid: String,
    /// Riot ID parts, for a party invite.
    pub game_name: String,
    pub tag_line: String,
}

/// Friends → Watch settings. Empty messages and `invite_on_end: false` are off.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WatchActions {
    pub invite_on_end: bool,
    pub message_on_end: String,
    pub message_on_start: String,
}

impl WatchActions {
    pub fn from_config(value: Option<&Value>) -> Self {
        let text = |key: &str| {
            value
                .and_then(|value| value.get(key))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        Self {
            invite_on_end: value
                .and_then(|value| value.get("inviteOnEnd"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            message_on_end: text("messageOnEnd"),
            message_on_start: text("messageOnStart"),
        }
    }
}

/// "won" / "lost" / "drew", or "" when the score isn't known.
fn result_word(seen: &Seen) -> &'static str {
    match (seen.ally, seen.enemy) {
        (Some(ally), Some(enemy)) if ally + enemy > 0 => match ally.cmp(&enemy) {
            std::cmp::Ordering::Greater => "won",
            std::cmp::Ordering::Less => "lost",
            std::cmp::Ordering::Equal => "drew",
        },
        _ => "",
    }
}

/// Fills `{name}`, `{result}`, `{score}`, `{map}` and `{mode}` in a watch
/// message. Unknown values become empty, and the doubled spaces that leaves
/// are tidied, so "gg {score}" reads "gg" when no score was seen.
pub fn fill_message(template: &str, seen: &Seen, map: &str, mode: &str) -> String {
    let score = match (seen.ally, seen.enemy) {
        (Some(ally), Some(enemy)) if ally + enemy > 0 => format!("{ally}–{enemy}"),
        _ => String::new(),
    };
    let first_name = seen.name.split('#').next().unwrap_or_default();
    let filled = template
        .replace("{name}", first_name)
        .replace("{result}", result_word(seen))
        .replace("{score}", &score)
        .replace("{map}", map)
        .replace("{mode}", mode);
    let tidy = filled.split_whitespace().collect::<Vec<_>>().join(" ");
    tidy.chars().take(MESSAGE_LIMIT).collect()
}

#[derive(Debug, PartialEq)]
pub enum Change {
    Started,
    Ended,
}

/// What changed between two sightings; nothing on the first one, so opening
/// the app mid-match doesn't announce a start.
pub fn change(before: Option<&Seen>, now: &Seen) -> Option<Change> {
    let before = before?;
    match (before.in_match, now.in_match) {
        (false, true) => Some(Change::Started),
        (true, false) => Some(Change::Ended),
        _ => None,
    }
}

/// The notification line for a change, given readable map and mode names.
pub fn message(change: &Change, seen: &Seen, map: &str, mode: &str) -> String {
    let place = match (map.is_empty(), mode.is_empty()) {
        (false, false) => format!(" · {mode} on {map}"),
        (false, true) => format!(" on {map}"),
        (true, false) => format!(" · {mode}"),
        (true, true) => String::new(),
    };
    match change {
        Change::Started => format!("{} started a match{place}", seen.name),
        Change::Ended => match (seen.ally, seen.enemy, result_word(seen)) {
            (Some(ally), Some(enemy), result) if !result.is_empty() => {
                format!("{} {result} {ally}–{enemy}{place}", seen.name)
            }
            _ => format!("{} finished a match{place}", seen.name),
        },
    }
}

pub fn watched(config: &ConfigStore) -> Vec<String> {
    config
        .get(CONFIG_KEY)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_ascii_lowercase)
        .collect()
}

/// The current sighting of every watched friend in the presence list.
fn sightings(presences: &[Value], watched: &[String]) -> HashMap<String, Seen> {
    let mut seen: HashMap<String, Seen> = HashMap::new();
    for presence in presences {
        let Some(puuid) = crate::commands::friends::presence_puuid(presence) else { continue };
        if !watched.contains(&puuid) {
            continue;
        }
        let text = |key: &str| presence.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let name = match (text("game_name"), text("game_tag")) {
            (name, _) if name.is_empty() => "A friend".to_string(),
            (name, tag) if tag.is_empty() => name,
            (name, tag) => format!("{name}#{tag}"),
        };
        let pid = text("pid");
        let entry = seen.entry(puuid).or_insert_with(|| Seen {
            name: name.clone(),
            pid: pid.clone(),
            game_name: text("game_name"),
            tag_line: text("game_tag"),
            ..Seen::default()
        });
        if entry.pid.is_empty() {
            entry.pid = pid.clone();
        }
        // One player has a presence per Riot product; the game's one says the most.
        if let Some(game) = crate::commands::friends::valorant_presence_public(presence) {
            let field = |key: &str| game.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
            *entry = Seen {
                name,
                in_match: field("sessionLoopState").eq_ignore_ascii_case("INGAME"),
                map: field("matchMap"),
                queue: field("queueId"),
                ally: game.get("allyScore").and_then(Value::as_i64),
                enemy: game.get("enemyScore").and_then(Value::as_i64),
                pid: if pid.is_empty() { entry.pid.clone() } else { pid },
                game_name: text("game_name"),
                tag_line: text("game_tag"),
            };
        }
    }
    seen
}

/// Whether you are in agent select or a match yourself, from your own presence
/// in the same list (a party invite then would fail or pull you out).
async fn self_busy(riot: &crate::riot::client::RiotState, presences: &[Value]) -> bool {
    let Ok(tokens) = crate::riot::client::get_tokens(riot, false).await else {
        return false;
    };
    let own = tokens
        .get("subject")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    presences
        .iter()
        .filter(|presence| crate::commands::friends::presence_puuid(presence).as_deref() == Some(own.as_str()))
        .filter_map(crate::commands::friends::valorant_presence_public)
        .any(|game| {
            let state = game.get("sessionLoopState").and_then(Value::as_str).unwrap_or_default();
            state.eq_ignore_ascii_case("INGAME") || state.eq_ignore_ascii_case("PREGAME")
        })
}

/// Invites a friend to your current party, as the Friends panel's Invite does.
async fn invite(riot: &crate::riot::client::RiotState, seen: &Seen) -> Result<(), String> {
    if seen.game_name.is_empty() || seen.tag_line.is_empty() {
        return Err("their Riot ID is unavailable".into());
    }
    let api = crate::riot::api::create_api(riot).await.map_err(|error| error.to_string())?;
    let party = api.party_get_by_player(&api.puuid).await?;
    let party_id = ["CurrentPartyID", "PartyID"]
        .iter()
        .find_map(|key| party.get(*key).and_then(Value::as_str).filter(|id| !id.is_empty()))
        .ok_or_else(|| "you are not in a party".to_string())?;
    api.party_invite(party_id, &seen.game_name, &seen.tag_line).await?;
    Ok(())
}

/// Friends → Watch actions for one start or end: a whisper with the filled-in
/// message, and on an end a party invite while you aren't playing yourself.
/// Failures are logged and shown, never retried, so nobody gets spammed.
async fn run_actions(
    app: &AppHandle,
    actions: &WatchActions,
    change: &Change,
    seen: &Seen,
    map: &str,
    mode: &str,
    presences: &[Value],
) {
    let riot = app.state::<crate::riot::client::RiotState>();
    let template = match change {
        Change::Started => &actions.message_on_start,
        Change::Ended => &actions.message_on_end,
    };
    let text = fill_message(template, seen, map, mode);
    if !text.is_empty() && !seen.pid.is_empty() {
        match crate::riot::client::send_chat_message(&riot, &seen.pid, &text, "chat").await {
            Ok(_) => log::info!("Watched friend: messaged {}", seen.name),
            Err(error) => {
                log::warn!("Watched friend: could not message {}: {error}", seen.name);
                notify(app, &format!("Couldn't message {}: {error}", seen.name));
            }
        }
    }
    if *change == Change::Ended && actions.invite_on_end {
        if self_busy(&riot, presences).await {
            log::info!("Watched friend: not inviting {} while you are in a match", seen.name);
        } else {
            match invite(&riot, seen).await {
                Ok(()) => notify(app, &format!("Invited {} to your party", seen.name)),
                Err(error) => {
                    log::warn!("Watched friend: could not invite {}: {error}", seen.name);
                    notify(app, &format!("Couldn't invite {}: {error}", seen.name));
                }
            }
        }
    }
}

fn notify(app: &AppHandle, text: &str) {
    let _ = app.emit("alert:info", text);
    use tauri_plugin_notification::NotificationExt;
    if let Err(error) = app.notification().builder().title("ValoUtils").body(text).show() {
        log::warn!("Could not show a Windows notification: {error}");
    }
}

/// Runs for the life of the app; idles while nobody is watched.
pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last: HashMap<String, Seen> = HashMap::new();
        loop {
            tokio::time::sleep(POLL).await;
            let list = watched(&app.state::<ConfigStore>());
            if list.is_empty() {
                last.clear();
                continue;
            }
            let riot = app.state::<crate::riot::client::RiotState>();
            let Ok(presences) = crate::riot::client::get_presences(&riot).await else {
                continue;
            };
            let now = sightings(&presences, &list);
            let (_, maps) = crate::commands::bot_template::content_names().await;
            let actions = WatchActions::from_config(app.state::<ConfigStore>().get(ACTIONS_KEY).as_ref());
            for puuid in &list {
                // Missing from presence means offline: treat as out of a match.
                let current = now.get(puuid).cloned().unwrap_or_else(|| Seen {
                    name: last.get(puuid).map(|seen| seen.name.clone()).unwrap_or_default(),
                    ..Seen::default()
                });
                // An end is reported with the score from the last in-match sighting.
                let shown = if current.in_match { current.clone() } else { last.get(puuid).cloned().unwrap_or_default() };
                if let Some(change) = change(last.get(puuid), &current) {
                    let map_key = shown.map.to_ascii_lowercase();
                    let map = maps
                        .get(&map_key)
                        .or_else(|| map_key.rsplit('/').find(|part| !part.is_empty()).and_then(|key| maps.get(key)))
                        .cloned()
                        .unwrap_or_default();
                    let mode = crate::commands::bot_template::mode_label_public(&shown.queue);
                    let mut named = shown;
                    if named.name.is_empty() {
                        named.name = current.name.clone();
                    }
                    // The chat id and Riot ID come from now if the end-of-match
                    // sighting (shown) predates them.
                    if named.pid.is_empty() {
                        named.pid = current.pid.clone();
                    }
                    if named.game_name.is_empty() {
                        named.game_name = current.game_name.clone();
                        named.tag_line = current.tag_line.clone();
                    }
                    let text = message(&change, &named, &map, &mode);
                    log::info!("Watched friend: {text}");
                    notify(&app, &text);
                    let _ = app.emit("friends:watch", json!({ "puuid": puuid, "text": text }));
                    run_actions(&app, &actions, &change, &named, &map, &mode, &presences).await;
                }
                last.insert(puuid.clone(), current);
            }
            last.retain(|puuid, _| list.contains(puuid));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(in_match: bool, ally: Option<i64>, enemy: Option<i64>) -> Seen {
        Seen { name: "Duo#NA1".into(), in_match, ally, enemy, ..Seen::default() }
    }

    #[test]
    fn changes_need_a_previous_sighting() {
        assert_eq!(change(None, &seen(true, None, None)), None);
        assert_eq!(change(Some(&seen(false, None, None)), &seen(true, None, None)), Some(Change::Started));
        assert_eq!(change(Some(&seen(true, Some(3), Some(2))), &seen(false, None, None)), Some(Change::Ended));
        assert_eq!(change(Some(&seen(true, Some(3), Some(2))), &seen(true, Some(4), Some(2))), None);
    }

    #[test]
    fn watch_messages_fill_in_the_match() {
        let won = seen(true, Some(13), Some(9));
        assert_eq!(
            fill_message("gg {name}! {result} {score} on {map}, {mode} again?", &won, "Ascent", "Competitive"),
            "gg Duo! won 13–9 on Ascent, Competitive again?"
        );
        // Unknown values leave no double spaces behind.
        assert_eq!(fill_message("gg {score} wp", &seen(false, None, None), "", ""), "gg wp");
        assert_eq!(fill_message("   ", &won, "", ""), "");
        assert_eq!(fill_message(&"a".repeat(400), &won, "", "").chars().count(), MESSAGE_LIMIT);
    }

    #[test]
    fn watch_actions_default_to_off() {
        assert_eq!(WatchActions::from_config(None), WatchActions::default());
        let actions = WatchActions::from_config(Some(&json!({
            "inviteOnEnd": true,
            "messageOnEnd": "  gg {score}  ",
            "messageOnStart": "glhf",
        })));
        assert!(actions.invite_on_end);
        assert_eq!(actions.message_on_end, "gg {score}");
        assert_eq!(actions.message_on_start, "glhf");
        assert!(!WatchActions::from_config(Some(&json!({ "inviteOnEnd": "yes" }))).invite_on_end);
    }

    #[test]
    fn messages_read_naturally() {
        assert_eq!(message(&Change::Started, &seen(true, None, None), "Ascent", "Competitive"), "Duo#NA1 started a match · Competitive on Ascent");
        assert_eq!(message(&Change::Ended, &seen(true, Some(13), Some(9)), "Ascent", ""), "Duo#NA1 won 13–9 on Ascent");
        assert_eq!(message(&Change::Ended, &seen(true, Some(5), Some(13)), "", ""), "Duo#NA1 lost 5–13");
        assert_eq!(message(&Change::Ended, &seen(true, Some(0), Some(0)), "", "Deathmatch"), "Duo#NA1 finished a match · Deathmatch");
    }
}
