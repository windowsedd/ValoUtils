//! Relaunching the Riot Client against the local client-config server.
//!
//! `--client-config-url` is only read at process start, so a client that is
//! already running cannot be repointed — it has to be closed first. Launching
//! the exe while one is alive just focuses the existing window and silently
//! drops the flags, which looks like the feature doing nothing.

use crate::riot::client::RiotState;
use crate::riot::error::RiotError;
use crate::store::ConfigStore;
use crate::{client_config, presence_proxy};
use serde::Serialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use tokio::io::AsyncWriteExt;

const INSTALLS_JSON: &str = r"C:\ProgramData\Riot Games\RiotClientInstalls.json";
const FALLBACK_EXE: &str = r"C:\Riot Games\Riot Client\RiotClientServices.exe";

fn launch_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Resolves RiotClientServices.exe from Riot's own install manifest, falling
/// back to the default location. Riot writes forward slashes in this file;
/// `PathBuf` handles them fine on Windows.
fn riot_client_exe() -> Result<PathBuf, String> {
    let manifest = std::fs::read_to_string(INSTALLS_JSON)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());

    if let Some(manifest) = manifest {
        for key in ["rc_live", "rc_default"] {
            if let Some(path) = manifest.get(key).and_then(|v| v.as_str()) {
                let candidate = PathBuf::from(path);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }

    let fallback = PathBuf::from(FALLBACK_EXE);
    if fallback.is_file() {
        return Ok(fallback);
    }
    Err("Could not find RiotClientServices.exe. Is the Riot Client installed?".into())
}

/// True if any Riot Client process is alive. Uses `tasklist` rather than a
/// Windows API crate to avoid pulling in a dependency for one check.
const RIOT_CLIENT_IMAGE: &str = "riotclientservices.exe";
/// The game itself; the Riot Client alone doesn't mean anyone is playing.
const VALORANT_IMAGE: &str = "valorant-win64-shipping.exe";
/// The game's launcher stub, which runs before the shipping process appears.
const VALORANT_LAUNCHER_IMAGE: &str = "valorant.exe";

/// Every running process's image name, lowercased, from one `tasklist` call.
fn running_images() -> String {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    #[cfg(windows)]
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let mut command = Command::new("tasklist");
    command.args(["/NH", "/FO", "CSV"]);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);

    command
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).to_ascii_lowercase())
        .unwrap_or_default()
}

/// Whether `image` (lowercase) appears as a process name in `tasklist` CSV.
fn image_listed(images: &str, image: &str) -> bool {
    images.contains(&format!("\"{image}\""))
}

fn riot_client_running() -> bool {
    image_listed(&running_images(), RIOT_CLIENT_IMAGE)
}

pub(crate) fn valorant_running() -> bool {
    image_listed(&running_images(), VALORANT_IMAGE)
}

/// [`running_images`] off the async runtime: `tasklist` is a child process
/// that takes 50–150 ms, which would otherwise hold a Tokio worker.
async fn running_images_async() -> String {
    tauri::async_runtime::spawn_blocking(running_images)
        .await
        .unwrap_or_default()
}

/// [`valorant_running`] for async callers.
pub(crate) async fn valorant_running_async() -> bool {
    image_listed(&running_images_async().await, VALORANT_IMAGE)
}

fn parse_launch_target(args: &[Value]) -> (String, String) {
    let value = |index: usize, fallback: &str| {
        args.get(index)
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(fallback)
            .to_string()
    };
    (value(0, "valorant"), value(1, "live"))
}

/// Splits the Settings → Launch arguments text like a command line:
/// whitespace separates arguments and double quotes keep spaces inside one.
pub(crate) fn split_launch_args(text: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    for ch in text.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            ch if ch.is_whitespace() && !quoted => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            ch => {
                current.push(ch);
                started = true;
            }
        }
    }
    if started {
        args.push(current);
    }
    args
}

/// The user's extra launch arguments (`riotLaunchArgs`).
fn configured_extra_args(config: &ConfigStore) -> Vec<String> {
    config
        .get("riotLaunchArgs")
        .and_then(|value| value.as_str().map(split_launch_args))
        .unwrap_or_default()
}

/// The product and patchline a launch really asks for, after Launch arguments
/// had their say (`--launch-patchline=pbe` replaces "live").
fn effective_target(args: &[String]) -> (String, String) {
    let value = |flag: &str, fallback: &str| {
        args.iter()
            .rev()
            .find_map(|arg| arg.strip_prefix(flag))
            .filter(|value| !value.is_empty())
            .unwrap_or(fallback)
            .to_string()
    };
    (value("--launch-product=", "valorant"), value("--launch-patchline=", "live"))
}

/// How long a launch is looked after; signing in can take a while.
const LAUNCH_WATCH: Duration = Duration::from_secs(180);
const LAUNCH_POLL: Duration = Duration::from_secs(3);
/// After sign-in, how long the Riot Client gets to start the game by itself
/// before ValoUtils presses Play. The launcher stub counts as started, so a
/// game that is on its way is never pressed again.
const SELF_START_GRACE: Duration = Duration::from_secs(12);
/// After pressing Play, how long until it is pressed once more.
const PLAY_RETRY_AFTER: Duration = Duration::from_secs(25);

/// Bumped by every new watch and by [`cancel_game_watch`]; a watch whose
/// generation is no longer current stops without starting anything.
static WATCH_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Whether the game is on its way: its launcher stub (`VALORANT.exe`) or the
/// game itself is running. Only processes count: the Riot Client can list a
/// VALORANT session as soon as you sign in, before anything launches, and
/// trusting that kept the fallback from ever pressing Play.
async fn game_starting() -> bool {
    let images = running_images_async().await;
    image_listed(&images, VALORANT_IMAGE) || image_listed(&images, VALORANT_LAUNCHER_IMAGE)
}

