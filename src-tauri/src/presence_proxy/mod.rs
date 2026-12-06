mod bot_direct;
mod gui_chat;
mod local_ca;
mod relay;
mod xml;

pub use local_ca::import_pfx;
pub(crate) use local_ca::verify_loopback_hostname;
pub(crate) use relay::build_connector as build_tls_connector;
pub use relay::{start, stop};

use crate::chat_certs::ChatCertIdentity;
use crate::riot::models::ChatChannel;
use serde::Serialize;
use serde_json::json;
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::broadcast;

use bot_direct::{BotDirectError, BotDirectHub, BotDirectMessage};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PresenceMode {
    Online,
    Offline,
    Mobile,
}

impl PresenceMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "online" => Some(Self::Online),
            "offline" => Some(Self::Offline),
            "mobile" => Some(Self::Mobile),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Offline => "offline",
            Self::Mobile => "mobile",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpstreamTarget {
    pub host: String,
    pub port: u16,
    pub affinity: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskingState {
    pub enabled: bool,
    pub mode: PresenceMode,
    pub connect_to_muc: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresenceSnapshot {
    pub enabled: bool,
    pub mode: PresenceMode,
    pub connect_to_muc: bool,
    pub relay_running: bool,
    pub relay_port: Option<u16>,
    pub active_connections: usize,
    pub upstream_ready: bool,
    pub last_warning: Option<String>,
    pub cert_id: &'static str,
    pub cert_host: &'static str,
    pub cert_configured: bool,
}

struct Inner {
    masking: MaskingState,
    cert: &'static ChatCertIdentity,
    relay_port: Option<u16>,
    active_connections: usize,
    upstream: Option<UpstreamTarget>,
    last_presence: Option<String>,
    last_warning: Option<String>,
}

pub struct PresenceController {
    inner: Mutex<Inner>,
    state_tx: broadcast::Sender<MaskingState>,
}

impl PresenceController {
    pub fn new(
        enabled: bool,
        mode: PresenceMode,
        connect_to_muc: bool,
        cert: &'static ChatCertIdentity,
    ) -> Self {
        let (state_tx, _) = broadcast::channel(16);
        Self {
            inner: Mutex::new(Inner {
                masking: MaskingState {
                    enabled,
                    mode,
                    connect_to_muc,
                },
                cert,
                relay_port: None,
                active_connections: 0,
                upstream: None,
                last_presence: None,
                last_warning: None,
            }),
            state_tx,
        }
    }
    pub fn state(&self) -> MaskingState {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).masking
    }
    pub fn mode(&self) -> PresenceMode {
        self.state().mode
    }
    fn mutate(&self, update: impl FnOnce(&mut MaskingState)) {
        let state = {
            let mut inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            update(&mut inner.masking);
            inner.masking
        };
        let _ = self.state_tx.send(state);
    }
    pub fn set_mode(&self, mode: PresenceMode) {
        self.mutate(|state| state.mode = mode);
    }
    pub fn set_mode_and_enable(&self, mode: PresenceMode) {
        self.mutate(|state| {
            state.mode = mode;
            state.enabled = true;
        });
    }
    pub fn set_enabled(&self, enabled: bool) {
        self.mutate(|state| state.enabled = enabled);
    }
    pub fn set_connect_to_muc(&self, value: bool) {
        self.mutate(|state| state.connect_to_muc = value);
    }
    pub fn subscribe_state(&self) -> broadcast::Receiver<MaskingState> {
        self.state_tx.subscribe()
    }
    pub fn apply_command(&self, command: crate::fake_player::FakePlayerCommand) -> String {
        use crate::fake_player::FakePlayerCommand::*;
        match command {
            Online => {
                self.set_mode_and_enable(PresenceMode::Online);
                "You are now appearing online.".into()
            }
            Offline => {
                self.set_mode_and_enable(PresenceMode::Offline);
                "You are now appearing offline.".into()
            }
            Mobile => {
                self.set_mode_and_enable(PresenceMode::Mobile);
                "You are now appearing mobile.".into()
            }
            Enable => {
                self.set_enabled(true);
                "Presence masking is now enabled.".into()
            }
            Disable => {
                self.set_enabled(false);
                "Presence masking is now disabled.".into()
            }
            Status => {
                let state = self.state();
                format!(
                    "Masking: {}. Status: {}.",
                    if state.enabled { "enabled" } else { "disabled" },
                    state.mode.as_str()
                )
            }
            Help => crate::fake_player::help_text().into(),
        }
    }
    pub fn set_upstream(&self, target: UpstreamTarget) {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).upstream = Some(target);
    }
    pub fn cert(&self) -> &'static ChatCertIdentity {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).cert
    }
    fn set_cert(&self, cert: &'static ChatCertIdentity) {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).cert = cert;
    }
    pub fn upstream(&self) -> Option<UpstreamTarget> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).upstream.clone()
    }
    pub fn set_relay_port(&self, port: Option<u16>) {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).relay_port = port;
    }
    pub fn relay_port(&self) -> Option<u16> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).relay_port
    }
    pub fn connection_opened(&self) {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).active_connections += 1;
    }
    pub fn connection_closed(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.active_connections = inner.active_connections.saturating_sub(1);
        if inner.active_connections == 0 {
            if let Ok(mut transcript) = live_chat().lock() {
                transcript.clear();
            }
            if let Ok(mut rooms) = observed_mucs().lock() {
                *rooms = ObservedMucs::default();
            }
        }
    }
    pub fn reset_chat_session(&self) {
        gui_chat_hub().reset();
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).active_connections = 0;
        if let Ok(mut transcript) = live_chat().lock() {
            transcript.clear();
        }
        if let Ok(mut rooms) = observed_mucs().lock() {
            *rooms = ObservedMucs::default();
        }
    }
    pub fn capture_presence(&self, stanza: String) {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).last_presence = Some(stanza);
    }
    pub fn last_presence(&self) -> Option<String> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).last_presence.clone()
    }
    pub fn set_warning(&self, warning: Option<String>) {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).last_warning = warning;
    }
    pub fn snapshot(&self) -> PresenceSnapshot {
        let inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        PresenceSnapshot {
            enabled: inner.masking.enabled,
            mode: inner.masking.mode,
            connect_to_muc: inner.masking.connect_to_muc,
            relay_running: inner.relay_port.is_some(),
            relay_port: inner.relay_port,
            active_connections: inner.active_connections,
            upstream_ready: inner.upstream.is_some(),
            last_warning: inner.last_warning.clone(),
            cert_id: inner.cert.id,
            cert_host: inner.cert.host,
            cert_configured: crate::chat_certs::cache_path(inner.cert).exists(),
        }
    }
}

