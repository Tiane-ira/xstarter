mod commands;
mod db;
mod error;
mod models;
mod platform;
mod services;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::http::Response;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalPosition, Manager, Position, WebviewWindow, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::db::Database;
use crate::error::AppError;
use crate::platform::{create_platform_adapter, PlatformAdapter};
use crate::services::app_scanner::AppScannerService;
use crate::services::clipboard::ClipboardService;
use crate::services::plugin_manager::PluginManager;

pub const CLIPBOARD_PLUGIN_ID: &str = "builtin.clipboard";
#[cfg(target_os = "macos")]
pub const DEFAULT_CLIPBOARD_HOTKEY: &str = "Alt+Shift+V";
#[cfg(not(target_os = "macos"))]
pub const DEFAULT_CLIPBOARD_HOTKEY: &str = "Ctrl+Shift+V";

#[derive(Default)]
pub struct RegisteredShortcuts {
    pub launcher: Option<Shortcut>,
    pub clipboard: Option<Shortcut>,
}

pub struct AppState {
    pub db: Arc<Database>,
    pub platform: Arc<Box<dyn PlatformAdapter>>,
    pub apps: Arc<AppScannerService>,
    pub clipboard: Arc<ClipboardService>,
    pub plugins: Arc<PluginManager>,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub suppress_blur_hide: AtomicBool,
    pub shortcuts: Mutex<RegisteredShortcuts>,
}

/// Reference height of the expanded launcher (8 results / plugin view) used to anchor
/// the window top edge so the expanded launcher sits vertically centered and the search
/// bar never jumps vertically while typing.
const EXPANDED_REFERENCE_HEIGHT: f64 = 540.0;

pub fn position_launcher_window(win: &WebviewWindow, target_width: Option<f64>) {
    let monitor = win
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| win.primary_monitor().ok().flatten());

    let Some(monitor) = monitor else {
        let _ = win.center();
        return;
    };

    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    let work_x = work.position.x as f64 / scale;
    let work_y = work.position.y as f64 / scale;
    let work_w = work.size.width as f64 / scale;
    let work_h = work.size.height as f64 / scale;

    let width = target_width.unwrap_or_else(|| {
        win.outer_size()
            .map(|s| s.width as f64 / scale)
            .unwrap_or(720.0)
    });

    let x = work_x + ((work_w - width) / 2.0).max(0.0);
    let y = work_y + ((work_h - EXPANDED_REFERENCE_HEIGHT) / 2.0).max(28.0);
    let _ = win.set_position(Position::Logical(LogicalPosition::new(x, y)));
}

pub fn show_launcher_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let visible = win.is_visible().unwrap_or(false);
        if !visible {
            position_launcher_window(&win, None);
            let _ = win.show();
        }
        let _ = win.set_focus();
        let _ = app.emit("xstarter://window-shown", ());
    }
}

pub fn toggle_launcher_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let visible = win.is_visible().unwrap_or(false);
        if visible {
            let _ = win.hide();
        } else {
            position_launcher_window(&win, None);
            let _ = win.show();
            let _ = win.set_focus();
            let _ = app.emit("xstarter://window-shown", ());
        }
    }
}

pub fn toggle_clipboard_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let visible = win.is_visible().unwrap_or(false);
        let focused = win.is_focused().unwrap_or(false);
        if visible && focused {
            let _ = app.emit("xstarter://open-clipboard", true);
        } else {
            if !visible {
                position_launcher_window(&win, Some(780.0));
            }
            let _ = win.show();
            let _ = win.set_focus();
            let _ = app.emit("xstarter://open-clipboard", false);
        }
    }
}

pub fn extract_clipboard_hotkey(config: &serde_json::Value) -> String {
    match config.get("hotkey") {
        Some(serde_json::Value::String(s)) => s.trim().to_string(),
        Some(serde_json::Value::Null) => String::new(),
        _ => DEFAULT_CLIPBOARD_HOTKEY.to_string(),
    }
}