/// Stops any pending [`watch_game_start`], so a game launch asked for earlier
/// can't fire into a client that was since closed or opened on its own.
fn cancel_game_watch() {
    WATCH_GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// The Riot Client only sometimes acts on `--launch-product`; after a sign-in
/// it often stops on the game's Play page. Once the client is signed in and
/// has had a moment to start the game itself, ask its local API to launch it
/// (what the Play button does). Stops as soon as the game process appears.
fn watch_game_start(app: AppHandle, product: String, patchline: String) {
    let generation = WATCH_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let current = move || WATCH_GENERATION.load(Ordering::SeqCst) == generation;
    tauri::async_runtime::spawn(async move {
        let started = Instant::now();
        let mut signed_in_at: Option<Instant> = None;
        let mut presses: Vec<Instant> = Vec::new();
        log::info!("launch: waiting for the Riot Client to sign in and start {product}");
        while started.elapsed() < LAUNCH_WATCH {
            tokio::time::sleep(LAUNCH_POLL).await;
            if !current() {
                log::info!("launch: dropped the pending {product} start");
                return;
            }
            if game_starting().await {
                log::info!(
                    "launch: {product} started{}",
                    if presses.is_empty() { " by the Riot Client" } else { " after ValoUtils pressed Play" }
                );
                return;
            }
            let riot = app.state::<RiotState>();
            let Some(signed_in) = signed_in_at else {
                if crate::riot::client::get_tokens(&riot, true).await.is_ok() {
                    log::info!("launch: Riot Client signed in; giving it {} s to start {product}", SELF_START_GRACE.as_secs());
                    signed_in_at = Some(Instant::now());
                }
                continue;
            };
            // Press Play after the grace period, and once more if the game
            // still hasn't appeared well after that first press.
            let due = match presses.last() {
                None => signed_in.elapsed() >= SELF_START_GRACE,
                Some(last) => presses.len() < 2 && last.elapsed() >= PLAY_RETRY_AFTER,
            };
            if !due || !current() {
                continue;
            }
            let path = format!("/product-launcher/v1/products/{product}/patchlines/{patchline}");
            match crate::riot::client::send_internal_request(&riot, &path, reqwest::Method::POST, None).await {
                Ok(_) => log::info!("launch: pressed Play for {product} ({patchline}), attempt {}", presses.len() + 1),
                Err(RiotError::Timeout) => log::info!("launch: pressed Play for {product} ({patchline}); the Riot Client hasn't answered yet"),
                Err(error) => log::warn!("launch: Riot Client did not start {product} ({patchline}): {error}"),
            }
            presses.push(Instant::now());
        }
        log::warn!("launch: {product} did not start within {} s", LAUNCH_WATCH.as_secs());
    });
}

/// Starts the game from a Riot Client that is already open, through its local
/// API (what its Play button does), rather than refusing and making the player
/// restart it. Signed in, the game starts now; otherwise once sign-in finishes.
/// `relayActive` says whether that client is connected through the XMPP relay,
/// which chat, presence and the bot need; a client opened without ValoUtils
/// still starts the game, and Restart through relay can add the relay later.
async fn launch_in_running_client(
    app: &AppHandle,
    product: String,
    patchline: String,
) -> Result<Value, String> {
    if valorant_running_async().await {
        return Err("VALORANT is already running.".into());
    }
    let riot = app.state::<RiotState>();
    let signed_in = crate::riot::client::get_tokens(&riot, true).await.is_ok();
    if signed_in {
        let path = format!("/product-launcher/v1/products/{product}/patchlines/{patchline}");
        match crate::riot::client::send_internal_request(&riot, &path, reqwest::Method::POST, None).await {
            Ok(_) => log::info!("launch: asked the open Riot Client to start {product} ({patchline})"),
            // It often answers only once the game is up, later than we wait. Not a
            // failure: watch for the game, and press Play again if it never comes.
            Err(RiotError::Timeout) => {
                log::info!("launch: the open Riot Client hasn't answered yet; watching for {product}");
                watch_game_start(app.clone(), product.clone(), patchline.clone());
            }
            Err(error) => return Err(format!("The Riot Client did not start {product}: {error}")),
        }
    } else {
        log::info!("launch: Riot Client is open but signed out; starting {product} after sign-in");
        watch_game_start(app.clone(), product.clone(), patchline.clone());
    }
    Ok(json!({
        "success": true,
        "runningClient": true,
        "waitingForSignIn": !signed_in,
        "relayActive": presence_proxy::controller().snapshot().active_connections > 0,
        "product": product,
        "patchline": patchline,
    }))
}

/// Riot Client arguments: the relay's config URL, the product and patchline,
/// then the user's extra arguments. An extra `--launch-product` or
/// `--launch-patchline` replaces the default one; an extra
/// `--client-config-url` is dropped because the relay launch sets its own.
fn launch_args(
    product: &str,
    patchline: &str,
    config_url: Option<&str>,
    extra: &[String],
) -> Vec<String> {
    let extra: Vec<&String> = extra
        .iter()
        .filter(|arg| !arg.starts_with("--client-config-url"))
        .collect();
    let overridden = |flag: &str| extra.iter().any(|arg| arg.starts_with(flag));
    let mut args = Vec::with_capacity(3 + extra.len());
    if let Some(url) = config_url {
        args.push(format!("--client-config-url={url}"));
    }
    if !overridden("--launch-product") {
        args.push(format!("--launch-product={product}"));
    }
    if !overridden("--launch-patchline") {
        args.push(format!("--launch-patchline={patchline}"));
    }
    args.extend(extra.into_iter().cloned());
    args
}

fn spawn_riot(exe: &PathBuf, args: &[String]) -> Result<(), String> {
    log::info!("launch: {} {}", exe.display(), args.join(" "));
    Command::new(exe)
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Failed to launch the Riot Client: {error}"))
}

fn command_result(result: Result<Value, String>) -> Result<Value, ()> {
    Ok(match result {
        Ok(value) => value,
        Err(error) => json!({ "success": false, "error": error }),
    })
}

#[tauri::command]
pub async fn client_config_status() -> Result<Value, ()> {
    let port = client_config::port();
    let running = client_config::is_running() && client_config::verify_ready(port).await.is_ok();
    let presence = presence_proxy::controller().snapshot();
    let images = running_images_async().await;
    let riot_client_running = image_listed(&images, RIOT_CLIENT_IMAGE);
    // Only a signed-in client has a chat connection to lose, so the sign-in
    // check (cached tokens) runs last and only when the rest already match.
    let running_pid = crate::riot::lockfile::read().ok().map(|lockfile| lockfile.pid);
    let saved_relay_pid = presence_proxy::relay_client_pid();
    let relay_client_lost = presence_proxy::relay_client_lost(
        riot_client_running,
        presence.active_connections,
        running_pid,
        saved_relay_pid,
    ) && riot_client_signed_in().await;
    log_relay_lost_transition(relay_client_lost, running_pid, &presence);
    Ok(json!({
        "success": true,
        "running": running,
        "port": port,
        "url": format!("http://127.0.0.1:{port}"),
        "riotClientRunning": riot_client_running,
        "relayClientLost": relay_client_lost,
        "valorantRunning": image_listed(&images, VALORANT_IMAGE),
        "relayRunning": presence.relay_running,
        "relayPort": presence.relay_port,
        "activeConnections": presence.active_connections,
        "upstreamReady": presence.upstream_ready,
        "presenceMode": presence.mode,
        "presenceEnabled": presence.enabled,
        "presenceMucEnabled": presence.connect_to_muc,
        "certId": presence.cert_id,
        "certHost": presence.cert_host,
        "lastWarning": presence.last_warning,
    }))
}

fn log_relay_lost_transition(
    lost: bool,
    running_pid: Option<i64>,
    presence: &presence_proxy::PresenceSnapshot,
) {
    static LAST_LOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let was_lost = LAST_LOST.swap(lost, std::sync::atomic::Ordering::AcqRel);
    if lost && !was_lost {
        log::warn!(
            "Riot chat lost its connection to ValoUtils (clientPid={running_pid:?}, relayRunning={}, relayPort={:?}, upstreamReady={}, lastWarning={:?})",
            presence.relay_running,
            presence.relay_port,
            presence.upstream_ready,
            presence.last_warning
        );
    } else if !lost && was_lost {
        log::info!(
            "Riot chat relay state cleared (activeConnections={}, clientPid={running_pid:?})",
            presence.active_connections
        );
    }
}

/// Whether the Riot Client is signed in. At its sign-in screen there is no
/// chat connection at all, so no relay connection is expected then.
async fn riot_client_signed_in() -> bool {
    use tauri::Manager;
    let Some(riot) = presence_proxy::app_handle().and_then(|app| app.try_state::<RiotState>()) else {
        return false;
    };
    crate::riot::client::get_tokens(&riot, false).await.is_ok()
}

async fn start_config_and_relay() -> Result<u16, String> {
    let relay_was_running = presence_proxy::controller().snapshot().relay_running;
    let relay_port = presence_proxy::start().await?;
    if let Err(error) = client_config::start_verified(client_config::port()).await {
        if !relay_was_running {
            presence_proxy::stop().await;
        }
        return Err(error);
    }
    Ok(relay_port)
}

/// Background startup shares the command lock so early Launch clicks are safe.
pub async fn autostart() {
    let _launch_guard = launch_lock().lock().await;
    if let Err(error) = start_config_and_relay().await {
        log::warn!("Could not automatically start the client-config server: {error}");
        presence_proxy::controller().set_warning(Some(error));
    }
}

/// Wake the local services without launching or restarting the Riot Client.
#[tauri::command]
pub async fn client_config_start() -> Result<Value, ()> {
    let _launch_guard = launch_lock().lock().await;
    if let Err(error) = start_config_and_relay().await {
        return command_result(Err(error));
    }
    client_config_status().await
}

/// Starts the local config server (if needed) and launches the Riot Client
/// pointed at it:
///
/// ```text
/// RiotClientServices.exe --client-config-url="http://127.0.0.1:<selected-port>"
///   --launch-product=valorant --launch-patchline=live
/// ```
#[tauri::command]
pub async fn riot_launch_with_config(
    args: Vec<Value>,
    app: AppHandle,
    config: tauri::State<'_, ConfigStore>,
) -> Result<Value, ()> {
    let _launch_guard = launch_lock().lock().await;
    let (product, patchline) = parse_launch_target(&args);
    let extra = configured_extra_args(&config);
    command_result(launch_relay(&app, product, patchline, extra).await)
}

/// The relay launch, for callers already holding the launch lock.
async fn launch_relay(
    app: &AppHandle,
    product: String,
    patchline: String,
    extra: Vec<String>,
) -> Result<Value, String> {
    {
        if riot_client_running() {
            // Launch arguments can't reach a running client, but a patchline
            // override still picks what it starts.
            let (product, patchline) = effective_target(&launch_args(&product, &patchline, None, &extra));
            return launch_in_running_client(app, product, patchline).await;
        }

        let exe = riot_client_exe()?;

        // The config response needs the relay port, so bring the relay up before
        // the client can make its first config request.
        let relay_port = start_config_and_relay().await?;

        let config_url = format!("http://127.0.0.1:{}", client_config::port());
        let args = launch_args(&product, &patchline, Some(&config_url), &extra);
        if let Err(error) = spawn_riot(&exe, &args) {
            client_config::stop().await;
            presence_proxy::stop().await;
            return Err(error);
        }
        let (target_product, target_patchline) = effective_target(&args);
        watch_game_start(app.clone(), target_product, target_patchline);

        Ok(json!({
            "success": true,
            "exe": exe.to_string_lossy(),
            "configUrl": config_url,
            "product": product,
            "patchline": patchline,
            "relayPort": relay_port,
            "extraArgs": extra,
        }))
    }
}

/// Riot Client arguments for opening the client alone: the relay's config URL
/// and the user's extra arguments, without a product to launch.
fn client_only_args(config_url: &str, extra: &[String]) -> Vec<String> {
    let mut args = vec![format!("--client-config-url={config_url}")];
    args.extend(
        extra
            .iter()
            .filter(|arg| {
                !arg.starts_with("--client-config-url")
                    && !arg.starts_with("--launch-product")
                    && !arg.starts_with("--launch-patchline")
            })
            .cloned(),
    );
    args
}

/// Opens the Riot Client through the local config server and XMPP relay
/// without launching a game, so chat, presence and the bot work out of game.
#[tauri::command]
pub async fn riot_open_client_with_config(
    #[allow(unused_variables)] args: Vec<Value>,
    config: tauri::State<'_, ConfigStore>,
) -> Result<Value, ()> {
    let _launch_guard = launch_lock().lock().await;
    let extra = configured_extra_args(&config);
    command_result(open_client_relay(extra).await)
}

/// Opens the client alone through the relay, for callers holding the launch lock.
async fn open_client_relay(extra: Vec<String>) -> Result<Value, String> {
    {
        cancel_game_watch();
        if riot_client_running() {
            return Err("The Riot Client is already running. Close it completely (including the tray icon), then open it again.".into());
        }
        let exe = riot_client_exe()?;
        let relay_port = start_config_and_relay().await?;
        let config_url = format!("http://127.0.0.1:{}", client_config::port());
        let args = client_only_args(&config_url, &extra);
        if let Err(error) = spawn_riot(&exe, &args) {
            client_config::stop().await;
            presence_proxy::stop().await;
            return Err(error);
        }
        Ok(json!({
            "success": true,
            "exe": exe.to_string_lossy(),
            "configUrl": config_url,
            "relayPort": relay_port,
            "extraArgs": extra,
        }))
    }
}

#[tauri::command]
pub async fn riot_launch_normal(
    args: Vec<Value>,
    app: AppHandle,
    config: tauri::State<'_, ConfigStore>,
) -> Result<Value, ()> {
    let _launch_guard = launch_lock().lock().await;
    let (product, patchline) = parse_launch_target(&args);
    let extra = configured_extra_args(&config);
    let result = if riot_client_running() {
        let (product, patchline) = effective_target(&launch_args(&product, &patchline, None, &extra));
        launch_in_running_client(&app, product, patchline).await
    } else {
        riot_client_exe().and_then(|exe| {
            let args = launch_args(&product, &patchline, None, &extra);
            spawn_riot(&exe, &args)?;
            let (target_product, target_patchline) = effective_target(&args);
            watch_game_start(app.clone(), target_product, target_patchline);
            Ok(json!({
                "success": true,
                "exe": exe.to_string_lossy(),
                "product": product,
                "patchline": patchline,
                "proxied": false,
                "extraArgs": extra,
            }))
        })
    };
    command_result(result)
}

/// Riot Client processes: the services host, its window and helpers.
const RIOT_CLIENT_IMAGES: &[&str] = &[
    RIOT_CLIENT_IMAGE,
    "riot client.exe",
    "riotclientux.exe",
    "riotclientuxrender.exe",
    "riotclientcrashhandler.exe",
];
/// The game's launcher stub and the game itself.
const GAME_IMAGES: &[&str] = &[VALORANT_IMAGE, "valorant.exe"];
/// How long closed processes get to disappear from `tasklist`.
const CLOSE_WAIT: Duration = Duration::from_secs(10);
const CLOSE_POLL: Duration = Duration::from_millis(300);

/// Which of `names` (lowercase image names) are in a `tasklist` listing.
fn listed_images<'a>(images: &str, names: &[&'a str]) -> Vec<&'a str> {
    names.iter().copied().filter(|name| image_listed(images, name)).collect()
}

