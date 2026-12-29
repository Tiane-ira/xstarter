use std::path::Path;
use std::sync::atomic::Ordering;

use base64::Engine;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Position, Size, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_opener::OpenerExt;

use crate::error::AppError;
use crate::models::{
    AppEntry, AppInfo, AppSettings, ClipboardItem, InstalledExternalPlugin, ManualAppInput,
    PluginStateRecord, SystemCommandKind, UpdateAppEntryInput, UsageStat,
};
use crate::services::clipboard::remove_files;
use crate::AppState;

// --- Settings, App Info & Window ---

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> AppInfo {
    let initial_view = state
        .pending_initial_view
        .lock()
        .ok()
        .and_then(|mut g| g.take());
    AppInfo {
        name: "xstarter".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        os: crate::services::plugin_manager::current_platform().to_string(),
        arch: std::env::consts::ARCH.to_string(),
        tauri_version: tauri::VERSION.to_string(),
        data_dir: state.data_dir.to_string_lossy().to_string(),
        plugins_dir: state.data_dir.join("plugins").to_string_lossy().to_string(),
        session_type: crate::platform::detect_session_type(),
        global_shortcuts_supported: crate::platform::is_global_shortcut_supported(),
        runtime_prefix: crate::platform::detect_runtime_prefix(),
        initial_view,
    }
}

#[tauri::command]
pub fn get_settings(app: AppHandle, state: State<'_, AppState>) -> Result<AppSettings, AppError> {
    let mut settings = state.db.get_settings()?;
    if let Ok(enabled) = app.autolaunch().is_enabled() {
        settings.autostart = enabled;
    }
    Ok(settings)
}

#[tauri::command]
pub fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, AppError> {
    let prev = state.db.get_settings().unwrap_or_default();
    let autolaunch = app.autolaunch();
    let os_enabled = autolaunch.is_enabled().unwrap_or(prev.autostart);

    if settings.autostart != prev.autostart || settings.autostart != os_enabled {
        if settings.autostart {
            autolaunch
                .enable()
                .map_err(|e| AppError::Platform(format!("Failed to enable autostart: {e}")))?;
            #[cfg(target_os = "linux")]
            crate::platform::linux::patch_autostart_entry_for_runtime();
        } else {
            autolaunch
                .disable()
                .map_err(|e| AppError::Platform(format!("Failed to disable autostart: {e}")))?;
        }
    }
    state.db.save_settings(&settings)?;
    if settings.language != prev.language || settings.hotkey != prev.hotkey {
        crate::refresh_tray_ui(&app, &settings);
    }
    Ok(settings)
}

#[tauri::command]
pub fn update_global_shortcut(
    app: AppHandle,
    state: State<'_, AppState>,
    hotkey: String,
) -> Result<AppSettings, AppError> {
    let trimmed = crate::apply_launcher_shortcut(&app, &state, &hotkey)?;
    let mut settings = state.db.get_settings()?;
    settings.hotkey = trimmed;
    state.db.save_settings(&settings)?;
    crate::refresh_tray_ui(&app, &settings);
    Ok(settings)
}

