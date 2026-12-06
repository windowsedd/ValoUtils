use crate::store::ConfigStore;
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Monitor, PhysicalPosition, PhysicalSize, State, WebviewWindow};

const CONFIG_KEY: &str = "startupMonitor";

#[derive(Serialize)]
struct DisplayInfo {
    id: String,
    name: String,
    width: u32,
    height: u32,
    primary: bool,
}

fn describe_displays(monitors: &[Monitor], primary: Option<&Monitor>) -> Vec<DisplayInfo> {
    monitors
        .iter()
        .map(|monitor| {
            // Windows names (e.g. DISPLAY1) survive enumeration-order changes.
            // Coordinates are only a fallback for an unnamed monitor.
            let name = monitor.name().cloned().unwrap_or_default();
            let id = if name.is_empty() {
                format!("position:{},{}", monitor.position().x, monitor.position().y)
            } else {
                name.clone()
            };
            DisplayInfo {
                id,
                name: name.trim_start_matches(r"\\.\").to_string(),
                width: monitor.size().width,
                height: monitor.size().height,
                primary: primary.is_some_and(|primary| primary.position() == monitor.position()),
            }
        })
        .collect()
}

fn selected_display(monitors: &[DisplayInfo], selected: &str) -> Option<usize> {
    monitors
        .iter()
        .position(|monitor| !selected.is_empty() && monitor.id.eq_ignore_ascii_case(selected))
        .or_else(|| monitors.iter().position(|monitor| monitor.primary))
        .or_else(|| (!monitors.is_empty()).then_some(0))
}

fn centered_position(
    origin: PhysicalPosition<i32>,
    available: PhysicalSize<u32>,
    window: PhysicalSize<u32>,
) -> PhysicalPosition<i32> {
    // Use signed desktop coordinates for monitors left of or above the primary,
    // and avoid centering an oversized title bar outside the work area.
    PhysicalPosition::new(
        origin
            .x
            .saturating_add((available.width.saturating_sub(window.width) / 2) as i32),
        origin
            .y
            .saturating_add((available.height.saturating_sub(window.height) / 2) as i32),
    )
}

pub fn position_on_startup(
    window: &WebviewWindow,
    store: &crate::store::Store,
) -> tauri::Result<()> {
    let monitors = window.available_monitors()?;
    let primary = window.primary_monitor()?;
    let displays = describe_displays(&monitors, primary.as_ref());
    let selected = store.get(CONFIG_KEY);
    let selected = selected
        .as_ref()
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(index) = selected_display(&displays, selected) else {
        return Ok(());
    };
    let area = monitors[index].work_area();
    // Moving first lets Windows apply the destination monitor's DPI. The
    // following outer_size read then includes the scaled window decorations.
    window.set_position(area.position)?;
    window.set_position(centered_position(
        area.position,
        area.size,
        window.outer_size()?,
    ))
}

/// One connected display as the tray lists it.
pub struct TrayDisplay {
    /// The id `display_set` saves (the Windows monitor name).
    pub id: String,
    /// "Display 2 · 2560×1440 · primary".
    pub label: String,
    /// The window is on this display now.
    pub current: bool,
}

/// "DISPLAY2" reads as "Display 2"; any other name is shown as Windows gives it.
fn friendly_name(name: &str) -> String {
    match name.strip_prefix("DISPLAY") {
        Some(number) if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) => {
            format!("Display {number}")
        }
        _ if name.is_empty() => "Display".to_string(),
        _ => name.to_string(),
    }
}

fn tray_label(display: &DisplayInfo) -> String {
    let mut label = format!(
        "{} · {}×{}",
        friendly_name(&display.name),
        display.width,
        display.height
    );
    if display.primary {
        label.push_str(" · primary");
    }
    label
}

/// Connected displays for the tray's Move to display menu.
pub fn tray_displays(app: &AppHandle) -> Result<Vec<TrayDisplay>, String> {
    let window = main_window(app)?;
    let monitors = window
        .available_monitors()
        .map_err(|error| error.to_string())?;
    let primary = window
        .primary_monitor()
        .map_err(|error| error.to_string())?;
    let current = window
        .current_monitor()
        .map_err(|error| error.to_string())?;
    Ok(describe_displays(&monitors, primary.as_ref())
        .into_iter()
        .zip(&monitors)
        .map(|(display, monitor)| TrayDisplay {
            label: tray_label(&display),
            current: current
                .as_ref()
                .is_some_and(|current| current.position() == monitor.position()),
            id: display.id,
        })
        .collect())
}

/// Shows the window centred on the display `id` and keeps that display for
/// the next launch, like Settings → Open on display. A maximized window is
/// maximized again on the new display.
pub fn move_to_display(app: &AppHandle, id: &str) -> Result<(), String> {
    let window = main_window(app)?;
    let monitors = window
        .available_monitors()
        .map_err(|error| error.to_string())?;
    let primary = window
        .primary_monitor()
        .map_err(|error| error.to_string())?;
    let displays = describe_displays(&monitors, primary.as_ref());
    let index = displays
        .iter()
        .position(|display| display.id == id)
        .ok_or_else(|| "That display is no longer connected.".to_string())?;
    // A hidden or minimized window would not take the new position.
    crate::focus_main_window(app);
    let maximized = window.is_maximized().unwrap_or(false);
    if maximized {
        window.unmaximize().map_err(|error| error.to_string())?;
    }
    let area = monitors[index].work_area();
    window
        .set_position(area.position)
        .map_err(|error| error.to_string())?;
    let size = window.outer_size().map_err(|error| error.to_string())?;
    window
        .set_position(centered_position(area.position, area.size, size))
        .map_err(|error| error.to_string())?;
    if maximized {
        window.maximize().map_err(|error| error.to_string())?;
    }
    app.state::<ConfigStore>().set(CONFIG_KEY, json!(id));
    Ok(())
}