/// Force-closes every running process in `names` (with its child processes)
/// and waits until none is left. Returns the images that were running.
async fn close_processes(names: &[&str], what: &str) -> Result<Vec<String>, String> {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    #[cfg(windows)]
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let running = listed_images(&running_images_async().await, names);
    for image in &running {
        let mut command = Command::new("taskkill");
        command.args(["/F", "/T", "/IM", image]);
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        // A process already ended by its parent's /T reports "not found"; the
        // wait below is what decides success.
        if let Err(error) = command.output() {
            return Err(format!("Could not run taskkill: {error}"));
        }
    }
    let started = Instant::now();
    while !listed_images(&running_images_async().await, names).is_empty() {
        if started.elapsed() > CLOSE_WAIT {
            return Err(format!(
                "{what} is still running after {} seconds. Close it from Task Manager.",
                CLOSE_WAIT.as_secs()
            ));
        }
        tokio::time::sleep(CLOSE_POLL).await;
    }
    if !running.is_empty() {
        log::info!("closed {what}: {}", running.join(", "));
    }
    Ok(running.into_iter().map(str::to_owned).collect())
}

enum CloseOutcome {
    /// VALORANT is running and closing it wasn't confirmed; nothing was closed.
    GameRunning,
    Closed { game: bool, client: bool },
}

