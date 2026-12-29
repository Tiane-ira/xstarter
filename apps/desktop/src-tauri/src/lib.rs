mod commands;
mod db;
mod error;
mod models;
mod platform;
mod services;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::http::Response;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalPosition, Manager, Monitor, Position, WebviewWindow, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;
#[cfg(target_os = "linux")]
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::db::Database;
use crate::error::AppError;
use crate::platform::{create_platform_adapter, PlatformAdapter};
use crate::services::app_scanner::AppScannerService;
use crate::services::clipboard::ClipboardService;
use crate::services::plugin_manager::PluginManager;

pub const APPLICATION_PLUGIN_ID: &str = "builtin.application";
pub const CLIPBOARD_PLUGIN_ID: &str = "builtin.clipboard";
pub const MAIN_TRAY_ID: &str = "main-tray";
#[cfg(target_os = "macos")]
pub const DEFAULT_CLIPBOARD_HOTKEY: &str = "Alt+Shift+V";
#[cfg(not(target_os = "macos"))]
pub const DEFAULT_CLIPBOARD_HOTKEY: &str = "Ctrl+Shift+V";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchAction {
    Autostart,
    Show,
    Toggle,
    Clipboard,
    Settings,
}

pub fn parse_launch_action<I, S>(args: I) -> LaunchAction
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut is_autostart = false;
    for raw in args {
        match raw.as_ref() {
            "--clipboard" => return LaunchAction::Clipboard,
            "--settings" => return LaunchAction::Settings,
            "--toggle" => return LaunchAction::Toggle,
            "--autostart" | "--hidden" | "--minimized" => is_autostart = true,
            _ => {}
        }
    }
    if is_autostart {
        LaunchAction::Autostart
    } else {
        LaunchAction::Show
    }
}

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
    pub last_blur_hide: Mutex<Option<Instant>>,
    pub pending_initial_view: Mutex<Option<String>>,
}

/// Reference height of the expanded launcher (8 results / plugin view) used to anchor
/// the window top edge so the expanded launcher sits vertically centered and the search
/// bar never jumps vertically while typing.
const EXPANDED_REFERENCE_HEIGHT: f64 = 540.0;

fn resolve_target_monitor(win: &WebviewWindow) -> Option<Monitor> {
    if let (Ok(cursor), Ok(monitors)) = (win.cursor_position(), win.available_monitors()) {
        for monitor in monitors {
            let pos = monitor.position();
            let size = monitor.size();
            let left = pos.x as f64;
            let top = pos.y as f64;
            let right = left + size.width as f64;
            let bottom = top + size.height as f64;
            if cursor.x >= left && cursor.x < right && cursor.y >= top && cursor.y < bottom {
                return Some(monitor);
            }
        }
    }
    win.current_monitor()
        .ok()
        .flatten()
        .or_else(|| win.primary_monitor().ok().flatten())
}

pub fn position_launcher_window(win: &WebviewWindow, target_width: Option<f64>) {
    let Some(monitor) = resolve_target_monitor(win) else {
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

fn present_launcher_window(app: &AppHandle, target_width: Option<f64>) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    let visible = win.is_visible().unwrap_or(false);
    let _ = win.unminimize();
    if !visible {
        position_launcher_window(&win, target_width);
        let _ = win.show();
        if let Some(state) = app.try_state::<AppState>() {
            state.apps.notify_check_now();
        }
    }
    let _ = win.set_focus();

    // On Linux GTK/tao, `win.show()` queues `WindowRequest::Visible(true)` asynchronously while
    // `win.set_focus()` checks `self.window.get_visible()` synchronously and drops the focus call
    // if the window was hidden. Re-assert focus on the main thread right after GTK maps it.
    #[cfg(target_os = "linux")]
    if !visible {
        let app_clone = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(35));
            let app_inner = app_clone.clone();
            let _ = app_clone.run_on_main_thread(move || {
                if let Some(w) = app_inner.get_webview_window("main") {
                    if w.is_visible().unwrap_or(false) {
                        let _ = w.set_focus();
                    }
                }
            });
        });
    }
}

