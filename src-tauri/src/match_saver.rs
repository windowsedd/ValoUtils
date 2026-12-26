//! Saves the details of every match with saved chat, without anyone opening it.
//!
//! History shows a saved chat's map, result, scoreboard and rounds. Those used
//! to be downloaded only when History was opened, so a match nobody looked at
//! before closing the Riot Client stayed empty. This downloads them once, soon
//! after the match ends, and catches up on older saved chats while no match is
//! running. `matches.db` then keeps them for as long as the chat is saved.

use crate::commands::matches::{self, MatchCache, MatchTimelineCache};
use crate::match_chat_history::SavedMatchState;
use crate::riot::client::RiotState;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use tokio::sync::Notify;

/// Riot needs a moment after the last round before the match can be read.
const SETTLE: Duration = Duration::from_secs(10);
/// Waits between tries for a match that just ended; the last one repeats.
const RETRY: [u64; 5] = [20, 40, 60, 120, 300];
const MAX_TRIES: u32 = 10;
/// After this a match counts as old: one try per run, and never during a match.
const RECENT_MS: u64 = 2 * 60 * 60 * 1000;
/// Between downloads (about 800 KB each), so catching up stays in the background.
const BETWEEN_DOWNLOADS: Duration = Duration::from_secs(20);
/// Looks again for new chats, or for a Riot Client that has signed in since.
const IDLE: Duration = Duration::from_secs(120);

#[derive(Default)]
struct Phase {
    /// When the current agent select or match began (Unix ms).
    playing_since: Option<u64>,
    just_ended: bool,
}

fn phase() -> &'static Mutex<Phase> {
    static PHASE: OnceLock<Mutex<Phase>> = OnceLock::new();
    PHASE.get_or_init(Mutex::default)
}

fn wake() -> &'static Notify {
    static WAKE: OnceLock<Notify> = OnceLock::new();
    WAKE.get_or_init(Notify::new)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// Follows the same phases as the `live-game:phase` event.
pub fn note_phase(name: &str) {
    let mut phase = phase().lock().unwrap_or_else(PoisonError::into_inner);
    if name == "ended" {
        *phase = Phase { playing_since: None, just_ended: true };
        wake().notify_one();
    } else if phase.playing_since.is_none() {
        phase.playing_since = Some(now_ms());
    }
}

#[derive(Clone, Copy)]
struct Attempt {
    tries: u32,
    next: Instant,
}

/// The match to download now: the newest that lacks something and is due.
fn next_due<'a>(
    waiting: &'a [SavedMatchState],
    attempts: &HashMap<String, Attempt>,
    playing_since: Option<u64>,
    now: Instant,
    now_ms: u64,
) -> Option<&'a SavedMatchState> {
    waiting
        .iter()
        .filter(|saved| {
            let old = now_ms.saturating_sub(saved.updated_at) > RECENT_MS;
            match playing_since {
                // Lines saved since it began belong to the match being played.
                Some(since) if old || saved.updated_at >= since => return false,
                _ => {}
            }
            attempts
                .get(&saved.match_uuid)
                .is_none_or(|attempt| attempt.tries < if old { 1 } else { MAX_TRIES } && attempt.next <= now)
        })
        .max_by_key(|saved| saved.updated_at)
}

pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut attempts = HashMap::new();
        loop {
            let pause = pass(&app, &mut attempts).await;
            let _ = tokio::time::timeout(pause, wake().notified()).await;
        }
    });
}

