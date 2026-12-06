use crate::xmpp::presence::{parse_presence_signals, PresenceSignal};
use crate::xmpp::regions::{region_by_lookup_name, XmppRegion};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::{broadcast, Mutex as AsyncMutex};
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

/// Where the match stood when a group message arrived, from our own presence.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ChatRound {
    /// `pregame` (agent select) or `ingame`.
    pub phase: &'static str,
    /// 1-based round number; absent before the first score update.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub round: Option<u32>,
    #[serde(rename = "allyScore", skip_serializing_if = "Option::is_none")]
    pub ally_score: Option<u32>,
    #[serde(rename = "enemyScore", skip_serializing_if = "Option::is_none")]
    pub enemy_score: Option<u32>,
}

impl ChatRound {
    pub fn from_presence(state: &crate::riot::chat_lifecycle::PresenceMatchState) -> Option<Self> {
        let phase = match state.session_loop_state.as_deref()? {
            "PREGAME" => "pregame",
            "INGAME" => "ingame",
            _ => return None,
        };
        let (ally_score, enemy_score) = if phase == "ingame" {
            (state.ally_score, state.enemy_score)
        } else {
            (None, None)
        };
        Some(Self {
            phase,
            round: ally_score
                .zip(enemy_score)
                .map(|(ally, enemy)| ally + enemy + 1),
            ally_score,
            enemy_score,
        })
    }

    pub fn current() -> Option<Self> {
        Self::from_presence(&crate::presence_proxy::presence_match_state())
    }
}

#[derive(Clone, serde::Serialize)]
pub struct ChatMessage {
    /// Account of the socket that observed this line; never sent to the frontend.
    #[serde(skip)]
    pub owner_puuid: String,
    pub id: String,
    #[serde(rename = "conversationId")]
    pub conversation_id: String,
    pub sender: String,
    #[serde(rename = "senderName")]
    pub sender_name: String,
    pub body: String,
    pub timestamp: String,
    #[serde(rename = "type")]
    pub msg_type: String,
    pub scope: String,
    #[serde(rename = "isSelf")]
    pub is_self: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub round: Option<ChatRound>,
}

const MAX_BUFFERED_MESSAGES: usize = 200;

type Stream = TlsStream<tokio::net::TcpStream>;

/// A live XMPP session. Reconnection is handled one layer up (in
/// xmpp::state::ensure_*): if `alive` goes false, the caller logs in fresh
/// rather than hot-swapping the socket inside this handle, which is simpler
/// to reason about than in-place reconnection and behaves the same from the
/// polling-based chat UI's perspective (it re-checks aliveness on every poll).
pub struct XmppHandle {
    write: AsyncMutex<WriteHalf<Stream>>,
    alive: Arc<AtomicBool>,
    pub puuid: String,
    pub messages: Arc<std::sync::Mutex<VecDeque<ChatMessage>>>,
}

