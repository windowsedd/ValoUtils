use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use tauri::Manager;

use crate::store::ConfigStore;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, Mutex as AsyncMutex};
#[cfg(not(test))]
use tokio_native_tls::TlsAcceptor;
#[cfg(test)]
use tokio_rustls::TlsAcceptor;
use tokio_rustls::TlsConnector;

use crate::commands::riot_chat::ResolvedCustomCommand;
use crate::presence_proxy::xml::{
    bot_command_frames, bot_message_body, bot_presence, bot_reply, inject_bot_roster,
    is_global_presence, is_muc_presence, parse_bot_message, rewrite_presence, BotCommand,
    XmppFramer,
};
use crate::presence_proxy::{BotDirectMessage, MaskingState};

const LIVE_TRANSLATION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// RFC 6120 whitespace keepalive interval on the upstream Riot XMPP stream.
/// Forces Windows TCP to detect a half-open socket after a silent network drop
/// so the relay closes cleanly and lets the Riot Client reconnect.
const UPSTREAM_KEEPALIVE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(45);

struct RelayRuntime {
    handle: tauri::async_runtime::JoinHandle<()>,
    port: u16,
}

fn runtime() -> &'static Mutex<Option<RelayRuntime>> {
    static RUNTIME: OnceLock<Mutex<Option<RelayRuntime>>> = OnceLock::new();
    RUNTIME.get_or_init(|| Mutex::new(None))
}

fn start_lock() -> &'static AsyncMutex<()> {
    static START_LOCK: OnceLock<AsyncMutex<()>> = OnceLock::new();
    START_LOCK.get_or_init(|| AsyncMutex::new(()))
}

/// The relay port of this session, so a restarted relay comes back where the
/// running Riot Client expects it.
static LAST_PORT: AtomicU16 = AtomicU16::new(0);

/// The Riot Client reads `chat.port` once, at launch. A relay that came back on
/// another port would leave that client reconnecting to a dead port (offline,
/// no commands) until it restarts, so reuse the last port: this session's, or
/// the one saved as `relayPort` for a client that outlived the previous app.
fn preferred_port() -> u16 {
    match LAST_PORT.load(Ordering::Relaxed) {
        0 => crate::presence_proxy::app_handle()
            .and_then(|app| app.state::<ConfigStore>().get("relayPort"))
            .and_then(|value| value.as_u64())
            .and_then(|port| u16::try_from(port).ok())
            .unwrap_or(0),
        port => port,
    }
}

fn remember_port(port: u16) {
    LAST_PORT.store(port, Ordering::Relaxed);
    if let Some(app) = crate::presence_proxy::app_handle() {
        let config = app.state::<ConfigStore>();
        if config.get("relayPort").and_then(|value| value.as_u64()) != Some(u64::from(port)) {
            config.set("relayPort", serde_json::json!(port));
        }
    }
}

async fn bind_listener() -> Result<tokio::net::TcpListener, String> {
    let preferred = preferred_port();
    if preferred != 0 {
        match tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, preferred)).await {
            Ok(listener) => return Ok(listener),
            Err(error) => log::warn!(
                "XMPP relay port {preferred} is taken ({error}); a Riot Client opened earlier must restart through ValoUtils to reconnect"
            ),
        }
    }
    tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|error| format!("Could not bind the XMPP relay: {error}"))
}

pub async fn start() -> Result<u16, String> {
    let _start_guard = start_lock().lock().await;
    {
        let mut active = runtime().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match active.as_ref() {
            Some(relay) if !relay.handle.inner().is_finished() => return Ok(relay.port),
            // The accept task ended: forget it so this start brings it back.
            Some(relay) => {
                log::warn!(
                    "XMPP relay on port {} had stopped; restarting it",
                    relay.port
                );
                *active = None;
            }
            None => {}
        }
    }
    let acceptor = local_acceptor().await?;
    let listener = bind_listener().await?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    remember_port(port);
    let handle = tauri::async_runtime::spawn(async move {
        let mut connections = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    // One failed accept (a client that reset mid-handshake, a
                    // momentary resource limit) must not take the relay down.
                    let (socket, peer) = match accepted {
                        Ok(pair) => pair,
                        Err(error) => {
                            log::warn!("XMPP relay accept failed: {error}");
                            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                            continue;
                        }
                    };
                    let acceptor = acceptor.clone();
                    connections.spawn(async move {
                        if let Err(error) = handle_socket(socket, peer, acceptor).await {
                            log::warn!("XMPP relay connection from {peer} failed: {error}");
                            crate::presence_proxy::controller().set_warning(Some(error));
                        }
                    });
                }
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
            }
        }
    });
    *runtime().lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(RelayRuntime { handle, port });
    crate::presence_proxy::controller().set_relay_port(Some(port));
    log::info!(
        "XMPP relay listening on 127.0.0.1:{port} (cert: {})",
        crate::presence_proxy::controller().cert().id
    );
    Ok(port)
}

