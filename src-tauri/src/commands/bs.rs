//! `/bs [party|team|all]`: posts your call-out line (`bsReply`, Bot page) to
//! chat. Without a room it goes to the room the command was typed in, else
//! Team (agent select's team room in agent select) during a match and Party
//! outside one. Several lines separated by `||` take turns.

use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

use crate::riot::models::ChatChannel;

/// Config key for the line(s) to post.
pub const REPLY_KEY: &str = "bsReply";
pub const DEFAULT_REPLY: &str = "that's bs";
/// A held key or a repeated whisper must not flood the room.
const COOLDOWN: Duration = Duration::from_secs(5);
const MAX_LINE: usize = 200;

/// Which line is posted next, so several lines take turns.
static NEXT_LINE: AtomicUsize = AtomicUsize::new(0);
static LAST_POST: Mutex<Option<Instant>> = Mutex::new(None);

/// The room named in `rest`: `None` for none, `Err` for anything else.
pub fn parse_room(rest: &str) -> Result<Option<ChatChannel>, String> {
    let mut words = rest.split_whitespace();
    let room = match words.next().map(str::to_ascii_lowercase).as_deref() {
        None => None,
        Some("party" | "p") => Some(ChatChannel::Party),
        Some("team" | "t") => Some(ChatChannel::Team),
        Some("pregame") => Some(ChatChannel::Pregame),
        Some("all" | "a") => Some(ChatChannel::All),
        Some(_) => return Err("Use /bs, /bs team, /bs all or /bs party.".into()),
    };
    if words.next().is_some() {
        return Err("The line is set on the Bot page: /bs [team|all|party]".into());
    }
    Ok(room)
}

/// Where the line goes, given the Live Game phase ("pregame", "coregame" or
/// anything else for no match).
pub fn target_room(room: Option<ChatChannel>, phase: &str) -> Result<ChatChannel, String> {
    match (room, phase) {
        (None, "pregame") | (Some(ChatChannel::Team | ChatChannel::Pregame), "pregame") => Ok(ChatChannel::Pregame),
        (None, "coregame") | (Some(ChatChannel::Team | ChatChannel::Pregame), "coregame") => Ok(ChatChannel::Team),
        (Some(ChatChannel::All), "coregame") => Ok(ChatChannel::All),
        (Some(ChatChannel::All), _) => Err("All chat opens when the match starts.".into()),
        (Some(ChatChannel::Team | ChatChannel::Pregame), _) => {
            Err("Team chat is only open in agent select or a match.".into())
        }
        (None | Some(ChatChannel::Party), _) => Ok(ChatChannel::Party),
    }
}

/// The saved lines: split on `||` or new lines, each trimmed and clipped. An
/// empty setting uses [`DEFAULT_REPLY`].
pub fn reply_lines(saved: &str) -> Vec<String> {
    let lines: Vec<String> = saved
        .split("||")
        .flat_map(str::lines)
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_LINE).collect::<String>())
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() { vec![DEFAULT_REPLY.to_string()] } else { lines }
}

/// Seconds left before another post, or `None` when one may go now (and the
/// post is recorded).
fn take_cooldown(now: Instant) -> Option<u64> {
    let mut last = LAST_POST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(wait) = last.and_then(|at| COOLDOWN.checked_sub(now.duration_since(at))).filter(|wait| !wait.is_zero()) {
        return Some(wait.as_secs().max(1));
    }
    *last = Some(now);
    None
}

/// `/bs …`: the private answer lines (whispered or shown under the composer).
pub(crate) async fn command(app: &AppHandle, rest: &str) -> Vec<String> {
    let room = match parse_room(rest) {
        Ok(room) => room,
        Err(error) => return vec![error],
    };
    let phase = app
        .state::<super::live::LiveCache>()
        .recent_snapshot()
        .and_then(|snapshot| snapshot.get("state").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    let room = match target_room(room, &phase) {
        Ok(room) => room,
        Err(error) => return vec![error],
    };
    if let Some(wait) = take_cooldown(Instant::now()) {
        return vec![format!("Easy, wait {wait} s.")];
    }
    let saved = app
        .state::<crate::store::ConfigStore>()
        .get(REPLY_KEY)
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default();
    let lines = reply_lines(&saved);
    let text = lines[NEXT_LINE.fetch_add(1, Ordering::Relaxed) % lines.len()].clone();
    match super::riot_chat::post_to_room(room, text.clone(), app).await {
        Ok(()) => vec![format!("Said \"{text}\" in {} chat.", room.as_str())],
        Err(error) => {
            // A failed post shouldn't hold the next try back.
            *LAST_POST.lock().unwrap_or_else(PoisonError::into_inner) = None;
            vec![format!("Couldn't post to {} chat: {error}", room.as_str())]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bs_takes_an_optional_room_and_nothing_else() {
        assert_eq!(parse_room(""), Ok(None));
        assert_eq!(parse_room(" ALL "), Ok(Some(ChatChannel::All)));
        assert_eq!(parse_room("t"), Ok(Some(ChatChannel::Team)));
        assert!(parse_room("enemy").is_err());
        assert!(parse_room("all lol").is_err());
    }

    #[test]
    fn bs_goes_to_the_room_open_right_now() {
        assert_eq!(target_room(None, "pregame"), Ok(ChatChannel::Pregame));
        assert_eq!(target_room(None, "coregame"), Ok(ChatChannel::Team));
        assert_eq!(target_room(None, "party"), Ok(ChatChannel::Party));
        assert_eq!(target_room(Some(ChatChannel::Team), "pregame"), Ok(ChatChannel::Pregame));
        assert_eq!(target_room(Some(ChatChannel::Pregame), "coregame"), Ok(ChatChannel::Team));
        assert_eq!(target_room(Some(ChatChannel::All), "coregame"), Ok(ChatChannel::All));
        assert_eq!(target_room(Some(ChatChannel::Party), "coregame"), Ok(ChatChannel::Party));
        assert!(target_room(Some(ChatChannel::All), "pregame").is_err());
        assert!(target_room(Some(ChatChannel::Team), "").is_err());
    }

    #[test]
    fn bs_lines_split_on_double_pipes_and_fall_back_to_the_default() {
        assert_eq!(reply_lines(""), [DEFAULT_REPLY]);
        assert_eq!(reply_lines(" || \n "), [DEFAULT_REPLY]);
        assert_eq!(reply_lines("no way ||  that  was\nbs "), ["no way", "that was", "bs"]);
        assert_eq!(reply_lines(&"x".repeat(300))[0].len(), MAX_LINE);
    }
}
