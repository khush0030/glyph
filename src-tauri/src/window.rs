//! Main-window placement + focus, and close-to-menu-bar (never quits).
//!
//! Launch placement: the window is centred on the monitor under the cursor
//! (the screen the user is looking at), clamped to fit it, then shown,
//! unminimized and focused, so it never opens off-screen or behind other apps
//! on a multi-monitor setup.

use tauri::{AppHandle, CloseRequestApi, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

pub const MAIN_LABEL: &str = "main";

/// A monitor rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// Centre a `win_w x win_h` window on `mon`, shrinking it to fit (with a
/// margin) if the monitor is smaller.
pub fn center_in(mon: Rect, win_w: u32, win_h: u32, margin: u32) -> Rect {
    let w = win_w.min(mon.w.saturating_sub(2 * margin)).max(1);
    let h = win_h.min(mon.h.saturating_sub(2 * margin)).max(1);
    let x = mon.x + (mon.w.saturating_sub(w) / 2) as i32;
    let y = mon.y + (mon.h.saturating_sub(h) / 2) as i32;
    Rect { x, y, w, h }
}

/// Top-right placement for a `w x h` window on `mon`, inset by margins, never
/// pushed past the monitor's left or bottom edge.
pub fn top_right_in(mon: Rect, w: u32, h: u32, right: u32, top: u32) -> (i32, i32) {
    let x = mon.x + mon.w as i32 - w as i32 - right as i32;
    let y = mon.y + top as i32;
    let max_y = mon.y + mon.h.saturating_sub(h) as i32;
    (x.max(mon.x), y.min(max_y).max(mon.y))
}

/// Monitor under the cursor, else the window's current one, else primary.
pub fn target_monitor(app: &AppHandle, win: &WebviewWindow) -> Option<tauri::Monitor> {
    app.cursor_position()
        .ok()
        .and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| win.current_monitor().ok().flatten())
        .or_else(|| win.primary_monitor().ok().flatten())
}

pub fn rect_of(m: &tauri::Monitor) -> Rect {
    Rect {
        x: m.position().x,
        y: m.position().y,
        w: m.size().width,
        h: m.size().height,
    }
}

/// Place (first call only) and bring the main window to the front.
pub fn present_main(app: &AppHandle) {
    let Some(win) = app.get_webview_window(MAIN_LABEL) else {
        tracing::warn!("main window missing");
        return;
    };
    static PLACED: std::sync::Once = std::sync::Once::new();
    PLACED.call_once(|| {
        if let Err(e) = place_main(app, &win) {
            tracing::warn!("main window placement failed: {e}");
        }
    });
    for (what, r) in [
        ("show", win.show()),
        ("unminimize", win.unminimize()),
        ("focus", win.set_focus()),
    ] {
        if let Err(e) = r {
            tracing::warn!("main window {what} failed: {e}");
        }
    }
}

fn place_main(app: &AppHandle, win: &WebviewWindow) -> Result<(), String> {
    let mon = target_monitor(app, win).ok_or("no monitor")?;
    let scale = mon.scale_factor();
    // Size from the logical size, scaled for the *target* monitor (the window's
    // current physical size is in its current monitor's scale).
    let logical = win
        .inner_size()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(win.scale_factor().map_err(|e| e.to_string())?);
    let want_w = (logical.width * scale) as u32;
    let want_h = (logical.height * scale) as u32;
    let r = center_in(rect_of(&mon), want_w, want_h, (24.0 * scale) as u32);
    if r.w != want_w || r.h != want_h {
        win.set_size(PhysicalSize::new(r.w, r.h))
            .map_err(|e| e.to_string())?;
    }
    win.set_position(PhysicalPosition::new(r.x, r.y))
        .map_err(|e| e.to_string())
}

/// Red close button / ⌘W on the main window. Never quits: Glyph lives in the
/// menu bar, so the window is hidden and calendar prompts, join detection and
/// the menu-bar item keep working. While a recording is live the window is
/// minimized instead of hidden, so the meeting keeps recording and stays one
/// Dock click away (the menu-bar item also shows the elapsed time). Quitting
/// is only from the menu-bar item or ⌘Q.
pub fn on_main_close(app: &AppHandle, api: &CloseRequestApi) {
    api.prevent_close();
    let Some(w) = app.get_webview_window(MAIN_LABEL) else { return };
    if crate::audio::is_recording(app) {
        tracing::info!("main close while recording: minimizing, recording continues");
        if let Err(e) = w.minimize() {
            tracing::warn!("minimize failed: {e}");
        }
    } else if let Err(e) = w.hide() {
        tracing::warn!("hide failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON2: Rect = Rect {
        x: 3024,
        y: -200,
        w: 3840,
        h: 2160,
    };

    #[test]
    fn centers_on_secondary_monitor_with_offset_origin() {
        let r = center_in(MON2, 2360, 1560, 48);
        assert_eq!(
            r,
            Rect {
                x: 3024 + 740,
                y: -200 + 300,
                w: 2360,
                h: 1560
            }
        );
    }

    #[test]
    fn shrinks_to_fit_small_monitor() {
        let small = Rect { x: 0, y: 0, w: 1280, h: 720 };
        let r = center_in(small, 2360, 1560, 24);
        assert_eq!(r, Rect { x: 24, y: 24, w: 1232, h: 672 });
    }

    #[test]
    fn top_right_stays_on_monitor() {
        assert_eq!(
            top_right_in(MON2, 720, 336, 32, 88),
            (3024 + 3840 - 720 - 32, -200 + 88)
        );
        let tiny = Rect { x: 0, y: 0, w: 300, h: 200 };
        assert_eq!(top_right_in(tiny, 720, 336, 32, 88), (0, 0));
    }
}
