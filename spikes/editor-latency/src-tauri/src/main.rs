//! Spike M1.0(a)+(b): CodeMirror latency in Tauri's WebView, and a Wayland-compatible global
//! quick-capture shortcut via the XDG GlobalShortcuts portal (KDE Plasma 6 implements it).
//! Throwaway code: findings go to docs/implementation/spikes/.

use std::time::{SystemTime, UNIX_EPOCH};

use ashpd::desktop::CreateSessionOptions;
use ashpd::desktop::global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut};
use futures_util::StreamExt;
use serde_json::json;
use tauri::{AppHandle, Emitter};

/// Display/graphics environment, saved alongside the measurements.
#[tauri::command]
fn env_info() -> serde_json::Value {
    let var = |k: &str| std::env::var(k).ok();
    let nvidia = std::fs::read_to_string("/proc/driver/nvidia/version")
        .ok()
        .and_then(|s| s.lines().next().map(str::to_owned));
    json!({
        "XDG_SESSION_TYPE": var("XDG_SESSION_TYPE"),
        "XDG_CURRENT_DESKTOP": var("XDG_CURRENT_DESKTOP"),
        "WAYLAND_DISPLAY": var("WAYLAND_DISPLAY").is_some(),
        "GDK_BACKEND": var("GDK_BACKEND"),
        "WEBKIT_DISABLE_DMABUF_RENDERER": var("WEBKIT_DISABLE_DMABUF_RENDERER"),
        "WEBKIT_DISABLE_COMPOSITING_MODE": var("WEBKIT_DISABLE_COMPOSITING_MODE"),
        "__NV_DISABLE_EXPLICIT_SYNC": var("__NV_DISABLE_EXPLICIT_SYNC"),
        "nvidia_driver": nvidia,
    })
}

static LAUNCH: std::sync::LazyLock<u64> =
    std::sync::LazyLock::new(|| SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));

/// Save results next to the spike so they can be reviewed later.
#[tauri::command]
fn save_results(json: String) -> Result<String, String> {
    // One file per app launch (overwritten by autosave every few seconds).
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../results-{}.json", *LAUNCH));
    std::fs::write(&path, json).map_err(|e| e.to_string())?;
    Ok(path.canonicalize().unwrap_or(path).display().to_string())
}

/// Register the quick-capture shortcut through the portal and forward activations to the UI.
#[tauri::command]
fn start_shortcut(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let status = |msg: String| {
            let _ = app.emit("shortcut-status", msg);
        };
        if std::env::var("XDG_SESSION_TYPE").as_deref() != Ok("wayland") {
            status("not a Wayland session; the portal path is what this spike tests".into());
            return;
        }
        status("connecting to XDG GlobalShortcuts portal…".into());
        match bind_and_listen(&app, &status).await {
            Ok(()) => status("activation stream ended".into()),
            Err(e) => status(format!("FAILED: {e}")),
        }
    });
}

async fn bind_and_listen(app: &AppHandle, status: &impl Fn(String)) -> ashpd::Result<()> {
    let proxy = GlobalShortcuts::new().await?;
    let session = proxy.create_session(CreateSessionOptions::default()).await?;
    let shortcut = NewShortcut::new("quick-capture", "Synapse: quick capture").preferred_trigger(Some("CTRL+ALT+space"));
    status("requesting binding (KDE may show a confirmation dialog)…".into());
    let response =
        proxy.bind_shortcuts(&session, &[shortcut], None, BindShortcutsOptions::default()).await?.response()?;
    let bound: Vec<String> =
        response.shortcuts().iter().map(|s| format!("{} → {}", s.id(), s.trigger_description())).collect();
    status(format!("bound: {} — press it from any app", bound.join(", ")));
    let mut activated = proxy.receive_activated().await?;
    while let Some(event) = activated.next().await {
        let _ = app.emit("shortcut-activated", event.shortcut_id().to_owned());
    }
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![env_info, save_results, start_shortcut])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
