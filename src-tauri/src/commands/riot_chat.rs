//! Tauri surface for VALORANT chat.
//!
//! # State
//!
//! [`RiotChatState`] holds `Arc<RwLock<Option<RiotChatClient>>>`. The client is
//! cached and reused for as long as the lockfile it was built from stays
//! byte-identical; a changed port, password or pid means the Riot Client
//! restarted or the player switched accounts, and the cached client is replaced
//! rather than retried.
//!
//! The lock is only ever held long enough to clone the client out or swap a new
//! one in. Every network call happens on a cloned `RiotChatClient` with no
//! guard held, so a slow or hanging Riot Client cannot block an unrelated
//! command. `reqwest::Client` clones share one connection pool, so this is
//! cheap.
//!
//! # Errors
//!
//! Commands return `Result<_, String>` built from [`RiotError`]'s `Display`,
//! which is sanitized at the source: no password, no `Authorization` header,
//! no raw response body. Nothing here re-formats an error with extra context
//! that could reintroduce those.

use crate::riot::ascii_art;
use crate::riot::chat::RiotChatClient;
use crate::riot::chat_command::{self, TranslationCommand};
use crate::riot::chat_lifecycle::{LifecycleTracker, LifecycleTransition, PhaseObservation};
use crate::riot::dedup::SeenMessages;
use crate::riot::error::RiotError;
use crate::riot::lockfile;
use crate::riot::models::{ChatChannel, ChatMessage, ConnectionStatus};
use crate::store::ConfigStore;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{oneshot, Mutex, RwLock};

/// Events pushed to the frontend by the poller.
pub const EVENT_MESSAGE: &str = "riot-chat://message";
pub const EVENT_COMMAND: &str = "riot-chat://command";
pub const EVENT_ERROR: &str = "riot-chat://error";

const DEFAULT_POLL_INTERVAL_MS: u64 = 1_500;
const MIN_POLL_INTERVAL_MS: u64 = 500;

#[derive(Default)]
pub struct RiotChatState {
    client: Arc<RwLock<Option<RiotChatClient>>>,
    poller: Arc<Mutex<Option<Poller>>>,
}

struct Poller {
    shutdown: oneshot::Sender<()>,
    task: tauri::async_runtime::JoinHandle<()>,
}

impl RiotChatState {
    /// Starts the in-game `.send` poller. Restarts if one is already running.
    pub async fn begin_polling(&self, app: AppHandle, interval_ms: Option<u64>) {
        self.stop_polling().await;

        let interval = poll_interval(interval_ms);
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let client_slot = self.client.clone();

        let task = tauri::async_runtime::spawn(async move {
            poll_loop(app, client_slot, interval, shutdown_rx).await;
        });

        *self.poller.lock().await = Some(Poller {
            shutdown: shutdown_tx,
            task,
        });
    }

    /// Returns a ready client, rebuilding it if the lockfile moved underneath
    /// us. Never holds a lock across an await that touches the network.
    pub async fn client(&self) -> Result<RiotChatClient, RiotError> {
        let lockfile = lockfile::read()?;

        {
            let guard = self.client.read().await;
            if let Some(existing) = guard.as_ref() {
                if existing.lockfile() == &lockfile {
                    return Ok(existing.clone());
                }
            }
        }

        let fresh = RiotChatClient::from_lockfile(lockfile)?;
        *self.client.write().await = Some(fresh.clone());
        Ok(fresh)
    }

    async fn forget_client(&self) {
        *self.client.write().await = None;
    }

    /// Stops a running poller and waits for the task to finish.
    ///
    /// Idempotent, so it is safe to call on app exit whether or not polling was
    /// ever started.
    pub async fn stop_polling(&self) {
        let taken = self.poller.lock().await.take();
        if let Some(poller) = taken {
            // A closed receiver just means the task already exited.
            let _ = poller.shutdown.send(());
            let _ = poller.task.await;
        }
    }
}

