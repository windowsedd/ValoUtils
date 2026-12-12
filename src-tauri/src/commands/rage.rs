//! `/rage <player>`: you tell the Dummy Bot who is raging, and it answers them
//! calmly for you.
//!
//! Marking someone posts your reply (`rageReply`, Bot page) once, in Team chat
//! for a teammate or All chat for an enemy. When they write again in Team or
//! All, it answers in that room, at most [`MAX_REPLIES`] times per match and
//! [`REPLY_COOLDOWN`] apart, and whispers you a heads-up with their line.
//! Nothing is detected automatically: only players you name are answered, and
//! marks are forgotten when the match changes.
//!
//! Auto-replies follow the relay/XMPP message stream, so they need the Riot
//! Client running through the relay (the same as the Dummy Bot itself).

use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

use crate::riot::models::ChatChannel;

/// Config key for the reply text.
pub const REPLY_KEY: &str = "rageReply";
pub const DEFAULT_REPLY: &str = "gg, let's focus next round";
/// "fixed" (default) or "ai": who writes the reply.
pub const MODE_KEY: &str = "rageReplyMode";
/// The prompt sent to the AI provider in "ai" mode (`{agent}`, `{side}`).
pub const AI_PROMPT_KEY: &str = "rageAiPrompt";
pub const DEFAULT_AI_PROMPT: &str = "A {side} playing {agent} is tilted and flaming in our chat. \
Write one short, calm, friendly line (max 12 words) to cool things down. No insults, no blame, no emoji.";
/// Replies to one player per match, the first one included.
pub const MAX_REPLIES: u32 = 3;
pub const REPLY_COOLDOWN: Duration = Duration::from_secs(60);
/// Heads-up whispers repeat no faster than this for one player.
const HEADS_UP_COOLDOWN: Duration = Duration::from_secs(20);

/// A player in the current match that `/rage` can name.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub puuid: String,
    /// Riot ID, or empty when they hide it from you.
    pub name: String,
    pub agent: String,
    pub ally: bool,
    pub is_self: bool,
}

impl Candidate {
    /// "ally" or "enemy", as the app's Ally/Enemy chat tags say.
    pub fn side(&self) -> &'static str {
        if self.ally { "ally" } else { "enemy" }
    }

    /// "frag#666 (Reyna, enemy)", or "enemy Reyna" for a hidden name, so two
    /// players on the same agent (one per team) can be told apart.
    pub fn label(&self) -> String {
        let side = self.side();
        match (self.name.is_empty(), self.agent.is_empty()) {
            (false, false) => format!("{} ({}, {side})", self.name, self.agent),
            (false, true) => format!("{} ({side})", self.name),
            (true, false) => format!("{side} {}", self.agent),
            (true, true) => format!("a hidden {side}"),
        }
    }
}

#[derive(Debug, Clone)]
struct Marked {
    candidate: Candidate,
    replies: u32,
    last_reply: Option<Instant>,
    last_heads_up: Option<Instant>,
}

/// A "Which one?" the bot asked and is waiting on.
#[derive(Debug, Clone)]
struct Pending {
    /// The players listed, in the order they were numbered.
    choices: Vec<Candidate>,
    /// Asked by `/rage off`, so the answer stops a mark instead of making one.
    off: bool,
    asked: Instant,
}

#[derive(Default)]
struct RageState {
    match_id: String,
    marked: HashMap<String, Marked>,
    pending: Option<Pending>,
}

/// How long a bare answer ("2", "en") to "Which one?" is taken as one.
pub const ANSWER_WINDOW: Duration = Duration::from_secs(60);
/// The question's last line where a bare answer works (whispers, Bot page).
const ASK_REPLY: &str = "Reply with the number, or al / en.";
const ASK_REPLY_NUMBER: &str = "Reply with the number.";
/// The same in the Chat box, where a bare "2" would be posted to the room.
const ASK_COMPOSER: &str = "Type /rage and the number, or /rage al / /rage en.";
const ASK_COMPOSER_NUMBER: &str = "Type /rage and the number.";