/// Downloads at most one match and says how long to wait before the next look.
async fn pass(app: &AppHandle, attempts: &mut HashMap<String, Attempt>) -> Duration {
    let (playing_since, just_ended) = {
        let mut phase = phase().lock().unwrap_or_else(PoisonError::into_inner);
        (phase.playing_since, std::mem::take(&mut phase.just_ended))
    };
    if just_ended {
        // Tries made while that match was still running don't count.
        attempts.clear();
        tokio::time::sleep(SETTLE).await;
    }
    let riot = app.state::<RiotState>();
    let Ok(tokens) = crate::riot::client::get_tokens(&riot, false).await else {
        return IDLE;
    };
    let owner = tokens.get("subject").and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
    let account = owner.clone();
    let waiting = tauri::async_runtime::spawn_blocking(move || crate::match_chat_history::matches_to_complete(&account)).await;
    let waiting = match waiting {
        Ok(Ok(waiting)) => waiting,
        Ok(Err(error)) => {
            log::warn!("Saved chat matches could not be read: {error}");
            return IDLE;
        }
        Err(_) => return IDLE,
    };
    let Some(saved) = next_due(&waiting, attempts, playing_since, Instant::now(), now_ms()) else {
        let soonest = attempts
            .values()
            .filter(|attempt| attempt.tries < MAX_TRIES)
            .filter_map(|attempt| attempt.next.checked_duration_since(Instant::now()))
            .min();
        return soonest.map_or(IDLE, |wait| wait.clamp(Duration::from_secs(1), IDLE));
    };

    let result = matches::save_chat_match(
        &riot,
        &app.state::<MatchCache>(),
        &app.state::<MatchTimelineCache>(),
        &saved.match_uuid,
    )
    .await;
    match result {
        Ok(_) => {
            log::info!("Saved match details for chat history ({} left)", waiting.len() - 1);
            // Not asked for again this run, even if the database can't keep it.
            attempts.insert(saved.match_uuid.clone(), Attempt { tries: MAX_TRIES, next: Instant::now() });
        }
        // Not this match's fault, so it isn't a try.
        Err(error) if error.is_login_required() => return IDLE,
        Err(error) if crate::riot::rate_gate::is_rate_limited_error(&error.to_string()) => return IDLE,
        Err(error) => {
            let tries = attempts.get(&saved.match_uuid).map_or(0, |attempt| attempt.tries) + 1;
            let wait = RETRY[(tries as usize - 1).min(RETRY.len() - 1)];
            log::info!("Match details for chat history aren't available yet (try {tries}): {error}");
            attempts.insert(saved.match_uuid.clone(), Attempt { tries, next: Instant::now() + Duration::from_secs(wait) });
        }
    }
    BETWEEN_DOWNLOADS
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 100 * 60 * 60 * 1000;
    const HOUR: u64 = 60 * 60 * 1000;

    fn saved(id: &str, updated_at: u64) -> SavedMatchState {
        SavedMatchState { match_uuid: id.into(), updated_at, has_details: false }
    }
    fn pick(waiting: &[SavedMatchState], attempts: &HashMap<String, Attempt>, playing: Option<u64>) -> Option<String> {
        next_due(waiting, attempts, playing, Instant::now(), NOW).map(|saved| saved.match_uuid.clone())
    }

    #[test]
    fn the_newest_match_comes_first_and_old_ones_get_one_try() {
        let waiting = [saved("old", NOW - 5 * HOUR), saved("new", NOW - 1)];
        let mut attempts = HashMap::new();
        assert_eq!(pick(&waiting, &attempts, None).as_deref(), Some("new"));
        let tried = Attempt { tries: 1, next: Instant::now() };
        attempts.insert("new".to_string(), Attempt { next: Instant::now() + Duration::from_secs(20), ..tried });
        assert_eq!(pick(&waiting, &attempts, None).as_deref(), Some("old"));
        attempts.insert("old".to_string(), tried);
        assert_eq!(pick(&waiting, &attempts, None), None);
        attempts.insert("new".to_string(), tried);
        assert_eq!(pick(&waiting, &attempts, None).as_deref(), Some("new"));
        attempts.insert("new".to_string(), Attempt { tries: MAX_TRIES, ..tried });
        assert_eq!(pick(&waiting, &attempts, None), None);
    }

    #[test]
    fn during_a_match_only_the_one_just_played_is_fetched() {
        let waiting = [saved("old", NOW - 5 * HOUR), saved("previous", NOW - HOUR), saved("current", NOW - 1)];
        assert_eq!(pick(&waiting, &HashMap::new(), Some(NOW - HOUR / 2)).as_deref(), Some("previous"));
        assert_eq!(pick(&waiting[2..], &HashMap::new(), Some(NOW - HOUR / 2)), None);
    }
}