static CONTROLLER: OnceLock<PresenceController> = OnceLock::new();
static APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();
static OUTBOUND: OnceLock<broadcast::Sender<String>> = OnceLock::new();
static BOT_DIRECT: OnceLock<BotDirectHub> = OnceLock::new();

fn bot_direct() -> &'static BotDirectHub {
    BOT_DIRECT.get_or_init(BotDirectHub::new)
}

pub(crate) fn subscribe_bot_direct() -> broadcast::Receiver<BotDirectMessage> {
    bot_direct().subscribe()
}

pub(crate) fn send_bot_direct(body: &str) -> Result<BotDirectMessage, BotDirectError> {
    deliver_bot_direct(bot_direct(), body, |delivered| {
        crate::fake_player::record_message(delivered, false)
    })
}

fn deliver_bot_direct(
    hub: &BotDirectHub,
    body: &str,
    record: impl FnOnce(&str),
) -> Result<BotDirectMessage, BotDirectError> {
    let message = hub.deliver(body)?;
    record(body);
    Ok(message)
}

fn outbound() -> &'static broadcast::Sender<String> {
    OUTBOUND.get_or_init(|| broadcast::channel(32).0)
}

pub fn subscribe_outbound() -> broadcast::Receiver<String> {
    outbound().subscribe()
}