fn state() -> &'static Mutex<RageState> {
    static STATE: OnceLock<Mutex<RageState>> = OnceLock::new();
    STATE.get_or_init(Mutex::default)
}

/// Words that pick a team: `true` for your team, `false` for the enemy.
/// `al` and `en` are the short forms.
fn side_word(word: &str) -> Option<bool> {
    match word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().as_str() {
        "al" | "ally" | "allies" | "allied" | "team" | "teammate" | "mate" | "friendly" | "our" | "my" => Some(true),
        "en" | "enemy" | "enemies" | "opponent" | "opp" | "opps" | "their" | "them" => Some(false),
        _ => None,
    }
}

/// Splits an "ally"/"enemy" (or "al"/"en") word off either end of a query
/// ("en clove", "clove enemy", or "enemy Clove" copied from a reply). A query that is only
/// that word stays a name.
fn split_side(query: &str) -> (Option<bool>, String) {
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.len() > 1 {
        if let Some(side) = words.first().and_then(|word| side_word(word)) {
            return (Some(side), words[1..].join(" "));
        }
        if let Some(side) = words.last().and_then(|word| side_word(word)) {
            return (Some(side), words[..words.len() - 1].join(" "));
        }
    }
    (None, query.to_string())
}

/// Why a query didn't name exactly one player.
#[derive(Debug, PartialEq)]
pub enum Miss<'a> {
    /// No one matched: the line to show.
    Nobody(String),
    /// Several matched: ask which one.
    Many(Vec<&'a Candidate>),
}

/// Finds the one player `query` names: a Riot ID, the start of a name, or an
/// agent, optionally with "ally"/"enemy" ("/rage enemy clove") since each team
/// may play the same agent. You are never a match.
pub fn find_target<'a>(candidates: &'a [Candidate], query: &str) -> Result<&'a Candidate, Miss<'a>> {
    let (side, query) = split_side(query.trim());
    let query = query.trim().trim_start_matches('@').trim_end_matches(',').trim().to_lowercase();
    if query.is_empty() {
        return Err(Miss::Nobody("Name a player or agent: /rage reyna".into()));
    }
    let others: Vec<&Candidate> = candidates
        .iter()
        .filter(|candidate| !candidate.is_self && side.is_none_or(|ally| candidate.ally == ally))
        .collect();
    let exact: Vec<&Candidate> = others
        .iter()
        .copied()
        .filter(|candidate| {
            candidate.name.to_lowercase() == query
                || candidate.name.split('#').next().unwrap_or_default().to_lowercase() == query
                || candidate.agent.to_lowercase() == query
        })
        .collect();
    let found: Vec<&Candidate> = if exact.is_empty() {
        others
            .iter()
            .copied()
            .filter(|candidate| {
                candidate.name.to_lowercase().starts_with(&query) || candidate.agent.to_lowercase().starts_with(&query)
            })
            .collect()
    } else {
        exact
    };
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(Miss::Nobody(match side {
            Some(true) => format!("No ally called '{query}' here. Try /who."),
            Some(false) => format!("No enemy called '{query}' here. Try /who."),
            None => format!("No one called '{query}' here. Try /who."),
        })),
        _ => Err(Miss::Many(found)),
    }
}

/// "Which one?" as numbered lines, ending with how to answer.
pub fn ask_lines(choices: &[&Candidate]) -> Vec<String> {
    let both_sides = choices.iter().any(|candidate| candidate.ally) && choices.iter().any(|candidate| !candidate.ally);
    let how = if both_sides { ASK_REPLY } else { ASK_REPLY_NUMBER };
    std::iter::once("Which one?".to_string())
        .chain(choices.iter().enumerate().map(|(index, candidate)| format!("{}. {}", index + 1, candidate.label())))
        .chain(std::iter::once(how.to_string()))
        .collect()
}