impl XmppHandle {
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    async fn send_raw(&self, data: &str) -> Result<(), String> {
        let mut write = self.write.lock().await;
        write
            .write_all(data.as_bytes())
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn join_match_muc(
        &self,
        muc_jid: &str,
        match_token: Option<&str>,
    ) -> Result<(), String> {
        let stanza = muc_join_stanza(muc_jid, &self.puuid, match_token);
        self.send_raw(&stanza).await
    }

    pub async fn leave_match_muc(&self, muc_jid: &str) -> Result<(), String> {
        let stanza = format!(
            r#"<presence to="{}/{}" type="unavailable"/>"#,
            escape_xml(muc_jid),
            escape_xml(&self.puuid)
        );
        self.send_raw(&stanza).await
    }

    pub async fn send_muc_message(&self, muc_jid: &str, content: &str) -> Result<(), String> {
        let stanza = format!(
            r#"<message id="{}:1" to="{}" type="groupchat"><body>{}</body></message>"#,
            epoch_secs(),
            escape_xml(muc_jid),
            escape_xml(content)
        );
        self.send_raw(&stanza).await
    }

    pub async fn end(&self) {
        self.alive.store(false, Ordering::SeqCst);
        let mut write = self.write.lock().await;
        let _ = write.shutdown().await;
    }
}

fn muc_join_stanza(muc_jid: &str, puuid: &str, match_token: Option<&str>) -> String {
    let token_el = match match_token {
        Some(token) if !token.is_empty() => format!(
            r#"<token xmlns="urn:riotgames:match:token">{}</token>"#,
            escape_xml(token)
        ),
        _ => String::new(),
    };
    format!(
        r#"<presence to="{}/{}"><x xmlns="http://jabber.org/protocol/muc"><history maxstanzas="100"/></x>{}</presence>"#,
        escape_xml(muc_jid),
        escape_xml(puuid),
        token_el
    )
}

fn epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn extract_attr(tag: &str, attr: &str) -> Option<String> {
    let needle = format!(r#"{attr}=""#);
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(tag[start..end].to_string())
}

fn extract_text(stanza: &str, tag: &str) -> Option<String> {
    let open_start = stanza.find(&format!("<{tag}"))?;
    let open_end = stanza[open_start..].find('>')? + open_start + 1;
    if stanza[open_start..open_end].ends_with("/>") {
        return Some(String::new());
    }
    let close = format!("</{tag}>");
    let close_start = stanza[open_end..].find(&close)? + open_end;
    Some(stanza[open_end..close_start].to_string())
}

/// Decodes the base64url middle segment of a JWT without verifying the
/// signature — we only need the claims (`sub`/`affinity`), and the token was
/// already validated by Riot's own PAS service that issued it to us.
fn decode_jwt_payload(jwt: &str) -> Result<Value, String> {
    use base64::Engine;
    let payload_b64 = jwt.split('.').nth(1).ok_or("malformed JWT")?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload_b64)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(payload_b64))
        .map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

async fn get_pas_token(access_token: &str) -> Result<String, String> {
    let client = reqwest::Client::new();
    let response = client
        .get("https://riot-geo.pas.si.riotgames.com/pas/v1/service/chat")
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("getPASToken failed: {}", response.status()));
    }
    response.text().await.map_err(|e| e.to_string())
}

const HAPPY_EYEBALLS_DELAY: Duration = Duration::from_millis(250);
const CHAT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Interleaves resolved addresses IPv4-first (`v4, v6, v4, v6, ...`).
/// Riot's Cloudflare Spectrum `:5223` endpoints often publish AAAA records that
/// blackhole TCP SYNs on dual-stack Windows setups, causing sequential
/// `TcpStream::connect` to stall for ~21 s (`os error 10060`) before falling back.
fn order_chat_addrs(
    addrs: impl IntoIterator<Item = std::net::SocketAddr>,
) -> Vec<std::net::SocketAddr> {
    let (v4, v6): (Vec<_>, Vec<_>) = addrs
        .into_iter()
        .partition(std::net::SocketAddr::is_ipv4);
    let mut ordered = Vec::with_capacity(v4.len() + v6.len());
    let mut i4 = v4.into_iter();
    let mut i6 = v6.into_iter();
    loop {
        match (i4.next(), i6.next()) {
            (Some(a), Some(b)) => {
                ordered.push(a);
                ordered.push(b);
            }
            (Some(a), None) => ordered.push(a),
            (None, Some(b)) => ordered.push(b),
            (None, None) => break,
        }
    }
    ordered
}

