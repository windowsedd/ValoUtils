//! What a match that just ended did for you: won or lost, the score, and in
//! Competitive the RR it earned. Live Game asks for it after a match ends
//! (`live-game:phase` "ended") until Riot has posted it, which takes from a few
//! seconds to a couple of minutes.

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::riot::api;
use crate::riot::client::RiotState;

/// Competitive updates read per check: the finished match is the newest one,
/// a few more cover a second match finishing before the first was checked.
const UPDATES_READ: u32 = 5;

/// Riot match IDs are UUIDs.
fn valid_match_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// The RR change for `match_id` from a `competitiveupdates` reply, or `None`
/// when Riot hasn't posted it yet.
pub(crate) fn rr_update(updates: &Value, match_id: &str) -> Option<Value> {
    let game = updates
        .get("Matches")
        .and_then(Value::as_array)?
        .iter()
        .find(|game| game.get("MatchID").and_then(Value::as_str).is_some_and(|id| id.eq_ignore_ascii_case(match_id)))?;
    let number = |key: &str| game.get(key).and_then(Value::as_i64);
    Some(json!({
        "earned": number("RankedRatingEarned")?,
        "before": number("RankedRatingBeforeUpdate"),
        "after": number("RankedRatingAfterUpdate"),
        "tierBefore": number("TierBeforeUpdate"),
        "tierAfter": number("TierAfterUpdate"),
        "performanceBonus": number("RankedRatingPerformanceBonus").filter(|bonus| *bonus != 0),
        "afkPenalty": number("AFKPenalty").filter(|penalty| *penalty != 0),
        "derankProtected": game.get("WasDerankProtected").and_then(Value::as_bool).unwrap_or(false),
    }))
}

/// `live_match_result`, `args: [matchId, competitive]`: `result` ("win",
/// "loss", "draw") and `score` from the match's scoreboard, and for a
/// Competitive match `rr` from your competitive updates. Either is null until
/// Riot has it; the page asks again.
#[tauri::command]
pub async fn live_match_result(args: Vec<Value>, app: AppHandle) -> Result<Value, ()> {
    let match_id = args.first().and_then(Value::as_str).unwrap_or_default().trim().to_ascii_lowercase();
    if !valid_match_id(&match_id) {
        return Ok(json!({ "success": false, "error": "Invalid match id." }));
    }
    let competitive = args.get(1).and_then(Value::as_bool).unwrap_or(false);

    let rr = async {
        if !competitive {
            return Ok(None);
        }
        let updates = api::with_api(&app.state::<RiotState>(), |api| async move {
            let puuid = api.puuid.clone();
            api.get_competitive_history(&puuid, 0, UPDATES_READ).await
        })
        .await?;
        Ok::<_, crate::riot::error::RiotError>(rr_update(&updates, &match_id))
    };
    let (rr, scoreboard) = tokio::join!(rr, super::mcp::scoreboard(&app, &match_id));

    let rr = match rr {
        Ok(rr) => rr,
        Err(error) if error.is_login_required() => {
            return Ok(json!({ "success": false, "code": "loginRequired" }));
        }
        Err(error) => {
            log::warn!("Match result: competitive updates failed: {error}");
            None
        }
    };
    // Match details 404 for a little while after the match ends.
    let (result, score) = match scoreboard {
        Ok(reduced) => {
            let (result, mine, enemy) = super::mcp::own_team_result(&reduced);
            (result, result.map(|_| json!({ "ally": mine, "enemy": enemy })))
        }
        Err(_) => (None, None),
    };
    Ok(json!({
        "success": true,
        "matchId": match_id,
        "result": result,
        "score": score,
        "rr": rr,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_finished_match_rr_or_waits_for_it() {
        let updates = json!({ "Matches": [
            { "MatchID": "AAAA-1", "RankedRatingEarned": 21, "RankedRatingBeforeUpdate": 90,
              "RankedRatingAfterUpdate": 11, "TierBeforeUpdate": 12, "TierAfterUpdate": 13,
              "RankedRatingPerformanceBonus": 3, "AFKPenalty": 0, "WasDerankProtected": false },
            { "MatchID": "bbbb-2", "RankedRatingEarned": -15 }
        ]});
        let rr = rr_update(&updates, "aaaa-1").unwrap_or_default();
        assert_eq!(rr["earned"], 21);
        assert_eq!(rr["after"], 11);
        assert_eq!(rr["tierAfter"], 13);
        assert_eq!(rr["performanceBonus"], 3);
        assert_eq!(rr["afkPenalty"], Value::Null);
        assert_eq!(rr_update(&updates, "bbbb-2").unwrap_or_default()["earned"], -15);
        assert!(rr_update(&updates, "cccc-3").is_none());
        assert!(rr_update(&json!({}), "aaaa-1").is_none());
    }

    #[test]
    fn only_uuid_like_match_ids_are_asked_for() {
        assert!(valid_match_id("3f6c1a2b-0d4e-4f5a-9b8c-7d6e5f4a3b2c"));
        assert!(!valid_match_id(""));
        assert!(!valid_match_id("../mmr"));
        assert!(!valid_match_id("abc?x=1"));
    }
}
