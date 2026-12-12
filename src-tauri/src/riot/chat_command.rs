//! Parsing of the manual translation command.
//!
//! ```text
//! .send {party|pregame|team|all} {language} {message}
//! .send {party|pregame|team|all} {message}
//! .tran [n]
//! .translate [n]
//! .tran {party|team|all} [n]
//! .dodge
//! ```
//!
//! The `.send` form is what you type in a hurry: channel, optional language,
//! then the rest of the line, kept verbatim. If the language is omitted, the
//! caller supplies the Settings target language.
//!
//! The parsed channel is carried through to the send; there is no arm anywhere
//! in this module that substitutes one channel for another.

use crate::riot::error::RiotError;
use crate::riot::models::ChatChannel;
use serde::{Deserialize, Serialize};

pub const HISTORY_TRANSLATE_MAX: usize = 10;
pub const HISTORY_TRANSLATE_DEFAULT: usize = 1;
pub const DIRECT_SPLIT_MAX: usize = 12;
pub const GROUP_SPLIT_MAX: usize = 5;

/// Splits a resolved custom command body on `||` and newlines into trimmed,
/// non-empty messages capped at `max_parts`.
pub fn split_custom_messages(body: &str, max_parts: usize) -> Vec<String> {
    body.split("||")
        .flat_map(str::lines)
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .take(max_parts)
        .map(str::to_string)
        .collect()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CustomCommandWhen {
    #[default]
    Command,
    OnPregame,
    OnMatchStart,
    OnMatchEnd,
}

fn default_custom_command_enabled() -> bool {
    true
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CustomCommandQueueScope {
    #[default]
    All,
    Competitive,
    Standard,
}

impl CustomCommandQueueScope {
    /// Whether this scope allows a lifecycle command to fire in `queue_id`.
    /// `Standard` excludes warmup/casual/custom modes (Deathmatch, TDM, Escalation,
    /// Snowball, Skirmish, Custom) while keeping Competitive, Unrated, Swiftplay,
    /// Spike Rush, Premier, etc.
    pub fn matches_queue(self, queue_id: Option<&str>) -> bool {
        match self {
            Self::All => true,
            Self::Competitive => {
                queue_id.is_some_and(|queue| queue.trim().eq_ignore_ascii_case("competitive"))
            }
            Self::Standard => match queue_id {
                None => true,
                Some(raw) => {
                    let q = raw.trim().to_ascii_lowercase();
                    !q.is_empty()
                        && q != "custom"
                        && q != "deathmatch"
                        && q != "hurm"
                        && q != "ggteam"
                        && q != "snowball"
                        && !q.starts_with("skirmish")
                }
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomBotCommand {
    #[serde(default)]
    pub when: CustomCommandWhen,
    #[serde(default = "default_custom_command_enabled")]
    pub enabled: bool,
    #[serde(default, rename = "queueScope")]
    pub queue_scope: CustomCommandQueueScope,
    pub trigger: String,
    pub action: String,
    #[serde(default)]
    pub channel: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub count: u64,
}

pub fn normalize_custom_trigger(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(trigger) = trimmed.strip_prefix('/') {
        return format!(".{trigger}");
    }
    if trimmed.starts_with('.') || trimmed.starts_with('$') {
        trimmed
    } else {
        format!(".{trimmed}")
    }
}

pub fn is_reserved_custom_trigger(raw: &str) -> bool {
    matches!(
        normalize_custom_trigger(raw).as_str(),
        ".send"
            | ".tran"
            | ".translate"
            | ".dodge"
            | ".ascii"
            | ".party"
            | ".code"
            | ".help"
            | ".ai"
            | ".ask"
            | "$online"
            | "$offline"
            | "$mobile"
            | "$enable"
            | "$disable"
            | "$status"
            | "$help"
    )
}

pub fn find_custom_command(input: &str, commands: &[CustomBotCommand]) -> Option<CustomBotCommand> {
    let first = input.split_whitespace().next()?;
    let wanted = normalize_custom_trigger(first);
    if wanted.is_empty() || is_reserved_custom_trigger(&wanted) {
        return None;
    }
    commands
        .iter()
        .find(|item| {
            item.enabled
                && item.when == CustomCommandWhen::Command
                && normalize_custom_trigger(&item.trigger) == wanted
        })
        .cloned()
}

/// Where a lifecycle message goes. An empty channel means the Dummy Bot
/// whisper, which is what every row saved before group destinations existed
/// carries, so a blank field must never turn into a public post.
pub fn lifecycle_destination(command: &CustomBotCommand) -> LifecycleDestination {
    match command.channel.trim() {
        "" => LifecycleDestination::Direct,
        channel if channel.eq_ignore_ascii_case("direct") => LifecycleDestination::Direct,
        channel => LifecycleDestination::Group(channel.to_ascii_lowercase()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LifecycleDestination {
    /// Whispered to you by the Dummy Bot.
    Direct,
    /// Posted into a group room: `team`, `all`, `party` or `pregame`.
    Group(String),
}

/// Every command bound to one lifecycle event, in the order they were saved.
///
/// More than one row may share an event: two messages on match end are two
/// rows, not a single row somebody has to cram both lines into.
pub fn find_lifecycle_commands(
    commands: &[CustomBotCommand],
    when: CustomCommandWhen,
) -> Vec<CustomBotCommand> {
    if when == CustomCommandWhen::Command {
        return Vec::new();
    }
    commands
        .iter()
        .filter(|item| {
            item.enabled
                && item.when == when
                && item.action.trim().eq_ignore_ascii_case("send")
                && !item.message.trim().is_empty()
        })
        .cloned()
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpandedCustomCommand {
    History(String),
    Group(String),
    Direct { language: String, message: String },
}

pub fn expand_matched_custom_command(
    command: &CustomBotCommand,
    resolved_message: &str,
) -> Option<ExpandedCustomCommand> {
    match command.action.trim().to_ascii_lowercase().as_str() {
        "send" => {
            let message = resolved_message.trim();
            if message.is_empty() {
                return None;
            }
            let language = match command.language.trim() {
                "" => "none",
                value => value,
            };
            if command.channel.trim().eq_ignore_ascii_case("direct") {
                return Some(ExpandedCustomCommand::Direct {
                    language: language.to_string(),
                    message: message.to_string(),
                });
            }
            let channel = if command.channel.trim().is_empty() {
                "team"
            } else {
                command.channel.trim()
            };
            Some(ExpandedCustomCommand::Group(format!(
                ".send {channel} {language} {message}"
            )))
        }
        "tran" => {
            let count = command.count.max(1);
            let channel = command.channel.trim();
            if channel.eq_ignore_ascii_case("direct") {
                return None;
            }
            if channel.is_empty() {
                Some(ExpandedCustomCommand::History(format!(".tran {count}")))
            } else {
                Some(ExpandedCustomCommand::History(format!(
                    ".tran {channel} {count}"
                )))
            }
        }
        _ => None,
    }
}

pub fn expand_custom_command(input: &str, commands: &[CustomBotCommand]) -> Option<String> {
    let command = find_custom_command(input, commands)?;
    match expand_matched_custom_command(&command, &command.message)? {
        ExpandedCustomCommand::History(command) | ExpandedCustomCommand::Group(command) => {
            Some(command)
        }
        ExpandedCustomCommand::Direct { .. } => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryTranslateCommand {
    pub channel: Option<ChatChannel>,
    pub count: usize,
    pub language: String,
    pub language_input: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationCommand {
    /// The channel the player named. The reply goes here and nowhere else.
    pub channel: ChatChannel,
    /// Provider code the language resolved to, e.g. `de`.
    pub language: String,
    /// Exactly what the player typed for the language, kept for error text.
    pub language_input: String,
    /// The message, verbatim - inner slashes, unicode and all.
    pub message: String,
}

/// Cheap check for whether a line even looks like a command.
///
/// Used by the poller to decide if a message from the local player is worth
/// parsing. Local-player messages are otherwise ignored entirely, so this is
/// the single door through which they re-enter the pipeline.
pub fn is_translation_command(input: &str) -> bool {
    command_rest(input, "send").is_some()
}

pub fn is_dodge_command(input: &str) -> bool {
    command_rest(input, "dodge").is_some()
}

/// `.ai [party|team|all] <prompt>` — post one AI-written line to a group room.
pub fn is_ai_command(input: &str) -> bool {
    command_rest(input, "ai").is_some()
}

/// `.ask <question>` — an AI answer for the local player only.
pub fn is_ask_command(input: &str) -> bool {
    command_rest(input, "ask").is_some()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartyCommand {
    Join(String),
    Leave,
    CreateCode,
}

pub fn is_party_command(input: &str) -> bool {
    command_rest(input, "party").is_some() || command_rest(input, "code").is_some()
}

pub fn parse_party_command(input: &str) -> Result<PartyCommand, RiotError> {
    if let Some(rest) = command_rest(input, "code") {
        return if rest.eq_ignore_ascii_case("create") {
            Ok(PartyCommand::CreateCode)
        } else {
            Err(RiotError::InvalidCommand(
                "Usage: /code create (. works too).".into(),
            ))
        };
    }
    if let Some(rest) = command_rest(input, "party") {
        if rest.eq_ignore_ascii_case("leave") {
            return Ok(PartyCommand::Leave);
        }
        let (action, code) = split_first_token(rest);
        let code = code.trim();
        let code = code
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .unwrap_or(code);
        if action.eq_ignore_ascii_case("join")
            && !code.is_empty()
            && code.len() <= 64
            && code.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return Ok(PartyCommand::Join(code.to_ascii_uppercase()));
        }
    }
    Err(RiotError::InvalidCommand(
        "Usage: /party join <code> or /party leave (. works too). Example: /party join TUE693."
            .into(),
    ))
}

pub(crate) fn has_command_prefix(input: &str) -> bool {
    input.trim_start().starts_with(['.', '/'])
}

pub(crate) fn command_rest<'a>(input: &'a str, command: &str) -> Option<&'a str> {
    let input = input.trim_start().strip_prefix(['.', '/'])?;
    let head = input.get(..command.len())?;
    if !head.eq_ignore_ascii_case(command) {
        return None;
    }
    let rest = &input[command.len()..];
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// Splits `.ai` into an optional leading destination and the prompt. As with
/// `.ascii`, the three channel names are always a destination, never prompt text.
pub fn parse_ai_command(input: &str) -> Result<(Option<ChatChannel>, String), RiotError> {
    let rest = command_rest(input, "ai")
        .ok_or_else(|| RiotError::InvalidCommand("Commands must start with /ai.".into()))?;
    let (first, remainder) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let channel = match first.to_ascii_lowercase().as_str() {
        "party" => Some(ChatChannel::Party),
        "team" => Some(ChatChannel::Team),
        "all" => Some(ChatChannel::All),
        _ => None,
    };
    let prompt = if channel.is_some() {
        remainder.trim()
    } else {
        rest
    };
    if prompt.is_empty() {
        return Err(RiotError::InvalidCommand(
            "Usage: /ai {party|team|all} <prompt>, e.g. /ai team hype us up.".into(),
        ));
    }
    Ok((channel, prompt.to_string()))
}

pub fn parse_ask_command(input: &str) -> Result<String, RiotError> {
    match command_rest(input, "ask") {
        Some(question) if !question.is_empty() => Ok(question.to_string()),
        _ => Err(RiotError::InvalidCommand(
            "Usage: /ask <question>, e.g. /ask how do I counter Raze?".into(),
        )),
    }
}

pub fn is_history_translate_command(input: &str) -> bool {
    history_translate_rest(input).is_some()
}

fn history_translate_rest(input: &str) -> Option<&str> {
    command_rest(input, "translate").or_else(|| command_rest(input, "tran"))
}

pub fn parse_history_translate_command(
    input: &str,
    provider: &str,
    default_language: Option<&str>,
) -> Result<HistoryTranslateCommand, RiotError> {
    let Some(rest) = history_translate_rest(input) else {
        return Err(RiotError::InvalidCommand(
            "Commands must start with /tran or /translate.".into(),
        ));
    };

    let mut channel = None;
    let mut count = HISTORY_TRANSLATE_DEFAULT;
    let mut language_input = default_language.unwrap_or("en").to_string();
    let mut saw_count = false;

    for raw in rest.split_whitespace() {
        if let Some(parsed_count) = parse_history_count(raw) {
            count = parsed_count;
            saw_count = true;
            continue;
        }
        if let Some(parsed_channel) = ChatChannel::parse(raw) {
            channel = Some(parsed_channel);
            continue;
        }
        if let Some(language) = crate::translate::resolve_target_language(provider, raw) {
            language_input = language;
            continue;
        }
        return Err(RiotError::InvalidCommand(format!(
            "Unknown /tran argument '{raw}'. Use /tran [n] or /tran {{channel}} [n]."
        )));
    }

    let Some(language) = crate::translate::resolve_target_language(provider, &language_input)
    else {
        return Err(RiotError::InvalidCommand(format!(
            "Unknown language '{language_input}'."
        )));
    };
    let _ = saw_count;

    Ok(HistoryTranslateCommand {
        channel,
        count: count.clamp(1, HISTORY_TRANSLATE_MAX),
        language,
        language_input,
    })
}

/// A built-in `.` or `/` command, including party and invite-code commands.
///
/// Typed in a group room these never run: commands only work when whispered
/// to the Dummy Bot or typed in the Chat composer.
pub fn is_builtin_command(body: &str) -> bool {
    let body = body.trim();
    is_translation_command(body)
        || is_history_translate_command(body)
        || is_dodge_command(body)
        || is_ai_command(body)
        || is_ask_command(body)
        || is_party_command(body)
        || parse_quick_command(body).is_some()
        || parse_help_command(body).is_some()
        || crate::riot::ascii_art::is_ascii_command(body)
}

/// Built-in command names, so a whisper to the bot can leave out the prefix.
const BUILTIN_NAMES: [&str; 15] = [
    "send", "tran", "translate", "dodge", "ascii", "ai", "ask", "party", "code", "who", "rr",
    "last", "met", "help", "bs",
];

/// A bot whisper (or the in-app bot chat) as a command line: there the prefix is
/// optional, so "who" or "tran 3" runs as "/who" or "/tran 3". Lines with a
/// prefix, and lines that don't start with a built-in name, are unchanged,
/// except an answer ("2", "en") to a pending `/rage` "Which one?".
/// Room chat never goes through this, so plain words there stay chat.
pub fn dm_command_line(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.starts_with(['.', '/', '$']) {
        return trimmed.to_string();
    }
    let first = trimmed.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
    if BUILTIN_NAMES.contains(&first.as_str()) {
        format!("/{trimmed}")
    } else if let Some(answer) = crate::commands::rage::answer_line(trimmed) {
        // "2" or "en" answering the bot's "Which one?" from /rage.
        answer
    } else {
        trimmed.to_string()
    }
}

/// `/help`, `.help` or `$help`, with an optional command to explain:
/// `Some(None)` for the overview, `Some(Some("tran"))` for one command.
pub fn parse_help_command(input: &str) -> Option<Option<String>> {
    let trimmed = input.trim();
    let line = match trimmed.strip_prefix('$') {
        Some(rest) => format!("/{rest}"),
        None => trimmed.to_string(),
    };
    let rest = command_rest(&line, "help")?;
    Some(rest.split_whitespace().next().map(|topic| {
        topic.trim_start_matches(['.', '/', '$']).to_ascii_lowercase()
    }))
}

/// What `/help` explains: every name that leads to an entry, and its lines.
/// Lines stay under 80 characters, since each one is its own whisper.
const HELP_TOPICS: &[(&[&str], &[&str])] = &[
    (&["who"], &["/who", "Everyone in agent select or the match: rank, RR, peak, party, form."]),
    (&["met"], &["/met", "Who here was in your last 10 matches, and with or against you."]),
    (&["rr"], &["/rr", "Your rank and RR, peak, this act's record and recent RR changes."]),
    (&["last"], &["/last", "Your last match: result, score, map, agent, K/D/A, ACS and RR."]),
    (&["tran", "translate"], &[
        "/tran [room] [n] [language]",
        "Privately translates the last n chat lines (default: the room you're in).",
        "Example: /tran 5   or   /tran party 3 en",
    ]),
    (&["send"], &[
        "/send <room> <language> <message>",
        "Translates your message and posts it to party, pregame, team or all.",
        "Example: /send team ko gl hf",
    ]),
    (&["ask"], &["/ask <question>", "Asks your AI provider. Only you see the answer."]),
    (&["ai"], &[
        "/ai [party|team|all] <prompt>",
        "Writes a line with your AI provider: posted to the room you name,",
        "or shown only to you without one.",
    ]),
    (&["ascii"], &[
        "/ascii [party|team|all] <text>",
        "Big block letters: posted to the room you name, or a private preview.",
    ]),
    (&["dodge"], &["/dodge", "Leaves agent select. Only runs when whispered to me."]),
    (&["party"], &["/party join <code or link>   /party leave", "Joins a party by invite code, or leaves your party."]),
    (&["code"], &["/code create", "Creates your party's invite code and link, sent only to you."]),
    (&["rage"], &[
        "/rage <name or agent>   /rage off <name>   /rage",
        "Posts your calm reply once to someone raging, then answers them",
        "up to 2 more times (60 s apart) and tells you when they rage again.",
        "Two Cloves? I ask which one: reply 2 or en. Or say it: /rage en clove",
    ]),
    (&["bs"], &[
        "/bs [team|all|party]",
        "Posts your call-out line (set on the Bot page). Typed in a room, it",
        "posts there; otherwise to Team in a match, Party outside one.",
    ]),
    (&["online", "offline", "mobile", "status", "enable", "disable", "presence"], &[
        "$online  $offline  $mobile  $status",
        "Sets how friends see you. $enable / $disable turn the masking on or off.",
    ]),
    (&["help"], &["/help [command]", "Lists commands, or explains one: /help tran"]),
];

const HELP_OVERVIEW: &[&str] = &[
    "Commands (when you whisper me, the / is optional):",
    "Match: /who /met /rr /last /tran",
    "Chat: /send /ask /ai /ascii",
    "Party: /party join|leave /code create /dodge",
    "Rage: /rage <name or agent> replies calmly to a raging player",
    "Call out: /bs [team|all|party] posts your line",
    "Presence: $online $offline $mobile $status",
    "In party/team/all chat: /tran /who /met /rr /last /rage /bs /help and $.",
    "Details: /help <command>, e.g. /help tran",
];

/// The `/help` answer: the overview, or the lines for one command.
pub fn help_lines(topic: Option<&str>) -> Vec<String> {
    let lines: &[&str] = match topic {
        None => HELP_OVERVIEW,
        Some(topic) => match HELP_TOPICS.iter().find(|(names, _)| names.contains(&topic)) {
            Some((_, lines)) => lines,
            None => return vec![format!("No command called '{topic}'. Try /help.")],
        },
    };
    lines.iter().map(|line| (*line).to_string()).collect()
}

/// Read-only answers about you and the match, always private: `/who` (the
/// lobby), `/rr` (rank and recent RR), `/last` (your last match) and `/met`
/// (who in the lobby you have played with or against recently).
///
/// Not reserved: players saved custom triggers with these names (a `.last`
/// that runs `.tran team 3` is common) before they existed, so a saved trigger
/// wins wherever both match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickCommand {
    Who,
    Rr,
    Last,
    Met,
    /// `/rage <player>`, `/rage off <player>`, `/rage` (list): see `commands::rage`.
    Rage(String),
    /// `/bs [party|team|all]`: posts your call-out line; see `commands::bs`.
    Bs(String),
}

impl QuickCommand {
    /// Typed in `room`: a `/bs` that names no room posts back into that room.
    pub fn typed_in(self, room: Option<ChatChannel>) -> Self {
        match (self, room) {
            (QuickCommand::Bs(rest), Some(room)) if rest.trim().is_empty() => {
                QuickCommand::Bs(room.as_str().to_string())
            }
            (command, _) => command,
        }
    }
}

pub fn parse_quick_command(input: &str) -> Option<QuickCommand> {
    if let Some(rest) = command_rest(input, "rage") {
        return Some(QuickCommand::Rage(rest.to_string()));
    }
    if let Some(rest) = command_rest(input, "bs") {
        return Some(QuickCommand::Bs(rest.to_string()));
    }
    [
        ("who", QuickCommand::Who),
        ("rr", QuickCommand::Rr),
        ("last", QuickCommand::Last),
        ("met", QuickCommand::Met),
    ]
        .into_iter()
        .find(|(name, _)| command_rest(input, name).is_some())
        .map(|(_, command)| command)
}

/// Bot DM sent when a command is typed in a group room instead of whispered.
pub fn group_command_hint(body: &str) -> String {
    format!(
        "Commands only run when you whisper them to me, not in party, pregame, team or all chat (/tran /who /rr /last /met /rage /bs do). Not sent: {}",
        body.trim()
    )
}

/// A `.tran`/`.translate` typed into a group room, as the command to run.
///
/// Only history translation runs from a room: it reads chat and answers in a
/// private whisper, so unlike `.dodge` or `.send` a stray line can't act on the
/// match. Without a room of its own it translates the room it was typed in.
/// Returns `None` for every other line.
pub fn history_translate_for_room(body: &str, room: ChatChannel) -> Option<String> {
    let rest = history_translate_rest(body)?;
    let names_room = rest.split_whitespace().any(|word| ChatChannel::parse(word).is_some());
    let command = if names_room {
        format!(".tran {rest}")
    } else {
        format!(".tran {} {rest}", room.as_str())
    };
    Some(command.trim_end().to_string())
}

pub fn is_skippable_history_line(body: &str) -> bool {
    let body = body.trim();
    body.is_empty() || is_builtin_command(body) || body.starts_with('$')
}

fn parse_history_count(raw: &str) -> Option<usize> {
    let digits = raw.trim().trim_matches(|c| c == '[' || c == ']');
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// What actually goes into the room: original first, translation under it.
pub fn outgoing_translation_body(original: &str, translated: &str) -> String {
    let original = original.trim();
    let translated = translated.trim();
    if original.is_empty() {
        return translated.to_string();
    }
    if translated.is_empty() || original.eq_ignore_ascii_case(translated) {
        return original.to_string();
    }
    format!("{original}\n{translated}")
}

/// Parses and fully validates a command.
///
/// Validation covers all four things the spec calls for - channel, language,
/// non-empty message, and (by the caller, which knows the live session) channel
/// availability. Availability is deliberately *not* checked here: this function
/// is pure so it can be tested without a Riot Client, and the caller re-checks
/// against live CIDs immediately afterwards.
pub fn parse_translation_command(
    input: &str,
    provider: &str,
) -> Result<TranslationCommand, RiotError> {
    parse_translation_command_with_fallback(input, provider, None)
}

pub fn parse_translation_command_with_fallback(
    input: &str,
    provider: &str,
    default_language: Option<&str>,
) -> Result<TranslationCommand, RiotError> {
    let trimmed = input.trim_start();
    if !is_translation_command(trimmed) {
        return Err(RiotError::InvalidCommand(
            "Commands must start with /send.".into(),
        ));
    }
    parse_dot_send(&trimmed[5..], provider, default_language)
}

fn parse_dot_send(
    rest: &str,
    provider: &str,
    default_language: Option<&str>,
) -> Result<TranslationCommand, RiotError> {
    let rest = rest.trim();
    let (channel_input, after_channel) = split_first_token(rest);
    let Some(channel) = ChatChannel::parse(channel_input) else {
        return Err(RiotError::InvalidCommand(format!(
            "Unknown chat channel '{channel_input}'. Use party, pregame, team or all."
        )));
    };

    let after_channel = after_channel.trim();
    if after_channel.is_empty() {
        return Err(RiotError::EmptyMessage);
    }

    let (first, remainder) = split_first_token(after_channel);
    let (language, language_input, message) = if first.eq_ignore_ascii_case("none") {
        if remainder.trim().is_empty() {
            return Err(RiotError::EmptyMessage);
        }
        ("none".to_string(), first.to_string(), remainder.to_string())
    } else if first.eq_ignore_ascii_case("auto") {
        // Explicit "use whatever Settings is set to". Omitting the token reaches
        // the same default in the branch below, but only by failing to parse the
        // first word — which silently swallows it when a message happens to open
        // with a language name. Naming the intent keeps the message intact.
        let Some(default) = default_language
            .and_then(|value| crate::translate::resolve_target_language(provider, value))
        else {
            return Err(RiotError::InvalidCommand(
                "No default translation language is set. Pick one in Settings.".into(),
            ));
        };
        if remainder.trim().is_empty() {
            return Err(RiotError::EmptyMessage);
        }
        (default, first.to_string(), remainder.to_string())
    } else if let Some(language) = crate::translate::resolve_target_language(provider, first) {
        if remainder.trim().is_empty() {
            return Err(RiotError::EmptyMessage);
        }
        (language, first.to_string(), remainder.to_string())
    } else if let Some(default) = default_language
        .and_then(|value| crate::translate::resolve_target_language(provider, value))
    {
        (default.clone(), default, after_channel.to_string())
    } else {
        return Err(RiotError::InvalidCommand(format!(
            "Unknown language '{first}'. Use /send {{channel}} {{language}} {{message}}."
        )));
    };

    Ok(TranslationCommand {
        channel,
        language,
        language_input,
        message,
    })
}

fn split_first_token(value: &str) -> (&str, &str) {
    match value.split_once(char::is_whitespace) {
        Some((head, tail)) => (head, tail),
        None => (value, ""),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_lifecycle_command_keeps_its_own_destination() {
        let command = CustomBotCommand {
            when: CustomCommandWhen::OnMatchEnd,
            enabled: true,
            queue_scope: CustomCommandQueueScope::All,
            trigger: String::new(),
            action: "send".into(),
            channel: "party".into(),
            language: "none".into(),
            message: "gg".into(),
            count: 1,
        };
        assert_eq!(
            find_lifecycle_commands(
                std::slice::from_ref(&command),
                CustomCommandWhen::OnMatchEnd
            ),
            vec![command.clone()]
        );
        assert_eq!(
            lifecycle_destination(&command),
            LifecycleDestination::Group("party".into())
        );
    }

    #[test]
    fn a_blank_or_direct_channel_still_whispers() {
        // Every lifecycle row saved before group destinations existed has an
        // empty channel. Treating that as a group would post it in public.
        for channel in ["", "direct", "DIRECT", "  "] {
            let command = CustomBotCommand {
                when: CustomCommandWhen::OnPregame,
                enabled: true,
                queue_scope: CustomCommandQueueScope::All,
                trigger: String::new(),
                action: "send".into(),
                channel: channel.into(),
                language: "none".into(),
                message: "hi".into(),
                count: 1,
            };
            assert_eq!(
                lifecycle_destination(&command),
                LifecycleDestination::Direct,
                "{channel:?}"
            );
        }
    }

    use super::*;

    fn parse(input: &str) -> Result<TranslationCommand, RiotError> {
        parse_translation_command(input, "google")
    }

    #[test]
    fn slash_prefix_supports_builtins_and_preserves_arguments() {
        for input in [
            "/send team none hello /world",
            "/tran 2",
            "/translate team 2",
            "/dodge",
            "/ai hello",
            "/ask hello",
            "/ascii gg",
        ] {
            assert!(is_builtin_command(input), "{input}");
            assert!(is_skippable_history_line(input), "{input}");
        }
        assert_eq!(
            parse("  /SEND team none hello /world").unwrap().message,
            "hello /world"
        );
        assert_eq!(
            parse_history_translate_command("/TRAN 2", "google", Some("en"))
                .unwrap()
                .count,
            2
        );
        assert_eq!(
            parse_ai_command("/AI team hello /world").unwrap().1,
            "hello /world"
        );
        assert_eq!(
            parse_ask_command("/ASK hello /world").unwrap(),
            "hello /world"
        );
        assert_eq!(
            crate::riot::ascii_art::parse_ascii_command("/ASCII gg")
                .unwrap()
                .text,
            "GG"
        );
        for input in [
            "/sendfriend hi",
            "/translatex",
            "/asciify gg",
            "/asker",
            "//dodge",
            "/🙂",
        ] {
            assert!(!is_builtin_command(input), "{input}");
        }
    }

    #[test]
    fn slash_custom_triggers_alias_dotted_and_bare_triggers() {
        let commands = [custom(
            CustomCommandWhen::Command,
            ".gg",
            "send",
            "team",
            "good game",
        )];
        assert!(find_custom_command("/GG", &commands).is_some());
        assert_eq!(normalize_custom_trigger(" /GG "), ".gg");
        assert!(is_reserved_custom_trigger("/send"));
        let commands = [custom(
            CustomCommandWhen::Command,
            "/gg",
            "send",
            "team",
            "good game",
        )];
        assert!(find_custom_command(".gg", &commands).is_some());
    }

    #[test]
    fn party_commands_validate_actions_and_invite_codes() {
        for input in [
            ".party join TUE693",
            "/party join tue693",
            "  /PARTY JOIN \"TUE693\"  ",
        ] {
            assert_eq!(
                parse_party_command(input).unwrap(),
                PartyCommand::Join("TUE693".into())
            );
        }
        assert_eq!(
            parse_party_command("/party leave").unwrap(),
            PartyCommand::Leave
        );
        assert_eq!(
            parse_party_command(".CODE CREATE").unwrap(),
            PartyCommand::CreateCode
        );
        for input in [
            "/party",
            "/party join",
            "/party join \"\"",
            "/party join ../x",
            "/party join a b",
            "/party join \"TUE693",
            "/party leave extra",
            "/party kick",
            "/code",
            "/code create extra",
            "/code delete",
            "party leave",
        ] {
            assert!(parse_party_command(input).is_err(), "{input}");
        }
        for trigger in ["party", ".party", "/party", "code", ".code", "/code"] {
            assert!(is_reserved_custom_trigger(trigger), "{trigger}");
        }
        assert!(!is_builtin_command("/partytime"));
        assert!(!is_builtin_command("/codec"));
    }

    fn custom(
        when: CustomCommandWhen,
        trigger: &str,
        action: &str,
        channel: &str,
        message: &str,
    ) -> CustomBotCommand {
        CustomBotCommand {
            when,
            enabled: true,
            queue_scope: CustomCommandQueueScope::All,
            trigger: trigger.into(),
            action: action.into(),
            channel: channel.into(),
            language: "none".into(),
            message: message.into(),
            count: 1,
        }
    }

    #[test]
    fn old_json_defaults_when_to_command() {
        let command: CustomBotCommand = serde_json::from_value(serde_json::json!({
            "trigger": "eco",
            "action": "send",
            "channel": "team",
            "language": "none",
            "message": "save",
            "count": 5
        }))
        .unwrap();
        assert_eq!(command.when, CustomCommandWhen::Command);
        assert!(command.enabled);
        assert_eq!(command.queue_scope, CustomCommandQueueScope::All);
    }

    #[test]
    fn queue_scope_filters_warmup_and_competitive_modes() {
        use CustomCommandQueueScope::*;
        assert!(All.matches_queue(Some("deathmatch")));
        assert!(All.matches_queue(Some("")));
        assert!(All.matches_queue(None));

        assert!(Competitive.matches_queue(Some("competitive")));
        assert!(Competitive.matches_queue(Some("COMPETITIVE")));
        assert!(!Competitive.matches_queue(Some("unrated")));
        assert!(!Competitive.matches_queue(Some("deathmatch")));
        assert!(!Competitive.matches_queue(None));

        assert!(Standard.matches_queue(Some("competitive")));
        assert!(Standard.matches_queue(Some("unrated")));
        assert!(Standard.matches_queue(Some("swiftplay")));
        assert!(Standard.matches_queue(Some("premier")));
        assert!(!Standard.matches_queue(Some("deathmatch")));
        assert!(!Standard.matches_queue(Some("hurm")));
        assert!(!Standard.matches_queue(Some("ggteam")));
        assert!(!Standard.matches_queue(Some("skirmish2v2")));
        assert!(!Standard.matches_queue(Some("custom")));
        assert!(!Standard.matches_queue(Some("")));
    }

    #[test]
    fn disabled_custom_commands_are_skipped_for_triggers_and_lifecycle() {
        let mut manual = custom(CustomCommandWhen::Command, ".gg", "send", "team", "gg");
        manual.enabled = false;
        let mut lifecycle = custom(
            CustomCommandWhen::OnMatchStart,
            "",
            "send",
            "direct",
            "scout",
        );
        lifecycle.enabled = false;
        let active_lifecycle = custom(
            CustomCommandWhen::OnMatchStart,
            "",
            "send",
            "all",
            "gl hf!",
        );

        assert!(find_custom_command(".gg", &[manual]).is_none());
        assert_eq!(
            find_lifecycle_commands(
                &[lifecycle, active_lifecycle.clone()],
                CustomCommandWhen::OnMatchStart,
            ),
            vec![active_lifecycle]
        );
    }

    #[test]
    fn ai_and_ask_are_reserved_custom_triggers() {
        for trigger in [".ai", "/ai", ".ask", "/ask"] {
            assert!(is_reserved_custom_trigger(trigger), "{trigger}");
        }
    }

    #[test]
    fn split_custom_messages_splits_on_double_pipe_and_newlines_with_cap() {
        assert_eq!(
            split_custom_messages("Line 1 || Line 2\nLine 3 ||   || Line 4", 10),
            vec!["Line 1", "Line 2", "Line 3", "Line 4"]
        );
        assert_eq!(
            split_custom_messages("a || b || c || d", 2),
            vec!["a", "b"]
        );
        assert!(split_custom_messages("  || \n  ", 5).is_empty());
    }

    #[test]
    fn lifecycle_lookup_returns_every_valid_entry_in_saved_order() {
        let invalid = CustomBotCommand {
            when: CustomCommandWhen::OnMatchStart,
            enabled: true,
            queue_scope: CustomCommandQueueScope::All,
            trigger: String::new(),
            action: "tran".into(),
            channel: "team".into(),
            language: "none".into(),
            message: "invalid".into(),
            count: 1,
        };
        let first = CustomBotCommand {
            when: CustomCommandWhen::OnMatchStart,
            enabled: true,
            queue_scope: CustomCommandQueueScope::All,
            trigger: String::new(),
            action: "send".into(),
            channel: "direct".into(),
            language: "none".into(),
            message: "first".into(),
            count: 1,
        };
        let second = CustomBotCommand {
            message: "second".into(),
            ..first.clone()
        };

        // "tran" is not a lifecycle action, so the first entry drops out; the
        // other two are both kept, in the order the list holds them.
        assert_eq!(
            find_lifecycle_commands(
                &[invalid, first.clone(), second.clone()],
                CustomCommandWhen::OnMatchStart,
            ),
            vec![first, second]
        );
    }

    #[test]
    fn lifecycle_lookup_skips_empty_messages_and_accepts_group_rooms() {
        let empty = CustomBotCommand {
            when: CustomCommandWhen::OnPregame,
            enabled: true,
            queue_scope: CustomCommandQueueScope::All,
            trigger: String::new(),
            action: "send".into(),
            channel: "direct".into(),
            language: "none".into(),
            message: "   ".into(),
            count: 1,
        };
        let group = CustomBotCommand {
            message: "hello".into(),
            channel: "team".into(),
            ..empty.clone()
        };
        // A blank message has nothing to post, whatever room it names. A group
        // room used to be skipped here too, back when a lifecycle message could
        // only ever be a Dummy Bot whisper.
        assert_eq!(
            find_lifecycle_commands(std::slice::from_ref(&empty), CustomCommandWhen::OnPregame),
            Vec::new()
        );
        assert_eq!(
            find_lifecycle_commands(&[empty, group.clone()], CustomCommandWhen::OnPregame),
            vec![group]
        );
    }

    #[test]
    fn lifecycle_entries_do_not_match_chat_triggers() {
        let commands = vec![custom(
            CustomCommandWhen::OnPregame,
            "ready",
            "send",
            "direct",
            "Agent select",
        )];
        assert!(find_custom_command("ready", &commands).is_none());
    }

    #[test]
    fn direct_send_expands_without_entering_dot_send_syntax() {
        let command = custom(
            CustomCommandWhen::Command,
            "dm",
            "send",
            "direct",
            "raw template",
        );
        assert_eq!(
            expand_matched_custom_command(&command, "Ascent"),
            Some(ExpandedCustomCommand::Direct {
                language: "none".into(),
                message: "Ascent".into(),
            })
        );
        assert_eq!(expand_custom_command("dm", &[command]), None);
    }

    #[test]
    fn group_and_history_expansion_remain_typed() {
        let group = custom(
            CustomCommandWhen::Command,
            "gg",
            "send",
            "team",
            "good game",
        );
        assert_eq!(
            expand_matched_custom_command(&group, "good game"),
            Some(ExpandedCustomCommand::Group(
                ".send team none good game".into()
            ))
        );
        let history = custom(CustomCommandWhen::Command, "last", "tran", "team", "");
        assert_eq!(
            expand_matched_custom_command(&history, ""),
            Some(ExpandedCustomCommand::History(".tran team 1".into()))
        );
    }

    #[test]
    fn auto_uses_the_settings_language_without_eating_the_message() {
        let command = parse_translation_command_with_fallback(
            ".send team auto gl hf",
            "google",
            Some("zh-TW"),
        )
        .unwrap();
        assert_eq!(command.channel, ChatChannel::Team);
        assert_eq!(command.language, "zh-TW");
        assert_eq!(command.language_input, "auto");
        // The whole message survives; only the "auto" token is consumed.
        assert_eq!(command.message, "gl hf");
    }

    #[test]
    fn auto_is_case_insensitive_like_the_other_language_tokens() {
        let command =
            parse_translation_command_with_fallback(".send all AUTO hello", "google", Some("ko"))
                .unwrap();
        assert_eq!(command.language, "ko");
        assert_eq!(command.message, "hello");
    }

    #[test]
    fn auto_without_a_configured_default_is_rejected_rather_than_sent_untranslated() {
        let error = parse_translation_command_with_fallback(".send team auto gg", "google", None)
            .unwrap_err();
        assert!(matches!(error, RiotError::InvalidCommand(_)), "{error:?}");
    }

    #[test]
    fn auto_still_requires_a_message() {
        let error =
            parse_translation_command_with_fallback(".send team auto", "google", Some("ko"))
                .unwrap_err();
        assert!(matches!(error, RiotError::EmptyMessage), "{error:?}");
    }

    #[test]
    fn a_message_opening_with_a_language_word_is_kept_whole_under_auto() {
        // Without the explicit token this message would lose "german" to the
        // language slot; "auto" is what makes the intent unambiguous.
        let command = parse_translation_command_with_fallback(
            ".send team auto german players incoming",
            "google",
            Some("ko"),
        )
        .unwrap();
        assert_eq!(command.language, "ko");
        assert_eq!(command.message, "german players incoming");
    }

    #[test]
    fn parses_the_documented_examples() {
        let team = parse(".send team german hello").unwrap();
        assert_eq!(team.channel, ChatChannel::Team);
        assert_eq!(team.language, "de");
        assert_eq!(team.message, "hello");

        let all = parse(".send all french hello everyone").unwrap();
        assert_eq!(all.channel, ChatChannel::All);
        assert_eq!(all.language, "fr");
        assert_eq!(all.message, "hello everyone");

        let party = parse(".send party japanese how are you?").unwrap();
        assert_eq!(party.channel, ChatChannel::Party);
        assert_eq!(party.language, "ja");
        assert_eq!(party.message, "how are you?");
    }

    #[test]
    fn every_channel_keyword_resolves_to_its_own_variant() {
        assert_eq!(
            parse(".send party de x").unwrap().channel,
            ChatChannel::Party
        );
        assert_eq!(
            parse(".send pregame de x").unwrap().channel,
            ChatChannel::Pregame
        );
        assert_eq!(parse(".send team de x").unwrap().channel, ChatChannel::Team);
        assert_eq!(parse(".send all de x").unwrap().channel, ChatChannel::All);
    }

    #[test]
    fn parsing_all_never_yields_team() {
        // The Java original read `all` and then sent to the team CID. The
        // parser is the first place that bug could reappear, so pin it here as
        // well as at the routing layer.
        for input in [
            ".send all german push a",
            ".send ALL german push a",
            ".send All german push a",
        ] {
            assert_eq!(parse(input).unwrap().channel, ChatChannel::All);
        }
    }

    #[test]
    fn regioned_language_codes_are_consumed_not_left_in_the_message() {
        // `.send party ko-KR …` used to fall through to Settings zh-TW and
        // post "ko-KR" as part of the text. The locale must be the language.
        let command = parse_translation_command_with_fallback(
            ".send party ko-KR do u like 金正恩",
            "google",
            Some("zh-TW"),
        )
        .unwrap();
        assert_eq!(command.channel, ChatChannel::Party);
        assert_eq!(command.language, "ko");
        assert_eq!(command.language_input, "ko-KR");
        assert_eq!(command.message, "do u like 金正恩");

        let ja = parse(".send team ja-JP gl hf").unwrap();
        assert_eq!(ja.language, "ja");
        assert_eq!(ja.message, "gl hf");

        // `.send team kr …` used to miss Korean (`ko`) and either error or
        // keep "kr" in the message while translating to Settings zh-TW.
        let kr =
            parse_translation_command_with_fallback(".send team kr gl hf", "google", Some("zh-TW"))
                .unwrap();
        assert_eq!(kr.language, "ko");
        assert_eq!(kr.language_input, "kr");
        assert_eq!(kr.message, "gl hf");

        let us = parse(".send all us gl hf").unwrap();
        assert_eq!(us.language, "en");
        assert_eq!(us.message, "gl hf");
        let jp = parse(".send party jp gl hf").unwrap();
        assert_eq!(jp.language, "ja");
        assert_eq!(jp.message, "gl hf");
    }

    #[test]
    fn chinese_region_codes_resolve_with_underscore_hyphen_or_slash() {
        for input in [
            ".send party zh_tw hello",
            ".send party zh-tw hello",
            ".send party zh/tw hello",
            ".send party zhtw hello",
        ] {
            let command = parse(input).unwrap();
            assert_eq!(command.channel, ChatChannel::Party);
            assert_eq!(command.language, "zh-TW");
            assert_eq!(command.message, "hello", "{input}");
        }

        for input in [
            ".send all zh_cn hello",
            ".send all zh-cn hello",
            ".send all zh/cn hello",
            ".send all zhcn hello",
        ] {
            let command = parse(input).unwrap();
            assert_eq!(command.channel, ChatChannel::All);
            assert_eq!(command.language, "zh-CN");
            assert_eq!(command.message, "hello", "{input}");
        }
    }

    #[test]
    fn slashes_inside_the_message_survive_intact() {
        let command = parse(".send all french go a/b then rotate // fast").unwrap();
        assert_eq!(command.message, "go a/b then rotate // fast");
        assert_eq!(command.channel, ChatChannel::All);
    }

    #[test]
    fn unicode_quotes_backslashes_and_newlines_survive_intact() {
        let body = "\"quoted\" back\\slash \u{65e5}\u{672c}\u{8a9e} \u{1f3af}\nsecond line";
        let command = parse(&format!(".send team german {body}")).unwrap();
        assert_eq!(command.message, body);
    }

    #[test]
    fn a_message_that_is_only_whitespace_is_rejected() {
        assert!(matches!(
            parse(".send team german   "),
            Err(RiotError::EmptyMessage)
        ));
        assert!(matches!(
            parse(".send team   "),
            Err(RiotError::EmptyMessage)
        ));
    }

    #[test]
    fn bad_channels_and_languages_are_named_in_the_error() {
        let channel_error = parse(".send spectator german hi").unwrap_err();
        assert!(channel_error.to_string().contains("spectator"));

        let language_error = parse(".send team klingon hi").unwrap_err();
        assert!(language_error.to_string().contains("klingon"));
    }

    #[test]
    fn non_commands_are_rejected_and_not_mistaken_for_chat_commands() {
        assert!(parse("hello team").is_err());
        assert!(!is_translation_command("hello team"));
        assert!(!is_translation_command("translate this for me"));
    }

    #[test]
    fn the_retired_slash_form_is_no_longer_a_command() {
        // `TR/send/...` used to be the only spelling. It is now ordinary chat
        // text, so it must neither parse nor be recognised by the poller.
        assert!(parse("TR/send/team/german/hello").is_err());
        assert!(!is_translation_command("TR/send/team/german/hello"));
        assert!(!is_translation_command("tr/send/all/french/hi"));
        assert!(!is_skippable_history_line("TR/send/team/german/hello"));
    }

    #[test]
    fn parses_the_spaced_dot_send_form() {
        let command = parse(".send party zh_tw hello everyone").unwrap();
        assert_eq!(command.channel, ChatChannel::Party);
        assert_eq!(command.language, "zh-TW");
        assert_eq!(command.message, "hello everyone");

        let team = parse(".SEND team french gl hf").unwrap();
        assert_eq!(team.channel, ChatChannel::Team);
        assert_eq!(team.language, "fr");
        assert_eq!(team.message, "gl hf");
    }

    #[test]
    fn dot_send_can_omit_language_when_a_default_is_supplied() {
        let command = parse_translation_command_with_fallback(
            ".send party hello everyone",
            "google",
            Some("zh-TW"),
        )
        .unwrap();
        assert_eq!(command.language, "zh-TW");
        assert_eq!(command.message, "hello everyone");
        assert!(parse(".send party hello everyone").is_err());
    }

    #[test]
    fn dot_send_none_is_an_explicit_no_translation_mode() {
        let command = parse_translation_command_with_fallback(
            ".send team none keep this exact text",
            "google",
            Some("ko"),
        )
        .unwrap();

        assert_eq!(command.channel, ChatChannel::Team);
        assert_eq!(command.language, "none");
        assert_eq!(command.language_input, "none");
        assert_eq!(command.message, "keep this exact text");
    }

    #[test]
    fn blank_custom_language_is_none_and_preserves_a_message_starting_with_none() {
        let command = CustomBotCommand {
            when: CustomCommandWhen::Command,
            enabled: true,
            queue_scope: CustomCommandQueueScope::All,
            trigger: "pass".into(),
            action: "send".into(),
            channel: "team".into(),
            language: String::new(),
            message: "none shall pass".into(),
            count: 0,
        };
        let expanded = expand_custom_command(".pass", &[command]).unwrap();
        let parsed =
            parse_translation_command_with_fallback(&expanded, "google", Some("ko")).unwrap();

        assert_eq!(parsed.language, "none");
        assert_eq!(parsed.message, "none shall pass");
    }

    #[test]
    fn outgoing_body_keeps_the_original_and_the_translation() {
        assert_eq!(
            outgoing_translation_body("hello everyone", "bonjour tout le monde"),
            "hello everyone\nbonjour tout le monde"
        );
        assert_eq!(outgoing_translation_body("hello", "hello"), "hello");
    }

    #[test]
    fn expands_custom_send_and_tran_shortcuts() {
        let commands = vec![
            CustomBotCommand {
                when: CustomCommandWhen::Command,
                enabled: true,
                queue_scope: CustomCommandQueueScope::All,
                trigger: "gg".into(),
                action: "send".into(),
                channel: "team".into(),
                language: "zh_tw".into(),
                message: "gl hf".into(),
                count: 0,
            },
            CustomBotCommand {
                when: CustomCommandWhen::Command,
                enabled: true,
                queue_scope: CustomCommandQueueScope::All,
                trigger: ".last".into(),
                action: "tran".into(),
                channel: "party".into(),
                language: String::new(),
                message: String::new(),
                count: 3,
            },
        ];
        assert_eq!(
            expand_custom_command(".gg", &commands).as_deref(),
            Some(".send team zh_tw gl hf")
        );
        assert_eq!(
            expand_custom_command("GG", &commands).as_deref(),
            Some(".send team zh_tw gl hf")
        );
        assert_eq!(
            expand_custom_command(".last", &commands).as_deref(),
            Some(".tran party 3")
        );
        assert!(expand_custom_command(".send", &commands).is_none());
        assert!(is_reserved_custom_trigger("tran"));
    }

    #[test]
    fn finds_a_saved_command_without_losing_its_template() {
        let command = CustomBotCommand {
            when: CustomCommandWhen::Command,
            enabled: true,
            queue_scope: CustomCommandQueueScope::All,
            trigger: "scout".into(),
            action: "send".into(),
            channel: "team".into(),
            language: "none".into(),
            message: "Enemy KDA: {{enemy_team_kda}}".into(),
            count: 0,
        };

        assert_eq!(
            find_custom_command(".scout", std::slice::from_ref(&command)),
            Some(command)
        );
        assert!(find_custom_command(".send", &[]).is_none());
    }

    #[test]
    fn whispers_run_commands_without_a_prefix() {
        assert_eq!(dm_command_line("who"), "/who");
        assert_eq!(dm_command_line("  Tran 3 ko "), "/Tran 3 ko");
        assert_eq!(dm_command_line("help rr"), "/help rr");
    }

    #[test]
    fn whispers_keep_prefixed_and_ordinary_lines() {
        for line in ["/who", ".tran 2", "$offline", "online", "gg", "whoever"] {
            assert_eq!(dm_command_line(line), line, "{line}");
        }
    }

    #[test]
    fn help_takes_any_prefix_and_an_optional_command() {
        assert_eq!(parse_help_command("/help"), Some(None));
        assert_eq!(parse_help_command("$help"), Some(None));
        assert_eq!(parse_help_command(".HELP /Tran"), Some(Some("tran".into())));
        assert_eq!(parse_help_command("$help $offline"), Some(Some("offline".into())));
        assert_eq!(parse_help_command("help"), None);
        assert_eq!(parse_help_command("/helpme"), None);
    }

    #[test]
    fn help_explains_commands_by_name_or_alias() {
        assert_eq!(help_lines(Some("who"))[0], "/who");
        assert_eq!(help_lines(Some("translate"))[0], "/tran [room] [n] [language]");
        assert_eq!(help_lines(Some("offline"))[0], "$online  $offline  $mobile  $status");
        assert_eq!(help_lines(Some("nope")), ["No command called 'nope'. Try /help."]);
        assert_eq!(help_lines(None)[0], "Commands (when you whisper me, the / is optional):");
    }

    #[test]
    fn every_help_line_fits_one_whisper() {
        let topics = HELP_TOPICS.iter().flat_map(|(names, _)| names.iter().map(|name| Some(*name)));
        for topic in std::iter::once(None).chain(topics) {
            for line in help_lines(topic) {
                assert!(line.chars().count() <= 80, "{topic:?}: {line}");
            }
        }
    }

    #[test]
    fn every_builtin_name_has_help() {
        for name in BUILTIN_NAMES {
            assert!(!help_lines(Some(name))[0].starts_with("No command"), "{name}");
        }
    }

    #[test]
    fn quick_commands_parse_with_either_prefix() {
        assert_eq!(parse_quick_command(".who"), Some(QuickCommand::Who));
        assert_eq!(parse_quick_command("/RR"), Some(QuickCommand::Rr));
        assert_eq!(parse_quick_command(".last"), Some(QuickCommand::Last));
        assert_eq!(parse_quick_command("/met"), Some(QuickCommand::Met));
        assert!(is_builtin_command("/who"));
        // Saved triggers named like them keep working.
        assert!(!is_reserved_custom_trigger("last"));
    }

    #[test]
    fn quick_commands_need_the_whole_word() {
        for body in [".whoami", ".rrr", ".lastmatch", "/meta", "who", "rr"] {
            assert_eq!(parse_quick_command(body), None, "{body}");
        }
    }

    #[test]
    fn tran_typed_in_a_room_translates_that_room() {
        assert_eq!(
            history_translate_for_room(".tran 3", ChatChannel::Pregame).as_deref(),
            Some(".tran pregame 3")
        );
        assert_eq!(
            history_translate_for_room("/translate", ChatChannel::Team).as_deref(),
            Some(".tran team")
        );
    }

    #[test]
    fn tran_that_names_a_room_keeps_it() {
        assert_eq!(
            history_translate_for_room(".tran party 2 ko", ChatChannel::Pregame).as_deref(),
            Some(".tran party 2 ko")
        );
    }

    #[test]
    fn other_commands_typed_in_a_room_do_not_run() {
        for body in [".dodge", ".send team none hi", ".ai gl", ".tranx", "hello"] {
            assert_eq!(history_translate_for_room(body, ChatChannel::Pregame), None, "{body}");
        }
    }

    #[test]
    fn parses_history_translate_count_and_optional_channel() {
        let defaulted = parse_history_translate_command(".tran", "google", Some("zh-TW")).unwrap();
        assert_eq!(defaulted.count, 1);
        assert_eq!(defaulted.channel, None);
        assert_eq!(defaulted.language, "zh-TW");

        let bracket = parse_history_translate_command(".tran [5]", "google", Some("en")).unwrap();
        assert_eq!(bracket.count, 5);

        let numbered =
            parse_history_translate_command(".translate 3", "google", Some("en")).unwrap();
        assert_eq!(numbered.count, 3);

        let team = parse_history_translate_command(".tran team 5", "google", Some("en")).unwrap();
        assert_eq!(team.channel, Some(ChatChannel::Team));
        assert_eq!(team.count, 5);

        assert!(is_history_translate_command(".tran [5]"));
        assert!(is_history_translate_command("  .TRANSLATE 2"));
        assert!(!is_history_translate_command(".send party zh_tw hi"));
        assert!(!is_history_translate_command(".transit"));
        assert!(is_skippable_history_line(".tran [5]"));
        assert!(is_skippable_history_line(".send party zh_tw hi"));
        assert!(is_skippable_history_line(".dodge"));
        assert!(!is_skippable_history_line("Haha, stultusne es?"));
        assert_eq!(
            parse_history_translate_command(".tran 99", "google", Some("en"))
                .unwrap()
                .count,
            HISTORY_TRANSLATE_MAX
        );
    }

    #[test]
    fn the_prefix_check_is_case_insensitive_and_ignores_leading_space() {
        assert!(is_translation_command(".send party zh_tw hi"));
        assert!(is_translation_command("  .SEND team french hi"));
        assert!(!is_translation_command(".sendfriend hi"));
        assert_eq!(
            parse("  .SEND all french hi").unwrap().channel,
            ChatChannel::All
        );
    }

    #[test]
    fn dodge_is_a_reserved_bare_command() {
        assert!(is_dodge_command(".dodge"));
        assert!(is_dodge_command("  .DODGE"));
        assert!(is_dodge_command(".dodge now"));
        assert!(!is_dodge_command(".dodger"));
        assert!(!is_dodge_command("dodge"));
        assert!(is_reserved_custom_trigger("dodge"));
        assert!(is_reserved_custom_trigger(".dodge"));
    }

    #[test]
    fn ascii_cannot_be_shadowed_by_a_custom_trigger() {
        assert!(is_reserved_custom_trigger("ascii"));
        assert!(is_reserved_custom_trigger(".ascii"));
        assert!(is_reserved_custom_trigger(".ASCII"));
        // A trigger that merely starts with the word is still the player's.
        assert!(!is_reserved_custom_trigger(".asciify"));

        let saved = vec![custom(
            CustomCommandWhen::Command,
            ".ascii",
            "send",
            "team",
            "hijacked",
        )];
        assert!(find_custom_command(".ascii gg", &saved).is_none());
        assert!(expand_custom_command(".ascii gg", &saved).is_none());
    }

    #[test]
    fn ascii_commands_are_skipped_by_history_translation() {
        assert!(is_skippable_history_line(".ascii gg"));
        assert!(is_skippable_history_line(".ascii team nice"));
        assert!(!is_skippable_history_line(".asciify gg"));
    }

    #[test]
    fn ai_and_ask_commands_parse_their_destination_and_text() {
        assert!(
            is_ai_command(".AI team gg") && !is_ai_command(".ascii gg") && !is_ai_command(".aim")
        );
        assert!(is_ask_command(".ask why") && !is_ask_command(".ascii why"));
        assert_eq!(
            parse_ai_command(".ai team hype us up").unwrap(),
            (Some(ChatChannel::Team), "hype us up".into())
        );
        assert_eq!(
            parse_ai_command(".ai say gg").unwrap(),
            (None, "say gg".into())
        );
        assert!(parse_ai_command(".ai team").is_err());
        assert_eq!(
            parse_ask_command(".ask  counter Raze? ").unwrap(),
            "counter Raze?"
        );
        assert!(parse_ask_command(".ask").is_err());
        assert!(is_skippable_history_line(".ai all gg") && is_skippable_history_line(".ask hi"));
    }

    #[test]
    fn bs_posts_back_into_the_room_it_was_typed_in() {
        assert_eq!(parse_quick_command("/bs"), Some(QuickCommand::Bs(String::new())));
        assert_eq!(parse_quick_command(".bs all"), Some(QuickCommand::Bs("all".into())));
        assert_eq!(dm_command_line("bs team"), "/bs team");
        let typed = |line: &str, room| parse_quick_command(line).map(|command| command.typed_in(room));
        assert_eq!(typed("/bs", Some(ChatChannel::All)), Some(QuickCommand::Bs("all".into())));
        // A room it names wins; whispers have no room to fall back to.
        assert_eq!(typed("/bs party", Some(ChatChannel::All)), Some(QuickCommand::Bs("party".into())));
        assert_eq!(typed("/bs", None), Some(QuickCommand::Bs(String::new())));
        assert_eq!(typed("/who", Some(ChatChannel::Team)), Some(QuickCommand::Who));
    }
}
