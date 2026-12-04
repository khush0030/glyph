//! macOS menu-bar item. Monochrome template icon (idle / recording variants,
//! sources in design/tray/), and a small menu:
//!
//!   Start recording            (becomes "Stop recording  12:04" while live)
//!   Next: <title> · <time>     (info only)
//!   ───
//!   Processing ▸  Local ✓ / Cloud ✓
//!   ───
//!   Open Glyph / Settings… / Quit Glyph
//!
//! The recording lifecycle lives in the frontend controller, so menu clicks are
//! forwarded to the main window as `tray://action` events, and the frontend
//! pushes the state shown here back through `tray_update`.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{AppHandle, Emitter, Manager, State, Wry};

pub const TRAY_ACTION: &str = "tray://action";
const MAIN_LABEL: &str = "main";

const ICON_IDLE: &[u8] = include_bytes!("../icons/tray/tray-idle.png");
const ICON_REC: &[u8] = include_bytes!("../icons/tray/tray-recording.png");

struct Handles {
    tray: TrayIcon<Wry>,
    record: MenuItem<Wry>,
    next: MenuItem<Wry>,
    local: CheckMenuItem<Wry>,
    cloud: CheckMenuItem<Wry>,
    recording: bool,
}

#[derive(Default)]
pub struct TrayState(Mutex<Option<Handles>>);

#[derive(Serialize, Clone)]
pub struct TrayAction {
    /// "toggle-record" | "open" | "settings" | "engine"
    pub action: String,
    /// For "engine": "local" or "cloud" (applied by the frontend via set_engine).
    pub value: Option<String>,
}

/// What the frontend reports for the menu to show.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayStatus {
    pub recording: bool,
    #[serde(default)]
    pub transcribing: bool,
    #[serde(default)]
    pub elapsed_sec: u64,
    pub next_title: Option<String>,
    pub next_time: Option<String>,
    /// "local" or "cloud" (legacy "private" = local).
    pub engine: String,
}

/// Show and focus the main window (it is hidden, not closed, on ⌘W / red button).
pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN_LABEL) {
        if w.is_minimized().unwrap_or(false) {
            let _ = w.unminimize();
        }
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn emit(app: &AppHandle, action: &str, value: Option<&str>) {
    let payload = TrayAction {
        action: action.into(),
        value: value.map(Into::into),
    };
    if let Err(e) = app.emit_to(MAIN_LABEL, TRAY_ACTION, payload) {
        tracing::error!("tray emit failed: {e}");
    }
}

fn fmt_elapsed(sec: u64) -> String {
    let (h, m, s) = (sec / 3600, (sec % 3600) / 60, sec % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Build the tray icon + menu. Called once from `setup`.
pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let record = MenuItem::with_id(app, "record", "Start recording", true, None::<&str>)?;
    let next = MenuItem::with_id(app, "next", "No upcoming meetings", false, None::<&str>)?;
    let local = CheckMenuItem::with_id(app, "engine-local", "Local (on this Mac)", true, true, None::<&str>)?;
    let cloud = CheckMenuItem::with_id(app, "engine-cloud", "Cloud", true, false, None::<&str>)?;
    let processing = Submenu::with_items(app, "Processing", true, &[&local, &cloud])?;
    let open = MenuItem::with_id(app, "open", "Open Glyph", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings…", true, Some("CmdOrCtrl+,"))?;
    let quit = MenuItem::with_id(app, "quit", "Quit Glyph", true, Some("CmdOrCtrl+Q"))?;

    let menu = Menu::with_items(
        app,
        &[
            &record,
            &next,
            &PredefinedMenuItem::separator(app)?,
            &processing,
            &PredefinedMenuItem::separator(app)?,
            &open,
            &settings,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    let tray = TrayIconBuilder::with_id("glyph")
        .icon(Image::from_bytes(ICON_IDLE)?)
        .icon_as_template(true)
        .tooltip("Glyph")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "record" => {
                show_main(app);
                emit(app, "toggle-record", None);
            }
            "open" => show_main(app),
            "settings" => {
                show_main(app);
                emit(app, "settings", None);
            }
            "engine-local" => emit(app, "engine", Some("local")),
            "engine-cloud" => emit(app, "engine", Some("cloud")),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;

    let state = app.state::<TrayState>();
    match state.0.lock() {
        Ok(mut guard) => {
            *guard = Some(Handles {
                tray,
                record,
                next,
                local,
                cloud,
                recording: false,
            })
        }
        Err(e) => tracing::error!("tray state lock poisoned: {e}"),
    }
    Ok(())
}

/// Frontend → tray: reflect recording state, elapsed time, next meeting and
/// the processing engine.
#[tauri::command]
pub fn tray_update(state: State<TrayState>, status: TrayStatus) -> Result<(), String> {
    let mut guard = state.0.lock().map_err(|e| e.to_string())?;
    let Some(h) = guard.as_mut() else {
        return Ok(()); // tray not built (e.g. init failed); nothing to update
    };
    let e = |r: tauri::Result<()>| r.map_err(|e| e.to_string());

    let label = if status.recording {
        format!("Stop recording    {}", fmt_elapsed(status.elapsed_sec))
    } else if status.transcribing {
        "Transcribing…".to_string()
    } else {
        "Start recording".to_string()
    };
    e(h.record.set_text(label))?;
    e(h.record.set_enabled(!status.transcribing))?;

    // Elapsed time next to the icon while recording; nothing otherwise.
    e(h.tray.set_title(if status.recording {
        Some(fmt_elapsed(status.elapsed_sec))
    } else {
        None
    }))?;
    if status.recording != h.recording {
        let bytes = if status.recording { ICON_REC } else { ICON_IDLE };
        let img = Image::from_bytes(bytes).map_err(|e| e.to_string())?;
        e(h.tray.set_icon(Some(img)))?;
        e(h.tray.set_icon_as_template(true))?;
        h.recording = status.recording;
    }

    let next = match (status.next_title.as_deref(), status.next_time.as_deref()) {
        (Some(t), Some(at)) => format!("Next: {}  ·  {at}", truncate(t, 34)),
        (Some(t), None) => format!("Next: {}", truncate(t, 34)),
        _ => "No upcoming meetings".to_string(),
    };
    e(h.next.set_text(next))?;

    let local = status.engine != "cloud";
    e(h.local.set_checked(local))?;
    e(h.cloud.set_checked(!local))?;
    Ok(())
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max - 1).collect();
        format!("{cut}…")
    }
}