pub fn show_launcher_window(app: &AppHandle) {
    present_launcher_window(app, None);
    let _ = app.emit("xstarter://window-shown", ());
}

pub fn toggle_launcher_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let visible = win.is_visible().unwrap_or(false);
        let focused = win.is_focused().unwrap_or(false);
        if visible && focused {
            let _ = win.hide();
        } else {
            present_launcher_window(app, None);
            let _ = app.emit("xstarter://window-shown", ());
        }
    }
}

pub fn toggle_launcher_from_tray(app: &AppHandle) {
    let state = app.state::<AppState>();
    let just_hidden_by_blur = state
        .last_blur_hide
        .lock()
        .ok()
        .and_then(|mut g| {
            let recent = g
                .map(|t| t.elapsed() < Duration::from_millis(300))
                .unwrap_or(false);
            if recent {
                *g = None;
            }
            Some(recent)
        })
        .unwrap_or(false);

    if just_hidden_by_blur {
        return;
    }

    if let Some(win) = app.get_webview_window("main") {
        if win.is_visible().unwrap_or(false) {
            let _ = win.hide();
        } else {
            show_launcher_window(app);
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
            present_launcher_window(app, Some(780.0));
            let _ = app.emit("xstarter://open-clipboard", false);
        }
    }
}

fn format_shortcut_for_tray(hotkey: &str, is_macos: bool) -> String {
    let trimmed = hotkey.trim();
    if trimmed.is_empty() || !is_macos {
        return trimmed.to_string();
    }
    trimmed
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|part| match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => "⌃".to_string(),
            "alt" | "option" => "⌥".to_string(),
            "shift" => "⇧".to_string(),
            "super" | "meta" | "cmd" | "command" => "⌘".to_string(),
            "space" => "Space".to_string(),
            _ => part.to_string(),
        })
        .collect::<Vec<_>>()
        .join("")
}

pub fn format_tray_tooltip(hotkey: &str, global_shortcuts_supported: bool, is_macos: bool) -> String {
    if !global_shortcuts_supported {
        return "xstarter".to_string();
    }
    let formatted = format_shortcut_for_tray(hotkey, is_macos);
    if formatted.is_empty() {
        "xstarter".to_string()
    } else {
        format!("xstarter ({formatted})")
    }
}

fn build_tray_menu(app: &AppHandle, language: &str) -> tauri::Result<Menu<tauri::Wry>> {
    let is_en = language.eq_ignore_ascii_case("en-US");
    let toggle_i = MenuItem::with_id(
        app,
        "toggle",
        if is_en { "Show / Hide xstarter" } else { "显示 / 隐藏 xstarter" },
        true,
        None::<&str>,
    )?;
    let settings_i = MenuItem::with_id(
        app,
        "settings",
        if is_en { "Settings & Plugins" } else { "设置与插件管理" },
        true,
        None::<&str>,
    )?;
    let about_i = MenuItem::with_id(
        app,
        "about",
        if is_en { "About & Updates" } else { "关于与检查更新" },
        true,
        None::<&str>,
    )?;
    let quit_i = MenuItem::with_id(
        app,
        "quit",
        if is_en { "Quit xstarter" } else { "退出 xstarter" },
        true,
        None::<&str>,
    )?;
    Menu::with_items(app, &[&toggle_i, &settings_i, &about_i, &quit_i])
}