/// Inject a groupchat stanza through the game client's XMPP so it shows up
/// in-game as a normal party/team/all line, not only in a ValoUtils session.
/// The game's last reported match presence, read off its own XMPP `<presence>`.
///
/// Only meaningful while the relay is carrying that presence, so it is cleared
/// whenever the relay stops: a stale `MENUS` left over from a dead relay would
/// tell the lifecycle tracker a live match had ended.
fn presence_match_state_tx(
) -> &'static tokio::sync::watch::Sender<crate::riot::chat_lifecycle::PresenceMatchState> {
    static STATE: OnceLock<
        tokio::sync::watch::Sender<crate::riot::chat_lifecycle::PresenceMatchState>,
    > = OnceLock::new();
    STATE.get_or_init(|| {
        let (tx, _rx) = tokio::sync::watch::channel(Default::default());
        tx
    })
}

pub fn record_presence_match_state(state: crate::riot::chat_lifecycle::PresenceMatchState) {
    presence_match_state_tx().send_if_modified(|current| {
        if *current == state {
            false
        } else {
            *current = state;
            true
        }
    });
}

pub fn clear_presence_match_state() {
    presence_match_state_tx().send_if_modified(|current| {
        let empty = crate::riot::chat_lifecycle::PresenceMatchState::default();
        if *current == empty {
            false
        } else {
            *current = empty;
            true
        }
    });
}

pub fn presence_match_state() -> crate::riot::chat_lifecycle::PresenceMatchState {
    presence_match_state_tx().borrow().clone()
}

pub fn subscribe_presence_match_state(
) -> tokio::sync::watch::Receiver<crate::riot::chat_lifecycle::PresenceMatchState> {
    presence_match_state_tx().subscribe()
}

const LIVE_CHAT_MAX: usize = 200;

fn live_chat() -> &'static Mutex<VecDeque<xml::LiveChatLine>> {
    static TRANSCRIPT: OnceLock<Mutex<VecDeque<xml::LiveChatLine>>> = OnceLock::new();
    TRANSCRIPT.get_or_init(|| Mutex::new(VecDeque::new()))
}