#[tauri::command]
pub fn set_window_size(app: AppHandle, width: f64, height: f64) -> Result<(), AppError> {
    if let Some(win) = app.get_webview_window("main") {
        let monitor = win
            .current_monitor()
            .ok()
            .flatten()
            .or_else(|| win.primary_monitor().ok().flatten());

        let (max_w, max_h) = if let Some(ref m) = monitor {
            let scale = m.scale_factor();
            let work = m.work_area();
            (
                ((work.size.width as f64 / scale) - 24.0).clamp(360.0, 1280.0),
                ((work.size.height as f64 / scale) - 32.0).clamp(240.0, 900.0),
            )
        } else {
            (1280.0, 900.0)
        };

        let w = width.clamp(360.0, max_w);
        let h = height.clamp(58.0, max_h);

        let prev_width = monitor.as_ref().and_then(|m| {
            let scale = m.scale_factor();
            win.outer_size().ok().map(|s| s.width as f64 / scale)
        });

        win.set_size(Size::Logical(LogicalSize::new(w, h)))
            .map_err(|e| AppError::Internal(e.to_string()))?;

        // Only adjust window position while visible; hidden windows are repositioned on show.
        if !win.is_visible().unwrap_or(false) {
            return Ok(());
        }

        // Keep horizontally centered when width changes and ensure bottom never clips off-screen
        if let Some(monitor) = monitor {
            let scale = monitor.scale_factor();
            let work = monitor.work_area();
            let work_x = work.position.x as f64 / scale;
            let work_y = work.position.y as f64 / scale;
            let work_w = work.size.width as f64 / scale;
            let work_h = work.size.height as f64 / scale;

            if let Ok(pos) = win.outer_position() {
                let mut x = pos.x as f64 / scale;
                let mut y = pos.y as f64 / scale;
                let mut moved = false;

                if prev_width.map(|pw| (pw - w).abs() > 2.0).unwrap_or(false) {
                    x = work_x + ((work_w - w) / 2.0).max(0.0);
                    moved = true;
                }
                let max_y = (work_y + work_h - h - 16.0).max(work_y + 16.0);
                if y > max_y {
                    y = max_y;
                    moved = true;
                }
                if moved {
                    let _ = win.set_position(Position::Logical(LogicalPosition::new(x, y)));
                }
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub fn hide_main_window(app: AppHandle) -> Result<(), AppError> {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.hide();
    }
    Ok(())
}

#[tauri::command]
pub fn set_suppress_blur_hide(state: State<'_, AppState>, suppress: bool) {
    state.suppress_blur_hide.store(suppress, Ordering::SeqCst);
}

// --- Plugin Management ---

#[tauri::command]
pub fn list_external_plugins(state: State<'_, AppState>) -> Result<Vec<InstalledExternalPlugin>, AppError> {
    Ok(state.plugins.list())
}

#[tauri::command]
pub fn reload_external_plugins(state: State<'_, AppState>) -> Result<Vec<InstalledExternalPlugin>, AppError> {
    state.plugins.reload()
}

#[tauri::command]
pub fn get_plugin_states(state: State<'_, AppState>) -> Result<Vec<PluginStateRecord>, AppError> {
    state.db.get_all_plugin_states()
}

#[tauri::command]
pub fn set_plugin_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    plugin_id: String,
    enabled: bool,
    source_type: String,
) -> Result<(), AppError> {
    if enabled {
        state.plugins.ensure_supported(&plugin_id)?;
    }
    state.db.set_plugin_enabled(&plugin_id, enabled, &source_type)?;
    if plugin_id == crate::CLIPBOARD_PLUGIN_ID {
        let (_, cb_hotkey) = crate::get_clipboard_shortcut_config(&state.db);
        let _ = crate::apply_clipboard_shortcut(&app, &state, enabled, &cb_hotkey);
    } else if plugin_id == crate::APPLICATION_PLUGIN_ID && enabled {
        state.apps.notify_check_now();
    }
    Ok(())
}

#[tauri::command]
pub fn update_plugin_state(
    app: AppHandle,
    state: State<'_, AppState>,
    record: PluginStateRecord,
) -> Result<(), AppError> {
    if record.enabled {
        state.plugins.ensure_supported(&record.plugin_id)?;
    }
    if record.plugin_id == crate::CLIPBOARD_PLUGIN_ID {
        let (_, prev_hotkey) = crate::get_clipboard_shortcut_config(&state.db);
        let next_hotkey = crate::extract_clipboard_hotkey(&record.config);
        let res = crate::apply_clipboard_shortcut(&app, &state, record.enabled, &next_hotkey);
        if next_hotkey != prev_hotkey {
            res?;
        }
    }
    state.db.upsert_plugin_state(&record)?;
    if record.plugin_id == crate::APPLICATION_PLUGIN_ID {
        state.apps.notify_check_now();
    }
    Ok(())
}

#[tauri::command]
pub fn read_plugin_worker_script(
    state: State<'_, AppState>,
    plugin_id: String,
) -> Result<String, AppError> {
    state.plugins.read_worker_script(&plugin_id)
}

#[tauri::command]
pub fn import_plugin_dir(
    state: State<'_, AppState>,
    dir_path: String,
) -> Result<InstalledExternalPlugin, AppError> {
    let installed = state.plugins.import_from_dir(Path::new(&dir_path))?;
    ensure_external_plugin_state_exists(&state, &installed.manifest.id)?;
    Ok(installed)
}

#[tauri::command]
pub fn import_plugin_archive(
    state: State<'_, AppState>,
    archive_path: String,
) -> Result<InstalledExternalPlugin, AppError> {
    let installed = state.plugins.import_from_archive(Path::new(&archive_path))?;
    ensure_external_plugin_state_exists(&state, &installed.manifest.id)?;
    Ok(installed)
}

#[tauri::command]
pub async fn install_remote_plugin(
    state: State<'_, AppState>,
    download_url: String,
    expected_sha256: Option<String>,
    fallback_urls: Option<Vec<String>>,
) -> Result<InstalledExternalPlugin, AppError> {
    let mut urls = Vec::new();
    let primary = download_url.trim().to_string();
    if primary.starts_with("https://") || primary.starts_with("http://") {
        urls.push(primary);
    }
    if let Some(extras) = fallback_urls {
        for u in extras {
            let trimmed = u.trim().to_string();
            if (trimmed.starts_with("https://") || trimmed.starts_with("http://")) && !urls.contains(&trimmed) {
                urls.push(trimmed);
            }
        }
    }
    if urls.is_empty() {
        return Err(AppError::Network("No valid http/https download URL provided".to_string()));
    }

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .user_agent(format!("xstarter/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| AppError::Network(e.to_string()))?;

    let mut downloaded: Option<Vec<u8>> = None;
    let mut last_err = String::new();
    for url in &urls {
        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                Ok(b) => {
                    downloaded = Some(b.to_vec());
                    break;
                }
                Err(e) => last_err = format!("{url}: {e:?}"),
            },
            Ok(resp) => {
                last_err = format!("{url}: HTTP {}", resp.status());
            }
            Err(e) => {
                let detail = std::error::Error::source(&e)
                    .map(|src| format!("{e} ({src})"))
                    .unwrap_or_else(|| e.to_string());
                last_err = format!("{url}: {detail}");
            }
        }
    }

    let bytes = downloaded.ok_or_else(|| {
        AppError::Network(format!("Failed to download plugin package ({last_err})"))
    })?;

    let plugins = std::sync::Arc::clone(&state.plugins);
    let installed = tauri::async_runtime::spawn_blocking(move || {
        plugins.install_from_archive_bytes(&bytes, expected_sha256.as_deref())
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??;

    ensure_external_plugin_state_exists(&state, &installed.manifest.id)?;
    Ok(installed)
}

#[tauri::command]
pub fn mount_dev_plugin(
    state: State<'_, AppState>,
    dir_path: String,
    dev_url: Option<String>,
) -> Result<InstalledExternalPlugin, AppError> {
    let installed = state.plugins.mount_dev_dir(Path::new(&dir_path), dev_url)?;
    ensure_external_plugin_state_exists(&state, &installed.manifest.id)?;
    Ok(installed)
}

#[tauri::command]
pub fn unmount_dev_plugin(
    state: State<'_, AppState>,
    plugin_id: String,
) -> Result<(), AppError> {
    state.plugins.unmount_dev_plugin(&plugin_id)?;
    Ok(())
}

fn ensure_external_plugin_state_exists(state: &AppState, plugin_id: &str) -> Result<(), AppError> {
    let existing = state
        .db
        .get_all_plugin_states()?
        .into_iter()
        .any(|s| s.plugin_id == plugin_id);
    if !existing {
        state.db.set_plugin_enabled(plugin_id, true, "external")?;
    }
    Ok(())
}

#[tauri::command]
pub fn uninstall_external_plugin(
    state: State<'_, AppState>,
    plugin_id: String,
) -> Result<(), AppError> {
    state.plugins.uninstall(&plugin_id)?;
    state.db.delete_plugin_state(&plugin_id)?;
    Ok(())
}

// --- Sandboxed External Plugin SDK Bridge ---

#[tauri::command]
pub async fn plugin_bridge_call(
    app: AppHandle,
    state: State<'_, AppState>,
    plugin_id: String,
    method: String,
    params: Value,
) -> Result<Value, AppError> {
    state.plugins.ensure_supported(&plugin_id)?;
    match method.as_str() {
        "clipboard.readText" => {
            require_perm(&state, &plugin_id, "clipboard.read")?;
            let text = state.clipboard.read_text().unwrap_or_default();
            Ok(Value::String(text))
        }
        "clipboard.writeText" => {
            require_perm(&state, &plugin_id, "clipboard.write")?;
            let text = params
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::Internal("Missing 'text' parameter".to_string()))?;
            state.clipboard.write_text(text)?;
            Ok(json!({ "ok": true }))
        }
        "storage.get" => {
            require_perm(&state, &plugin_id, "storage")?;
            let key = params
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::Internal("Missing 'key' parameter".to_string()))?;
            let val = state.db.plugin_kv_get(&plugin_id, key)?;
            Ok(val.unwrap_or(Value::Null))
        }
        "storage.set" => {
            require_perm(&state, &plugin_id, "storage")?;
            let key = params
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::Internal("Missing 'key' parameter".to_string()))?;
            let value = params.get("value").cloned().unwrap_or(Value::Null);
            state.db.plugin_kv_set(&plugin_id, key, &value)?;
            Ok(json!({ "ok": true }))
        }
        "storage.remove" => {
            require_perm(&state, &plugin_id, "storage")?;
            let key = params
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::Internal("Missing 'key' parameter".to_string()))?;
            state.db.plugin_kv_remove(&plugin_id, key)?;
            Ok(json!({ "ok": true }))
        }
        "shell.openUrl" => {
            require_perm(&state, &plugin_id, "shell.open")?;
            let url = params
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::Internal("Missing 'url' parameter".to_string()))?;
            if !url.starts_with("http://") && !url.starts_with("https://") {
                return Err(AppError::PermissionDenied {
                    plugin_id,
                    permission: "shell.open (http/https only)".to_string(),
                });
            }
            #[cfg(target_os = "linux")]
            if crate::platform::linux::open_with_host_env(url)? {
                return Ok(json!({ "ok": true }));
            }
            app.opener()
                .open_url(url, None::<&str>)
                .map_err(|e| AppError::Platform(e.to_string()))?;
            Ok(json!({ "ok": true }))
        }
        "ui.hideWindow" => {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.hide();
            }
            Ok(json!({ "ok": true }))
        }
        "plugin.getConfig" => {
            let cfg = state.db.get_plugin_config(&plugin_id)?;
            Ok(cfg)
        }
        "platform.getInfo" => Ok(json!({
            "os": crate::services::plugin_manager::current_platform(),
            "arch": std::env::consts::ARCH,
        })),
        "network.getInfo" => {
            require_perm(&state, &plugin_id, "network.read")?;
            let info = crate::services::network::collect_host_network_info()?;
            Ok(serde_json::to_value(info)?)
        }
        "network.fetch" => {
            require_perm(&state, &plugin_id, "network.fetch")?;
            crate::services::network::plugin_network_fetch(&params).await
        }
        other => Err(AppError::NotFound(format!("Unknown bridge method: {other}"))),
    }
}