/// Dials `addrs` using Happy Eyeballs (staggered concurrent connect, IPv4 first)
/// with a bounded total timeout so a blackholed IPv6 route never stalls chat.
async fn connect_addrs(
    addrs: Vec<std::net::SocketAddr>,
    stagger: Duration,
    total_timeout: Duration,
) -> Result<tokio::net::TcpStream, String> {
    if addrs.is_empty() {
        return Err("DNS returned no addresses".into());
    }
    let race = async {
        let mut tasks = tokio::task::JoinSet::new();
        let mut iter = addrs.into_iter();
        let mut last_v4_error: Option<String> = None;
        let mut last_error: Option<String> = None;

        if let Some(first) = iter.next() {
            tasks.spawn(async move {
                (
                    first.is_ipv4(),
                    tokio::net::TcpStream::connect(first).await,
                )
            });
        }
        let mut next_addr = iter.next();

        loop {
            if let Some(addr) = next_addr {
                tokio::select! {
                    joined = tasks.join_next(), if !tasks.is_empty() => {
                        match joined {
                            Some(Ok((_, Ok(stream)))) => {
                                tasks.abort_all();
                                let _ = stream.set_nodelay(true);
                                return Ok(stream);
                            }
                            Some(Ok((is_v4, Err(err)))) => {
                                if is_v4 {
                                    last_v4_error = Some(err.to_string());
                                }
                                last_error = Some(err.to_string());
                                next_addr = iter.next();
                                tasks.spawn(async move {
                                    (addr.is_ipv4(), tokio::net::TcpStream::connect(addr).await)
                                });
                            }
                            Some(Err(err)) => {
                                last_error = Some(err.to_string());
                                next_addr = iter.next();
                                tasks.spawn(async move {
                                    (addr.is_ipv4(), tokio::net::TcpStream::connect(addr).await)
                                });
                            }
                            None => {}
                        }
                    }
                    () = tokio::time::sleep(stagger) => {
                        next_addr = iter.next();
                        tasks.spawn(async move {
                            (addr.is_ipv4(), tokio::net::TcpStream::connect(addr).await)
                        });
                    }
                }
            } else {
                match tasks.join_next().await {
                    Some(Ok((_, Ok(stream)))) => {
                        tasks.abort_all();
                        let _ = stream.set_nodelay(true);
                        return Ok(stream);
                    }
                    Some(Ok((is_v4, Err(err)))) => {
                        if is_v4 {
                            last_v4_error = Some(err.to_string());
                        }
                        last_error = Some(err.to_string());
                    }
                    Some(Err(err)) => {
                        last_error = Some(err.to_string());
                    }
                    None => {
                        return Err(last_v4_error
                            .or(last_error)
                            .unwrap_or_else(|| "connection failed".into()));
                    }
                }
            }
        }
    };

    tokio::time::timeout(total_timeout, race)
        .await
        .unwrap_or_else(|_| Err(format!("timed out after {}s", total_timeout.as_secs())))
}

/// Resolves and connects to a Riot XMPP chat host (`:5223`), preferring IPv4
/// with Happy Eyeballs fallback so dead IPv6 routes don't trigger `os error 10060`.
/// If the first attempt fails quickly (e.g., transient DNS/network blip while
/// Wi-Fi is recovering), retries once after 1 s within the overall budget.
pub(crate) async fn connect_chat_tcp(
    host: &str,
    port: u16,
) -> Result<tokio::net::TcpStream, String> {
    let deadline = tokio::time::Instant::now() + CHAT_CONNECT_TIMEOUT;
    let attempt = |budget: Duration| async move {
        let resolved = tokio::time::timeout(budget, tokio::net::lookup_host((host, port)))
            .await
            .map_err(|_| format!("DNS lookup for {host}:{port} timed out"))?
            .map_err(|e| format!("DNS lookup for {host}:{port} failed: {e}"))?;
        let addrs = order_chat_addrs(resolved);
        connect_addrs(addrs, HAPPY_EYEBALLS_DELAY, budget).await
    };

    let started = tokio::time::Instant::now();
    match attempt(CHAT_CONNECT_TIMEOUT).await {
        Ok(stream) => Ok(stream),
        Err(first_error) => {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            // Retry once if the first failure was quick (network/DNS still coming back up).
            if started.elapsed() < Duration::from_secs(4) && remaining > Duration::from_secs(2) {
                log::warn!(
                    "XMPP connect to {host}:{port} failed quickly ({first_error}); retrying in 1s"
                );
                tokio::time::sleep(Duration::from_secs(1)).await;
                let retry_budget = deadline.saturating_duration_since(tokio::time::Instant::now());
                if retry_budget > Duration::from_millis(500) {
                    return attempt(retry_budget).await;
                }
            }
            Err(first_error)
        }
    }
}