pub fn record_live_chat(stanza: &str) {
    record_group_muc_from_stanza(stanza);
    let Some(mut line) = xml::parse_groupchat_line(stanza) else {
        return;
    };
    line.round = crate::xmpp::client::ChatRound::current();
    // Only server traffic reaches the GUI; outgoing bot commands may be consumed.
    if !line.is_self {
        let own = ChatChannel::EVERY
            .into_iter()
            .find(|channel| channel.matches_cid(&line.cid))
            .map(last_group_muc_resource)
            .unwrap_or_default();
        if let Some(message) = line.chat_message(&own) {
            let _ = crate::xmpp::message_publisher().send(message);
        }
    }
    if let Ok(mut transcript) = live_chat().lock() {
        transcript.push_back(line);
        while transcript.len() > LIVE_CHAT_MAX {
            transcript.pop_front();
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct ObservedRoom {
    room: String,
    resource: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct ObservedMucs {
    party: ObservedRoom,
    team: ObservedRoom,
    all: ObservedRoom,
    pregame: ObservedRoom,
}

fn observed_mucs() -> &'static Mutex<ObservedMucs> {
    static OBSERVED: OnceLock<Mutex<ObservedMucs>> = OnceLock::new();
    OBSERVED.get_or_init(|| Mutex::new(ObservedMucs::default()))
}

fn room_slot(observed: &mut ObservedMucs, channel: ChatChannel) -> &mut ObservedRoom {
    match channel {
        ChatChannel::Party => &mut observed.party,
        ChatChannel::Team => &mut observed.team,
        ChatChannel::All => &mut observed.all,
        ChatChannel::Pregame => &mut observed.pregame,
    }
}

fn room_slot_ref(observed: &ObservedMucs, channel: ChatChannel) -> &ObservedRoom {
    match channel {
        ChatChannel::Party => &observed.party,
        ChatChannel::Team => &observed.team,
        ChatChannel::All => &observed.all,
        ChatChannel::Pregame => &observed.pregame,
    }
}

pub fn record_group_muc_from_stanza(stanza: &str) {
    let Some((channel, room, resource)) = xml::group_muc_target(stanza) else {
        return;
    };
    if let Ok(mut observed) = observed_mucs().lock() {
        let slot = room_slot(&mut observed, channel);
        slot.room = room;
        if !resource.is_empty() {
            slot.resource = resource;
        }
    }
}

pub fn record_party_muc_from_stanza(stanza: &str) {
    record_group_muc_from_stanza(stanza);
}

pub fn last_group_muc_jid(channel: ChatChannel) -> Option<String> {
    observed_mucs().lock().ok().and_then(|observed| {
        let room = &room_slot_ref(&observed, channel).room;
        if room.is_empty() {
            None
        } else {
            Some(room.clone())
        }
    })
}

pub fn last_party_muc_jid() -> Option<String> {
    last_group_muc_jid(ChatChannel::Party)
}

pub fn last_group_muc_resource(channel: ChatChannel) -> String {
    observed_mucs()
        .lock()
        .map(|observed| {
            let specific = room_slot_ref(&observed, channel).resource.clone();
            if !specific.is_empty() {
                return specific;
            }
            [
                ChatChannel::All,
                ChatChannel::Team,
                ChatChannel::Party,
                ChatChannel::Pregame,
            ]
            .into_iter()
            .map(|item| room_slot_ref(&observed, item).resource.clone())
            .find(|resource| !resource.is_empty())
            .unwrap_or_default()
        })
        .unwrap_or_default()
}

pub fn last_party_muc_resource() -> String {
    last_group_muc_resource(ChatChannel::Party)
}

/// Post through the game client's already-joined MUC connection.
pub fn send_group_through_game(_channel: ChatChannel, room: &str, body: &str) -> bool {
    if room.is_empty() || body.is_empty() {
        return false;
    }
    send_groupchat_through_game(room, body)
}

pub fn send_party_through_game(room: &str, body: &str) -> bool {
    send_group_through_game(ChatChannel::Party, room, body)
}

pub fn live_chat_transcript() -> Vec<xml::LiveChatLine> {
    live_chat()
        .lock()
        .map(|transcript| transcript.iter().cloned().collect())
        .unwrap_or_default()
}

pub fn send_groupchat_through_game(cid: &str, body: &str) -> bool {
    if cid.is_empty() || body.is_empty() {
        return false;
    }
    outbound().send(game_groupchat_stanza(cid, body)).is_ok()
}

fn gui_chat_hub() -> &'static std::sync::Arc<gui_chat::Hub> {
    static HUB: OnceLock<std::sync::Arc<gui_chat::Hub>> = OnceLock::new();
    HUB.get_or_init(|| std::sync::Arc::new(gui_chat::Hub::default()))
}

pub async fn send_gui_group_through_game(cid: &str, body: &str) -> Result<(), String> {
    gui_chat_hub().send(cid, body).await
}

fn groupchat_stanza_with_id(cid: &str, body: &str, id: &str) -> String {
    format!(
        r#"<message id="{}" to="{}" type="groupchat"><body>{}</body></message>"#,
        xml::escape_xml(id),
        xml::escape_xml(cid),
        xml::escape_xml(body)
    )
}

pub fn game_groupchat_stanza(cid: &str, body: &str) -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    groupchat_stanza_with_id(cid, body, &format!("{millis}:1"))
}

pub fn init(
    enabled: bool,
    mode: PresenceMode,
    connect_to_muc: bool,
    cert: &'static ChatCertIdentity,
) -> Result<(), &'static str> {
    CONTROLLER
        .set(PresenceController::new(enabled, mode, connect_to_muc, cert))
        .map_err(|_| "presence controller already initialized")
}
pub fn controller() -> &'static PresenceController {
    CONTROLLER
        .get()
        .expect("presence controller must be initialized during app setup")
}
pub fn attach_app(app: AppHandle) -> Result<(), &'static str> {
    APP_HANDLE
        .set(app)
        .map_err(|_| "presence app handle already initialized")
}

pub fn app_handle() -> Option<&'static AppHandle> {
    APP_HANDLE.get()
}

/// Uses the Riot chat server the Riot Client's config named and saves it as
/// `relayUpstream`. The client reads its config once, at launch, so after
/// ValoUtils restarts the saved target is all the relay has to forward a
/// reconnecting client to.
pub fn remember_upstream(target: UpstreamTarget) {
    let changed = controller().upstream().as_ref() != Some(&target);
    if changed {
        log::info!(
            "XMPP relay upstream set to {}:{} (affinity: {})",
            target.host,
            target.port,
            target.affinity.as_deref().unwrap_or("none")
        );
    }
    if let Some(app) = app_handle() {
        use tauri::Manager;
        let saved = upstream_json(&target);
        let config = app.state::<crate::store::ConfigStore>();
        if config.get("relayUpstream").as_ref() != Some(&saved) {
            config.set("relayUpstream", saved);
        }
    }
    controller().set_upstream(target);
}

