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
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, WIN32_FIND_DATAW};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, IShellLinkW, SHCreateItemFromParsingName, SHEmptyRecycleBinW,
    SHGetFileInfoW, ShellExecuteW, ShellLink, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI,
    SHERB_NOSOUND, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
    SIIGBF_RESIZETOFIT, SLGP_RAWPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO, SW_SHOWNORMAL};

use crate::error::AppError;
use crate::models::{AppEntry, SystemCommandKind};
use crate::platform::{
    file_fingerprint_token, hash_fingerprint_tokens, make_entry_id, PlatformAdapter,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ICON_SIZE_PX: i32 = 64;

/// Ensures COM is initialized (STA) for Windows Shell APIs on worker threads.
struct ComGuard(bool);

impl ComGuard {
    fn init() -> Self {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            // S_OK or S_FALSE both require a matching CoUninitialize; RPC_E_CHANGED_MODE does not.
            Self(hr.is_ok())
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub struct WindowsAdapter;

/// Returns the current Win32 clipboard sequence number so the watcher avoids opening
/// and hashing clipboard contents every poll interval when nothing changed.
pub fn clipboard_sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

#[derive(Debug, Deserialize)]
struct StartAppItem {
    #[serde(rename = "Name")]
    name: Option<String>,
    #[serde(rename = "AppID")]
    app_id: Option<String>,
}

impl PlatformAdapter for WindowsAdapter {
    fn scan_system_apps(&self, icon_cache_dir: &Path) -> Result<Vec<AppEntry>, AppError> {
        let _com = ComGuard::init();
        let _ = std::fs::create_dir_all(icon_cache_dir);
        let now = Utc::now().timestamp_millis();
        let mut results = Vec::new();
        let mut seen_names: HashSet<String> = HashSet::new();

        // 1. Scan Start Menu .lnk shortcuts (ProgramData + Roaming AppData)
        for dir in start_menu_dirs() {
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
                let target_path = if ext == "lnk" {
                    resolve_lnk_target(path)
                } else {
                    None
                };
                let icon_path = self.extract_icon_to_png(path, icon_cache_dir);
                let exec_path = path.to_string_lossy().to_string();
                results.push(AppEntry {
                    id: make_entry_id("start", &exec_path),
                    name,
                    keywords: String::new(),
                    exec_path,
                    target_path,
                    args: None,
                    working_dir: path.parent().map(|p| p.to_string_lossy().to_string()),
                    icon_path,
                    source: "start_menu".to_string(),
                    updated_at: now,
                });
            }
        }

        // 2. Scan UWP / Microsoft Store apps via Get-StartApps (hidden console)
        if let Ok(uwp_apps) = scan_uwp_start_apps(now, icon_cache_dir, &mut seen_names) {
            results.extend(uwp_apps);
        }

        Ok(results)
    }

    fn scan_custom_directory(&self, dir: &Path, icon_cache_dir: &Path) -> Result<Vec<AppEntry>, AppError> {
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let _com = ComGuard::init();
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
            let target_path = if ext == "lnk" {
                resolve_lnk_target(path)
            } else {
                None
            };
            let exec_path = path.to_string_lossy().to_string();
            let icon_path = self.extract_icon_to_png(path, icon_cache_dir);
            results.push(AppEntry {
                id: make_entry_id("custom", &exec_path),
                name,
                keywords: ext,
                exec_path,
                target_path,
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
            return shell_execute_open(trimmed, args, working_dir);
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
        match cmd.spawn() {
            Ok(_) => Ok(()),
            // ERROR_ELEVATION_REQUIRED (740): delegate to Windows ShellExecuteW so UAC prompt is shown
            Err(e) if e.raw_os_error() == Some(740) => {
                shell_execute_open(trimmed, args, working_dir)
            }
            Err(e) => Err(AppError::Platform(format!("Failed to launch '{trimmed}': {e}"))),
        }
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
        let _com = ComGuard::init();
        let path_str = target_path.to_string_lossy();
        let out_path = cached_icon_path(&path_str, icon_cache_dir);
        if out_path.exists() {
            return Some(out_path.to_string_lossy().to_string());
        }

        // Prefer IShellItemImageFactory for crisp 64x64 icons (also handles shell:AppsFolder\...)
        if extract_shell_item_icon_to_png(&path_str, &out_path) {
            return Some(out_path.to_string_lossy().to_string());
        }

        // Fallback to SHGetFileInfoW for legacy files or targets without a shell image factory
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

    fn app_sources_fingerprint(&self, custom_dirs: &[PathBuf]) -> String {
        let mut tokens: Vec<String> = Vec::new();

        for dir in start_menu_dirs() {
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
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if ext == "lnk" || ext == "url" {
                    tokens.push(file_fingerprint_token(path));
                }
            }
        }

        // Track immediate package/alias names only (not mtime) so Store/MSIX installs trigger
        // immediately while runtime writes inside app package folders do not cause false positives.
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let base = PathBuf::from(local_app_data);
            for (tag, rel) in [("pkg", "Packages"), ("wapp", "Microsoft\\WindowsApps")] {
                if let Ok(read_dir) = std::fs::read_dir(base.join(rel)) {
                    for entry in read_dir.flatten() {
                        tokens.push(format!("{tag}:{}", entry.file_name().to_string_lossy()));
                    }
                }
            }
        }

        let allowed_exts = ["exe", "lnk", "bat", "cmd", "ps1"];
        for dir in custom_dirs {
            tokens.push(format!("custom_dir:{}", dir.to_string_lossy()));
            if !dir.exists() {
                continue;
            }
            for entry in WalkDir::new(dir).max_depth(3).into_iter().flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(OsStr::to_str)
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if allowed_exts.contains(&ext.as_str()) {
                    tokens.push(file_fingerprint_token(path));
                }
            }
        }

        hash_fingerprint_tokens(tokens)
    }
}

fn start_menu_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(pd) = std::env::var("ProgramData") {
        dirs.push(PathBuf::from(pd).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    if let Ok(ad) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(ad).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    dirs
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn shell_execute_open(
    target: &str,
    args: Option<&str>,
    working_dir: Option<&str>,
) -> Result<(), AppError> {
    let _com = ComGuard::init();
    let verb_w = to_wide_null("open");
    let target_w = to_wide_null(target);
    let args_w = args.filter(|s| !s.trim().is_empty()).map(to_wide_null);
    let wd_w = working_dir
        .filter(|s| !s.trim().is_empty())
        .map(to_wide_null);

    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(target_w.as_ptr()),
            args_w
                .as_ref()
                .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
            wd_w.as_ref()
                .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
            SW_SHOWNORMAL,
        )
    };

    let code = res.0 as isize;
    if code <= 32 {
        return Err(AppError::Platform(format!(
            "Failed to launch '{target}' (ShellExecute code {code})"
        )));
    }
    Ok(())
}

fn cached_icon_path(key: &str, icon_cache_dir: &Path) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(key.to_lowercase().as_bytes());
    let hash = hex::encode(hasher.finalize());
    icon_cache_dir.join(format!("v2_{}.png", &hash[..20]))
}

fn extract_shell_item_icon_to_png(parsing_name: &str, out_path: &Path) -> bool {
    let wide: Vec<u16> = OsStr::new(parsing_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let Ok(factory) =
            SHCreateItemFromParsingName::<PCWSTR, _, IShellItemImageFactory>(PCWSTR(wide.as_ptr()), None)
        else {
            return false;
        };

        let size = SIZE {
            cx: ICON_SIZE_PX,
            cy: ICON_SIZE_PX,
        };
        let hbitmap = factory
            .GetImage(size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
            .or_else(|_| factory.GetImage(size, SIIGBF_BIGGERSIZEOK | SIIGBF_RESIZETOFIT));

        let Ok(hbitmap) = hbitmap else {
            return false;
        };
        if hbitmap.is_invalid() {
            return false;
        }
        let saved = save_hbitmap_as_png(hbitmap, out_path, true);
        let _ = DeleteObject(hbitmap);
        saved
    }
}

fn resolve_lnk_target(lnk_path: &Path) -> Option<String> {
    let wide: Vec<u16> = OsStr::new(lnk_path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistFile = link.cast().ok()?;
        persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;

        let mut buf = [0u16; 1024];
        let mut find_data = WIN32_FIND_DATAW::default();
        if link
            .GetPath(&mut buf, &mut find_data, SLGP_RAWPATH.0 as u32)
            .is_err()
        {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        if len == 0 {
            return None;
        }
        let raw = String::from_utf16_lossy(&buf[..len]);
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        // Expand common environment variables like %SystemRoot% or %ProgramFiles% if present
        let expanded = expand_env_vars(trimmed);
        if expanded.is_empty() {
            None
        } else {
            Some(expanded)
        }
    }
}

fn expand_env_vars(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let var_name = &after[..end];
            if !var_name.is_empty() {
                if let Ok(val) = std::env::var(var_name) {
                    out.push_str(&val);
                    rest = &after[end + 1..];
                    continue;
                }
            }
            out.push('%');
            out.push_str(var_name);
            out.push('%');
            rest = &after[end + 1..];
        } else {
            out.push('%');
            out.push_str(after);
            return out;
        }
    }
    out.push_str(rest);
    out
}

unsafe fn save_hbitmap_as_png(
    hbm: HBITMAP,
    out_path: &Path,
    maybe_premultiplied: bool,
) -> bool {
    if hbm.is_invalid() {
        return false;
    }
    let mut bmp = BITMAP::default();
    let got = GetObjectW(
        hbm,
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut bmp as *mut BITMAP as *mut _),
    );
    if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight == 0 {
        return false;
    }

    let width = bmp.bmWidth as u32;
    let height = bmp.bmHeight.unsigned_abs();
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
        hbm,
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

    // Convert BGRA -> RGBA and track alpha presence & premultiplication
    let mut any_alpha = false;
    let mut has_rgb_above_alpha = false;
    for chunk in pixels.chunks_exact_mut(4) {
        chunk.swap(0, 2); // B <-> R
        let a = chunk[3];
        if a != 0 {
            any_alpha = true;
            if chunk[0] > a || chunk[1] > a || chunk[2] > a {
                has_rgb_above_alpha = true;
            }
        }
    }

    if !any_alpha {
        for chunk in pixels.chunks_exact_mut(4) {
            if chunk[0] != 0 || chunk[1] != 0 || chunk[2] != 0 {
                chunk[3] = 255;
            }
        }
    } else if maybe_premultiplied && !has_rgb_above_alpha {
        for chunk in pixels.chunks_exact_mut(4) {
            let a = chunk[3] as u32;
            if a > 0 && a < 255 {
                chunk[0] = ((chunk[0] as u32 * 255 + a / 2) / a).min(255) as u8;
                chunk[1] = ((chunk[1] as u32 * 255 + a / 2) / a).min(255) as u8;
                chunk[2] = ((chunk[2] as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }

    if let Some(img) = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(width, height, pixels) {
        img.save(out_path).is_ok()
    } else {
        false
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

    let hbm_color = icon_info.hbmColor;
    let hbm_mask = icon_info.hbmMask;
    let result = save_hbitmap_as_png(hbm_color, out_path, false);

    if !hbm_color.is_invalid() {
        let _ = DeleteObject(hbm_color);
    }
    if !hbm_mask.is_invalid() {
        let _ = DeleteObject(hbm_mask);
    }
    result
}

fn scan_uwp_start_apps(
    now: i64,
    icon_cache_dir: &Path,
    seen_names: &mut HashSet<String>,
) -> Result<Vec<AppEntry>, AppError> {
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
        let icon_out = cached_icon_path(&exec_path, icon_cache_dir);
        let icon_path = if icon_out.exists() || extract_shell_item_icon_to_png(&exec_path, &icon_out) {
            Some(icon_out.to_string_lossy().to_string())
        } else {
            None
        };
        apps.push(AppEntry {
            id: make_entry_id("uwp", &app_id),
            name,
            keywords: app_id,
            exec_path,
            target_path: None,
            args: None,
            working_dir: None,
            icon_path,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_windows_env_vars() {
        std::env::set_var("XSTARTER_TEST_VAR", r"E:\app\xstarter");
        assert_eq!(
            expand_env_vars(r"%XSTARTER_TEST_VAR%\xstarter.exe"),
            r"E:\app\xstarter\xstarter.exe"
        );
        assert_eq!(expand_env_vars(r"C:\plain\path.exe"), r"C:\plain\path.exe");
    }

    #[test]
    fn extracts_icon_for_system_executable() {
        let adapter = WindowsAdapter;
        let cache = std::env::temp_dir().join(format!("xstarter_icon_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&cache);
        let notepad = PathBuf::from(r"C:\Windows\System32\notepad.exe");
        if notepad.exists() {
            let icon = adapter.extract_icon_to_png(&notepad, &cache);
            assert!(icon.is_some(), "expected icon extracted for notepad.exe");
            let icon_path = PathBuf::from(icon.unwrap());
            assert!(icon_path.exists());
            assert!(std::fs::metadata(&icon_path).unwrap().len() > 100);
        }
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn scans_start_menu_and_uwp_with_icons() {
        let adapter = WindowsAdapter;
        let cache = std::env::temp_dir().join(format!("xstarter_scan_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&cache);
        let entries = adapter.scan_system_apps(&cache).expect("scan_system_apps");
        let start_total = entries.iter().filter(|e| e.source == "start_menu").count();
        let start_with_icon = entries
            .iter()
            .filter(|e| e.source == "start_menu" && e.icon_path.is_some())
            .count();
        let start_with_target = entries
            .iter()
            .filter(|e| e.source == "start_menu" && e.target_path.is_some())
            .count();
        let uwp_total = entries.iter().filter(|e| e.source == "uwp").count();
        let uwp_with_icon = entries
            .iter()
            .filter(|e| e.source == "uwp" && e.icon_path.is_some())
            .count();
        eprintln!(
            "start_menu: {start_with_icon}/{start_total} icons, {start_with_target}/{start_total} targets; uwp: {uwp_with_icon}/{uwp_total} icons"
        );
        if start_total > 0 {
            assert!(start_with_icon > 0);
        }
        if uwp_total > 0 {
            assert!(uwp_with_icon > 0, "expected UWP apps to have extracted icons");
        }
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn app_sources_fingerprint_tracks_custom_dir_install_and_removal() {
        let adapter = WindowsAdapter;
        let dir = std::env::temp_dir().join(format!(
            "xstarter_fp_test_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let custom = vec![dir.clone()];
        let fp_before = adapter.app_sources_fingerprint(&custom);

        let fake_app = dir.join("NewTool.exe");
        std::fs::write(&fake_app, b"MZ").expect("write fake app");
        let fp_after_add = adapter.app_sources_fingerprint(&custom);
        assert_ne!(fp_before, fp_after_add, "expected fingerprint to change after adding exe");

        std::fs::remove_file(&fake_app).expect("remove fake app");
        let fp_after_remove = adapter.app_sources_fingerprint(&custom);
        assert_eq!(
            fp_before, fp_after_remove,
            "expected fingerprint to match original after removing exe"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