fn main_window(app: &AppHandle) -> Result<WebviewWindow, String> {
    app.get_webview_window("main")
        .ok_or_else(|| "The application window is unavailable.".into())
}

fn connected_displays(app: &AppHandle) -> Result<Vec<DisplayInfo>, String> {
    let window = main_window(app)?;
    let monitors = window
        .available_monitors()
        .map_err(|error| error.to_string())?;
    let primary = window
        .primary_monitor()
        .map_err(|error| error.to_string())?;
    Ok(describe_displays(&monitors, primary.as_ref()))
}

fn validate_selection(args: &[Value], monitors: &[DisplayInfo]) -> Result<String, String> {
    let selected = args
        .first()
        .and_then(Value::as_str)
        .ok_or_else(|| "A display selection is required.".to_string())?;
    if selected.is_empty() || monitors.iter().any(|monitor| monitor.id == selected) {
        Ok(selected.to_string())
    } else {
        Err("That display is no longer connected. Refresh the display list.".into())
    }
}

#[tauri::command]
pub fn display_get(app: AppHandle, store: State<ConfigStore>) -> Value {
    match connected_displays(&app) {
        Ok(monitors) => json!({
            "success": true,
            "monitors": monitors,
            "selected": store.get(CONFIG_KEY).and_then(|value| value.as_str().map(str::to_string)).unwrap_or_default(),
        }),
        Err(error) => json!({ "success": false, "error": error }),
    }
}

#[tauri::command]
pub fn display_set(args: Vec<Value>, app: AppHandle, store: State<ConfigStore>) -> Value {
    let result = connected_displays(&app).and_then(|monitors| {
        let selected = validate_selection(&args, &monitors)?;
        store.set(CONFIG_KEY, json!(selected));
        Ok(json!({ "success": true, "monitors": monitors, "selected": selected }))
    });
    result
        .unwrap_or_else(|error| json!({ "success": false, "error": error }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(id: &str, primary: bool) -> DisplayInfo {
        DisplayInfo {
            id: id.into(),
            name: id.into(),
            width: 1920,
            height: 1080,
            primary,
        }
    }

    #[test]
    fn tray_labels_read_as_numbered_displays_with_resolution() {
        let mut second = display("DISPLAY2", false);
        second.width = 2560;
        second.height = 1440;
        assert_eq!(tray_label(&second), "Display 2 · 2560×1440");
        assert_eq!(
            tray_label(&display("DISPLAY1", true)),
            "Display 1 · 1920×1080 · primary"
        );
        // Names Windows doesn't number are kept as they are.
        assert_eq!(friendly_name("Generic PnP"), "Generic PnP");
        assert_eq!(friendly_name("DISPLAY"), "DISPLAY");
        assert_eq!(friendly_name(""), "Display");
    }

    #[test]
    fn display_selection_uses_saved_identity_after_list_order_changes() {
        let monitors = vec![display("DISPLAY2", false), display("DISPLAY1", true)];
        assert_eq!(selected_display(&monitors, "display2"), Some(0));
        assert_eq!(selected_display(&monitors, "DISPLAY1"), Some(1));
    }

    #[test]
    fn display_selection_falls_back_to_primary_when_saved_monitor_is_unplugged() {
        let monitors = vec![display("DISPLAY2", false), display("DISPLAY1", true)];
        assert_eq!(selected_display(&monitors, "disconnected"), Some(1));
        assert_eq!(selected_display(&monitors, ""), Some(1));
        assert_eq!(selected_display(&[display("only", false)], ""), Some(0));
        assert_eq!(selected_display(&[], ""), None);
    }

    #[test]
    fn display_center_handles_negative_coordinates_and_taskbar_space() {
        assert_eq!(
            centered_position(
                PhysicalPosition::new(-1920, -200),
                PhysicalSize::new(1920, 1040),
                PhysicalSize::new(1000, 720),
            ),
            PhysicalPosition::new(-1460, -40)
        );
        // Windows supplies physical pixels, including for a 200% display.
        assert_eq!(
            centered_position(
                PhysicalPosition::new(1920, 40),
                PhysicalSize::new(3840, 2120),
                PhysicalSize::new(2000, 1440),
            ),
            PhysicalPosition::new(2840, 380)
        );
    }

    #[test]
    fn display_center_keeps_an_oversized_windows_title_bar_reachable() {
        assert_eq!(
            centered_position(
                PhysicalPosition::new(0, -900),
                PhysicalSize::new(800, 600),
                PhysicalSize::new(1000, 720),
            ),
            PhysicalPosition::new(0, -900)
        );
    }

    #[test]
    fn display_preference_rejects_unknown_or_non_string_selections() {
        let monitors = vec![display("DISPLAY1", true)];
        assert_eq!(validate_selection(&[json!("")], &monitors).unwrap(), "");
        assert_eq!(
            validate_selection(&[json!("DISPLAY1")], &monitors).unwrap(),
            "DISPLAY1"
        );
        for args in [
            vec![],
            vec![Value::Null],
            vec![json!(1)],
            vec![json!("missing")],
        ] {
            assert!(validate_selection(&args, &monitors).is_err());
        }
    }
}