/// Records the Riot Client that just connected to the relay by its lockfile
/// pid (`relayClientPid`). Saved, not kept in memory: after ValoUtils restarts,
/// the same pid still running with no relay connection means that client lost
/// its chat, while a client opened without ValoUtils has another pid.
pub fn remember_relay_client() {
    let Ok(lockfile) = crate::riot::lockfile::read() else {
        return;
    };
    if let Some(app) = app_handle() {
        use tauri::Manager;
        let config = app.state::<crate::store::ConfigStore>();
        if config.get("relayClientPid").and_then(|v| v.as_i64()) != Some(lockfile.pid) {
            log::info!("XMPP relay recorded Riot Client pid {}", lockfile.pid);
            config.set("relayClientPid", serde_json::json!(lockfile.pid));
        }
    }
}

/// The pid saved by [`remember_relay_client`].
pub fn relay_client_pid() -> Option<i64> {
    use tauri::Manager;
    app_handle()?
        .state::<crate::store::ConfigStore>()
        .get("relayClientPid")?
        .as_i64()
}

/// Whether the Riot Client running now (by lockfile pid) is one that used the
/// relay before but has no relay connection: it shows offline and chat
/// commands don't work until it reconnects or restarts through ValoUtils.
pub fn relay_client_lost(
    riot_client_running: bool,
    active_connections: usize,
    running_pid: Option<i64>,
    relay_pid: Option<i64>,
) -> bool {
    riot_client_running
        && active_connections == 0
        && running_pid.is_some()
        && running_pid == relay_pid
}

/// Restores the saved target at startup, unless a fresh client config
/// already set one.
pub fn restore_upstream(saved: &serde_json::Value) {
    let Some(target) = upstream_from_json(saved) else {
        return;
    };
    let controller = controller();
    if controller.upstream().is_none() {
        log::info!(
            "XMPP relay: forwarding to saved Riot chat server {}",
            target.host
        );
        controller.set_upstream(target);
    }
}

fn upstream_json(target: &UpstreamTarget) -> serde_json::Value {
    serde_json::json!({ "host": target.host, "port": target.port, "affinity": target.affinity })
}

/// Only Riot's own chat servers are accepted back from the config file.
fn upstream_from_json(saved: &serde_json::Value) -> Option<UpstreamTarget> {
    let host = saved.get("host")?.as_str()?.trim().to_ascii_lowercase();
    let riot_host = host.ends_with(".riotgames.com")
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let port = u16::try_from(saved.get("port")?.as_u64()?)
        .ok()
        .filter(|port| *port != 0)?;
    riot_host.then(|| UpstreamTarget {
        host,
        port,
        affinity: saved
            .get("affinity")
            .and_then(|v| v.as_str())
            .map(str::to_owned),
    })
}

pub fn change_mode(mode: PresenceMode) {
    controller().set_mode_and_enable(mode);
    persist_and_emit();
}
pub fn change_enabled(enabled: bool) {
    controller().set_enabled(enabled);
    persist_and_emit();
}
pub fn change_connect_to_muc(value: bool) {
    controller().set_connect_to_muc(value);
    persist_and_emit();
}

/// Switches the chat certificate identity. If the relay is running it is
/// restarted so the TLS acceptor matches the new identity; the Riot client
/// picks up the rewritten chat host on its next client-config fetch.
pub async fn change_cert(id: &str) -> Result<(), String> {
    let identity = crate::chat_certs::by_id(id)
        .ok_or_else(|| "Chat certificate must be deceive or valoutils.".to_string())?;
    let was_running = controller().relay_port().is_some();
    if was_running {
        relay::stop().await;
    }
    controller().set_cert(identity);
    if was_running {
        if let Err(error) = relay::start().await {
            controller().set_warning(Some(error.clone()));
            persist_and_emit();
            return Err(error);
        }
        controller().set_warning(Some(
            "Chat certificate switched. Restart the Riot Client so it reconnects with the new certificate.".into(),
        ));
    }
    persist_and_emit();
    Ok(())
}