/// Closes VALORANT (only when `close_game`) and then the Riot Client.
async fn close_riot(close_game: bool, riot: &RiotState) -> Result<CloseOutcome, String> {
    let game = !listed_images(&running_images_async().await, GAME_IMAGES).is_empty();
    if game && !close_game {
        return Ok(CloseOutcome::GameRunning);
    }
    cancel_game_watch();
    if game {
        close_processes(GAME_IMAGES, "VALORANT").await?;
    }
    let client = !close_processes(RIOT_CLIENT_IMAGES, "The Riot Client").await?.is_empty();
    // The old session's tokens died with the client.
    crate::riot::client::invalidate_tokens(riot);
    Ok(CloseOutcome::Closed { game, client })
}

const GAME_RUNNING_ERROR: &str =
    "VALORANT is running. Confirm to close the game together with the Riot Client.";

fn game_running_reply() -> Value {
    json!({ "success": false, "code": "valorantRunning", "error": GAME_RUNNING_ERROR })
}

/// Whether the caller confirmed closing a running VALORANT (`args[0]`).
fn close_game_confirmed(args: &[Value]) -> bool {
    args.first().and_then(Value::as_bool).unwrap_or(false)
}

/// Force-closes the Riot Client. While VALORANT is running this replies
/// `code: "valorantRunning"` and closes nothing unless `args[0]` is true.
#[tauri::command]
pub async fn riot_client_close(args: Vec<Value>, riot: tauri::State<'_, RiotState>) -> Result<Value, ()> {
    let _launch_guard = launch_lock().lock().await;
    Ok(match close_riot(close_game_confirmed(&args), &riot).await {
        Ok(CloseOutcome::GameRunning) => game_running_reply(),
        Ok(CloseOutcome::Closed { game, client }) => {
            json!({ "success": true, "closedGame": game, "closedClient": client })
        }
        Err(error) => json!({ "success": false, "error": error }),
    })
}