#[cfg(not(test))]
async fn local_acceptor() -> Result<TlsAcceptor, String> {
    crate::presence_proxy::local_ca::load_acceptor(crate::presence_proxy::controller().cert()).await
}

#[cfg(test)]
async fn local_acceptor() -> Result<TlsAcceptor, String> {
    crate::presence_proxy::local_ca::generate_test_acceptor()
}

pub(crate) fn build_connector() -> Result<TlsConnector, String> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|error| error.to_string())?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

#[cfg(not(test))]
type LocalTls = tokio_native_tls::TlsStream<TcpStream>;
#[cfg(test)]
type LocalTls = tokio_rustls::server::TlsStream<TcpStream>;
type RemoteTls = tokio_rustls::client::TlsStream<TcpStream>;

async fn handle_socket(
    socket: TcpStream,
    local_peer: std::net::SocketAddr,
    acceptor: TlsAcceptor,
) -> Result<(), String> {
    let local = acceptor
        .accept(socket)
        .await
        .map_err(|error| format!("Local XMPP TLS failed: {error}"))?;
    // A completed local handshake means this Riot Client is pointed at the
    // relay, even if forwarding fails below.
    crate::presence_proxy::remember_relay_client();
    let target = crate::presence_proxy::controller()
        .upstream()
        .ok_or_else(|| {
            "Riot chat target is not ready. Wait for client-config to load.".to_string()
        })?;
    let tcp = crate::xmpp::client::connect_chat_tcp(&target.host, target.port)
        .await
        .map_err(|error| {
            format!(
                "Riot chat connection failed ({}:{}): {error}",
                target.host, target.port
            )
        })?;
    let remote_peer = tcp
        .peer_addr()
        .map(|addr| addr.to_string())
        .unwrap_or_else(|_| "unknown".into());
    let server_name = rustls::pki_types::ServerName::try_from(target.host.clone())
        .map_err(|error| format!("Invalid Riot chat host: {error}"))?;
    let remote = build_connector()?
        .connect(server_name, tcp)
        .await
        .map_err(|error| {
            format!(
                "Riot chat TLS failed ({}:{}, {remote_peer}): {error}",
                target.host, target.port
            )
        })?;

    let started_at = std::time::Instant::now();
    let domain = account_domain_for_target(&target);
    let (local_read, local_write) = tokio::io::split(local);
    let (remote_read, remote_write) = tokio::io::split(remote);
    let local_write = Arc::new(AsyncMutex::new(local_write));
    let remote_write = Arc::new(AsyncMutex::new(remote_write));
    let bot_inserted = Arc::new(AtomicBool::new(false));
    let welcome_sent = Arc::new(AtomicBool::new(false));
    let bot_version = Arc::new(AsyncMutex::new(None));

    crate::presence_proxy::controller().connection_opened();
    let snapshot = crate::presence_proxy::controller().snapshot();
    log::info!(
        "XMPP relay connected: local {local_peer} -> {}:{} ({remote_peer}, active={})",
        target.host,
        target.port,
        snapshot.active_connections
    );
    let warning = snapshot.last_warning;
    if !warning
        .as_deref()
        .is_some_and(|value| value.starts_with("Could not refresh the XMPP certificate"))
    {
        crate::presence_proxy::controller().set_warning(None);
    }
    let (gui_connection, gui_packets) = super::gui_chat_hub().register();
    let client_loop = client_to_remote(
        local_read,
        local_write.clone(),
        remote_write.clone(),
        &domain,
        bot_inserted.clone(),
        welcome_sent.clone(),
        bot_version.clone(),
        gui_connection.id,
        gui_packets,
    );
    let server_loop = remote_to_client(
        remote_read,
        local_write.clone(),
        &domain,
        bot_inserted,
        welcome_sent,
        bot_version,
        gui_connection.id,
    );
    tokio::pin!(client_loop);
    tokio::pin!(server_loop);
    let (side, result) = tokio::select! {
        result = &mut client_loop => ("local Riot Client", result),
        result = &mut server_loop => ("Riot chat server", result),
    };
    crate::presence_proxy::controller().connection_closed();
    let remaining = crate::presence_proxy::controller().snapshot().active_connections;
    let elapsed = started_at.elapsed().as_secs();
    match &result {
        Ok(()) => log::info!(
            "XMPP relay disconnected: {side} closed connection ({}:{}, {remote_peer}, duration={elapsed}s, active={remaining})",
            target.host,
            target.port
        ),
        Err(error) => log::warn!(
            "XMPP relay disconnected with error on {side} ({}:{}, {remote_peer}, duration={elapsed}s, active={remaining}): {error}",
            target.host,
            target.port
        ),
    }
    let _ = local_write.lock().await.shutdown().await;
    let _ = remote_write.lock().await.shutdown().await;
    result
}

