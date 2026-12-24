pub mod prompts;
pub mod providers;
use serde_json::Value;
use std::{
    sync::{OnceLock, RwLock},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiProviderKind {
    Anthropic,
    OpenAi,
    Gemini,
    Compatible,
}
impl AiProviderKind {
    pub fn id(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
            Self::Gemini => "gemini",
            Self::Compatible => "compatible",
        }
    }
    pub fn default_model(self) -> &'static str {
        match self {
            Self::Anthropic => "claude-sonnet-5-5",
            Self::OpenAi => "gpt-5-mini",
            Self::Gemini => "gemini-2.5-flash",
            Self::Compatible => "",
        }
    }
}
/// How hard a reasoning model should think, as picked in Settings → AI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReasoningEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}
impl ReasoningEffort {
    /// The name every provider uses for this level.
    pub fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
        }
    }
    /// A saved level, when `kind` has it at all. Each model supports only some of
    /// them; see [`complete_with_config`] for the ones it turns down.
    fn parse(kind: AiProviderKind, value: &str) -> Option<Self> {
        let levels: &[Self] = match kind {
            AiProviderKind::Anthropic => &[Self::Low, Self::Medium, Self::High, Self::XHigh, Self::Max],
            AiProviderKind::OpenAi => {
                &[Self::None, Self::Minimal, Self::Low, Self::Medium, Self::High, Self::XHigh]
            }
            AiProviderKind::Gemini => &[Self::Minimal, Self::Low, Self::Medium, Self::High, Self::XHigh],
            AiProviderKind::Compatible => {
                &[Self::None, Self::Minimal, Self::Low, Self::Medium, Self::High, Self::XHigh, Self::Max]
            }
        };
        levels.iter().copied().find(|level| level.id() == value)
    }
    /// Output tokens added for thinking, which providers count against the reply limit.
    fn headroom(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Minimal => 1_024,
            Self::Low => 4_096,
            Self::Medium => 8_192,
            Self::High => 16_384,
            Self::XHigh | Self::Max => 32_000,
        }
    }
    /// Deeper thinking takes longer than [`REQUEST_TIMEOUT`] allows.
    fn min_timeout(self) -> Duration {
        match self {
            Self::High => Duration::from_secs(120),
            Self::XHigh | Self::Max => Duration::from_secs(180),
            _ => Duration::ZERO,
        }
    }
}

/// What a completion is for, so Settings can give each its own effort.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiFeature {
    /// Test connection and the crosshair generator.
    General,
    Translation,
    /// `.ai`, `.ask` and AI blocks in bot messages.
    Bot,
    /// Chat summaries and match analysis.
    Summary,
}

/// One feature's effort: the provider's main setting unless it has its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EffortOverride {
    #[default]
    Inherit,
    Auto,
    Level(ReasoningEffort),
}
impl EffortOverride {
    fn parse(kind: AiProviderKind, value: &str) -> Self {
        match value {
            "auto" => Self::Auto,
            value => ReasoningEffort::parse(kind, value).map_or(Self::Inherit, Self::Level),
        }
    }
    fn or(self, main: Option<ReasoningEffort>) -> Option<ReasoningEffort> {
        match self {
            Self::Inherit => main,
            Self::Auto => None,
            Self::Level(effort) => Some(effort),
        }
    }
}