fn sanitized(error: RiotError) -> String {
    error.to_string()
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn connect_riot_chat(
    state: State<'_, RiotChatState>,
) -> Result<ConnectionStatus, String> {
    let client = state.client().await.map_err(sanitized)?;
    let available_channels = client.available_channels().await;

    Ok(ConnectionStatus {
        connected: true,
        client_name: client.lockfile().name.clone(),
        available_channels,
    })
}

#[tauri::command]
pub async fn disconnect_riot_chat(state: State<'_, RiotChatState>) -> Result<(), String> {
    state.stop_polling().await;
    state.forget_client().await;
    Ok(())
}

#[tauri::command]
pub async fn get_chat_messages(
    channel: ChatChannel,
    state: State<'_, RiotChatState>,
) -> Result<Vec<ChatMessage>, String> {
    let client = state.client().await.map_err(sanitized)?;
    client.get_messages(channel).await.map_err(sanitized)
}

#[tauri::command]
pub async fn send_chat_message(
    channel: ChatChannel,
    message: String,
    state: State<'_, RiotChatState>,
) -> Result<(), String> {
    let client = state.client().await.map_err(sanitized)?;
    client
        .send_message(channel, &message)
        .await
        .map_err(sanitized)
}

#[tauri::command]
pub async fn get_available_chat_channels(
    state: State<'_, RiotChatState>,
) -> Result<Vec<ChatChannel>, String> {
    let client = state.client().await.map_err(sanitized)?;
    Ok(client.available_channels().await)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationOutcome {
    pub channel: ChatChannel,
    pub language: String,
    pub original: String,
    pub translated: String,
}

pub(crate) struct PreparedTranslation {
    pub live_cid: String,
    pub body: String,
    pub reply: String,
}

/// Runs a `.send {channel} {language} {message}` command.
///
/// The channel parsed from the command is the channel the translation is sent
/// to. It is resolved once, and if that room is not live the command fails with
/// [`RiotError::ChannelUnavailable`] - there is no substitution of a
/// neighbouring room for the one that was asked for.
#[tauri::command]
pub async fn send_translated_chat_message(
    command: String,
    app: AppHandle,
    state: State<'_, RiotChatState>,
) -> Result<TranslationOutcome, String> {
    let client = state.client().await.map_err(sanitized)?;
    let config = translator_config(&app);
    let parsed = chat_command::parse_translation_command_with_fallback(
        &command,
        &config.provider,
        Some(config.target_language.as_str()),
    )
    .map_err(sanitized)?;

    run_translation_command(&client, &parsed, &config, Some(&app))
        .await
        .map_err(sanitized)
}

/// Runs a typed command without going through the Tauri command wrapper.
///
/// Used by the ValoUtils Bot whisper path so `.send ...` sent as a DM is
/// handled the same way as a line typed in party/team/all.
pub async fn execute_typed_translation(
    command: &str,
    app: Option<&AppHandle>,
) -> Result<TranslationOutcome, crate::riot::error::RiotError> {
    let client = RiotChatClient::connect()?;
    let config = app
        .map(translator_config)
        .unwrap_or_else(|| TranslatorConfig {
            provider: "google".into(),
            deepl_api_key: String::new(),
            target_language: "en".into(),
        });
    let parsed = chat_command::parse_translation_command_with_fallback(
        command,
        &config.provider,
        Some(config.target_language.as_str()),
    )?;
    run_translation_command(&client, &parsed, &config, app).await
}

pub(crate) async fn prepare_typed_translation(
    command: &str,
    app: Option<&AppHandle>,
    pinned_live_cid: Option<&str>,
) -> Result<PreparedTranslation, crate::riot::error::RiotError> {
    let client = RiotChatClient::connect()?;
    let config = app
        .map(translator_config)
        .unwrap_or_else(|| TranslatorConfig {
            provider: "google".into(),
            deepl_api_key: String::new(),
            target_language: "en".into(),
        });
    let parsed = chat_command::parse_translation_command_with_fallback(
        command,
        &config.provider,
        Some(config.target_language.as_str()),
    )?;
    let prepared =
        prepare_translation_command(&client, &parsed, &config, app, pinned_live_cid, false).await?;
    let reply = format_translation_reply(&prepared.outcome);
    Ok(PreparedTranslation {
        live_cid: prepared.live_cid,
        body: prepared.body,
        reply,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResolvedCustomCommand {
    History(String),
    Group(String),
    Direct(String),
}

struct DirectTranslationRequest {
    message: String,
    provider: String,
    source_language: String,
    target_language: String,
    deepl_api_key: String,
}

fn direct_translation_request(
    language: &str,
    message: &str,
    config: &TranslatorConfig,
) -> Result<Option<DirectTranslationRequest>, RiotError> {
    let language = language.trim();
    if language.is_empty() || language.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    // "auto" defers to the Settings target language; the group path resolves it
    // in the .send parser, and direct whispers never touch that parser.
    let requested = if language.eq_ignore_ascii_case("auto") {
        config.target_language.trim()
    } else {
        language
    };
    if requested.is_empty() {
        return Err(RiotError::InvalidCommand(
            "No default translation language is set. Pick one in Settings.".into(),
        ));
    }
    let target_language = crate::translate::resolve_target_language(&config.provider, requested)
        .ok_or_else(|| RiotError::InvalidCommand(format!("Unknown language '{requested}'.")))?;
    Ok(Some(DirectTranslationRequest {
        message: message.to_string(),
        provider: config.provider.clone(),
        source_language: "auto".into(),
        target_language,
        deepl_api_key: config.deepl_api_key.clone(),
    }))
}

async fn resolve_direct_message(
    language: &str,
    message: &str,
    app: Option<&AppHandle>,
) -> Result<String, RiotError> {
    let config = app
        .map(translator_config)
        .unwrap_or_else(|| TranslatorConfig {
            provider: "google".into(),
            deepl_api_key: String::new(),
            target_language: "en".into(),
        });
    let Some(request) = direct_translation_request(language, message, &config)? else {
        return Ok(message.to_string());
    };
    crate::translate::translate_text(
        &request.message,
        &request.provider,
        &request.source_language,
        &request.target_language,
        &request.deepl_api_key,
    )
    .await
    .map(|translated| translated.text)
    .map_err(RiotError::InvalidCommand)
}

async fn resolve_matched_custom_command(
    command: &chat_command::CustomBotCommand,
    app: Option<&AppHandle>,
) -> Result<Option<ResolvedCustomCommand>, RiotError> {
    let resolved_message = if command.action.trim().eq_ignore_ascii_case("send") {
        match app {
            Some(app) => super::bot_template::resolve_custom_message(app, &command.message).await,
            None => crate::riot::chat_template::render_template(&command.message, &HashMap::new()),
        }
    } else {
        command.message.clone()
    };
    let Some(expanded) = chat_command::expand_matched_custom_command(command, &resolved_message)
    else {
        return Ok(None);
    };
    match expanded {
        chat_command::ExpandedCustomCommand::History(command) => {
            Ok(Some(ResolvedCustomCommand::History(command)))
        }
        chat_command::ExpandedCustomCommand::Group(command) => {
            Ok(Some(ResolvedCustomCommand::Group(command)))
        }
        chat_command::ExpandedCustomCommand::Direct { language, message } => {
            let message = resolve_direct_message(&language, &message, app).await?;
            Ok(Some(ResolvedCustomCommand::Direct(message)))
        }
    }
}

fn deliver_proactive_direct_with(
    body: &str,
    mut deliver: impl FnMut(&str) -> Result<(), String>,
) -> Result<String, RiotError> {
    let parts = chat_command::split_custom_messages(body, chat_command::DIRECT_SPLIT_MAX);
    for part in &parts {
        deliver(part).map_err(RiotError::InvalidCommand)?;
    }
    Ok("Dummy Bot sent you a direct message.".into())
}

fn deliver_proactive_direct(body: &str) -> Result<String, RiotError> {
    deliver_proactive_direct_with(body, |message| {
        crate::presence_proxy::send_bot_direct(message)
            .map(|_| ())
            .map_err(|error| error.to_string())
    })
}

fn deliver_source_reply_direct(body: String) -> String {
    body
}

pub(crate) async fn resolve_custom_command_for_bot(
    input: &str,
    app: Option<&AppHandle>,
) -> Result<Option<ResolvedCustomCommand>, RiotError> {
    let commands = load_custom_commands(app);
    let Some(command) = chat_command::find_custom_command(input, &commands) else {
        return Ok(None);
    };
    resolve_matched_custom_command(&command, app).await
}

pub async fn execute_maybe_custom_command(
    input: &str,
    app: Option<&AppHandle>,
) -> Option<Result<String, crate::riot::error::RiotError>> {
    let resolved = match resolve_custom_command_for_bot(input, app).await {
        Ok(Some(resolved)) => resolved,
        Ok(None) => return None,
        Err(error) => return Some(Err(error)),
    };
    match resolved {
        ResolvedCustomCommand::History(command) => {
            Some(execute_history_translation(&command, app).await)
        }
        ResolvedCustomCommand::Group(command) => Some(
            execute_typed_translation(&command, app)
                .await
                .map(|outcome| format_translation_reply(&outcome)),
        ),
        ResolvedCustomCommand::Direct(body) => Some(Ok(deliver_source_reply_direct(body))),
    }
}

/// Which executor owns a line typed into the Chat tab composer.
///
/// Split out from [`chat_command`] so the routing can be tested without a Riot
/// Client: everything past this point needs a live session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerCommand {
    /// `.tran` / `.translate` — returns a summary to print locally.
    History(String),
    /// `.send` — translates and posts to a room.
    Translate(String),
    /// A saved `Send` command whose message may still contain templates.
    Custom(chat_command::CustomBotCommand),
    /// `.dodge` — leave agent select.
    Dodge,
    /// `.ascii` — block text, posted only when a channel is named.
    Ascii(String),
    /// `.ai` — post an AI-written line to a group room.
    Ai(String),
    /// `.ask` — an AI answer shown only to the player.
    Ask(String),
    /// Join/leave a party or create its invite code; replies stay private.
    Party(String),
    /// `.who`, `.rr` or `.last` — read-only answers shown only to the player.
    Quick(chat_command::QuickCommand),
    /// `/help [command]`.
    Help(Option<String>),
    Unknown,
}

/// Routes a composer line, expanding a custom trigger first.
///
/// Unlike the in-game poller, a bare word is never a command here: the
/// composer is where the player writes ordinary messages, and matching `gg`
/// would make it impossible to ever say "gg".
///
/// A leading `.` or `/` is required *here* rather than trusted from the caller,
/// because [`chat_command::expand_custom_command`] deliberately normalises a
/// bare trigger into a dotted one for the in-game path - so without this guard
/// every trigger word would still be swallowed.
pub fn classify_composer_command(
    input: &str,
    commands: &[chat_command::CustomBotCommand],
) -> ComposerCommand {
    let trimmed = input.trim();
    if !chat_command::has_command_prefix(trimmed) {
        return ComposerCommand::Unknown;
    }
    if let Some(command) = chat_command::find_custom_command(trimmed, commands) {
        if command.action.trim().eq_ignore_ascii_case("send") {
            return ComposerCommand::Custom(command);
        }
    }
    if chat_command::is_party_command(trimmed) {
        return ComposerCommand::Party(trimmed.to_string());
    }
    if let Some(topic) = chat_command::parse_help_command(trimmed) {
        return ComposerCommand::Help(topic);
    }
    let expanded = chat_command::expand_custom_command(trimmed, commands)
        .unwrap_or_else(|| trimmed.to_string());
    if chat_command::is_history_translate_command(&expanded) {
        ComposerCommand::History(expanded)
    } else if chat_command::is_translation_command(&expanded) {
        ComposerCommand::Translate(expanded)
    } else if chat_command::is_dodge_command(&expanded) {
        ComposerCommand::Dodge
    } else if ascii_art::is_ascii_command(&expanded) {
        ComposerCommand::Ascii(expanded)
    } else if chat_command::is_ai_command(&expanded) {
        ComposerCommand::Ai(expanded)
    } else if chat_command::is_ask_command(&expanded) {
        ComposerCommand::Ask(expanded)
    } else if let Some(quick) = chat_command::parse_quick_command(&expanded) {
        ComposerCommand::Quick(quick)
    } else {
        ComposerCommand::Unknown
    }
}

/// Runs a command typed into the Chat tab composer.
///
/// The raw line is never posted to the room - the frontend routes here instead
/// of `chat:send` precisely so a mistyped command does not leak into chat.
#[tauri::command]
pub async fn chat_command(args: Vec<Value>, app: AppHandle) -> Result<Value, ()> {
    let input = args
        .first()
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if input.trim().is_empty() {
        return Ok(json!({ "success": false, "error": "Command is empty." }));
    }
    Ok(match run_composer_command(&input, &app, false).await {
        Ok(reply) => json!({ "success": true, "reply": reply }),
        Err(error) => json!({ "success": false, "error": error }),
    })
}

/// Executes a `.` or `/` command the way the Chat composer does and returns the text
/// to show the player. Shared with the in-app Dummy Bot chat, where
/// `in_bot_chat` makes a Direct custom command answer in that thread instead of
/// whispering through the game relay.
pub(crate) async fn run_composer_command(
    input: &str,
    app: &AppHandle,
    in_bot_chat: bool,
) -> Result<String, String> {
    let app = app.clone();
    let commands = load_custom_commands(Some(&app));
    let outcome = match classify_composer_command(input, &commands) {
        ComposerCommand::History(command) => {
            execute_history_translation(&command, Some(&app)).await
        }
        ComposerCommand::Translate(command) => execute_typed_translation(&command, Some(&app))
            .await
            .map(|outcome| format_translation_reply(&outcome)),
        ComposerCommand::Custom(command) => {
            match resolve_matched_custom_command(&command, Some(&app)).await {
                Ok(Some(ResolvedCustomCommand::History(command))) => {
                    execute_history_translation(&command, Some(&app)).await
                }
                Ok(Some(ResolvedCustomCommand::Group(command))) => {
                    execute_typed_translation(&command, Some(&app))
                        .await
                        .map(|outcome| format_translation_reply(&outcome))
                }
                Ok(Some(ResolvedCustomCommand::Direct(body))) if in_bot_chat => Ok(body),
                Ok(Some(ResolvedCustomCommand::Direct(body))) => deliver_proactive_direct(&body),
                Ok(None) => Err(RiotError::InvalidCommand(
                    "Saved custom command is invalid.".into(),
                )),
                Err(error) => Err(error),
            }
        }
        ComposerCommand::Dodge => execute_dodge(Some(&app)).await,
        ComposerCommand::Party(line) => execute_party_command(&line, Some(&app)).await,
        ComposerCommand::Ascii(line) => match ascii_art::parse_ascii_command(&line) {
            Ok(parsed) => match parsed.channel {
                Some(channel) => post_ascii_art(channel, parsed.payload, Some(&app))
                    .await
                    .map(|_| format_ascii_reply(channel)),
                // Private by default, like `.ai`: the art is shown only here.
                None => Ok(parsed.payload),
            },
            Err(error) => Err(error),
        },
        ComposerCommand::Ai(line) if ai_posts_to_room(&line) => {
            execute_ai_command(&line, Some(&app))
                .await
                .map(|(channel, _)| format_ai_reply(channel))
        }
        // Private by default: the answer is shown only under the composer.
        ComposerCommand::Ai(line) | ComposerCommand::Ask(line) => ai_command_reply(&line).await,
        ComposerCommand::Quick(quick) => {
            let command = if matches!(quick, chat_command::QuickCommand::Bs(_)) { "bs" } else { "rage" };
            let lines = super::quick_stats::reply_lines(quick, Some(&app)).await;
            // In the Chat box a bare answer to /rage's or /bs's "Which one?"
            // would be posted to the room; the Bot page takes it like a whisper.
            let lines = if in_bot_chat { lines } else { super::rage::composer_lines(lines, command) };
            Ok(lines.join("\n"))
        }
        ComposerCommand::Help(topic) => Ok(chat_command::help_lines(topic.as_deref()).join("\n")),
        ComposerCommand::Unknown => return Err(format!("Unknown command '{}'.", input.trim())),
    };
    outcome.map_err(|error| error.to_string())
}

/// Whether `body` starts with a saved custom trigger spelled with a leading
/// `.` or `/`. Bare trigger words stay ordinary chat in a room.
pub(crate) fn is_prefixed_custom_trigger(body: &str, app: Option<&AppHandle>) -> bool {
    chat_command::has_command_prefix(body)
        && chat_command::find_custom_command(body, &load_custom_commands(app)).is_some()
}

fn load_custom_commands(app: Option<&AppHandle>) -> Vec<chat_command::CustomBotCommand> {
    let Some(app) = app else {
        return Vec::new();
    };
    let Some(store) = app.try_state::<ConfigStore>() else {
        return Vec::new();
    };
    store
        .get("botCustomCommands")
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub async fn execute_party_command(
    input: &str,
    app: Option<&AppHandle>,
) -> Result<String, RiotError> {
    let command = chat_command::parse_party_command(input)?;
    let app = app.ok_or(RiotError::RiotClientNotRunning)?;
    match command {
        chat_command::PartyCommand::Join(code) => {
            join_party_by_code(app, &code).await.map(|code| format!("Joined party {code}."))
        }
        chat_command::PartyCommand::Leave => {
            let riot = riot_state(app)?;
            crate::riot::api::with_api(&riot, |api| async move {
                api.party_leave().await?;
                Ok("Left the party.".to_string())
            })
            .await
        }
        chat_command::PartyCommand::CreateCode => create_party_invite_code(app)
            .await
            .map(|code| format!("Party invite code: {code}")),
    }
}

fn riot_state(app: &AppHandle) -> Result<tauri::State<'_, crate::riot::client::RiotState>, RiotError> {
    app.try_state::<crate::riot::client::RiotState>()
        .ok_or(RiotError::RiotClientNotRunning)
}

/// Riot's party link, as the game's Party Link panel shows it.
pub(crate) fn party_link(code: &str) -> String {
    format!("https://gg.riotgames.com/VAL?joinCode={code}")
}

/// The invite code from a pasted party link (`...?joinCode=ABC123`), or the
/// text itself when it is a bare code.
pub(crate) fn party_code_from_input(input: &str) -> String {
    let input = input.trim();
    let lower = input.to_ascii_lowercase();
    match lower.find("joincode=") {
        Some(start) => input[start + "joincode=".len()..]
            .split(['&', '#', ' '])
            .next()
            .unwrap_or_default()
            .to_string(),
        None => input.to_string(),
    }
}

async fn current_party_id(api: &crate::riot::api::RiotApiClient) -> Result<String, RiotError> {
    let player = api.party_get_by_player(&api.puuid).await?;
    Ok(player
        .get("CurrentPartyID")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "You are not in a party.".to_string())?
        .to_string())
}

/// Party codes go through the game's party service, which only answers while
/// VALORANT itself is running; with just the Riot Client open Riot's replies are
/// confusing, so say what to do instead.
pub(crate) const PARTY_NEEDS_GAME: &str =
    "Open VALORANT first: party codes and links only work while the game is running.";

async fn ensure_game_running() -> Result<(), RiotError> {
    if super::riot_launch::valorant_running_async().await {
        Ok(())
    } else {
        Err(RiotError::Other(PARTY_NEEDS_GAME.into()))
    }
}

/// Creates an invite code for the signed-in player's current party.
pub(crate) async fn create_party_invite_code(app: &AppHandle) -> Result<String, RiotError> {
    ensure_game_running().await?;
    let riot = riot_state(app)?;
    crate::riot::api::with_api(&riot, |api| async move {
        let party_id = current_party_id(&api).await?;
        let party = api.party_create_code(&party_id).await?;
        let code = party
            .get("InviteCode")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "Riot did not return a party invite code.".to_string())?;
        Ok(code.to_string())
    })
    .await
}

/// Turns off the current party's invite code and party link.
pub(crate) async fn disable_party_invite_code(app: &AppHandle) -> Result<(), RiotError> {
    ensure_game_running().await?;
    let riot = riot_state(app)?;
    crate::riot::api::with_api(&riot, |api| async move {
        let party_id = current_party_id(&api).await?;
        api.party_disable_code(&party_id).await?;
        Ok(())
    })
    .await
}

/// Joins a party by invite code or pasted party link. Codes are letters and
/// digits, case-insensitive; returns the normalized code.
pub(crate) async fn join_party_by_code(app: &AppHandle, code: &str) -> Result<String, RiotError> {
    let chat_command::PartyCommand::Join(code) =
        chat_command::parse_party_command(&format!(".party join {}", party_code_from_input(code)))?
    else {
        return Err(RiotError::InvalidCommand("Enter a party code.".into()));
    };
    ensure_game_running().await?;
    let riot = riot_state(app)?;
    crate::riot::api::with_api(&riot, |api| {
        let code = code.clone();
        async move {
            api.party_join_by_code(&code).await?;
            Ok(code)
        }
    })
    .await
}

async fn party_error_reply(error: RiotError) -> Value {
    if error.is_login_required() {
        return json!({ "success": false, "code": "loginRequired" });
    }
    if error.to_string() == PARTY_NEEDS_GAME {
        return json!({ "success": false, "code": "valorantNotRunning", "error": PARTY_NEEDS_GAME });
    }
    match super::rate_limited_reply(&error.to_string()).await {
        Some(reply) => reply,
        None => json!({ "success": false, "code": error.code(), "error": error }),
    }
}

/// Creates an invite code for the current party: `{ success, inviteCode, link }`.
#[tauri::command]
pub async fn party_code_create(app: AppHandle) -> Result<Value, ()> {
    Ok(match create_party_invite_code(&app).await {
        Ok(code) => json!({ "success": true, "inviteCode": code, "link": party_link(&code) }),
        Err(error) => party_error_reply(error).await,
    })
}

/// Turns off the current party's invite code and link: `{ success }`.
#[tauri::command]
pub async fn party_code_disable(app: AppHandle) -> Result<Value, ()> {
    Ok(match disable_party_invite_code(&app).await {
        Ok(()) => json!({ "success": true }),
        Err(error) => party_error_reply(error).await,
    })
}

/// Joins a party by invite code or party link (`args: [code]`): `{ success, inviteCode }`.
#[tauri::command]
pub async fn party_code_join(args: Vec<Value>, app: AppHandle) -> Result<Value, ()> {
    let code = args.first().and_then(Value::as_str).unwrap_or_default().to_string();
    Ok(match join_party_by_code(&app, &code).await {
        Ok(code) => json!({ "success": true, "inviteCode": code }),
        Err(error) => party_error_reply(error).await,
    })
}

/// Leaves the current pre-game lobby via GLZ `POST /pregame/v1/matches/{id}/quit`.
pub async fn execute_dodge(app: Option<&AppHandle>) -> Result<String, RiotError> {
    let Some(app) = app else {
        return Err(RiotError::RiotClientNotRunning);
    };
    let Some(riot) = app.try_state::<crate::riot::client::RiotState>() else {
        return Err(RiotError::RiotClientNotRunning);
    };

    let result = crate::riot::api::with_api(&riot, |api| async move {
        let pre = match api.pregame_get_player(&api.puuid).await {
            Ok(pre) => pre,
            Err(error) => {
                return if is_not_in_game_error(&error) {
                    Ok(DodgeResult::NotInPregame)
                } else {
                    Err(error)
                };
            }
        };
        let Some(match_id) = pre
            .get("MatchID")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            return Ok(DodgeResult::NotInPregame);
        };
        match api.pregame_quit(match_id).await {
            Ok(_) => Ok(DodgeResult::Left),
            Err(error) if is_not_in_game_error(&error) => Ok(DodgeResult::NotInPregame),
            Err(error) => Err(error),
        }
    })
    .await;

    match result {
        Ok(DodgeResult::Left) => Ok("Left agent select.".into()),
        Ok(DodgeResult::NotInPregame) => {
            Err(RiotError::InvalidCommand("Not in agent select.".into()))
        }
        Err(error) => Err(dodge_api_error(error)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DodgeResult {
    Left,
    NotInPregame,
}

fn dodge_api_error(error: RiotError) -> RiotError {
    match error {
        RiotError::Other(message) if is_not_in_game_error(&message) => {
            RiotError::InvalidCommand("Not in agent select.".into())
        }
        RiotError::Other(_) => RiotError::InvalidCommand("Could not leave agent select.".into()),
        error => error,
    }
}

fn is_not_in_game_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("\"status\":404") || lower.contains("resource_not_found")
}

// ---------------------------------------------------------------------------
// .ascii
// ---------------------------------------------------------------------------

pub(crate) fn format_ascii_reply(channel: ChatChannel) -> String {
    format!("Sent ASCII art to {channel}.")
}

/// Resolves the room for a verbatim group post (`.ascii`, `.ai`) without sending.
async fn prepare_group_post(
    channel: ChatChannel,
    payload: String,
    app: Option<&AppHandle>,
) -> Result<(RiotChatClient, ChatChannel, InternalPreparedTranslation), RiotError> {
    let client = RiotChatClient::connect()?;
    let config = app
        .map(translator_config)
        .unwrap_or_else(|| TranslatorConfig {
            provider: "google".into(),
            deepl_api_key: String::new(),
            target_language: "en".into(),
        });
    // Artwork is posted verbatim, so it rides the untranslated path rather than
    // getting its own copy of the room resolution and delivery logic.
    let request = TranslationCommand {
        channel,
        language: "none".into(),
        language_input: "none".into(),
        message: payload,
    };
    let prepared = prepare_translation_command(&client, &request, &config, app, None, true).await?;
    Ok((client, channel, prepared))
}

/// Posts rendered `.ascii` artwork to the room the command named.
///
/// A `.ascii` without a channel never gets here: like `.ai`, it is private by
/// default and its artwork goes back to the player instead. Returns the posted
/// body so the poller can record it as an echo.
async fn post_ascii_art(
    channel: ChatChannel,
    payload: String,
    app: Option<&AppHandle>,
) -> Result<String, RiotError> {
    let (client, channel, prepared) = prepare_group_post(channel, payload, app).await?;
    deliver_translated_line(
        &client,
        channel,
        &prepared.rest_cid,
        &prepared.live_cid,
        &prepared.body,
        app,
    )
    .await?;

    Ok(prepared.body)
}

/// Posts one line, unchanged, to the party, team or all room (MCP chat).
pub(crate) async fn post_to_room(
    channel: ChatChannel,
    text: String,
    app: &AppHandle,
) -> Result<(), RiotError> {
    post_ascii_art(channel, text, Some(app)).await.map(|_| ())
}

/// Prepares rendered `.ascii` artwork for the relay to post.
///
/// The relay writes the returned stanza on its own connection, the same way it
/// handles a whispered `.send`.
pub(crate) async fn prepare_ascii_for_bot(
    channel: ChatChannel,
    payload: String,
    app: Option<&AppHandle>,
) -> Result<PreparedTranslation, RiotError> {
    let (_, channel, prepared) = prepare_group_post(channel, payload, app).await?;
    Ok(PreparedTranslation {
        live_cid: prepared.live_cid,
        body: prepared.body,
        reply: format_ascii_reply(channel),
    })
}

/// Runs one AI completion and flattens it to a single chat line.
async fn ai_chat_line(system: &str, prompt: &str, max_chars: usize) -> Result<String, RiotError> {
    let text = crate::ai::complete(crate::ai::AiRequest {
        system,
        prompt,
        max_tokens: 400,
        timeout: crate::ai::REQUEST_TIMEOUT,
    })
    .await
    .map_err(|error| RiotError::Other(error.to_string()))?;
    let line = super::bot_template::clean_ai_line(&text, max_chars);
    if line.is_empty() {
        return Err(RiotError::Other("AI provider returned no text.".into()));
    }
    Ok(line)
}

/// Parses a `.ai` that names a room, then writes the line and prepares it for
/// posting. Without a channel `.ai` is private; see [`ai_command_reply`].
async fn prepare_ai_command(
    line: &str,
    app: Option<&AppHandle>,
) -> Result<(RiotChatClient, ChatChannel, InternalPreparedTranslation), RiotError> {
    let (explicit, prompt) = chat_command::parse_ai_command(line)?;
    let Some(channel) = explicit else {
        return Err(RiotError::InvalidCommand(
            "Name a channel to post: /ai {party|team|all} <prompt>.".into(),
        ));
    };
    let text = ai_chat_line(crate::ai::prompts::BOT_LINE, &prompt, 200).await?;
    prepare_group_post(channel, text, app).await
}

/// Whether a `.ai` line names a room to post to. Anything else is private.
pub(crate) fn ai_posts_to_room(line: &str) -> bool {
    matches!(chat_command::parse_ai_command(line), Ok((Some(_), _)))
}

/// The private answer for `.ask`, or for `.ai` without a channel.
pub async fn ai_command_reply(line: &str) -> Result<String, RiotError> {
    if chat_command::is_ask_command(line) {
        return execute_ask(line).await;
    }
    let (_, prompt) = chat_command::parse_ai_command(line)?;
    ai_chat_line(crate::ai::prompts::BOT_LINE, &prompt, 200).await
}

pub(crate) fn format_ai_reply(channel: ChatChannel) -> String {
    format!("Sent AI message to {channel}.")
}

/// Writes one line with AI and posts it to the group room the line names.
async fn execute_ai_command(
    line: &str,
    app: Option<&AppHandle>,
) -> Result<(ChatChannel, String), RiotError> {
    let (client, channel, prepared) = prepare_ai_command(line, app).await?;
    deliver_translated_line(
        &client,
        channel,
        &prepared.rest_cid,
        &prepared.live_cid,
        &prepared.body,
        app,
    )
    .await?;
    Ok((channel, prepared.body))
}

/// Prepares a `.ai` whispered to the Dummy Bot; it must name a channel.
pub(crate) async fn prepare_ai_for_bot(
    line: &str,
    app: Option<&AppHandle>,
) -> Result<PreparedTranslation, RiotError> {
    let (_, channel, prepared) = prepare_ai_command(line, app).await?;
    Ok(PreparedTranslation {
        live_cid: prepared.live_cid,
        body: prepared.body,
        reply: format_ai_reply(channel),
    })
}

/// Answers `.ask` privately; nothing is posted to any room.
pub async fn execute_ask(line: &str) -> Result<String, RiotError> {
    let question = chat_command::parse_ask_command(line)?;
    let game = match crate::presence_proxy::app_handle() {
        Some(app) => super::bot_template::ask_game_context(app, false).await,
        None => None,
    };
    let request = crate::ai::prompts::ask_request(&question, game.as_deref());
    ai_chat_line(crate::ai::prompts::ASK, &request, 400).await
}

pub async fn execute_history_translation(
    command: &str,
    app: Option<&AppHandle>,
) -> Result<String, crate::riot::error::RiotError> {
    let client = RiotChatClient::connect()?;
    let config = app
        .map(translator_config)
        .unwrap_or_else(|| TranslatorConfig {
            provider: "google".into(),
            deepl_api_key: String::new(),
            target_language: "en".into(),
        });
    let parsed = chat_command::parse_history_translate_command(
        command,
        &config.provider,
        Some(config.target_language.as_str()),
    )?;

    let channels = match parsed.channel {
        Some(channel) => vec![channel],
        None => vec![
            ChatChannel::Team,
            ChatChannel::Pregame,
            ChatChannel::All,
            ChatChannel::Party,
        ],
    };

    let mut collected = Vec::new();
    if let Ok(recent) = client.get_recent_messages().await {
        collected.extend(
            recent
                .into_iter()
                .filter(|message| history_channel_matches(parsed.channel, &message.cid)),
        );
    }
    for channel in channels {
        let Ok(cid) = resolve_send_cid(&client, channel, app).await else {
            continue;
        };
        let Ok(messages) = client.get_messages_for_cid(&cid, channel).await else {
            continue;
        };
        collected.extend(messages);
    }
    for live in crate::presence_proxy::live_chat_transcript() {
        if !history_channel_matches(parsed.channel, &live.cid) {
            continue;
        }
        let Some(channel) = ChatChannel::EVERY
            .into_iter()
            .find(|channel| channel.matches_cid(&live.cid))
        else {
            continue;
        };
        collected.push(crate::riot::models::ChatMessage {
            key: format!("live:{}", live.id),
            cid: live.cid,
            channel,
            sender_puuid: live.sender,
            sender_name: String::new(),
            sender_tag: String::new(),
            body: live.body,
            timestamp: live.timestamp,
        });
    }
    for live in crate::xmpp::get_xmpp_messages().await {
        if !history_channel_matches(parsed.channel, &live.conversation_id) {
            continue;
        }
        let Some(channel) = ChatChannel::EVERY
            .into_iter()
            .find(|channel| channel.matches_cid(&live.conversation_id))
        else {
            continue;
        };
        collected.push(crate::riot::models::ChatMessage {
            key: if live.id.is_empty() {
                format!("xmpp:{}:{}", live.conversation_id, live.body)
            } else {
                live.id.clone()
            },
            cid: live.conversation_id,
            channel,
            sender_puuid: live.sender,
            sender_name: live.sender_name,
            sender_tag: String::new(),
            body: live.body,
            timestamp: live.timestamp,
        });
    }

    collected.sort_by(|left, right| left.timestamp.cmp(&right.timestamp));
    let mut seen = std::collections::HashSet::new();
    collected.retain(|message| {
        !chat_command::is_skippable_history_line(&message.body) && seen.insert(message.key.clone())
    });
    if collected.len() > parsed.count {
        collected = collected.split_off(collected.len() - parsed.count);
    }
    if collected.is_empty() {
        return Ok("No messages to translate.".into());
    }

    let mut parts = Vec::new();
    for (index, message) in collected.iter().enumerate() {
        match crate::translate::translate_text(
            &message.body,
            &config.provider,
            "auto",
            &parsed.language,
            &config.deepl_api_key,
        )
        .await
        {
            Ok(translated) => parts.push(format_history_translation_line(
                index + 1,
                &translated.source_language,
                &message.body,
                &translated.text,
            )),
            Err(_) => parts.push(format!("{}. Translation failed.", index + 1)),
        }
    }
    Ok(parts.join("\n"))
}

fn history_channel_matches(wanted: Option<ChatChannel>, cid: &str) -> bool {
    match wanted {
        None => ChatChannel::EVERY
            .into_iter()
            .any(|channel| channel.matches_cid(cid)),
        Some(ChatChannel::Team) | Some(ChatChannel::Pregame) => {
            ChatChannel::Team.matches_cid(cid) || ChatChannel::Pregame.matches_cid(cid)
        }
        Some(channel) => channel.matches_cid(cid),
    }
}

const WHISPER_LINE_LIMIT: usize = 80;
const WHISPER_PREVIEW_LIMIT: usize = 28;

fn format_history_translation_line(
    index: usize,
    source_language: &str,
    original: &str,
    translated: &str,
) -> String {
    let original = preview_history_line(original);
    let translated = preview_history_line(translated);
    let line = if source_language.is_empty() || source_language.eq_ignore_ascii_case("auto") {
        format!("{index}. {original} -> {translated}")
    } else {
        format!("{index}. [{source_language}] {original} -> {translated}")
    };
    preview_chars(&line, WHISPER_LINE_LIMIT)
}

fn preview_history_line(body: &str) -> String {
    preview_chars(
        &body.split_whitespace().collect::<Vec<_>>().join(" "),
        WHISPER_PREVIEW_LIMIT,
    )
}

fn preview_chars(value: &str, limit: usize) -> String {
    let compact = value.trim();
    if compact.chars().count() <= limit {
        return compact.to_string();
    }
    let take = limit.saturating_sub(3);
    let mut preview: String = compact.chars().take(take).collect();
    preview.push_str("...");
    preview
}

pub fn format_translation_reply(outcome: &TranslationOutcome) -> String {
    format!(
        "Sent to {} ({}): {}",
        outcome.channel, outcome.language, outcome.translated
    )
}

async fn run_translation_command(
    client: &RiotChatClient,
    parsed: &TranslationCommand,
    config: &TranslatorConfig,
    app: Option<&AppHandle>,
) -> Result<TranslationOutcome, RiotError> {
    let prepared = prepare_translation_command(client, parsed, config, app, None, true).await?;
    deliver_translated_line(
        client,
        prepared.outcome.channel,
        &prepared.rest_cid,
        &prepared.live_cid,
        &prepared.body,
        app,
    )
    .await?;

    Ok(prepared.outcome)
}

struct InternalPreparedTranslation {
    outcome: TranslationOutcome,
    rest_cid: String,
    live_cid: String,
    body: String,
}

async fn prepare_translation_command(
    client: &RiotChatClient,
    parsed: &TranslationCommand,
    config: &TranslatorConfig,
    app: Option<&AppHandle>,
    pinned_live_cid: Option<&str>,
    use_observed_room: bool,
) -> Result<InternalPreparedTranslation, RiotError> {
    let channel = effective_send_channel(parsed.channel);
    let agent_select = agent_select_room(channel);
    // Resolve and snapshot the destination before the external translation
    // request. The live relay already knows its joined MUC, so it deliberately
    // skips REST resolution when that pinned room matches the requested channel.
    let pinned_live_cid = pinned_live_cid
        .or(agent_select.as_deref())
        .filter(|cid| channel.matches_cid(cid));
    let (rest_cid, live_cid) = if let Some(cid) = pinned_live_cid {
        (cid.to_string(), cid.to_string())
    } else {
        match resolve_send_cid(client, channel, app).await {
            Ok(rest_cid) => {
                let live_cid = live_room_for_send(channel, &rest_cid, use_observed_room)
                    .ok_or(RiotError::ChannelUnavailable { channel })?;
                (rest_cid, live_cid)
            }
            Err(error) => {
                let room = game_observed_room(channel).ok_or(error)?;
                (room.clone(), room)
            }
        }
    };
    let (body, target_language) = if let Some(body) = no_translation_body(parsed) {
        (body.to_string(), "none".to_string())
    } else {
        let translated = crate::translate::translate_text(
            &parsed.message,
            &config.provider,
            "auto",
            &parsed.language,
            &config.deepl_api_key,
        )
        .await
        .map_err(RiotError::InvalidCommand)?;
        (translated.text, translated.target_language)
    };

    Ok(InternalPreparedTranslation {
        outcome: TranslationOutcome {
            channel,
            language: target_language,
            original: parsed.message.clone(),
            translated: body.clone(),
        },
        rest_cid,
        live_cid,
        body,
    })
}

fn no_translation_body(parsed: &TranslationCommand) -> Option<&str> {
    parsed
        .language
        .eq_ignore_ascii_case("none")
        .then_some(parsed.message.as_str())
}

/// During agent select the game sits in its pregame team room, which the relay
/// watched it join. Re-resolving through REST/XMPP instead fails there: REST
/// only lists core-game rooms for "team", and the app's own pregame join can
/// miss or spell the room differently, so whispered `.send team|pregame`
/// answered "channel unavailable". Gated on the game's own PREGAME presence
/// because observed rooms outlive the match they belonged to.
fn agent_select_room(channel: ChatChannel) -> Option<String> {
    agent_select_room_for(
        channel,
        crate::presence_proxy::presence_match_state()
            .session_loop_state
            .as_deref(),
        crate::presence_proxy::last_group_muc_jid(ChatChannel::Pregame),
    )
}

fn agent_select_room_for(
    channel: ChatChannel,
    session_loop_state: Option<&str>,
    observed_pregame: Option<String>,
) -> Option<String> {
    let team_side = matches!(channel, ChatChannel::Team | ChatChannel::Pregame);
    let in_agent_select =
        session_loop_state.is_some_and(|state| state.eq_ignore_ascii_case("PREGAME"));
    (team_side && in_agent_select)
        .then_some(observed_pregame)
        .flatten()
        .filter(|room| ChatChannel::Pregame.matches_cid(room))
}

/// The room the game itself joined for `channel`, as the relay saw it.
///
/// Fallback for when the Riot Client's own chat session drops ("not connected
/// to chat"): its REST conversations then 503 while VALORANT keeps chatting
/// through the relay, so `.send`/`.ascii`/`.ai` reported every room
/// unavailable. Observed rooms are cleared when the relay has no connection;
/// Team and All also need the game's INGAME presence, since they outlive the
/// match. Agent select is covered by [`agent_select_room`].
fn game_observed_room(channel: ChatChannel) -> Option<String> {
    game_observed_room_for(
        channel,
        crate::presence_proxy::presence_match_state()
            .session_loop_state
            .as_deref(),
        crate::presence_proxy::last_group_muc_jid(channel),
    )
}

fn game_observed_room_for(
    channel: ChatChannel,
    session_loop_state: Option<&str>,
    observed: Option<String>,
) -> Option<String> {
    let in_game = session_loop_state.is_some_and(|state| state.eq_ignore_ascii_case("INGAME"));
    observed.filter(|room| match channel {
        ChatChannel::Party => channel.matches_cid(room),
        ChatChannel::Team | ChatChannel::All => {
            in_game
                && channel.matches_cid(room)
                && room.to_ascii_lowercase().contains("@ares-coregame")
        }
        ChatChannel::Pregame => false,
    })
}

fn effective_send_channel(channel: ChatChannel) -> ChatChannel {
    channel
}

fn party_live_room(rest_cid: &str, observed_cid: Option<&str>) -> Option<String> {
    observed_cid
        .filter(|observed| crate::riot::models::same_party_room(rest_cid, observed))
        .map(str::to_string)
}

fn party_room_for_send(
    rest_cid: &str,
    observed_cid: Option<&str>,
    require_observed: bool,
) -> Option<String> {
    party_live_room(rest_cid, observed_cid)
        .or_else(|| (!require_observed).then(|| crate::riot::models::party_xmpp_jid(rest_cid)))
}

fn match_live_room(rest_cid: &str, observed_cid: Option<&str>) -> Option<String> {
    observed_cid
        .filter(|observed| crate::riot::models::same_side_room(rest_cid, observed))
        .map(str::to_string)
}

fn match_room_for_send(
    rest_cid: &str,
    observed_cid: Option<&str>,
    require_observed: bool,
) -> Option<String> {
    match_live_room(rest_cid, observed_cid)
        .or_else(|| (!require_observed).then(|| crate::riot::models::game_xmpp_jid(rest_cid)))
}

fn live_room_for_send(
    channel: ChatChannel,
    rest_cid: &str,
    use_observed_room: bool,
) -> Option<String> {
    match channel {
        ChatChannel::Party => party_room_for_send(
            rest_cid,
            crate::presence_proxy::last_group_muc_jid(ChatChannel::Party).as_deref(),
            !use_observed_room,
        ),
        ChatChannel::Team => Some(rest_cid.to_string()),
        ChatChannel::Pregame => match_room_for_send(
            rest_cid,
            crate::presence_proxy::last_group_muc_jid(ChatChannel::Pregame).as_deref(),
            !use_observed_room,
        ),
        ChatChannel::All if use_observed_room => Some(inject_cid_for_send(channel, rest_cid)),
        ChatChannel::All => Some(rest_cid.to_string()),
    }
}

fn prefer_active_xmpp_room(channel: ChatChannel) -> bool {
    matches!(
        channel,
        ChatChannel::Party | ChatChannel::Team | ChatChannel::Pregame
    )
}

pub fn inject_cid_for_send(channel: ChatChannel, rest_cid: &str) -> String {
    crate::presence_proxy::last_group_muc_jid(channel).unwrap_or_else(|| rest_cid.to_string())
}

async fn deliver_translated_line(
    client: &RiotChatClient,
    channel: ChatChannel,
    rest_cid: &str,
    live_cid: &str,
    body: &str,
    app: Option<&AppHandle>,
) -> Result<(), RiotError> {
    // Game relay first, then the REST chat API, then the app's own XMPP socket.
    if !crate::presence_proxy::send_group_through_game(channel, live_cid, body)
        && client.send_to_cid(rest_cid, body).await.is_err()
    {
        send_via_xmpp(app, channel, body).await?;
    }
    if let Some(app) = app {
        emit_sent_chat_message(app, live_cid, body, channel);
    }
    Ok(())
}

async fn resolve_send_cid(
    client: &RiotChatClient,
    channel: ChatChannel,
    app: Option<&AppHandle>,
) -> Result<String, RiotError> {
    if prefer_active_xmpp_room(channel) {
        if let Some(app) = app {
            if let Some(riot) = app.try_state::<crate::riot::client::RiotState>() {
                let active_room = match channel {
                    ChatChannel::Party => {
                        let (room, _) = crate::xmpp::ensure_party_xmpp_chat(&riot).await;
                        (!room.is_empty()).then_some(room)
                    }
                    ChatChannel::Team | ChatChannel::Pregame => {
                        crate::xmpp::ensure_match_xmpp_chat(&riot)
                            .await
                            .ok()
                            .and_then(|(team, _)| team)
                            .filter(|room| !room.is_empty())
                    }
                    _ => None,
                };
                if let Some(room) = active_room {
                    return Ok(room);
                }
            }
        }
    }
    if let Ok(cid) = client.resolve_cid(channel).await {
        return Ok(cid);
    }
    let Some(app) = app else {
        return Err(RiotError::ChannelUnavailable { channel });
    };
    let Some(riot) = app.try_state::<crate::riot::client::RiotState>() else {
        return Err(RiotError::ChannelUnavailable { channel });
    };
    match channel {
        ChatChannel::Party => {
            let (room, _) = crate::xmpp::ensure_party_xmpp_chat(&riot).await;
            if room.is_empty() {
                Err(RiotError::ChannelUnavailable { channel })
            } else {
                Ok(room)
            }
        }
        ChatChannel::Pregame | ChatChannel::Team | ChatChannel::All => {
            let (team, all) = crate::xmpp::ensure_match_xmpp_chat(&riot)
                .await
                .unwrap_or((None, None));
            let room = match channel {
                ChatChannel::All => all.unwrap_or_default(),
                _ => team.unwrap_or_default(),
            };
            if room.is_empty() {
                Err(RiotError::ChannelUnavailable { channel })
            } else {
                Ok(room)
            }
        }
    }
}

async fn send_via_xmpp(
    app: Option<&AppHandle>,
    channel: ChatChannel,
    body: &str,
) -> Result<(), RiotError> {
    let Some(app) = app else {
        return Err(RiotError::ChannelUnavailable { channel });
    };
    let Some(riot) = app.try_state::<crate::riot::client::RiotState>() else {
        return Err(RiotError::ChannelUnavailable { channel });
    };

    match channel {
        ChatChannel::Party => {
            let (room, _) = crate::xmpp::ensure_party_xmpp_chat(&riot).await;
            if room.is_empty() {
                return Err(RiotError::ChannelUnavailable { channel });
            }
            crate::xmpp::send_party_xmpp_message(&riot, &room, body)
                .await
                .map_err(RiotError::InvalidCommand)?;
        }
        ChatChannel::Pregame | ChatChannel::Team | ChatChannel::All => {
            let (team, all) = crate::xmpp::ensure_match_xmpp_chat(&riot)
                .await
                .unwrap_or((None, None));
            let room = match channel {
                ChatChannel::All => all.unwrap_or_default(),
                _ => team.unwrap_or_default(),
            };
            if room.is_empty() {
                return Err(RiotError::ChannelUnavailable { channel });
            }
            crate::xmpp::send_match_xmpp_message(&riot, &room, body)
                .await
                .map_err(RiotError::InvalidCommand)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Polling
// ---------------------------------------------------------------------------

/// Resolves the caller's requested interval to one the loop can safely run at.
///
/// The floor matters: each tick issues up to four conversation lookups plus a
/// history fetch per live room, all against a local HTTP server the game itself
/// depends on. An unclamped `0` would busy-loop against the Riot Client.
fn poll_interval(requested: Option<u64>) -> u64 {
    match requested {
        Some(value) => value.max(MIN_POLL_INTERVAL_MS),
        None => DEFAULT_POLL_INTERVAL_MS,
    }
}

#[tauri::command]
pub async fn start_chat_polling(
    interval_ms: Option<u64>,
    app: AppHandle,
    state: State<'_, RiotChatState>,
) -> Result<(), String> {
    state.begin_polling(app, interval_ms).await;
    Ok(())
}

#[tauri::command]
pub async fn stop_chat_polling(state: State<'_, RiotChatState>) -> Result<(), String> {
    state.stop_polling().await;
    Ok(())
}

/// One tick's worth of per-channel state.
#[derive(Default)]
struct PollMemory {
    /// Message keys already handled, bounded so a long session cannot grow it
    /// without limit.
    seen: SeenMessages,
    /// CIDs whose history has been primed. A CID appearing for the first time -
    /// on connect, or when a new match starts - has its whole history marked as
    /// seen and emits nothing, which is what stops old history being replayed.
    primed: SeenMessages,
    /// Last resolved CID per channel, used to notice a session change.
    cids: HashMap<ChatChannel, String>,
    local_puuid: Option<String>,
    lifecycle: LifecycleTracker,
    live_phase: LifecycleTracker,
    prepared_match_ends: Vec<PreparedMatchEnd>,
    match_point: MatchPointWatch,
}

/// How often a match-point round's core-game match is read.
const MATCH_POINT_CHECK: std::time::Duration = std::time::Duration::from_secs(2);

/// The match-point watch: what core-game last said about the match, logged
/// when it changes, and when it was last read.
#[derive(Default)]
struct MatchPointWatch {
    checked_at: Option<std::time::Instant>,
    seen: Option<String>,
    /// Reads in a row that found no match, so one stray 404 can't end it.
    gone: u8,
    /// Core-game said "in progress" during this watch. Only a change from that
    /// ends the match, so a field Riot fills for the whole match can't send
    /// "gg" as a match-point round starts.
    saw_in_progress: bool,
}

/// What a core-game match document says about the match being over:
/// (summary for the log, finished). `None` is a match core-game no longer has.
fn match_doc_finished(doc: Option<&Value>) -> (String, bool) {
    let Some(doc) = doc else {
        return ("match gone".into(), false);
    };
    let state = doc.get("State").and_then(Value::as_str).unwrap_or_default().trim();
    let post_game = doc.get("PostGameDetails").is_some_and(|details| !details.is_null());
    let finished = post_game || (!state.is_empty() && !state.eq_ignore_ascii_case("IN_PROGRESS"));
    (format!("State={state} postGame={}", if post_game { "yes" } else { "no" }), finished)
}

/// During a round that can end the match, reads the core-game match every
/// [`MATCH_POINT_CHECK`] and ends the match the moment it says so, so an
/// end-of-match message lands while All chat is still open: the game only
/// shows the final score as it leaves the match. Runs only when an
/// end-of-match message is waiting.
async fn watch_match_point(app: &AppHandle, memory: &mut PollMemory) -> Option<LifecycleTransition> {
    let match_id = memory.lifecycle.active_match_id()?.to_owned();
    let presence = crate::presence_proxy::presence_match_state();
    let waiting = memory.prepared_match_ends.iter().any(|prepared| prepared.match_id == match_id);
    if !waiting || !crate::riot::chat_lifecycle::next_round_can_decide(&presence) {
        memory.match_point = MatchPointWatch::default();
        return None;
    }
    let now = std::time::Instant::now();
    if memory.match_point.checked_at.is_some_and(|at| now.duration_since(at) < MATCH_POINT_CHECK) {
        return None;
    }
    memory.match_point.checked_at = Some(now);
    let riot = app.try_state::<crate::riot::client::RiotState>()?;
    let read = crate::riot::api::with_api(&riot, |api| {
        let match_id = match_id.clone();
        async move {
            match api.coregame_get_match(&match_id).await {
                Ok(doc) => Ok(Some(doc)),
                Err(error) if is_not_in_game_error(&error) => Ok(None),
                Err(error) => Err(error),
            }
        }
    })
    .await;
    let doc = match read {
        Ok(doc) => doc,
        Err(error) => {
            log::debug!("Match point watch: core-game read failed: {error}");
            return None;
        }
    };
    let (seen, says_finished) = match_doc_finished(doc.as_ref());
    memory.match_point.gone = if doc.is_none() { memory.match_point.gone.saturating_add(1) } else { 0 };
    if doc.is_some() && !says_finished {
        memory.match_point.saw_in_progress = true;
    }
    let finished = memory.match_point.saw_in_progress && (says_finished || memory.match_point.gone >= 2);
    if memory.match_point.seen.as_deref() != Some(seen.as_str()) {
        log::info!(
            "Match point watch {}-{}: {seen}",
            presence.ally_score.unwrap_or_default(),
            presence.enemy_score.unwrap_or_default()
        );
        memory.match_point.seen = Some(seen);
    }
    if !finished {
        return None;
    }
    log::info!("Match point watch: core-game says the match is over; sending end-of-match messages");
    memory.match_point = MatchPointWatch::default();
    memory.lifecycle.end_active()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PreparedMatchEnd {
    match_id: String,
    language: String,
    body: String,
    /// Captured at match start with the rest of the message: the room a match
    /// end should land in is a property of the saved command, not of whatever
    /// the client happens to be doing three polls after the match ends.
    destination: chat_command::LifecycleDestination,
}

async fn poll_loop(
    app: AppHandle,
    client_slot: Arc<RwLock<Option<RiotChatClient>>>,
    interval_ms: u64,
    mut shutdown: oneshot::Receiver<()>,
) {
    let mut ticker = tokio::time::interval(std::time::Duration::from_millis(interval_ms));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut presence_rx = crate::presence_proxy::subscribe_presence_match_state();
    let mut memory = PollMemory::default();

    loop {
        tokio::select! {
            // Biased so a shutdown request that arrives alongside a tick wins,
            // rather than racing one more round of network calls.
            biased;
            _ = &mut shutdown => break,
            Ok(()) = presence_rx.changed() => {
                let presence = presence_rx.borrow_and_update().clone();
                if let Some(transition) = memory.lifecycle.observe_presence_end(&presence) {
                    process_lifecycle_transitions(&app, &mut memory, vec![transition]).await;
                }
            }
            _ = ticker.tick() => {
                if let Err(error) = poll_once(&app, &client_slot, &mut memory).await {
                    // A closed or signed-out Riot Client is the ordinary case
                    // here, not an incident. Keep ticking so the poller
                    // recovers by itself when the client comes back.
                    if !error.is_login_required() {
                        let _ = app.emit(EVENT_ERROR, error.to_string());
                    }
                }
            }
        }
    }
}

async fn poll_once(
    app: &AppHandle,
    client_slot: &Arc<RwLock<Option<RiotChatClient>>>,
    memory: &mut PollMemory,
) -> Result<(), RiotError> {
    let client = resolve_client(client_slot).await?;

    let history_owner =
        if app.state::<ConfigStore>().get("saveMatchChatHistory") == Some(json!(true)) {
            client.local_puuid().await.ok()
        } else {
            None
        };

    if memory.local_puuid.is_none() {
        memory.local_puuid = client.local_puuid().await.ok();
    }

    for channel in ChatChannel::EVERY {
        // An unavailable channel is the normal state for most of a session.
        let cid = match client.resolve_cid(channel).await {
            Ok(cid) => cid,
            Err(RiotError::ChannelUnavailable { .. }) => {
                memory.cids.remove(&channel);
                continue;
            }
            Err(error) => return Err(error),
        };

        // A changed CID means a new match or party. Priming below handles the
        // history; recording it here keeps the map honest for the next tick.
        memory.cids.insert(channel, cid.clone());

        let messages = match client.get_messages_for_cid(&cid, channel).await {
            Ok(messages) => messages,
            Err(
                RiotError::ChannelUnavailable { .. }
                | RiotError::StaleConversation { .. }
                | RiotError::ConversationNotFound,
            ) => {
                memory.cids.remove(&channel);
                continue;
            }
            Err(error) => return Err(error),
        };

        // First sight of this room: swallow its backlog.
        if let Some(history_owner) = history_owner.as_deref() {
            // Use this client's account, including after a lockfile/account change.
            if let Ok(owner) = client.local_puuid().await {
                if owner != history_owner {
                    return Err(RiotError::LoginRequired);
                }
                let captured: Vec<Value> = messages
                    .iter()
                    .map(|message| {
                        frontend_chat_message_json(
                            &message.cid,
                            &message.key,
                            &message.sender_puuid,
                            &if message.sender_tag.is_empty() {
                                message.sender_name.clone()
                            } else {
                                format!("{}#{}", message.sender_name, message.sender_tag)
                            },
                            &message.body,
                            &message.timestamp,
                            message.channel,
                            message.is_from(&owner),
                        )
                    })
                    .collect();
                if let Err(error) = crate::match_chat_history::capture(
                    &owner,
                    &captured,
                    crate::match_chat_history::current_roster(app).as_ref(),
                    &app.state::<ConfigStore>(),
                ) {
                    log::warn!("{error}");
                }
            }
        }
        let priming = memory.primed.observe(&cid);

        for message in messages {
            if !memory.seen.observe(&message.key) {
                continue;
            }
            if priming {
                continue;
            }
            dispatch(app, &message, memory).await;
        }
    }

    // The chat poller already resolves these local rooms. Reuse that state to
    // wake Live Game after a match without polling the remote game API in play.
    let presence = crate::presence_proxy::presence_match_state();
    for transition in memory
        .live_phase
        .observe(local_phase_observation(&memory.cids, presence))
    {
        let phase = match transition {
            LifecycleTransition::PregameStarted { .. } => "pregame",
            LifecycleTransition::MatchStarted { .. } => "coregame",
            LifecycleTransition::MatchEnded { .. } => {
                super::career::note_match_ended();
                "ended"
            }
        };
        let _ = app.emit("live-game:phase", phase);
    }

    let commands = load_custom_commands(Some(app));
    if commands
        .iter()
        .any(|command| command.when != chat_command::CustomCommandWhen::Command)
    {
        let observation = observe_lifecycle_phase(app).await?;
        let transitions = memory.lifecycle.observe(observation);
        process_lifecycle_transitions(app, memory, transitions).await;
        if let Some(transition) = watch_match_point(app, memory).await {
            process_lifecycle_transitions(app, memory, vec![transition]).await;
        }
    }

    Ok(())
}

fn player_match_id(payload: &Value) -> Option<String> {
    payload
        .get("MatchID")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|match_id| !match_id.is_empty())
        .map(str::to_string)
}

async fn observe_lifecycle_phase(app: &AppHandle) -> Result<PhaseObservation, RiotError> {
    let Some(riot) = app.try_state::<crate::riot::client::RiotState>() else {
        return Err(RiotError::RiotClientNotRunning);
    };
    let result = crate::riot::api::with_api(&riot, |api| async move {
        let match_id = match api.coregame_get_player(&api.puuid).await {
            Ok(payload) => player_match_id(&payload),
            Err(error) if is_not_in_game_error(&error) => None,
            Err(error) => return Err(error),
        };
        let pregame_id = if match_id.is_none() {
            match api.pregame_get_player(&api.puuid).await {
                Ok(payload) => player_match_id(&payload),
                Err(error) if is_not_in_game_error(&error) => None,
                Err(error) => return Err(error),
            }
        } else {
            None
        };
        Ok(phase_observation(pregame_id, match_id))
    })
    .await;

    match result {
        Ok(observation) => Ok(observation),
        Err(error) if crate::riot::client::is_login_required_error(&error) => {
            Err(RiotError::RiotClientNotRunning)
        }
        Err(_) => Err(RiotError::InvalidCommand(
            "Could not check the live game phase.".into(),
        )),
    }
}

fn phase_observation(pregame_id: Option<String>, match_id: Option<String>) -> PhaseObservation {
    PhaseObservation {
        connected: true,
        pregame_id,
        match_id,
        // Empty whenever the relay is not running, which puts the tracker back
        // on its poll-only rule rather than guessing at the phase.
        presence: crate::presence_proxy::presence_match_state(),
    }
}

fn local_phase_observation(
    cids: &HashMap<ChatChannel, String>,
    presence: crate::riot::chat_lifecycle::PresenceMatchState,
) -> PhaseObservation {
    let cid_for = |channel: ChatChannel, marker: &str| {
        cids.get(&channel)
            .filter(|cid| cid.contains(marker))
            .cloned()
    };
    let in_menus = presence
        .session_loop_state
        .as_deref()
        .is_some_and(|state| state.eq_ignore_ascii_case("MENUS"));
    PhaseObservation {
        connected: true,
        pregame_id: cid_for(ChatChannel::Pregame, "@ares-pregame"),
        match_id: if in_menus {
            None
        } else {
            cid_for(ChatChannel::Team, "@ares-coregame")
                .or_else(|| cid_for(ChatChannel::All, "@ares-coregame"))
        },
        // A decided score can precede the menu transition. Live Game must
        // resume after the room closes, not while the final round is playing.
        presence: crate::riot::chat_lifecycle::PresenceMatchState {
            session_loop_state: presence.session_loop_state,
            ..Default::default()
        },
    }
}

fn lifecycle_warning(app: &AppHandle, event: &str, error: impl std::fmt::Display) {
    let warning = format!("Dummy Bot {event} message skipped: {error}");
    log::warn!("{warning}");
    let _ = app.emit(EVENT_ERROR, warning);
}

/// Delivers one lifecycle message to wherever its command points.
///
/// A group post reuses the ordinary `.send` path, so room resolution, the
/// in-game MUC preference and translation behave exactly as they do for a
/// hand-typed line.
const GROUP_SPLIT_DELAY: std::time::Duration = std::time::Duration::from_millis(250);

async fn deliver_lifecycle_message(
    app: &AppHandle,
    event: &str,
    destination: &chat_command::LifecycleDestination,
    language: &str,
    body: &str,
) {
    match destination {
        chat_command::LifecycleDestination::Direct => {
            deliver_lifecycle_direct(app, event, language, body).await;
        }
        chat_command::LifecycleDestination::Group(channel) => {
            let language = match language.trim() {
                "" => "none",
                value => value,
            };
            let parts = chat_command::split_custom_messages(body, chat_command::GROUP_SPLIT_MAX);
            for (index, part) in parts.iter().enumerate() {
                if index > 0 {
                    tokio::time::sleep(GROUP_SPLIT_DELAY).await;
                }
                let line = format!(".send {channel} {language} {part}");
                if let Err(error) = execute_typed_translation(&line, Some(app)).await {
                    lifecycle_warning(app, event, error);
                    break;
                }
            }
        }
    }
}

async fn deliver_lifecycle_direct(app: &AppHandle, event: &str, language: &str, body: &str) {
    let parts = chat_command::split_custom_messages(body, chat_command::DIRECT_SPLIT_MAX);
    for part in &parts {
        match resolve_direct_message(language, part, Some(app)).await {
            Ok(resolved) => {
                if let Err(error) = deliver_proactive_direct(&resolved) {
                    lifecycle_warning(app, event, error);
                    break;
                }
            }
            Err(error) => {
                lifecycle_warning(app, event, error);
                break;
            }
        }
    }
}

/// Takes every message prepared for this match, leaving anything staged for a
/// different one where it is.
fn take_prepared_match_ends(memory: &mut PollMemory, match_id: &str) -> Vec<PreparedMatchEnd> {
    let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut memory.prepared_match_ends)
        .into_iter()
        .partition(|prepared| prepared.match_id == match_id);
    memory.prepared_match_ends = others;
    mine
}

async fn filter_lifecycle_by_queue(
    app: &AppHandle,
    commands: Vec<chat_command::CustomBotCommand>,
) -> Vec<chat_command::CustomBotCommand> {
    if commands
        .iter()
        .all(|command| command.queue_scope == chat_command::CustomCommandQueueScope::All)
    {
        return commands;
    }
    let queue_id = super::bot_template::current_queue_id(app).await;
    commands
        .into_iter()
        .filter(|command| command.queue_scope.matches_queue(queue_id.as_deref()))
        .collect()
}

async fn process_lifecycle_transitions(
    app: &AppHandle,
    memory: &mut PollMemory,
    transitions: Vec<LifecycleTransition>,
) {
    if transitions.is_empty() {
        return;
    }
    let commands = load_custom_commands(Some(app));
    for transition in transitions {
        match transition {
            LifecycleTransition::PregameStarted { .. } => {
                let pregame = filter_lifecycle_by_queue(
                    app,
                    chat_command::find_lifecycle_commands(
                        &commands,
                        chat_command::CustomCommandWhen::OnPregame,
                    ),
                )
                .await;
                if pregame.is_empty() {
                    continue;
                }
                // Resolved as one batch: the templates share a roster snapshot,
                // and asking per row would re-query Riot for each message.
                let messages: Vec<String> = pregame
                    .iter()
                    .map(|command| command.message.clone())
                    .collect();
                match super::bot_template::resolve_custom_messages(app, &messages).await {
                    Ok(resolved) => {
                        for (command, body) in pregame.iter().zip(resolved) {
                            deliver_lifecycle_message(
                                app,
                                "onPregame",
                                &chat_command::lifecycle_destination(command),
                                &command.language,
                                &body,
                            )
                            .await;
                        }
                    }
                    Err(error) => lifecycle_warning(app, "onPregame", error),
                }
            }
            LifecycleTransition::MatchStarted { match_id } => {
                memory.prepared_match_ends.clear();
                let raw_start = chat_command::find_lifecycle_commands(
                    &commands,
                    chat_command::CustomCommandWhen::OnMatchStart,
                );
                let raw_end = chat_command::find_lifecycle_commands(
                    &commands,
                    chat_command::CustomCommandWhen::OnMatchEnd,
                );
                let needs_queue = raw_start
                    .iter()
                    .chain(raw_end.iter())
                    .any(|command| command.queue_scope != chat_command::CustomCommandQueueScope::All);
                let queue_id = if needs_queue {
                    super::bot_template::current_queue_id(app).await
                } else {
                    None
                };
                let start: Vec<_> = raw_start
                    .into_iter()
                    .filter(|command| command.queue_scope.matches_queue(queue_id.as_deref()))
                    .collect();
                let end: Vec<_> = raw_end
                    .into_iter()
                    .filter(|command| command.queue_scope.matches_queue(queue_id.as_deref()))
                    .collect();
                let messages: Vec<String> = start
                    .iter()
                    .chain(end.iter())
                    .map(|command| command.message.clone())
                    .collect();
                if messages.is_empty() {
                    continue;
                }
                let resolved =
                    match super::bot_template::resolve_custom_messages(app, &messages).await {
                        Ok(resolved) => resolved,
                        Err(error) => {
                            lifecycle_warning(app, "onMatchStart", error);
                            continue;
                        }
                    };
                // Both groups went into that one batch, starts first.
                let mut resolved = resolved.into_iter();
                for command in &start {
                    let Some(body) = resolved.next() else { break };
                    deliver_lifecycle_message(
                        app,
                        "onMatchStart",
                        &chat_command::lifecycle_destination(command),
                        &command.language,
                        &body,
                    )
                    .await;
                }
                for command in end {
                    let Some(body) = resolved.next() else { break };
                    memory.prepared_match_ends.push(PreparedMatchEnd {
                        match_id: match_id.clone(),
                        destination: chat_command::lifecycle_destination(&command),
                        language: command.language,
                        body,
                    });
                }
            }
            LifecycleTransition::MatchEnded { match_id } => {
                let prepared = take_prepared_match_ends(memory, &match_id);
                if !prepared.is_empty() {
                    log::info!("Match ended: sending {} end-of-match message(s)", prepared.len());
                }
                for prepared in prepared {
                    deliver_lifecycle_message(
                        app,
                        "onMatchEnd",
                        &prepared.destination,
                        &prepared.language,
                        &prepared.body,
                    )
                    .await;
                }
            }
        }
    }
}

/// Clones the cached client out, rebuilding it if the lockfile changed.
///
/// Mirrors [`RiotChatState::client`] but works on the bare slot, because the
/// poller outlives any `State` borrow.
async fn resolve_client(
    client_slot: &Arc<RwLock<Option<RiotChatClient>>>,
) -> Result<RiotChatClient, RiotError> {
    let lockfile = lockfile::read()?;
    {
        let guard = client_slot.read().await;
        if let Some(existing) = guard.as_ref() {
            if existing.lockfile() == &lockfile {
                return Ok(existing.clone());
            }
        }
    }
    let fresh = RiotChatClient::from_lockfile(lockfile)?;
    *client_slot.write().await = Some(fresh.clone());
    Ok(fresh)
}

/// Decides what a newly-seen message means.
async fn dispatch(app: &AppHandle, message: &ChatMessage, memory: &mut PollMemory) {
    let is_own = memory
        .local_puuid
        .as_deref()
        .is_some_and(|puuid| message.is_from(puuid));

    // Your own lines never run commands here: commands typed in a room only
    // work when whispered to the Dummy Bot (the relay swallows them).
    if is_own {
        return;
    }

    emit_polled_chat_message(app, message, false);
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper over independent message fields; a parameter struct would only rename them"
)]
fn frontend_chat_message_json(
    conversation_id: &str,
    id: &str,
    sender: &str,
    sender_name: &str,
    body: &str,
    timestamp: &str,
    channel: ChatChannel,
    is_self: bool,
) -> Value {
    let (msg_type, scope) = match channel {
        ChatChannel::Party => ("groupchat", "party"),
        ChatChannel::Pregame | ChatChannel::Team | ChatChannel::All => ("groupchat", "match"),
    };
    json!({
        "id": id,
        "conversationId": conversation_id,
        "sender": sender,
        "senderName": sender_name,
        "body": body,
        "timestamp": timestamp,
        "type": msg_type,
        "scope": scope,
        "isSelf": is_self,
    })
}

fn emit_ui_chat_message(app: &AppHandle, payload: &Value) {
    let _ = app.emit("chat:message", payload);
}

fn emit_polled_chat_message(app: &AppHandle, message: &ChatMessage, is_self: bool) {
    let sender_name = if message.sender_tag.is_empty() {
        message.sender_name.clone()
    } else {
        format!("{}#{}", message.sender_name, message.sender_tag)
    };
    let payload = frontend_chat_message_json(
        &message.cid,
        &message.key,
        &message.sender_puuid,
        &sender_name,
        &message.body,
        &message.timestamp,
        message.channel,
        is_self,
    );
    emit_ui_chat_message(app, &payload);
    let _ = app.emit(EVENT_MESSAGE, message.clone());
}

fn emit_sent_chat_message(
    app: &AppHandle,
    conversation_id: &str,
    body: &str,
    channel: ChatChannel,
) {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let payload = frontend_chat_message_json(
        conversation_id,
        &format!("sent:{conversation_id}:{millis}"),
        "",
        "",
        body,
        &millis.to_string(),
        channel,
        true,
    );
    emit_ui_chat_message(app, &payload);
}

// ---------------------------------------------------------------------------
// Config
// ---------------------------------------------------------------------------

pub struct TranslatorConfig {
    pub provider: String,
    pub deepl_api_key: String,
    pub target_language: String,
}

/// Reads translator settings from the same config store the Settings page
/// writes, so a command typed in-game honours the provider chosen in the UI.
fn translator_config(app: &AppHandle) -> TranslatorConfig {
    let Some(store) = app.try_state::<ConfigStore>() else {
        return TranslatorConfig {
            provider: "google".into(),
            deepl_api_key: String::new(),
            target_language: "en".into(),
        };
    };
    let text = |key: &str| {
        store
            .0
            .get(key)
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_default()
    };
    let provider = match text("translatorProvider").as_str() {
        "deepl" => "deepl".to_string(),
        "ai" => "ai".to_string(),
        _ => "google".to_string(),
    };
    let target_language = text("translatorTargetLanguage");
    TranslatorConfig {
        provider,
        deepl_api_key: text("deeplApiKey"),
        target_language: if target_language.is_empty() {
            "en".into()
        } else {
            target_language
        },
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn party_links_wrap_and_unwrap_the_invite_code() {
        assert_eq!(super::party_link("TUE693"), "https://gg.riotgames.com/VAL?joinCode=TUE693");
        assert_eq!(super::party_code_from_input(" https://gg.riotgames.com/VAL?joinCode=TUE693 "), "TUE693");
        assert_eq!(super::party_code_from_input("gg.riotgames.com/VAL?JOINCODE=ab12&x=1"), "ab12");
        assert_eq!(super::party_code_from_input("tue693"), "tue693");
    }

    use super::*;

    fn direct_custom_command(language: &str, message: &str) -> chat_command::CustomBotCommand {
        chat_command::CustomBotCommand {
            when: chat_command::CustomCommandWhen::Command,
            enabled: true,
            queue_scope: chat_command::CustomCommandQueueScope::All,
            trigger: "dm".into(),
            action: "send".into(),
            channel: "direct".into(),
            language: language.into(),
            message: message.into(),
            count: 0,
        }
    }

    #[tokio::test]
    async fn direct_language_none_preserves_the_resolved_message() {
        let resolved =
            resolve_matched_custom_command(&direct_custom_command("none", "hello exactly"), None)
                .await
                .unwrap()
                .unwrap();

        assert_eq!(
            resolved,
            ResolvedCustomCommand::Direct("hello exactly".into())
        );
    }

    #[test]
    fn translated_direct_requests_use_auto_source_and_configured_provider() {
        let config = TranslatorConfig {
            provider: "google".into(),
            deepl_api_key: "secret".into(),
            target_language: "en".into(),
        };
        let request = direct_translation_request("french", "hello", &config)
            .unwrap()
            .unwrap();

        assert_eq!(request.provider, "google");
        assert_eq!(request.source_language, "auto");
        assert_eq!(request.target_language, "fr");
        assert_eq!(request.message, "hello");
        assert_eq!(request.deepl_api_key, "secret");
    }

    #[test]
    fn proactive_direct_returns_confirmation_after_one_delivery() {
        let mut deliveries = 0;
        let reply = deliver_proactive_direct_with("hello", |body| {
            deliveries += 1;
            assert_eq!(body, "hello");
            Ok(())
        })
        .unwrap();

        assert_eq!(deliveries, 1);
        assert_eq!(reply, "Dummy Bot sent you a direct message.");
    }

    #[test]
    fn proactive_direct_surfaces_an_absent_relay() {
        let error = deliver_proactive_direct_with("hello", |_| {
            Err("Dummy Bot direct messages require an active Riot relay connection.".into())
        })
        .unwrap_err();

        assert_eq!(
            error.to_string(),
            "Dummy Bot direct messages require an active Riot relay connection."
        );
    }

    #[test]
    fn a_direct_command_from_the_bot_whisper_path_is_only_a_source_reply() {
        assert_eq!(
            deliver_source_reply_direct("reply once".into()),
            "reply once"
        );
    }

    #[test]
    fn lifecycle_observation_uses_glz_player_state() {
        assert_eq!(
            phase_observation(Some("glz-pregame-a".into()), Some("glz-match-a".into())),
            PhaseObservation {
                connected: true,
                pregame_id: Some("glz-pregame-a".into()),
                match_id: Some("glz-match-a".into()),
                // No relay runs under test, so presence contributes nothing.
                presence: Default::default(),
            }
        );
    }

    #[test]
    fn local_chat_rooms_signal_match_end_without_game_api_reads() {
        let mut tracker = LifecycleTracker::default();
        let mut rooms = HashMap::new();
        rooms.insert(
            ChatChannel::Pregame,
            "match-a-blue@ares-pregame.ap1.pvp.net".to_string(),
        );
        assert_eq!(
            tracker.observe(local_phase_observation(&rooms, Default::default())),
            vec![LifecycleTransition::PregameStarted {
                pregame_id: "match-a".into()
            }]
        );
        rooms.remove(&ChatChannel::Pregame);
        rooms.insert(
            ChatChannel::Team,
            "match-a-blue@ares-coregame.ap1.pvp.net".to_string(),
        );
        assert_eq!(
            tracker.observe(local_phase_observation(&rooms, Default::default())),
            vec![LifecycleTransition::MatchStarted {
                match_id: "match-a".into()
            }]
        );
        rooms.clear();
        assert!(tracker
            .observe(local_phase_observation(&rooms, Default::default()))
            .is_empty());
        assert!(tracker
            .observe(local_phase_observation(&rooms, Default::default()))
            .is_empty());
        assert_eq!(
            tracker.observe(local_phase_observation(&rooms, Default::default())),
            vec![LifecycleTransition::MatchEnded {
                match_id: "match-a".into()
            }]
        );
    }

    #[test]
    fn live_phase_waits_for_menus_instead_of_a_decided_score() {
        let rooms = HashMap::from([(
            ChatChannel::Team,
            "match-a-blue@ares-coregame.ap1.pvp.net".to_string(),
        )]);
        let scored = local_phase_observation(
            &rooms,
            crate::riot::chat_lifecycle::PresenceMatchState {
                session_loop_state: Some("INGAME".into()),
                queue_id: Some("competitive".into()),
                ally_score: Some(13),
                enemy_score: Some(11),
            },
        );
        assert_eq!(
            scored.match_id.as_deref(),
            Some("match-a-blue@ares-coregame.ap1.pvp.net")
        );
        assert_eq!(scored.presence.ally_score, None);

        let menus = local_phase_observation(
            &rooms,
            crate::riot::chat_lifecycle::PresenceMatchState {
                session_loop_state: Some("MENUS".into()),
                ..Default::default()
            },
        );
        assert_eq!(menus.match_id, None);
    }

    #[test]
    fn player_match_id_requires_a_non_empty_match_id() {
        assert_eq!(
            player_match_id(&json!({ "MatchID": "  pregame-a  " })),
            Some("pregame-a".into())
        );
        assert_eq!(player_match_id(&json!({ "MatchID": "  " })), None);
        assert_eq!(player_match_id(&json!({})), None);
    }

    fn prepared(match_id: &str, body: &str) -> PreparedMatchEnd {
        PreparedMatchEnd {
            match_id: match_id.into(),
            // The room is captured at match start and travels with the body:
            // by the time this fires the match itself is already gone.
            destination: chat_command::LifecycleDestination::Group("party".into()),
            language: "none".into(),
            body: body.into(),
        }
    }

    #[test]
    fn prepared_match_end_keeps_start_snapshot_and_is_consumed_once() {
        let mut memory = PollMemory {
            prepared_match_ends: vec![prepared("match-a", "Start map was Ascent")],
            ..PollMemory::default()
        };

        assert_eq!(take_prepared_match_ends(&mut memory, "match-b"), Vec::new());
        assert_eq!(memory.prepared_match_ends.len(), 1);
        assert_eq!(
            take_prepared_match_ends(&mut memory, "match-a"),
            vec![prepared("match-a", "Start map was Ascent")]
        );
        assert_eq!(take_prepared_match_ends(&mut memory, "match-a"), Vec::new());
    }

    #[test]
    fn every_message_staged_for_one_match_fires_and_others_are_left_staged() {
        let mut memory = PollMemory {
            prepared_match_ends: vec![
                prepared("match-a", "gg"),
                prepared("match-b", "stale"),
                prepared("match-a", "wp"),
            ],
            ..PollMemory::default()
        };

        // Both rows bound to this match come back, in saved order, and the row
        // belonging to another match stays behind rather than being dropped.
        assert_eq!(
            take_prepared_match_ends(&mut memory, "match-a"),
            vec![prepared("match-a", "gg"), prepared("match-a", "wp")]
        );
        assert_eq!(
            memory.prepared_match_ends,
            vec![prepared("match-b", "stale")]
        );
    }

    fn custom_commands() -> Vec<chat_command::CustomBotCommand> {
        vec![
            chat_command::CustomBotCommand {
                when: chat_command::CustomCommandWhen::Command,
                enabled: true,
                queue_scope: chat_command::CustomCommandQueueScope::All,
                trigger: "gg".into(),
                action: "send".into(),
                channel: "team".into(),
                language: "french".into(),
                message: "good game".into(),
                count: 0,
            },
            chat_command::CustomBotCommand {
                when: chat_command::CustomCommandWhen::Command,
                enabled: true,
                queue_scope: chat_command::CustomCommandQueueScope::All,
                trigger: "last".into(),
                action: "tran".into(),
                channel: "team".into(),
                language: String::new(),
                message: String::new(),
                count: 3,
            },
        ]
    }

    #[test]
    fn polled_messages_are_shaped_for_the_chat_ui() {
        let payload = frontend_chat_message_json(
            "blue@ares-coregame.ap",
            "msg-1",
            "player-1",
            "Name#TAG",
            "hello",
            "123",
            ChatChannel::Team,
            false,
        );
        assert_eq!(payload["id"], "msg-1");
        assert_eq!(payload["conversationId"], "blue@ares-coregame.ap");
        assert_eq!(payload["sender"], "player-1");
        assert_eq!(payload["senderName"], "Name#TAG");
        assert_eq!(payload["body"], "hello");
        assert_eq!(payload["type"], "groupchat");
        assert_eq!(payload["scope"], "match");
        assert_eq!(payload["isSelf"], false);

        let party = frontend_chat_message_json(
            "p@ares-parties.ap",
            "m2",
            "s",
            "n",
            "hi",
            "1",
            ChatChannel::Party,
            true,
        );
        assert_eq!(party["scope"], "party");
        assert_eq!(party["isSelf"], true);
    }

    #[test]
    fn the_composer_routes_each_command_to_its_own_executor() {
        let commands = custom_commands();
        assert_eq!(
            classify_composer_command(".send team french gl hf", &commands),
            ComposerCommand::Translate(".send team french gl hf".into())
        );
        assert_eq!(
            classify_composer_command(".tran 3", &commands),
            ComposerCommand::History(".tran 3".into())
        );
        assert_eq!(
            classify_composer_command(".translate team 2", &commands),
            ComposerCommand::History(".translate team 2".into())
        );
        assert_eq!(
            classify_composer_command(".dodge", &commands),
            ComposerCommand::Dodge
        );
        assert_eq!(
            classify_composer_command("  .DODGE", &commands),
            ComposerCommand::Dodge
        );
        assert_eq!(
            classify_composer_command(".ai team hype us up", &commands),
            ComposerCommand::Ai(".ai team hype us up".into())
        );
        assert_eq!(
            classify_composer_command(".ASK how to play Viper", &commands),
            ComposerCommand::Ask(".ASK how to play Viper".into())
        );
        assert_eq!(
            classify_composer_command(".aim", &commands),
            ComposerCommand::Unknown
        );
    }

    #[test]
    fn the_composer_routes_slash_commands_like_dot_commands() {
        let commands = custom_commands();
        for input in [
            "/send team none hello",
            "/tran 2",
            "/translate team 2",
            "/ascii gg",
            "/ai hello",
            "/ask hello",
        ] {
            assert!(
                !matches!(
                    classify_composer_command(input, &commands),
                    ComposerCommand::Unknown
                ),
                "{input}"
            );
        }
        assert_eq!(
            classify_composer_command("/dodge", &commands),
            ComposerCommand::Dodge
        );
        assert!(matches!(
            classify_composer_command("/gg", &commands),
            ComposerCommand::Custom(_)
        ));
        assert!(matches!(
            classify_composer_command("/last", &commands),
            ComposerCommand::History(_)
        ));
        assert_eq!(
            classify_composer_command("/unknown", &commands),
            ComposerCommand::Unknown
        );
    }

    #[test]
    fn party_commands_are_routed_with_both_prefixes() {
        for input in [
            ".party join TUE693",
            "/party join \"TUE693\"",
            ".party leave",
            "/party leave",
            ".code create",
            "/code create",
        ] {
            assert!(
                !matches!(
                    classify_composer_command(input, &[]),
                    ComposerCommand::Unknown
                ),
                "{input}"
            );
            assert!(chat_command::is_builtin_command(input), "{input}");
        }
    }

    #[test]
    fn agent_select_sends_to_the_pregame_room_the_game_joined() {
        let room = Some("m1-blue@ares-pregame.jp1.pvp.net".to_string());
        assert_eq!(
            agent_select_room_for(ChatChannel::Team, Some("PREGAME"), room.clone()),
            room
        );
        assert_eq!(
            agent_select_room_for(ChatChannel::Pregame, Some("PREGAME"), room.clone()),
            room
        );
        // Outside agent select, or for party/all, normal resolution applies.
        assert_eq!(
            agent_select_room_for(ChatChannel::Team, Some("INGAME"), room.clone()),
            None
        );
        assert_eq!(
            agent_select_room_for(ChatChannel::Team, None, room.clone()),
            None
        );
        assert_eq!(
            agent_select_room_for(ChatChannel::All, Some("PREGAME"), room.clone()),
            None
        );
        assert_eq!(
            agent_select_room_for(ChatChannel::Team, Some("PREGAME"), None),
            None
        );
        assert!(ChatChannel::Team.matches_cid(room.as_deref().unwrap()));
    }

    #[test]
    fn rooms_the_game_joined_stand_in_when_riot_client_chat_is_down() {
        let party = Some("p-1@ares-parties.jp1.pvp.net".to_string());
        let team = Some("m1-blue@ares-coregame.jp1.pvp.net".to_string());
        let all = Some("m1-all@ares-coregame.jp1.pvp.net".to_string());
        let pregame = Some("m1-blue@ares-pregame.jp1.pvp.net".to_string());

        assert_eq!(
            game_observed_room_for(ChatChannel::Party, Some("MENUS"), party.clone()),
            party
        );
        assert_eq!(
            game_observed_room_for(ChatChannel::Party, None, party.clone()),
            party
        );
        assert_eq!(
            game_observed_room_for(ChatChannel::Team, Some("INGAME"), team.clone()),
            team
        );
        assert_eq!(
            game_observed_room_for(ChatChannel::All, Some("INGAME"), all.clone()),
            all
        );
        // A finished match's rooms stay observed; they must not be reused.
        assert_eq!(
            game_observed_room_for(ChatChannel::Team, Some("MENUS"), team),
            None
        );
        assert_eq!(
            game_observed_room_for(ChatChannel::All, None, all),
            None
        );
        // Agent select has its own path; a pregame room is never an in-game team.
        assert_eq!(
            game_observed_room_for(ChatChannel::Team, Some("INGAME"), pregame.clone()),
            None
        );
        assert_eq!(
            game_observed_room_for(ChatChannel::Pregame, Some("PREGAME"), pregame),
            None
        );
        assert_eq!(
            game_observed_room_for(ChatChannel::Party, Some("INGAME"), None),
            None
        );
    }

    #[test]
    fn ai_is_private_unless_it_names_a_room() {
        assert!(ai_posts_to_room(".ai team hype us up"));
        assert!(ai_posts_to_room(".AI party gl"));
        assert!(!ai_posts_to_room(".ai hype us up"));
        assert!(!ai_posts_to_room(".ask team comp?"));
        assert!(!ai_posts_to_room(".ai team"));
    }

    #[test]
    fn the_composer_expands_a_dotted_custom_trigger() {
        let commands = custom_commands();
        assert_eq!(
            classify_composer_command(".gg", &commands),
            ComposerCommand::Custom(commands[0].clone())
        );
        // A `tran` trigger has somewhere to print here, unlike in-game.
        assert_eq!(
            classify_composer_command(".last", &commands),
            ComposerCommand::History(".tran team 3".into())
        );
    }

    #[test]
    fn the_composer_keeps_custom_send_templates_until_execution() {
        let command = chat_command::CustomBotCommand {
            when: chat_command::CustomCommandWhen::Command,
            enabled: true,
            queue_scope: chat_command::CustomCommandQueueScope::All,
            trigger: "scout".into(),
            action: "send".into(),
            channel: "team".into(),
            language: "none".into(),
            message: "Enemy KDA: {{enemy_team_kda}}".into(),
            count: 0,
        };

        assert_eq!(
            classify_composer_command(".scout", std::slice::from_ref(&command)),
            ComposerCommand::Custom(command)
        );
    }

    #[test]
    fn a_bare_word_is_never_a_command_in_the_composer() {
        // In-game a bare trigger fires. Here it must not, or the player could
        // never send "gg" as an ordinary message.
        let commands = custom_commands();
        assert_eq!(
            classify_composer_command("gg", &commands),
            ComposerCommand::Unknown
        );
        assert_eq!(
            classify_composer_command("good game everyone", &commands),
            ComposerCommand::Unknown
        );
    }

    #[test]
    fn an_unrecognised_dotted_line_is_reported_rather_than_sent() {
        let commands = custom_commands();
        assert_eq!(
            classify_composer_command(".nope arg", &commands),
            ComposerCommand::Unknown
        );
        assert_eq!(
            classify_composer_command(".", &commands),
            ComposerCommand::Unknown
        );
    }

    #[test]
    fn poll_interval_is_floored_so_a_zero_cannot_spin_the_loop() {
        assert_eq!(poll_interval(Some(0)), MIN_POLL_INTERVAL_MS);
        assert_eq!(poll_interval(Some(1)), MIN_POLL_INTERVAL_MS);
        assert_eq!(poll_interval(None), DEFAULT_POLL_INTERVAL_MS);
        // A caller asking for something slower than the floor gets what it
        // asked for.
        assert_eq!(poll_interval(Some(30_000)), 30_000);
    }

    #[test]
    fn priming_a_room_swallows_its_backlog_then_lets_new_traffic_through() {
        let mut memory = PollMemory::default();
        let cid = "9f2e-all@ares-coregame.eu1.pvp.net";

        // First sight of the room primes it.
        assert!(memory.primed.observe(cid), "first sight should prime");
        for key in ["hist-1", "hist-2"] {
            assert!(memory.seen.observe(key));
        }

        // Next tick: same room, so no priming, and the history is already seen.
        assert!(!memory.primed.observe(cid));
        assert!(!memory.seen.observe("hist-1"));
        assert!(memory.seen.observe("live-1"), "new message must pass");
    }

    #[test]
    fn a_new_match_primes_again_rather_than_replaying_the_old_room() {
        let mut memory = PollMemory::default();

        assert!(memory
            .primed
            .observe("match-a-all@ares-coregame.eu1.pvp.net"));
        assert!(!memory
            .primed
            .observe("match-a-all@ares-coregame.eu1.pvp.net"));
        // A different match is a different CID, so it primes on first sight.
        assert!(memory
            .primed
            .observe("match-b-all@ares-coregame.eu1.pvp.net"));
    }

    #[tokio::test]
    async fn xmpp_fallback_without_an_app_handle_keeps_the_channel_error() {
        let error = send_via_xmpp(None, ChatChannel::Party, "hello")
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            RiotError::ChannelUnavailable {
                channel: ChatChannel::Party
            }
        ));
    }

    #[test]
    fn history_channel_matches_party_and_team_rooms() {
        assert!(history_channel_matches(None, "abc@ares-parties.ap"));
        assert!(history_channel_matches(
            Some(ChatChannel::Team),
            "m-blue@ares-pregame.ap"
        ));
        assert!(!history_channel_matches(
            Some(ChatChannel::Party),
            "m-blue@ares-pregame.ap"
        ));
    }

    #[test]
    fn inject_uses_the_room_the_game_already_spoke_in() {
        crate::presence_proxy::record_group_muc_from_stanza(
            r#"<message to="9f2e-blue@ares-coregame.ap1.pvp.net" type="groupchat"><body>lol</body></message>"#,
        );
        crate::presence_proxy::record_group_muc_from_stanza(
            r#"<presence to="live@ares-parties.ap1.pvp.net/me"/>"#,
        );
        assert_eq!(
            inject_cid_for_send(ChatChannel::Team, "9f2e-red@ares-coregame.ap1.pvp.net"),
            "9f2e-blue@ares-coregame.ap1.pvp.net"
        );
        assert_eq!(
            inject_cid_for_send(ChatChannel::Party, "other@ares-parties.ap1.pvp.net"),
            "live@ares-parties.ap1.pvp.net"
        );
        assert_eq!(
            inject_cid_for_send(ChatChannel::All, "m-all@ares-coregame.ap1.pvp.net"),
            "m-all@ares-coregame.ap1.pvp.net"
        );
    }

    #[test]
    fn party_live_room_accepts_the_current_room_in_either_cid_spelling() {
        let current = "party-1@ares-parties.ap1.pvp.net";

        assert_eq!(
            party_live_room(current, Some("party-1@ares-parties.ap")).as_deref(),
            Some("party-1@ares-parties.ap")
        );
        assert_eq!(
            party_live_room(current, Some("party-1@ares-parties.ap1.pvp.net")).as_deref(),
            Some("party-1@ares-parties.ap1.pvp.net")
        );
    }

    #[test]
    fn pregame_404s_are_not_in_agent_select() {
        assert!(is_not_in_game_error(
            r#"{"status":404,"path":"/pregame/v1/players/abc","message":"RESOURCE_NOT_FOUND"}"#
        ));
        assert!(!is_not_in_game_error(
            r#"{"status":403,"path":"/pregame/v1/matches/abc/quit","message":"FORBIDDEN"}"#
        ));
        assert_eq!(
            dodge_api_error(RiotError::RiotClientNotRunning).to_string(),
            "Riot Client is not running."
        );
        assert_eq!(
            dodge_api_error(RiotError::Other(
                r#"{"status":500,"path":"/pregame/v1/matches/abc/quit"}"#.into()
            ))
            .to_string(),
            "Could not leave agent select."
        );
    }

    #[test]
    fn party_live_room_rejects_a_stale_party() {
        assert_eq!(
            party_live_room(
                "party-current@ares-parties.ap1.pvp.net",
                Some("party-old@ares-parties.ap")
            ),
            None
        );
    }

    #[test]
    fn ordinary_party_send_can_fall_back_to_the_active_resolved_room() {
        assert_eq!(
            party_room_for_send("party-1@ares-parties.ap1.pvp.net", None, false).as_deref(),
            Some("party-1@ares-parties.ap")
        );
        assert_eq!(
            party_room_for_send(
                "party-1@ares-parties.ap1.pvp.net",
                Some("party-old@ares-parties.ap"),
                true,
            ),
            None,
            "a game-socket send must not fall back to a room it has not joined"
        );
    }

    #[test]
    fn active_team_resolution_is_not_overwritten_by_a_stale_coregame_room() {
        crate::presence_proxy::record_group_muc_from_stanza(
            r#"<presence to="old-blue@ares-coregame.ap1.pvp.net/me"/>"#,
        );
        assert_eq!(
            live_room_for_send(
                ChatChannel::Team,
                "current-blue@ares-pregame.ap1.pvp.net",
                true,
            )
            .as_deref(),
            Some("current-blue@ares-pregame.ap1.pvp.net")
        );
    }

    #[test]
    fn pregame_send_stays_on_the_pregame_room() {
        assert_eq!(
            effective_send_channel(ChatChannel::Pregame),
            ChatChannel::Pregame
        );
        assert!(prefer_active_xmpp_room(ChatChannel::Pregame));
        assert_eq!(
            live_room_for_send(
                ChatChannel::Pregame,
                "m-blue@ares-pregame.ap1.pvp.net",
                true,
            )
            .as_deref(),
            Some("m-blue@ares-pregame.ap")
        );
        let payload = frontend_chat_message_json(
            "m-blue@ares-pregame.ap",
            "msg-1",
            "player-1",
            "Name#TAG",
            "hello",
            "123",
            ChatChannel::Pregame,
            false,
        );
        assert_eq!(payload["scope"], "match");
        assert_eq!(payload["type"], "groupchat");
    }

    #[test]
    fn live_party_and_team_prefer_the_active_xmpp_room() {
        assert!(prefer_active_xmpp_room(ChatChannel::Party));
        assert!(prefer_active_xmpp_room(ChatChannel::Team));
        assert!(prefer_active_xmpp_room(ChatChannel::Pregame));
        assert!(!prefer_active_xmpp_room(ChatChannel::All));
    }

    #[test]
    fn history_translation_line_shows_the_original_language_code() {
        assert_eq!(
            format_history_translation_line(1, "ko", "gl hf", "잘 부탁해"),
            "1. [ko] gl hf -> 잘 부탁해"
        );
        assert_eq!(
            format_history_translation_line(2, "auto", "hello", "你好"),
            "2. hello -> 你好"
        );
    }

    #[test]
    fn history_translation_lines_fit_valorant_whispers() {
        let long = "alpha ".repeat(40);
        let line = format_history_translation_line(1, "en", &long, &long);
        assert!(
            line.chars().count() <= 80,
            "line too long for Valorant HUD: {line:?} ({} chars)",
            line.chars().count()
        );
        assert!(!line.contains('·'));
        assert!(!line.contains('→'));
        let reply = ["1. hi -> 안녕", "2. gg -> 잘가"].join("\n");
        assert!(!reply.contains('·'));
        assert_eq!(reply.lines().count(), 2);
    }

    #[test]
    fn translation_reply_names_the_room_and_keeps_the_translated_text() {
        let reply = format_translation_reply(&TranslationOutcome {
            channel: ChatChannel::All,
            language: "fr".into(),
            original: "hello everyone".into(),
            translated: "bonjour tout le monde".into(),
        });
        assert_eq!(reply, "Sent to All (fr): bonjour tout le monde");
    }

    #[test]
    fn none_language_uses_the_original_message_without_translation() {
        let parsed = TranslationCommand {
            channel: ChatChannel::All,
            language: "none".into(),
            language_input: "none".into(),
            message: "keep this exact text".into(),
        };

        assert_eq!(no_translation_body(&parsed), Some("keep this exact text"));
    }

    const PARTY_CID: &str = "p-1@ares-parties.ap1.pvp.net";
    const TEAM_CID: &str = "m-1-blue@ares-coregame.ap1.pvp.net";
    const ALL_CID: &str = "m-1-all@ares-coregame.ap1.pvp.net";
    const PREGAME_CID: &str = "m-1-blue@ares-pregame.ap1.pvp.net";
    const FRIEND_CID: &str = "friend-puuid@ap1.pvp.net";

    #[test]
    fn the_composer_routes_ascii_to_its_own_executor() {
        let commands = Vec::new();
        assert_eq!(
            classify_composer_command(".ascii gg", &commands),
            ComposerCommand::Ascii(".ascii gg".into())
        );
        assert_eq!(
            classify_composer_command("  .ASCII team nice", &commands),
            ComposerCommand::Ascii(".ASCII team nice".into())
        );
        // A near miss is not a mangled .ascii, it is an unknown command.
        assert_eq!(
            classify_composer_command(".asciify gg", &commands),
            ComposerCommand::Unknown
        );
        // The word alone still reaches the executor, which returns the usage.
        assert_eq!(
            classify_composer_command(".ascii", &commands),
            ComposerCommand::Ascii(".ascii".into())
        );
    }

    #[test]
    fn a_saved_trigger_cannot_take_over_ascii() {
        let commands = vec![chat_command::CustomBotCommand {
            when: chat_command::CustomCommandWhen::Command,
            enabled: true,
            queue_scope: chat_command::CustomCommandQueueScope::All,
            trigger: ".ascii".into(),
            action: "send".into(),
            channel: "team".into(),
            language: "none".into(),
            message: "hijacked".into(),
            count: 1,
        }];
        assert_eq!(
            classify_composer_command(".ascii gg", &commands),
            ComposerCommand::Ascii(".ascii gg".into())
        );
    }

    #[test]
    fn the_ascii_reply_names_the_destination() {
        assert_eq!(
            format_ascii_reply(ChatChannel::Team),
            "Sent ASCII art to Team."
        );
        assert_eq!(
            format_ascii_reply(ChatChannel::All),
            "Sent ASCII art to All."
        );
        assert_eq!(
            format_ascii_reply(ChatChannel::Party),
            "Sent ASCII art to Party."
        );
    }

    #[test]
    fn sanitized_errors_are_just_the_display_form() {
        assert_eq!(
            sanitized(RiotError::ChannelUnavailable {
                channel: ChatChannel::All
            }),
            "All chat is not available right now."
        );
    }

    #[test]
    fn core_game_says_the_match_is_over_when_it_leaves_in_progress() {
        let live = json!({ "State": "IN_PROGRESS", "PostGameDetails": null });
        assert_eq!(match_doc_finished(Some(&live)), ("State=IN_PROGRESS postGame=no".into(), false));
        assert!(match_doc_finished(Some(&json!({ "State": "CLOSED" }))).1);
        assert!(match_doc_finished(Some(&json!({ "State": "IN_PROGRESS", "PostGameDetails": { "Start": 1 } }))).1);
        // Unknown shape: not a reason to end the match.
        assert!(!match_doc_finished(Some(&json!({}))).1);
        // One missing read isn't enough on its own (the caller needs two).
        assert!(!match_doc_finished(None).1);
    }
}