fn require_perm(state: &AppState, plugin_id: &str, permission: &str) -> Result<(), AppError> {
    if !state.plugins.has_permission(plugin_id, permission) {
        return Err(AppError::PermissionDenied {
            plugin_id: plugin_id.to_string(),
            permission: permission.to_string(),
        });
    }
    Ok(())
}

// --- Application Launcher ---

#[tauri::command]
pub fn list_apps(state: State<'_, AppState>) -> Result<Vec<AppEntry>, AppError> {
    state.apps.list_cached()
}

#[tauri::command]
pub async fn refresh_apps(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<AppEntry>, AppError> {
    let apps = std::sync::Arc::clone(&state.apps);
    let list = tauri::async_runtime::spawn_blocking(move || apps.refresh_index())
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;
    let _ = app.emit("xstarter://apps-updated", ());
    Ok(list)
}

#[tauri::command]
pub async fn launch_app(
    state: State<'_, AppState>,
    exec_path: String,
    args: Option<String>,
    working_dir: Option<String>,
) -> Result<(), AppError> {
    let apps = std::sync::Arc::clone(&state.apps);
    tauri::async_runtime::spawn_blocking(move || {
        apps.launch(&exec_path, args.as_deref(), working_dir.as_deref())
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?
}

#[tauri::command]
pub fn add_manual_app(
    app: AppHandle,
    state: State<'_, AppState>,
    input: ManualAppInput,
) -> Result<AppEntry, AppError> {
    let entry = state.apps.add_manual_app(input)?;
    let _ = app.emit("xstarter://apps-updated", ());
    Ok(entry)
}

#[tauri::command]
pub fn update_app_entry(
    app: AppHandle,
    state: State<'_, AppState>,
    input: UpdateAppEntryInput,
) -> Result<AppEntry, AppError> {
    let entry = state.apps.update_app_entry(input)?;
    let _ = app.emit("xstarter://apps-updated", ());
    Ok(entry)
}

#[tauri::command]
pub fn reset_app_entry(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<Option<AppEntry>, AppError> {
    let entry = state.apps.reset_app_entry(&id)?;
    let _ = app.emit("xstarter://apps-updated", ());
    Ok(entry)
}

#[tauri::command]
pub fn delete_manual_app(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), AppError> {
    state.apps.delete_manual_app(&id)?;
    let _ = app.emit("xstarter://apps-updated", ());
    Ok(())
}

fn is_path_within_dir(canonical_target: &Path, dir: &Path) -> bool {
    if let Ok(canonical_dir) = dir.canonicalize() {
        canonical_target.starts_with(&canonical_dir)
    } else {
        canonical_target.starts_with(dir)
    }
}

#[tauri::command]
pub fn read_image_data_url(state: State<'_, AppState>, file_path: String) -> Result<String, AppError> {
    let target = Path::new(&file_path)
        .canonicalize()
        .map_err(|_| AppError::NotFound("Image not found".to_string()))?;
    // Restrict image reads strictly to our own app data & cache directories
    let allowed = is_path_within_dir(&target, &state.data_dir)
        || is_path_within_dir(&target, &state.cache_dir);
    if !allowed {
        return Err(AppError::NotFound("Image path outside app storage".to_string()));
    }
    let bytes = std::fs::read(&target)?;
    let mime = mime_guess::from_path(&target)
        .first_or_octet_stream()
        .essence_str()
        .to_string();
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(format!("data:{mime};base64,{encoded}"))
}

// --- Clipboard ---

#[tauri::command]
pub fn list_clipboard_items(
    state: State<'_, AppState>,
    query: Option<String>,
    content_type: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<ClipboardItem>, AppError> {
    state
        .db
        .list_clipboard_items(query.as_deref(), content_type.as_deref(), limit.unwrap_or(200))
}

#[tauri::command]
pub fn select_clipboard_item(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    state.clipboard.select_item(&id)
}

#[tauri::command]
pub fn toggle_pin_clipboard_item(state: State<'_, AppState>, id: String) -> Result<bool, AppError> {
    state.db.toggle_pin_clipboard_item(&id)
}

#[tauri::command]
pub fn delete_clipboard_item(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    if let Some(img) = state.db.delete_clipboard_item(&id)? {
        remove_files(&[img]);
    }
    Ok(())
}

#[tauri::command]
pub fn clear_clipboard_history(state: State<'_, AppState>) -> Result<(), AppError> {
    let images = state.db.clear_unpinned_clipboard_items()?;
    remove_files(&images);
    Ok(())
}

#[tauri::command]
pub fn write_clipboard_text(state: State<'_, AppState>, text: String) -> Result<(), AppError> {
    state.clipboard.write_text(&text)
}

// --- System Commands & Usage Stats ---

#[tauri::command]
pub fn execute_system_command(
    state: State<'_, AppState>,
    command: SystemCommandKind,
) -> Result<(), AppError> {
    state.platform.execute_system_command(command)
}

#[tauri::command]
pub fn open_external_url(app: AppHandle, url: String) -> Result<(), AppError> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err(AppError::Platform(
            "Only http:// and https:// URLs are allowed".to_string(),
        ));
    }
    #[cfg(target_os = "linux")]
    if crate::platform::linux::open_with_host_env(trimmed)? {
        return Ok(());
    }
    app.opener()
        .open_url(trimmed, None::<&str>)
        .map_err(|e| AppError::Platform(e.to_string()))
}

#[tauri::command]
pub fn open_app_dir(
    app: AppHandle,
    state: State<'_, AppState>,
    kind: String,
) -> Result<(), AppError> {
    let dir = match kind.as_str() {
        "data" => state.data_dir.clone(),
        "plugins" => state.data_dir.join("plugins"),
        _ => return Err(AppError::NotFound(format!("Unknown app directory: {kind}"))),
    };
    std::fs::create_dir_all(&dir)?;
    let dir_str = dir.to_string_lossy();
    #[cfg(target_os = "linux")]
    if crate::platform::linux::open_with_host_env(dir_str.as_ref())? {
        return Ok(());
    }
    app.opener()
        .open_path(dir_str.as_ref(), None::<&str>)
        .map_err(|e| AppError::Platform(e.to_string()))
}

#[tauri::command]
pub fn record_usage(
    state: State<'_, AppState>,
    item_key: String,
    plugin_id: String,
) -> Result<(), AppError> {
    state.db.record_usage(&item_key, &plugin_id)
}

#[tauri::command]
pub fn get_usage_stats(state: State<'_, AppState>) -> Result<Vec<UsageStat>, AppError> {
    state.db.list_usage_stats()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_within_dir_handles_canonicalized_target_against_raw_base() {
        let base = std::env::temp_dir().join(format!("xstarter_path_test_{}", std::process::id()));
        let icons = base.join("icons");
        let _ = std::fs::create_dir_all(&icons);
        let file = icons.join("sample.png");
        std::fs::write(&file, b"png").expect("write test file");

        let canonical_target = file.canonicalize().expect("canonicalize file");
        assert!(is_path_within_dir(&canonical_target, &base));

        let outside = std::env::temp_dir().join(format!("xstarter_outside_{}.png", std::process::id()));
        std::fs::write(&outside, b"png").expect("write outside file");
        let canonical_outside = outside.canonicalize().expect("canonicalize outside");
        assert!(!is_path_within_dir(&canonical_outside, &base));

        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&base);
    }
}