/// Sent with every AI request; some gateways turn away clients without one.
const USER_AGENT: &str = concat!("ValoUtils/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Default)]
pub struct AiConfig {
    pub provider: Option<AiProviderKind>,
    pub api_key: String,
    pub model: String,
    pub base_url: String,
    /// `None` leaves the model at its own default.
    pub effort: Option<ReasoningEffort>,
    pub translation_effort: EffortOverride,
    pub bot_effort: EffortOverride,
    pub summary_effort: EffortOverride,
    /// Replaces [`USER_AGENT`] on compatible endpoints; empty keeps it.
    pub user_agent: String,
}
impl AiConfig {
    pub(crate) fn parse(provider: &Value, providers: &Value) -> Self {
        let kind = match provider.as_str() {
            Some("anthropic") => AiProviderKind::Anthropic,
            Some("openai") => AiProviderKind::OpenAi,
            Some("gemini") => AiProviderKind::Gemini,
            Some("compatible") => AiProviderKind::Compatible,
            _ => return Self::default(),
        };
        let settings = &providers[kind.id()];
        let text = |key: &str| {
            settings[key]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        let feature_effort = |feature: &str| {
            EffortOverride::parse(kind, settings["featureEfforts"][feature].as_str().unwrap_or_default())
        };
        let model = text("model");
        Self {
            provider: Some(kind),
            api_key: text("apiKey"),
            model: if model.is_empty() {
                kind.default_model().into()
            } else {
                model
            },
            base_url: text("baseUrl"),
            effort: ReasoningEffort::parse(kind, &text("reasoningEffort")),
            translation_effort: feature_effort("translation"),
            bot_effort: feature_effort("bot"),
            summary_effort: feature_effort("summary"),
            user_agent: if kind == AiProviderKind::Compatible {
                // Anything else can't be sent in a header and would fail every request.
                text("userAgent").chars().filter(|c| matches!(c, ' '..='~')).collect()
            } else {
                String::new()
            },
        }
    }
    pub fn effort_for(&self, feature: AiFeature) -> Option<ReasoningEffort> {
        match feature {
            AiFeature::General => self.effort,
            AiFeature::Translation => self.translation_effort.or(self.effort),
            AiFeature::Bot => self.bot_effort.or(self.effort),
            AiFeature::Summary => self.summary_effort.or(self.effort),
        }
    }
    /// The same settings with another main effort.
    pub fn with_effort(&self, effort: Option<ReasoningEffort>) -> Self {
        Self { effort, ..self.clone() }
    }
    /// Every level in use besides the main one, once each.
    pub fn other_efforts(&self) -> Vec<ReasoningEffort> {
        let mut levels = Vec::new();
        for feature in [AiFeature::Translation, AiFeature::Bot, AiFeature::Summary] {
            if let Some(effort) = self.effort_for(feature) {
                if Some(effort) != self.effort && !levels.contains(&effort) {
                    levels.push(effort);
                }
            }
        }
        levels
    }
    pub fn is_configured(&self) -> bool {
        match self.provider {
            None => false,
            Some(AiProviderKind::Compatible) => !self.model.is_empty() && !self.base_url.is_empty(),
            Some(_) => !self.api_key.is_empty(),
        }
    }
}
fn config_lock() -> &'static RwLock<AiConfig> {
    static CONFIG: OnceLock<RwLock<AiConfig>> = OnceLock::new();
    CONFIG.get_or_init(|| RwLock::new(AiConfig::default()))
}
pub fn set_config(provider: &Value, providers: &Value) {
    *config_lock().write().unwrap_or_else(|e| e.into_inner()) =
        AiConfig::parse(provider, providers);
}
pub fn config() -> AiConfig {
    config_lock()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}
pub fn is_configured() -> bool {
    config().is_configured()
}
/// Per-request cap for interactive AI calls. Self-hosted and reasoning models
/// routinely take 30s+ even for one short line.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

pub struct AiRequest<'a> {
    pub feature: AiFeature,
    pub system: &'a str,
    pub prompt: &'a str,
    pub max_tokens: u32,
    pub timeout: Duration,
}
#[derive(Debug, thiserror::Error)]
pub enum AiError {
    #[error("AI provider is not configured. Set one up in Settings → AI.")]
    NotConfigured,
    #[error("AI authentication failed: {0}")]
    Auth(String),
    #[error("AI provider rate limit reached.")]
    RateLimited,
    #[error("AI request timed out.")]
    Timeout,
    #[error("Use HTTPS, or HTTP on localhost, for the AI base URL.")]
    InvalidBaseUrl,
    #[error("AI provider unavailable: {0}")]
    Unavailable(String),
    /// The provider refused the request itself (HTTP 400 or 422).
    #[error("AI provider rejected the request: {0}")]
    Rejected(String),
    #[error("AI provider returned no text.")]
    EmptyResponse,
}
impl AiError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotConfigured => "notConfigured",
            Self::Auth(_) => "auth",
            Self::RateLimited => "rateLimited",
            Self::Timeout => "timeout",
            Self::InvalidBaseUrl => "invalidBaseUrl",
            Self::Unavailable(_) | Self::Rejected(_) => "unavailable",
            Self::EmptyResponse => "emptyResponse",
        }
    }
}
pub async fn complete(req: AiRequest<'_>) -> Result<String, AiError> {
    complete_with_config(&config(), req).await
}
pub async fn complete_with_config(cfg: &AiConfig, req: AiRequest<'_>) -> Result<String, AiError> {
    complete_reporting_effort(cfg, &req).await.map(|(text, _)| text)
}

/// The reply, and whether the chosen reasoning effort was used. Levels differ per
/// model and providers don't list them, so a request refused with an effort set is
/// sent once more without it rather than failing every AI feature.
pub async fn complete_reporting_effort(
    cfg: &AiConfig,
    req: &AiRequest<'_>,
) -> Result<(String, bool), AiError> {
    let cfg = &cfg.with_effort(cfg.effort_for(req.feature));
    match (send(cfg, req).await, cfg.effort) {
        (Err(AiError::Rejected(reason)), Some(effort)) => {
            log::warn!("ai: {} refused with reasoning effort {}, retrying without it: {reason}", cfg.model, effort.id());
            send(&cfg.with_effort(None), req).await.map(|text| (text, false))
        }
        (result, _) => result.map(|text| (text, true)),
    }
}

