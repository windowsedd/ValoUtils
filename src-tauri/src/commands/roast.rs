//! Roast lines for `/bs <player>` and `/rage` in Roast style: game banter
//! about a player's recent form, from a built-in generator or the Settings → AI
//! provider (Bot page → Built-in commands → Roast).
//!
//! The stats are the recent-match form Live Game already keeps per player
//! (`LiveStatsCache`): Riot shares no live kills or deaths for other players.
//! Lines stay on the game: no slurs, nothing about real life. The AI is given
//! the agent, side and stats only, never a Riot ID.

use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use tauri::{AppHandle, Manager};

use super::rage::Candidate;

/// "generator" (default) or "ai".
pub const MODE_KEY: &str = "roastMode";
/// Your own lines, split on `||`, added to the generator's mix.
pub const LINES_KEY: &str = "roastLines";
pub const AI_PROMPT_KEY: &str = "roastAiPrompt";
pub const DEFAULT_AI_PROMPT: &str = "A {side} playing {agent} is flaming in our chat. {stats} \
Write one short, witty game-banter roast (max 12 words) about their gameplay or stats. \
No slurs, nothing about real life, family, identity or looks, no emoji.";
const MAX_LINE: usize = 200;

/// Lines for a K/D under 1.
const LOW_KD: &[&str] = &[
    "{name} {kd} K/D and still typing",
    "{kd} K/D, chat diff",
    "{name} on a {kd} K/D giving notes?",
    "{kills}/{deaths} a game lately, maybe aim at them not at chat",
    "{name}, {kd} K/D is not a flex",
    "typing more than fragging, {kd} K/D",
    "{kd} K/D over {matches} games and this is the energy?",
    "{name} averaging {deaths} deaths a game, sit down",
    "{agent} main with a {kd} K/D, say less",
    "bold words from a {kd} K/D {agent}",
    "{name}, fix the {kd} first then talk",
    "{kd} K/D and blaming everyone else, classic",
];
/// Lines for a K/D of 1 or more: good aim, bad attitude.
const HIGH_KD: &[&str] = &[
    "{kd} K/D and still tilted, relax {name}",
    "nice {kd} K/D, the flaming is not",
    "{name}, {kills} kills a game won't carry the chat",
    "good aim, bad attitude, {kd} K/D {agent}",
    "{kd} K/D but zero chill",
];
/// Lines when their stats aren't known (yet).
const NO_STATS: &[&str] = &[
    "{name}, less typing more clicking",
    "chat diff",
    "{agent} with the keyboard instead of the mouse",
    "{name} is fighting chat, not the enemy",
    "loud in chat, quiet on the scoreboard",
    "all that typing and still no impact",
    "bro thinks this is a debate tournament",
];

/// A player's recent form, from Live Game's recent stats.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Form {
    pub kd: f64,
    /// Per-match averages over `matches` recent matches.
    pub kills: f64,
    pub deaths: f64,
    pub matches: u64,
}

impl Form {
    pub fn from_stats(stats: &Value) -> Option<Self> {
        let matches = stats.get("matches").and_then(Value::as_u64).filter(|matches| *matches > 0)?;
        let number = |key: &str| stats.get(key).and_then(Value::as_f64);
        let kills = number("kills")?;
        let deaths = number("deaths")?;
        let kd = number("kd").unwrap_or(kills / deaths.max(1.0));
        Some(Self { kd, kills: kills / matches as f64, deaths: deaths / matches as f64, matches })
    }
}

/// `{name}`: their Riot ID without the tag, else their agent.
fn display_name(candidate: &Candidate) -> &str {
    candidate.name.split('#').next().filter(|name| !name.is_empty()).unwrap_or(&candidate.agent)
}

/// Fills `{name}`, `{agent}` and, with a form, `{kd}`, `{kills}`, `{deaths}`
/// and `{matches}`. `None` when the line needs stats that aren't known or names
/// a player nothing is known about.
pub fn fill(template: &str, candidate: &Candidate, form: Option<&Form>) -> Option<String> {
    let needs_stats = ["{kd}", "{kills}", "{deaths}", "{matches}"].iter().any(|key| template.contains(key));
    if needs_stats && form.is_none() {
        return None;
    }
    let name = display_name(candidate);
    if (template.contains("{name}") && name.is_empty()) || (template.contains("{agent}") && candidate.agent.is_empty()) {
        return None;
    }
    let mut line = template.replace("{name}", name).replace("{agent}", &candidate.agent);
    if let Some(form) = form {
        line = line
            .replace("{kd}", &format!("{:.2}", form.kd))
            .replace("{kills}", &format!("{:.0}", form.kills))
            .replace("{deaths}", &format!("{:.0}", form.deaths))
            .replace("{matches}", &form.matches.to_string());
    }
    let line: String = line.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_LINE).collect();
    (!line.is_empty()).then_some(line)
}

