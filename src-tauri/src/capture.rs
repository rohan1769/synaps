//! Quick capture: a small always-on-top window opened by a global shortcut (or `synapse --capture`).
//!
//! * Wayland: the XDG GlobalShortcuts portal (KDE asks once for permission; the user can rebind it
//!   in System Settings). Verified in spike M1.0(b).
//! * X11 / Windows: tauri-plugin-global-shortcut, Ctrl+Alt+Space. macOS: the same plugin, Cmd+Shift+Space.
//! * Any platform: `synapse --capture` (bind it in the desktop's shortcut settings); a running
//!   instance receives it via the single-instance plugin.
//!
//! Captures never fail silently: with no vault open they go to a device-local spool and are
//! imported into the next vault that is opened (FR-13).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use synapse_index::{LocalNow, VaultSession};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const CAPTURE_LABEL: &str = "capture";
/// Preferred trigger offered to the Wayland portal (the user can rebind it in System Settings).
#[cfg(target_os = "linux")]
pub const DEFAULT_TRIGGER: &str = "CTRL+ALT+space";
/// The hotkey registered through tauri-plugin-global-shortcut. macOS uses Cmd+Shift+Space because
/// Ctrl+Option+Space switches the keyboard input source there; the UI shows the same key
/// (`ui/src/platform.ts`).
#[cfg(target_os = "macos")]
pub const HOTKEY: &str = "super+shift+space";
#[cfg(not(target_os = "macos"))]
pub const HOTKEY: &str = "ctrl+alt+space";

pub fn is_wayland() -> bool {
    std::env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland") || std::env::var("WAYLAND_DISPLAY").is_ok()
}

/// Create the (hidden) capture window once at startup; closing it only hides it.
pub fn create_window(app: &AppHandle) -> tauri::Result<()> {
    let win = WebviewWindowBuilder::new(app, CAPTURE_LABEL, WebviewUrl::App("index.html#capture".into()))
        .title("Synapse · Capture")
        .inner_size(640.0, 270.0)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .center()
        .build()?;
    let w = win.clone();
    win.on_window_event(move |e| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = e {
            api.prevent_close();
            let _ = w.hide();
        }
    });
    Ok(())
}

/// Show and focus the capture window.
pub fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(CAPTURE_LABEL) {
        let _ = w.center();
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        // payload: when we started showing (Unix ms), so the window can measure time-to-first-frame
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as f64)
            .unwrap_or(0.0);
        let _ = app.emit_to(CAPTURE_LABEL, "capture-shown", started);
    }
}

pub fn hide(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(CAPTURE_LABEL) {
        let _ = w.hide();
    }
}

/// Register the Wayland portal shortcut in the background; status goes to the log.
#[cfg(target_os = "linux")]
pub fn start_portal_shortcut(app: AppHandle) {
    use ashpd::desktop::CreateSessionOptions;
    use ashpd::desktop::global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut};
    use futures_util::StreamExt;

    tauri::async_runtime::spawn(async move {
        let result: ashpd::Result<()> = async {
            let proxy = GlobalShortcuts::new().await?;
            let session = proxy.create_session(CreateSessionOptions::default()).await?;
            let shortcut =
                NewShortcut::new("quick-capture", "Synapse: quick capture").preferred_trigger(Some(DEFAULT_TRIGGER));
            let bound =
                proxy.bind_shortcuts(&session, &[shortcut], None, BindShortcutsOptions::default()).await?.response()?;
            for s in bound.shortcuts() {
                tracing::info!("quick capture bound via portal: {} → {}", s.id(), s.trigger_description());
            }
            let mut activated = proxy.receive_activated().await?;
            while let Some(ev) = activated.next().await {
                if ev.shortcut_id() == "quick-capture" {
                    show(&app);
                }
            }
            Ok(())
        }
        .await;
        if let Err(e) = result {
            tracing::warn!(
                "global shortcut portal unavailable ({e}); use `synapse --capture` bound to a desktop shortcut"
            );
        }
    });
}

// ---------- offline spool ----------

#[derive(Serialize, Deserialize)]
struct Spooled {
    text: String,
    now: LocalNow,
    source: Option<String>,
}

fn spool_dir() -> Option<PathBuf> {
    synapse_index::app_data_root().ok().map(|d| d.join("capture-spool"))
}

/// Save a capture locally when no vault is open.
pub fn spool(text: &str, now: &LocalNow, source: Option<&str>) -> std::io::Result<()> {
    let dir = spool_dir().ok_or_else(|| std::io::Error::other("no app-data dir"))?;
    std::fs::create_dir_all(&dir)?;
    let entry = Spooled { text: text.to_owned(), now: now.clone(), source: source.map(str::to_owned) };
    let name = format!("{}.json", synapse_core::NoteId::new());
    std::fs::write(dir.join(name), serde_json::to_vec(&entry)?)
}

/// Import spooled captures into `session`; each file is removed only after its capture is written.
pub fn import_spool(session: &mut VaultSession) -> usize {
    let Some(dir) = spool_dir() else { return 0 };
    let Ok(entries) = std::fs::read_dir(&dir) else { return 0 };
    let mut files: Vec<PathBuf> =
        entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    files.sort();
    let mut imported = 0;
    for f in files {
        let Ok(bytes) = std::fs::read(&f) else { continue };
        let Ok(entry) = serde_json::from_slice::<Spooled>(&bytes) else { continue };
        match session.capture(&entry.text, &entry.now, entry.source.as_deref()) {
            Ok(_) => {
                let _ = std::fs::remove_file(&f);
                imported += 1;
            }
            Err(e) => tracing::warn!("could not import spooled capture {}: {e}", f.display()),
        }
    }
    imported
}

/// Temporarily drop "always on top" so a file picker opened from the capture window isn't hidden behind it.
pub fn set_on_top(app: &AppHandle, on: bool) {
    if let Some(w) = app.get_webview_window(CAPTURE_LABEL) {
        let _ = w.set_always_on_top(on);
        if on {
            let _ = w.set_focus();
        }
    }
}