async fn send(cfg: &AiConfig, req: &AiRequest<'_>) -> Result<String, AiError> {
    if !cfg.is_configured() {
        return Err(AiError::NotConfigured);
    }
    let (url, body) = providers::build_request(cfg, req)?;
    let timeout = req.timeout.max(cfg.effort.map_or(Duration::ZERO, ReasoningEffort::min_timeout));
    let body = request_json(cfg, http_client()?.post(url).timeout(timeout).json(&body)).await?;
    providers::extract_text(cfg.provider.ok_or(AiError::NotConfigured)?, &body)
}

/// The shared AI client, built on first use. A build failure (the TLS backend
/// failing to load) is reported to the caller rather than crashing the app.
fn http_client() -> Result<&'static reqwest::Client, AiError> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| AiError::Unavailable(format!("could not create the HTTP client: {error}")))?;
    Ok(CLIENT.get_or_init(|| client))
}

async fn request_json(
    cfg: &AiConfig,
    mut request: reqwest::RequestBuilder,
) -> Result<Value, AiError> {
    match cfg.provider.ok_or(AiError::NotConfigured)? {
        AiProviderKind::Anthropic => {
            request = request
                .header("x-api-key", &cfg.api_key)
                .header("anthropic-version", "2023-06-01")
        }
        AiProviderKind::Gemini => request = request.header("x-goog-api-key", &cfg.api_key),
        _ if !cfg.api_key.is_empty() => request = request.bearer_auth(&cfg.api_key),
        _ => {}
    }
    if !cfg.user_agent.is_empty() {
        request = request.header(reqwest::header::USER_AGENT, &cfg.user_agent);
    }
    let response = request.send().await.map_err(|e| {
        if e.is_timeout() {
            AiError::Timeout
        } else {
            AiError::Unavailable("Request failed".into())
        }
    })?;
    let status = response.status();
    let body = response.json::<Value>().await.map_err(|e| {
        if e.is_timeout() {
            AiError::Timeout
        } else {
            AiError::Unavailable("Invalid response".into())
        }
    });
    if !status.is_success() {
        return Err(providers::status_error(
            status.as_u16(),
            &body.unwrap_or(Value::Null),
        ));
    }
    body
}