#[expect(
    clippy::too_many_arguments,
    reason = "the relay loop owns these per-connection handles; bundling them adds a type used once"
)]
async fn client_to_remote(
    mut read: ReadHalf<LocalTls>,
    local_write: Arc<AsyncMutex<WriteHalf<LocalTls>>>,
    remote_write: Arc<AsyncMutex<WriteHalf<RemoteTls>>>,
    account_domain: &str,
    bot_inserted: Arc<AtomicBool>,
    welcome_sent: Arc<AtomicBool>,
    bot_version: Arc<AsyncMutex<Option<String>>>,
    gui_connection: u64,
    mut gui_packets: mpsc::Receiver<super::gui_chat::Packet>,
) -> Result<(), String> {
    let mut framer = XmppFramer::new(256 * 1024);
    let mut buffer = vec![0u8; 16 * 1024];
    let mut last_presence: Option<String> = None;
    let mut states = crate::presence_proxy::controller().subscribe_state();
    let mut outbound = crate::presence_proxy::subscribe_outbound();
    let mut bot_direct = crate::presence_proxy::subscribe_bot_direct();
    let mut reply_sequence = 0u64;
    let mut keepalive = tokio::time::interval(UPSTREAM_KEEPALIVE_INTERVAL);
    keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    keepalive.tick().await; // skip immediate first tick while stream opens

    loop {
        tokio::select! {
            _ = keepalive.tick() => {
                write_frame(&remote_write, b" ").await
                    .map_err(|error| format!("upstream keepalive failed: {error}"))?;
            }
            Some(packet) = gui_packets.recv() => {
                if super::gui_chat_hub().is_pending(&packet.id) {
                    write_frame(&remote_write, packet.stanza.as_bytes()).await?;
                }
            }
            direct_result = bot_direct.recv() => {
                match direct_result {
                    Ok(message) => {
                        let version = bot_version.lock().await.clone();
                        for frame in direct_message_frames(
                            account_domain,
                            version.as_deref(),
                            &message,
                        ) {
                            write_frame(&local_write, frame.as_bytes()).await?;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        log::warn!(
                            "Dummy Bot direct relay lagged; skipped {skipped} message(s)"
                        );
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        return Err("Dummy Bot direct relay closed unexpectedly.".into());
                    }
                }
            }
            inject = outbound.recv() => {
                if let Ok(stanza) = inject {
                    write_frame(&remote_write, stanza.as_bytes()).await?;
                }
            }
            read_result = read.read(&mut buffer) => {
                let count = read_result.map_err(|error| error.to_string())?;
                if count == 0 { return Ok(()); }
                let frames = framer.push(&buffer[..count]).map_err(|_| "Client XMPP stanza exceeded 256 KiB".to_string())?;
                for frame in frames {
                    let Ok(stanza) = std::str::from_utf8(&frame) else {
                        write_frame(&remote_write, &frame).await?;
                        continue;
                    };
                    crate::presence_proxy::record_live_chat(stanza);
                    // `$offline` and friends typed in a group room: applied like a
                    // whisper to the bot and never posted, so teammates don't see
                    // them and presence actually changes.
                    if let Some(topic) = outgoing_live_groupchat(stanza)
                        .and_then(|body| crate::riot::chat_command::parse_help_command(&body))
                    {
                        // `/help` in a room: never posted, answered privately.
                        for line in crate::riot::chat_command::help_lines(topic.as_deref()) {
                            if let Err(error) = crate::presence_proxy::send_bot_direct(&line) {
                                log::warn!("Help reply could not be delivered: {error:?}");
                                break;
                            }
                        }
                        continue;
                    }
                    if let Some(body) = outgoing_group_presence_command(stanza) {
                        let reply = crate::presence_proxy::apply_command(crate::fake_player::parse_command(&body));
                        if let Err(error) = crate::presence_proxy::send_bot_direct(&reply) {
                            log::warn!("Presence command reply could not be delivered: {error:?}");
                        }
                        continue;
                    }
                    // Commands typed in a group room never reach it. The read-only
                    // ones with private answers (.tran, .who, .rr, .last) run from
                    // there; everything else only works when whispered to the bot.
                    if let Some(body) = outgoing_group_command(stanza) {
                        let typed_room = crate::presence_proxy::xml::group_muc_target(stanza).map(|(room, _, _)| room);
                        let tran = typed_room.and_then(|room| {
                            crate::riot::chat_command::history_translate_for_room(&body, room)
                        });
                        // A saved custom trigger with the same name wins.
                        let quick = crate::riot::chat_command::parse_quick_command(&body).filter(|_| {
                            !crate::commands::riot_chat::is_prefixed_custom_trigger(
                                &body,
                                crate::presence_proxy::app_handle(),
                            )
                        });
                        match (tran, quick) {
                            (Some(command), _) => run_room_translation(command),
                            // A bare /bs posts back into the room it was typed in.
                            (None, Some(quick)) => run_room_quick(quick.typed_in(typed_room)),
                            (None, None) => {
                                let hint = crate::riot::chat_command::group_command_hint(&body);
                                if let Err(error) = crate::presence_proxy::send_bot_direct(&hint) {
                                    log::warn!("Group command hint could not be delivered: {error:?}");
                                }
                            }
                        }
                        continue;
                    }
                    if stanza.to_ascii_lowercase().contains(crate::fake_player::PUUID) {
                        if let Some((bot_jid, command)) = parse_bot_message(stanza).map_err(|error| format!("Bot command parse failed: {error}"))? {
                            if command != BotCommand::Consume {
                                reply_sequence += 1;
                                let typed = bot_message_body(stanza).unwrap_or_default();
                                crate::fake_player::record_message(&typed, true);
                                // The prefix is optional in whispers: "who" runs as "/who".
                                let body = crate::riot::chat_command::dm_command_line(&typed);
                                let multi_line = match &command {
                                    BotCommand::Quick(quick) => Some(
                                        crate::commands::quick_stats::reply_lines(
                                            quick.clone(),
                                            crate::presence_proxy::app_handle(),
                                        )
                                        .await,
                                    ),
                                    BotCommand::HelpTopic(topic) => {
                                        Some(crate::riot::chat_command::help_lines(topic.as_deref()))
                                    }
                                    _ => None,
                                };
                                if let Some(lines) = multi_line {
                                    // Valorant collapses newlines in a whisper, so
                                    // each line goes out as its own message.
                                    let version = bot_version.lock().await.clone();
                                    for (index, line) in lines.iter().enumerate() {
                                        if index > 0 {
                                            reply_sequence += 1;
                                        }
                                        crate::fake_player::record_message(line, false);
                                        for client_frame in bot_command_frames(
                                            account_domain,
                                            version.as_deref(),
                                            &bot_jid,
                                            line,
                                            reply_sequence,
                                        ) {
                                            write_frame(&local_write, client_frame.as_bytes()).await?;
                                        }
                                    }
                                    continue;
                                }
                                let reply = if command == BotCommand::Translate {
                                    translate_bot_command_on_connection(&body, &remote_write).await
                                } else if command == BotCommand::TranslateHistory {
                                    match crate::commands::riot_chat::execute_history_translation(
                                        &body,
                                        crate::presence_proxy::app_handle(),
                                    )
                                    .await
                                    {
                                        Ok(reply) => reply,
                                        Err(error) => error.to_string(),
                                    }
                                } else if command == BotCommand::Ascii {
                                    ascii_command_on_connection(&body, &remote_write).await
                                } else if command == BotCommand::Ai || command == BotCommand::Ask {
                                    ai_command_on_connection(&body, &remote_write).await
                                } else if command == BotCommand::Party {
                                    match crate::commands::riot_chat::execute_party_command(
                                        &body,
                                        crate::presence_proxy::app_handle(),
                                    ).await {
                                        Ok(reply) => reply,
                                        Err(error) => error.to_string(),
                                    }
                                } else if command == BotCommand::Dodge {
                                    match crate::commands::riot_chat::execute_dodge(
                                        crate::presence_proxy::app_handle(),
                                    )
                                    .await
                                    {
                                        Ok(reply) => reply,
                                        Err(error) => error.to_string(),
                                    }
                                } else {
                                    match crate::commands::riot_chat::resolve_custom_command_for_bot(
                                        &body,
                                        crate::presence_proxy::app_handle(),
                                    )
                                    .await
                                    {
                                        Ok(Some(ResolvedCustomCommand::History(expanded))) => {
                                            match crate::commands::riot_chat::execute_history_translation(
                                                &expanded,
                                                crate::presence_proxy::app_handle(),
                                            )
                                            .await
                                            {
                                                Ok(reply) => reply,
                                                Err(error) => error.to_string(),
                                            }
                                        }
                                        Ok(Some(ResolvedCustomCommand::Group(expanded))) => {
                                            translate_bot_command_on_connection(
                                                &expanded,
                                                &remote_write,
                                            )
                                            .await
                                        }
                                        Ok(Some(ResolvedCustomCommand::Direct(reply))) => {
                                            let lines = crate::riot::chat_command::split_custom_messages(
                                                &reply,
                                                crate::riot::chat_command::DIRECT_SPLIT_MAX,
                                            );
                                            if !lines.is_empty() {
                                                let version = bot_version.lock().await.clone();
                                                for (index, line) in lines.iter().enumerate() {
                                                    if index > 0 {
                                                        reply_sequence += 1;
                                                    }
                                                    crate::fake_player::record_message(line, false);
                                                    for client_frame in bot_command_frames(
                                                        account_domain,
                                                        version.as_deref(),
                                                        &bot_jid,
                                                        line,
                                                        reply_sequence,
                                                    ) {
                                                        write_frame(
                                                            &local_write,
                                                            client_frame.as_bytes(),
                                                        )
                                                        .await?;
                                                    }
                                                }
                                                continue;
                                            }
                                            reply
                                        }
                                        Ok(None) => crate::presence_proxy::apply_command(
                                            crate::fake_player::parse_command(&body),
                                        ),
                                        Err(error) => error.to_string(),
                                    }
                                };
                                crate::fake_player::record_message(&reply, false);
                                let version = bot_version.lock().await.clone();
                                for client_frame in bot_command_frames(
                                    account_domain,
                                    version.as_deref(),
                                    &bot_jid,
                                    &reply,
                                    reply_sequence,
                                ) {
                                    write_frame(&local_write, client_frame.as_bytes()).await?;
                                }
                            }
                            continue;
                        }
                    }
                    let state = crate::presence_proxy::controller().state();
                    if is_muc_presence(stanza) && !state.connect_to_muc {
                        continue;
                    }
                    if is_global_presence(stanza) {
                        if let Some(state) =
                            crate::presence_proxy::xml::extract_presence_match_state(stanza)
                        {
                            crate::presence_proxy::record_presence_match_state(state);
                        }
                        if let Some(version) = crate::presence_proxy::xml::extract_valorant_version(stanza) {
                            let mut current = bot_version.lock().await;
                            if current.as_deref() != Some(version.as_str()) {
                                *current = Some(version.clone());
                                if bot_inserted.load(Ordering::Acquire) {
                                    write_frame(
                                        &local_write,
                                        bot_presence(account_domain, Some(&version)).as_bytes(),
                                    )
                                    .await?;
                                    if welcome_sent
                                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                                        .is_ok()
                                    {
                                        let welcome = crate::fake_player::help_text();
                                        crate::fake_player::record_message(welcome, false);
                                        let bot_jid = format!("{}@{account_domain}", crate::fake_player::PUUID);
                                        write_frame(
                                            &local_write,
                                            bot_reply(&bot_jid, welcome, 0).as_bytes(),
                                        )
                                        .await?;
                                    }
                                }
                            }
                        }
                        last_presence = Some(stanza.to_string());
                        crate::presence_proxy::controller().capture_presence(stanza.to_string());
                        let rewritten = presence_for_state(stanza, state)
                            .map_err(|error| format!("Presence rewrite failed: {error}"))?
                            .unwrap_or_else(|| stanza.to_string());
                        super::gui_chat_hub().outgoing(gui_connection, stanza);
                        write_frame(&remote_write, rewritten.as_bytes()).await?;
                    } else {
                        super::gui_chat_hub().outgoing(gui_connection, stanza);
                        write_frame(&remote_write, &frame).await?;
                    }
                }
            }
            state_result = states.recv() => {
                let state = state_result.map_err(|error| error.to_string())?;
                if let Some(stanza) = last_presence.as_deref() {
                    let rewritten = presence_for_state(stanza, state)
                        .map_err(|error| format!("Presence rewrite failed: {error}"))?
                        .unwrap_or_else(|| stanza.to_string());
                    write_frame(&remote_write, rewritten.as_bytes()).await?;
                }
            }
        }
    }
}

fn direct_message_frames(
    account_domain: &str,
    version: Option<&str>,
    message: &BotDirectMessage,
) -> Vec<String> {
    let bot_jid = format!("{}@{account_domain}", crate::fake_player::PUUID);
    bot_command_frames(
        account_domain,
        version,
        &bot_jid,
        &message.body,
        message.sequence,
    )
}

async fn translate_bot_command_on_connection(
    command: &str,
    remote_write: &Arc<AsyncMutex<WriteHalf<RemoteTls>>>,
) -> String {
    let prepared = match tokio::time::timeout(
        LIVE_TRANSLATION_TIMEOUT,
        crate::commands::riot_chat::prepare_typed_translation(
            command,
            crate::presence_proxy::app_handle(),
            None,
        ),
    )
    .await
    {
        Ok(Ok(prepared)) => prepared,
        Ok(Err(error)) => return error.to_string(),
        Err(_) => return "Translation timed out. Please try again.".to_string(),
    };

    let stanza = crate::presence_proxy::game_groupchat_stanza(&prepared.live_cid, &prepared.body);
    if let Err(error) = write_frame(remote_write, stanza.as_bytes()).await {
        return format!("Could not send translated message: {error}");
    }

    prepared.reply
}

/// Runs `.ascii` from a whisper or a group room.
///
/// Like `.ai`, the artwork is private by default: without a channel it is
/// returned for a DM. With one it mirrors [`translate_bot_command_on_connection`]:
/// render and resolve first, then write the artwork on this connection so it
/// leaves as an ordinary game message. Nothing is written when it is invalid.
async fn ascii_command_on_connection(
    command: &str,
    remote_write: &Arc<AsyncMutex<WriteHalf<RemoteTls>>>,
) -> String {
    let parsed = match crate::riot::ascii_art::parse_ascii_command(command) {
        Ok(parsed) => parsed,
        Err(error) => return error.to_string(),
    };
    let Some(channel) = parsed.channel else {
        return parsed.payload;
    };
    let prepared = match tokio::time::timeout(
        LIVE_TRANSLATION_TIMEOUT,
        crate::commands::riot_chat::prepare_ascii_for_bot(
            channel,
            parsed.payload,
            crate::presence_proxy::app_handle(),
        ),
    )
    .await
    {
        Ok(Ok(prepared)) => prepared,
        Ok(Err(error)) => return error.to_string(),
        Err(_) => return "ASCII art timed out. Please try again.".to_string(),
    };

    let stanza = crate::presence_proxy::game_groupchat_stanza(&prepared.live_cid, &prepared.body);
    if let Err(error) = write_frame(remote_write, stanza.as_bytes()).await {
        return format!("Could not send ASCII art: {error}");
    }

    prepared.reply
}

/// Runs `.ai` / `.ask` from a whisper or a group room. The answer is private
/// (returned for a DM) unless `.ai` names a room, in which case the line is
/// posted on this connection like a whispered `.ascii`.
async fn ai_command_on_connection(
    command: &str,
    remote_write: &Arc<AsyncMutex<WriteHalf<RemoteTls>>>,
) -> String {
    if !crate::commands::riot_chat::ai_posts_to_room(command) {
        return match crate::commands::riot_chat::ai_command_reply(command).await {
            Ok(answer) => answer,
            Err(error) => error.to_string(),
        };
    }
    let prepared = match crate::commands::riot_chat::prepare_ai_for_bot(
        command,
        crate::presence_proxy::app_handle(),
    )
    .await
    {
        Ok(prepared) => prepared,
        Err(error) => return error.to_string(),
    };

    let stanza = crate::presence_proxy::game_groupchat_stanza(&prepared.live_cid, &prepared.body);
    if let Err(error) = write_frame(remote_write, stanza.as_bytes()).await {
        return format!("Could not send AI message: {error}");
    }

    prepared.reply
}

async fn remote_to_client(
    mut read: ReadHalf<RemoteTls>,
    local_write: Arc<AsyncMutex<WriteHalf<LocalTls>>>,
    account_domain: &str,
    bot_inserted: Arc<AtomicBool>,
    welcome_sent: Arc<AtomicBool>,
    bot_version: Arc<AsyncMutex<Option<String>>>,
    gui_connection: u64,
) -> Result<(), String> {
    let mut framer = XmppFramer::new(256 * 1024);
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        let count = read
            .read(&mut buffer)
            .await
            .map_err(|error| error.to_string())?;
        if count == 0 {
            return Ok(());
        }
        for frame in framer
            .push(&buffer[..count])
            .map_err(|_| "Server XMPP stanza exceeded 256 KiB".to_string())?
        {
            if !bot_inserted.load(Ordering::Acquire) {
                if let Ok(stanza) = std::str::from_utf8(&frame) {
                    if let Some(patched) = inject_bot_roster(stanza, account_domain)
                        .map_err(|error| format!("Bot roster injection failed: {error}"))?
                    {
                        write_frame(&local_write, patched.as_bytes()).await?;
                        bot_inserted.store(true, Ordering::Release);
                        let version = bot_version.lock().await.clone();
                        write_frame(
                            &local_write,
                            bot_presence(account_domain, version.as_deref()).as_bytes(),
                        )
                        .await?;
                        if should_send_welcome(
                            true,
                            version.is_some(),
                            welcome_sent.load(Ordering::Acquire),
                        ) && welcome_sent
                            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok()
                        {
                            let bot_jid = format!("{}@{account_domain}", crate::fake_player::PUUID);
                            let welcome = crate::fake_player::help_text();
                            crate::fake_player::record_message(welcome, false);
                            write_frame(&local_write, bot_reply(&bot_jid, welcome, 0).as_bytes())
                                .await?;
                        }
                        continue;
                    }
                }
            }
            if let Ok(stanza) = std::str::from_utf8(&frame) {
                super::gui_chat_hub().incoming(gui_connection, stanza);
                crate::presence_proxy::record_live_chat(stanza);
            }
            write_frame(&local_write, &frame).await?;
        }
    }
}