/// `/rage` lines for the Chat box: there an answer needs the `/rage` prefix,
/// or it would be posted to the room.
pub fn composer_lines(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|line| match line.as_str() {
            ASK_REPLY => ASK_COMPOSER.to_string(),
            ASK_REPLY_NUMBER => ASK_COMPOSER_NUMBER.to_string(),
            _ => line,
        })
        .collect()
}

/// What an answer to "Which one?" picks among `choices`: a number, a team
/// ("en", "ally"), or a name or agent. `Err` holds the players it still
/// leaves (several on that team); `None` when it isn't an answer at all.
pub fn pick_choice<'a>(choices: &'a [Candidate], answer: &str) -> Option<Result<&'a Candidate, Vec<&'a Candidate>>> {
    let answer = answer.trim().trim_start_matches('#').trim_end_matches(['.', ')']);
    if let Ok(number) = answer.parse::<usize>() {
        return number.checked_sub(1).and_then(|index| choices.get(index)).map(Ok);
    }
    let picked: Vec<&Candidate> = match side_word(answer).filter(|_| !answer.contains(char::is_whitespace)) {
        Some(ally) => choices.iter().filter(|candidate| candidate.ally == ally).collect(),
        None => match find_target(choices, answer) {
            Ok(candidate) => vec![candidate],
            Err(Miss::Many(many)) => many,
            Err(Miss::Nobody(_)) => Vec::new(),
        },
    };
    match picked.as_slice() {
        [] => None,
        [one] => Some(Ok(one)),
        _ => Some(Err(picked)),
    }
}

/// A bare line whispered to the bot (or typed on the Bot page) that answers a
/// pending "Which one?", as the `/rage` command to run. `None` otherwise, so
/// other bot messages are untouched.
pub fn answer_line(body: &str) -> Option<String> {
    let guard = state().lock().unwrap_or_else(PoisonError::into_inner);
    let pending = guard.pending.as_ref().filter(|pending| pending.asked.elapsed() < ANSWER_WINDOW)?;
    // A team with several players left still counts: the bot asks again.
    pick_choice(&pending.choices, body)
        .is_some()
        .then(|| format!("/rage {}{}", if pending.off { "off " } else { "" }, body.trim()))
}

/// The player `query` names in `list`: first as the answer to a pending
/// "Which one?" asked for the same action, then as a new query. Several
/// matches ask (again) and wait for the answer.
fn choose(state: &mut RageState, list: &[Candidate], query: &str, off: bool) -> Result<Candidate, Vec<String>> {
    let now = Instant::now();
    let ask = |state: &mut RageState, many: Vec<&Candidate>| {
        let lines = ask_lines(&many);
        state.pending = Some(Pending { choices: many.into_iter().cloned().collect(), off, asked: now });
        lines
    };
    if let Some(pending) = state
        .pending
        .take()
        .filter(|pending| pending.off == off && now.duration_since(pending.asked) < ANSWER_WINDOW)
    {
        match pick_choice(&pending.choices, query) {
            Some(Ok(candidate)) => return Ok(candidate.clone()),
            Some(Err(many)) => return Err(ask(state, many)),
            // Not an answer: a new query.
            None => {}
        }
    }
    match find_target(list, query) {
        Ok(candidate) => Ok(candidate.clone()),
        Err(Miss::Nobody(line)) => Err(vec![line]),
        Err(Miss::Many(many)) => Err(ask(state, many)),
    }
}

/// Fills `{name}` (Riot ID without the tag, else their agent) and `{agent}`.
pub fn fill_reply(template: &str, candidate: &Candidate) -> String {
    let template = if template.trim().is_empty() { DEFAULT_REPLY } else { template };
    let name = candidate
        .name
        .split('#')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(&candidate.agent);
    let filled = template.replace("{name}", name).replace("{agent}", &candidate.agent);
    filled.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()
}