/// A moment for the closed client to let go of its lockfile and ports.
const RESTART_PAUSE: Duration = Duration::from_millis(1500);

/// Closes the Riot Client (and VALORANT, when confirmed as for
/// [`riot_client_close`]) and opens it again through the config server and
/// XMPP relay. VALORANT is relaunched only if it was running.
#[tauri::command]
pub async fn riot_client_restart(
    args: Vec<Value>,
    app: AppHandle,
    riot: tauri::State<'_, RiotState>,
    config: tauri::State<'_, ConfigStore>,
) -> Result<Value, ()> {
    let _launch_guard = launch_lock().lock().await;
    let extra = configured_extra_args(&config);
    let game = match close_riot(close_game_confirmed(&args), &riot).await {
        Ok(CloseOutcome::GameRunning) => return Ok(game_running_reply()),
        Ok(CloseOutcome::Closed { game, .. }) => game,
        Err(error) => return command_result(Err(error)),
    };
    tokio::time::sleep(RESTART_PAUSE).await;
    let launched = if game {
        launch_relay(&app, "valorant".into(), "live".into(), extra).await
    } else {
        open_client_relay(extra).await
    };
    command_result(launched.map(|mut reply| {
        reply["relaunchedGame"] = json!(game);
        reply
    }))
}

#[tauri::command]
pub async fn client_config_stop() -> Result<Value, ()> {
    let _launch_guard = launch_lock().lock().await;
    client_config::stop().await;
    presence_proxy::stop().await;
    Ok(json!({ "success": true, "running": false, "relayRunning": false }))
}

const DIAG_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum DiagnosticStatus {
    Ok,
    Warn,
    Fail,
}

