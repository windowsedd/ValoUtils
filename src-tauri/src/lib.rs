#![allow(dead_code)]
#![allow(unused_imports)]

mod ai;
mod api_docs;
mod aptabase;
mod chat_certs;
mod match_chat_history;
mod match_db;
mod match_saver;
mod mcp;
mod mcp_format;
mod client_config;
mod commands;
mod crosshair_code;
mod fake_player;
mod friend_watch;
mod presence_proxy;
mod remote;
mod riot;
mod settings_decoder;
mod share;
mod store;
mod translate;
mod tray;
mod updater;
mod util_time;
mod xmpp;

use riot::client::RiotState;
use serde_json::json;
use store::{CacheStore, ConfigStore, ProfilesStore, Store};
use tauri::Manager;

/// Brings the existing window forward when ValoUtils is launched again.
pub(crate) fn focus_main_window(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    // Each step on its own, show first: a window hidden to the tray may refuse
    // to unminimize, and that must not stop it from showing.
    for (step, result) in [
        ("show", window.show()),
        ("unminimize", window.unminimize()),
        ("focus", window.set_focus()),
    ] {
        if let Err(error) = result {
            log::warn!("Could not {step} the running window: {error}");
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Must be the first plugin: a second launch hands over to the running
        // instance and exits before anything else (relay, config server,
        // update check) starts.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            focus_main_window(app);
        }))
        // valoutils:// links; with the single-instance "deep-link" feature a
        // link opened while the app runs is delivered to on_open_url below.
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            // Debug builds log everything to the console. Release builds keep a
            // single rotating file in the app's log directory: without it, a
            // report of "it stopped loading" arrives with nothing behind it,
            // and a throttle is exactly the failure a user cannot describe.
            // latest.log is this run; the previous one becomes <date>_<time>.log.
            if let Ok(dir) = app.path().app_log_dir() {
                commands::logs::archive_previous_logs(&dir);
            }
            let logger = tauri_plugin_log::Builder::default()
                // Dependencies only speak up when something is wrong. Left at
                // the app's own level, reqwest and hyper alone out-log the app
                // two to one and push everything worth reading out of rotation.
                .level(log::LevelFilter::Warn)
                .level_for(
                    "app_lib",
                    if cfg!(debug_assertions) {
                        log::LevelFilter::Debug
                    } else {
                        log::LevelFilter::Info
                    },
                )
                // `targets` replaces the defaults rather than adding to them:
                // the default set already carries an unnamed LogDir target, and
                // keeping both would write every line to two files.
                .targets([
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::LogDir {
                        file_name: Some(commands::logs::LOG_FILE_NAME.into()),
                    }),
                ])
                .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepOne)
                .max_file_size(2 * 1024 * 1024);
            app.handle().plugin(logger.build())?;

            let mut config_defaults = serde_json::Map::new();
            config_defaults.insert("openDevTools".into(), json!(false));
            config_defaults.insert("startupMonitor".into(), json!(""));
            config_defaults.insert("presenceEnabled".into(), json!(true));
            config_defaults.insert("presenceMode".into(), json!("online"));
            config_defaults.insert("presenceStartup".into(), json!("last"));
            config_defaults.insert("presenceMucEnabled".into(), json!(true));
            config_defaults.insert("presenceCert".into(), json!("deceive"));
            config_defaults.insert("autoUpdate".into(), json!(true));
            config_defaults.insert("saveMatchChatHistory".into(), json!(false));
            config_defaults.insert("showPregameEnemies".into(), json!(true));
            config_defaults.insert("autoTranslateChat".into(), json!(false));
            config_defaults.insert("mcpEnabled".into(), json!(false));
            config_defaults.insert("remoteEnabled".into(), json!(false));
            config_defaults.insert("riotLaunchArgs".into(), json!(""));
            config_defaults.insert("translatorProvider".into(), json!("google"));
            config_defaults.insert("translatorSourceLanguage".into(), json!("auto"));
            config_defaults.insert("translatorTargetLanguage".into(), json!("en"));
            config_defaults.insert("deeplApiKey".into(), json!(""));
            config_defaults.insert("aiProvider".into(), json!("none"));
            config_defaults.insert("aiProviders".into(), json!({}));
            config_defaults.insert("hiddenTabs".into(), json!([]));
            config_defaults.insert("showLogsTab".into(), json!(false));
            config_defaults.insert("botCustomCommands".into(), json!([]));
            let config_store = Store::new("config", config_defaults);
            if let Some(window) = app.get_webview_window("main") {
                if let Err(error) = commands::display::position_on_startup(&window, &config_store) {
                    log::warn!("Could not apply the startup display: {error}");
                }
                // Always show the window, even if display discovery failed.
                window.show()?;
            }
            let saved_presence_mode = config_store
                .get("presenceMode")
                .and_then(|value| value.as_str().and_then(presence_proxy::PresenceMode::parse))
                .unwrap_or(presence_proxy::PresenceMode::Online);
            let presence_mode = config_store
                .get("presenceStartup")
                .and_then(|value| value.as_str().and_then(presence_proxy::PresenceMode::parse))
                .unwrap_or(saved_presence_mode);
            let presence_enabled = config_store
                .get("presenceEnabled")
                .and_then(|value| value.as_bool())
                .unwrap_or(true);
            let presence_muc_enabled = config_store
                .get("presenceMucEnabled")
                .and_then(|value| value.as_bool())
                .unwrap_or(true);
            let presence_cert = config_store
                .get("presenceCert")
                .as_ref()
                .and_then(|value| value.as_str())
                .and_then(chat_certs::by_id)
                .unwrap_or(chat_certs::DEFAULT);
            presence_proxy::init(
                presence_enabled,
                presence_mode,
                presence_muc_enabled,
                presence_cert,
            )
            .expect("presence controller initialized once");
            // A Riot Client still pointed at the relay from before a restart
            // reconnects on its own but never re-reads its config.
            if let Some(saved) = config_store.get("relayUpstream") {
                presence_proxy::restore_upstream(&saved);
            }

            let open_dev_tools =
                matches!(config_store.get("openDevTools"), Some(v) if v == json!(true));
            if open_dev_tools {
                if let Some(window) = app.get_webview_window("main") {
                    window.open_devtools();
                }
            }

            let mut profiles_defaults = serde_json::Map::new();
            profiles_defaults.insert("profiles".into(), json!([]));
            let profiles_store = Store::new("profiles", profiles_defaults);

            let auto_update = matches!(config_store.get("autoUpdate"), Some(v) if v == json!(true))
                || config_store.get("autoUpdate").is_none();

            // Before anything can send a request: the gate starts on the
            // default pacing, and a saved preference has to replace it first.
            riot::rate_gate::set_pacing(
                config_store
                    .get("riotRequestPacing")
                    .as_ref()
                    .and_then(|value| value.as_str())
                    .unwrap_or_default(),
            );

            ai::set_config(
                &config_store
                    .get("aiProvider")
                    .unwrap_or(serde_json::Value::Null),
                &config_store
                    .get("aiProviders")
                    .unwrap_or(serde_json::Value::Null),
            );
            app.manage(ConfigStore(config_store));
            presence_proxy::attach_app(app.handle().clone())
                .expect("presence app handle initialized once");
            app.manage(ProfilesStore(profiles_store));
            app.manage(CacheStore(Store::new("cache", serde_json::Map::new())));
            app.manage(RiotState::default());
            app.manage(commands::riot_chat::RiotChatState::default());
            app.manage(commands::live::LiveCache::default());
            app.manage(commands::live::LiveStatsCache::default());
            app.manage(commands::live_party::LivePartyHistoryCache::default());
            app.manage(commands::matches::MatchCache::default());
            app.manage(commands::matches::MatchTimelineCache::default());
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                // Installed builds get the scheme from the NSIS installer; dev
                // builds register it for the current user so links work there too.
                #[cfg(debug_assertions)]
                if let Err(error) = app.deep_link().register_all() {
                    log::warn!("Could not register valoutils:// links: {error}");
                }
                let handle = app.handle().clone();
                app.deep_link().on_open_url(move |event| {
                    for url in event.urls() {
                        commands::deep_link::open(&handle, &url);
                    }
                });
                // A link that launched the app.
                if let Ok(Some(urls)) = app.deep_link().get_current() {
                    for url in urls {
                        commands::deep_link::open(app.handle(), &url);
                    }
                }
            }
            tauri::async_runtime::spawn(commands::riot_launch::autostart());
            tauri::async_runtime::spawn(mcp::start_if_enabled(app.handle().clone()));
            tauri::async_runtime::spawn(remote::start_if_enabled(app.handle().clone()));
            commands::chat::ensure_chat_forwarders(app.handle());
            friend_watch::start(app.handle().clone());
            match_saver::start(app.handle().clone());
            if let Err(error) = tray::setup(app.handle()) {
                log::warn!("Could not create the tray icon: {error}");
            }
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<commands::riot_chat::RiotChatState>();
                    state.begin_polling(handle.clone(), None).await;
                });
            }

            if auto_update {
                let app_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    updater::check_for_updates(&app_handle, true).await;
                    let mut interval =
                        tokio::time::interval(std::time::Duration::from_secs(60 * 60));
                    interval.tick().await; // first tick fires immediately; already checked above
                    loop {
                        interval.tick().await;
                        updater::check_for_updates(&app_handle, true).await;
                    }
                });
            }
            Ok(())
        })
        .on_window_event(tray::on_window_event)
        .invoke_handler(tauri::generate_handler![
            commands::app::open_url,
            commands::deep_link::deep_link_take,
            commands::riot_chat::party_code_create,
            commands::riot_chat::party_code_join,
            commands::riot_chat::party_code_disable,
            commands::mcp::mcp_status,
            commands::mcp::mcp_tools,
            commands::mcp::mcp_set_enabled,
            commands::mcp::mcp_regenerate_token,
            commands::remote::remote_status,
            commands::remote::remote_set_enabled,
            commands::remote::remote_regenerate_token,
            commands::app::version,
            commands::app::clipboard_get,
            commands::app::clipboard_set,
            commands::app::debug_save_json,
            commands::logs::logs_read,
            commands::logs::logs_open,
            commands::matches::match_db_status,
            commands::matches::match_db_check,
            commands::matches::match_db_repair,
            commands::matches::match_db_clear_others,
            commands::matches::match_db_clear,
            commands::logs::logs_clear,
            commands::app::save_png,
            commands::app::save_html,
            commands::app::analytics_track,
            commands::app::update_check,
            commands::app::update_switch_to_stable,
            commands::app::config_get_all,
            commands::app::config_set,
            commands::ai::ai_test,
            commands::ai::ai_models,
            commands::ai::ai_match_analyze,
            commands::ai::ai_chat_summarize,
            commands::ai::ai_crosshair_generate,
            commands::startup::startup_get,
            commands::startup::startup_set,
            commands::display::display_get,
            commands::display::display_set,
            commands::riot::client_info_get,
            commands::riot::tokens_get,
            commands::riot::tokens_refresh,
            commands::riot::userinfo_get,
            commands::riot::swagger_spec_get,
            commands::riot::swagger_open,
            commands::profiles::settings_get,
            commands::profiles::settings_profile_list,
            commands::profiles::settings_profile_add,
            commands::profiles::settings_profile_remove,
            commands::profiles::settings_profile_rename,
            commands::profiles::settings_profile_duplicate,
            commands::profiles::settings_profile_load,
            commands::profiles::settings_profile_view,
            commands::profiles::settings_current_view,
            commands::profiles::settings_profile_share,
            commands::profiles::share_get_data,
            commands::career::career_get,
            commands::match_result::live_match_result,
            commands::career::career_cached,
            commands::career::career_account_status,
            commands::battlepass::battlepass_get,
            commands::bloomline::bloomline_get,
            commands::store::store_get,
            commands::store::store_cached,
            commands::inventory::inventory_get,
            commands::live::live_game_fetch,
            commands::live::live_game_stats,
            commands::live::live_game_dump,
            commands::friends::friends_get,
            commands::friends::friends_watch_set,
            commands::friend_profile::friend_profile_get,
            commands::tools::tools_player_resolve,
            commands::fake_player::fake_player_state,
            commands::fake_player::fake_player_send,
            commands::friend_profile::player_card_get,
            commands::riot_launch::riot_launch_normal,
            commands::riot_launch::riot_launch_with_config,
            commands::riot_launch::riot_open_client_with_config,
            commands::riot_launch::riot_client_close,
            commands::encounters::encounters_get,
            commands::riot_launch::riot_client_restart,
            commands::riot_launch::client_config_status,
            commands::riot_launch::client_config_start,
            commands::riot_launch::client_config_stop,
            commands::riot_launch::relay_diagnose,
            commands::presence::presence_status_get,
            commands::presence::presence_status_set,
            commands::presence::presence_cert_import,
            commands::matches::match_list,
            commands::matches::match_details,
            commands::matches::match_summaries,
            commands::matches::match_timeline,
            commands::chat::chat_get,
            match_chat_history::chat_saved_history_clear,
            match_chat_history::chat_saved_history_remove,
            match_chat_history::chat_saved_summary_set,
            match_chat_history::chat_saved_history_accounts,
            match_chat_history::chat_saved_history_get,
            match_chat_history::chat_saved_match_details,
            commands::chat::chat_history,
            commands::chat::chat_translate,
            commands::chat::chat_translate_lines,
            commands::chat::chat_send,
            commands::chat::chat_friend_action,
            commands::chat::chat_mark_read,
            commands::chat::chat_disconnect,
            commands::riot_chat::connect_riot_chat,
            commands::riot_chat::disconnect_riot_chat,
            commands::riot_chat::get_chat_messages,
            commands::riot_chat::send_chat_message,
            commands::riot_chat::get_available_chat_channels,
            commands::riot_chat::send_translated_chat_message,
            commands::riot_chat::chat_command,
            commands::riot_chat::start_chat_polling,
            commands::riot_chat::stop_chat_polling,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        // `build` + `run` rather than `Builder::run` so the chat poller gets a
        // chance to shut down cleanly on exit instead of being killed mid-tick.
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                let state = app_handle.state::<commands::riot_chat::RiotChatState>();
                // Bounded: this blocks the UI thread, and a poll stuck mid-tick
                // must not keep a quitting app alive.
                let stopped = tauri::async_runtime::block_on(tokio::time::timeout(
                    std::time::Duration::from_secs(3),
                    state.stop_polling(),
                ));
                if stopped.is_err() {
                    log::warn!("Chat poller did not stop within 3 s; exiting anyway");
                }
            }
        });
}

#[cfg(test)]
mod tests {
    #[test]
    fn live_template_state_is_managed_before_the_chat_poller_starts() {
        let source = include_str!("lib.rs");
        let poller = source
            .find("state.begin_polling(handle.clone(), None).await")
            .expect("chat poller startup must remain present");
        for managed_state in [
            "app.manage(commands::live::LiveCache::default())",
            "app.manage(commands::live::LiveStatsCache::default())",
            "app.manage(commands::live_party::LivePartyHistoryCache::default())",
        ] {
            let managed = source
                .find(managed_state)
                .unwrap_or_else(|| panic!("missing managed state: {managed_state}"));
            assert!(
                managed < poller,
                "{managed_state} must be registered before the immediate first poll"
            );
        }
    }
}