/// Restarts the relay when it is running so a freshly imported certificate
/// goes live. No-op when the relay is not running.
pub async fn reload_relay_certificate() -> Result<(), String> {
    if controller().relay_port().is_none() {
        return Ok(());
    }
    relay::stop().await;
    relay::start().await.map(|_| ())
}
pub fn apply_command(command: crate::fake_player::FakePlayerCommand) -> String {
    let reply = controller().apply_command(command);
    if !matches!(
        command,
        crate::fake_player::FakePlayerCommand::Status | crate::fake_player::FakePlayerCommand::Help
    ) {
        persist_and_emit();
    }
    reply
}

fn persist_and_emit() {
    if let Some(app) = APP_HANDLE.get() {
        let state = controller().state();
        if let Some(config) = app.try_state::<crate::store::ConfigStore>() {
            config.set("presenceEnabled", json!(state.enabled));
            config.set("presenceMode", json!(state.mode.as_str()));
            config.set("presenceMucEnabled", json!(state.connect_to_muc));
            config.set("presenceCert", json!(controller().cert().id));
        }
        emit_status(app);
    }
}

/// Re-broadcasts the presence snapshot (e.g. after an import changed
/// certificate availability) without touching stored settings.
pub fn notify_status_changed() {
    if let Some(app) = APP_HANDLE.get() {
        emit_status(app);
    }
}