impl DiagnosticStatus {
    fn tag(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct DiagnosticCheck {
    id: &'static str,
    status: DiagnosticStatus,
    detail: String,
}

enum TcpProbeOutcome {
    Connected {
        addr: SocketAddr,
        elapsed_ms: u128,
        stream: tokio::net::TcpStream,
    },
    Failed {
        addr: SocketAddr,
        error: String,
    },
    Skipped,
}

async fn probe_tcp(addr: Option<SocketAddr>) -> TcpProbeOutcome {
    let Some(addr) = addr else {
        return TcpProbeOutcome::Skipped;
    };
    let started = Instant::now();
    match tokio::time::timeout(DIAG_TIMEOUT, tokio::net::TcpStream::connect(addr)).await {
        Ok(Ok(stream)) => {
            let _ = stream.set_nodelay(true);
            TcpProbeOutcome::Connected {
                addr,
                elapsed_ms: started.elapsed().as_millis(),
                stream,
            }
        }
        Ok(Err(error)) => TcpProbeOutcome::Failed {
            addr,
            error: error.to_string(),
        },
        Err(_) => TcpProbeOutcome::Failed {
            addr,
            error: format!("timed out after {}s", DIAG_TIMEOUT.as_secs()),
        },
    }
}

async fn probe_tls(host: &str, stream: tokio::net::TcpStream) -> Result<u128, String> {
    let connector = presence_proxy::build_tls_connector()?;
    let server_name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|error| format!("invalid host: {error}"))?;
    let started = Instant::now();
    let mut tls = tokio::time::timeout(DIAG_TIMEOUT, connector.connect(server_name, stream))
        .await
        .map_err(|_| format!("TLS handshake timed out after {}s", DIAG_TIMEOUT.as_secs()))?
        .map_err(|error| error.to_string())?;
    let elapsed_ms = started.elapsed().as_millis();
    let _ = tls.shutdown().await;
    Ok(elapsed_ms)
}

async fn diagnose_upstream(
    target: Option<&presence_proxy::UpstreamTarget>,
) -> (DiagnosticCheck, DiagnosticCheck) {
    let Some(target) = target else {
        return (
            DiagnosticCheck {
                id: "upstreamDns",
                status: DiagnosticStatus::Warn,
                detail: "No Riot chat host captured yet. Launch or sign in to the Riot Client through ValoUtils first.".into(),
            },
            DiagnosticCheck {
                id: "upstreamReach",
                status: DiagnosticStatus::Warn,
                detail: "Skipped until a Riot chat host is captured from client-config.".into(),
            },
        );
    };

    let resolved = match tokio::time::timeout(
        DIAG_TIMEOUT,
        tokio::net::lookup_host((target.host.as_str(), target.port)),
    )
    .await
    {
        Ok(Ok(addrs)) => addrs.collect::<Vec<_>>(),
        Ok(Err(error)) => {
            return (
                DiagnosticCheck {
                    id: "upstreamDns",
                    status: DiagnosticStatus::Fail,
                    detail: format!("Could not resolve {}:{}: {error}", target.host, target.port),
                },
                DiagnosticCheck {
                    id: "upstreamReach",
                    status: DiagnosticStatus::Fail,
                    detail: "Skipped because DNS resolution failed.".into(),
                },
            );
        }
        Err(_) => {
            return (
                DiagnosticCheck {
                    id: "upstreamDns",
                    status: DiagnosticStatus::Fail,
                    detail: format!(
                        "DNS lookup for {}:{} timed out after {}s.",
                        target.host,
                        target.port,
                        DIAG_TIMEOUT.as_secs()
                    ),
                },
                DiagnosticCheck {
                    id: "upstreamReach",
                    status: DiagnosticStatus::Fail,
                    detail: "Skipped because DNS resolution timed out.".into(),
                },
            );
        }
    };

    let mut ipv4 = Vec::new();
    let mut ipv6 = Vec::new();
    for addr in resolved {
        if addr.is_ipv4() && !ipv4.contains(&addr) {
            ipv4.push(addr);
        } else if addr.is_ipv6() && !ipv6.contains(&addr) {
            ipv6.push(addr);
        }
    }

    if ipv4.is_empty() && ipv6.is_empty() {
        return (
            DiagnosticCheck {
                id: "upstreamDns",
                status: DiagnosticStatus::Fail,
                detail: format!("{}:{} resolved to no addresses.", target.host, target.port),
            },
            DiagnosticCheck {
                id: "upstreamReach",
                status: DiagnosticStatus::Fail,
                detail: "Skipped because no addresses were returned.".into(),
            },
        );
    }

    let dns_check = if let Some(first_v4) = ipv4.first() {
        let v6_note = match ipv6.first() {
            Some(first_v6) => format!(", {} IPv6 ({})", ipv6.len(), first_v6.ip()),
            None => String::new(),
        };
        DiagnosticCheck {
            id: "upstreamDns",
            status: DiagnosticStatus::Ok,
            detail: format!(
                "{}:{} -> {} IPv4 ({}){v6_note}",
                target.host,
                target.port,
                ipv4.len(),
                first_v4.ip()
            ),
        }
    } else {
        let first_v6 = ipv6[0].ip();
        DiagnosticCheck {
            id: "upstreamDns",
            status: DiagnosticStatus::Warn,
            detail: format!(
                "{}:{} resolved only to IPv6 ({first_v6}); no IPv4 A record returned.",
                target.host, target.port
            ),
        }
    };

    let (v4_probe, v6_probe) = tokio::join!(
        probe_tcp(ipv4.first().copied()),
        probe_tcp(ipv6.first().copied())
    );

    let mut parts = Vec::new();
    let mut tls_candidate: Option<tokio::net::TcpStream> = None;
    let mut v4_failed = false;

    match v4_probe {
        TcpProbeOutcome::Connected {
            addr,
            elapsed_ms,
            stream,
        } => {
            parts.push(format!("IPv4 {} OK ({elapsed_ms}ms)", addr.ip()));
            tls_candidate = Some(stream);
        }
        TcpProbeOutcome::Failed { addr, error } => {
            v4_failed = true;
            parts.push(format!("IPv4 {} failed ({error})", addr.ip()));
        }
        TcpProbeOutcome::Skipped => {}
    }

    match v6_probe {
        TcpProbeOutcome::Connected {
            addr,
            elapsed_ms,
            mut stream,
        } => {
            parts.push(format!("IPv6 {} OK ({elapsed_ms}ms)", addr.ip()));
            if tls_candidate.is_none() {
                tls_candidate = Some(stream);
            } else {
                let _ = stream.shutdown().await;
            }
        }
        TcpProbeOutcome::Failed { addr, error } => {
            if tls_candidate.is_some() {
                parts.push(format!(
                    "IPv6 {} failed ({error}; bypassed by IPv4-first)",
                    addr.ip()
                ));
            } else {
                parts.push(format!("IPv6 {} failed ({error})", addr.ip()));
            }
        }
        TcpProbeOutcome::Skipped => {}
    }

    let reach_check = match tls_candidate {
        Some(stream) => match probe_tls(&target.host, stream).await {
            Ok(tls_ms) => {
                parts.push(format!("TLS OK ({tls_ms}ms)"));
                let status = if v4_failed {
                    DiagnosticStatus::Warn
                } else {
                    DiagnosticStatus::Ok
                };
                DiagnosticCheck {
                    id: "upstreamReach",
                    status,
                    detail: parts.join("; "),
                }
            }
            Err(error) => {
                parts.push(format!("TLS failed ({error})"));
                DiagnosticCheck {
                    id: "upstreamReach",
                    status: DiagnosticStatus::Fail,
                    detail: parts.join("; "),
                }
            }
        },
        None => DiagnosticCheck {
            id: "upstreamReach",
            status: DiagnosticStatus::Fail,
            detail: parts.join("; "),
        },
    };

    (dns_check, reach_check)
}

fn format_diagnostic_report(
    version: &str,
    checks: &[DiagnosticCheck],
    last_warning: Option<&str>,
) -> String {
    let mut lines = Vec::with_capacity(checks.len() + 3);
    lines.push(format!("ValoUtils v{version} — Relay Diagnostics"));
    for check in checks {
        lines.push(format!("[{}] {}: {}", check.status.tag(), check.id, check.detail));
    }
    if let Some(warning) = last_warning.filter(|value| !value.trim().is_empty()) {
        lines.push(format!("Last warning: {warning}"));
    }
    lines.join("\n")
}

/// Runs live local + upstream diagnostics for the Riot XMPP relay without
/// exposing tokens, lockfile passwords, PUUIDs, or chat content.
#[tauri::command]
pub async fn relay_diagnose(app: AppHandle) -> Result<Value, ()> {
    let config_port = client_config::port();
    let config_check = if !client_config::is_running() {
        DiagnosticCheck {
            id: "configServer",
            status: DiagnosticStatus::Fail,
            detail: format!("Not running on http://127.0.0.1:{config_port}."),
        }
    } else {
        match client_config::verify_ready(config_port).await {
            Ok(()) => DiagnosticCheck {
                id: "configServer",
                status: DiagnosticStatus::Ok,
                detail: format!("Listening and responding on http://127.0.0.1:{config_port}."),
            },
            Err(error) => DiagnosticCheck {
                id: "configServer",
                status: DiagnosticStatus::Fail,
                detail: format!("Health check failed on port {config_port}: {error}"),
            },
        }
    };

    let presence = presence_proxy::controller().snapshot();
    let loopback_check = tokio::time::timeout(
        DIAG_TIMEOUT,
        presence_proxy::verify_loopback_hostname(presence.cert_host),
    )
    .await;
    let relay_check = if !presence.relay_running {
        DiagnosticCheck {
            id: "relayServer",
            status: DiagnosticStatus::Fail,
            detail: format!(
                "XMPP relay is not running (cert: {}, host: {}).",
                presence.cert_id, presence.cert_host
            ),
        }
    } else {
        let port = presence.relay_port.unwrap_or(0);
        match loopback_check {
            Ok(Ok(())) => DiagnosticCheck {
                id: "relayServer",
                status: DiagnosticStatus::Ok,
                detail: format!(
                    "Listening on 127.0.0.1:{port} ({} active, cert: {} / {} -> 127.0.0.1).",
                    presence.active_connections, presence.cert_id, presence.cert_host
                ),
            },
            Ok(Err(error)) => DiagnosticCheck {
                id: "relayServer",
                status: DiagnosticStatus::Fail,
                detail: format!("Listening on 127.0.0.1:{port}, but loopback DNS failed: {error}"),
            },
            Err(_) => DiagnosticCheck {
                id: "relayServer",
                status: DiagnosticStatus::Fail,
                detail: format!(
                    "Listening on 127.0.0.1:{port}, but DNS check for {} timed out.",
                    presence.cert_host
                ),
            },
        }
    };

    let images = running_images_async().await;
    let riot_running = image_listed(&images, RIOT_CLIENT_IMAGE);
    let val_running = image_listed(&images, VALORANT_IMAGE);
    let running_pid = crate::riot::lockfile::read().ok().map(|lockfile| lockfile.pid);
    let saved_relay_pid = presence_proxy::relay_client_pid();
    let signed_in = if riot_running {
        riot_client_signed_in().await
    } else {
        false
    };
    let relay_lost = presence_proxy::relay_client_lost(
        riot_running,
        presence.active_connections,
        running_pid,
        saved_relay_pid,
    ) && signed_in;

    let val_note = if val_running { ", VALORANT running" } else { "" };
    let pid_note = running_pid.map_or_else(|| "no lockfile".to_string(), |pid| format!("PID {pid}"));
    let client_check = if !riot_running {
        DiagnosticCheck {
            id: "riotClient",
            status: DiagnosticStatus::Warn,
            detail: "Riot Client is not running. Launch it through ValoUtils to attach the relay.".into(),
        }
    } else if presence.active_connections > 0 {
        DiagnosticCheck {
            id: "riotClient",
            status: DiagnosticStatus::Ok,
            detail: format!(
                "Running ({pid_note}{val_note}), connected through relay ({} active).",
                presence.active_connections
            ),
        }
    } else if relay_lost {
        DiagnosticCheck {
            id: "riotClient",
            status: DiagnosticStatus::Fail,
            detail: format!(
                "Running ({pid_note}{val_note}) and signed in, but Riot chat lost its relay connection (0 active)."
            ),
        }
    } else if !signed_in {
        DiagnosticCheck {
            id: "riotClient",
            status: DiagnosticStatus::Warn,
            detail: format!("Running ({pid_note}{val_note}), waiting for Riot Client sign-in."),
        }
    } else {
        DiagnosticCheck {
            id: "riotClient",
            status: DiagnosticStatus::Warn,
            detail: format!(
                "Running ({pid_note}{val_note}) and signed in, but not paired with the relay. Restart the Riot Client through ValoUtils."
            ),
        }
    };

    let upstream = presence_proxy::controller().upstream();
    let (dns_check, reach_check) = diagnose_upstream(upstream.as_ref()).await;

    let checks = vec![
        config_check,
        relay_check,
        client_check,
        dns_check,
        reach_check,
    ];
    let version = app.package_info().version.to_string();
    let report = format_diagnostic_report(&version, &checks, presence.last_warning.as_deref());

    let summary = checks
        .iter()
        .map(|check| format!("{}={}", check.id, check.status.tag()))
        .collect::<Vec<_>>()
        .join(", ");
    log::info!("Relay diagnostics: {summary}");
    for check in &checks {
        if check.status == DiagnosticStatus::Fail {
            log::warn!("Relay diagnostic fail [{}]: {}", check.id, check.detail);
        }
    }

    Ok(json!({
        "success": true,
        "checks": checks,
        "lastWarning": presence.last_warning,
        "report": report,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_launcher_stub_counts_as_the_game_starting() {
        assert!(image_listed("\"valorant.exe\",\"123\"", VALORANT_LAUNCHER_IMAGE));
        assert!(image_listed("\"valorant-win64-shipping.exe\",\"1\"", VALORANT_IMAGE));
        assert!(!image_listed("\"riotclientservices.exe\",\"1\"", VALORANT_LAUNCHER_IMAGE));
        assert!(!image_listed("\"valorant-win64-shipping.exe\",\"1\"", VALORANT_LAUNCHER_IMAGE));
    }

    #[tokio::test]
    async fn launch_lock_serializes_requests() {
        let first = launch_lock().lock().await;
        assert!(launch_lock().try_lock().is_err());
        drop(first);
        assert!(launch_lock().try_lock().is_ok());
    }

    #[test]
    fn normal_launch_arguments_omit_client_config() {
        let args = launch_args("valorant", "live", None, &[]);
        assert_eq!(
            args,
            ["--launch-product=valorant", "--launch-patchline=live"]
        );
        assert!(!args
            .iter()
            .any(|arg| arg.starts_with("--client-config-url=")));
    }

    #[test]
    fn proxied_launch_arguments_include_client_config() {
        let args = launch_args("valorant", "live", Some("http://127.0.0.1:8000"), &[]);
        assert_eq!(
            args,
            [
                "--client-config-url=http://127.0.0.1:8000",
                "--launch-product=valorant",
                "--launch-patchline=live",
            ]
        );
    }

    #[test]
    fn extra_arguments_split_like_a_command_line() {
        assert_eq!(
            split_launch_args("  --a=1  \"--b=two words\" --c  "),
            ["--a=1", "--b=two words", "--c"]
        );
        assert!(split_launch_args("   ").is_empty());
    }

    #[test]
    fn extra_arguments_follow_and_can_replace_the_patchline() {
        let extra = split_launch_args("--launch-patchline=pbe --allow-multiple-clients");
        assert_eq!(
            launch_args("valorant", "live", None, &extra),
            [
                "--launch-product=valorant",
                "--launch-patchline=pbe",
                "--allow-multiple-clients",
            ]
        );
    }

    #[test]
    fn extra_client_config_urls_cannot_redirect_the_relay() {
        let extra = split_launch_args("--client-config-url=http://elsewhere --x");
        assert_eq!(
            launch_args("valorant", "live", Some("http://127.0.0.1:8000"), &extra),
            [
                "--client-config-url=http://127.0.0.1:8000",
                "--launch-product=valorant",
                "--launch-patchline=live",
                "--x",
            ]
        );
    }

    #[test]
    fn process_names_match_whole_csv_fields() {
        let images = "\"riotclientservices.exe\",\"1\"\r\n\"valorant-win64-shipping.exe\",\"2\"\r\n"
            .to_string();
        assert!(image_listed(&images, RIOT_CLIENT_IMAGE));
        assert!(image_listed(&images, VALORANT_IMAGE));
        assert!(!image_listed("\"notvalorant-win64-shipping.exe.bak\"", VALORANT_IMAGE));
        assert!(!image_listed("", RIOT_CLIENT_IMAGE));
    }

    #[test]
    fn the_watched_target_follows_launch_argument_overrides() {
        let default = launch_args("valorant", "live", None, &[]);
        assert_eq!(effective_target(&default), ("valorant".to_string(), "live".to_string()));
        let pbe = launch_args("valorant", "live", None, &split_launch_args("--launch-patchline=pbe"));
        assert_eq!(effective_target(&pbe), ("valorant".to_string(), "pbe".to_string()));
    }

    #[test]
    fn closing_lists_only_running_riot_and_game_images() {
        let images = "\"riot client.exe\",\"1\"\r\n\"riotclientservices.exe\",\"2\"\r\n\"vgtray.exe\",\"3\"\r\n";
        assert_eq!(listed_images(images, RIOT_CLIENT_IMAGES), [RIOT_CLIENT_IMAGE, "riot client.exe"]);
        assert!(listed_images(images, GAME_IMAGES).is_empty());
        assert!(close_game_confirmed(&[Value::Bool(true)]));
        assert!(!close_game_confirmed(&[]));
        assert_eq!(game_running_reply()["code"], "valorantRunning");
    }

    #[test]
    fn opening_the_client_alone_launches_no_product() {
        let extra = split_launch_args("--launch-patchline=pbe --x --client-config-url=http://elsewhere");
        assert_eq!(
            client_only_args("http://127.0.0.1:8000", &extra),
            ["--client-config-url=http://127.0.0.1:8000", "--x"]
        );
    }

    #[test]
    fn diagnostic_report_formats_statuses_and_last_warning() {
        let checks = vec![
            DiagnosticCheck {
                id: "configServer",
                status: DiagnosticStatus::Ok,
                detail: "Listening on http://127.0.0.1:8000.".into(),
            },
            DiagnosticCheck {
                id: "upstreamReach",
                status: DiagnosticStatus::Fail,
                detail: "IPv4 failed (os error 10060)".into(),
            },
        ];
        let report = format_diagnostic_report("1.2.3", &checks, Some("Riot chat connection failed"));
        assert!(report.contains("ValoUtils v1.2.3 — Relay Diagnostics"));
        assert!(report.contains("[OK] configServer: Listening on http://127.0.0.1:8000."));
        assert!(report.contains("[FAIL] upstreamReach: IPv4 failed (os error 10060)"));
        assert!(report.contains("Last warning: Riot chat connection failed"));
    }

    #[tokio::test]
    async fn diagnose_upstream_warns_when_no_target_is_captured() {
        let (dns, reach) = diagnose_upstream(None).await;
        assert_eq!(dns.id, "upstreamDns");
        assert_eq!(dns.status, DiagnosticStatus::Warn);
        assert_eq!(reach.id, "upstreamReach");
        assert_eq!(reach.status, DiagnosticStatus::Warn);
    }
}