/// Your own lines from the `||`-separated setting.
pub fn own_lines(saved: &str) -> Vec<String> {
    saved.split("||").flat_map(str::lines).map(str::trim).filter(|line| !line.is_empty()).map(str::to_string).collect()
}

/// Every line the generator could post for this player: the built-in lines
/// that fit their form (stats lines only when it's known) and your own.
pub fn choices(candidate: &Candidate, form: Option<&Form>, own: &[String]) -> Vec<String> {
    let built_in: &[&str] = match form {
        Some(form) if form.kd < 1.0 => LOW_KD,
        Some(_) => HIGH_KD,
        None => NO_STATS,
    };
    built_in
        .iter()
        .map(|line| (*line).to_string())
        .chain(own.iter().cloned())
        .filter_map(|line| fill(&line, candidate, form))
        .collect()
}

/// A random index below `len`, never `last` when there is a choice.
fn pick(len: usize, last: usize) -> usize {
    use ring::rand::SecureRandom;
    let mut bytes = [0u8; 4];
    let random = ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map(|()| u32::from_le_bytes(bytes) as usize)
        .unwrap_or(last.wrapping_add(1));
    if len <= 1 {
        return 0;
    }
    if last >= len {
        return random % len;
    }
    let index = random % (len - 1);
    if index >= last { index + 1 } else { index }
}

static LAST_PICK: AtomicUsize = AtomicUsize::new(usize::MAX);

/// A generated line, different from the previous pick when possible.
pub fn generate(candidate: &Candidate, form: Option<&Form>, own: &[String]) -> String {
    let lines = choices(candidate, form, own);
    if lines.is_empty() {
        return "chat diff".into();
    }
    let index = pick(lines.len(), LAST_PICK.load(Ordering::Relaxed));
    LAST_PICK.store(index, Ordering::Relaxed);
    lines[index].clone()
}

/// The AI prompt: agent, side and stats only (never the Riot ID).
pub fn ai_prompt(template: &str, candidate: &Candidate, form: Option<&Form>) -> String {
    let template = if template.trim().is_empty() { DEFAULT_AI_PROMPT } else { template };
    let agent = if candidate.agent.is_empty() { "an agent" } else { &candidate.agent };
    let side = if candidate.ally { "teammate" } else { "enemy" };
    let stats = match form {
        Some(form) => format!(
            "Their recent form: {:.2} K/D, about {:.0} kills and {:.0} deaths a game over {} games.",
            form.kd, form.kills, form.deaths, form.matches
        ),
        None => "Their stats are unknown.".to_string(),
    };
    let mut prompt = template
        .replace("{name}", agent)
        .replace("{agent}", agent)
        .replace("{side}", side)
        .replace("{stats}", &stats);
    if let Some(form) = form {
        prompt = prompt
            .replace("{kd}", &format!("{:.2}", form.kd))
            .replace("{kills}", &format!("{:.0}", form.kills))
            .replace("{deaths}", &format!("{:.0}", form.deaths))
            .replace("{matches}", &form.matches.to_string());
    }
    prompt
}

fn config_text(app: &AppHandle, key: &str) -> String {
    app.state::<crate::store::ConfigStore>().get(key).and_then(|value| value.as_str().map(str::to_string)).unwrap_or_default()
}

