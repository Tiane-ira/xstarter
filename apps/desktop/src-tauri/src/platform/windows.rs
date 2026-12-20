use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::Utc;
use image::{ImageBuffer, Rgba};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use walkdir::WalkDir;
use windows::core::PCWSTR;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Shell::{
    SHEmptyRecycleBinW, SHGetFileInfoW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
    SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

use crate::error::AppError;
use crate::models::{AppEntry, SystemCommandKind};
use crate::platform::{make_entry_id, PlatformAdapter};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct WindowsAdapter;

#[derive(Debug, Deserialize)]
struct StartAppItem {
    #[serde(rename = "Name")]
    name: Option<String>,
    #[serde(rename = "AppID")]
    app_id: Option<String>,
}

impl PlatformAdapter for WindowsAdapter {
    fn scan_system_apps(&self, icon_cache_dir: &Path) -> Result<Vec<AppEntry>, AppError> {
        let _ = std::fs::create_dir_all(icon_cache_dir);
        let now = Utc::now().timestamp_millis();
        let mut results = Vec::new();
        let mut seen_names: HashSet<String> = HashSet::new();

        // 1. Scan Start Menu .lnk shortcuts (ProgramData + Roaming AppData)
        let mut start_dirs: Vec<PathBuf> = Vec::new();
        if let Ok(pd) = std::env::var("ProgramData") {
            start_dirs.push(PathBuf::from(pd).join("Microsoft\\Windows\\Start Menu\\Programs"));
        }
        if let Ok(ad) = std::env::var("APPDATA") {
            start_dirs.push(PathBuf::from(ad).join("Microsoft\\Windows\\Start Menu\\Programs"));
        }

        for dir in start_dirs {
            if !dir.exists() {
                continue;
            }
            for entry in WalkDir::new(&dir).max_depth(5).into_iter().flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(OsStr::to_str)
                    .map(|s| s.to_lowercase())
                    .unwrap_or_default();
                if ext != "lnk" && ext != "url" {
                    continue;
                }
                let name = match path.file_stem().and_then(OsStr::to_str) {
                    Some(n) if !n.trim().is_empty() => n.trim().to_string(),
                    _ => continue,
                };
                let lower = name.to_lowercase();
                if lower.contains("uninstall") || lower.contains("卸载") || lower.contains("readme") {
                    continue;
                }
                if !seen_names.insert(lower) {
                    continue;
                }
                let icon_path = self.extract_icon_to_png(path, icon_cache_dir);
                let exec_path = path.to_string_lossy().to_string();
                results.push(AppEntry {
                    id: make_entry_id("start", &exec_path),
                    name,
                    keywords: String::new(),
                    exec_path,
                    args: None,
                    working_dir: path.parent().map(|p| p.to_string_lossy().to_string()),
                    icon_path,
                    source: "start_menu".to_string(),
                    updated_at: now,
                });
            }
        }

        // 2. Scan UWP / Microsoft Store apps via Get-StartApps (hidden console)
        if let Ok(uwp_apps) = scan_uwp_start_apps(now, &mut seen_names) {
            results.extend(uwp_apps);
        }

        Ok(results)
    }

    fn scan_custom_directory(&self, dir: &Path, icon_cache_dir: &Path) -> Result<Vec<AppEntry>, AppError> {
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let _ = std::fs::create_dir_all(icon_cache_dir);
        let now = Utc::now().timestamp_millis();
        let allowed_exts = ["exe", "lnk", "bat", "cmd", "ps1"];
        let mut results = Vec::new();

        for entry in WalkDir::new(dir).max_depth(3).into_iter().flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let ext = path
                .extension()
                .and_then(OsStr::to_str)
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            if !allowed_exts.contains(&ext.as_str()) {
                continue;
            }
            let name = match path.file_stem().and_then(OsStr::to_str) {
                Some(n) if !n.trim().is_empty() => n.trim().to_string(),
                _ => continue,
            };
            let exec_path = path.to_string_lossy().to_string();
            let icon_path = self.extract_icon_to_png(path, icon_cache_dir);
            results.push(AppEntry {
                id: make_entry_id("custom", &exec_path),
                name,
                keywords: ext,
                exec_path,
                args: None,
                working_dir: path.parent().map(|p| p.to_string_lossy().to_string()),
                icon_path,
                source: "custom_dir".to_string(),
                updated_at: now,
            });
        }
        Ok(results)
    }

    fn launch_app(
        &self,
        exec_path: &str,
        args: Option<&str>,
        working_dir: Option<&str>,
    ) -> Result<(), AppError> {
        let trimmed = exec_path.trim();
        if trimmed.is_empty() {
            return Err(AppError::Platform("Empty executable path".to_string()));
        }

        // UWP / AppsFolder launch
        if trimmed.starts_with("shell:AppsFolder\\") {
            Command::new("explorer.exe")
                .arg(trimmed)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map_err(|e| AppError::Platform(format!("Failed to launch UWP app: {e}")))?;
            return Ok(());
        }

        let lower = trimmed.to_lowercase();
        if lower.ends_with(".lnk") || lower.ends_with(".url") {
            let mut cmd = Command::new("cmd");
            cmd.args(["/C", "start", "", trimmed])
                .creation_flags(CREATE_NO_WINDOW);
            if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
                cmd.current_dir(wd);
            }
            cmd.spawn()
                .map_err(|e| AppError::Platform(format!("Failed to launch shortcut: {e}")))?;
            return Ok(());
        }

        if lower.ends_with(".ps1") {
            let mut cmd = Command::new("powershell.exe");
            cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", trimmed]);
            if let Some(a) = args.filter(|s| !s.trim().is_empty()) {
                for part in split_args(a) {
                    cmd.arg(part);
                }
            }
            if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
                cmd.current_dir(wd);
            }
            cmd.spawn()
                .map_err(|e| AppError::Platform(format!("Failed to launch PowerShell script: {e}")))?;
            return Ok(());
        }

        if lower.ends_with(".bat") || lower.ends_with(".cmd") {
            let mut cmd = Command::new("cmd.exe");
            cmd.args(["/C", trimmed]);
            if let Some(a) = args.filter(|s| !s.trim().is_empty()) {
                for part in split_args(a) {
                    cmd.arg(part);
                }
            }
            if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
                cmd.current_dir(wd);
            }
            cmd.spawn()
                .map_err(|e| AppError::Platform(format!("Failed to launch batch script: {e}")))?;
            return Ok(());
        }

        let mut cmd = Command::new(trimmed);
        if let Some(a) = args.filter(|s| !s.trim().is_empty()) {
            for part in split_args(a) {
                cmd.arg(part);
            }
        }
        if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
            cmd.current_dir(wd);
        }
        cmd.spawn()
            .map_err(|e| AppError::Platform(format!("Failed to launch '{trimmed}': {e}")))?;
        Ok(())
    }

    fn execute_system_command(&self, cmd: SystemCommandKind) -> Result<(), AppError> {
        match cmd {
            SystemCommandKind::Lock => {
                unsafe {
                    LockWorkStation()
                        .map_err(|e| AppError::Platform(format!("LockWorkStation failed: {e}")))?;
                }
                Ok(())
            }
            SystemCommandKind::Sleep => {
                let ok = unsafe { SetSuspendState(false, false, false) };
                if !ok.as_bool() {
                    return Err(AppError::Platform("SetSuspendState failed".to_string()));
                }
                Ok(())
            }
            SystemCommandKind::Restart => {
                Command::new("shutdown")
                    .args(["/r", "/t", "0"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .map_err(|e| AppError::Platform(format!("Restart failed: {e}")))?;
                Ok(())
            }
            SystemCommandKind::Shutdown => {
                Command::new("shutdown")
                    .args(["/s", "/t", "0"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .map_err(|e| AppError::Platform(format!("Shutdown failed: {e}")))?;
                Ok(())
            }
            SystemCommandKind::EmptyTrash => {
                unsafe {
                    let hr = SHEmptyRecycleBinW(
                        None,
                        PCWSTR::null(),
                        SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
                    );
                    // E_UNEXPECTED (0x8000FFFF) can occur when Recycle Bin is already empty
                    if hr.is_err() && hr.unwrap_err().code().0 as u32 != 0x8000_FFFF {
                        return Err(AppError::Platform("Failed to empty Recycle Bin".to_string()));
                    }
                }
                Ok(())
            }
        }
    }

    fn extract_icon_to_png(&self, target_path: &Path, icon_cache_dir: &Path) -> Option<String> {
        let path_str = target_path.to_string_lossy();
        let mut hasher = Sha256::new();
        hasher.update(path_str.to_lowercase().as_bytes());
        let hash = hex::encode(hasher.finalize());
        let out_path = icon_cache_dir.join(format!("{}.png", &hash[..20]));
        if out_path.exists() {
            return Some(out_path.to_string_lossy().to_string());
        }

        let wide: Vec<u16> = OsStr::new(target_path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        unsafe {
            let mut shfi = SHFILEINFOW::default();
            let res = SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut shfi),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            );
            if res == 0 || shfi.hIcon.is_invalid() {
                return None;
            }
            let hicon = shfi.hIcon;
            let saved = save_hicon_as_png(hicon, &out_path);
            let _ = DestroyIcon(hicon);
            if saved {
                Some(out_path.to_string_lossy().to_string())
            } else {
                None
            }
        }
    }
}

unsafe fn save_hicon_as_png(
    hicon: windows::Win32::UI::WindowsAndMessaging::HICON,
    out_path: &Path,
) -> bool {
    let mut icon_info = ICONINFO::default();
    if GetIconInfo(hicon, &mut icon_info).is_err() {
        return false;
    }

    let mut bmp = BITMAP::default();
    let hbm_color = icon_info.hbmColor;
    let hbm_mask = icon_info.hbmMask;

    let result = (|| -> bool {
        if hbm_color.is_invalid() {
            return false;
        }
        let got = GetObjectW(
            hbm_color,
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bmp as *mut BITMAP as *mut _),
        );
        if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
            return false;
        }

        let width = bmp.bmWidth as u32;
        let height = bmp.bmHeight as u32;
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return false;
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let lines = GetDIBits(
            hdc,
            hbm_color,
            0,
            height,
            Some(pixels.as_mut_ptr() as *mut _),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(hdc);

        if lines == 0 {
            return false;
        }

        // Convert BGRA -> RGBA and ensure alpha is populated if icon had zero alpha channel
        let mut any_alpha = false;
        for chunk in pixels.chunks_exact_mut(4) {
            chunk.swap(0, 2); // B <-> R
            if chunk[3] != 0 {
                any_alpha = true;
            }
        }
        if !any_alpha {
            for chunk in pixels.chunks_exact_mut(4) {
                if chunk[0] != 0 || chunk[1] != 0 || chunk[2] != 0 {
                    chunk[3] = 255;
                }
            }
        }

        if let Some(img) = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(width, height, pixels) {
            img.save(out_path).is_ok()
        } else {
            false
        }
    })();

    if !hbm_color.is_invalid() {
        let _ = DeleteObject(hbm_color);
    }
    if !hbm_mask.is_invalid() {
        let _ = DeleteObject(hbm_mask);
    }
    result
}

fn scan_uwp_start_apps(now: i64, seen_names: &mut HashSet<String>) -> Result<Vec<AppEntry>, AppError> {
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; Get-StartApps | Select-Object Name, AppID | ConvertTo-Json -Compress",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;

    if !output.status.success() {
        return Ok(Vec::new());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let items: Vec<StartAppItem> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed).unwrap_or_default()
    } else if let Ok(single) = serde_json::from_str::<StartAppItem>(trimmed) {
        vec![single]
    } else {
        Vec::new()
    };

    let mut apps = Vec::new();
    for item in items {
        let (Some(name), Some(app_id)) = (item.name, item.app_id) else {
            continue;
        };
        let name = name.trim().to_string();
        let app_id = app_id.trim().to_string();
        if name.is_empty() || app_id.is_empty() {
            continue;
        }
        // Only add UWP/Store entries (usually contain '!') or ones not already covered by .lnk
        let lower = name.to_lowercase();
        if lower.contains("uninstall") || lower.contains("卸载") {
            continue;
        }
        if !seen_names.insert(lower) {
            continue;
        }
        let exec_path = format!("shell:AppsFolder\\{app_id}");
        apps.push(AppEntry {
            id: make_entry_id("uwp", &app_id),
            name,
            keywords: app_id,
            exec_path,
            args: None,
            working_dir: None,
            icon_path: None,
            source: "uwp".to_string(),
            updated_at: now,
        });
    }
    Ok(apps)
}

fn split_args(input: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in input.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}
