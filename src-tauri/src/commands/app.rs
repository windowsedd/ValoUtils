use crate::aptabase;
use crate::store::ConfigStore;
use serde_json::{json, Value};
use tauri::{AppHandle, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_opener::OpenerExt;

fn arg(args: &[Value], index: usize) -> Option<String> {
    args.get(index)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

#[tauri::command]
pub fn open_url(args: Vec<Value>, app: AppHandle) -> String {
    let Some(url) = arg(&args, 0) else {
        return String::new();
    };
    aptabase::track_event(
        "open_url".into(),
        json!({ "url": url }),
        app.package_info().version.to_string(),
    );
    let _ = app.opener().open_url(&url, None::<&str>);
    String::new()
}

#[tauri::command]
pub fn version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

#[tauri::command]
pub fn clipboard_get(app: AppHandle) -> Value {
    let text = app.clipboard().read_text().unwrap_or_default();
    json!({ "text": text })
}

#[tauri::command]
pub fn clipboard_set(args: Vec<Value>, app: AppHandle) -> Value {
    let text = arg(&args, 0).unwrap_or_default();
    let _ = app.clipboard().write_text(text);
    let text = app.clipboard().read_text().unwrap_or_default();
    json!({ "text": text })
}

#[tauri::command]
pub async fn debug_save_json(args: Vec<Value>, app: AppHandle) -> Value {
    use tauri_plugin_dialog::DialogExt;

    let filename = arg(&args, 0).unwrap_or_else(|| "debug.json".into());
    let json_str = arg(&args, 1).unwrap_or_default();

    let file_path = app
        .dialog()
        .file()
        .set_title("Save JSON")
        .set_file_name(&filename)
        .add_filter("JSON", &["json"])
        .blocking_save_file();

    let Some(file_path) = file_path else {
        return json!({ "success": false });
    };
    let Some(path) = file_path.as_path() else {
        return json!({ "success": false });
    };

    match std::fs::write(path, json_str) {
        Ok(_) => json!({ "success": true, "filePath": path.to_string_lossy() }),
        Err(_) => json!({ "success": false }),
    }
}

/// Asks where to save a PNG (`args: [file name, base64 data]`) and writes it.
/// `canceled` when the dialog was closed.
#[tauri::command]
pub async fn save_png(args: Vec<Value>, app: AppHandle) -> Value {
    let filename = arg(&args, 0).unwrap_or_else(|| "image.png".into());
    let Some(png) = args.get(1).and_then(Value::as_str).and_then(decode_png) else {
        return json!({ "success": false, "error": "Not a PNG image." });
    };
    save_file(&app, &filename, ("PNG", "png"), png).await
}

/// Like [`save_png`] for a text HTML page (`args: [file name, html]`).
#[tauri::command]
pub async fn save_html(args: Vec<Value>, app: AppHandle) -> Value {
    let filename = arg(&args, 0).unwrap_or_else(|| "page.html".into());
    let Some(html) = arg(&args, 1).filter(|html| !html.is_empty()) else {
        return json!({ "success": false, "error": "Nothing to save." });
    };
    save_file(&app, &filename, ("HTML", "html"), html.into_bytes()).await
}

/// Shows the save dialog for one file type (name, extension) and writes `contents`.
async fn save_file(app: &AppHandle, filename: &str, (kind, extension): (&str, &str), contents: Vec<u8>) -> Value {
    use tauri_plugin_dialog::DialogExt;

    let Some(file_path) = app
        .dialog()
        .file()
        .set_file_name(filename)
        .add_filter(kind, &[extension])
        .blocking_save_file()
    else {
        return json!({ "success": false, "canceled": true });
    };
    let path = match file_path.into_path() {
        Ok(path) => path,
        Err(error) => return json!({ "success": false, "error": error.to_string() }),
    };
    match tokio::fs::write(&path, contents).await {
        Ok(()) => json!({ "success": true, "filePath": path.to_string_lossy() }),
        Err(error) => json!({ "success": false, "error": error.to_string() }),
    }
}

fn decode_png(data: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()
        .filter(|bytes| bytes.starts_with(b"\x89PNG\r\n\x1a\n"))
}

#[tauri::command]
pub fn analytics_track(args: Vec<Value>, app: AppHandle) -> String {
    let Some(event) = arg(&args, 0) else {
        return String::new();
    };
    let data = args
        .get(1)
        .and_then(|v| v.as_str())
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .unwrap_or(Value::Null);
    aptabase::track_event(event, data, app.package_info().version.to_string());
    String::new()
}

#[tauri::command]
pub async fn update_switch_to_stable(app: AppHandle) -> String {
    crate::updater::switch_to_stable(&app).await;
    "ok".into()
}

#[tauri::command]
pub async fn update_check(app: AppHandle) -> String {
    crate::updater::check_for_updates(&app, false).await;
    String::new()
}

#[tauri::command]
pub fn config_get_all(store: State<ConfigStore>) -> Value {
    let get_or = |key: &str, default: Value| store.get(key).unwrap_or(default);
    json!({
        "autoUpdate": get_or("autoUpdate", json!(true)),
        "betaUpdates": get_or("betaUpdates", json!(false)),
        "saveMatchChatHistory": get_or("saveMatchChatHistory", json!(false)),
        "openDevTools": get_or("openDevTools", json!(false)),
        // Every key the frontend reads has to be listed here — this is an
        // allowlist, not a passthrough of the whole store.
        "presenceEnabled": get_or("presenceEnabled", json!(true)),
        "presenceMode": get_or("presenceMode", json!("online")),
        "presenceStartup": get_or("presenceStartup", json!("last")),
        "presenceMucEnabled": get_or("presenceMucEnabled", json!(true)),
        "presenceCert": get_or("presenceCert", json!("deceive")),
        "translatorProvider": get_or("translatorProvider", json!("google")),
        "translatorSourceLanguage": get_or("translatorSourceLanguage", json!("auto")),
        "translatorTargetLanguage": get_or("translatorTargetLanguage", json!("en")),
        "autoTranslateChat": get_or("autoTranslateChat", json!(false)),
        "aiProvider": get_or("aiProvider", json!("none")),
        "aiProviders": get_or("aiProviders", json!({})),
        "deeplApiKey": get_or("deeplApiKey", json!("")),
        "hiddenTabs": get_or("hiddenTabs", json!([])),
        "riotRequestPacing": get_or("riotRequestPacing", json!("balanced")),
        "showPregameEnemies": get_or("showPregameEnemies", json!(true)),
        "riotLaunchArgs": get_or("riotLaunchArgs", json!("")),
        "watchedFriends": get_or("watchedFriends", json!([])),
        "recentMatchCount": get_or(
            "recentMatchCount",
            json!(crate::commands::live::RECENT_MATCH_COUNT_DEFAULT),
        ),
        "botCustomCommands": get_or("botCustomCommands", json!([])),
    })
}

#[tauri::command]
pub fn config_set(args: Vec<Value>, store: State<ConfigStore>) -> Value {
    let Some(key) = arg(&args, 0) else {
        return json!({ "success": false });
    };
    let value = args.get(1).cloned().unwrap_or(Value::Null);
    if key == "saveMatchChatHistory" || key == "showPregameEnemies" || key == "betaUpdates" || key == "autoTranslateChat" {
        if !value.is_boolean() {
            return json!({"success": false, "error": "Expected a boolean."});
        }
        return match store.try_set(&key, value) {
            Ok(()) => json!({"success": true, "key": key}),
            Err(error) => json!({"success": false, "error": error}),
        };
    }
    // The gate holds its pacing in a static, below the API client and out of
    // reach of Tauri state, so a change has to be handed to it here.
    if key == "riotRequestPacing" {
        crate::riot::rate_gate::set_pacing(value.as_str().unwrap_or_default());
    }
    store.set(&key, value);
    if key == "aiProvider" || key == "aiProviders" {
        crate::ai::set_config(
            &store.get("aiProvider").unwrap_or(Value::Null),
            &store.get("aiProviders").unwrap_or(Value::Null),
        );
    }
    json!({ "success": true, "key": key })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_base64_png_data_is_accepted() {
        assert_eq!(decode_png("iVBORw0KGgo="), Some(b"\x89PNG\r\n\x1a\n".to_vec()));
        assert!(decode_png("aGVsbG8=").is_none());
        assert!(decode_png("not base64").is_none());
    }
}