pub async fn list_models(cfg: &AiConfig) -> Result<Vec<providers::AiModel>, AiError> {
    tokio::time::timeout(Duration::from_secs(20), async {
        let mut models = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = std::collections::HashSet::new();
        loop {
            let url = providers::model_list_url(cfg, cursor.as_deref())?;
            let body =
                request_json(cfg, http_client()?.get(url).timeout(Duration::from_secs(20))).await?;
            let (page, next) = providers::parse_models_page(cfg.provider.ok_or(AiError::NotConfigured)?, &body)?;
            models.extend(page);
            let Some(next) = next else {
                break;
            };
            if !seen_cursors.insert(next.clone()) {
                return Err(AiError::Unavailable(
                    "Repeated model pagination cursor".into(),
                ));
            }
            cursor = Some(next);
        }
        models.sort_by(|a, b| a.id.cmp(&b.id));
        models.dedup_by(|a, b| a.id == b.id);
        Ok(models)
    })
    .await
    .map_err(|_| AiError::Timeout)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn lists_local_models_without_a_selected_model_or_api_key() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut request = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                request.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            assert!(request.starts_with("GET /v1/models HTTP/1.1"));
            assert!(!request.to_lowercase().contains("authorization:"));
            assert!(request.contains(&format!("user-agent: {USER_AGENT}\r\n")));
            let body = r#"{"data":[{"id":"z-model"},{"id":"a-model"},{"id":"z-model"}]}"#;
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            reader
                .into_inner()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        });
        let cfg = AiConfig {
            provider: Some(AiProviderKind::Compatible),
            api_key: String::new(),
            model: String::new(),
            base_url: format!("http://{address}/v1"),
            ..AiConfig::default()
        };
        let models = list_models(&cfg).await.unwrap();
        server.await.unwrap();
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["a-model", "z-model"]
        );
    }
    /// Answers each request in turn with (status, body) and returns the raw requests.
    async fn serve(replies: Vec<(&'static str, &'static str)>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (status, body) in replies {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = String::new();
                let mut buffer = [0; 4096];
                loop {
                    let read = stream.read(&mut buffer).await.unwrap();
                    request.push_str(&String::from_utf8_lossy(&buffer[..read]));
                    let Some((head, sent)) = request.split_once("\r\n\r\n") else { continue };
                    let length = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "))
                        .map_or(0, |value| value.parse::<usize>().unwrap());
                    if sent.len() >= length {
                        break;
                    }
                }
                let response = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                stream.write_all(response.as_bytes()).await.unwrap();
                requests.push(request);
            }
            requests
        });
        (base_url, server)
    }
    fn compatible(base_url: &str, effort: &str) -> AiConfig {
        AiConfig::parse(
            &json!("compatible"),
            &json!({"compatible":{"model":"m","baseUrl":base_url,"reasoningEffort":effort,"userAgent":" My\r\nAgent/1 "}}),
        )
    }
    const SHORT: AiRequest<'static> =
        AiRequest { feature: AiFeature::General, system: "s", prompt: "p", max_tokens: 16, timeout: Duration::from_secs(5) };

    #[tokio::test]
    async fn a_refused_effort_is_retried_once_without_it() {
        let (url, server) = serve(vec![
            ("400 Bad Request", r#"{"error":{"message":"Unsupported value: 'reasoning_effort'"}}"#),
            ("200 OK", r#"{"choices":[{"message":{"content":"OK"}}]}"#),
        ])
        .await;
        let reply = complete_reporting_effort(&compatible(&url, "high"), &SHORT).await.unwrap();
        assert_eq!(reply, ("OK".to_string(), false));
        let requests = server.await.unwrap();
        assert!(requests[0].contains(r#""reasoning_effort":"high""#));
        assert!(!requests[1].contains("reasoning_effort"));
        assert!(requests.iter().all(|request| request.contains("user-agent: MyAgent/1\r\n")));
    }

    #[tokio::test]
    async fn other_failures_and_requests_without_an_effort_are_not_retried() {
        let (url, server) = serve(vec![("400 Bad Request", "{}"), ("503 Service Unavailable", "{}")]).await;
        assert!(matches!(complete_reporting_effort(&compatible(&url, ""), &SHORT).await, Err(AiError::Rejected(_))));
        assert!(matches!(complete_reporting_effort(&compatible(&url, "low"), &SHORT).await, Err(AiError::Unavailable(_))));
        assert_eq!(server.await.unwrap().len(), 2);
    }

    #[test]
    fn effort_and_user_agent_only_apply_where_the_provider_has_them() {
        let parse = |provider: &str, effort: &str| {
            AiConfig::parse(&json!(provider), &json!({provider:{"apiKey":"k","reasoningEffort":effort,"userAgent":"x"}}))
        };
        assert_eq!(parse("anthropic", "max").effort, Some(ReasoningEffort::Max));
        assert_eq!(parse("anthropic", "minimal").effort, None);
        assert_eq!(parse("openai", "none").effort, Some(ReasoningEffort::None));
        assert_eq!(parse("openai", "max").effort, None);
        assert_eq!(parse("gemini", "minimal").effort, Some(ReasoningEffort::Minimal));
        assert_eq!(parse("compatible", "garbage").effort, None);
        assert_eq!(parse("openai", "").user_agent, "");
        assert_eq!(parse("compatible", "").user_agent, "x");
    }

    #[test]
    fn each_feature_uses_its_own_effort_or_the_main_one() {
        let cfg = AiConfig::parse(
            &json!("anthropic"),
            &json!({"anthropic":{"apiKey":"k","reasoningEffort":"medium","featureEfforts":{"translation":"auto","summary":"high","bot":"minimal"}}}),
        );
        assert_eq!(cfg.effort_for(AiFeature::General), Some(ReasoningEffort::Medium));
        assert_eq!(cfg.effort_for(AiFeature::Translation), None);
        assert_eq!(cfg.effort_for(AiFeature::Summary), Some(ReasoningEffort::High));
        // Anthropic has no "minimal", so bot messages fall back to the main setting.
        assert_eq!(cfg.effort_for(AiFeature::Bot), Some(ReasoningEffort::Medium));
        assert_eq!(cfg.other_efforts(), vec![ReasoningEffort::High]);
    }

    #[test]
    fn garbage_config_is_disabled_and_provider_settings_are_selected() {
        for provider in [json!(null), json!(false), json!("unknown"), json!({})] {
            assert!(AiConfig::parse(&provider, &json!({})).provider.is_none());
        }
        let cfg = AiConfig::parse(
            &json!("openai"),
            &json!({"openai":{"apiKey":" key ","model":""}}),
        );
        assert_eq!(cfg.model, "gpt-5-mini");
        assert_eq!(cfg.api_key, "key");
        assert!(!AiConfig::parse(&json!("compatible"), &json!({})).is_configured());
    }
}
