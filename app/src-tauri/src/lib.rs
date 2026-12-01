//! SpeedPull desktop app: Tauri commands and tray over `speedpull-manager`.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

mod messages;
mod register;

use serde::Serialize;
use speedpull_core::netif::{NetKind, list_networks as nets};
use speedpull_manager::{Item, Manager, Settings, Snapshot};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager as _, State, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::mpsc;

struct AppState {
    mgr: Manager,
    settings_path: PathBuf,
}

/// `%APPDATA%\SpeedPull` / `%LOCALAPPDATA%\SpeedPull` (state.db is shared with the CLI).
fn data_dir(env: &str) -> PathBuf {
    std::env::var_os(env).map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("SpeedPull")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NetworkDto {
    id: String,
    name: String,
    kind: &'static str,
    metered: bool,
}

#[tauri::command]
async fn add_download(state: State<'_, AppState>, url: String) -> Result<i64, String> {
    let url = url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("Only http:// and https:// links are supported".into());
    }
    state.mgr.add(url).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn pause(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    state.mgr.pause(id).await;
    Ok(())
}

#[tauri::command]
async fn resume(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    state.mgr.resume(id).await;
    Ok(())
}

#[tauri::command]
async fn cancel(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    state.mgr.cancel(id).await;
    Ok(())
}

#[tauri::command]
async fn remove(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    state.mgr.remove(id).await;
    Ok(())
}

#[tauri::command]
fn list(state: State<'_, AppState>) -> Vec<Item> {
    state.mgr.list()
}

fn item_path(state: &AppState, id: i64) -> Result<PathBuf, String> {
    state.mgr.list().into_iter().find(|i| i.id == id).map(|i| i.path).ok_or_else(|| "not found".into())
}

#[tauri::command]
fn open_file(app: AppHandle, state: State<'_, AppState>, id: i64) -> Result<(), String> {
    let p = item_path(&state, id)?;
    app.opener().open_path(p.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn open_folder(app: AppHandle, state: State<'_, AppState>, id: i64) -> Result<(), String> {
    let p = item_path(&state, id)?;
    app.opener().reveal_item_in_dir(p).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> Settings {
    state.mgr.settings()
}

#[tauri::command]
fn set_settings(app: AppHandle, state: State<'_, AppState>, settings: Settings) -> Result<(), String> {
    settings.save(&state.settings_path).map_err(|e| e.to_string())?;
    let auto = app.autolaunch();
    let _ = if settings.autostart { auto.enable() } else { auto.disable() };
    state.mgr.set_settings(settings);
    Ok(())
}

#[tauri::command]
fn list_networks() -> Vec<NetworkDto> {
    nets()
        .into_iter()
        .map(|n| NetworkDto {
            id: n.id,
            name: n.name,
            kind: match n.kind {
                NetKind::Ethernet => "ethernet",
                NetKind::WiFi => "wiFi",
                NetKind::Cellular => "cellular",
                NetKind::Other => "other",
            },
            metered: n.metered,
        })
        .collect()
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Answers one message from the browser extension (through speedpull-host.exe).
async fn handle_message(app: &AppHandle, msg: Value) -> Value {
    match msg["type"].as_str() {
        Some("ping") => json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") }),
        Some("add") => match messages::to_request(&msg) {
            Ok(req) => match app.state::<AppState>().mgr.add_with(req).await {
                Ok(id) => json!({ "ok": true, "id": id }),
                Err(e) => json!({ "ok": false, "error": e.to_string() }),
            },
            Err(e) => json!({ "ok": false, "error": e }),
        },
        _ => json!({ "ok": false, "error": "unknown message" }),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Must be first: a second launch (e.g. by the browser host) hands over to this one.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if !args.iter().any(|a| a == "--background") {
                show_main(app);
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .setup(|app| {
            let settings_path = data_dir("APPDATA").join("settings.json");
            let settings = Settings::load(&settings_path);
            let (tx, mut rx) = mpsc::channel::<Snapshot>(8);
            let mgr = tauri::async_runtime::block_on(Manager::open(
                &data_dir("LOCALAPPDATA").join("state.db"),
                settings,
                tx,
            ))?;
            app.manage(AppState { mgr, settings_path });

            // The window starts hidden; started by the browser host (--background) it stays in the tray.
            if !std::env::args().any(|a| a == "--background") {
                show_main(app.handle());
            }

            // Browser extension hand-off: register the native host for this user, then answer on the pipe.
            if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from))
                && let Err(e) =
                    register::register_all(&data_dir("LOCALAPPDATA").join("host"), &dir.join("speedpull-host.exe"))
            {
                eprintln!("native host registration failed: {e}");
            }
            let h = app.handle().clone();
            let handler: speedpull_host::Handler = Arc::new(move |msg: Value| {
                let h = h.clone();
                Box::pin(async move { handle_message(&h, msg).await })
            });
            tauri::async_runtime::spawn(async move {
                if let Err(e) = speedpull_host::serve(speedpull_host::pipe_name(), handler).await {
                    eprintln!("browser pipe stopped: {e}");
                }
            });

            let show = MenuItem::with_id(app, "show", "Show SpeedPull", true, None::<&str>)?;
            let pause_all = MenuItem::with_id(app, "pause_all", "Pause all", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &pause_all, &quit])?;
            let tray = TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().expect("bundled icon").clone())
                .tooltip("SpeedPull")
                .menu(&menu)
                .on_menu_event(|app, e| match e.id.as_ref() {
                    "show" => show_main(app),
                    "pause_all" => {
                        // Also pauses queued items, so nothing starts in place of the paused ones.
                        tauri::async_runtime::block_on(app.state::<AppState>().mgr.pause_all());
                    }
                    "quit" => {
                        // Running downloads stay marked running and resume on next start.
                        tauri::async_runtime::block_on(app.state::<AppState>().mgr.shutdown());
                        app.exit(0);
                    }
                    _ => {}
                })
                .build(app)?;

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                while let Some(s) = rx.recv().await {
                    let tip = if s.items.is_empty() {
                        "SpeedPull".to_string()
                    } else {
                        format!("SpeedPull — {:.1} MB/s", s.total_bps / 1e6)
                    };
                    let _ = tray.set_tooltip(Some(tip));
                    let _ = handle.emit("progress", &s);
                }
            });
            Ok(())
        })
        .on_window_event(|w, e| {
            if let WindowEvent::CloseRequested { api, .. } = e
                && w.state::<AppState>().mgr.settings().close_to_tray
            {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            add_download,
            pause,
            resume,
            cancel,
            remove,
            list,
            open_file,
            open_folder,
            get_settings,
            set_settings,
            list_networks
        ])
        .run(tauri::generate_context!())
        .expect("error while running SpeedPull");
}