/// The player's recent form in the current match's queue, if Live Game has it.
pub fn form_for(app: &AppHandle, candidate: &Candidate) -> Option<Form> {
    let queue = app
        .state::<super::live::LiveCache>()
        .recent_snapshot()
        .and_then(|snapshot| snapshot.pointer("/match/queueId").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    let stats = app.state::<super::live::LiveStatsCache>().cached(&candidate.puuid, &queue)?;
    Form::from_stats(&stats)
}

/// A roast for this player: written by the AI provider when `roastMode` is
/// "ai", else generated (also the fallback when the AI fails).
pub async fn line(app: &AppHandle, candidate: &Candidate) -> String {
    let form = form_for(app, candidate);
    let own = own_lines(&config_text(app, LINES_KEY));
    if config_text(app, MODE_KEY) != "ai" {
        return generate(candidate, form.as_ref(), &own);
    }
    let prompt = ai_prompt(&config_text(app, AI_PROMPT_KEY), candidate, form.as_ref());
    let written = crate::ai::complete(crate::ai::AiRequest {
        system: crate::ai::prompts::BOT_LINE,
        prompt: &prompt,
        max_tokens: 400,
        timeout: crate::ai::REQUEST_TIMEOUT,
    })
    .await
    .map(|text| super::bot_template::clean_ai_line(&text, MAX_LINE));
    match written {
        Ok(line) if !line.is_empty() => line,
        Ok(_) => generate(candidate, form.as_ref(), &own),
        Err(error) => {
            log::warn!("Roast AI line failed, using the generator: {error}");
            generate(candidate, form.as_ref(), &own)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn clove(name: &str) -> Candidate {
        Candidate { puuid: "p".into(), name: name.into(), agent: "Clove".into(), ally: false, is_self: false }
    }

    #[test]
    fn form_reads_live_game_recent_stats() {
        let form = Form::from_stats(&json!({ "matches": 5, "kills": 40, "deaths": 65, "kd": 0.615 }));
        assert_eq!(form.map(|form| (form.matches, form.kills, form.deaths)), Some((5, 8.0, 13.0)));
        assert!(Form::from_stats(&json!({ "matches": 0, "kills": 0, "deaths": 0 })).is_none());
        assert!(Form::from_stats(&json!({})).is_none());
    }

    #[test]
    fn lines_fill_in_the_player_and_their_form() {
        let form = Form { kd: 0.615, kills: 8.0, deaths: 13.4, matches: 5 };
        let player = clove("loud#2");
        assert_eq!(fill("{name} {kd} K/D and still typing", &player, Some(&form)).as_deref(), Some("loud 0.61 K/D and still typing"));
        assert_eq!(fill("{kills}/{deaths} over {matches}", &player, Some(&form)).as_deref(), Some("8/13 over 5"));
        // Stats lines wait for stats; a hidden name falls back to the agent.
        assert_eq!(fill("{kd} K/D", &player, None), None);
        assert_eq!(fill("{name}, less typing", &clove(""), None).as_deref(), Some("Clove, less typing"));
    }

    #[test]
    fn the_generator_picks_lines_that_fit_their_form() {
        let low = Form { kd: 0.6, kills: 8.0, deaths: 13.0, matches: 5 };
        let high = Form { kd: 1.4, kills: 20.0, deaths: 14.0, matches: 5 };
        let player = clove("loud#2");
        assert!(choices(&player, Some(&low), &[]).iter().all(|line| !line.contains('{')));
        assert_eq!(choices(&player, Some(&low), &[]).len(), LOW_KD.len());
        assert_eq!(choices(&player, Some(&high), &[]).len(), HIGH_KD.len());
        assert_eq!(choices(&player, None, &[]).len(), NO_STATS.len());
        // Your own lines join the mix, filled the same way.
        let own = own_lines(" go next {name} || {kd} lol ");
        assert!(choices(&player, None, &own).contains(&"go next loud".to_string()));
        assert!(choices(&player, Some(&low), &own).contains(&"0.60 lol".to_string()));
        for _ in 0..20 {
            assert!(choices(&player, Some(&low), &own).contains(&generate(&player, Some(&low), &own)));
        }
    }

    #[test]
    fn picks_never_repeat_the_last_line_when_there_is_a_choice() {
        for last in 0..4 {
            for _ in 0..50 {
                let index = pick(4, last);
                assert!(index < 4 && index != last);
            }
        }
        assert_eq!(pick(1, 0), 0);
        assert!(pick(3, usize::MAX) < 3);
    }

    #[test]
    fn the_ai_hears_agent_side_and_stats_never_the_riot_id() {
        let form = Form { kd: 0.62, kills: 8.0, deaths: 13.0, matches: 5 };
        let prompt = ai_prompt("", &clove("loud#2"), Some(&form));
        assert!(prompt.contains("enemy playing Clove") && prompt.contains("0.62 K/D"));
        assert!(!prompt.contains("loud"));
        assert!(ai_prompt("{name} {stats}", &clove("loud#2"), None).contains("Clove Their stats are unknown."));
    }
}