/// Whether a marked player's new line gets another reply now.
fn reply_due(marked: &Marked, now: Instant) -> bool {
    marked.replies < MAX_REPLIES
        && marked
            .last_reply
            .is_none_or(|last| now.duration_since(last) >= REPLY_COOLDOWN)
}

/// Players of the current pregame or coregame Live Game snapshot.
fn candidates(snapshot: &Value, agents: &HashMap<String, String>) -> Vec<Candidate> {
    let players = snapshot.get("players").and_then(Value::as_array).cloned().unwrap_or_default();
    let self_team = players
        .iter()
        .find(|player| player.get("isSelf").and_then(Value::as_bool) == Some(true))
        .and_then(|player| player.get("teamId").and_then(Value::as_str))
        .unwrap_or("Ally")
        .to_string();
    players
        .iter()
        .map(|player| {
            let text = |key: &str| player.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_string();
            let flag = |key: &str| player.get(key).and_then(Value::as_bool).unwrap_or(false);
            let hidden = flag("incognito") && !flag("inMyParty");
            let (game, tag) = (text("gameName"), text("tagLine"));
            Candidate {
                puuid: text("puuid").to_lowercase(),
                name: if hidden || game.is_empty() {
                    String::new()
                } else if tag.is_empty() {
                    game
                } else {
                    format!("{game}#{tag}")
                },
                agent: agents.get(&text("characterId").to_lowercase()).cloned().unwrap_or_default(),
                ally: text("teamId") == self_team,
                is_self: flag("isSelf"),
            }
        })
        .filter(|candidate| !candidate.puuid.is_empty())
        .collect()
}

/// The fixed reply from `rageReply`.
fn fixed_reply(app: &AppHandle, candidate: &Candidate) -> String {
    let template = config_text(app, REPLY_KEY);
    fill_reply(&template, candidate)
}