fn emit_status(app: &AppHandle) {
    let payload = json!({ "success": true, "presence": controller().snapshot() });
    let _ = app.emit("presence:status-changed", payload);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_groupchat_is_forwarded_to_the_gui_message_stream() {
        let mut receiver = crate::xmpp::subscribe_messages();
        record_live_chat(
            r#"<message from="gui-test-all@ares-coregame.ap1.pvp.net/friend" type="groupchat" id="gui-live-1"><body>hello GUI</body></message>"#,
        );
        let message = receiver.try_recv().expect("game message forwarded");
        assert_eq!(message.id, "gui-live-1");
        assert_eq!(
            message.conversation_id,
            "gui-test-all@ares-coregame.ap1.pvp.net"
        );
        assert_eq!(message.sender, "friend");
        assert_eq!(message.scope, "match");
        assert!(!message.is_self);
    }
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn successful_direct_delivery_records_the_bot_message_once() {
        let hub = BotDirectHub::new();
        let mut receiver = hub.subscribe();
        let records = AtomicUsize::new(0);

        let delivered = deliver_bot_direct(&hub, "hello", |_| {
            records.fetch_add(1, Ordering::Relaxed);
        })
        .unwrap();

        assert_eq!(records.load(Ordering::Relaxed), 1);
        assert_eq!(receiver.try_recv().unwrap(), delivered);
    }

    #[test]
    fn rejected_direct_delivery_is_not_recorded() {
        let hub = BotDirectHub::new();
        let records = AtomicUsize::new(0);

        assert_eq!(
            deliver_bot_direct(&hub, "hello", |_| {
                records.fetch_add(1, Ordering::Relaxed);
            }),
            Err(BotDirectError::NoActiveRelay)
        );
        assert_eq!(records.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn injected_groupchat_matches_the_native_player_message_shape() {
        assert_eq!(
            groupchat_stanza_with_id("match-blue@ares-coregame.ap1.pvp.net", "a < b & c", "42:1"),
            r#"<message id="42:1" to="match-blue@ares-coregame.ap1.pvp.net" type="groupchat"><body>a &lt; b &amp; c</body></message>"#
        );
    }

    #[test]
    fn game_groupchat_inject_is_a_no_op_without_a_live_relay() {
        assert!(!send_groupchat_through_game(
            "party@ares-parties.ap",
            "hello everyone\n大家好"
        ));
        assert!(!send_groupchat_through_game("", "hello"));
    }

    #[test]
    fn remembers_the_party_muc_the_game_joined() {
        record_party_muc_from_stanza(r#"<presence to="live@ares-parties.ap1.pvp.net/occupant"/>"#);
        assert_eq!(
            last_party_muc_jid().as_deref(),
            Some("live@ares-parties.ap1.pvp.net")
        );
        assert_eq!(last_party_muc_resource(), "occupant");
        record_party_muc_from_stanza(
            r#"<message from="live@ares-parties.ap1.pvp.net/friend" type="groupchat"><body>x</body></message>"#,
        );
        assert_eq!(last_party_muc_resource(), "occupant");
    }

    #[test]
    fn remembers_the_team_room_the_player_just_typed_in() {
        record_group_muc_from_stanza(
            r#"<message to="9f2e-blue@ares-coregame.ap1.pvp.net" type="groupchat"><body>lol</body></message>"#,
        );
        assert_eq!(
            last_group_muc_jid(ChatChannel::Team).as_deref(),
            Some("9f2e-blue@ares-coregame.ap1.pvp.net")
        );
    }

    #[test]
    fn parses_supported_modes() {
        assert_eq!(PresenceMode::parse("online"), Some(PresenceMode::Online));
        assert_eq!(
            PresenceMode::parse(" OFFLINE "),
            Some(PresenceMode::Offline)
        );
        assert_eq!(PresenceMode::parse("mobile"), Some(PresenceMode::Mobile));
        assert_eq!(PresenceMode::parse("away"), None);
    }
    #[test]
    fn starts_offline_without_connections() {
        let state = PresenceController::new(
            false,
            PresenceMode::Offline,
            true,
            crate::chat_certs::DEFAULT,
        )
        .snapshot();
        assert_eq!(state.mode, PresenceMode::Offline);
        assert_eq!(state.active_connections, 0);
        assert!(!state.relay_running);
        assert_eq!(state.cert_id, "deceive");
    }
    #[test]
    fn status_commands_enable_masking_and_broadcast_complete_state() {
        let controller = PresenceController::new(
            false,
            PresenceMode::Offline,
            true,
            crate::chat_certs::DEFAULT,
        );
        let mut updates = controller.subscribe_state();
        assert_eq!(
            controller.apply_command(crate::fake_player::FakePlayerCommand::Mobile),
            "You are now appearing mobile."
        );
        assert!(controller.snapshot().enabled);
        assert_eq!(updates.try_recv().unwrap().mode, PresenceMode::Mobile);
    }
    #[test]
    fn disable_passes_original_presence_through() {
        let controller = PresenceController::new(
            true,
            PresenceMode::Offline,
            true,
            crate::chat_certs::DEFAULT,
        );
        assert_eq!(
            controller.apply_command(crate::fake_player::FakePlayerCommand::Disable),
            "Presence masking is now disabled."
        );
        assert!(!controller.snapshot().enabled);
    }

    mod upstream_tests {
        use super::*;

        #[test]
        fn saved_upstream_round_trips_and_rejects_non_riot_hosts() {
            let target = UpstreamTarget {
                host: "na2.chat.si.riotgames.com".into(),
                port: 5223,
                affinity: Some("na1".into()),
            };
            assert_eq!(upstream_from_json(&upstream_json(&target)), Some(target));
            for bad in [
                serde_json::json!({ "host": "evil.example", "port": 5223 }),
                serde_json::json!({ "host": "x.riotgames.com.evil.example", "port": 5223 }),
                serde_json::json!({ "host": "na2.chat.si.riotgames.com", "port": 0 }),
                serde_json::json!({ "host": "na2.chat.si.riotgames.com" }),
                serde_json::json!(null),
            ] {
                assert_eq!(upstream_from_json(&bad), None, "{bad}");
            }
        }
    }

    mod relay_client_tests {
        use super::super::relay_client_lost;

        #[test]
        fn same_client_without_a_relay_connection_is_lost() {
            assert!(relay_client_lost(true, 0, Some(42), Some(42)));
        }

        #[test]
        fn connected_client_is_not_lost() {
            assert!(!relay_client_lost(true, 1, Some(42), Some(42)));
        }

        #[test]
        fn client_opened_without_valoutils_is_not_lost() {
            assert!(!relay_client_lost(true, 0, Some(7), Some(42)));
        }

        #[test]
        fn closed_or_unknown_client_is_not_lost() {
            assert!(!relay_client_lost(false, 0, Some(42), Some(42)));
            assert!(!relay_client_lost(true, 0, None, None));
        }
    }
}