pub fn refresh_tray_ui(app: &AppHandle, settings: &crate::models::AppSettings) {
    if let Some(tray) = app.tray_by_id(MAIN_TRAY_ID) {
        if let Ok(menu) = build_tray_menu(app, &settings.language) {
            let _ = tray.set_menu(Some(menu));
        }
        let tooltip = format_tray_tooltip(
            &settings.hotkey,
            crate::platform::is_global_shortcut_supported(),
            cfg!(target_os = "macos"),
        );
        let _ = tray.set_tooltip(Some(tooltip));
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
    present_launcher_window(app, Some(780.0));
    let _ = app.emit("xstarter://open-settings", ());
}

pub fn show_launcher_about(app: &AppHandle) {
    present_launcher_window(app, Some(780.0));
    let _ = app.emit("xstarter://open-about", ());
}

fn parse_xplugin_uri(uri: &tauri::http::Uri) -> Option<(String, String)> {
    let host = uri.host().unwrap_or("");
    let raw_path = uri.path().trim_start_matches('/');
    if host.is_empty()
        || host.eq_ignore_ascii_case("xplugin.localhost")
        || host.eq_ignore_ascii_case("localhost")
    {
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
            match parse_launch_action(argv.iter().skip(1)) {
                LaunchAction::Clipboard => toggle_clipboard_window(app),
                LaunchAction::Settings => show_launcher_settings(app),
                LaunchAction::Toggle => toggle_launcher_window(app),
                // Duplicate autostart invocation while already running: stay silent in tray
                LaunchAction::Autostart => {}
                LaunchAction::Show => show_launcher_window(app),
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
            let launch_action = parse_launch_action(std::env::args().skip(1));
            let initial_view = match launch_action {
                LaunchAction::Clipboard => Some("clipboard".to_string()),
                LaunchAction::Settings => Some("settings".to_string()),
                _ => None,
            };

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
                last_blur_hide: Mutex::new(None),
                pending_initial_view: Mutex::new(initial_view),
            };
            app.manage(state);

            // Keep Linux user-space runtime autostart entry in sync if autostart is enabled
            #[cfg(target_os = "linux")]
            if app.autolaunch().is_enabled().unwrap_or(false) {
                crate::platform::linux::patch_autostart_entry_for_runtime();
            }

            // Register saved global shortcuts (launcher default Alt+Space, clipboard default Ctrl+Shift+V)
            {
                let app_state = app.state::<AppState>();
                let _ = apply_launcher_shortcut(app.handle(), &app_state, &settings.hotkey);
                let (cb_enabled, cb_hotkey) = get_clipboard_shortcut_config(&db);
                let _ = apply_clipboard_shortcut(app.handle(), &app_state, cb_enabled, &cb_hotkey);
            }

            // Start background clipboard watcher
            clipboard.start_watcher(app.handle().clone());

            // Start background application index watcher (initial scan + auto-detect newly installed apps)
            apps.start_watcher(app.handle().clone());

            // On macOS, run as a menu-bar accessory launcher (hidden from Dock & Cmd+Tab)
            #[cfg(target_os = "macos")]
            {
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            }

            // Build system tray icon & menu
            let menu = build_tray_menu(app.handle(), &settings.language)?;
            let tray_tooltip = format_tray_tooltip(
                &settings.hotkey,
                crate::platform::is_global_shortcut_supported(),
                cfg!(target_os = "macos"),
            );
            let mut tray_builder = TrayIconBuilder::with_id(MAIN_TRAY_ID)
                .menu(&menu)
                .tooltip(&tray_tooltip)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "toggle" => toggle_launcher_from_tray(app),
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
                        toggle_launcher_from_tray(tray.app_handle());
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

            // Main window starts hidden (`visible: false` in tauri.conf.json) so autostart never
            // flashes or stays open on Linux/Windows/macOS. Only present it for interactive launches.
            if let Some(win) = app.get_webview_window("main") {
                #[cfg(target_os = "macos")]
                crate::platform::macos::configure_launcher_window(&win);
                #[cfg(target_os = "linux")]
                let _ = win.set_visible_on_all_workspaces(true);

                let initial_width = match launch_action {
                    LaunchAction::Clipboard | LaunchAction::Settings => Some(780.0),
                    _ => Some(720.0),
                };
                position_launcher_window(&win, initial_width);

                match launch_action {
                    LaunchAction::Autostart => {}
                    LaunchAction::Clipboard => {
                        present_launcher_window(app.handle(), Some(780.0));
                    }
                    LaunchAction::Settings => {
                        present_launcher_window(app.handle(), Some(780.0));
                    }
                    LaunchAction::Show | LaunchAction::Toggle => {
                        show_launcher_window(app.handle());
                    }
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                // Keep tray launcher alive on Alt+F4 / Cmd+W / WM close across all platforms
                api.prevent_close();
                let _ = window.hide();
            }
            WindowEvent::Focused(false) => {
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
                if should_hide && window.is_visible().unwrap_or(false) {
                    if let Ok(mut g) = state.last_blur_hide.lock() {
                        *g = Some(Instant::now());
                    }
                    let _ = window.hide();
                }
            }
            _ => {}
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
            commands::install_remote_plugin,
            commands::mount_dev_plugin,
            commands::unmount_dev_plugin,
            commands::uninstall_external_plugin,
            commands::read_plugin_worker_script,
            commands::plugin_bridge_call,
            commands::list_apps,
            commands::refresh_apps,
            commands::launch_app,
            commands::add_manual_app,
            commands::update_app_entry,
            commands::reset_app_entry,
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

    #[test]
    fn parses_launch_action_cli_flags_consistently() {
        assert_eq!(parse_launch_action::<_, &str>([]), LaunchAction::Show);
        assert_eq!(parse_launch_action(["--autostart"]), LaunchAction::Autostart);
        assert_eq!(parse_launch_action(["--hidden"]), LaunchAction::Autostart);
        assert_eq!(parse_launch_action(["--minimized"]), LaunchAction::Autostart);
        assert_eq!(parse_launch_action(["--toggle"]), LaunchAction::Toggle);
        assert_eq!(parse_launch_action(["--clipboard"]), LaunchAction::Clipboard);
        assert_eq!(parse_launch_action(["--settings"]), LaunchAction::Settings);
        // Explicit interactive flags take precedence over --autostart
        assert_eq!(
            parse_launch_action(["--autostart", "--clipboard"]),
            LaunchAction::Clipboard
        );
    }

    #[test]
    fn formats_tray_tooltip_per_platform_and_session() {
        assert_eq!(format_tray_tooltip("Alt+Space", true, false), "xstarter (Alt+Space)");
        assert_eq!(format_tray_tooltip("Alt+Space", true, true), "xstarter (⌥Space)");
        assert_eq!(format_tray_tooltip("Super+Shift+K", true, true), "xstarter (⌘⇧K)");
        assert_eq!(format_tray_tooltip("Alt+Space", false, false), "xstarter");
        assert_eq!(format_tray_tooltip("", true, false), "xstarter");
    }

    #[test]
    fn parses_xplugin_uri_across_windows_macos_and_linux_forms() {
        let win_uri: tauri::http::Uri = "http://xplugin.localhost/com.demo.p/index.html".parse().unwrap();
        assert_eq!(
            parse_xplugin_uri(&win_uri),
            Some(("com.demo.p".to_string(), "index.html".to_string()))
        );
        let unix_uri: tauri::http::Uri = "xplugin://com.demo.p/assets/icon.svg".parse().unwrap();
        assert_eq!(
            parse_xplugin_uri(&unix_uri),
            Some(("com.demo.p".to_string(), "assets/icon.svg".to_string()))
        );
        let localhost_uri: tauri::http::Uri = "xplugin://localhost/com.demo.p/index.html".parse().unwrap();
        assert_eq!(
            parse_xplugin_uri(&localhost_uri),
            Some(("com.demo.p".to_string(), "index.html".to_string()))
        );
    }

    #[test]
    fn physical_punctuation_shortcuts_parse_in_global_shortcut() {
        for key in [
            "Backquote",
            "Minus",
            "Equal",
            "BracketLeft",
            "BracketRight",
            "Backslash",
            "Semicolon",
            "Quote",
            "Comma",
            "Period",
            "Slash",
        ] {
            let combo = format!("Alt+{key}");
            assert!(
                combo.parse::<Shortcut>().is_ok(),
                "expected {combo} to parse as valid Shortcut"
            );
        }
        for combo in ["F1", "F2", "F12", "Ctrl+F2", "Ctrl+NumpadAdd"] {
            assert!(
                combo.parse::<Shortcut>().is_ok(),
                "expected {combo} to parse as valid Shortcut"
            );
        }
    }
}