fn config_text(app: &AppHandle, key: &str) -> String {
    app.state::<crate::store::ConfigStore>()
        .get(key)
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// The AI prompt for a reply. The player is named by agent only: like match
/// analysis, other players' Riot IDs are never sent to the AI provider.
pub fn ai_prompt(template: &str, candidate: &Candidate) -> String {
    let template = if template.trim().is_empty() { DEFAULT_AI_PROMPT } else { template };
    let agent = if candidate.agent.is_empty() { "teammate" } else { &candidate.agent };
    let side = if candidate.ally { "teammate" } else { "enemy" };
    template.replace("{name}", agent).replace("{agent}", agent).replace("{side}", side)
}

/// The reply to post: written by the AI provider when `rageReplyMode` is
/// "ai", else the fixed reply (also the fallback when the AI fails).
async fn reply_text(app: &AppHandle, candidate: &Candidate) -> String {
    if config_text(app, MODE_KEY) != "ai" {
        return fixed_reply(app, candidate);
    }
    let prompt = ai_prompt(&config_text(app, AI_PROMPT_KEY), candidate);
    let written = crate::ai::complete(crate::ai::AiRequest {
        system: crate::ai::prompts::BOT_LINE,
        prompt: &prompt,
        max_tokens: 400,
        timeout: crate::ai::REQUEST_TIMEOUT,
    })
    .await
    .map(|text| super::bot_template::clean_ai_line(&text, 200));
    match written {
        Ok(line) if !line.is_empty() => line,
        Ok(_) => fixed_reply(app, candidate),
        Err(error) => {
            log::warn!("Rage AI reply failed, using the fixed reply: {error}");
            fixed_reply(app, candidate)
        }
    }
}

/// `/rage …`: the private answer lines (whispered or shown under the composer).
pub(crate) async fn command(app: &AppHandle, rest: &str) -> Vec<String> {
    let snapshot = app.state::<super::live::LiveCache>().recent_snapshot();
    let in_match = snapshot.as_ref().and_then(|snapshot| {
        let state = snapshot.get("state").and_then(Value::as_str)?;
        let id = snapshot.pointer("/match/id").and_then(Value::as_str)?;
        matches!(state, "pregame" | "coregame").then(|| (state.to_string(), id.to_lowercase()))
    });
    let mut words = rest.split_whitespace();
    let first = words.next().unwrap_or_default().to_lowercase();
    let Some((phase, match_id)) = in_match else {
        return vec!["Not in agent select or a match right now.".into()];
    };
    {
        let mut guard = state().lock().unwrap_or_else(PoisonError::into_inner);
        if guard.match_id != match_id {
            guard.match_id = match_id.clone();
            guard.marked.clear();
            guard.pending = None;
        }
        if first.is_empty() || first == "list" {
            if guard.marked.is_empty() {
                return vec!["No one is marked. /rage <name or agent> to answer a raging player.".into()];
            }
            return guard
                .marked
                .values()
                .map(|marked| format!("{}: {} of {MAX_REPLIES} replies", marked.candidate.label(), marked.replies))
                .collect();
        }
        if first == "off" || first == "clear" || first == "stop" {
            let target: String = words.collect::<Vec<_>>().join(" ");
            if target.is_empty() {
                let count = guard.marked.len();
                guard.marked.clear();
                return vec![format!("Stopped answering {count} player(s).")];
            }
            let marked: Vec<Candidate> = guard.marked.values().map(|marked| marked.candidate.clone()).collect();
            return match choose(&mut guard, &marked, &target, true) {
                Ok(candidate) => {
                    guard.marked.remove(&candidate.puuid);
                    vec![format!("Stopped answering {}.", candidate.label())]
                }
                Err(lines) => lines,
            };
        }
    }
    let (agents, _) = super::bot_template::content_names().await;
    let all = snapshot.as_ref().map(|snapshot| candidates(snapshot, &agents)).unwrap_or_default();
    let chosen = choose(&mut state().lock().unwrap_or_else(PoisonError::into_inner), &all, rest, false);
    let candidate = match chosen {
        Ok(candidate) => candidate,
        Err(lines) => return lines,
    };
    // A teammate is answered in Team chat; an enemy in All chat, which agent
    // select doesn't have.
    let room = match (candidate.ally, phase.as_str()) {
        (true, "pregame") => Some(ChatChannel::Pregame),
        (true, _) => Some(ChatChannel::Team),
        (false, "coregame") => Some(ChatChannel::All),
        (false, _) => None,
    };
    let text = reply_text(app, &candidate).await;
    let posted = match room {
        Some(room) => super::riot_chat::post_to_room(room, text.clone(), app).await.map(|_| room),
        None => Err(crate::riot::error::RiotError::InvalidCommand("All chat opens when the match starts".into())),
    };
    {
        let mut guard = state().lock().unwrap_or_else(PoisonError::into_inner);
        guard.marked.insert(
            candidate.puuid.clone(),
            Marked {
                candidate: candidate.clone(),
                replies: u32::from(posted.is_ok()),
                last_reply: posted.is_ok().then(Instant::now),
                last_heads_up: None,
            },
        );
    }
    let label = candidate.label();
    match posted {
        Ok(room) => vec![
            format!("Marked {label}. Said \"{text}\" in {} chat.", room.as_str()),
            format!("I'll answer them up to {} more times and tell you.", MAX_REPLIES - 1),
        ],
        Err(error) => vec![
            format!("Marked {label}, but couldn't reply yet: {error}"),
            "I'll answer their next line in chat.".into(),
        ],
    }
}

/// Called for every Team/All line from the relay/XMPP stream: answers a marked
/// player when a reply is due and whispers you a heads-up.
pub(crate) fn on_room_message(app: &AppHandle, conversation_id: &str, sender: &str, body: &str, is_self: bool) {
    if is_self {
        return;
    }
    let room = match super::chat::channel_for_cid(conversation_id) {
        "team" if conversation_id.to_lowercase().contains("@ares-pregame.") => ChatChannel::Pregame,
        "team" => ChatChannel::Team,
        "all" => ChatChannel::All,
        _ => return,
    };
    let sender = sender.split('@').next().unwrap_or_default().to_lowercase();
    let now = Instant::now();
    let (label, reply, heads_up) = {
        let mut guard = state().lock().unwrap_or_else(PoisonError::into_inner);
        let Some(marked) = guard.marked.get_mut(&sender) else {
            return;
        };
        let reply = reply_due(marked, now);
        if reply {
            marked.replies += 1;
            marked.last_reply = Some(now);
        }
        let heads_up = marked
            .last_heads_up
            .is_none_or(|last| now.duration_since(last) >= HEADS_UP_COOLDOWN);
        if heads_up {
            marked.last_heads_up = Some(now);
        }
        (marked.candidate.clone(), reply, heads_up)
    };
    if !reply && !heads_up {
        return;
    }
    let app = app.clone();
    let line: String = body.chars().take(60).collect();
    tauri::async_runtime::spawn(async move {
        let text = reply_text(&app, &label).await;
        if reply {
            if let Err(error) = super::riot_chat::post_to_room(room, text, &app).await {
                log::warn!("Rage reply to {} failed: {error}", label.label());
            }
        }
        if heads_up {
            let note = format!(
                "{} raged again: \"{line}\"{}",
                label.label(),
                if reply { " (replied)" } else { "" }
            );
            if let Err(error) = crate::presence_proxy::send_bot_direct(&note) {
                log::debug!("Rage heads-up not delivered: {error}");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(name: &str, agent: &str, ally: bool) -> Candidate {
        Candidate { puuid: name.to_lowercase(), name: name.into(), agent: agent.into(), ally, is_self: false }
    }

    #[test]
    fn rage_targets_by_riot_id_name_start_or_agent() {
        let mut me = player("You#NA1", "Jett", true);
        me.is_self = true;
        let lobby = vec![me, player("frag#666", "Reyna", false), player("fragile#1", "Sage", true), player("", "Omen", true)];
        assert_eq!(find_target(&lobby, "frag#666").map(|c| c.agent.as_str()), Ok("Reyna"));
        assert_eq!(find_target(&lobby, "frag").map(|c| c.agent.as_str()), Ok("Reyna"));
        assert_eq!(find_target(&lobby, "OMEN").map(|c| c.agent.as_str()), Ok("Omen"));
        assert!(matches!(find_target(&lobby, "fr"), Err(Miss::Many(many)) if many.len() == 2));
        // You are never a target, even by your own agent.
        assert!(find_target(&lobby, "jett").is_err());
        assert!(find_target(&lobby, " ").is_err());
    }

    #[test]
    fn rage_tells_the_same_agent_on_each_team_apart() {
        let lobby = vec![player("calm#1", "Clove", true), player("loud#2", "Clove", false), player("", "Sova", false)];
        let Err(Miss::Many(many)) = find_target(&lobby, "clove") else { panic!("both Cloves should match") };
        assert_eq!(
            ask_lines(&many),
            ["Which one?", "1. calm#1 (Clove, ally)", "2. loud#2 (Clove, enemy)", "Reply with the number, or al / en."]
        );
        assert_eq!(composer_lines(ask_lines(&many))[3], "Type /rage and the number, or /rage al / /rage en.");
        for query in ["enemy clove", "en clove", "clove en", "Clove (enemy)", "their Clove"] {
            assert_eq!(find_target(&lobby, query).map(|c| c.name.as_str()), Ok("loud#2"), "{query}");
        }
        for query in ["ally clove", "al clove", "clove al", "team clove"] {
            assert_eq!(find_target(&lobby, query).map(|c| c.name.as_str()), Ok("calm#1"), "{query}");
        }
        assert_eq!(find_target(&lobby, "al sova"), Err(Miss::Nobody("No ally called 'sova' here. Try /who.".into())));
        assert_eq!(lobby[2].label(), "enemy Sova");
        // A lone side word is still a name.
        assert!(matches!(find_target(&lobby, "en"), Err(Miss::Nobody(line)) if line.starts_with("No one called 'en'")));
    }

    #[test]
    fn rage_answers_pick_from_the_question() {
        let choices = vec![player("calm#1", "Clove", true), player("loud#2", "Clove", false), player("fr#3", "Clove", false)];
        let name = |pick: Option<Result<&Candidate, Vec<&Candidate>>>| pick.and_then(Result::ok).map(|c| c.name.clone());
        assert_eq!(name(pick_choice(&choices, "2")), Some("loud#2".into()));
        assert_eq!(name(pick_choice(&choices, " 1. ")), Some("calm#1".into()));
        assert_eq!(name(pick_choice(&choices, "al")), Some("calm#1".into()));
        assert_eq!(name(pick_choice(&choices, "loud")), Some("loud#2".into()));
        // Two enemies left: ask again with just them.
        assert!(matches!(pick_choice(&choices, "en"), Some(Err(left)) if left.len() == 2));
        // Not answers: out of range, or ordinary text.
        assert!(pick_choice(&choices, "4").is_none());
        assert!(pick_choice(&choices, "0").is_none());
        assert!(pick_choice(&choices, "online").is_none());
    }

    #[test]
    fn a_pending_question_takes_the_answer_once() {
        let lobby = vec![player("calm#1", "Clove", true), player("loud#2", "Clove", false)];
        let mut state = RageState::default();
        let asked = choose(&mut state, &lobby, "clove", false);
        assert!(asked.is_err_and(|lines| lines[0] == "Which one?"));
        // An answer for /rage off doesn't take a mark's question.
        assert!(choose(&mut state, &lobby, "2", true).is_err());
        let mut state = RageState::default();
        let _ = choose(&mut state, &lobby, "clove", false);
        assert_eq!(choose(&mut state, &lobby, "2", false).map(|c| c.name), Ok("loud#2".into()));
        assert!(state.pending.is_none());
        // Answered: "2" is a name again.
        assert!(choose(&mut state, &lobby, "2", false).is_err_and(|lines| lines[0].starts_with("No one called '2'")));
    }

    #[test]
    fn rage_replies_fill_in_the_player() {
        let hidden = player("", "Omen", true);
        assert_eq!(fill_reply("gg {name}, we got this", &player("frag#666", "Reyna", false)), "gg frag, we got this");
        assert_eq!(fill_reply("easy {name}", &hidden), "easy Omen");
        assert_eq!(fill_reply("   ", &hidden), DEFAULT_REPLY);
    }

    #[test]
    fn rage_ai_prompts_name_the_agent_never_the_riot_id() {
        let enemy = player("frag#666", "Reyna", false);
        let prompt = ai_prompt("calm {name} the {side} on {agent}", &enemy);
        assert_eq!(prompt, "calm Reyna the enemy on Reyna");
        assert!(!ai_prompt("", &enemy).contains("frag"));
        assert!(ai_prompt("", &player("", "", true)).contains("teammate"));
    }

    #[test]
    fn rage_replies_are_capped_and_spaced() {
        let now = Instant::now();
        let mut marked = Marked { candidate: player("a", "b", true), replies: 1, last_reply: Some(now), last_heads_up: None };
        assert!(!reply_due(&marked, now + Duration::from_secs(10)));
        assert!(reply_due(&marked, now + REPLY_COOLDOWN));
        marked.replies = MAX_REPLIES;
        assert!(!reply_due(&marked, now + REPLY_COOLDOWN * 5));
    }
}