pub fn get_clipboard_shortcut_config(db: &Database) -> (bool, String) {
    let state = db
        .get_all_plugin_states()
        .ok()
        .and_then(|list| list.into_iter().find(|s| s.plugin_id == CLIPBOARD_PLUGIN_ID));
    match state {
        Some(st) => (st.enabled, extract_clipboard_hotkey(&st.config)),
        None => (true, DEFAULT_CLIPBOARD_HOTKEY.to_string()),
    }
}

pub fn apply_launcher_shortcut(
    app: &AppHandle,
    state: &AppState,
    hotkey: &str,
) -> Result<String, AppError> {
    let trimmed = hotkey.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::Shortcut("Shortcut cannot be empty".to_string()));
    }
    if !crate::platform::is_global_shortcut_supported() {
        return Err(AppError::Shortcut(
            "Wayland sessions do not support direct global shortcut registration. Bind `xstarter --toggle` in your desktop environment settings.".to_string(),
        ));
    }
    let parsed: Shortcut = trimmed
        .parse()
        .map_err(|e| AppError::Shortcut(format!("Invalid shortcut '{trimmed}': {e}")))?;

    let mut guard = state
        .shortcuts
        .lock()
        .map_err(|e| AppError::Internal(e.to_string()))?;

    if guard.clipboard == Some(parsed) {
        return Err(AppError::Shortcut(format!(
            "Shortcut '{trimmed}' conflicts with clipboard shortcut"
        )));
    }
    if guard.launcher == Some(parsed) {
        return Ok(trimmed);
    }

    let gs = app.global_shortcut();
    let prev = guard.launcher;
    if let Some(old) = prev {
        let _ = gs.unregister(old);
    }
    if let Err(err) = gs.register(parsed) {
        if let Some(old) = prev {
            let _ = gs.register(old);
        }
        return Err(AppError::Shortcut(format!(
            "Failed to register '{trimmed}' (may conflict with another app): {err}"
        )));
    }
    guard.launcher = Some(parsed);
    Ok(trimmed)
}

pub fn apply_clipboard_shortcut(
    app: &AppHandle,
    state: &AppState,
    enabled: bool,
    hotkey: &str,
) -> Result<(), AppError> {
    let trimmed = hotkey.trim();
    let mut guard = state
        .shortcuts
        .lock()
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let gs = app.global_shortcut();

    if !enabled || trimmed.is_empty() {
        if let Some(old) = guard.clipboard.take() {
            let _ = gs.unregister(old);
        }
        return Ok(());
    }

    if !crate::platform::is_global_shortcut_supported() {
        return Err(AppError::Shortcut(
            "Wayland sessions do not support direct global shortcut registration. Bind `xstarter --clipboard` in your desktop environment settings.".to_string(),
        ));
    }

    let parsed: Shortcut = trimmed
        .parse()
        .map_err(|e| AppError::Shortcut(format!("Invalid shortcut '{trimmed}': {e}")))?;

    if guard.launcher == Some(parsed) {
        return Err(AppError::Shortcut(format!(
            "Shortcut '{trimmed}' conflicts with launcher shortcut"
        )));
    }
    if guard.clipboard == Some(parsed) {
        return Ok(());
    }

    let prev = guard.clipboard;
    if let Some(old) = prev {
        let _ = gs.unregister(old);
    }
    if let Err(err) = gs.register(parsed) {
        if let Some(old) = prev {
            let _ = gs.register(old);
        }
        return Err(AppError::Shortcut(format!(
            "Failed to register '{trimmed}' (may conflict with another app): {err}"
        )));
    }
    guard.clipboard = Some(parsed);
    Ok(())
}

fn handle_global_shortcut(app: &AppHandle, triggered: Shortcut) {
    let state = app.state::<AppState>();
    let (is_launcher, is_clipboard) = {
        let guard = state.shortcuts.lock().unwrap_or_else(|e| e.into_inner());
        (
            guard.launcher == Some(triggered),
            guard.clipboard == Some(triggered),
        )
    };
    if is_clipboard {
        toggle_clipboard_window(app);
    } else if is_launcher {
        toggle_launcher_window(app);
    }
}

pub fn show_launcher_settings(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        position_launcher_window(&win, Some(780.0));
        let _ = win.show();
        let _ = win.set_focus();
        let _ = app.emit("xstarter://open-settings", ());
    }
}