async fn write_frame<T: AsyncWriteExt + Unpin>(
    writer: &Arc<AsyncMutex<T>>,
    frame: &[u8],
) -> Result<(), String> {
    let mut writer = writer.lock().await;
    writer
        .write_all(frame)
        .await
        .map_err(|error| error.to_string())?;
    writer.flush().await.map_err(|error| error.to_string())
}

fn presence_for_state(stanza: &str, state: MaskingState) -> Result<Option<String>, String> {
    if !state.enabled {
        return Ok(Some(stanza.to_string()));
    }
    rewrite_presence(stanza, state.mode)
}

fn account_domain_for_target(target: &crate::presence_proxy::UpstreamTarget) -> String {
    let domain = target
        .affinity
        .as_deref()
        .and_then(crate::xmpp::regions::region_by_lookup_name)
        .map(|region| region.domain)
        .unwrap_or_else(|| target.host.split('.').next().unwrap_or("riot"));
    format!("{domain}.pvp.net")
}

fn should_send_welcome(roster_inserted: bool, valorant_ready: bool, welcome_sent: bool) -> bool {
    roster_inserted && valorant_ready && !welcome_sent
}

fn outgoing_live_groupchat(stanza: &str) -> Option<String> {
    let (channel, _, _) = crate::presence_proxy::xml::group_muc_target(stanza)?;
    if !matches!(
        channel,
        crate::riot::models::ChatChannel::Party
            | crate::riot::models::ChatChannel::Pregame
            | crate::riot::models::ChatChannel::Team
            | crate::riot::models::ChatChannel::All
    ) {
        return None;
    }
    Some(crate::presence_proxy::xml::parse_groupchat_line(stanza)?.body)
}