async fn tls_connect(region: &XmppRegion) -> Result<Stream, String> {
    let host = format!("{}.chat.si.riotgames.com", region.affinity);
    let tcp = connect_chat_tcp(&host, 5223).await?;

    let mut root_store = rustls::RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // Explicit provider (rather than relying on a process-wide default) so this
    // doesn't race/conflict with whatever crypto backend reqwest's rustls-tls
    // stack installs elsewhere in the process.
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("rustls: ring provider supports default protocol versions")
    .with_root_certificates(root_store)
    .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(config));
    let server_name = rustls::pki_types::ServerName::try_from(host)
        .map_err(|e| e.to_string())?
        .to_owned();
    connector
        .connect(server_name, tcp)
        .await
        .map_err(|e| e.to_string())
}

/// Reads whatever is currently available on the socket in one syscall —
/// mirrors the underlying library's `read()`, which the original handshake
/// deliberately does NOT frame into complete XML stanzas (see `read_stanza`).
async fn read_once(read: &mut ReadHalf<Stream>) -> Result<String, String> {
    let mut buf = vec![0u8; 65536];
    let n = read.read(&mut buf).await.map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("connection closed".into());
    }
    Ok(String::from_utf8_lossy(&buf[..n]).to_string())
}

/// Accumulates reads until the buffer forms a balanced (well-formed-enough)
/// XML fragment, mirroring the upstream library wrapping the accumulated
/// buffer in a dummy root and checking `XMLValidator.validate`. We use a
/// lightweight tag-depth balance check instead of full validation, which is
/// sufficient for the small, attribute-only stanzas Riot's chat server sends.
async fn read_stanza(read: &mut ReadHalf<Stream>) -> Result<String, String> {
    let mut acc = String::new();
    loop {
        acc.push_str(&read_once(read).await?);
        if is_balanced(&acc) && !acc.trim().is_empty() {
            return Ok(acc);
        }
    }
}

fn is_balanced(xml: &str) -> bool {
    let mut depth: i32 = 0;
    let chars = xml.char_indices().peekable();
    let mut saw_any = false;
    for (i, c) in chars {
        if c != '<' {
            continue;
        }
        let Some(end) = xml[i..].find('>') else {
            return false;
        };
        let tag = &xml[i..i + end + 1];
        if tag.starts_with("<?") || tag.starts_with("<!") {
            continue;
        }
        saw_any = true;
        if tag.starts_with("</") {
            depth -= 1;
        } else if tag.ends_with("/>") {
            // self-closing, no depth change
        } else {
            depth += 1;
        }
    }
    saw_any && depth <= 0
}

pub struct LoginResult {
    pub handle: Arc<XmppHandle>,
    pub display_name: Option<(String, String)>,
}