pub fn show_launcher_about(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        position_launcher_window(&win, Some(780.0));
        let _ = win.show();
        let _ = win.set_focus();
        let _ = app.emit("xstarter://open-about", ());
    }
}

fn parse_xplugin_uri(uri: &tauri::http::Uri) -> Option<(String, String)> {
    let host = uri.host().unwrap_or("");
    let raw_path = uri.path().trim_start_matches('/');
    if host.is_empty() || host.eq_ignore_ascii_case("xplugin.localhost") {
        let mut parts = raw_path.splitn(2, '/');
        let plugin_id = parts.next()?.to_string();
        let rel = parts.next().unwrap_or("index.html").to_string();
        Some((plugin_id, if rel.is_empty() { "index.html".to_string() } else { rel }))
    } else {
        let rel = if raw_path.is_empty() {
            "index.html".to_string()
        } else {
            raw_path.to_string()
        };
        Some((host.to_string(), rel))
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if argv.iter().any(|a| a == "--clipboard") {
                toggle_clipboard_window(app);
            } else if argv.iter().any(|a| a == "--settings") {
                show_launcher_settings(app);
            } else if argv.iter().any(|a| a == "--toggle") {
                toggle_launcher_window(app);
            } else {
                show_launcher_window(app);
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        handle_global_shortcut(app, *shortcut);
                    }
                })
                .build(),
        )
        .register_uri_scheme_protocol("xplugin", |ctx, request| {
            let app = ctx.app_handle();
            let state = app.state::<AppState>();
            let Some((plugin_id, rel_path)) = parse_xplugin_uri(request.uri()) else {
                return Response::builder()
                    .status(400)
                    .body(b"Invalid xplugin URI".to_vec())
                    .unwrap();
            };
            match state.plugins.resolve_asset(&plugin_id, &rel_path) {
                Ok((bytes, mime)) => Response::builder()
                    .status(200)
                    .header("Content-Type", mime)
                    .header("Access-Control-Allow-Origin", "*")
                    .body(bytes)
                    .unwrap(),
                Err(err) => Response::builder()
                    .status(404)
                    .header("Content-Type", "text/plain; charset=utf-8")
                    .body(err.to_string().into_bytes())
                    .unwrap(),
            }
        })
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .expect("failed to resolve app data dir");
            let cache_dir = app
                .path()
                .app_cache_dir()
                .unwrap_or_else(|_| data_dir.join("cache"));

            std::fs::create_dir_all(&data_dir)?;
            std::fs::create_dir_all(&cache_dir)?;

            let db = Arc::new(Database::open(&data_dir.join("xstarter.db"))?);
            let platform = Arc::new(create_platform_adapter());
            let apps = Arc::new(AppScannerService::new(
                Arc::clone(&db),
                Arc::clone(&platform),
                cache_dir.join("icons"),
            ));
            let clipboard = Arc::new(ClipboardService::new(
                Arc::clone(&db),
                data_dir.join("clipboard_images"),
            ));
            let plugins = Arc::new(PluginManager::new(data_dir.join("plugins")));

            let settings = db.get_settings().unwrap_or_default();

            let state = AppState {
                db: Arc::clone(&db),
                platform,
                apps: Arc::clone(&apps),
                clipboard: Arc::clone(&clipboard),
                plugins,
                data_dir,
                cache_dir,
                suppress_blur_hide: AtomicBool::new(false),
                shortcuts: Mutex::new(RegisteredShortcuts::default()),
            };
            app.manage(state);

            // Register saved global shortcuts (launcher default Alt+Space, clipboard default Ctrl+Shift+V)
            {
                let app_state = app.state::<AppState>();
                let _ = apply_launcher_shortcut(app.handle(), &app_state, &settings.hotkey);
                let (cb_enabled, cb_hotkey) = get_clipboard_shortcut_config(&db);
                let _ = apply_clipboard_shortcut(app.handle(), &app_state, cb_enabled, &cb_hotkey);
            }

            // Start background clipboard watcher
            clipboard.start_watcher(app.handle().clone());

            // Kick off background application scan so cache is always fresh
            let apps_bg = Arc::clone(&apps);
            let handle_bg = app.handle().clone();
            std::thread::spawn(move || {
                if apps_bg.refresh_index().is_ok() {
                    let _ = handle_bg.emit("xstarter://apps-updated", ());
                }
            });

            // On macOS, run as a menu-bar accessory launcher (hidden from Dock & Cmd+Tab)
            #[cfg(target_os = "macos")]
            {
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            }

            // Build system tray icon & menu
            let toggle_i = MenuItem::with_id(app, "toggle", "显示 / 隐藏 xstarter", true, None::<&str>)?;
            let settings_i = MenuItem::with_id(app, "settings", "设置与插件管理", true, None::<&str>)?;
            let about_i = MenuItem::with_id(app, "about", "关于与检查更新", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "退出 xstarter", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&toggle_i, &settings_i, &about_i, &quit_i])?;

            let tray_tooltip = format!("xstarter ({})", settings.hotkey);
            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip(&tray_tooltip)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "toggle" => toggle_launcher_window(app),
                    "settings" => show_launcher_settings(app),
                    "about" => show_launcher_about(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        toggle_launcher_window(tray.app_handle());
                    }
                });

            #[cfg(target_os = "macos")]
            {
                tray_builder = tray_builder.icon_as_template(true);
            }

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _tray = tray_builder.build(app)?;

            // Position launcher at ergonomic upper-center anchor; hide if launched via OS autostart
            let is_autostart = std::env::args().any(|a| a == "--autostart");
            if let Some(win) = app.get_webview_window("main") {
                #[cfg(target_os = "macos")]
                crate::platform::macos::configure_launcher_window(&win);

                position_launcher_window(&win, Some(720.0));
                if is_autostart {
                    let _ = win.hide();
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Focused(false) = event {
                let app = window.app_handle();
                let state = app.state::<AppState>();
                if state.suppress_blur_hide.load(Ordering::SeqCst) {
                    return;
                }
                let should_hide = state
                    .db
                    .get_settings()
                    .map(|s| s.hide_on_blur)
                    .unwrap_or(true);
                if should_hide {
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_info,
            commands::get_settings,
            commands::update_settings,
            commands::update_global_shortcut,
            commands::set_window_size,
            commands::hide_main_window,
            commands::set_suppress_blur_hide,
            commands::list_external_plugins,
            commands::reload_external_plugins,
            commands::get_plugin_states,
            commands::set_plugin_enabled,
            commands::update_plugin_state,
            commands::import_plugin_dir,
            commands::import_plugin_archive,
            commands::uninstall_external_plugin,
            commands::read_plugin_worker_script,
            commands::plugin_bridge_call,
            commands::list_apps,
            commands::refresh_apps,
            commands::launch_app,
            commands::add_manual_app,
            commands::delete_manual_app,
            commands::read_image_data_url,
            commands::list_clipboard_items,
            commands::select_clipboard_item,
            commands::toggle_pin_clipboard_item,
            commands::delete_clipboard_item,
            commands::clear_clipboard_history,
            commands::write_clipboard_text,
            commands::execute_system_command,
            commands::open_external_url,
            commands::open_app_dir,
            commands::record_usage,
            commands::get_usage_stats,
        ])
        .run(tauri::generate_context!())
        .expect("error while running xstarter");
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn default_clipboard_hotkey_parses() {
        assert!(DEFAULT_CLIPBOARD_HOTKEY.parse::<Shortcut>().is_ok());
    }

    #[test]
    fn extract_clipboard_hotkey_handles_default_empty_and_custom() {
        assert_eq!(extract_clipboard_hotkey(&json!({})), DEFAULT_CLIPBOARD_HOTKEY);
        assert_eq!(
            extract_clipboard_hotkey(&json!({ "maxItems": 300 })),
            DEFAULT_CLIPBOARD_HOTKEY
        );
        assert_eq!(extract_clipboard_hotkey(&json!({ "hotkey": "" })), "");
        assert_eq!(extract_clipboard_hotkey(&json!({ "hotkey": "   " })), "");
        assert_eq!(extract_clipboard_hotkey(&json!({ "hotkey": null })), "");
        assert_eq!(
            extract_clipboard_hotkey(&json!({ "hotkey": " Ctrl+Alt+V " })),
            "Ctrl+Alt+V"
        );
    }
}