/// Runs a `.tran` typed in a group room and whispers the result from the
/// Dummy Bot. Spawned so slow translation never holds up the relay loop.
fn run_room_translation(command: String) {
    tauri::async_runtime::spawn(async move {
        let reply = crate::commands::riot_chat::execute_history_translation(
            &command,
            crate::presence_proxy::app_handle(),
        )
        .await
        .unwrap_or_else(|error| error.to_string());
        if let Err(error) = crate::presence_proxy::send_bot_direct(&reply) {
            log::warn!("Room .tran reply could not be delivered: {error:?}");
        }
    });
}

/// A presence command (`$online`, `$offline`, `$mobile`, `$enable`,
/// `$disable`, `$status`, `$help`) typed into a party, pregame, team or all
/// room. Only the `$` form: a bare "online" there is ordinary chat.
fn outgoing_group_presence_command(stanza: &str) -> Option<String> {
    let body = outgoing_live_groupchat(stanza)?;
    let body = body.trim();
    (body.starts_with('$') && crate::presence_proxy::xml::parse_bot_command(body).is_some())
        .then(|| body.to_string())
}

/// Runs `.who`, `.rr`, `.last`, `/rage` or `/bs` typed in a group room and whispers each line
/// from the Dummy Bot. Spawned so it never holds up the relay loop.
fn run_room_quick(command: crate::riot::chat_command::QuickCommand) {
    tauri::async_runtime::spawn(async move {
        let lines =
            crate::commands::quick_stats::reply_lines(command.clone(), crate::presence_proxy::app_handle()).await;
        for line in lines {
            if let Err(error) = crate::presence_proxy::send_bot_direct(&line) {
                log::warn!("Room {command:?} reply could not be delivered: {error:?}");
                break;
            }
        }
    });
}