/// Full handshake: PAS token -> region -> TLS connect -> stream negotiation ->
/// SASL (X-Riot-RSO-PAS) -> bind -> session setup -> initial presence.
/// Mirrors ValorantXmppClient.login()'s token-auth path in
/// @windowsedd/valorant-api (roster/friend-request features are intentionally
/// not ported — ValoUtils only uses match/party MUC chat).
pub async fn login(
    access_token: &str,
    _entitlement_token: &str,
    puuid: &str,
    message_events: broadcast::Sender<ChatMessage>,
    generation: u64,
    presence_events: broadcast::Sender<PresenceSignal>,
) -> Result<LoginResult, String> {
    let pas_token = get_pas_token(access_token).await?;
    let claims = decode_jwt_payload(&pas_token)?;
    let affinity = claims
        .get("affinity")
        .and_then(|v| v.as_str())
        .ok_or("PAS token missing affinity claim")?;
    let region =
        region_by_lookup_name(affinity).ok_or_else(|| format!("InvalidRegion: {affinity}"))?;

    let stream = tls_connect(region).await?;
    let (mut read, mut write) = tokio::io::split(stream);

    let stream_decl = format!(
        r#"<?xml version="1.0"?><stream:stream to="{}.pvp.net" version="1.0" xmlns:stream="http://etherx.jabber.org/streams">"#,
        region.domain
    );
    write
        .write_all(stream_decl.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let first = read_once(&mut read).await?;
    if !first.contains("stream:features") {
        read_once(&mut read).await?;
    }

    let auth_stanza = format!(
        r#"<auth mechanism="X-Riot-RSO-PAS" xmlns="urn:ietf:params:xml:ns:xmpp-sasl"><rso_token>{}</rso_token><pas_token>{}</pas_token></auth>"#,
        escape_xml(access_token),
        escape_xml(&pas_token)
    );
    write
        .write_all(auth_stanza.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let auth_response = read_stanza(&mut read).await?;
    if !auth_response.contains("<success") {
        return Err("XMPP auth error".into());
    }

    write
        .write_all(stream_decl.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let second = read_once(&mut read).await?;
    if !second.contains("stream:features") {
        read_once(&mut read).await?;
    }

    write
        .write_all(br#"<iq id="_xmpp_bind1" type="set"><bind xmlns="urn:ietf:params:xml:ns:xmpp-bind"><puuid-mode enabled="true"/><resource>RC-VALORANT-NODE</resource></bind></iq>"#)
        .await
        .map_err(|e| e.to_string())?;
    let bind_response = read_stanza(&mut read).await?;
    let _jid = extract_text(&bind_response, "jid");

    write
        .write_all(br#"<iq id="set_rxep_1" type="set"><rxcep xmlns="urn:riotgames:rxep"><last-online-state enabled="true"/></rxcep></iq>"#)
        .await
        .map_err(|e| e.to_string())?;
    read_once(&mut read).await?;

    write
        .write_all(br#"<iq id="_xmpp_session1" type="set"><session xmlns="urn:ietf:params:xml:ns:xmpp-session"/></iq>"#)
        .await
        .map_err(|e| e.to_string())?;
    let session_response = read_stanza(&mut read).await?;
    let display_name = extract_tag(&session_response, "id").map(|id_tag| {
        (
            extract_attr(&id_tag, "name").unwrap_or_default(),
            extract_attr(&id_tag, "tagline").unwrap_or_default(),
        )
    });
    let own_display_name = display_name
        .as_ref()
        .map(|(name, tagline)| {
            if tagline.is_empty() {
                name.clone()
            } else {
                format!("{name}#{tagline}")
            }
        })
        .unwrap_or_default();

    let presence_stanza = build_presence_stanza();
    write
        .write_all(presence_stanza.as_bytes())
        .await
        .map_err(|e| e.to_string())?;

    write
        .write_all(br#"<iq type="get"><query xmlns="jabber:iq:riotgames:roster"/></iq>"#)
        .await
        .map_err(|e| e.to_string())?;

    let alive = Arc::new(AtomicBool::new(true));
    let messages = Arc::new(std::sync::Mutex::new(VecDeque::new()));
    let handle = Arc::new(XmppHandle {
        write: AsyncMutex::new(write),
        alive: alive.clone(),
        puuid: puuid.to_string(),
        messages: messages.clone(),
    });

    log::info!(
        "Direct XMPP connected (affinity={affinity}, domain={}.pvp.net, generation={generation})",
        region.domain
    );
    let write_for_presence = handle.clone();
    let own_puuid = puuid.to_string();
    let affinity_label = affinity.to_string();
    tokio::spawn(async move {
        run_background(
            read,
            alive,
            messages,
            message_events,
            presence_events,
            generation,
            own_puuid,
            own_display_name,
            write_for_presence,
            affinity_label,
        )
        .await
    });

    Ok(LoginResult {
        handle,
        display_name,
    })
}

fn extract_tag(stanza: &str, tag: &str) -> Option<String> {
    let open_start = stanza.find(&format!("<{tag} "))?;
    let end = stanza[open_start..].find(['>'])? + open_start + 1;
    Some(stanza[open_start..end].to_string())
}

fn build_presence_stanza() -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!(
        r#"<presence id="presence_1"><show>chat</show><status/><games><keystone><st>chat</st><s.t>{ts}</s.t><m/><s.p>keystone</s.p></keystone></games></presence>"#
    )
}

/// Background read loop + presence keep-alive, mirroring `_mainLoop()`. Only
/// dispatches `groupchat` message stanzas into the shared buffer (capped at
/// 200) — ValoUtils doesn't use presence/roster/friend events.
#[expect(
    clippy::too_many_arguments,
    reason = "connection setup takes independent session values; a parameter struct would only rename them"
)]
async fn run_background(
    mut read: ReadHalf<Stream>,
    alive: Arc<AtomicBool>,
    messages: Arc<std::sync::Mutex<VecDeque<ChatMessage>>>,
    message_events: broadcast::Sender<ChatMessage>,
    presence_events: broadcast::Sender<PresenceSignal>,
    generation: u64,
    own_puuid: String,
    own_display_name: String,
    handle: Arc<XmppHandle>,
    affinity: String,
) {
    let started_at = std::time::Instant::now();
    let mut presence_interval = tokio::time::interval(std::time::Duration::from_secs(120));
    presence_interval.tick().await; // first tick fires immediately; skip it, we already sent initial presence

    let reason = loop {
        tokio::select! {
            _ = presence_interval.tick() => {
                let stanza = build_presence_stanza();
                if let Err(error) = handle.send_raw(&stanza).await {
                    break format!("keep-alive send failed: {error}");
                }
            }
            result = read_stanza(&mut read) => {
                match result {
                    Ok(stanza) => handle_incoming_stanza(
                        &stanza,
                        &messages,
                        &message_events,
                        &presence_events,
                        generation,
                        &own_puuid,
                        &own_display_name,
                    ),
                    Err(error) => break format!("read ended: {error}"),
                }
            }
        }
    };
    log::info!(
        "Direct XMPP disconnected (affinity={affinity}, generation={generation}, duration={}s): {reason}",
        started_at.elapsed().as_secs()
    );
    let _ = presence_events.send(PresenceSignal::Disconnected { generation });
    alive.store(false, Ordering::SeqCst);
}

fn handle_incoming_stanza(
    stanza: &str,
    messages: &Arc<std::sync::Mutex<VecDeque<ChatMessage>>>,
    message_events: &broadcast::Sender<ChatMessage>,
    presence_events: &broadcast::Sender<PresenceSignal>,
    generation: u64,
    own_puuid: &str,
    own_display_name: &str,
) {
    for event in parse_presence_signals(stanza, generation) {
        let _ = presence_events.send(event);
    }
    for message_tag in split_top_level_tags(stanza, "message") {
        if extract_attr(&message_tag, "type").as_deref() != Some("groupchat") {
            continue;
        }
        let from = extract_attr(&message_tag, "from").unwrap_or_default();
        let (room, sender_nick) = match from.split_once('/') {
            Some((room, resource)) => (room.to_string(), resource.to_string()),
            None => (from.clone(), String::new()),
        };
        let body = extract_text(&message_tag, "body").unwrap_or_default();
        let id = extract_attr(&message_tag, "id")
            .unwrap_or_else(|| format!("{room}:{sender_nick}:{}", epoch_secs()));

        let scope = if room.to_lowercase().contains("ares-parties") {
            "party"
        } else {
            "match"
        };
        let is_self = sender_nick == own_puuid;
        let message = ChatMessage {
            owner_puuid: own_puuid.to_string(),
            id,
            conversation_id: room,
            sender: sender_nick.clone(),
            sender_name: if is_self && !own_display_name.is_empty() {
                own_display_name.to_string()
            } else {
                sender_nick
            },
            body,
            timestamp: iso8601_now(),
            msg_type: "groupchat".into(),
            scope: scope.into(),
            is_self,
            round: ChatRound::current(),
        };
        {
            let mut buffer = messages.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if buffer.iter().any(|item| item.id == message.id) {
                continue;
            }
            buffer.push_back(message.clone());
            while buffer.len() > MAX_BUFFERED_MESSAGES {
                buffer.pop_front();
            }
        }
        let _ = message_events.send(message);
    }
}

/// Finds each complete top-level `<tag ...>...</tag>` (or self-closed
/// `<tag .../>`) occurrence of `tag` within `xml`, without needing a full
/// generic XML parser — the incoming stanzas we care about are flat.
fn split_top_level_tags(xml: &str, tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut search_from = 0;
    let open_needle = format!("<{tag}");
    while let Some(rel_start) = xml[search_from..].find(&open_needle) {
        let start = search_from + rel_start;
        let Some(rel_tag_end) = xml[start..].find('>') else {
            break;
        };
        let tag_end = start + rel_tag_end + 1;
        if xml[start..tag_end].ends_with("/>") {
            out.push(xml[start..tag_end].to_string());
            search_from = tag_end;
            continue;
        }
        let close_needle = format!("</{tag}>");
        let Some(rel_close) = xml[tag_end..].find(&close_needle) else {
            break;
        };
        let close_end = tag_end + rel_close + close_needle.len();
        out.push(xml[start..close_end].to_string());
        search_from = close_end;
    }
    out
}

fn iso8601_now() -> String {
    let secs = epoch_secs() as i64;
    let (y, m, d, h, mi, s) = crate::util_time::civil_from_unix_secs(secs);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muc_join_requests_the_latest_hundred_messages() {
        let stanza = muc_join_stanza("room@ares-coregame.ap", "self", Some("token"));

        assert!(stanza.contains(r#"<history maxstanzas="100"/>"#));
        assert!(stanza.contains(r#"<token xmlns="urn:riotgames:match:token">token</token>"#));
    }

    #[test]
    fn groupchat_stanza_is_buffered_and_published_once() {
        let messages = Arc::new(std::sync::Mutex::new(VecDeque::new()));
        let (events, mut receiver) = tokio::sync::broadcast::channel(8);
        let (presence_events, _) = tokio::sync::broadcast::channel(8);
        let stanza = r#"<message from="room@ares-parties.ap/friend" id="m-1" type="groupchat"><body>hello</body></message>"#;

        handle_incoming_stanza(
            stanza,
            &messages,
            &events,
            &presence_events,
            1,
            "self",
            "Self#NA1",
        );
        handle_incoming_stanza(
            stanza,
            &messages,
            &events,
            &presence_events,
            1,
            "self",
            "Self#NA1",
        );

        assert_eq!(messages.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len(), 1);
        let published = receiver.try_recv().unwrap();
        assert_eq!(published.id, "m-1");
        assert_eq!(published.owner_puuid, "self");
        assert_eq!(published.sender, "friend");
        assert!(serde_json::to_value(&published)
            .unwrap()
            .get("owner_puuid")
            .is_none());
        assert_eq!(published.conversation_id, "room@ares-parties.ap");
        assert_eq!(published.scope, "party");
        assert!(matches!(
            receiver.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
    }

    #[test]
    fn own_groupchat_echo_is_identified_before_publish() {
        let messages = Arc::new(std::sync::Mutex::new(VecDeque::new()));
        let (events, mut receiver) = tokio::sync::broadcast::channel(8);
        let (presence_events, _) = tokio::sync::broadcast::channel(8);
        let stanza = r#"<message from="game-blue@ares-coregame.ap/self" id="m-2" type="groupchat"><body>rotate</body></message>"#;

        handle_incoming_stanza(
            stanza,
            &messages,
            &events,
            &presence_events,
            1,
            "self",
            "Player#1234",
        );

        let published = receiver.try_recv().unwrap();
        assert!(published.is_self);
        assert_eq!(published.owner_puuid, "self");
        assert_eq!(published.sender_name, "Player#1234");
        assert_eq!(published.scope, "match");
    }

    #[test]
    fn incoming_presence_is_published_without_affecting_group_messages() {
        let messages = Arc::new(std::sync::Mutex::new(VecDeque::new()));
        let (message_events, _) = tokio::sync::broadcast::channel(8);
        let (presence_events, mut presence_receiver) = tokio::sync::broadcast::channel(8);
        let stanza = r#"<presence from="friend@jp1.pvp.net/RC-1"><show>chat</show><games><keystone><st>chat</st></keystone></games></presence>"#;

        handle_incoming_stanza(
            stanza,
            &messages,
            &message_events,
            &presence_events,
            5,
            "self",
            "Self#1",
        );

        assert!(matches!(
            presence_receiver.try_recv().unwrap(),
            crate::xmpp::presence::PresenceSignal::Available { generation: 5, .. }
        ));
        assert!(messages.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_empty());
    }
}

#[cfg(test)]
mod chat_round_tests {
    use super::ChatRound;
    use crate::riot::chat_lifecycle::PresenceMatchState;

    fn state(loop_state: &str, ally: Option<u32>, enemy: Option<u32>) -> PresenceMatchState {
        PresenceMatchState {
            session_loop_state: Some(loop_state.into()),
            queue_id: None,
            ally_score: ally,
            enemy_score: enemy,
        }
    }

    #[test]
    fn in_game_round_is_the_next_round_after_the_score() {
        let round = ChatRound::from_presence(&state("INGAME", Some(3), Some(1))).unwrap();
        assert_eq!(round.phase, "ingame");
        assert_eq!(round.round, Some(5));
    }

    #[test]
    fn agent_select_has_no_round_and_menus_has_no_stamp() {
        let round = ChatRound::from_presence(&state("PREGAME", Some(0), Some(0))).unwrap();
        assert_eq!(
            (round.phase, round.round, round.ally_score),
            ("pregame", None, None)
        );
        assert_eq!(ChatRound::from_presence(&state("MENUS", None, None)), None);
    }

    #[test]
    fn order_chat_addrs_prefers_ipv4_first_and_interleaves_ipv6() {
        use std::net::SocketAddr;
        let addrs: Vec<SocketAddr> = [
            "[2606:4700:90::1]:5223",
            "[2606:4700:90::2]:5223",
            "172.65.217.212:5223",
            "172.65.217.213:5223",
        ]
        .into_iter()
        .map(|s| s.parse().unwrap())
        .collect();
        let ordered = super::order_chat_addrs(addrs);
        assert_eq!(
            ordered.iter().map(ToString::to_string).collect::<Vec<_>>(),
            vec![
                "172.65.217.212:5223",
                "[2606:4700:90::1]:5223",
                "172.65.217.213:5223",
                "[2606:4700:90::2]:5223",
            ]
        );
    }

    #[tokio::test]
    async fn connect_addrs_falls_back_when_first_candidate_fails() {
        let dead = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = dead.local_addr().unwrap();
        drop(dead);

        let live = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let live_addr = live.local_addr().unwrap();

        let stream = super::connect_addrs(
            vec![dead_addr, live_addr],
            std::time::Duration::from_millis(20),
            std::time::Duration::from_secs(3),
        )
        .await
        .unwrap();
        assert_eq!(stream.peer_addr().unwrap(), live_addr);
    }
}