/// A command line typed into a party, pregame, team or all room: a built-in
/// `.` or `/` command or a prefixed custom trigger. Bare trigger words such as `gg`
/// stay ordinary chat.
fn outgoing_group_command(stanza: &str) -> Option<String> {
    let body = outgoing_live_groupchat(stanza)?;
    (crate::riot::chat_command::is_builtin_command(&body)
        || crate::commands::riot_chat::is_prefixed_custom_trigger(
            &body,
            crate::presence_proxy::app_handle(),
        ))
    .then_some(body)
}

pub async fn stop() {
    let active = runtime().lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    if let Some(active) = active {
        let port = active.port;
        active.handle.abort();
        let _ = active.handle.await;
        log::info!("XMPP relay stopped (was 127.0.0.1:{port})");
    }
    crate::presence_proxy::controller().reset_chat_session();
    // Nothing observes the game's presence once the relay is down, so the last
    // state it reported must not keep answering for it.
    crate::presence_proxy::clear_presence_match_state();
    crate::presence_proxy::controller().set_relay_port(None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presence_proxy::{self, PresenceMode, UpstreamTarget};

    #[test]
    fn direct_messages_build_local_bot_presence_and_whisper_frames() {
        let frames = direct_message_frames(
            "ap1.pvp.net",
            Some("release-11.04-shipping-4-3520990"),
            &BotDirectMessage {
                sequence: 27,
                body: "hello <player>".into(),
            },
        );

        assert_eq!(frames.len(), 2);
        assert!(frames[0].starts_with("<presence"));
        assert!(frames[1].contains("hello &lt;player&gt;"));
        assert!(frames[1].contains("-27\" type=\"chat\""));
    }

    #[test]
    fn uses_the_xmpp_domain_mapped_from_the_pas_affinity() {
        let sea = UpstreamTarget {
            host: "sa1.chat.si.riotgames.com".into(),
            port: 5223,
            affinity: Some("sea1".into()),
        };
        let euw = UpstreamTarget {
            host: "eu3.chat.si.riotgames.com".into(),
            port: 5223,
            affinity: Some("euw1".into()),
        };

        assert_eq!(account_domain_for_target(&sea), "sa1.pvp.net");
        assert_eq!(account_domain_for_target(&euw), "eu1.pvp.net");
    }

    #[test]
    fn bot_translation_uses_the_source_connection_not_global_broadcast() {
        let source = include_str!("relay.rs");
        assert!(source.contains("translate_bot_command_on_connection"));
        assert!(!source.contains(concat!("outbound", ".try_recv()")));
    }

    #[test]
    fn presence_commands_typed_in_a_room_are_caught() {
        for room in ["party@ares-parties.ap", "match-blue@ares-pregame.ap1.pvp.net", "match-all@ares-coregame.ap1.pvp.net"] {
            for body in ["$offline", "$ONLINE", " $mobile ", "$status", "$help", "$disable"] {
                let stanza = format!(r#"<message to="{room}" type="groupchat"><body>{body}</body></message>"#);
                assert_eq!(outgoing_group_presence_command(&stanza).as_deref(), Some(body.trim()), "{room} {body}");
            }
        }
    }

    #[test]
    fn plain_words_and_other_dollar_lines_stay_chat() {
        for body in ["online", "offline", "$gg", "$5 eco", "I'm $offline later"] {
            let stanza = format!(r#"<message to="party@ares-parties.ap" type="groupchat"><body>{body}</body></message>"#);
            assert_eq!(outgoing_group_presence_command(&stanza), None, "{body}");
        }
    }

    #[test]
    fn swallows_every_builtin_command_typed_in_live_group_chat() {
        for room in [
            "party@ares-parties.ap",
            "match-blue@ares-coregame.ap1.pvp.net",
            "match-all@ares-coregame.ap1.pvp.net",
            "match-blue@ares-pregame.ap1.pvp.net",
        ] {
            for body in [
                ".send team french hello",
                ".tran [5]",
                ".dodge",
                ".ai team gl",
                ".ask comp?",
                ".ASCII gg",
                "/send team none hello",
                "/tran 2",
                "/dodge",
                "/ascii gg",
                "/ai hello",
                "/ask hello",
                ".party join TUE693",
                "/party leave",
                "/code create",
            ] {
                let stanza = format!(
                    r#"<message to="{room}" type="groupchat"><body>{body}</body></message>"#
                );
                assert_eq!(
                    outgoing_group_command(&stanza).as_deref(),
                    Some(body),
                    "{room}"
                );
            }
        }

        for body in ["hello", "gg", ".asciify gg", "$online"] {
            let stanza = format!(
                r#"<message to="party@ares-parties.ap" type="groupchat"><body>{body}</body></message>"#
            );
            assert_eq!(outgoing_group_command(&stanza), None, "{body}");
        }
        assert_eq!(
            outgoing_group_command(
                r#"<message to="room@conference.example" type="groupchat"><body>.dodge</body></message>"#
            ),
            None,
            "only Riot party/pregame/team/all MUCs are checked"
        );
        assert_eq!(
            outgoing_group_command(
                r#"<message to="friend@ap1.pvp.net" type="chat"><body>.dodge</body></message>"#
            ),
            None
        );
    }

    #[test]
    fn live_translation_uses_the_native_player_message_shape() {
        let stanza = crate::presence_proxy::game_groupchat_stanza(
            "match-all@ares-coregame.ap1.pvp.net",
            "a < b & c",
        );
        assert!(stanza.starts_with("<message id=\""));
        assert!(stanza.contains(r#"to="match-all@ares-coregame.ap1.pvp.net" type="groupchat""#));
        assert!(stanza.contains("<body>a &lt; b &amp; c</body>"));
        assert!(!stanza.contains("<presence"));
    }

    #[test]
    fn welcome_waits_for_roster_and_valorant_presence_readiness() {
        assert!(!should_send_welcome(false, true, false));
        assert!(!should_send_welcome(true, false, false));
        assert!(should_send_welcome(true, true, false));
        assert!(!should_send_welcome(true, true, true));
    }

    #[tokio::test]
    async fn starts_on_an_ephemeral_loopback_port() {
        let _ = presence_proxy::init(
            true,
            PresenceMode::Offline,
            true,
            crate::chat_certs::DEFAULT,
        );
        let port = start().await.unwrap();
        assert_ne!(port, 0);
        assert_eq!(presence_proxy::controller().relay_port(), Some(port));
        stop().await;
        assert_eq!(presence_proxy::controller().relay_port(), None);
    }

    #[test]
    fn builds_an_in_memory_server_certificate() {
        assert!(crate::presence_proxy::local_ca::generate_test_acceptor().is_ok());
    }

    #[test]
    fn disabled_masking_forwards_the_original_presence() {
        let original = "<presence><show>chat</show></presence>";
        let state = MaskingState {
            enabled: false,
            mode: PresenceMode::Offline,
            connect_to_muc: true,
        };
        assert_eq!(
            presence_for_state(original, state).unwrap(),
            Some(original.into())
        );
    }
}
